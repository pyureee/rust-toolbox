//! Player detail contracts from Skills, SkillAggregate, Buff and SkillsLog.
use crate::{
    aggregate::{self, PlayerSummary, Selection, Totals},
    catalog::{remove_level, Catalog},
    combat::{DamageKind, Hit, Meter},
    entity::PlayerKey,
};
use serde::Serialize;
use std::collections::BTreeMap;
#[derive(Clone, Debug, Serialize)]
pub struct SkillRow {
    pub id: u32,
    pub name: String,
    pub detail: String,
    pub icon: String,
    pub periodic: bool,
    pub kind: DamageKind,
    pub pet: Option<(u32, u32)>,
    pub stats: Totals,
}
#[derive(Clone, Debug, Serialize)]
pub struct SkillGroup {
    pub name: String,
    pub kind: DamageKind,
    pub stats: Totals,
    pub variants: Vec<SkillRow>,
}
#[derive(Clone, Debug, Serialize)]
pub struct BuffStack {
    pub stack: i32,
    pub count: usize,
    pub duration: i64,
}
#[derive(Clone, Debug, Serialize)]
pub struct BuffRow {
    pub id: u32,
    pub name: String,
    pub icon: String,
    pub tooltip: String,
    pub duration: i64,
    pub interval: i64,
    pub stacks: Vec<BuffStack>,
    pub caster_class: u8,
}
#[derive(Clone, Debug, Serialize)]
pub struct EncounterReport {
    pub target: u64,
    pub name: String,
    pub begin: i64,
    pub end: i64,
    pub buffs: Vec<BuffRow>,
}
pub fn encounter(
    meter: &Meter,
    catalog: &Catalog,
    selection: Selection,
) -> Option<EncounterReport> {
    let target = match selection {
        Selection::Target(id) | Selection::TimedTarget(id) => id,
        Selection::All => meter
            .current_boss
            .or_else(|| {
                meter
                    .hits
                    .iter()
                    .rev()
                    .map(|hit| hit.target)
                    .find(|id| meter.entities.get(*id).is_some_and(|entity| entity.is_boss()))
            })
            .or_else(|| meter.hits.last().map(|hit| hit.target))?,
        Selection::Window { .. } => return None,
    };
    let mut summary = meter.ui_summary(match selection {
        Selection::All => Selection::Target(target),
        other => other,
    });
    if summary.begin.is_none() {
        summary = meter.ui_summary(selection);
    }
    let begin = summary.begin.unwrap_or(0);
    let end = summary.end.unwrap_or(0);
    Some(encounter_window(meter, catalog, target, begin, end))
}
pub fn encounter_window(
    meter: &Meter,
    catalog: &Catalog,
    target: u64,
    begin: i64,
    end: i64,
) -> EncounterReport {
    let mut buffs: Vec<_> = meter
        .buffs
        .iter()
        .filter(|((actor, id), _)| *actor == target && catalog.hotdots.is_debuff_flag(*id))
        .map(|((actor, id), timeline)| {
            let hotdot = catalog.hotdots.get(*id);
            BuffRow {
                id: *id,
                name: hotdot.name.to_string(),
                icon: hotdot.icon.to_string(),
                tooltip: hotdot.tooltip.to_string(),
                duration: timeline.duration(begin, end, 0),
                interval: end - begin,
                caster_class: meter.buff_classes.get(&(*actor, *id)).copied().unwrap_or(0),
                stacks: timeline
                    .stacks(begin, end)
                    .into_iter()
                    .map(|stack| BuffStack {
                        stack,
                        count: timeline.count(begin, end, stack),
                        duration: timeline.duration(begin, end, stack),
                    })
                    .collect(),
            }
        })
        .collect();
    buffs.sort_by_key(|buff| buff.id);
    EncounterReport {
        target,
        name: meter
            .entities
            .get(target)
            .map(|entity| entity.name.clone())
            .unwrap_or_default(),
        begin,
        end,
        buffs,
    }
}
#[derive(Clone, Debug, Serialize)]
pub struct PlayerReport {
    pub player: PlayerSummary,
    pub begin: i64,
    pub end: i64,
    pub aggro_count: usize,
    pub groups: Vec<SkillGroup>,
    pub buffs: Vec<BuffRow>,
    pub dealt_count: usize,
    pub received_count: usize,
    pub dealt_types: [usize; 4],
    pub received_types: [usize; 4],
    pub dealt_begin: i64,
    pub received_begin: i64,
}
#[derive(Clone, Debug, Serialize)]
pub struct LogRow {
    pub hit: Hit,
    pub skill: String,
    pub icon: String,
    pub source: String,
    pub target: String,
}

