use toolbox_meter::{
    catalog::Catalog,
    combat::{Meter, SkillHit},
    document::{self, ContextData},
    entity::{Entity, Kind, PlayerKey},
    events::{Evaluator, Rules, Signal},
    UNIX_EPOCH_TICKS,
};
fn setup() -> (Meter, Catalog) {
    let mut meter = Meter::default();
    for (id, class) in [(1, 2), (2, 7)] {
        let mut entity = Entity::new(
            id,
            format!("Player{id}"),
            Kind::Player {
                key: PlayerKey {
                    server: 500,
                    player: id as u32,
                },
                class,
                party: true,
            },
        );
        entity.template = 10100 + class as u32;
        meter.spawn(entity);
    }
    let mut boss = Entity::new(
        10,
        "Boss",
        Kind::Npc {
            zone: 100,
            template: 1,
            boss: true,
        },
    );
    boss.hp = 1000;
    boss.max_hp = 2000;
    meter.spawn(boss);
    meter.me = Some(1);
    let mut catalog = Catalog::default();
    catalog.monsters("<Zones><Zone id=\"100\" name=\"Area\"><Monster id=\"1\" name=\"Boss\" isBoss=\"true\" hp=\"2000\"/></Zone></Zones>",false).unwrap();
    catalog
        .skill_tsv("100\tCommon\tCommon\tLancer\tHit I\tFalse\t\ticon\n")
        .unwrap();
    (meter, catalog)
}
#[test]
fn json_schema_and_native_archives_keep_amounts_and_roundtrip() {
    let (mut meter, catalog) = setup();
    for (time, amount) in [(1, 9007199254740993), (36, 100)] {
        meter
            .skill_hit(SkillHit {
                time: UNIX_EPOCH_TICKS + time * 1_000_000,
                source: 1,
                owner: 0,
                target: 10,
                amount,
                skill: 100,
                flags: 0,
                critical: true,
            })
            .unwrap();
    }
    let fight = document::snapshot(
        &meter,
        &catalog,
        10,
        &ContextData {
            server_name: "Asura".into(),
            meter_version: "native-test".into(),
        },
    )
    .unwrap();
    assert_eq!(
        fight.record["players"][0]["dealtSkillLog"][0]["amount"],
        "9007199254740993"
    );
    assert_eq!(fight.record["fightDuration"], "3");
    assert!(fight.record["players"][0].get("guild").is_none());
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("report.7z");
    toolbox_meter::files::json7z(&fight, &path).unwrap();
    let out = temp.path().join("unpacked");
    sevenz_rust::decompress_file(&path, &out).unwrap();
    let decoded: serde_json::Value =
        serde_json::from_slice(&std::fs::read(out.join("report.json")).unwrap()).unwrap();
    assert_eq!(decoded, fight.record);
    let xlsx = temp.path().join("report.xlsx");
    toolbox_meter::files::xlsx(&fight, &xlsx, temp.path()).unwrap();
    let mut zip = zip::ZipArchive::new(std::fs::File::open(xlsx).unwrap()).unwrap();
    let mut xml = String::new();
    use std::io::Read;
    zip.by_name("xl/workbook.xml")
        .unwrap()
        .read_to_string(&mut xml)
        .unwrap();
    assert!(xml.contains("Details") && xml.contains("Boss"));
    assert!(zip.by_name("xl/charts/chart1.xml").is_ok());
}
#[test]
fn original_rules_roundtrip_and_added_removed_triggers_are_filtered() {
    let resources: serde_json::Value =
        serde_json::from_str(include_str!("../assets/locales/en.json")).unwrap();
    for (key, value) in resources.as_object().unwrap() {
        if key.starts_with("events_") {
            let rules = Rules::parse(value.as_str().unwrap()).unwrap();
            let again = Rules::parse(&rules.to_xml()).unwrap();
            assert_eq!(
                serde_json::to_value(&rules).unwrap(),
                serde_json::to_value(again).unwrap(),
                "{key}"
            );
        }
    }
    let (mut meter, catalog) = setup();
    let rules=Rules::parse("<events><abnormality target=\"Self\" trigger=\"Added\"><abnormalities><abnormality>200701</abnormality></abnormalities><actions><notify><balloon title_text=\"{player_name}\" body_text=\"{abnormality_name}\" display_time=\"3000\"/></notify></actions></abnormality></events>").unwrap();
    let mut evaluator = Evaluator::new(rules);
    let signals = [Signal::Abnormal {
        target: 1,
        id: 200701,
        stack: 1,
        added: true,
    }];
    let notices = evaluator.evaluate(&meter, &catalog, &signals, UNIX_EPOCH_TICKS, true, false);
    assert_eq!(notices.len(), 1);
    assert_eq!(notices[0].title, "Player1");
    assert!(evaluator
        .evaluate(&meter, &catalog, &signals, UNIX_EPOCH_TICKS, false, false)
        .is_empty());
    meter.life(1, false, UNIX_EPOCH_TICKS);
    assert!(evaluator
        .evaluate(&meter, &catalog, &signals, UNIX_EPOCH_TICKS, true, false)
        .is_empty());
}

