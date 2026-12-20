//! Offline, state-qualified timing comparison against the user's old PR log.
//! Never opens input hooks, sockets, a live client, or changes shipping settings.
use super::{
    skills::{overrides, table},
    test_support::Rig,
};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

struct Row<'a> {
    line: usize,
    time: u64,
    kind: &'a str,
    body: &'a str,
}
fn rows(text: &str) -> Vec<Row<'_>> {
    text.lines()
        .enumerate()
        .map(|(line, text)| {
            let parts: Vec<_> = text.splitn(5, ']').collect();
            assert_eq!(parts.len(), 5, "Malformed log line {}", line + 1);
            Row {
                line: line + 1,
                time: parts[2].trim_start_matches('[').parse().unwrap(),
                kind: parts[3].trim_start_matches('['),
                body: parts[4].trim(),
            }
        })
        .collect()
}
fn field<'a>(body: &'a str, name: &str) -> Option<&'a str> {
    body.split_whitespace()
        .find_map(|token| token.strip_prefix(&format!("{name}:")))
}
fn number(body: &str, name: &str) -> f64 {
    field(body, name)
        .unwrap_or_else(|| panic!("Missing {name} in {body}"))
        .parse()
        .unwrap()
}
fn canonical(value: Value) -> Value {
    match value {
        Value::Object(values) => {
            let sorted: BTreeMap<_, _> = values
                .into_iter()
                .map(|(key, value)| (key, canonical(value)))
                .collect();
            Value::Object(sorted.into_iter().collect())
        }
        Value::Array(values) => Value::Array(values.into_iter().map(canonical).collect()),
        Value::Number(number) => {
            if let Some(n) = number
                .as_f64()
                .filter(|n| n.is_finite() && n.fract() == 0. && n.abs() < 9007199254740991.)
            {
                json!(n as i64)
            } else {
                Value::Number(number)
            }
        }
        value => value,
    }
}
fn sha(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

#[test]
fn recorded_ninja_burn_speed_and_animation_values_match_native_evaluator() {
    let text = include_str!("../../tests/fixtures/pr-burn.txt");
    let rows = rows(text);
    assert_eq!(rows.len(), 400);
    assert!(!rows
        .iter()
        .any(|row| matches!(row.kind, "S_LOGIN" | "S_PLAYER_STAT_UPDATE" | "STAT-UPDATE")));
    let Some(old_path) = crate::test_env::reference_path(
        "mods/ping-remover-legacy/skills/female/elin/Ninja.json",
    ) else {
        return;
    };
    let Some(native_path) = crate::test_env::release_path(
        "modules/ping-remover-legacy/skills/female/elin/Ninja.json",
    ) else {
        return;
    };
    let old_bytes = std::fs::read(&old_path).unwrap();
    let native_bytes = std::fs::read(&native_path).unwrap();
    let old_table = table::parse(&old_bytes).unwrap();
    let native_table = table::parse(&native_bytes).unwrap();
    let equivalent = canonical(old_table.clone()) == canonical(native_table.clone());
    assert!(
        equivalent,
        "Old reference and native Ninja tables differ semantically"
    );
    // Recover the baseline from a real server confirmation for a non-fixed,
    // unmodified normal skill. Do not use the predicted SPEED line as input.
    let baseline_row = rows
        .iter()
        .find(|row| {
            row.kind == "S_ACTION_STAGE"
                && row.body.starts_with("<-R")
                && number(row.body, "skill") == 141130.
        })
        .unwrap();
    assert!(native_table["141130"]["fixedSpeed"] != true);
    assert!(native_table["141130"].get("appliedEffects").is_none());
    let baseline = number(baseline_row.body, "speed");
    assert_eq!(baseline, 1.59);
    let Some(mut rig) = Rig::new(11) else { return; };
    rig.host
        .kernel
        .tables
        .replace(native_table, json!({}))
        .unwrap();
    overrides::apply(&rig.host.kernel.tables, 11, false).unwrap();
    // Only the total (159) is reconstructable. 105+54 is an explicit synthetic
    // split, not a claim that these two stat fields were recorded in burn.txt.
    rig.packet(
        "S_PLAYER_STAT_UPDATE",
        json!({"stamina":5000,"attackSpeed":105,"attackSpeedBonus":baseline*100.-105.}),
        false,
    );
    assert!((rig.host.kernel.library.player()["aspd"].as_f64().unwrap() - baseline).abs() < 1e-12);
    let first = rows[0].time;
    let mut speed_row = None;
    let mut predicted = None;
    let mut samples = Vec::new();
    let mut comparisons = 0;
    let mut max_speed_delta = 0f64;
    let mut max_duration_delta = 0f64;
    let mut abnormal_packets = 0;
    let mut emitted_checks = Vec::new();
    for row in &rows {
        rig.advance(row.time - first);
        if matches!(
            row.kind,
            "S_ABNORMALITY_BEGIN" | "S_ABNORMALITY_REFRESH" | "S_ABNORMALITY_END"
        ) {
            let mut event = json!({"target":111,"source":111,"id":number(row.body,"id") as u32});
            if row.kind != "S_ABNORMALITY_END" {
                event["duration"] = json!(number(row.body, "duration") as u64);
                event["stacks"] = json!(number(row.body, "stacks") as u32);
            }
            rig.packet(row.kind, event, row.body.starts_with("<-F"));
            abnormal_packets += 1;
        }
        if row.kind == "SPEED" {
            speed_row = Some(row);
        }
        if row.kind == "S_ACTION_STAGE" && row.body.starts_with("<-F") {
            let expected = speed_row
                .take()
                .expect("Predicted stage has no preceding speed vector");
            let skill = number(row.body, "skill") as u32;
            let stage = number(row.body, "stage") as usize;
            let (speed, duration) = rig
                .host
                .evaluate(|e| {
                    let speed = e.speed(skill)?;
                    let duration = e.animation_length(skill, stage, speed.real)?;
                    Ok((speed, duration))
                })
                .unwrap();
            for (label, actual) in [
                ("R", speed.real),
                ("S", speed.stage),
                ("P", speed.projectile),
                ("F", speed.fixed),
                ("NF", speed.not_fixed),
            ] {
                let delta = (actual - number(expected.body, label)).abs();
                max_speed_delta = max_speed_delta.max(delta);
                comparisons += 1;
                assert!(
                    delta < 1e-10,
                    "Skill {skill} {label}: native {actual} != recorded {}",
                    number(expected.body, label)
                );
            }
            let wire_delta = (speed.stage - number(row.body, "speed"))
                .abs()
                .max((speed.projectile - number(row.body, "ps")).abs());
            assert!(
                wire_delta < 0.00051,
                "Predicted wire speed differs for {skill}"
            );
            rig.dispatch.emitted_packets.clear();
            let host = rig.host.clone();
            host.evaluate(|e| {
                e.send_stage(
                    &mut rig.dispatch,
                    &host.kernel.library.packet,
                    skill,
                    false,
                    Some(stage as u32),
                    |_| Ok(()),
                )
            })
            .unwrap();
            assert_eq!(rig.dispatch.emitted_packets.len(), 1);
            let emitted = rig.dispatch.emitted_packets.pop().unwrap();
            assert!(!emitted.outgoing);
            let packet = rig
                .dispatch
                .parse_packet(
                    "S_ACTION_STAGE",
                    Some(
                        host.kernel
                            .library
                            .packet
                            .get("S_ACTION_STAGE", None)
                            .unwrap(),
                    ),
                    &emitted.data,
                )
                .unwrap();
            let packet = Value::Object(crate::game_model::packet(&packet));
            for (field, key) in [
                ("speed", "speed"),
                ("projectileSpeed", "ps"),
                ("effectScale", "es"),
            ] {
                let actual = packet[field].as_f64().unwrap();
                assert!(
                    (actual - number(row.body, key)).abs() < 0.00051,
                    "Serialized {field} differs for {skill}"
                );
            }
            emitted_checks.push(json!({"skill":skill,"speed":packet["speed"],"projectileSpeed":packet["projectileSpeed"],"effectScale":packet["effectScale"],"matches_recorded_precision":true}));
            predicted = Some((
                row,
                skill,
                stage,
                speed.value(),
                duration,
                rig.host.kernel.tables.info(skill).unwrap()["animLength"].clone(),
            ));
        }
        if row.kind == "EMULATION" && row.body.starts_with("Length for skill: ") {
            let (prediction, skill, stage, speed, duration, base) =
                predicted.take().expect("Length without predicted stage");
            let (recorded_skill, expected) = row
                .body
                .strip_prefix("Length for skill: ")
                .unwrap()
                .split_once(" is ")
                .unwrap();
            assert_eq!(recorded_skill, format!("{skill}({stage})"));
            let expected: f64 = expected.parse().unwrap();
            let delta = (duration - expected).abs();
            max_duration_delta = max_duration_delta.max(delta);
            assert!(
                delta < 1e-9,
                "Skill {skill} native length {duration} != old {expected}"
            );
            samples.push(json!({"old_line":prediction.line,"time":prediction.time,"skill":skill,"stage":stage,
                "speed":speed,"table_animation_ms":base,"old_duration_ms":expected,"rust_duration_ms":duration,"duration_delta_ms":delta}));
        }
    }
    assert_eq!(samples.len(), 10);
    assert_eq!(comparisons, 50);
    let mut confirmations = Vec::new();
    for sample in &samples {
        let skill = sample["skill"].as_u64().unwrap();
        let start = sample["time"].as_u64().unwrap();
        let server = rows
            .iter()
            .find(|row| {
                row.time >= start
                    && row.kind == "S_ACTION_STAGE"
                    && row.body.starts_with("<-R")
                    && number(row.body, "skill") as u64 == skill
            })
            .expect("Missing real confirmation");
        let stage = sample["speed"]["stage"].as_f64().unwrap();
        let projectile = sample["speed"]["projectile"].as_f64().unwrap();
        assert!((stage - number(server.body, "speed")).abs() < 0.00051);
        assert!((projectile - number(server.body, "ps")).abs() < 0.00051);
        confirmations.push(json!({"skill":skill,"predicted_time":start,"server_time":server.time,
            "confirmation_lag_ms":server.time-start,"server_speed":number(server.body,"speed"),"rust_speed":stage}));
    }
    // Sensitivity control: these results must really depend on the supplied
    // stats, while fixed-speed attacks continue to ignore that stat multiplier.
    rig.packet(
        "S_PLAYER_STAT_UPDATE",
        json!({"stamina":5000,"attackSpeed":105,"attackSpeedBonus":0}),
        false,
    );
    let (normal, fixed) = rig
        .host
        .evaluate(|e| Ok((e.speed(141130)?.real, e.speed(11230)?.real)))
        .unwrap();
    assert!((normal - 1.05).abs() < 1e-12);
    assert_eq!(fixed, 1.0);
    let report = json!({"log_sha256":sha(text.as_bytes()),"log_lines":rows.len(),"window_ms":rows.last().unwrap().time-first,
        "class":"Ninja","source_tables_semantically_equal":equivalent,"old_table_sha256":sha(&old_bytes),"native_table_sha256":sha(&native_bytes),
        "baseline":{"multiplier":baseline,"derived_from":"real server S_ACTION_STAGE 141130","source_line":baseline_row.line,
            "raw_attackSpeed_recorded":false,"raw_attackSpeedBonus_recorded":false,"synthetic_stat_seed":{"attackSpeed":105,"attackSpeedBonus":54}},
        "speed_components_compared":comparisons,"animation_durations_compared":samples.len(),"real_confirmations_compared":confirmations.len(),
        "abnormality_packets_replayed":abnormal_packets,"max_speed_delta":max_speed_delta,"max_duration_delta_ms":max_duration_delta,
        "samples":samples,"confirmations":confirmations,"serialized_stage_packets":emitted_checks,
        "sensitivity_control":{"seed":{"attackSpeed":105,"attackSpeedBonus":0},"normal_skill_speed":normal,"fixed_skill_speed":fixed},
        "scope":"Current native speed/animation evaluator and S_ACTION_STAGE serializer plus observed abnormality timeline; not a complete movement/chain/network replay",
        "limitations":["The rolling log begins mid-fight and omits login, raw stats, initial effects, glyphs and EP state.",
            "The initial stat total is reconstructed from a server-confirmed ordinary skill; it does not independently validate the raw stat normalization for the captured session.",
            "Skill selection, retry/cancel decisions, movement, omitted fields and wall-clock scheduling are not certified by this replay."]});
    let output = crate::test_env::docs_dir()
        .map(|d| d.join("pr-burn-replay"))
        .unwrap_or_else(|| std::env::temp_dir().join("pr-burn-replay"));
    std::fs::create_dir_all(&output).unwrap();
    std::fs::write(
        output.join("comparison.json"),
        serde_json::to_vec_pretty(&report).unwrap(),
    )
    .unwrap();
    println!("{}", serde_json::to_string_pretty(&report).unwrap());
}
