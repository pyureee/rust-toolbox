use serde_json::Value;
use std::sync::Arc;
use toolbox_core::{Dispatch, PaddingTable, ProtocolCatalog};
use toolbox_native::{
    battle::{
        events::{self, Event},
        notify::Styling,
    },
    const_data,
};
#[test]
fn condition_matrix_preserves_bigint_rounding_strict_types_and_rewarn_boundaries() {
    use toolbox_native::battle::{events::Match, state::State};
    let Some(reference) =
        toolbox_native::test_env::docs_json("native-battle-conditions-reference.json")
    else {
        return;
    };
    assert_eq!(reference["cases"].as_array().unwrap().len(), 8424);
    for (index, case) in reference["cases"].as_array().unwrap().iter().enumerate() {
        let compiled = Event::compile(&case["data"]);
        if case["error"] == true {
            assert!(
                compiled.is_err(),
                "Condition should reject at {index}: {case}"
            );
            continue;
        }
        let event = compiled.unwrap_or_else(|error| panic!("Condition {index}: {case}: {error:#}"));
        let abnormal = case["domain"] == "abnormal";
        let mut state = State::default();
        state.me = 111;
        state.entity(111).combat = case["combat"].as_bool().unwrap();
        state.entity(111).target = Some(999);
        state.entity(999).enraged = case["enraged"].as_bool().unwrap();
        let key = if abnormal { 111 } else { 100100 };
        let last = case["last"].as_i64().unwrap();
        event.last.lock().unwrap().insert(
            key,
            if abnormal {
                Match::Integer(i128::from(last))
            } else {
                Match::Number(last as f64)
            },
        );
        if abnormal {
            let info = state.abnormal(111, 300);
            let field = |name: &str| {
                case["info"][name]
                    .as_str()
                    .map(|text| text.parse::<i128>().unwrap())
            };
            info.added = field("added");
            info.refreshed = field("refreshed");
            info.removed = field("removed");
            info.expires = field("expires");
            info.stacks = case["info"]["stacks"].as_u64().map(|v| v as u32);
        } else {
            state.skill(100100).expires = case["info"]["expires"].as_f64();
        }
        let actual = event
            .check(
                &mut state,
                if abnormal { 111 } else { 0 },
                case["now"].as_u64().unwrap(),
            )
            .map(|(_, _, matched)| matched);
        let expected = if case["value"].is_null() {
            None
        } else if abnormal {
            Some(Match::Integer(
                case["value"].as_str().unwrap().parse().unwrap(),
            ))
        } else {
            Some(Match::Number(case["value"].as_f64().unwrap()))
        };
        assert_eq!(actual, expected, "Condition matrix at {index}: {case}");
    }
}
#[test]
fn all_installed_notification_configs_are_data_only_and_every_event_compiles() {
    let Some(reference) =
        toolbox_native::test_env::docs_json("native-battle-source-assets.json")
    else {
        return;
    };
    let Some(root) =
        toolbox_native::test_env::reference_path("mods/battle-notify-update/config")
    else {
        return;
    };
    let mut count = 0;
    for (name, expected) in reference["configs"].as_object().unwrap() {
        let actual =
            const_data::literal(&std::fs::read_to_string(root.join(format!("{name}.js"))).unwrap())
                .unwrap_or_else(|error| panic!("Config {name}: {error:#}"));
        assert_eq!(&actual, expected, "Battle config {name}");
        if name != "common_styling" {
            for event in events::list(Some(&actual))
                .into_iter()
                .filter(|event| !event.is_null())
            {
                Event::compile(&event).unwrap_or_else(|error| panic!("{name}: {event}: {error:#}"));
            }
        }
        count += 1;
    }
    assert_eq!(count, 15);
    for code in [
        "module.exports=[Date.now()]",
        "module.exports='x'; run()",
        "module.exports = require('fs')",
    ] {
        assert!(const_data::literal(code).is_err());
    }
    assert!(const_data::object("module.exports=[]").is_err());
    assert!(const_data::object("module.exports='style'").is_err());
}
#[test]
fn every_color_routing_override_and_warning_matches_source_packets() {
    let Some(reference) =
        toolbox_native::test_env::docs_json("native-battle-notify-reference.json")
    else {
        return;
    };
    let Some(source) = toolbox_native::test_env::reference_dir() else {
        return;
    };
    let catalog = Arc::new(ProtocolCatalog::load(&source.join("data"), "pc", 100).unwrap());
    let padding = Arc::new(PaddingTable::default());
    let mut dispatch = Dispatch::new(catalog, padding, 376012, 100, 2, "pc", true);
    let mut styling = Styling::default();
    for (index, case) in reference["cases"].as_array().unwrap().iter().enumerate() {
        let warnings = if let Some(text) = case["styling"].as_str() {
            styling.set(text)
        } else {
            styling
                .send(&mut dispatch, case["message"].as_str().unwrap())
                .unwrap()
        };
        let expected: Vec<_> = case["warnings"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap().strip_prefix("Error: ").unwrap())
            .collect();
        assert_eq!(warnings, expected, "Warnings at {index}");
        let sent: Vec<String> = dispatch
            .emitted_packets
            .drain(..)
            .map(|packet| packet.data.iter().map(|b| format!("{b:02x}")).collect())
            .collect();
        assert_eq!(
            serde_json::json!(sent),
            case["sent"],
            "Routing at {index}: {case}"
        );
    }
}