#[test]
fn evaluator_handles_afk_ingame_toggle_multi_id_and_crystalbind_types() {
    let (mut meter, mut catalog) = setup();
    // Register a timed buff with CrystalBind (237) and Food (70221) in catalog hotdots.
    catalog
        .hotdots
        .load_tsv(
            "70221\tPower\tBuff\ttrue\tabs\t3600000\t0\t10\tFood Buff\tFood\tFood\tFood tooltip\ticon_food\ticon_food\ttrue\n\
             4030\tAttack\tBuff\ttrue\tabs\t900000\t0\t1\tNostrum A\tNostrumA\t\t\t\ticon_nos\ttrue\n\
             4031\tAttack\tBuff\ttrue\tabs\t900000\t0\t1\tNostrum B\tNostrumB\t\t\t\ticon_nos\ttrue\n\
             5001\tCrystalBind\tBuff\ttrue\tswch\t3600000\t0\t0\tComplete Crystalbind\tCCB\t\t\t\ticon_cb\ttrue\n",
        )
        .unwrap();
    // Put boss in combat (0 < hp < max_hp is true in setup(): 1000 / 2000).
    let xml = "<events>
        <common_afk priority=\"0\">
            <actions><notify><balloon title_text=\"{afk_title}\" body_text=\"{afk_body}\" display_time=\"3000\"/></notify></actions>
        </common_afk>
        <abnormality active=\"true\" ingame=\"true\" remaining_seconds_before_trigger=\"20\" rewarn_timeout_seconds=\"40\" trigger=\"MissingDuringFight\" target=\"Self\">
            <abnormalities><abnormality>4030</abnormality><abnormality>4031</abnormality></abnormalities>
            <actions><notify><balloon title_text=\"Nostrum\" body_text=\"{time_left}\" display_time=\"3000\"/></notify></actions>
        </abnormality>
        <abnormality active=\"true\" ingame=\"true\" remaining_seconds_before_trigger=\"1000\" rewarn_timeout_seconds=\"40\" trigger=\"MissingDuringFight\" target=\"Self\">
            <abnormalities><abnormality>CrystalBind</abnormality><abnormality>CCrystalBind</abnormality></abnormalities>
            <actions><notify><balloon title_text=\"{abnormality_name}\" body_text=\"{time_left}\" display_time=\"3000\"/></notify></actions>
        </abnormality>
        <abnormality active=\"true\" ingame=\"true\" remaining_seconds_before_trigger=\"30\" rewarn_timeout_seconds=\"40\" trigger=\"Ending\" target=\"Self\">
            <abnormalities><abnormality>70221</abnormality></abnormalities>
            <actions><notify><balloon title_text=\"Food\" body_text=\"{time_left}\" display_time=\"3000\"/></notify></actions>
        </abnormality>
    </events>";
    let rules = Rules::parse(xml).unwrap();
    let mut evaluator = Evaluator::new(rules);
    let now = UNIX_EPOCH_TICKS + 100_000_000;

    // Without show_afk_events_ingame, AFK does not fire while focused.
    let afk_signal = [Signal::Afk {
        title: "Whisper: Ally".into(),
        body: "hi".into(),
    }];
    // Activate Nostrum 4031 with 30s left and CrystalBind 5001 infinite so only Ending (missing Food) won't fire.
    meter.buff(1, 4031, 1, 1, Some(300_000_000), now);
    meter.buff(1, 5001, 1, 1, None, now);
    let hidden = evaluator.evaluate_with_options(&meter, &catalog, &afk_signal, now + 10_000_000, true, false, false);
    assert!(hidden.is_empty(), "Unexpected notices: {hidden:?}");

    // With show_afk_events_ingame=true, AFK fires even while focused.
    let shown = evaluator.evaluate_with_options(&meter, &catalog, &afk_signal, now + 10_000_000, true, false, true);
    assert_eq!(shown.len(), 1);
    assert_eq!(shown[0].title, "Whisper: Ally");
    assert_eq!(shown[0].whisper, "hi");
    // Only a whisper brings its text along.
    let ready = [Signal::Afk { title: "Combat ready check".into(), body: "Combat ready check".into() }];
    let shown = evaluator.evaluate_with_options(&meter, &catalog, &ready, now + 10_000_000, true, false, true);
    assert_eq!(shown[0].whisper, "");

    // Food with 10s remaining (< 30s) triggers Ending with formatted hh:mm:ss time_left.
    meter.buff(1, 70221, 1, 1, Some(200_000_000), now);
    let ending = evaluator.evaluate_with_options(&meter, &catalog, &[], now + 100_000_000, true, false, false);
    assert_eq!(ending.len(), 1);
    assert_eq!(ending[0].title, "Food");
    assert_eq!(ending[0].body, "00:00:10");

    // End CrystalBind -> CrystalBind rule triggers after rewarn (40s > 20s => immediate).
    meter.end_buff(1, 5001, now + 101_000_000);
    let missing_cb = evaluator.evaluate_with_options(&meter, &catalog, &[], now + 102_000_000, true, false, false);
    assert!(missing_cb.iter().any(|n| n.title == "CrystalBind missing" && n.body == "0"));
}

