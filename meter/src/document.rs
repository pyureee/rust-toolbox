//! Original JsonData/EncounterBase wire schema and local export snapshot.
use crate::{
    aggregate::{Selection, Summary},
    catalog::Catalog,
    combat::{DamageKind, Hit, Meter},
    entity::{Kind, PlayerKey},
    report::{self, PlayerReport},
    UNIX_EPOCH_TICKS,
};
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ContextData {
    pub server_name: String,
    pub meter_version: String,
}
impl Default for ContextData {
    fn default() -> Self {
        Self {
            server_name: String::new(),
            meter_version: env!("CARGO_PKG_VERSION").into(),
        }
    }
}
#[derive(Clone, Serialize)]
pub struct Fight {
    pub boss: String,
    pub area: String,
    pub zone: u32,
    pub template: u32,
    pub target: u64,
    pub begin: i64,
    pub end: i64,
    pub summary: Summary,
    pub record: Value,
    pub base: Value,
    pub reports: Vec<PlayerReport>,
    pub hits: Vec<Hit>,
}
pub fn snapshot(
    meter: &Meter,
    catalog: &Catalog,
    target: u64,
    context: &ContextData,
) -> Result<Fight> {
    let entity = meter
        .entities
        .get(target)
        .context("Boss encounter is unavailable")?;
    let Kind::Npc {
        zone,
        template,
        boss: true,
    } = entity.kind
    else {
        anyhow::bail!("Select a boss encounter first")
    };
    let summary = meter.ui_summary(Selection::Target(target));
    let (begin, end) = summary
        .begin
        .zip(summary.end)
        .context("Encounter has no damage")?;
    let interval = end - begin;
    anyhow::ensure!(
        interval >= 10_000_000 && summary.total_damage != 0,
        "Encounter must contain at least one second of damage"
    );
    let window = Selection::Window { begin, end };
    let all = meter.summary(window);
    let hits: Vec<_> = meter
        .hits
        .iter()
        .filter(|hit| begin <= hit.time && hit.time <= end)
        .copied()
        .collect();
    let server = |key: PlayerKey| {
        if context.server_name.is_empty() {
            key.server.to_string()
        } else {
            context.server_name.clone()
        }
    };
    let mut entries = Vec::new();
    for participant in &all.players {
        let key = participant.key;
        let Some(actor) = meter
            .entities
            .all()
            .find(|entity| entity.player() == Some(key))
        else {
            continue;
        };
        let dealt = summary.players.iter().find(|player| player.key == key);
        let amount = dealt.map_or(0, |player| player.damage.amount);
        let rate = dealt.map_or(0., |player| player.damage.source_crit_rate());
        let class = crate::presentation::class_name(participant.class);
        let mut member = json!({
            "playerId": key.player,
            "playerServerId": key.server,
            "playerName": participant.name,
            "playerServer": server(key),
            "playerClass": class,
            "aggro": (participant.aggro_ticks * 100 / interval).to_string(),
            "playerAverageCritRate": (rate as u64).to_string(),
            "playerDeathDuration": (participant.death_ticks / 10_000_000).to_string(),
            "playerDeaths": participant.deaths.to_string(),
            "playerDps": (amount * 10_000_000 / i128::from(interval)).to_string(),
            "playerTotalDamage": amount.to_string(),
            "playerTotalDamagePercentage": (amount * 100 / summary.total_damage).to_string(),
        });
        if !actor.guild.trim().is_empty() {
            member["guild"] = json!(actor.guild);
        }
        if matches!(participant.class, 7 | 8) {
            member["healCrit"] =
                json!((participant.healing.source_crit_rate() as u64).to_string());
        }
        let aggro = meter
            .aggro
            .get(&(target, actor.id))
            .map_or(0, |value| value.duration(begin, end, 0));
        member["aggro"] = json!((aggro * 100 / interval).to_string());
        let mut ordered: Vec<_> = hits
            .iter()
            .filter(|hit| hit.source_player() == Some(key))
            .collect();
        ordered.sort_by_key(|hit| hit.time);
        let raw_skill_log: Vec<_> = ordered.iter().map(|hit| skill(hit, begin, false)).collect();
        let mut received: Vec<_> = hits
            .iter()
            .filter(|hit| hit.target_player() == Some(key))
            .collect();
        received.sort_by_key(|hit| hit.time);
        let mut record = member.clone();
        record["entityId"] = json!(actor.id.to_string());
        record["templateId"] = json!(actor.template);
        record["dealtSkillLog"] = json!(raw_skill_log);
        record["receivedSkillLog"] = json!(received
            .iter()
            .map(|hit| skill(hit, begin, true))
            .collect::<Vec<_>>());
        let abnormal: Vec<_> = meter
            .buffs
            .iter()
            .filter(|((owner, id), _)| *owner == actor.id && catalog.hotdots.is_buff_flag(*id))
            .flat_map(|((_, id), timeline)| spans(*id, timeline, begin, end))
            .collect();
        record["abnormals"] = json!(abnormal);
        let (buff_uptime, buff_detail) = uptimes(meter, catalog, actor.id, begin, end, false);
        member["buffUptime"] = buff_uptime;
        member["buffDetail"] = buff_detail;
        let target_report = report::player(meter, catalog, key, Selection::Target(target));
        let skill_source = target_report
            .as_ref()
            .cloned()
            .or_else(|| report::player(meter, catalog, key, window));
        let mut counters: Vec<_> = skill_source
            .as_ref()
            .map(|rep| {
                rep.groups
                    .iter()
                    .filter(|group| group.kind == DamageKind::Counter && group.stats.hits > 0)
                    .map(|group| {
                        (
                            group.name.clone(),
                            group.variants.first().map(|row| row.id).unwrap_or(0),
                            group.stats.hits,
                            false,
                        )
                    })
                    .collect()
            })
            .unwrap_or_default();
        counters.sort_by_key(|(_, _, casts, _)| std::cmp::Reverse(*casts));
        let mut agg_skill_log = Vec::new();
        if let Some(rep) = &skill_source {
            for group in rep
                .groups
                .iter()
                .filter(|group| group.kind == DamageKind::Damage && group.stats.amount > 0)
            {
                let hits_count = group.stats.hits;
                let crits = group.stats.critical_hits;
                let whites = hits_count.saturating_sub(crits);
                let avg_crit = if crits == 0 {
                    0
                } else {
                    (group.stats.critical_amount as f64 / crits as f64).round() as i128
                };
                let avg_white = if whites == 0 {
                    0
                } else {
                    ((group.stats.amount - group.stats.critical_amount) as f64 / whites as f64)
                        .round() as i128
                };
                let crit_rate = if hits_count == 0 {
                    0
                } else {
                    u128::from(crits) * 100 / u128::from(hits_count)
                };
                let dmg_pct = group.stats.amount * 100 / amount.max(1);
                let skill_id = group.variants.first().map(|row| row.id).unwrap_or(0);
                let mut item = json!({
                    "skillAverageCrit": avg_crit.to_string(),
                    "skillAverageWhite": avg_white.to_string(),
                    "skillCritRate": crit_rate.to_string(),
                    "skillDamagePercent": dmg_pct.to_string(),
                    "skillHighestCrit": group.stats.highest_critical.to_string(),
                    "skillHits": hits_count.to_string(),
                    "skillId": skill_id.to_string(),
                    "skillLowestCrit": group.stats.lowest_critical.unwrap_or(0).to_string(),
                    "skillTotalDamage": group.stats.amount.to_string(),
                    "skillTotalCritDamage": group.stats.critical_amount.to_string(),
                });
                if let Some((_, _, casts, used)) = counters
                    .iter_mut()
                    .find(|(cname, _, _, used)| !*used && *cname == group.name)
                {
                    *used = true;
                    item["skillCasts"] = json!(casts.to_string());
                }
                agg_skill_log.push(item);
            }
        }
        for (_, cid, casts, used) in counters {
            if !used && casts > 0 {
                agg_skill_log.push(json!({
                    "skillId": cid.to_string(),
                    "skillCasts": casts.to_string(),
                }));
            }
        }
        member["skillLog"] = json!(agg_skill_log);
        entries.push((
            amount,
            meter.me == Some(actor.id),
            member,
            record,
            target_report,
        ));
    }
    entries.sort_by_key(|(amount, _, _, _, _)| std::cmp::Reverse(*amount));
    let mut uploader_index = None;
    let mut players = Vec::with_capacity(entries.len());
    let mut members = Vec::with_capacity(entries.len());
    let mut reports = Vec::new();
    for (idx, (_, is_me, member, record, target_report)) in entries.into_iter().enumerate() {
        if is_me {
            uploader_index = Some(idx.to_string());
        }
        members.push(member);
        players.push(record);
        if let Some(report) = target_report {
            reports.push(report);
        }
    }
    let mut mobs = Vec::new();
    let involved: std::collections::HashSet<_> = hits.iter().flat_map(|hit| [hit.source, hit.target]).collect();
    for actor in meter.entities.all() {
        let Kind::Npc { zone, template, .. } = actor.kind else {
            continue;
        };
        if !involved.contains(&actor.id) {
            continue;
        }
        let abnormal: Vec<_> = meter
            .buffs
            .iter()
            .filter(|((owner, id), _)| *owner == actor.id && catalog.hotdots.is_debuff_flag(*id))
            .flat_map(|((_, id), timeline)| spans(*id, timeline, begin, end))
            .collect();
        mobs.push(json!({"entityId":actor.id.to_string(),"huntingZoneId":zone,"templateId":template,"abnormals":abnormal}));
    }
    mobs.sort_by_key(|value| value["entityId"].as_str().unwrap_or("").to_owned());
    let epoch = (end - UNIX_EPOCH_TICKS) / 10_000_000;
    let party_dps = (summary.total_damage * 10_000_000 / i128::from(interval)).to_string();
    let duration = (interval / 10_000_000).to_string();
    let record = json!({"areaId":zone.to_string(),"bossId":template.to_string(),"encounterUnixEpoch":epoch.to_string(),"fightDuration":duration,"meterVersion":context.meter_version,"partyDps":party_dps,"mobs":mobs,"players":players});
    let (debuff_uptime, debuff_detail) = uptimes(meter, catalog, target, begin, end, true);
    let mut base = json!({"areaId":zone.to_string(),"bossId":template.to_string(),"encounterUnixEpoch":epoch,"fightDuration":duration,"meterName":"ShinraMeter","meterVersion":context.meter_version,"partyDps":party_dps,"members":members,"debuffUptime":debuff_uptime,"debuffDetail":debuff_detail});
    if let Some(uploader) = uploader_index {
        base["uploader"] = Value::String(uploader);
    }
    Ok(Fight {
        boss: entity.name.clone(),
        area: catalog.npc_area(zone, template).into_owned(),
        zone,
        template,
        target,
        begin,
        end,
        summary,
        record,
        base,
        reports,
        hits,
    })
}
fn skill(hit: &Hit, begin: i64, received: bool) -> Value {
    let mut value = json!({"time":((hit.time-begin)/10000)as i32,"type":match hit.kind(){DamageKind::Damage=>1,DamageKind::Heal=>2,DamageKind::Mana=>3,DamageKind::Counter=>4},"crit":hit.critical(),"dot":hit.periodic(),"skillId":hit.skill,"amount":hit.amount.to_string()});
    let actor = if received { hit.source } else { hit.target };
    if actor != u64::MAX {
        value[if received { "source" } else { "target" }] = json!(actor.to_string());
    }
    value
}
fn spans(id: u32, timeline: &crate::intervals::Timeline, begin: i64, end: i64) -> Vec<Value> {
    timeline.clipped(begin,end).intervals().iter().map(|span|json!({"id":id,"start":((span.begin-begin)/10000)as i32,"end":((span.end-begin)/10000)as i32,"stack":span.stack})).collect()
}
fn uptimes(
    meter: &Meter,
    catalog: &Catalog,
    actor: u64,
    begin: i64,
    end: i64,
    npc: bool,
) -> (Value, Value) {
    let interval = end - begin;
    let mut rows: Vec<_> = meter
        .buffs
        .iter()
        .filter(|((owner, id), _)| {
            *owner == actor
                && if npc {
                    catalog.hotdots.is_debuff_flag(*id)
                } else {
                    catalog.hotdots.is_buff_flag(*id)
                }
        })
        .collect();
    rows.sort_by_key(|(_, timeline)| std::cmp::Reverse(timeline.duration(begin, end, 0)));
    let mut uptime = Vec::new();
    let mut detail = Vec::new();
    for ((_, id), timeline) in rows {
        let percent = timeline.duration(begin, end, 0) * 100 / interval;
        if percent == 0 {
            continue;
        }
        uptime.push(json!({"Key":id.to_string(),"Value":percent.to_string()}));
        let mut stacks = vec![json!([0, percent])];
        let levels = timeline.stacks(begin, end);
        if levels.iter().copied().max() != Some(1) {
            for stack in levels {
                let p = timeline.duration(begin, end, stack) * 100 / interval;
                if p != 0 {
                    stacks.push(json!([stack, p]));
                }
            }
        }
        detail.push(json!([id, stacks]));
    }
    (json!(uptime), json!(detail))
}
