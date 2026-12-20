use toolbox_meter::{presentation, settings::Settings};
#[test]
fn displayed_numbers_and_timers_match_installed_asura_formatter() {
    let Some(data) = toolbox_core::test_env::meter_reference_json("format-vectors.json") else {
        return;
    };
    for v in data["values"].as_array().unwrap() {
        let amount = i128::from(v["amount"].as_i64().unwrap());
        let korean = v["locale"] == "ko-KR";
        let thin = v["thin"].as_bool().unwrap();
        assert_eq!(
            presentation::format_value(amount, korean, thin),
            v["formatted"].as_str().unwrap(),
            "{amount}, ko={korean}, thin={thin}"
        );
    }
    for v in data["times"].as_array().unwrap() {
        assert_eq!(
            presentation::time_span(v["ticks"].as_i64().unwrap()),
            v["formatted"].as_str().unwrap()
        );
    }
}
#[test]
fn appearance_migration_keeps_source_geometry_opacity_and_metrics() {
    let Some(path) = toolbox_core::test_env::reference_path(
        "mods/shinra-meter-asura/resources/config/window.xml",
    ) else {
        return;
    };
    let text = std::fs::read_to_string(path).unwrap();
    let settings = Settings::import_window_xml(&text).unwrap();
    assert_eq!(settings.appearance.main_opacity, 0.89);
    assert_eq!(settings.appearance.detail_opacity, 0.9);
    assert_eq!(
        settings.appearance.tank_metrics[2],
        presentation::Metric::CritRate
    );
    assert_eq!(
        settings.appearance.tank_metrics[3],
        presentation::Metric::Damage
    );
    assert_eq!(
        settings.appearance.tank_metrics[4],
        presentation::Metric::Deaths
    );
    assert_eq!(settings.appearance.x, 2275.3);
}