#[test]
fn document_skill_log_uploader_and_xlsx_options_match_asura() {
    let (mut meter, mut catalog) = setup();
    catalog
        .skill_tsv("200\tCommon\tCommon\tLancer\tShield Counter\tFalse\t\ticon\n")
        .unwrap();
    catalog
        .hotdots
        .load_tsv("600\tEndurance\tDebuff\tFalse\tperc\t30000\t0\t0.9\tDebuff\t\t\ttext\ticon\ticon\tTrue\n")
        .unwrap();
    let t0 = UNIX_EPOCH_TICKS + 10_000_000;
    meter
        .skill_hit(SkillHit {
            time: t0 + 1_000_000,
            source: 1,
            owner: 0,
            target: 10,
            amount: 12_000,
            skill: 100,
            flags: 0,
            critical: true,
        })
        .unwrap();
    meter.cast(1, 0, 100, t0 + 2_000_000);
    meter.cast(1, 0, 200, t0 + 5_000_000);
    meter.buff(10, 600, 1, 1, Some(300_000_000), t0 + 2_000_000);
    meter
        .skill_hit(SkillHit {
            time: t0 + 20_000_000,
            source: 1,
            owner: 0,
            target: 10,
            amount: 4_000,
            skill: 100,
            flags: 0,
            critical: false,
        })
        .unwrap();
    let fight = document::snapshot(
        &meter,
        &catalog,
        10,
        &ContextData {
            server_name: "Asura".into(),
            meter_version: "native-test".into(),
        },
    )
    .unwrap();
    assert_eq!(fight.base["uploader"], "0");
    let skill_log = fight.base["members"][0]["skillLog"]
        .as_array()
        .expect("members[0].skillLog array");
    assert!(skill_log
        .iter()
        .any(|entry| entry["skillId"] == "100" && entry["skillCasts"] == "1"));
    assert!(skill_log
        .iter()
        .any(|entry| entry["skillId"] == "200" && entry["skillCasts"] == "1"));

    let temp = tempfile::tempdir().unwrap();
    let xlsx = temp.path().join("custom_cma.xlsx");
    toolbox_meter::files::xlsx_with_options(&fight, &xlsx, temp.path(), 5).unwrap();
    let mut zip = zip::ZipArchive::new(std::fs::File::open(xlsx).unwrap()).unwrap();
    use std::io::Read;
    let mut combined = String::new();
    for i in 0..zip.len() {
        let mut entry = zip.by_index(i).unwrap();
        if entry.name().is_ok_and(|name| name.ends_with(".xml")) {
            let mut text = String::new();
            let _ = entry.read_to_string(&mut text);
            combined.push_str(&text);
        }
    }
    assert!(combined.contains("5s CMA DPS"));
    assert!(combined.contains("Debuff %"));
    assert!(combined.contains("Min crit"));
    assert!(combined.contains("Casts"));
    assert!(combined.contains("Shield Counter"));
}

