use toolbox_meter::{
    aggregate::Selection,
    catalog::{remove_level, Catalog},
    combat::{Meter, SkillHit},
    entity::{Entity, Kind, PlayerKey},
    report,
};
fn key(id: u32) -> PlayerKey {
    PlayerKey {
        server: 500,
        player: id,
    }
}
fn setup() -> (Meter, Catalog) {
    let mut meter = Meter::default();
    for (id, class) in [(1, 2), (2, 7), (3, 6)] {
        let mut entity = Entity::new(
            id,
            format!("Player{id}"),
            Kind::Player {
                key: key(id as u32),
                class,
                party: true,
            },
        );
        entity.template = 10100 + u32::from(class);
        meter.spawn(entity);
    }
    for id in [10, 11] {
        meter.spawn(Entity::new(
            id,
            "Target",
            Kind::Npc {
                zone: 1,
                template: id as u32,
                boss: id == 10,
            },
        ));
    }
    meter.me = Some(1);
    let mut catalog = Catalog::default();
    catalog.hotdots.load_tsv("500\tPower\tBuff\tTrue\tperc\t30000\t0\t1.1\tParty Buff\t\t\ttext\ticon\ticon\tTrue\n600\tEndurance\tDebuff\tFalse\tperc\t30000\t0\t0.9\tDebuff\t\t\ttext\ticon\ticon\tTrue\n").unwrap();
    catalog.skill_tsv("100\tCommon\tCommon\tLancer\tStrike I\tFalse\tfirst\ticon\n101\tCommon\tCommon\tLancer\tStrike II\tTrue\tsecond\ticon2\n200\tCommon\tCommon\tPriest\tHeal X\tFalse\t\theal\n300\tCommon\tCommon\tPriest\tSmite\tFalse\t\ticon\n").unwrap();
    (meter, catalog)
}
fn hit(
    meter: &mut Meter,
    source: u64,
    target: u64,
    skill: u32,
    amount: i64,
    time: i64,
    heal: bool,
) {
    meter
        .skill_hit(SkillHit {
            source,
            owner: 0,
            target,
            skill,
            amount,
            time,
            flags: if heal { 2 } else { 0 },
            critical: false,
        })
        .unwrap();
}
#[test]
fn source_detail_grouping_heal_perspective_and_counter_window_are_preserved() {
    let (mut meter, catalog) = setup();
    hit(&mut meter, 1, 10, 100, 100, 10_000_000, false);
    hit(&mut meter, 2, 10, 300, 10, 15_000_000, false);
    hit(&mut meter, 2, 1, 200, 50, 20_000_000, true);
    hit(&mut meter, 2, 3, 200, 60, 25_000_000, true);
    hit(&mut meter, 1, 11, 101, 900, 27_000_000, false);
    meter.cast(1, 0, 100, 28_000_000);
    hit(&mut meter, 1, 10, 101, 200, 30_000_000, false);
    let lancer = report::player(&meter, &catalog, key(1), Selection::Target(10)).unwrap();
    let damage = lancer
        .groups
        .iter()
        .find(|group| format!("{:?}", group.kind) == "Damage")
        .unwrap();
    assert_eq!(damage.name, "Strike");
    assert_eq!(damage.stats.amount, 300);
    assert_eq!(damage.variants.len(), 2);
    let heal = lancer
        .groups
        .iter()
        .find(|group| format!("{:?}", group.kind) == "Heal")
        .unwrap();
    assert_eq!(heal.stats.amount, 50);
    assert!(lancer
        .groups
        .iter()
        .any(|group| format!("{:?}", group.kind) == "Counter" && group.stats.hits == 1));
    let priest = report::player(&meter, &catalog, key(2), Selection::Target(10)).unwrap();
    let heal = priest
        .groups
        .iter()
        .find(|group| format!("{:?}", group.kind) == "Heal")
        .unwrap();
    assert_eq!(heal.stats.amount, 110);
    assert_eq!(lancer.dealt_count, 2);
    assert_eq!(lancer.received_count, 1);
    let received = report::logs(
        &meter,
        &catalog,
        key(1),
        Selection::Target(10),
        true,
        0,
        20,
        15,
    );
    assert_eq!(received[0].skill, "Heal X");
}
#[test]
fn roman_level_removal_and_buff_duration_use_personal_damage_interval() {
    assert_eq!(remove_level("Volley VIII Boom"), "Volley Boom");
    assert_eq!(remove_level("Strike II"), "Strike");
    assert_eq!(remove_level("Inside"), "Inside");
    let (mut meter, catalog) = setup();
    meter.buff(1, 500, 2, 1, None, 5_000_000);
    hit(&mut meter, 2, 10, 300, 100, 10_000_000, false);
    hit(&mut meter, 1, 10, 100, 100, 20_000_000, false);
    hit(&mut meter, 1, 10, 100, 100, 30_000_000, false);
    hit(&mut meter, 2, 10, 300, 100, 40_000_000, false);
    let report = report::player(&meter, &catalog, key(1), Selection::Target(10)).unwrap();
    assert_eq!(report.buffs[0].duration, 10_000_000);
    assert_eq!(report.buffs[0].interval, 10_000_000);
}
#[test]
fn boss_debuffs_use_encounter_bounds_and_keep_initial_caster_class_until_history_is_cleared() {
    let (mut meter, catalog) = setup();
    meter.buff(10, 600, 2, 1, None, 5_000_000);
    meter.buff(10, 500, 1, 1, None, 5_000_000);
    hit(&mut meter, 1, 10, 100, 100, 10_000_000, false);
    meter.end_buff(10, 600, 20_000_000);
    meter.buff(10, 600, 3, 2, None, 25_000_000);
    hit(&mut meter, 1, 10, 100, 100, 30_000_000, false);
    let report = report::encounter(&meter, &catalog, Selection::Target(10)).unwrap();
    assert_eq!(report.buffs.len(), 1);
    assert_eq!(report.buffs[0].id, 600);
    assert_eq!(report.buffs[0].duration, 15_000_000);
    assert_eq!(report.buffs[0].caster_class, 7);
    meter.end_buff(10, 600, 35_000_000);
    meter.clear_ended();
    meter.buff(10, 600, 3, 1, None, 40_000_000);
    assert_eq!(meter.buff_classes[&(10, 600)], 6);
}
