use super::*;

const PLAYER_ID: u64 = 111;
const BOSS_ID: u64 = 9007199254740993;

fn seed_boss(fixture: &mut Fixture, zone: u32, template: u32) {
    let player = json!({
        "gameId": PLAYER_ID,
        "playerId": 1,
        "serverId": 1,
        "job": 3,
        "name": "Hero",
        "alive": true,
        "inCombat": true,
        "zone": zone,
        "loc": {"x": 100.0, "y": 200.0, "z": 30.0, "w": 0.0},
        "pos": {"x": 100.0, "y": 200.0, "z": 30.0, "w": 0.0}
    });
    let boss = json!({
        "gameId": BOSS_ID,
        "huntingZoneId": zone,
        "templateId": template,
        "loc": {"x": 100.0, "y": 200.0, "z": 30.0, "w": 0.0},
        "dest": {"x": 100.0, "y": 200.0, "z": 30.0},
        "stage": 0
    });
    fixture.engine.library.seed_guide_reference(player, boss);
}

fn dungeon_messages(fixture: &Fixture) -> Vec<String> {
    fixture
        .engine
        .context
        .lock()
        .unwrap()
        .core
        .test_packets
        .iter()
        .filter(|p| p["name"] == "S_DUNGEON_EVENT_MESSAGE")
        .filter_map(|p| p["data"]["message"].as_str().map(str::to_owned))
        .collect()
}

fn safe_markers(fixture: &Fixture) -> Vec<(String, String, f64)> {
    fixture
        .engine
        .context
        .lock()
        .unwrap()
        .core
        .test_packets
        .iter()
        .filter(|p| p["name"] == "S_SPAWN_BUILD_OBJECT")
        .filter_map(|p| {
            let owner = p["data"]["ownerName"].as_str()?;
            let msg = p["data"]["message"].as_str()?;
            let x = p["data"]["loc"]["x"].as_f64()?;
            let y = p["data"]["loc"]["y"].as_f64()?;
            Some((owner.to_owned(), msg.to_owned(), (x - 100.0).hypot(y - 200.0)))
        })
        .collect()
}

#[test]
fn regex_exec_parses_quest_balloon_and_dungeon_event_messages() {
    let Some(mut fixture) = Fixture::new("Asura") else { return; };
    fixture
        .engine
        .run(&mut fixture.dispatch, |ctx, host| {
            let qb = V::Regex(
                Arc::from("@(monsterBehavior|dungeon):(\\d+)"),
                Arc::from("g"),
            );
            let dm = V::Regex(Arc::from("@dungeon:(\\d+)"), Arc::from("g"));

            let qb_exec = ctx.get(host, qb, V::text("exec"))?;
            let dm_exec = ctx.get(host, dm, V::text("exec"))?;

            let r1 = ctx.call(
                host,
                qb_exec.clone(),
                vec![V::text("@monsterBehavior:3026004")],
                ctx.global,
            )?;
            assert_eq!(
                ctx.json(&r1),
                json!(["@monsterBehavior:3026004", "monsterBehavior", "3026004"])
            );

            let r2 = ctx.call(
                host,
                qb_exec.clone(),
                vec![V::text("<font color=\"#fff\">@dungeon:905420</font> @monsterBehavior:1")],
                ctx.global,
            )?;
            assert_eq!(
                ctx.json(&r2),
                json!(["@dungeon:905420", "dungeon", "905420"])
            );

            let r3 = ctx.call(
                host,
                qb_exec.clone(),
                vec![V::text("@dungeon:nope @monsterBehavior:3026005")],
                ctx.global,
            )?;
            assert_eq!(
                ctx.json(&r3),
                json!(["@monsterBehavior:3026005", "monsterBehavior", "3026005"])
            );

            let r4 = ctx.call(
                host,
                qb_exec,
                vec![V::text("unrelated quest balloon text")],
                ctx.global,
            )?;
            assert!(matches!(r4, V::Null));

            let d1 = ctx.call(
                host,
                dm_exec.clone(),
                vec![V::text("@dungeon:905420")],
                ctx.global,
            )?;
            assert_eq!(ctx.json(&d1), json!(["@dungeon:905420", "905420"]));

            let d2 = ctx.call(
                host,
                dm_exec.clone(),
                vec![V::text("prefix <font>@dungeon:456001</font> suffix")],
                ctx.global,
            )?;
            assert_eq!(ctx.json(&d2), json!(["@dungeon:456001", "456001"]));

            let d3 = ctx.call(
                host,
                dm_exec.clone(),
                vec![V::text("@monsterBehavior:3026004")],
                ctx.global,
            )?;
            assert!(matches!(d3, V::Null));

            let d4 = ctx.call(
                host,
                dm_exec,
                vec![V::text("no event code here")],
                ctx.global,
            )?;
            assert!(matches!(d4, V::Null));
            Ok(V::Undefined)
        })
        .unwrap();
    assert!(fixture.runtime.errors().is_empty());
}

