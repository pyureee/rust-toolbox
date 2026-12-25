use crate::{
    aggregate::{self, Selection, Summary},
    entity::{Entities, Entity, EntityId, Kind, PlayerKey},
    geometry,
    intervals::{self, Timeline},
    TICKS_PER_SECOND,
};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum DamageKind {
    Damage,
    Heal,
    Mana,
    Counter,
}

const HIT_KIND_MASK: u8 = 0b11;
const HIT_CRITICAL: u8 = 1 << 2;
const HIT_PERIODIC: u8 = 1 << 3;
const HIT_HAS_SOURCE_PLAYER: u8 = 1 << 4;
const HIT_HAS_TARGET_PLAYER: u8 = 1 << 5;
const HIT_HAS_PET: u8 = 1 << 6;

#[derive(Serialize, Deserialize)]
struct HitWire {
    time: i64,
    source: EntityId,
    target: EntityId,
    source_player: Option<PlayerKey>,
    target_player: Option<PlayerKey>,
    amount: i64,
    skill: u32,
    kind: DamageKind,
    critical: bool,
    periodic: bool,
    direction: u8,
    pet: Option<(u32, u32)>,
}

/// Packed to a single 64-byte cache line (down from 80 bytes) with zero loss of fidelity.
#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
#[serde(from = "HitWire", into = "HitWire")]
pub struct Hit {
    pub time: i64,
    pub source: EntityId,
    pub target: EntityId,
    pub amount: i64,
    source_player_raw: PlayerKey,
    target_player_raw: PlayerKey,
    pet_raw: (u32, u32),
    pub skill: u32,
    pub direction: u8,
    flags: u8,
}

const _: () = assert!(std::mem::size_of::<Hit>() == 64);

impl Hit {
    #[allow(clippy::too_many_arguments)]
    #[inline]
    pub fn new(
        time: i64,
        source: EntityId,
        target: EntityId,
        source_player: Option<PlayerKey>,
        target_player: Option<PlayerKey>,
        amount: i64,
        skill: u32,
        kind: DamageKind,
        critical: bool,
        periodic: bool,
        direction: u8,
        pet: Option<(u32, u32)>,
    ) -> Self {
        let kind_bits = match kind {
            DamageKind::Damage => 0,
            DamageKind::Heal => 1,
            DamageKind::Mana => 2,
            DamageKind::Counter => 3,
        };
        let flags = kind_bits
            | (u8::from(critical) * HIT_CRITICAL)
            | (u8::from(periodic) * HIT_PERIODIC)
            | (u8::from(source_player.is_some()) * HIT_HAS_SOURCE_PLAYER)
            | (u8::from(target_player.is_some()) * HIT_HAS_TARGET_PLAYER)
            | (u8::from(pet.is_some()) * HIT_HAS_PET);
        Self {
            time,
            source,
            target,
            amount,
            source_player_raw: source_player.unwrap_or(PlayerKey { server: 0, player: 0 }),
            target_player_raw: target_player.unwrap_or(PlayerKey { server: 0, player: 0 }),
            pet_raw: pet.unwrap_or((0, 0)),
            skill,
            direction,
            flags,
        }
    }
    #[inline]
    pub fn source_player(&self) -> Option<PlayerKey> {
        ((self.flags & HIT_HAS_SOURCE_PLAYER) != 0).then_some(self.source_player_raw)
    }
    #[inline]
    pub fn target_player(&self) -> Option<PlayerKey> {
        ((self.flags & HIT_HAS_TARGET_PLAYER) != 0).then_some(self.target_player_raw)
    }
    #[inline]
    pub fn pet(&self) -> Option<(u32, u32)> {
        ((self.flags & HIT_HAS_PET) != 0).then_some(self.pet_raw)
    }
    #[inline]
    pub fn kind(&self) -> DamageKind {
        match self.flags & HIT_KIND_MASK {
            0 => DamageKind::Damage,
            1 => DamageKind::Heal,
            2 => DamageKind::Mana,
            _ => DamageKind::Counter,
        }
    }
    #[inline]
    pub fn set_kind(&mut self, kind: DamageKind) {
        let bits = match kind {
            DamageKind::Damage => 0,
            DamageKind::Heal => 1,
            DamageKind::Mana => 2,
            DamageKind::Counter => 3,
        };
        self.flags = (self.flags & !HIT_KIND_MASK) | bits;
    }
    #[inline]
    pub fn critical(&self) -> bool {
        (self.flags & HIT_CRITICAL) != 0
    }
    #[inline]
    pub fn periodic(&self) -> bool {
        (self.flags & HIT_PERIODIC) != 0
    }
}

