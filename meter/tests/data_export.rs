use toolbox_meter::{
    aggregate::Selection,
    catalog::Catalog,
    combat::{Meter, SkillHit},
    entity::{Entity, Kind, PlayerKey},
    export,
    settings::Settings,
};
#[test]
fn metadata_overrides_preserve_existing_hp_and_template_fallback_order() {
    let mut catalog = Catalog::default();
    catalog.monsters("<Zones><Zone id=\"1\" name=\"Zone\"><Monster id=\"7\" name=\"Old\" isBoss=\"true\" hp=\"12345\"/></Zone></Zones>",false).unwrap();
    catalog
        .monsters(
            "<Zones><Zone id=\"1\"><Monster id=\"7\" name=\"New\"/></Zone></Zones>",
            true,
        )
        .unwrap();
    let npc = catalog.npcs.get(&(1, 7)).unwrap();
    assert_eq!(npc.name, "New");
    assert_eq!(npc.max_hp, 12345);
    assert!(npc.boss);
    catalog.skill_tsv("10100\tCommon\tCommon\tLancer\tFallback\tFalse\t\ticon\n10100\tHuman\tMale\tLancer\tSpecific\tTrue\tchain\ticon2\n").unwrap();
    assert_eq!(
        catalog.skill_for_template(10102, 10100).unwrap().name,
        "Specific"
    );
    assert_eq!(
        catalog.skill_for_template(10202, 10100).unwrap().name,
        "Fallback"
    );
    catalog
        .skill_tsv("10100\tHuman\tMale\tLancer\tLater\tFalse\t\tx\n")
        .unwrap();
    assert_eq!(
        catalog.skill_for_template(10102, 10100).unwrap().name,
        "Specific"
    );
}
#[test]
fn actual_asura_monster_and_skill_labels_load_without_clr_or_sniffer() {
    let Some(path) = toolbox_core::test_env::reference_path(
        "mods/shinra-meter-asura/resources/data",
    ) else {
        return;
    };
    let catalog = Catalog::load_region(&path, "EU-EN").unwrap();
    assert!(catalog.npcs.len() > 1000);
    assert!(catalog.skills.len() > 1000);
    assert!(catalog.skill_for_template(10102, 10100).is_some());
}
#[test]
fn xml_settings_preserve_unknown_values_and_do_not_enable_an_updater() {
    let settings=Settings::import_window_xml("<window><autoupdate>true</autoupdate><scale>1.3</scale><partyonly>true</partyonly><only_bosses>true</only_bosses><click_throu>true</click_throu><number_of_players_displayed>8</number_of_players_displayed><custom>keep</custom></window>").unwrap();
    assert!(settings.combat.party_only && settings.combat.bosses_only && settings.click_through);
    assert_eq!(settings.shown_players, 8);
    assert_eq!(settings.legacy["custom"], "keep");
    assert!(!settings.legacy.contains_key("autoupdate"));
    assert!(Settings::import_window_xml("<window><scale>NaN</scale></window>").is_err());
}
#[test]
fn asura_rotation_export_is_stably_ordered_and_keeps_64bit_amount_as_text() {
    let mut meter = Meter::default();
    let key = PlayerKey {
        server: 500,
        player: 7,
    };
    meter.spawn(Entity::new(
        1,
        "Name, \"Quoted\"",
        Kind::Player {
            key,
            class: 2,
            party: true,
        },
    ));
    meter.spawn(Entity::new(
        10,
        "Boss",
        Kind::Npc {
            zone: 1,
            template: 7,
            boss: true,
        },
    ));
    for (time, skill, amount) in [
        (30_000, 3, 9007199254740993),
        (10_000, 1, 1),
        (10_000, 2, 2),
    ] {
        meter
            .skill_hit(SkillHit {
                time,
                skill,
                amount,
                source: 1,
                owner: 0,
                target: 10,
                flags: 0,
                critical: false,
            })
            .unwrap();
    }
    let log = export::rotation_for_server(
        "https://ENRAGEDON.test/upload",
        &meter.hits,
        key,
        Selection::All,
        10_000,
    )
    .unwrap();
    assert_eq!(
        log.iter().map(|hit| hit.skill_id).collect::<Vec<_>>(),
        [1, 2, 3]
    );
    assert_eq!(log[2].amount, "9007199254740993");
    assert_eq!(log[2].time, 2);
    assert!(
        export::rotation_for_server("https://other.test", &meter.hits, key, Selection::All, 0)
            .is_none()
    );
    let csv = export::csv(&meter.summary(Selection::All));
    assert!(csv.contains("\"Name, \"\"Quoted\"\"\""));
}
