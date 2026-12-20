use toolbox_meter::{
    abnormality::{HotDot, HotDots},
    catalog::Catalog,
};
#[test]
fn all_installed_hotdot_metadata_matches_original_constructor_and_duplicate_effect_rules() {
    let Some(path) = toolbox_core::test_env::reference_path(
        "mods/shinra-meter-asura/resources/data",
    ) else {
        return;
    };
    let catalog = Catalog::load_region(&path, "EU-EN").unwrap();
    let Some(fixture) = toolbox_core::test_env::meter_reference_json("hotdot-vectors.json") else {
        return;
    };
    let records: Vec<HotDot> = serde_json::from_value(fixture["records"].clone()).unwrap();
    assert_eq!(catalog.hotdots.entries.len(), records.len());
    for expected in records {
        assert_eq!(
            *catalog.hotdots.get(expected.id),
            expected,
            "ID {}",
            expected.id
        );
    }
}
#[test]
fn unknown_dot_and_special_hidden_gunner_stack_metadata_follow_source() {
    let mut values = HotDots::default();
    let unknown = values.get(123456789);
    assert_eq!(unknown.name, "Unknown DOT");
    assert_eq!(unknown.hp, -1.);
    assert!(!unknown.buff);
    assert!(unknown.hpmp && unknown.show);
    values.load_tsv("10152050\tStackCounter\tBuff\tTrue\tswch\t1000\t0\t1\tStack\t\t\ttext\ticon\ticon\tFalse\n").unwrap();
    assert!(values.get(10152050).show);
}