#[test]
fn upload_percentage_fields_use_whole_integers_without_decimals() {
    let (mut meter, mut catalog) = setup();
    catalog
        .skill_tsv("200\tCommon\tCommon\tLancer\tSpring Attack\tFalse\t\ticon\n")
        .unwrap();
    let t0 = UNIX_EPOCH_TICKS + 10_000_000;
    // Skill 100: 2 of 3 hits crit (66.67% -> "66"), 1000 of 3000 total damage (33.33% -> "33")
    // Skill 200: 1 of 3 hits crit (33.33% -> "33"), 2000 of 3000 total damage (66.67% -> "66")
    // Player 1 overall: 3 of 6 hits crit (50%), 3000 of 4500 party damage (66.67% -> "66")
    for (offset, source, skill, amount, critical) in [
        (1, 1, 100, 400, true),
        (2, 1, 100, 400, true),
        (3, 1, 100, 200, false),
        (4, 1, 200, 1000, true),
        (5, 1, 200, 500, false),
        (6, 1, 200, 500, false),
        (20, 2, 100, 1500, true),
    ] {
        meter
            .skill_hit(SkillHit {
                time: t0 + offset * 1_000_000,
                source,
                owner: 0,
                target: 10,
                amount,
                skill,
                flags: 0,
                critical,
            })
            .unwrap();
    }
    let fight = document::snapshot(
        &meter,
        &catalog,
        10,
        &ContextData {
            server_name: "Asura".into(),
            meter_version: "native-test".into(),
        },
    )
    .unwrap();
    let p1 = &fight.base["members"][0];
    assert_eq!(p1["playerTotalDamagePercentage"], "66");
    assert_eq!(p1["playerAverageCritRate"], "50");
    let skill_log = p1["skillLog"].as_array().unwrap();
    let s100 = skill_log.iter().find(|s| s["skillId"] == "100").unwrap();
    let s200 = skill_log.iter().find(|s| s["skillId"] == "200").unwrap();
    assert_eq!(s100["skillCritRate"], "66");
    assert_eq!(s100["skillDamagePercent"], "33");
    assert_eq!(s200["skillCritRate"], "33");
    assert_eq!(s200["skillDamagePercent"], "66");
    for field in [
        p1["playerTotalDamagePercentage"].as_str().unwrap(),
        p1["playerAverageCritRate"].as_str().unwrap(),
        s100["skillCritRate"].as_str().unwrap(),
        s100["skillDamagePercent"].as_str().unwrap(),
        s200["skillCritRate"].as_str().unwrap(),
        s200["skillDamagePercent"].as_str().unwrap(),
    ] {
        assert!(!field.contains('.'), "Unexpected decimal in {field}");
    }
}

