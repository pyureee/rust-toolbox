use serde_json::Value;
use toolbox_meter::{
    aggregate::Totals,
    geometry::{self, Angle, Position},
    intervals::Timeline,
};
fn vectors() -> Option<Value> {
    toolbox_core::test_env::meter_reference_json("leaf-vectors.json")
}
#[test]
fn hit_directions_match_all_648_installed_asura_vectors() {
    let Some(data) = vectors() else { return; };
    let vectors = data["geometry"].as_array().unwrap();
    assert_eq!(vectors.len(), 648);
    for (index, v) in vectors.iter().enumerate() {
        let source: Position = serde_json::from_value(v["source"].clone()).unwrap();
        let target: Position = serde_json::from_value(v["target"].clone()).unwrap();
        let heading = Angle(v["heading"].as_i64().unwrap() as i32);
        let facing = Angle(v["facing"].as_i64().unwrap() as i32);
        assert_eq!(
            u64::from(geometry::direction(source, heading, target, facing)),
            v["direction"].as_u64().unwrap(),
            "body direction vector {index}"
        );
        assert_eq!(
            u64::from(heading.projectile_direction(facing)),
            v["projectile"].as_u64().unwrap(),
            "projectile direction vector {index}"
        );
    }
}
#[test]
fn stack_timing_and_queries_match_the_original_leaf_class() {
    let Some(data) = vectors() else { return; };
    let mut timeline = Timeline::default();
    for (index, v) in data["intervals"].as_array().unwrap().iter().enumerate() {
        let input = &v["input"];
        let time = input["time"].as_i64().unwrap();
        match input["action"].as_str().unwrap() {
            "initial" | "start" => timeline.start(time, input["stack"].as_i64().unwrap() as i32),
            "end" => timeline.end(time),
            _ => unreachable!(),
        }
        assert_eq!(
            timeline.ended(),
            v["ended"].as_bool().unwrap(),
            "end state {index}"
        );
        assert_eq!(
            serde_json::to_value(timeline.intervals()).unwrap(),
            v["segments"],
            "segments {index}"
        );
        for q in v["queries"].as_array().unwrap() {
            let begin = q["begin"].as_i64().unwrap();
            let end = q["end"].as_i64().unwrap();
            let stack = q["stack"].as_i64().unwrap() as i32;
            assert_eq!(
                timeline.duration(begin, end, stack),
                q["duration"].as_i64().unwrap(),
                "duration step={index} range={begin}..{end} stack={stack}"
            );
            assert_eq!(
                timeline.count(begin, end, stack) as u64,
                q["count"].as_u64().unwrap(),
                "count {index}"
            );
            assert_eq!(
                i64::from(timeline.max_stack(begin, end)),
                q["maximum"].as_i64().unwrap()
            );
            assert_eq!(
                serde_json::to_value(timeline.stacks(begin, end)).unwrap(),
                q["stacks"]
            );
        }
    }
}
#[test]
fn player_crit_rates_keep_original_integer_division() {
    let Some(data) = vectors() else { return; };
    for v in data["rates"].as_array().unwrap() {
        let total = Totals {
            amount: i128::from(v["amount"].as_i64().unwrap()),
            critical_amount: i128::from(v["critical_amount"].as_i64().unwrap()),
            direct_critical_hits: v["critical_hits"].as_u64().unwrap(),
            direct_hits: v["hits"].as_u64().unwrap(),
            begin: Some(100),
            end: Some(500),
            ..Totals::default()
        };
        assert_eq!(total.source_crit_rate(), v["crit_rate"].as_f64().unwrap());
        assert_eq!(
            total.source_crit_damage_rate(),
            v["crit_damage_rate"].as_f64().unwrap()
        );
        assert_eq!(total.interval(), v["interval"].as_i64().unwrap());
    }
}