#[test]
fn kelsaik_3026_reproducer_emits_fire_inside_out_safe_markers_and_handles_debuff_swap() {
    let Some(mut fixture) = Fixture::new("Asura") else { return; };
    fixture.load("3026");
    seed_boss(&mut fixture, 3026, 1000);
    fixture.engine.context.lock().unwrap().core.test_packets.clear();

    fixture.fire_packet(
        "S_ABNORMALITY_BEGIN",
        json!({"target": PLAYER_ID, "source": BOSS_ID, "id": 30260001u32, "duration": 90000, "stacks": 1}),
    );
    fixture.fire_packet(
        "S_QUEST_BALLOON",
        json!({"source": BOSS_ID, "message": "@monsterBehavior:3026004"}),
    );
    fixture.fire_packet(
        "S_ACTION_STAGE",
        json!({
            "gameId": BOSS_ID,
            "skill": {"id": 1212, "npc": true},
            "stage": 0,
            "loc": {"x": 100.0, "y": 200.0, "z": 30.0},
            "w": 0.0,
            "animSeq": []
        }),
    );
    fixture.advance(500);

    let msgs = dungeon_messages(&fixture);
    assert!(
        msgs.iter().any(|m| m.contains("Fire inside (different) | OUT")),
        "expected 'Fire inside (different) | OUT', got {msgs:?}"
    );
    let markers = safe_markers(&fixture);
    assert_eq!(markers.len(), 4, "expected 4 SAFE markers: {markers:?}");
    for (owner, msg, dist) in &markers {
        assert_eq!(owner, "OUT");
        assert_eq!(msg, "SAFE");
        assert!((dist - 620.0).abs() < 2.0, "expected OUT distance ~620, got {dist}");
    }

    // Swapping debuff during the active red/fire window should update immediately to IN (220).
    fixture.engine.context.lock().unwrap().core.test_packets.clear();
    fixture.fire_packet(
        "S_ABNORMALITY_BEGIN",
        json!({"target": PLAYER_ID, "source": BOSS_ID, "id": 30260002u32, "duration": 90000, "stacks": 1}),
    );
    let swap_msgs = dungeon_messages(&fixture);
    assert!(
        swap_msgs.iter().any(|m| m.contains("IN")),
        "expected debuff swap to emit IN, got {swap_msgs:?}"
    );
    let swap_markers = safe_markers(&fixture);
    assert_eq!(swap_markers.len(), 4, "expected 4 updated SAFE markers: {swap_markers:?}");
    for (owner, msg, dist) in &swap_markers {
        assert_eq!(owner, "IN");
        assert_eq!(msg, "SAFE");
        assert!((dist - 220.0).abs() < 2.0, "expected IN distance ~220, got {dist}");
    }
    assert!(
        fixture.runtime.errors().is_empty(),
        "{:?}",
        fixture.runtime.errors()
    );
}