impl From<HitWire> for Hit {
    fn from(w: HitWire) -> Self {
        Self::new(
            w.time,
            w.source,
            w.target,
            w.source_player,
            w.target_player,
            w.amount,
            w.skill,
            w.kind,
            w.critical,
            w.periodic,
            w.direction,
            w.pet,
        )
    }
}

impl From<Hit> for HitWire {
    fn from(h: Hit) -> Self {
        Self {
            time: h.time,
            source: h.source,
            target: h.target,
            source_player: h.source_player(),
            target_player: h.target_player(),
            amount: h.amount,
            skill: h.skill,
            kind: h.kind(),
            critical: h.critical(),
            periodic: h.periodic(),
            direction: h.direction,
            pet: h.pet(),
        }
    }
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub struct SkillHit {
    pub time: i64,
    pub source: EntityId,
    pub owner: EntityId,
    pub target: EntityId,
    pub amount: i64,
    pub skill: u32,
    pub flags: u32,
    pub critical: bool,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Rejected {
    Paused,
    Zero,
    UnknownEntity,
    NoPlayer,
    NotParty,
    NotBoss,
    SelfDamage,
    RaidShield,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Options {
    pub party_only: bool,
    pub bosses_only: bool,
    pub boss_must_be_hit_by_me: bool,
    pub idle_reset_seconds: u32,
}
impl Default for Options {
    fn default() -> Self {
        Self {
            party_only: false,
            bosses_only: false,
            boss_must_be_hit_by_me: false,
            idle_reset_seconds: 0,
        }
    }
}
#[derive(Clone, Debug)]
pub struct ActiveBuff {
    pub source: EntityId,
    pub stack: i32,
    pub expires: Option<i64>,
}
pub struct Meter {
    pub entities: Entities,
    pub options: Options,
    pub me: Option<EntityId>,
    pub current_boss: Option<EntityId>,
    pub paused: bool,
    pub hits: Vec<Hit>,
    pub rejected: HashMap<&'static str, u64>,
    reset_pending: HashSet<EntityId>,
    idle_since: Option<i64>,
    active: HashMap<(EntityId, u32), ActiveBuff>,
    pub buffs: HashMap<(EntityId, u32), Timeline>,
    pub buff_classes: HashMap<(EntityId, u32), u8>,
    pub deaths: HashMap<EntityId, Timeline>,
    pub aggro: HashMap<(EntityId, EntityId), Timeline>,
    last_aggro: HashMap<EntityId, EntityId>,
    hit_targets: HashSet<EntityId>,
    next_buff_expiry: i64,
    hits_monotonic: bool,
    pub mutation_seq: u64,
    /// Whether the game says the player is in combat. None until it has said so.
    pub in_combat: Option<bool>,
}
impl Default for Meter {
    fn default() -> Self {
        Self::new(Options::default())
    }
}
impl Meter {
    pub fn has_hits_on(&self, id: EntityId) -> bool {
        self.hit_targets.contains(&id)
    }
    pub fn active_buffs(&self, target: EntityId) -> impl Iterator<Item = (u32, &ActiveBuff)> {
        self.active
            .iter()
            .filter(move |((actor, _), _)| *actor == target)
            .map(|((_, id), buff)| (*id, buff))
    }
    pub fn discard_tracking(&mut self) {
        self.active.clear();
        self.buffs.clear();
        self.buff_classes.clear();
        self.deaths.clear();
        self.aggro.clear();
        self.last_aggro.clear();
        self.next_buff_expiry = i64::MAX;
        self.mutation_seq = self.mutation_seq.wrapping_add(1);
    }
    pub fn new(options: Options) -> Self {
        Self {
            entities: Entities::default(),
            options,
            me: None,
            current_boss: None,
            paused: false,
            hits: Vec::new(),
            rejected: HashMap::new(),
            reset_pending: HashSet::new(),
            idle_since: None,
            active: HashMap::new(),
            buffs: HashMap::new(),
            buff_classes: HashMap::new(),
            deaths: HashMap::new(),
            aggro: HashMap::new(),
            last_aggro: HashMap::new(),
            hit_targets: HashSet::new(),
            next_buff_expiry: i64::MAX,
            hits_monotonic: true,
            mutation_seq: 0,
            in_combat: None,
        }
    }
    pub fn spawn(&mut self, entity: Entity) {
        if entity.is_boss() && self.current_boss == Some(entity.id) {
            self.reset_pending.insert(entity.id);
        }
        self.entities.insert(entity);
    }
    pub fn mark_reset(&mut self, id: EntityId) {
        if self.entities.get(id).is_some_and(Entity::is_boss) {
            self.reset_pending.insert(id);
        }
    }
    pub fn reset(&mut self) {
        self.hits.clear();
        // Reset already discards these hits. Keep a small warm buffer, but do
        // not retain a long session's entire allocation after it was cleared.
        self.hits.shrink_to(4096);
        self.hit_targets.clear();
        self.hit_targets.shrink_to(256);
        self.hits_monotonic = true;
        self.current_boss = None;
        self.idle_since = None;
        self.reset_pending.clear();
        self.mutation_seq = self.mutation_seq.wrapping_add(1);
    }
    pub fn clear_ended(&mut self) {
        for timeline in self
            .buffs
            .values_mut()
            .chain(self.deaths.values_mut())
            .chain(self.aggro.values_mut())
        {
            timeline.clear_ended();
        }
        self.buffs.retain(|_, timeline| !timeline.ended());
        self.buff_classes
            .retain(|key, _| self.buffs.contains_key(key));
        self.deaths.retain(|_, timeline| !timeline.ended());
        self.aggro.retain(|_, timeline| !timeline.ended());
    }
    pub fn reset_target(&mut self, id: EntityId) {
        self.hits.retain(|hit| hit.source != id && hit.target != id);
        // A target-only reset can remove almost an entire long fight. Apply the
        // same warm floor as reset(), with hysteresis for mixed encounters.
        if self.hits.capacity() > self.hits.len().saturating_mul(4).max(8192) {
            self.hits.shrink_to(self.hits.len().saturating_mul(2).max(4096));
        }
        self.hit_targets.clear();
        for hit in &self.hits {
            self.hit_targets.insert(hit.target);
        }
        if self.hit_targets.capacity() > self.hit_targets.len().saturating_mul(4).max(512) {
            self.hit_targets.shrink_to(self.hit_targets.len().saturating_mul(2).max(256));
        }
        if self.current_boss == Some(id) {
            self.current_boss = None;
        }
        self.mutation_seq = self.mutation_seq.wrapping_add(1);
    }
    pub fn idle(&mut self, time: i64) {
        self.idle_since = Some(time);
    }
    pub fn buff(
        &mut self,
        target: EntityId,
        id: u32,
        source: EntityId,
        stack: i32,
        duration_ticks: Option<i64>,
        time: i64,
    ) {
        let class = self
            .entities
            .get(source)
            .and_then(|entity| match entity.kind {
                Kind::Player { class, .. } => Some(class),
                _ => None,
            })
            .unwrap_or(0);
        self.buff_classes.entry((target, id)).or_insert(class);
        self.buffs
            .entry((target, id))
            .or_default()
            .start(time, stack);
        let expires = duration_ticks.map(|duration| time.wrapping_add(duration));
        if let Some(end) = expires {
            self.next_buff_expiry = self.next_buff_expiry.min(end);
        }
        self.active.insert(
            (target, id),
            ActiveBuff {
                source,
                stack,
                expires,
            },
        );
    }
    pub fn end_buff(&mut self, target: EntityId, id: u32, time: i64) {
        self.active.remove(&(target, id));
        if let Some(value) = self.buffs.get_mut(&(target, id)) {
            value.end(time);
        }
    }
    pub fn active_buff_source(&self, target: EntityId, id: u32) -> Option<EntityId> {
        self.active.get(&(target, id)).map(|buff| buff.source)
    }
    pub fn active_buff(&self, target: EntityId, id: u32) -> Option<&ActiveBuff> {
        self.active.get(&(target, id))
    }
    pub fn end_all(&mut self, time: i64) {
        let active: Vec<_> = self.active.keys().copied().collect();
        for (actor, id) in active {
            self.end_buff(actor, id, time);
        }
        for timeline in self.deaths.values_mut().chain(self.aggro.values_mut()) {
            timeline.end(time);
        }
        self.last_aggro.clear();
        self.next_buff_expiry = i64::MAX;
    }
    pub fn slaying(&mut self, actor: EntityId, hp: i64, max_hp: i64, time: i64) {
        if self.entities.get(actor).and_then(Entity::player).is_none() {
            return;
        }
        if hp > 0
            && i128::from(max_hp) > i128::from(hp) * 2
            && self.deaths.get(&actor).is_none_or(Timeline::ended)
        {
            if !self.active.contains_key(&(actor, 8888889)) {
                self.buff(actor, 8888889, actor, 0, None, time);
            }
        } else {
            self.end_buff(actor, 8888889, time);
        }
    }
    pub fn despawn(&mut self, id: EntityId, time: i64) {
        if let Some(entity) = self.entities.get_mut(id) {
            entity.alive = false;
        }
        let buffs: Vec<_> = self
            .active
            .keys()
            .filter(|(target, _)| *target == id)
            .copied()
            .collect();
        for (target, buff) in buffs {
            self.end_buff(target, buff, time);
        }
        if let Some(actor) = self.last_aggro.remove(&id) {
            if let Some(value) = self.aggro.get_mut(&(id, actor)) {
                value.end(time);
            }
        }
        if let Some(value) = self.deaths.get_mut(&id) {
            value.end(time);
        }
    }
    pub fn expire_buffs(&mut self, time: i64) {
        self.expire_buffs_changed(time);
    }
    pub fn expire_buffs_changed(&mut self, time: i64) -> bool {
        if time < self.next_buff_expiry {
            return false;
        }
        let mut expired = Vec::new();
        let mut next = i64::MAX;
        for (&key, value) in &self.active {
            if let Some(end) = value.expires {
                if end <= time {
                    expired.push((key, end));
                } else if end < next {
                    next = end;
                }
            }
        }
        self.next_buff_expiry = next;
        let changed = !expired.is_empty();
        for ((actor, id), end) in expired {
            self.end_buff(actor, id, end);
        }
        if changed {
            self.mutation_seq = self.mutation_seq.wrapping_add(1);
        }
        changed
    }
    pub fn life(&mut self, id: EntityId, alive: bool, time: i64) {
        if let Some(entity) = self.entities.get_mut(id) {
            entity.alive = alive;
        }
        if self.entities.get(id).and_then(Entity::player).is_some() {
            let value = self.deaths.entry(id).or_default();
            if alive {
                value.end(time);
            } else {
                value.start(time, 0);
                self.end_buff(id, 8888889, time);
            }
        }
    }
    pub fn occupier(&mut self, boss: EntityId, actor: EntityId, reset: bool, time: i64) {
        if reset {
            self.mark_reset(boss);
        }
        // Occupier packets mark pending encounter deletion. SNpcStatus owns
        // actual aggro transitions in Asura's AbnormalityTracker.
        let _ = (actor, time);
    }
    pub fn npc_status(&mut self, boss: EntityId, actor: EntityId, time: i64) {
        if self
            .entities
            .get(boss)
            .is_none_or(|entity| !matches!(entity.kind, Kind::Npc { .. }))
        {
            return;
        }
        if self.entities.get(actor).and_then(Entity::player).is_none() {
            if let Some(previous) = self.last_aggro.remove(&boss) {
                if let Some(value) = self.aggro.get_mut(&(boss, previous)) {
                    value.end(time);
                }
            }
            return;
        }
        if self.last_aggro.get(&boss) == Some(&actor) {
            return;
        }
        if let Some(previous) = self.last_aggro.insert(boss, actor) {
            if let Some(value) = self.aggro.get_mut(&(boss, previous)) {
                value.end(time);
            }
        }
        self.aggro.entry((boss, actor)).or_default().start(time, 0);
    }
    pub fn skill_hit(&mut self, input: SkillHit) -> Result<(), Rejected> {
        let mut source = if input.owner != 0 {
            let source_is_pet = self
                .entities
                .get(input.source)
                .is_some_and(|e| matches!(e.kind, Kind::Npc { boss: false, .. }));
            if source_is_pet && input.source != input.owner {
                if let Some(entity) = self.entities.get_mut(input.source) {
                    if entity.owner.is_none() {
                        entity.owner = Some(input.owner);
                    }
                }
                input.source
            } else {
                input.owner
            }
        } else {
            input.source
        };
        if self
            .entities
            .get(source)
            .is_none_or(|entity| matches!(entity.kind, Kind::Placeholder))
            && self.entities.get(input.target).is_some_and(Entity::is_boss)
        {
            if let Some(server) = self
                .me
                .and_then(|id| self.entities.get(id))
                .and_then(Entity::player)
                .map(|key| key.server)
                .filter(|server| *server != 0)
            {
                source = u64::MAX;
                if self.entities.get(source).is_none() {
                    self.entities.insert(Entity::new(
                        source,
                        "Unknown damage",
                        Kind::Player {
                            key: PlayerKey {
                                server,
                                player: u32::MAX,
                            },
                            class: 0,
                            party: false,
                        },
                    ));
                }
            }
        }
        let is_mana = input.flags & 3 == 3;
        let heal = input.flags & 1 == 0 && input.flags & 2 != 0;
        self.record(
            source,
            input.target,
            input.skill,
            input.amount,
            if is_mana {
                DamageKind::Mana
            } else if heal {
                DamageKind::Heal
            } else {
                DamageKind::Damage
            },
            input.critical,
            false,
            input.time,
        )
    }
    pub fn cast(&mut self, source: EntityId, target: EntityId, skill: u32, time: i64) {
        if self.paused {
            return;
        }
        let source_player = self.entities.get(source).and_then(Entity::player);
        if source_player.is_none() {
            return;
        }
        self.hit_targets.insert(target);
        self.hits.push(Hit::new(
            time,
            source,
            target,
            source_player,
            self.entities.get(target).and_then(Entity::player),
            0,
            skill,
            DamageKind::Counter,
            false,
            false,
            geometry::DOT,
            None,
        ));
    }
    pub fn periodic(
        &mut self,
        source: EntityId,
        target: EntityId,
        skill: u32,
        amount: i64,
        kind: DamageKind,
        critical: bool,
        time: i64,
    ) -> Result<(), Rejected> {
        let amount = if kind == DamageKind::Mana {
            amount
        } else {
            amount.checked_abs().ok_or(Rejected::Zero)?
        };
        self.record(source, target, skill, amount, kind, critical, true, time)
    }
    fn record(
        &mut self,
        source: EntityId,
        target: EntityId,
        mut skill: u32,
        amount: i64,
        kind: DamageKind,
        critical: bool,
        periodic: bool,
        time: i64,
    ) -> Result<(), Rejected> {
        if self.paused {
            return Err(Rejected::Paused);
        }
        if amount == 0 {
            return Err(Rejected::Zero);
        }
        self.expire_buffs(time);
        if !periodic && self.active.contains_key(&(target, 950187)) {
            return Err(Rejected::RaidShield);
        }
        let (root, pet) = self.entities.owner(source).ok_or(Rejected::UnknownEntity)?;
        let source_entity = self.entities.get(root).ok_or(Rejected::UnknownEntity)?;
        let target_entity = self.entities.get(target).ok_or(Rejected::UnknownEntity)?;
        if !matches!(target_entity.kind, Kind::Player { .. } | Kind::Npc { .. })
            || matches!(source_entity.kind, Kind::Placeholder)
        {
            return Err(Rejected::UnknownEntity);
        }
        let source_player = source_entity.player();
        let target_player = target_entity.player();
        if source_player.is_none() && target_player.is_none() {
            return Err(Rejected::NoPlayer);
        }
        let training = matches!(target_entity.kind, Kind::Npc { zone: 950, .. });
        if self.options.party_only
            && !((source_player.is_some()
                && (source_entity.is_party() || self.me == Some(root) || training))
                || (target_player.is_some()
                    && (target_entity.is_party() || self.me == Some(target))))
        {
            return Err(Rejected::NotParty);
        }
        if self.options.bosses_only
            && !(target_entity.is_boss()
                || (source_player.is_some() && target_player.is_some())
                || source_entity.is_boss())
        {
            return Err(Rejected::NotBoss);
        }
        if kind == DamageKind::Damage
            && root
                == self
                    .entities
                    .owner(target)
                    .map(|value| value.0)
                    .unwrap_or(target)
        {
            return Err(Rejected::SelfDamage);
        }
        let pet_info = pet.and_then(|id| self.entities.get(id)).and_then(|entity| {
            if let Kind::Npc { zone, template, .. } = entity.kind {
                Some((zone, template))
            } else {
                None
            }
        });
        let target_npc = matches!(target_entity.kind, Kind::Npc { .. });
        let target_boss = target_entity.is_boss();
        let source_class = if let Kind::Player { class, .. } = source_entity.kind {
            class
        } else {
            0
        };
        if !periodic && source_class == 10 && [51001, 51011, 51021].contains(&skill) {
            if let Some(buff) = self.active.get(&(source, 10152050)) {
                skill = skill.wrapping_add(buff.stack as u32);
            }
        }
        for id in [source, target] {
            if let Some(entity) = self.entities.get_mut(id) {
                entity.interpolate(time);
            }
        }
        let source_entity = self.entities.get(root).unwrap();
        let target_entity = self.entities.get(target).unwrap();
        let mut direction = if periodic {
            geometry::DOT
        } else if pet.is_some() && source_player.is_some() {
            geometry::PET
        } else {
            match self.entities.get(source) {
                Some(entity) if matches!(entity.kind, Kind::Projectile { boom: true }) => entity
                    .position
                    .heading(target_entity.position)
                    .projectile_direction(target_entity.heading),
                _ => geometry::direction(
                    source_entity.position,
                    source_entity.heading,
                    target_entity.position,
                    target_entity.heading,
                ),
            }
        };
        if !periodic && source_class == 6 && self.active.contains_key(&(root, 601600)) {
            direction = geometry::BACK;
        }
        direction &= !(geometry::LEFT | geometry::RIGHT);
        if target_npc {
            if self.idle_since.is_some_and(|start| {
                i128::from(time)
                    - i128::from(self.options.idle_reset_seconds) * i128::from(TICKS_PER_SECOND)
                    >= i128::from(start)
            }) {
                self.reset();
            } else {
                self.idle_since = None;
            }
            if kind == DamageKind::Damage && target_boss {
                let pending: Vec<_> = self.reset_pending.drain().collect();
                for id in pending {
                    self.reset_target(id);
                }
            }
            if target_boss && (!self.options.boss_must_be_hit_by_me || self.me == Some(root)) {
                self.current_boss = Some(target);
            }
        }
        self.hit_targets.insert(target);
        if let Some(prev) = self.hits.last() {
            if time < prev.time {
                self.hits_monotonic = false;
            }
        }
        self.hits.push(Hit::new(
            time,
            root,
            target,
            source_player,
            target_player,
            amount,
            skill,
            kind,
            critical,
            periodic,
            direction,
            pet_info,
        ));
        self.mutation_seq = self.mutation_seq.wrapping_add(1);
        Ok(())
    }
    pub fn summary(&self, selection: Selection) -> Summary {
        let mut value =
            aggregate::summarize_with_order(&self.hits, &self.entities, selection, self.hits_monotonic);
        if let Some((begin, end)) = value.begin.zip(value.end) {
            let boss = match selection {
                Selection::Target(id) | Selection::TimedTarget(id) => Some(id),
                _ => None,
            };
            // Avoid a full pass over all entities for every party member. An
            // owner can have multiple entity IDs; each must still contribute.
            if !self.deaths.is_empty() || (boss.is_some() && !self.aggro.is_empty()) {
                for entity in self.entities.all() {
                    let Some(key) = entity.player() else { continue };
                    let Some(player) = value.players.iter_mut().find(|p| p.key == key) else {
                        continue;
                    };
                    if let Some(death) = self.deaths.get(&entity.id) {
                        player.deaths += death.count(begin, end, 0);
                        player.death_ticks += death.duration(begin, end, 0);
                    }
                    if let Some(aggro) = boss.and_then(|id| self.aggro.get(&(id, entity.id))) {
                        player.aggro_ticks += aggro.duration(begin, end, 0);
                    }
                }
            }
            for player in &mut value.players {
                if let Some(boss) = boss {
                    player.endurance_ticks = intervals::covered(
                        aggregate::endurance_debuffs(player.class)
                            .iter()
                            .filter_map(|id| self.buffs.get(&(boss, *id))),
                        begin,
                        end,
                    );
                }
            }
        }
        value
    }
    pub fn ui_summary(&self, selection: Selection) -> Summary {
        let mut summary = self.summary(selection);
        let Some((begin, end)) = summary.begin.zip(summary.end) else {
            return summary;
        };
        if summary.players.is_empty() {
            return summary;
        }
        // For a complete ordered fight, summarize() already counted exactly
        // this interval's healing, mana and damage received. Only skip the
        // second scan if there are no out-of-window events at either end.
        if matches!(selection, Selection::All)
            && self.hits_monotonic
            && self.hits.first().is_some_and(|hit| hit.time >= begin)
            && self.hits.last().is_some_and(|hit| hit.time <= end)
        {
            return summary;
        }
        let mut by_player: HashMap<PlayerKey, usize> = HashMap::with_capacity(summary.players.len());
        for (idx, player) in summary.players.iter_mut().enumerate() {
            player.healing = Default::default();
            player.mana = Default::default();
            player.damage_received = Default::default();
            by_player.insert(player.key, idx);
        }
        let target_filter = match selection {
            Selection::Target(target) => Some(target),
            _ => None,
        };
        let window = if self.hits_monotonic {
            let start = self.hits.partition_point(|hit| hit.time < begin);
            let stop = start + self.hits[start..].partition_point(|hit| hit.time <= end);
            &self.hits[start..stop]
        } else {
            &self.hits[..]
        };
        for hit in window
            .iter()
            .filter(|hit| self.hits_monotonic || (begin <= hit.time && hit.time <= end))
        {
            match hit.kind() {
                DamageKind::Heal => {
                    if let Some(&idx) = hit.source_player().and_then(|k| by_player.get(&k)) {
                        summary.players[idx].healing.add(hit);
                    }
                }
                DamageKind::Mana => {
                    if let Some(&idx) = hit.source_player().and_then(|k| by_player.get(&k)) {
                        summary.players[idx].mana.add(hit);
                    }
                }
                DamageKind::Damage => {
                    if target_filter.is_none_or(|target| hit.source == target) {
                        if let Some(&idx) = hit.target_player().and_then(|k| by_player.get(&k)) {
                            summary.players[idx].damage_received.add(hit);
                        }
                    }
                }
                DamageKind::Counter => {}
            }
        }
        summary
    }
}
