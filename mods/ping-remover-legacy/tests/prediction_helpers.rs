use serde_json::{json, Value};
use toolbox_mod_ping_remover_legacy::prediction::{
    hardcoded::Context,
    history::History,
    settings::{merge, FileSettings},
};
#[test]
fn hardcoded_class_overrides_and_settings_merges_match_the_source() {
    let Some(data) =
        toolbox_native::test_env::docs_json("native-prediction-helper-reference.json")
    else {
        return;
    };
    for case in data["mergeCases"].as_array().unwrap() {
        assert_eq!(
            merge(case.get("original"), case.get("current"), case.get("disk")),
            case.get("result").cloned(),
            "{case}"
        );
    }
    for case in data["policies"].as_array().unwrap() {
        let context = Context {
            job: case["job"].as_u64().unwrap() as u32,
            active_skill: case["active_skill"].as_u64().unwrap() as u32,
            stamina: case["stamina"].as_f64().unwrap(),
            warrior_buff: case["warrior_buff"].as_bool().unwrap(),
            notimeline: case["notimeline"].as_bool().unwrap(),
        };
        let skill = case["skill"].as_u64().unwrap() as u32;
        let length = context
            .animation_length(skill)
            .map(|value| json!(value as i64))
            .unwrap_or(Value::Null);
        assert_eq!(
            json!({"animation_length":length,"skill_delay":context.skill_delay(skill),"supported":context.supported(skill),"retry_count":context.retry_count(skill),"retry_delay":context.retry_delay(skill),"allow_future_retry":context.allow_future_retry(skill),"cast_override":context.cast_override()}),
            case["result"],
            "job {} skill {skill}",
            context.job
        );
    }
    let mut history = History::new(3).unwrap();
    for i in 1..=5 {
        history.push(i);
        assert_eq!(
            json!(history.iter().copied().collect::<Vec<_>>()),
            data["history"][i - 1]
        );
    }
    history.clear();
    assert_eq!(history.len(), 0);
    assert!(History::<u32>::new(0).is_err());
}
#[test]
fn prediction_settings_preserve_external_edits_and_leave_malformed_files_intact() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("config.json");
    std::fs::write(
        &path,
        "\u{feff}{\"ninja_shima\":true,\"ninja_qa\":true,\"ninja_retry_policy\":false,\"ninja_transition_buffer\":{\"enabled\":false},\"ninja_load_reduce\":false,\"flatten_chain\":false,\"priest_entry_precast\":{\"enabled\":false},\"priest_divine_charge\":false,\"nested\":{\"a\":1,\"b\":1},\"custom\":\"keep\"}",
    )
    .unwrap();
    let settings = FileSettings::open(&path);
    assert!(settings.load_error.is_none());
    for removed in [
        "ninja_shima",
        "ninja_qa",
        "ninja_retry_policy",
        "ninja_transition_buffer",
        "ninja_load_reduce",
        "flatten_chain",
        "priest_entry_precast",
        "priest_divine_charge",
    ] {
        assert!(settings.data().get(removed).is_none(), "{removed}");
    }
    settings.mutate(|data| data["nested"]["a"] = json!(2));
    std::fs::write(
        &path,
        r#"{"nested":{"a":1,"b":3},"custom":"keep","external":4}"#,
    )
    .unwrap();
    settings.save().unwrap();
    let saved: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    assert_eq!(saved["nested"], json!({"a":2,"b":3}));
    assert_eq!(saved["external"], 4);
    assert_eq!(saved["custom"], "keep");
    std::fs::write(&path, b"{ broken config").unwrap();
    let settings = FileSettings::open(&path);
    assert!(settings.load_error.is_some());
    assert!(!settings.save().unwrap());
    assert_eq!(std::fs::read(&path).unwrap(), b"{ broken config");
}
