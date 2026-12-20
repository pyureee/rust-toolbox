use toolbox_meter::settings::Settings;
#[test]
fn original_nested_settings_and_upgrades_preserve_native_choices() {
    let Some(source) = toolbox_core::test_env::reference_path(
        "mods/shinra-meter-asura/resources/config/window.xml",
    ) else {
        return;
    };
    let original = Settings::import_window_xml(&std::fs::read_to_string(source).unwrap()).unwrap();
    assert!(original.advanced.debuffs.visible);
    assert!(!original.advanced.boss_gauge.visible);
    assert!(original.advanced.rich_character);
    assert_eq!(original.advanced.graph.cma_seconds, 10);
    let updated = Settings::upgrade_missing_sections(
        serde_json::json!({"scale":1.7,"appearance":{"self_color":4294901760u32}}),
        &original,
    )
    .unwrap();
    assert_eq!(updated.scale, 1.7);
    assert_eq!(updated.appearance.self_color, 4294901760);
    assert!(updated.advanced.rich_character);
    let updated = Settings::upgrade_missing_sections(
        serde_json::json!({"advanced":{"rich_character":false,"graph":{"cma_seconds":5}}}),
        &original,
    )
    .unwrap();
    assert!(!updated.advanced.rich_character);
    assert_eq!(updated.advanced.graph.cma_seconds, 5);
}
