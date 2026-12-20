use crate::geometry::{Angle, Position};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

pub type EntityId = u64;
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct PlayerKey {
    pub server: u32,
    pub player: u32,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Kind {
    Player {
        key: PlayerKey,
        class: u8,
        party: bool,
    },
    Npc {
        zone: u32,
        template: u32,
        boss: bool,
    },
    Projectile {
        boom: bool,
    },
    Placeholder,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Entity {
    pub id: EntityId,
    pub template: u32,
    pub name: String,
    pub kind: Kind,
    pub owner: Option<EntityId>,
    pub position: Position,
    pub heading: Angle,
    pub destination: Position,
    pub speed: i32,
    pub movement_start: i64,
    pub rotation_end: i64,
    pub end_heading: Angle,
    pub alive: bool,
    pub hp: i64,
    pub max_hp: i64,
    #[serde(default)]
    pub level: u16,
    #[serde(default)]
    pub guild: String,
}
impl Entity {
    pub fn new(id: EntityId, name: impl Into<String>, kind: Kind) -> Self {
        Self {
            id,
            template: 0,
            name: name.into(),
            kind,
            owner: None,
            position: Position::default(),
            heading: Angle::default(),
            destination: Position::default(),
            speed: 0,
            movement_start: 0,
            rotation_end: 0,
            end_heading: Angle::default(),
            alive: true,
            hp: 0,
            max_hp: 0,
            level: 0,
            guild: String::new(),
        }
    }
    pub fn player(&self) -> Option<PlayerKey> {
        if let Kind::Player { key, .. } = self.kind {
            Some(key)
        } else {
            None
        }
    }
    pub fn is_boss(&self) -> bool {
        matches!(self.kind, Kind::Npc { boss: true, .. })
    }
    pub fn is_party(&self) -> bool {
        matches!(self.kind, Kind::Player { party: true, .. })
    }
    pub fn interpolate(&mut self, time: i64) {
        self.position =
            self.position
                .advance(self.destination, self.speed, time - self.movement_start);
        if self.rotation_end > 0 && self.rotation_end <= self.movement_start {
            self.heading = self.end_heading;
            self.rotation_end = 0;
        }
    }
}
#[derive(Default)]
pub struct Entities {
    values: HashMap<EntityId, Entity>,
}
impl Entities {
    pub fn insert(&mut self, entity: Entity) {
        self.values.insert(entity.id, entity);
    }
    pub fn get(&self, id: EntityId) -> Option<&Entity> {
        self.values.get(&id)
    }
    pub fn get_mut(&mut self, id: EntityId) -> Option<&mut Entity> {
        self.values.get_mut(&id)
    }
    pub fn all(&self) -> impl Iterator<Item = &Entity> {
        self.values.values()
    }
    pub fn all_ids(&self) -> Vec<EntityId> {
        self.values.keys().copied().collect()
    }
    pub fn clear(&mut self) {
        self.values.clear();
    }
    pub fn owner(&self, id: EntityId) -> Option<(EntityId, Option<EntityId>)> {
        let mut current = self.get(id)?;
        let mut pet = None;
        if current.owner.unwrap_or(0) == 0 { return Some((current.id, None)); }
        let mut short = [0;8];
        let mut count = 0usize;
        let mut overflow = HashSet::new();
        loop {
            if count == 64 || short[..count.min(8)].contains(&current.id) || (count >= 8 && !overflow.insert(current.id)) {
                return None;
            }
            if count < 8 { short[count] = current.id; }
            count += 1;
            let Some(owner) = current.owner.filter(|id| *id != 0) else {
                break;
            };
            if matches!(current.kind, Kind::Npc { .. }) {
                pet = Some(current.id);
            }
            current = self.get(owner)?;
        }
        Some((current.id, pet))
    }
}

#[cfg(test)]
mod owner_tests {
    use super::*;
    #[test]
    fn direct_nested_cyclic_and_long_owners() {
        let mut entities=Entities::default();
        for id in 1..=66 {
            let mut entity=Entity::new(id,"",Kind::Npc {zone:1,template:2,boss:false});
            entity.owner=(id>1).then_some(id-1);
            entities.insert(entity);
        }
        assert_eq!(entities.owner(1),Some((1,None)));
        for id in [2,3,10,64] {assert_eq!(entities.owner(id),Some((1,Some(2))));}
        assert_eq!(entities.owner(65),None);
        entities.get_mut(1).unwrap().owner=Some(2);
        assert_eq!(entities.owner(2),None);
    }
}