#[test]
fn kelsaik_all_96_combinations_across_3026_3126_and_2816_produce_expected_callouts() {
    let zones: [(&str, u32, [u32; 2]); 3] = [
        ("3026", 3026, [30260001, 30260002]),
        ("3126", 3126, [31260001, 31260002]),
        ("2816", 2816, [31260023, 31260024]),
    ];
    let qbs = [3026004u32, 3026005, 3126004, 3126005];
    let attacks = [1212u32, 1213, 1214, 1215];

    let mut checked = 0usize;
    for (zone_str, zone_id, debuffs) in zones {
        for &debuff in &debuffs {
            for &qb in &qbs {
                for &attack in &attacks {
                    let Some(mut fixture) = Fixture::new("Asura") else { return; };
                    fixture.load(zone_str);
                    seed_boss(&mut fixture, zone_id, 1000);
                    fixture.engine.context.lock().unwrap().core.test_packets.clear();

                    fixture.fire_packet(
                        "S_ABNORMALITY_BEGIN",
                        json!({"target": PLAYER_ID, "source": BOSS_ID, "id": debuff, "duration": 90000, "stacks": 1}),
                    );
                    let prefix = if checked % 2 == 0 {
                        "monsterBehavior"
                    } else {
                        "dungeon"
                    };
                    fixture.fire_packet(
                        "S_QUEST_BALLOON",
                        json!({"source": BOSS_ID, "message": format!("<font>@{prefix}:{qb}</font>")}),
                    );
                    fixture.fire_packet(
                        "S_ACTION_STAGE",
                        json!({
                            "gameId": BOSS_ID,
                            "skill": {"id": attack, "npc": true},
                            "stage": 0,
                            "loc": {"x": 100.0, "y": 200.0, "z": 30.0},
                            "w": 0.0,
                            "animSeq": []
                        }),
                    );
                    fixture.advance(500);

                    let qbacting = qb % 2;
                    let ice_inside = matches!(attack, 1213 | 1214);
                    let element = if ice_inside { "Ice inside" } else { "Fire inside" };
                    let relation = if qbacting == 0 { "different" } else { "same" };
                    let out = if ice_inside {
                        (qbacting + debuff + 1) % 2
                    } else {
                        (qbacting + debuff) % 2
                    };
                    let dir = if out == 0 { "IN" } else { "OUT" };
                    let prefix_expected = format!("{element} ({relation})");
                    let suffix_expected = format!("| {dir}");

                    let msgs = dungeon_messages(&fixture);
                    assert!(
                        msgs.iter()
                            .any(|m| m.contains(&prefix_expected) && m.ends_with(&suffix_expected)),
                        "zone={zone_str} debuff={debuff} qb={qb} attack={attack}: expected '{prefix_expected} ... {suffix_expected}' in {msgs:?}"
                    );
                    let expected_dist = if out == 0 { 220.0 } else { 620.0 };
                    let markers = safe_markers(&fixture);
                    assert_eq!(
                        markers.len(),
                        4,
                        "zone={zone_str} debuff={debuff} qb={qb} attack={attack}: expected 4 markers"
                    );
                    for (owner, msg, dist) in markers {
                        assert_eq!(owner, dir);
                        assert_eq!(msg, "SAFE");
                        assert!(
                            (dist - expected_dist).abs() < 2.0,
                            "zone={zone_str} debuff={debuff} qb={qb} attack={attack}: expected dist {expected_dist}, got {dist}"
                        );
                    }
                    assert!(
                        fixture.runtime.errors().is_empty(),
                        "zone={zone_str} debuff={debuff} qb={qb} attack={attack}: {:?}",
                        fixture.runtime.errors()
                    );
                    checked += 1;
                }
            }
        }
    }
    assert_eq!(checked, 96);
}

#[test]
fn dungeon_event_messages_trigger_9054_9056_and_9156() {
    for (zone, msg, expected) in [
        ("9054", "@dungeon:905420", "Water Wall Check"),
        ("9054", "<font color=\"#fff\">@dungeon:905420</font>", "Water Wall Check"),
        ("9056", "@dungeon:456001", "Give stun"),
        ("9156", "@dungeon:556001", "Give stun"),
    ] {
        let Some(mut fixture) = Fixture::new("Asura") else { return; };
        fixture.load(zone);
        fixture.engine.context.lock().unwrap().core.test_packets.clear();

        fixture.fire_packet("S_DUNGEON_EVENT_MESSAGE", json!({"message": msg}));
        let msgs = dungeon_messages(&fixture);
        let matches = msgs.iter().filter(|m| m.contains(expected)).count();
        assert_eq!(
            matches, 1,
            "zone={zone} msg={msg}: expected 1 '{expected}', got {msgs:?}"
        );
        assert!(
            fixture.runtime.errors().is_empty(),
            "zone={zone}: {:?}",
            fixture.runtime.errors()
        );
    }
}

#[test]
fn cursed_antaroth_3108_40_percent_hp_fires_once() {
    let Some(mut fixture) = Fixture::new("Asura") else { return; };
    fixture.load("3108");
    seed_boss(&mut fixture, 3108, 1000);
    fixture.engine.context.lock().unwrap().core.test_packets.clear();

    for cur_hp in [410u64, 400, 400] {
        fixture.fire_packet(
            "S_BOSS_GAGE_INFO",
            json!({"id": BOSS_ID, "curHp": cur_hp, "maxHp": 1000u64}),
        );
    }
    let msgs = dungeon_messages(&fixture);
    let hits = msgs.iter().filter(|m| m.contains("40%")).count();
    assert_eq!(hits, 1, "expected '40%' exactly once, got {msgs:?}");
    assert!(
        fixture.runtime.errors().is_empty(),
        "{:?}",
        fixture.runtime.errors()
    );
}