pub fn player(
    meter: &Meter,
    catalog: &Catalog,
    key: PlayerKey,
    selection: Selection,
) -> Option<PlayerReport> {
    let summary = meter.ui_summary(selection);
    let player = summary
        .players
        .into_iter()
        .find(|player| player.key == key)?;
    let begin = summary.begin.unwrap_or(0);
    let end = summary.end.unwrap_or(0);
    let healer = matches!(player.class, 7 | 8);
    let mut variants = BTreeMap::new();
    let range = aggregate::bounds(&meter.hits, selection);
    for hit in meter
        .hits
        .iter()
        .filter(|hit| begin <= hit.time && hit.time <= end)
    {
        let include = match hit.kind() {
            DamageKind::Damage => {
                hit.source_player() == Some(key) && aggregate::selected(hit, selection, range)
            }
            DamageKind::Counter => hit.source_player() == Some(key),
            _ => {
                if healer {
                    hit.source_player() == Some(key)
                } else {
                    hit.target_player() == Some(key)
                }
            }
        };
        if !include {
            continue;
        }
        if !hit.periodic() && hit.source_player().is_none() {
            continue;
        }
        let row = variants
            .entry((hit.kind(), hit.skill, hit.periodic(), hit.pet(), hit.source))
            .or_insert_with(|| {
                let (name, detail, icon) = label(meter, catalog, hit);
                SkillRow {
                    id: hit.skill,
                    name,
                    detail,
                    icon,
                    periodic: hit.periodic(),
                    kind: hit.kind(),
                    pet: hit.pet(),
                    stats: Totals::default(),
                }
            });
        row.stats.add(hit);
    }
    let mut groups = BTreeMap::new();
    for row in variants.into_values() {
        let name = remove_level(&row.name);
        let group = groups
            .entry((row.kind, name.clone()))
            .or_insert_with(|| SkillGroup {
                name,
                kind: row.kind,
                stats: Totals::default(),
                variants: Vec::new(),
            });
        merge(&mut group.stats, &row.stats);
        group.variants.push(row);
    }
    let mut groups: Vec<_> = groups.into_values().collect();
    groups.sort_by(|a, b| {
        a.kind
            .cmp(&b.kind)
            .then(b.stats.amount.cmp(&a.stats.amount))
            .then(a.name.cmp(&b.name))
    });
    let mut buffs = Vec::new();
    let mut aggro_count = 0;
    for entity in meter
        .entities
        .all()
        .filter(|entity| entity.player() == Some(key))
    {
        if let Selection::Target(boss) | Selection::TimedTarget(boss) = selection {
            aggro_count += meter
                .aggro
                .get(&(boss, entity.id))
                .map_or(0, |timeline| timeline.count(begin, end, 0));
        }
        let personal_begin = player.damage.begin.unwrap_or(0);
        let personal_end = player.damage.end.unwrap_or(0);
        for ((actor, id), timeline) in &meter.buffs {
            if *actor != entity.id {
                continue;
            }
            let duration = timeline.duration(personal_begin, personal_end, 0);
            if duration <= 0 {
                continue;
            }
            if !catalog.hotdots.is_buff_flag(*id) {
                continue;
            }
            let hotdot = catalog.hotdots.get(*id);
            buffs.push(BuffRow {
                id: *id,
                name: hotdot.name.to_string(),
                icon: hotdot.icon.to_string(),
                tooltip: hotdot.tooltip.to_string(),
                duration,
                interval: personal_end - personal_begin,
                caster_class: meter.buff_classes.get(&(*actor, *id)).copied().unwrap_or(0),
                stacks: timeline
                    .stacks(personal_begin, personal_end)
                    .into_iter()
                    .map(|stack| BuffStack {
                        stack,
                        count: timeline.count(personal_begin, personal_end, stack),
                        duration: timeline.duration(personal_begin, personal_end, stack),
                    })
                    .collect(),
            });
        }
    }
    buffs.sort_by_key(|buff| buff.id);
    let dealt_count = meter
        .hits
        .iter()
        .filter(|hit| in_log(hit, key, selection, begin, end, false))
        .count();
    let received_count = meter
        .hits
        .iter()
        .filter(|hit| in_log(hit, key, selection, begin, end, true))
        .count();
    let mut dealt_types = [0; 4];
    let mut received_types = [0; 4];
    let mut dealt_begin = i64::MAX;
    let mut received_begin = i64::MAX;
    for hit in &meter.hits {
        if in_log(hit, key, selection, begin, end, false) {
            dealt_types[hit.kind() as usize] += 1;
            dealt_begin = dealt_begin.min(hit.time);
        }
        if in_log(hit, key, selection, begin, end, true) {
            received_types[hit.kind() as usize] += 1;
            received_begin = received_begin.min(hit.time);
        }
    }
    Some(PlayerReport {
        player,
        begin,
        end,
        aggro_count,
        groups,
        buffs,
        dealt_count,
        received_count,
        dealt_types,
        received_types,
        dealt_begin: if dealt_begin == i64::MAX {
            0
        } else {
            dealt_begin
        },
        received_begin: if received_begin == i64::MAX {
            0
        } else {
            received_begin
        },
    })
}
fn in_log(
    hit: &Hit,
    key: PlayerKey,
    selection: Selection,
    begin: i64,
    end: i64,
    received: bool,
) -> bool {
    begin <= hit.time
        && hit.time <= end
        && if received {
            hit.target_player() == Some(key)
        } else {
            hit.source_player() == Some(key)
                && match selection {
                    Selection::Target(target) => hit.target == target,
                    _ => true,
                }
        }
}
/// Return only the visible log rows. The UI need not clone a full fight each frame.
pub fn logs(
    meter: &Meter,
    catalog: &Catalog,
    key: PlayerKey,
    selection: Selection,
    received: bool,
    offset: usize,
    limit: usize,
    mask: u8,
) -> Vec<LogRow> {
    let summary = meter.summary(selection);
    let begin = summary.begin.unwrap_or(0);
    let end = summary.end.unwrap_or(0);
    let mut hits: Vec<_> = meter
        .hits
        .iter()
        .enumerate()
        .filter(|(_, hit)| {
            in_log(hit, key, selection, begin, end, received) && mask & (1 << hit.kind() as u8) != 0
        })
        .collect();
    hits.sort_by(|(ai, a), (bi, b)| b.time.cmp(&a.time).then(ai.cmp(bi)));
    hits.into_iter()
        .skip(offset)
        .take(limit.min(1000))
        .map(|(_, hit)| LogRow {
            hit: *hit,
            skill: if !hit.periodic() && hit.source_player().is_none() {
                hit.skill.to_string()
            } else {
                label(meter, catalog, hit).0
            },
            icon: label(meter, catalog, hit).2,
            source: meter
                .entities
                .get(hit.source)
                .map(|entity| entity.name.clone())
                .unwrap_or_else(|| "Unknown".into()),
            target: meter
                .entities
                .get(hit.target)
                .map(|entity| entity.name.clone())
                .unwrap_or_else(|| "Unknown".into()),
        })
        .collect()
}
fn label(meter: &Meter, catalog: &Catalog, hit: &Hit) -> (String, String, String) {
    if hit.periodic() {
        let hotdot = catalog.hotdots.get(hit.skill);
        return (hotdot.name.to_string(), String::new(), hotdot.icon.to_string());
    }
    let skill = meter
        .entities
        .get(hit.source)
        .and_then(|entity| catalog.skill_for_template(entity.template, hit.skill));
    if let Some(skill) = skill {
        return (
            skill.name.to_string(),
            format!(
                "{}{}",
                if skill.chained { "[C] " } else { "" },
                skill.detail
            ),
            skill.icon.to_string(),
        );
    }
    let name = hit
        .pet()
        .and_then(|pet| catalog.npcs.get(&pet))
        .map(|npc| npc.name.to_string())
        .unwrap_or_else(|| "Unknown".into());
    (name, String::new(), String::new())
}
fn merge(into: &mut Totals, value: &Totals) {
    into.amount += value.amount;
    into.critical_amount += value.critical_amount;
    into.hits += value.hits;
    into.critical_hits += value.critical_hits;
    into.direct_hits += value.direct_hits;
    into.direct_critical_hits += value.direct_critical_hits;
    into.begin = into.begin.into_iter().chain(value.begin).min();
    into.end = into.end.into_iter().chain(value.end).max();
    into.back_amount += value.back_amount;
    into.front_amount += value.front_amount;
    into.side_amount += value.side_amount;
    into.periodic_amount += value.periodic_amount;
    into.pet_amount += value.pet_amount;
    into.highest_critical = into.highest_critical.max(value.highest_critical);
    into.highest_normal = into.highest_normal.max(value.highest_normal);
    into.lowest_critical = into
        .lowest_critical
        .into_iter()
        .chain(value.lowest_critical)
        .min();
    into.lowest_normal = into
        .lowest_normal
        .into_iter()
        .chain(value.lowest_normal)
        .min();
}
