use serde_json::Value;
#[test]
fn all_supported_fps_settings_versions_follow_the_source_migrator() {
    let Some(data) =
        toolbox_native::test_env::docs_json("native-fps-settings-reference.json")
    else {
        return;
    };
    assert_eq!(toolbox_native::fps::settings::defaults(), data["defaults"]);
    for case in data["cases"].as_array().unwrap() {
        assert_eq!(
            toolbox_native::fps::settings::migrate(
                case["version"].as_f64().unwrap(),
                19.0,
                case["initial"].clone()
            )
            .unwrap(),
            case["result"],
            "version {}",
            case["version"]
        );
    }
}