#[test]
fn unrelated_balloon_and_dungeon_messages_neither_trigger_nor_error() {
    for (zone, boss_zone, boss_tpl) in [("3026", 3026, 1000), ("9054", 454, 1002), ("9056", 456, 1000)] {
        let Some(mut fixture) = Fixture::new("Asura") else { return; };
        fixture.load(zone);
        seed_boss(&mut fixture, boss_zone, boss_tpl);
        fixture.engine.context.lock().unwrap().core.test_packets.clear();

        for text in ["", "hello world", "@other:12345", "@dungeon:notanumber", "@monsterBehavior:"] {
            fixture.fire_packet(
                "S_QUEST_BALLOON",
                json!({"source": BOSS_ID, "message": text}),
            );
            fixture.fire_packet("S_DUNGEON_EVENT_MESSAGE", json!({"message": text}));
        }
        // @monsterBehavior: must not trigger S_DUNGEON_EVENT_MESSAGE
        fixture.fire_packet(
            "S_DUNGEON_EVENT_MESSAGE",
            json!({"message": "@monsterBehavior:905420"}),
        );
        fixture.advance(1000);
        assert!(
            dungeon_messages(&fixture).is_empty(),
            "zone={zone}: unexpected messages {:?}",
            dungeon_messages(&fixture)
        );
        assert!(
            fixture.runtime.errors().is_empty(),
            "zone={zone}: {:?}",
            fixture.runtime.errors()
        );
    }
}

#[test]
fn all_guides_with_qb_and_dm_rules_parse_messages_without_errors() {
    let mut qb_rules = 0usize;
    let mut dm_rules = 0usize;
    let mut qb_guides = 0usize;
    let mut dm_guides = 0usize;
    let mut unique_guides = 0usize;

    for &(zone, _, _) in compiled::MODULES
        .iter()
        .filter(|(name, _, _)| !name.starts_with("core/"))
    {
        let Some(mut fixture) = Fixture::new("Asura") else { return; };
        fixture.load(zone);
        let keys: Vec<String> = {
            let ctx = fixture.engine.context.lock().unwrap();
            ctx.keys_values(ctx.rules.clone())
                .unwrap()
                .into_iter()
                .map(|v| v.string())
                .collect()
        };
        let qbs: Vec<&str> = keys.iter().map(String::as_str).filter(|k| k.starts_with("qb-")).collect();
        let dms: Vec<&str> = keys.iter().map(String::as_str).filter(|k| k.starts_with("dm-")).collect();
        if qbs.is_empty() && dms.is_empty() {
            continue;
        }
        unique_guides += 1;
        if !qbs.is_empty() {
            qb_guides += 1;
            qb_rules += qbs.len();
            if let Some(first_qb) = qbs.first() {
                let parts: Vec<&str> = first_qb.split('-').collect();
                if parts.len() == 4 {
                    if let (Ok(hz), Ok(tpl), Ok(code)) = (
                        parts[1].parse::<u32>(),
                        parts[2].parse::<u32>(),
                        parts[3].parse::<u32>(),
                    ) {
                        seed_boss(&mut fixture, hz, tpl);
                        fixture.fire_packet(
                            "S_QUEST_BALLOON",
                            json!({"source": BOSS_ID, "message": format!("@monsterBehavior:{code}")}),
                        );
                    }
                }
            }
        }
        if !dms.is_empty() {
            dm_guides += 1;
            dm_rules += dms.len();
            if let Some(first_dm) = dms.iter().find(|k| k.starts_with("dm-0-0-")) {
                if let Some(code) = first_dm.split('-').nth(3) {
                    fixture.fire_packet(
                        "S_DUNGEON_EVENT_MESSAGE",
                        json!({"message": format!("@dungeon:{code}")}),
                    );
                }
            }
        }
        assert!(
            fixture.runtime.errors().is_empty(),
            "zone={zone}: {:?}",
            fixture.runtime.errors()
        );
    }

    assert!(qb_rules >= 227 && qb_guides >= 58, "qb={qb_rules}/{qb_guides}");
    assert!(dm_rules >= 98 && dm_guides >= 30, "dm={dm_rules}/{dm_guides}");
    assert!(unique_guides >= 66, "unique={unique_guides}");
}
