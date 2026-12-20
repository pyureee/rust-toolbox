//! Source CopyPaste placeholder expansion; presentation measurement is injected.
use crate::{
    aggregate::Selection, catalog::Catalog, combat::Meter, hotkeys::CopyPreset, presentation as p,
};
use std::collections::BTreeMap;
pub struct Output {
    pub game: String,
    pub clipboard: String,
}
pub fn format(
    meter: &Meter,
    catalog: &Catalog,
    selection: Selection,
    preset: &CopyPreset,
    server: &str,
    aggro_timer: bool,
    align: bool,
    measure: impl Fn(&str) -> f64,
) -> Output {
    let summary = meter.ui_summary(selection);
    let (begin, end) = summary.begin.zip(summary.end).unwrap_or((0, 0));
    let interval = end - begin;
    let target = match selection {
        Selection::Target(id) | Selection::TimedTarget(id) => Some(id),
        _ => None,
    };
    let pct = |duration: i64| {
        format!(
            "{:.1}%",
            if interval == 0 {
                0.
            } else {
                duration as f64 * 100. / interval as f64
            }
        )
    };
    let mut players: Vec<_> = summary
        .players
        .iter()
        .filter(|player| player.damage.amount != 0)
        .collect();
    players.sort_by(|a, b| {
        let order = match preset.order_by.as_str() {
            "name" => a.name.cmp(&b.name),
            "damage_received" => a.damage_received.amount.cmp(&b.damage_received.amount),
            "hits_received" => a.damage_received.hits.cmp(&b.damage_received.hits),
            "deaths" => a.deaths.cmp(&b.deaths),
            "death_duration" => a.death_ticks.cmp(&b.death_ticks),
            "crit_rate" => a
                .damage
                .source_crit_rate()
                .total_cmp(&b.damage.source_crit_rate()),
            _ => a.damage.amount.cmp(&b.damage.amount),
        };
        if preset.descending {
            order.reverse()
        } else {
            order
        }
    });
    let debuffs = |class: Option<u8>, full: bool| {
        let mut rows: Vec<_> = meter
            .buffs
            .iter()
            .filter(|((actor, id), timeline)| {
                Some(*actor) == target
                    && *id != 8888888
                    && timeline.duration(begin, end, 0) > 0
                    && class
                        .is_none_or(|class| meter.buff_classes.get(&(*actor, *id)) == Some(&class))
            })
            .collect();
        rows.sort_by_key(|(_, timeline)| std::cmp::Reverse(timeline.duration(begin, end, -1)));
        rows.into_iter()
            .map(|((_, id), timeline)| {
                let data = catalog.hotdots.get(*id);
                let stack = timeline.max_stack(begin, end);
                let name = format!(
                    "{}{}",
                    data.short_name,
                    if stack > 1 {
                        format!("({stack})")
                    } else {
                        String::new()
                    }
                );
                if full {
                    format!(
                        "{name} {} ({}) ",
                        pct(timeline.duration(begin, end, -1)),
                        p::clock(timeline.duration(begin, end, -1))
                    )
                } else {
                    format!("{name} {}", pct(timeline.duration(begin, end, 0)))
                }
            })
            .collect::<Vec<_>>()
            .join(" | ")
    };
    let enrage = target
        .and_then(|id| meter.buffs.get(&(id, 8888888)))
        .map_or(0, |timeline| timeline.duration(begin, end, 0));
    let seconds = end / 10_000_000 - begin / 10_000_000;
    let mut shell = format!("{}{{body}}{}", preset.header, preset.footer);
    for (key, value) in [
        (
            "encounter",
            target
                .and_then(|id| meter.entities.get(id))
                .map(|entity| entity.name.clone())
                .unwrap_or_default(),
        ),
        (
            "timer",
            format!(
                "{}: {}",
                if aggro_timer { "Aggro" } else { "First hit" },
                p::clock(seconds * 10_000_000)
            ),
        ),
        (
            "partyDps",
            format!(
                "{}/s",
                p::format_value(
                    if seconds > 0 {
                        summary.total_damage / i128::from(seconds)
                    } else {
                        0
                    },
                    false,
                    false
                )
            ),
        ),
        ("enrage", pct(enrage)),
        ("debuff_list", debuffs(None, true)),
        ("debuff_list_p", debuffs(None, false)),
    ] {
        shell = shell.replace(&format!("{{{key}}}"), &value);
    }
    let truncate = |text: &str| {
        if preset.limit_name_length == 0 {
            text.to_owned()
        } else {
            text.chars().take(preset.limit_name_length).collect()
        }
    };
    let mut rows = Vec::new();
    for player in players {
        let actor = meter
            .entities
            .all()
            .find(|entity| entity.player() == Some(player.key));
        let id = actor.map_or(0, |entity| entity.id);
        let slaying = meter
            .buffs
            .get(&(id, 8888889))
            .map_or(0, |timeline| timeline.duration(begin, end, 0));
        let aggro = target.and_then(|boss| meter.aggro.get(&(boss, id)));
        let mut values = BTreeMap::new();
        let class = p::class_name(player.class);
        for (key, value) in [
            ("slaying", pct(slaying)),
            (
                "dps",
                format!(
                    "{}/s",
                    p::format_value(
                        p::per_second(player.damage.amount, player.damage.interval()),
                        false,
                        false
                    )
                ),
            ),
            (
                "global_dps",
                format!(
                    "{}/s",
                    p::format_value(p::per_second(player.damage.amount, interval), false, false)
                ),
            ),
            (
                "interval",
                format!("{}s", player.damage.interval() / 10_000_000),
            ),
            (
                "damage_dealt",
                p::format_value(player.damage.amount, false, false),
            ),
            ("class", class.into()),
            ("class_trim", class.chars().take(4).collect()),
            ("classId", player.class.to_string()),
            ("fullname", truncate(&format!("{server} : {}", player.name))),
            ("name", truncate(&player.name)),
            ("deaths", player.deaths.to_string()),
            ("death_duration", p::clock(player.death_ticks)),
            (
                "aggro",
                aggro
                    .map_or(0, |timeline| timeline.count(begin, end, 0))
                    .to_string(),
            ),
            ("aggro_duration", p::clock(player.aggro_ticks)),
            (
                "damage_percentage",
                format!(
                    "{}%",
                    if summary.total_damage == 0 {
                        0
                    } else {
                        player.damage.amount * 100 / summary.total_damage
                    }
                ),
            ),
            (
                "crit_rate",
                format!("{:.0}%", player.damage.source_crit_rate()),
            ),
            (
                "crit_damage_rate",
                format!("{:.0}%", player.damage.source_crit_damage_rate()),
            ),
            (
                "crit_rate_heal",
                format!("{:.0}%", player.healing.source_crit_rate()),
            ),
            (
                "biggest_crit",
                p::format_value(player.damage.highest_critical.into(), false, false),
            ),
            (
                "damage_received",
                p::format_value(player.damage_received.amount, false, false),
            ),
            (
                "hits_received",
                p::format_value(player.damage_received.hits.into(), false, false),
            ),
            ("debuff_list", debuffs(Some(player.class), true)),
            ("debuff_list_p", debuffs(Some(player.class), false)),
        ] {
            values.insert(format!("{{{key}}}"), value);
        }
        let template = if summary.total_damage != 0
            && (player.damage.amount * 100 / summary.total_damage) as f64
                >= preset.low_dps_threshold
        {
            &preset.content
        } else {
            &preset.low_dps_content
        };
        rows.push((template.clone(), values));
    }
    let aligned = align && (preset.content.contains('\\') || preset.low_dps_content.contains('\\'));
    let mut widths = BTreeMap::<String, f64>::new();
    let mut lengths = BTreeMap::<String, usize>::new();
    for (_, values) in &rows {
        for (key, value) in values {
            widths
                .entry(key.clone())
                .and_modify(|width| *width = width.max(measure(value)))
                .or_insert_with(|| measure(value));
            lengths
                .entry(key.clone())
                .and_modify(|length| *length = (*length).max(value.encode_utf16().count()))
                .or_insert_with(|| value.encode_utf16().count());
        }
    }
    let (mut game, mut clipboard) = (String::new(), String::new());
    for (template, values) in rows {
        let (mut g, mut c) = (template.clone(), template);
        for (key, value) in values {
            let (mut gv, mut cv) = (value.clone(), value.clone());
            if aligned {
                while gv.len() < 4096 && measure(&gv) < widths[&key] {
                    gv.push(' ');
                }
                let count = lengths[&key].saturating_sub(value.encode_utf16().count());
                cv.push_str(&" ".repeat(count));
            }
            g = g.replace(&key, &gv);
            c = c.replace(&key, &cv);
        }
        game.push_str(&g);
        clipboard.push_str(&c);
    }
    let normalize = |mut text: String| {
        for (from, to) in [(" )", ") "), (" ]", "] "), (" \\", "\\")] {
            while text.contains(from) {
                text = text.replace(from, to);
            }
        }
        text
    };
    Output {
        game: normalize(shell.replace("{body}", &game)),
        clipboard: normalize(shell.replace("{body}", &clipboard)).replace('\\', "\r\n"),
    }
}
