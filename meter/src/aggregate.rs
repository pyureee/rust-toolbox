use crate::{
    combat::{DamageKind, Hit},
    entity::{Entities, EntityId, PlayerKey},
    TICKS_PER_SECOND,
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Selection {
    #[default]
    All,
    Target(EntityId),
    Window {
        begin: i64,
        end: i64,
    },
    TimedTarget(EntityId),
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Totals {
    pub amount: i128,
    pub critical_amount: i128,
    pub hits: u64,
    pub critical_hits: u64,
    pub direct_hits: u64,
    pub direct_critical_hits: u64,
    pub begin: Option<i64>,
    pub end: Option<i64>,
    pub back_amount: i128,
    pub front_amount: i128,
    pub side_amount: i128,
    pub periodic_amount: i128,
    pub pet_amount: i128,
    pub highest_critical: i64,
    pub lowest_critical: Option<i64>,
    pub highest_normal: i64,
    pub lowest_normal: Option<i64>,
}
impl Totals {
    pub fn add(&mut self, hit: &Hit) {
        self.amount += i128::from(hit.amount);
        self.hits += 1;
        self.begin = Some(
            self.begin
                .map_or(hit.time, |previous| previous.min(hit.time)),
        );
        self.end = Some(self.end.map_or(hit.time, |previous| previous.max(hit.time)));
        if hit.critical {
            self.critical_amount += i128::from(hit.amount);
            self.critical_hits += 1;
            self.highest_critical = self.highest_critical.max(hit.amount);
            if hit.amount != 0 {
                self.lowest_critical = Some(
                    self.lowest_critical
                        .map_or(hit.amount, |value| value.min(hit.amount)),
                );
            }
        } else {
            self.highest_normal = self.highest_normal.max(hit.amount);
            if hit.amount != 0 {
                self.lowest_normal = Some(
                    self.lowest_normal
                        .map_or(hit.amount, |value| value.min(hit.amount)),
                );
            }
        }
        if !hit.periodic {
            self.direct_hits += 1;
            self.direct_critical_hits += u64::from(hit.critical);
        }
        if hit.direction & crate::geometry::BACK != 0 {
            self.back_amount += i128::from(hit.amount);
        }
        if hit.direction & crate::geometry::FRONT != 0 {
            self.front_amount += i128::from(hit.amount);
        }
        if hit.direction & crate::geometry::SIDE != 0 {
            self.side_amount += i128::from(hit.amount);
        }
        if hit.periodic {
            self.periodic_amount += i128::from(hit.amount);
        }
        if hit.pet.is_some() {
            self.pet_amount += i128::from(hit.amount);
        }
    }
    pub fn interval(&self) -> i64 {
        self.end
            .zip(self.begin)
            .map_or(0, |(end, begin)| end - begin)
    }
    pub fn per_second(&self, interval: i64) -> f64 {
        if interval <= 0 {
            0.0
        } else {
            self.amount as f64 * TICKS_PER_SECOND as f64 / interval as f64
        }
    }
    /// PlayerDamageDealt/PlayerHealDealt use integer division before returning double.
    pub fn source_crit_rate(&self) -> f64 {
        if self.direct_hits == 0 {
            0.0
        } else {
            (u128::from(self.direct_critical_hits) * 100 / u128::from(self.direct_hits)) as f64
        }
    }
    pub fn source_crit_damage_rate(&self) -> f64 {
        if self.amount == 0 {
            0.0
        } else {
            (self.critical_amount * 100 / self.amount) as f64
        }
    }
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlayerSummary {
    pub key: PlayerKey,
    pub name: String,
    pub class: u8,
    #[serde(default)]
    pub level: u16,
    pub damage: Totals,
    pub healing: Totals,
    pub mana: Totals,
    pub damage_received: Totals,
    pub deaths: usize,
    pub death_ticks: i64,
    pub aggro_ticks: i64,
    #[serde(default)]
    pub endurance_ticks: i64,
}
/// The skill of each class that lowers the boss's Endurance, with every id the game has for it.
/// The original meter knows only 28090 and 27160.
pub fn endurance_debuffs(class: u8) -> &'static [u32] {
    match class {
        1 => &[101200, 101210, 101220, 100020502], // Combative Strike
        2 => &[200300, 200301, 200302, 3012020], // Debilitate
        7 => &[28090, 3012021], // Triple Nemesis
        8 => &[27160], // Volley of Curses
        11 => &[10153140, 10153142, 100020302], // Jackhammer
        _ => &[],
    }
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Summary {
    pub selection: Selection,
    pub total_damage: i128,
    pub begin: Option<i64>,
    pub end: Option<i64>,
    pub players: Vec<PlayerSummary>,
    pub recorded_hits: usize,
}
impl Summary {
    pub fn interval(&self) -> i64 {
        self.begin
            .zip(self.end)
            .map_or(0, |(begin, end)| end - begin)
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct SkillKey {
    pub id: u32,
    pub periodic: bool,
    pub kind: DamageKind,
    pub pet: Option<(u32, u32)>,
}

pub fn bounds(hits: &[Hit], selection: Selection) -> Option<(i64, i64)> {
    match selection {
        Selection::Window { begin, end } => (end >= begin).then_some((begin, end)),
        Selection::TimedTarget(id) => {
            let mut begin = None::<i64>;
            let mut end = None::<i64>;
            for hit in hits.iter().filter(|hit| hit.target == id) {
                if hit.kind == DamageKind::Damage {
                    begin = Some(begin.map_or(hit.time, |old| old.min(hit.time)));
                }
                end = Some(end.map_or(hit.time, |old| old.max(hit.time)));
            }
            begin.zip(end)
        }
        _ => None,
    }
}
pub fn selected(hit: &Hit, selection: Selection, range: Option<(i64, i64)>) -> bool {
    match selection {
        Selection::All => true,
        Selection::Target(id) => hit.target == id,
        Selection::Window { .. } | Selection::TimedTarget(_) => {
            range.is_some_and(|(begin, end)| begin <= hit.time && hit.time <= end)
        }
    }
}
pub fn summarize(hits: &[Hit], entities: &Entities, selection: Selection) -> Summary {
    summarize_with_order(hits, entities, selection, false)
}

pub fn summarize_with_order(
    hits: &[Hit],
    entities: &Entities,
    selection: Selection,
    monotonic: bool,
) -> Summary {
    // In arrival order, only the first damage and last event on the boss
    // determine the window. Unordered replays must still use extrema.
    let range = if let (true, Selection::TimedTarget(id)) = (monotonic, selection) {
        hits.iter().find(|hit| hit.target == id && hit.kind == DamageKind::Damage)
            .and_then(|first| {
                hits.iter().rfind(|hit| hit.target == id).map(|last| (first.time, last.time))
            })
    } else {
        bounds(hits, selection)
    };
    let slice = match (monotonic, selection, range) {
        (true, Selection::Window { .. } | Selection::TimedTarget(_), Some((begin, end))) => {
            let start = hits.partition_point(|hit| hit.time < begin);
            let stop = start + hits[start..].partition_point(|hit| hit.time <= end);
            &hits[start..stop]
        }
        (true, Selection::Window { .. } | Selection::TimedTarget(_), None) => &hits[..0],
        _ => hits,
    };
    let mut players: Vec<PlayerSummary> = Vec::new();
    // PlayerSummary is large; keep common party/raid keys in one dense
    // stack array rather than touching every player's statistics per hit.
    const SMALL_PARTY: usize = 32;
    let mut keys = [0u64; SMALL_PARTY];
    let mut slots: HashMap<PlayerKey, usize> = HashMap::new();
    // Time-based ranges have already been clipped when input is monotonic.
    let filter = match (monotonic, selection) {
        (true, Selection::Window { .. } | Selection::TimedTarget(_)) => Selection::All,
        _ => selection,
    };
    for hit in slice.iter().filter(|hit| selected(hit, filter, range)) {
        for (key, id, received) in [
            (hit.source_player, hit.source, false),
            (hit.target_player, hit.target, true),
        ] {
            let Some(key) = key else { continue };
            let packed = (u64::from(key.server) << 32) | u64::from(key.player);
            let slot = if slots.is_empty() {
                keys[..players.len()].iter().position(|&id| id == packed)
            } else {
                slots.get(&key).copied()
            };
            let slot = slot.unwrap_or_else(|| {
                let entity = entities.get(id);
                let slot = players.len();
                players.push(PlayerSummary {
                key,
                name: entity.map_or_else(|| "Unknown".into(), |entity| entity.name.clone()),
                class: entity
                    .and_then(|entity| {
                        if let crate::entity::Kind::Player { class, .. } = entity.kind {
                            Some(class)
                        } else {
                            None
                        }
                    })
                    .unwrap_or(0),
                damage: Totals::default(),
                level: entity.map_or(0, |entity| entity.level),
                healing: Totals::default(),
                mana: Totals::default(),
                damage_received: Totals::default(),
                deaths: 0,
                death_ticks: 0,
                aggro_ticks: 0,
                endurance_ticks: 0,
                });
                if slot < SMALL_PARTY {
                    keys[slot] = packed;
                } else if slot == SMALL_PARTY {
                    slots.extend(players.iter().enumerate().map(|(i, p)| (p.key, i)));
                } else {
                    slots.insert(key, slot);
                }
                slot
            });
            let player = &mut players[slot];
            if received {
                if hit.kind == DamageKind::Damage {
                    player.damage_received.add(hit);
                }
            } else {
                match hit.kind {
                    DamageKind::Damage => player.damage.add(hit),
                    DamageKind::Heal => player.healing.add(hit),
                    DamageKind::Mana => player.mana.add(hit),
                    DamageKind::Counter => {}
                }
            }
        }
    }
    let mut begin = None::<i64>;
    let mut end = None::<i64>;
    let mut total = 0;
    for player in &players {
        total += player.damage.amount;
        if let Some(value) = player.damage.begin {
            begin = Some(begin.map_or(value, |old| old.min(value)));
        }
        if let Some(value) = player.damage.end {
            end = Some(end.map_or(value, |old| old.max(value)));
        }
    }
    players.sort_by(|a, b| {
        b.damage
            .amount
            .cmp(&a.damage.amount)
            .then(a.key.cmp(&b.key))
    });
    Summary {
        selection,
        total_damage: total,
        begin,
        end,
        players,
        recorded_hits: hits.len(),
    }
}
pub fn skills(hits: &[Hit], player: PlayerKey, selection: Selection) -> BTreeMap<SkillKey, Totals> {
    let range = bounds(hits, selection);
    let mut result = BTreeMap::new();
    for hit in hits
        .iter()
        .filter(|hit| hit.source_player == Some(player) && selected(hit, selection, range))
    {
        result
            .entry(SkillKey {
                id: hit.skill,
                periodic: hit.periodic,
                kind: hit.kind,
                pet: hit.pet,
            })
            .or_insert_with(Totals::default)
            .add(hit);
    }
    result
}

#[cfg(test)]
mod parity_tests {
    use super::*;
    use crate::entity::{Entity, Kind};

    fn reference_summarize(hits: &[Hit], entities: &Entities, selection: Selection) -> Summary {
        let range = bounds(hits, selection);
        let mut by_key: HashMap<PlayerKey, PlayerSummary> = HashMap::new();
        for hit in hits.iter().filter(|hit| selected(hit, selection, range)) {
            for (key, id, received) in [
                (hit.source_player, hit.source, false),
                (hit.target_player, hit.target, true),
            ] {
                let Some(key) = key else { continue };
                let player = by_key.entry(key).or_insert_with(|| {
                    let entity = entities.get(id);
                    PlayerSummary {
                        key,
                        name: entity.map_or_else(|| "Unknown".into(), |e| e.name.clone()),
                        class: entity
                            .and_then(|e| match e.kind {
                                Kind::Player { class, .. } => Some(class),
                                _ => None,
                            })
                            .unwrap_or(0),
                        level: entity.map_or(0, |e| e.level),
                        damage: Totals::default(),
                        healing: Totals::default(),
                        mana: Totals::default(),
                        damage_received: Totals::default(),
                        deaths: 0,
                        death_ticks: 0,
                        aggro_ticks: 0,
                        endurance_ticks: 0,
                    }
                });
                if received {
                    if hit.kind == DamageKind::Damage {
                        player.damage_received.add(hit);
                    }
                } else {
                    match hit.kind {
                        DamageKind::Damage => player.damage.add(hit),
                        DamageKind::Heal => player.healing.add(hit),
                        DamageKind::Mana => player.mana.add(hit),
                        DamageKind::Counter => {}
                    }
                }
            }
        }
        let mut players: Vec<_> = by_key.into_values().collect();
        let mut begin = None::<i64>;
        let mut end = None::<i64>;
        let mut total = 0;
        for player in &players {
            total += player.damage.amount;
            if let Some(value) = player.damage.begin {
                begin = Some(begin.map_or(value, |old| old.min(value)));
            }
            if let Some(value) = player.damage.end {
                end = Some(end.map_or(value, |old| old.max(value)));
            }
        }
        players.sort_by(|a, b| b.damage.amount.cmp(&a.damage.amount).then(a.key.cmp(&b.key)));
        Summary {
            selection,
            total_damage: total,
            begin,
            end,
            players,
            recorded_hits: hits.len(),
        }
    }

    #[test]
    fn summarize_with_order_parity_small_and_raid_parties() {
        for party_size in [5u32, 25u32, 32u32, 33u32, 64u32] {
            let mut entities = Entities::default();
            entities.insert(Entity::new(
                9000,
                "Boss",
                Kind::Npc {
                    zone: 100,
                    template: 1,
                    boss: true,
                },
            ));
            for i in 1..=party_size {
                let mut e = Entity::new(
                    u64::from(i),
                    format!("Player{i}"),
                    Kind::Player {
                        key: PlayerKey {
                            server: 1,
                            player: i,
                        },
                        class: ((i % 13) + 1) as u8,
                        party: true,
                    },
                );
                e.level = 70;
                entities.insert(e);
            }
            let mut hits = Vec::new();
            for tick in 0..400i64 {
                let idx = (tick as u32 % party_size) + 1;
                let key = PlayerKey {
                    server: 1,
                    player: idx,
                };
                hits.push(Hit {
                    time: 1000 + tick * 10,
                    source: u64::from(idx),
                    target: 9000,
                    source_player: Some(key),
                    target_player: None,
                    amount: 1000 + i64::from(idx % 4) * 500,
                    skill: 10100 + idx,
                    kind: if tick % 11 == 0 {
                        DamageKind::Heal
                    } else if tick % 13 == 0 {
                        DamageKind::Mana
                    } else {
                        DamageKind::Damage
                    },
                    critical: tick % 3 == 0,
                    periodic: false,
                    direction: 1,
                    pet: None,
                });
                if tick % 17 == 0 {
                    hits.push(Hit {
                        time: 1000 + tick * 10 + 1,
                        source: 9000,
                        target: u64::from(idx),
                        source_player: None,
                        target_player: Some(key),
                        amount: 750,
                        skill: 555,
                        kind: DamageKind::Damage,
                        critical: false,
                        periodic: false,
                        direction: 0,
                        pet: None,
                    });
                }
            }
            for selection in [
                Selection::All,
                Selection::Target(9000),
                Selection::TimedTarget(9000),
                Selection::TimedTarget(99999),
                Selection::Window { begin: 1300, end: 1800 },
                Selection::Window { begin: 1800, end: 1300 },
            ] {
                let expected = reference_summarize(&hits, &entities, selection);
                let actual_ordered = summarize_with_order(&hits, &entities, selection, true);
                let actual_unordered = summarize_with_order(&hits, &entities, selection, false);
                assert_eq!(actual_ordered, expected);
                assert_eq!(actual_unordered, expected);
            }
            // A final non-damage event still closes the timed target range.
            let mut tail = *hits.last().unwrap();
            tail.kind = DamageKind::Heal;
            tail.target = 9000;
            tail.time = 9999;
            hits.push(tail);
            let selection = Selection::TimedTarget(9000);
            assert_eq!(bounds(&hits, selection), Some((1010, 9999)));
            assert_eq!(summarize_with_order(&hits, &entities, selection, true),
                reference_summarize(&hits, &entities, selection));
            hits.reverse();
            assert_eq!(bounds(&hits, selection), Some((1010, 9999)));
            assert_eq!(summarize_with_order(&hits, &entities, selection, false),
                reference_summarize(&hits, &entities, selection));
        }
    }
}