#[test]
fn every_shipped_alert_rule_file_can_be_read() {
    let folder = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../release/modules/shinra-meter-asura/resources/config/events");
    let mut files = 0;
    for entry in std::fs::read_dir(folder).unwrap() {
        let path = entry.unwrap().path();
        let text = std::fs::read_to_string(&path).unwrap();
        let rules = Rules::parse(&text).unwrap_or_else(|error| panic!("{}: {error:#}", path.display()));
        let written = Rules::parse(&rules.to_xml()).unwrap();
        assert_eq!(written.rules.len(), rules.rules.len(), "{}", path.display());
        println!("{}: {} rules", path.file_name().unwrap().to_string_lossy(), rules.rules.len());
        files += 1;
    }
    assert_eq!(files, 14);
    let rules = Rules::parse("<events><!-- off -- <common_afk/> --><common_afk/></events>").unwrap();
    assert_eq!(rules.rules.len(), 1);
}

#[test]
fn timed_alerts_need_combat_and_know_every_id_of_a_buff() {
    let (mut meter, catalog) = setup();
    let rule = |id: &str, target: &str, left: u32| {
        Rules::parse(&format!(
            "<events><abnormality out_of_combat=\"true\" target=\"{target}\" trigger=\"MissingDuringFight\" remaining_seconds_before_trigger=\"{left}\" rewarn_timeout_seconds=\"25\"><abnormalities>{id}</abnormalities><actions><notify><balloon title_text=\"Missing\"/></notify></actions></abnormality></events>"
        ))
        .unwrap()
    };
    let now = UNIX_EPOCH_TICKS + 100_000_000;
    let warns = |meter: &toolbox_meter::combat::Meter, rules: &Rules| {
        !Evaluator::new(rules.clone()).evaluate(meter, &catalog, &[], now, true, false).is_empty()
    };
    let old = rule("<abnormality>4031</abnormality>", "Self", 20);
    assert!(warns(&meter, &old), "In a fight without the buff");

    // Out of combat, even when the rule asks for it.
    meter.in_combat = Some(false);
    assert!(!warns(&meter, &old));
    meter.in_combat = Some(true);
    assert!(warns(&meter, &old));
    let boss = meter.entities.all().find(|entity| entity.is_boss()).unwrap().id;
    let hp = std::mem::replace(&mut meter.entities.get_mut(boss).unwrap().hp, 0);
    assert!(!warns(&meter, &old), "No boss is being fought");
    meter.entities.get_mut(boss).unwrap().hp = hp;

    // Another nostrum counts, until it runs out. An unrelated buff does not.
    meter.buff(1, 4830, 1, 1, None, now);
    assert!(warns(&meter, &old));
    meter.buff(1, 6060, 1, 1, Some(100_000_000), now);
    assert!(warns(&meter, &old), "10 seconds left is less than 20");
    meter.buff(1, 6060, 1, 1, Some(18_000_000_000), now);
    assert!(!warns(&meter, &old));

    // The stack count still matters for the id in the rule, not for the one that is full at once.
    let cut = rule("<abnormality stack=\"13\">101300</abnormality>", "Self", 5);
    meter.buff(1, 101300, 1, 5, None, now);
    assert!(warns(&meter, &cut));
    meter.buff(1, 101301, 1, 1, None, now);
    assert!(!warns(&meter, &cut));

    // Boss debuffs of another tank.
    let endurance = rule("<abnormality>200302</abnormality>", "Boss", 0);
    assert!(warns(&meter, &endurance));
    meter.buff(boss, 101210, 1, 1, Some(150_000_000), now);
    assert!(!warns(&meter, &endurance));
}
