use std::{
    collections::BTreeMap,
    sync::{
        atomic::{AtomicI64, Ordering},
        Arc,
    },
};
use toolbox_core::{
    CompiledDefinition, CompiledFieldType as T, Customize, Dispatch, FieldValue as F, HookFilter,
    HookOptions, PaddingTable, ParsedHookOutcome, ProtocolCatalog, SkillId, Vec3,
};
use toolbox_meter::{
    aggregate::Selection,
    catalog::{Catalog, Npc, Skill},
    combat::{DamageKind, Options},
    protocol::Session,
    report,
};
fn blank(kind: &T) -> F {
    match kind {
        T::Bool => F::Bool(false),
        T::Byte => F::Byte(0),
        T::Int16 => F::Int16(0),
        T::UInt16 => F::UInt16(0),
        T::Int32 => F::Int32(0),
        T::UInt32 => F::UInt32(0),
        T::Int64 => F::Int64(0),
        T::UInt64 => F::UInt64(0),
        T::Float => F::Float(0.),
        T::Double => F::Double(0.),
        T::Angle => F::Angle(0.),
        T::String => F::String(String::new()),
        T::Bytes => F::Bytes(Vec::new()),
        T::Vec3 => F::Vec3(Vec3::new(0.0, 0.0, 0.0)),
        T::Vec3fa => F::Vec3fa(Vec3::new(0.0, 0.0, 0.0)),
        T::SkillId => F::SkillId(SkillId::from_u64(0)),
        T::SkillId32 => F::SkillId32(SkillId::from_u32(0)),
        T::Customize => F::Customize(Customize::from_u64(0)),
        T::Array { .. } => F::Array(vec![]),
        T::Object(fields) => F::Object(
            fields
                .iter()
                .filter(|(_, kind)| !matches!(kind, T::RefArray | T::RefBytes | T::RefString))
                .map(|(name, kind)| (name.clone(), blank(kind)))
                .collect(),
        ),
        _ => unreachable!(),
    }
}
fn frame(dispatch: &mut Dispatch, name: &str, values: &[(&str, F)]) -> Vec<u8> {
    let (_, definition) = dispatch.get_compiled_definition(name, None).unwrap();
    let CompiledDefinition::Standard { fields, .. } = &*definition else {
        panic!("Expected ordinary packet")
    };
    let mut values2: BTreeMap<_, _> = fields
        .iter()
        .filter(|(_, kind)| !matches!(kind, T::RefArray | T::RefBytes | T::RefString))
        .map(|(name, kind)| (name.clone(), blank(kind)))
        .collect();
    for (field, value) in values {
        assert!(
            values2.contains_key(*field),
            "{field} is not a field in {name}"
        );
        if let (Some(F::Object(target)), F::Object(overlay)) = (values2.get_mut(*field), value) {
            target.extend(overlay.clone());
        } else {
            values2.insert((*field).into(), value.clone());
        }
    }
    dispatch.write_packet_bytes(name, None, &values2).unwrap()
}
fn setup() -> Option<(Dispatch, Session)> {
    setup_with(Arc::new(Catalog::default()), Arc::new(|| 10_000_000))
}
fn setup_with(catalog: Arc<Catalog>, clock: Arc<dyn Fn() -> i64 + Send + Sync>) -> Option<(Dispatch, Session)> {
    let source = toolbox_core::test_env::reference_dir()?;
    let mut dispatch = Dispatch::new(
        Arc::new(ProtocolCatalog::load(&source.join("data"), "pc", 100).unwrap()),
        Arc::new(PaddingTable::default()),
        376012,
        100,
        2,
        "pc",
        false,
    );
    let session = Session::install(
        &mut dispatch,
        catalog,
        500,
        Options::default(),
        clock,
    )
    .unwrap();
    Some((dispatch, session))
}

#[test]
fn presence_replay_matches_asura_dll_frames_and_clears_on_the_same_events() {
    use serde_json::{json, Value};
    use toolbox_meter::{
        preferences::Advanced, presence, protocol::State, TICKS_PER_MILLISECOND, UNIX_EPOCH_TICKS,
    };
    let expected: Value = serde_json::from_str(include_str!(
        "../reference/discord-presence/legacy-frames.json"
    ))
    .unwrap();
    let Some(source) = toolbox_core::test_env::reference_path("mods/shinra-meter-asura/resources/data") else { return; };
    let mut catalog = Catalog::load_region(&source, "EU-EN").unwrap();
    catalog.servers.insert(1, "Test Gateway".into());
    catalog.servers.insert(2, "Test Home".into());
    catalog.server_regions.insert(1, "EU".into());
    for (template, max_hp, name) in [
        (100, 1000, "Fixture Boss"),
        (101, 2000, "Fixture Boss"),
        (102, 1000, "Other Boss"),
        (103, 1000, "Undetected Boss"),
    ] {
        catalog.npcs.insert(
            (13, template),
            Npc {
                zone: 13,
                template,
                name: name.into(),
                area: "Test area".into(),
                boss: true,
                max_hp,
            },
        );
    }
    let ticks = |ms: i64| UNIX_EPOCH_TICKS + (1_700_000_000_123 + ms) * TICKS_PER_MILLISECOND;
    let observed_time = Arc::new(AtomicI64::new(ticks(0)));
    let clock = observed_time.clone();
    let Some((mut dispatch, session)) = setup_with(
        Arc::new(catalog),
        Arc::new(move || clock.load(Ordering::Relaxed)),
    ) else { return; };
    let mut settings = Advanced {
        rich_character: true,
        ui_language: "en".into(),
        ..Advanced::default()
    };
    fn activity(state: &State, settings: &Advanced) -> Option<Value> {
        state.presence.activity(presence::Context {
            settings,
            system_ui_locale: "ru-RU",
            catalog: &state.catalog,
            session_server: 1,
            server_name: "Test Gateway (ExitLag)",
            character: state.meter.me.and_then(|id| state.meter.entities.get(id)),
            party_size: state.party.len(),
            is_raid: state.is_raid,
        })
    }
    let check = |case: &str, settings: &Advanced| {
        let got = activity(&session.state.lock().unwrap(), settings).unwrap_or(Value::Null);
        let expected = if expected[case].is_null() {
            &Value::Null
        } else {
            &expected[case]["args"]["activity"]
        };
        assert_eq!(&got, expected, "{case}");
    };
    let apply = |name, fields: &[(&str, F)], ms| {
        let packet = fields
            .iter()
            .map(|(key, value)| ((*key).into(), value.clone()))
            .collect();
        session
            .state
            .lock()
            .unwrap()
            .apply(name, &packet, ticks(ms))
            .unwrap();
    };
    check("disconnected", &settings);
    {
        let mut state = session.state.lock().unwrap();
        state.presence.connected();
        state.presence.show_party = true;
    }
    check("lobby", &settings);
    // Only its own switch hides it, unlike "chat_off" in the original meter.
    settings.notifications = false;
    check("lobby", &settings);
    settings.notifications = true;
    settings.rich_presence = false;
    check("rich_presence_off", &settings);
    settings.rich_presence = true;
    settings.rich_status = false;
    settings.rich_character = false;
    check("lobby_private", &settings);
    settings.rich_status = true;
    settings.rich_character = true;
    // Real packet hooks and decoder for login, matching and LFG creation.
    let login = frame(
        &mut dispatch,
        "S_LOGIN",
        &[
            ("gameId", F::UInt64(100)),
            ("level", F::UInt16(65)),
            ("name", F::String("Fixture Hero".into())),
            ("templateId", F::Int32(10102)),
            ("serverId", F::UInt32(2)),
            ("playerId", F::UInt32(99)),
        ],
    );
    assert_eq!(
        dispatch.handle(login.clone(), true, false).unwrap(),
        Some(login)
    );
    session.flush().unwrap();
    check("idle", &settings);
    let member = |server, player| {
        F::Object(BTreeMap::from([
            ("serverId".into(), F::UInt32(server)),
            ("playerId".into(), F::UInt32(player)),
        ]))
    };
    let initially_two = F::Array(vec![member(2, 99), member(3, 99)]);
    apply(
        "S_PARTY_MEMBER_LIST",
        &[("members", initially_two.clone()), ("raid", F::Bool(false))],
        0,
    );
    check("party", &settings);
    apply(
        "S_PARTY_MEMBER_LIST",
        &[("members", initially_two.clone()), ("raid", F::Bool(true))],
        0,
    );
    check("raid", &settings);
    apply(
        "S_PARTY_MEMBER_LIST",
        &[("members", initially_two.clone()), ("raid", F::Bool(false))],
        0,
    );
    for (dungeon, name, ms) in [
        (true, "dungeon_queue", 0),
        (false, "battleground_queue", 1000),
    ] {
        observed_time.store(ticks(ms), Ordering::Relaxed);
        let matching = frame(
            &mut dispatch,
            "S_CHANGE_EVENT_MATCHING_STATE",
            &[("searching", F::Bool(true)), ("dungeon", F::Bool(dungeon))],
        );
        assert_eq!(
            dispatch.handle(matching.clone(), true, false).unwrap(),
            Some(matching)
        );
        session.flush().unwrap();
        check(name, &settings);
    }
    observed_time.store(ticks(5000), Ordering::Relaxed);
    let lfg = frame(
        &mut dispatch,
        "C_REGISTER_PARTY_INFO",
        &[("message", F::String("Synthetic LFG".into()))],
    );
    assert_eq!(
        dispatch.handle(lfg.clone(), false, false).unwrap(),
        Some(lfg)
    );
    session.flush().unwrap();
    check("lfg_with_queue", &settings);
    settings.rich_party = false;
    check("lfg_queue_party_hidden", &settings);
    settings.rich_status = false;
    check("status_and_party_hidden", &settings);
    settings.rich_party = true;
    settings.rich_status = true;
    apply(
        "C_REGISTER_PARTY_INFO",
        &[("message", F::String("界".repeat(55)))],
        8000,
    );
    check("lfg_truncated", &settings);
    let spawn = |id, template, owner, ms| {
        apply(
            "S_SPAWN_NPC",
            &[
                ("gameId", F::UInt64(id)),
                ("huntingZoneId", F::UInt16(13)),
                ("templateId", F::UInt32(template)),
                ("owner", F::UInt64(owner)),
            ],
            ms,
        )
    };
    let hit = |source, target, ms| {
        apply(
            "S_EACH_SKILL_RESULT",
            &[
                ("source", F::UInt64(source)),
                ("target", F::UInt64(target)),
                ("value", F::Int64(1)),
                ("type", F::Int16(1)),
                ("skill", F::SkillId(SkillId::from_u64(10100))),
            ],
            ms,
        )
    };
    let gauge = |id, template, hp, max, ms| {
        apply(
            "S_BOSS_GAGE_INFO",
            &[
                ("id", F::UInt64(id)),
                ("huntingZoneId", F::UInt32(13)),
                ("templateId", F::UInt32(template)),
                ("curHp", F::Int64(hp)),
                ("maxHp", F::Int64(max)),
            ],
            ms,
        )
    };
    spawn(200, 100, 0, 9000);
    hit(200, 100, 9100); // Boss hit the player first.
    check("lfg_truncated", &settings);
    spawn(300, 199, 100, 9400); // Player-owned NPC.
    hit(300, 200, 10000);
    check("fight_full_hp", &settings);
    gauge(200, 100, 750, 1000, 11000);
    check("fight_partial", &settings);
    spawn(201, 101, 0, 12000);
    hit(100, 201, 12000);
    gauge(201, 101, 1000, 2000, 12100);
    check("fight_same_name", &settings);
    spawn(202, 102, 0, 13000);
    hit(100, 202, 13000);
    gauge(202, 102, 250, 1000, 13000);
    check("fight_multiple", &settings);
    gauge(202, 102, 0, 1000, 14000); // Death removes contribution, despawn removes label.
    check("fight_zero_hp", &settings);
    let loc = &expected["visited_coordinates"];
    apply(
        "S_VISIT_NEW_SECTION",
        &[
            ("mapId", F::UInt32(loc["world"].as_u64().unwrap() as _)),
            ("guardId", F::UInt32(loc["guard"].as_u64().unwrap() as _)),
            (
                "sectionId",
                F::UInt32(loc["section"].as_u64().unwrap() as _),
            ),
        ],
        15000,
    );
    check("visited_section", &settings);
    settings.rich_location = false;
    check("visited_section_hidden", &settings);
    // A meter reset changes the damage report, not the active presence.
    session.state.lock().unwrap().reset();
    check("visited_section_hidden", &settings);
    apply(
        "S_NPC_OCCUPIER_INFO",
        &[("npc", F::UInt64(200)), ("cid", F::UInt64(0))],
        16000,
    );
    for id in [201, 202] {
        apply("S_DESPAWN_NPC", &[("gameId", F::UInt64(id))], 16001);
    }
    check("lfg_truncated", &settings);
    let listing = |player: u32, message: &str| {
        F::Object(BTreeMap::from([
            ("leaderId".into(), F::UInt32(player)),
            ("message".into(), F::String(message.into())),
        ]))
    };
    apply(
        "S_SHOW_PARTY_MATCH_INFO",
        &[("listings", F::Array(vec![listing(99, "Synthetic LFG")]))],
        17000,
    );
    check("lfg_with_queue", &settings);
    apply(
        "S_SHOW_PARTY_MATCH_INFO",
        &[
            ("listings", F::Array(vec![listing(90, "Other group")])),
            ("pageCount", F::UInt16(3)),
        ],
        17100,
    );
    check("battleground_queue", &settings);
    apply(
        "C_REGISTER_PARTY_INFO",
        &[("message", F::String("Full group soon".into()))],
        17200,
    );
    apply(
        "S_PARTY_MEMBER_LIST",
        &[(
            "members",
            F::Array((95..100).map(|id| member(2, id)).collect()),
        )],
        17300,
    );
    let current = || activity(&session.state.lock().unwrap(), &settings).unwrap();
    assert_eq!(current()["details"], "In battleground matching");
    apply(
        "C_REGISTER_PARTY_INFO",
        &[("message", F::String("Removing party".into()))],
        17400,
    );
    apply("S_LEAVE_PARTY", &[], 17500);
    apply(
        "S_CHANGE_EVENT_MATCHING_STATE",
        &[("searching", F::Bool(false))],
        17600,
    );
    check("idle", &settings);
    apply(
        "C_REGISTER_PARTY_INFO",
        &[("message", F::String("Entering a dungeon".into()))],
        18000,
    );
    apply("S_LOAD_TOPO", &[("zone", F::UInt32(100))], 19000);
    check("idle", &settings);
    settings.ui_language = "Auto".into();
    assert_eq!(
        activity(&session.state.lock().unwrap(), &settings).unwrap()["details"],
        "Бездействует"
    );
    settings.ui_language = "en".into();
    session.state.lock().unwrap().gauge_only = true;
    spawn(209, 103, 0, 19500);
    hit(100, 209, 19501);
    check("idle", &settings);
    gauge(210, 198, 1000, 1000, 19502);
    hit(100, 210, 19503);
    assert_eq!(
        activity(&session.state.lock().unwrap(), &settings).unwrap()["details"],
        "Fight | 0% | Npc 13 198"
    );
    apply("S_RETURN_TO_LOBBY", &[], 20000);
    check("lobby", &settings);
    assert!(session.state.lock().unwrap().errors.is_empty());
    assert_eq!(expected["explicit_clear"]["args"]["activity"], Value::Null);
    assert_eq!(
        expected["legacy_empty_presence"]["args"]["activity"],
        json!({"instance":false})
    );
}

#[test]
fn every_observed_packet_accepts_current_installed_wire_fields_without_mutation() {
    let Some((mut dispatch, session)) = setup() else { return; };
    {
        let state = session.state.lock().unwrap();
        assert!(
            state.missing.is_empty(),
            "Missing definitions: {:?}",
            state.missing
        );
    }
    for name in toolbox_meter::protocol::PACKETS {
        let raw = frame(&mut dispatch, name, &[]);
        assert_eq!(
            dispatch
                .handle(raw.clone(), !name.starts_with("C_"), false)
                .unwrap(),
            Some(raw),
            "{name}"
        );
    }
    session.flush().unwrap();
    let state = session.state.lock().unwrap();
    assert!(state.errors.is_empty(), "{:?}", state.errors);
}
#[test]
fn current_hp_wire_abnorm_id_is_counted_once_and_pause_waits_for_map_before_resuming() {
    let Some((mut dispatch, session)) = setup() else { return; };
    for (name, values) in [
        (
            "S_LOGIN",
            vec![
                ("gameId", F::UInt64(1)),
                ("serverId", F::UInt32(500)),
                ("playerId", F::UInt32(1)),
                ("templateId", F::UInt32(10102)),
            ],
        ),
        (
            "S_SPAWN_NPC",
            vec![
                ("gameId", F::UInt64(10)),
                ("huntingZoneId", F::UInt32(100)),
                ("templateId", F::UInt32(1)),
            ],
        ),
    ] {
        let raw = frame(&mut dispatch, name, &values);
        dispatch.handle(raw, true, false).unwrap();
    }
    let values = [
        ("target", F::UInt64(10)),
        ("source", F::UInt64(1)),
        ("curHp", F::UInt64(900)),
        ("maxHp", F::UInt64(1000)),
        ("diff", F::Int64(-100)),
        ("type", F::UInt32(1)),
        ("crit", F::Byte(1)),
        ("abnormId", F::UInt32(500)),
    ];
    let raw = frame(&mut dispatch, "S_CREATURE_CHANGE_HP", &values);
    for _ in 0..2 {
        assert_eq!(
            dispatch.handle(raw.clone(), true, false).unwrap(),
            Some(raw.clone())
        );
    }
    session.flush().unwrap();
    {
        let state = session.state.lock().unwrap();
        assert!(state.errors.is_empty());
        assert_eq!(state.meter.hits.len(), 1);
        assert_eq!(state.meter.hits[0].skill, 500);
        assert!(state.meter.hits[0].periodic() && state.meter.hits[0].critical());
    }
    {
        let mut state = session.state.lock().unwrap();
        state.user_paused = true;
        state.meter.paused = true;
    }
    let begin = frame(
        &mut dispatch,
        "S_ABNORMALITY_BEGIN",
        &[
            ("target", F::UInt64(1)),
            ("source", F::UInt64(1)),
            ("id", F::UInt32(600)),
        ],
    );
    dispatch.handle(begin, true, false).unwrap();
    session.flush().unwrap();
    assert!(session
        .state
        .lock()
        .unwrap()
        .meter
        .active_buff_source(1, 600)
        .is_none());
    session.state.lock().unwrap().user_paused = false;
    assert!(session.state.lock().unwrap().meter.paused);
    let map = frame(&mut dispatch, "S_LOAD_TOPO", &[]);
    dispatch.handle(map, true, false).unwrap();
    session.flush().unwrap();
    assert!(!session.state.lock().unwrap().meter.paused);
}
#[test]
fn authoritative_native_packets_feed_meter_without_changing_bytes_or_counting_predictions() {
    let Some(source) = toolbox_core::test_env::reference_dir() else { return; };
    let mut dispatch = Dispatch::new(
        Arc::new(ProtocolCatalog::load(&source.join("data"), "pc", 100).unwrap()),
        Arc::new(PaddingTable::default()),
        376012,
        100,
        2,
        "pc",
        false,
    );
    let mut catalog = Catalog::default();
    catalog.npcs.insert(
        (100, 1),
        Npc {
            zone: 100,
            template: 1,
            name: "Fixture boss".into(),
            area: "Fixture zone".into(),
            boss: true,
            max_hp: 10000,
        },
    );
    let time = Arc::new(AtomicI64::new(10_000_000));
    let clock = time.clone();
    let session = Session::install(
        &mut dispatch,
        Arc::new(catalog),
        500,
        Options::default(),
        Arc::new(move || clock.load(Ordering::Acquire)),
    )
    .unwrap();
    for (name, values) in [
        (
            "S_LOGIN",
            vec![
                ("gameId", F::UInt64(1)),
                ("playerId", F::UInt32(7)),
                ("templateId", F::UInt32(10102)),
                ("name", F::String("Fixture".into())),
            ],
        ),
        (
            "S_SPAWN_NPC",
            vec![
                ("gameId", F::UInt64(10)),
                ("huntingZoneId", F::UInt32(100)),
                ("templateId", F::UInt32(1)),
            ],
        ),
        (
            "S_EACH_SKILL_RESULT",
            vec![
                ("source", F::UInt64(1)),
                ("target", F::UInt64(10)),
                ("value", F::Int64(100)),
                ("type", F::Int32(0)),
            ],
        ),
    ] {
        let raw = frame(&mut dispatch, name, &values);
        assert_eq!(
            dispatch.handle(raw.clone(), true, false).unwrap(),
            Some(raw)
        );
        time.fetch_add(10_000_000, Ordering::Release);
    }
    session.flush().unwrap();
    {
        let state = session.state.lock().unwrap();
        assert!(state.errors.is_empty(), "{:?}", state.errors);
        assert_eq!(state.meter.summary(Selection::All).total_damage, 100);
    }
    let raw = frame(
        &mut dispatch,
        "S_EACH_SKILL_RESULT",
        &[
            ("source", F::UInt64(1)),
            ("target", F::UInt64(10)),
            ("value", F::Int64(9999)),
            ("type", F::Int32(0)),
        ],
    );
    for cid in [1, 0] {
        let occupier = frame(
            &mut dispatch,
            "S_NPC_OCCUPIER_INFO",
            &[
                ("npc", F::UInt64(10)),
                ("pid", F::UInt64(1)),
                ("cid", F::UInt64(cid)),
            ],
        );
        assert_eq!(
            dispatch.handle(occupier.clone(), true, false).unwrap(),
            Some(occupier)
        );
    }
    session.flush().unwrap();
    assert!(session.state.lock().unwrap().errors.is_empty());
    dispatch.write_raw_packet(false, raw).unwrap();
    session.flush().unwrap();
    assert_eq!(session.state.lock().unwrap().meter.hits.len(), 1);
    let snapshot = session.state.clone();
    session.close(&mut dispatch);
    let raw = frame(
        &mut dispatch,
        "S_EACH_SKILL_RESULT",
        &[
            ("source", F::UInt64(1)),
            ("target", F::UInt64(10)),
            ("value", F::Int64(300)),
            ("type", F::Int32(0)),
        ],
    );
    dispatch.handle(raw, true, false).unwrap();
    assert_eq!(snapshot.lock().unwrap().meter.hits.len(), 1);
}
#[test]
fn report_lock_and_queue_overload_never_block_or_change_forwarded_game_packets() {
    let Some((mut dispatch, session)) = setup() else { return; };
    let raw = frame(&mut dispatch, "S_CREATURE_LIFE", &[]);
    let state = session.state.clone();
    let (locked, ready) = std::sync::mpsc::channel();
    let (release, wait) = std::sync::mpsc::channel();
    let holder = std::thread::spawn(move || {
        let _guard = state.lock().unwrap();
        locked.send(()).unwrap();
        let _ = wait.recv_timeout(std::time::Duration::from_secs(5));
    });
    ready.recv().unwrap();
    let start = std::time::Instant::now();
    for _ in 0..9000 {
        assert_eq!(
            dispatch.handle(raw.clone(), true, false).unwrap(),
            Some(raw.clone())
        );
    }
    let elapsed = start.elapsed();
    let _ = release.send(());
    holder.join().unwrap();
    assert!(
        elapsed < std::time::Duration::from_secs(2),
        "Forwarding waited for the report lock: {elapsed:?}"
    );
    session.flush().unwrap();
    {
        let state = session.state.lock().unwrap();
        assert!(state.overloaded && state.meter.paused);
        assert!(state.errors.is_empty());
    }
    let map = frame(&mut dispatch, "S_LOAD_TOPO", &[]);
    dispatch.handle(map, true, false).unwrap();
    session.flush().unwrap();
    let state = session.state.lock().unwrap();
    assert!(!state.overloaded && !state.meter.paused);
}
#[test]
fn movement_projectiles_rotations_hit_positions_and_casts_follow_source_tracker() {
    let Some((mut dispatch, session)) = setup() else { return; };
    for (name, values) in [
        (
            "S_LOGIN",
            vec![
                ("gameId", F::UInt64(1)),
                ("serverId", F::UInt32(500)),
                ("playerId", F::UInt32(1)),
                ("templateId", F::UInt32(10102)),
            ],
        ),
        (
            "S_SPAWN_NPC",
            vec![
                ("gameId", F::UInt64(10)),
                ("huntingZoneId", F::UInt32(100)),
                ("templateId", F::UInt32(1)),
            ],
        ),
        (
            "S_NPC_LOCATION",
            vec![
                ("gameId", F::UInt64(10)),
                ("loc", F::Vec3(Vec3::new(100., 0., 0.))),
                ("dest", F::Vec3(Vec3::new(200., 0., 0.))),
                ("speed", F::Int16(10)),
            ],
        ),
        (
            "C_PLAYER_LOCATION",
            vec![
                ("loc", F::Vec3(Vec3::new(5., 6., 0.))),
                ("dest", F::Vec3(Vec3::new(900., 900., 0.))),
            ],
        ),
        (
            "S_SPAWN_PROJECTILE",
            vec![
                ("id", F::UInt64(20)),
                ("gameId", F::UInt64(1)),
                ("loc", F::Vec3(Vec3::new(0., 0., 0.))),
                ("dest", F::Vec3(Vec3::new(100., 0., 0.))),
                ("speed", F::Float(100.)),
            ],
        ),
        (
            "S_CREATURE_ROTATE",
            vec![
                ("gameId", F::UInt64(10)),
                ("w", F::Angle(1.)),
                ("time", F::UInt32(500)),
            ],
        ),
    ] {
        let raw = frame(&mut dispatch, name, &values);
        dispatch
            .handle(raw, !name.starts_with("C_"), false)
            .unwrap();
    }
    session.flush().unwrap();
    {
        let state = session.state.lock().unwrap();
        assert!(state.errors.is_empty(), "{:?}", state.errors);
        let me = state.meter.entities.get(1).unwrap();
        assert_eq!(me.position, me.destination);
        assert_eq!(me.speed, 0);
        let projectile = state.meter.entities.get(20).unwrap();
        assert_eq!(projectile.speed, 100);
        assert_eq!(projectile.destination.x, 100.);
        let boss = state.meter.entities.get(10).unwrap();
        assert_eq!(boss.heading.0, 0);
        assert_eq!(boss.rotation_end, 15_000_000);
    }
    for (name, values) in [
        (
            "S_ACTION_STAGE",
            vec![
                ("gameId", F::UInt64(1)),
                ("target", F::UInt64(10)),
                ("skill", F::SkillId(SkillId::from_u64(10100))),
                ("stage", F::UInt32(0)),
            ],
        ),
        (
            "S_EACH_SKILL_RESULT",
            vec![
                ("source", F::UInt64(1)),
                ("target", F::UInt64(10)),
                ("value", F::Int64(100)),
                ("type", F::Int32(0)),
                (
                    "reaction",
                    F::Object(BTreeMap::from([(
                        "loc".into(),
                        F::Vec3(Vec3::new(55., 66., 0.)),
                    )])),
                ),
            ],
        ),
    ] {
        let raw = frame(&mut dispatch, name, &values);
        dispatch.handle(raw, true, false).unwrap();
    }
    session.flush().unwrap();
    let state = session.state.lock().unwrap();
    assert!(state.errors.is_empty(), "{:?}", state.errors);
    assert_eq!(state.meter.entities.get(10).unwrap().position.x, 55.);
    assert_eq!(state.meter.entities.get(10).unwrap().speed, 0);
    assert!(state
        .meter
        .hits
        .iter()
        .any(|hit| hit.kind() == toolbox_meter::combat::DamageKind::Counter && hit.skill == 10100));
}

#[test]
fn chat_afk_ready_check_and_party_apply_follow_asura_filters() {
    let Some((mut dispatch, session)) = setup() else { return; };
    let login = frame(
        &mut dispatch,
        "S_LOGIN",
        &[
            ("gameId", F::UInt64(1)),
            ("serverId", F::UInt32(500)),
            ("playerId", F::UInt32(1)),
            ("templateId", F::UInt32(10101)),
            ("name", F::String("Hero".into())),
        ],
    );
    dispatch.handle(login, true, false).unwrap();

    // Unrelated S_CHAT should NOT emit Signal::Afk, whereas @Hero mention SHOULD.
    for (msg, expected_title) in [
        ("hello world", None),
        ("<font>@Hero</font> wake up", Some("Chat: Ally")),
    ] {
        let pkt = frame(
            &mut dispatch,
            "S_CHAT",
            &[
                ("channel", F::UInt32(1)),
                ("name", F::String("Ally".into())),
                ("message", F::String(msg.into())),
            ],
        );
        dispatch.handle(pkt, true, false).unwrap();
        session.flush().unwrap();
        let mut state = session.state.lock().unwrap();
        let signals: Vec<_> = state.signals.drain(..).collect();
        match expected_title {
            None => assert!(signals.is_empty(), "Unexpected AFK signal for {msg}: {signals:?}"),
            Some(title) => assert!(matches!(
                signals.as_slice(),
                [toolbox_meter::events::Signal::Afk { title: got, .. }] if got == title
            )),
        }
    }

    // S_WHISPER from self should NOT trigger; S_WHISPER from another player SHOULD trigger.
    for (sender, expect) in [("Hero", false), ("Friend", true)] {
        let pkt = frame(
            &mut dispatch,
            "S_WHISPER",
            &[
                ("name", F::String(sender.into())),
                ("recipient", F::String("Hero".into())),
                ("message", F::String("pst".into())),
            ],
        );
        dispatch.handle(pkt, true, false).unwrap();
        session.flush().unwrap();
        let mut state = session.state.lock().unwrap();
        let has_afk = state
            .signals
            .drain(..)
            .any(|s| matches!(s, toolbox_meter::events::Signal::Afk { .. }));
        assert_eq!(has_afk, expect, "sender={sender}");
    }

    // S_OTHER_USER_APPLY_PARTY: wire class=0 maps to Warrior (1).
    let apply = frame(
        &mut dispatch,
        "S_OTHER_USER_APPLY_PARTY",
        &[
            ("class", F::Int16(0)),
            ("level", F::Int16(70)),
            ("name", F::String("Applicant".into())),
        ],
    );
    dispatch.handle(apply, true, false).unwrap();
    session.flush().unwrap();
    {
        let mut state = session.state.lock().unwrap();
        let signals: Vec<_> = state.signals.drain(..).collect();
        assert!(matches!(
            signals.as_slice(),
            [toolbox_meter::events::Signal::Afk { title, body }]
                if title == "Applicant Apply to your party"
                    && body.contains("Class: Warrior")
                    && body.contains("Lvl: 70")
        ));
    }

    // S_CHECK_TO_READY_PARTY: triggers only when members.len() == 1.
    for count in [1usize, 2usize] {
        let members = (0..count)
            .map(|idx| {
                F::Object(BTreeMap::from([
                    ("serverId".into(), F::UInt32(500)),
                    ("playerId".into(), F::UInt32(idx as u32 + 1)),
                    ("status".into(), F::Byte(1)),
                ]))
            })
            .collect();
        let ready = frame(
            &mut dispatch,
            "S_CHECK_TO_READY_PARTY",
            &[("members", F::Array(members))],
        );
        dispatch.handle(ready, true, false).unwrap();
        session.flush().unwrap();
        let mut state = session.state.lock().unwrap();
        let has_afk = state
            .signals
            .drain(..)
            .any(|s| matches!(s, toolbox_meter::events::Signal::Afk { .. }));
        assert_eq!(has_afk, count == 1, "ready check count={count}");
    }
}

#[test]
fn location_matching_lfg_and_zone_resets_clear_fight_and_notifications() {
    use toolbox_meter::{
        catalog::{GuardInfo, SectionInfo, WorldInfo},
        events::{Evaluator, Notify, Rule, Rules, Target, Trigger},
    };
    let Some(source) = toolbox_core::test_env::reference_dir() else { return; };
    let mut dispatch = Dispatch::new(
        Arc::new(ProtocolCatalog::load(&source.join("data"), "pc", 100).unwrap()),
        Arc::new(PaddingTable::default()),
        376012,
        100,
        2,
        "pc",
        false,
    );
    let mut catalog = Catalog::default();
    catalog.default_region = "EU".into();
    catalog.servers.insert(2800, "MT: The Dream".into());
    catalog.server_regions.insert(2800, "EU".into());
    catalog.regions.insert(201, "Val Aureum".into());
    catalog.regions.insert(63001, "Velika".into());
    catalog.regions.insert(3001, "Velika Guard".into());
    catalog.regions.insert(9070, "Ravenous Gorge".into());
    let mut g1_sections = std::collections::HashMap::new();
    g1_sections.insert(
        1,
        SectionInfo {
            id: 1,
            name_id: 63001,
            map_id: "WMap_VK_City".into(),
            is_dungeon: false,
            continent_id: Some(7005),
            image: Some("velika_city".into()),
        },
    );
    let mut g2_sections = std::collections::HashMap::new();
    g2_sections.insert(
        10,
        SectionInfo {
            id: 10,
            name_id: 9070,
            map_id: "WMap_RG".into(),
            is_dungeon: true,
            continent_id: Some(9070),
            image: Some("ravenous_gorge".into()),
        },
    );
    let mut guards = std::collections::HashMap::new();
    guards.insert(
        1,
        GuardInfo {
            id: 1,
            name_id: 201,
            map_id: "WMap_VK_Guard".into(),
            continent_id: Some(7005),
            sections: g1_sections,
        },
    );
    guards.insert(
        2,
        GuardInfo {
            id: 2,
            name_id: 3001,
            map_id: "WMap_RG_Guard".into(),
            continent_id: None,
            sections: g2_sections,
        },
    );
    catalog.worlds.insert(
        1,
        WorldInfo {
            id: 1,
            name_id: 1,
            map_id: "WMap_World".into(),
            guards,
        },
    );

    let session = Session::install(
        &mut dispatch,
        Arc::new(catalog),
        500,
        Options::default(),
        Arc::new(|| 621_355_968_000_000_000 + 100 * 10_000_000),
    )
    .unwrap();

    // Login & zone into dungeon via S_LOAD_TOPO, then refine with S_VISIT_NEW_SECTION
    for (name, values) in [
        (
            "S_LOGIN",
            vec![
                ("gameId", F::UInt64(1)),
                ("serverId", F::UInt32(2800)),
                ("playerId", F::UInt32(42)),
                ("templateId", F::UInt32(10102)),
                ("alive", F::Bool(true)),
            ],
        ),
        ("S_LOAD_TOPO", vec![("zone", F::Int32(9070))]),
        (
            "S_VISIT_NEW_SECTION",
            vec![
                ("isFirstVisit", F::Bool(true)),
                ("mapId", F::UInt32(1)),
                ("guardId", F::UInt32(1)),
                ("sectionId", F::UInt32(1)),
            ],
        ),
    ] {
        let raw = frame(&mut dispatch, name, &values);
        dispatch.handle(raw, true, false).unwrap();
    }
    session.flush().unwrap();
    {
        let state = session.state.lock().unwrap();
        assert_eq!(state.server, 2800);
        assert_eq!(state.server_name, "MT: The Dream");
        assert_eq!(state.location, Some((1, 1, 1)));
        assert_eq!(
            state
                .catalog
                .section_full_name((1, 1, 1), state.server)
                .as_deref(),
            Some("Velika (EU)")
        );
        assert_eq!(
            state.catalog.section_image((1, 1, 1)),
            Some("velika_city")
        );
        assert_eq!(
            state.catalog.location_for_continent(9070),
            Some((1, 2, 10))
        );
    }

    // Spawn & hit boss (Clawrider) to enter active fight and trigger missing Debilitate check.
    for (name, values) in [
        (
            "S_BOSS_GAGE_INFO",
            vec![
                ("id", F::UInt64(99)),
                ("huntingZoneId", F::UInt32(9070)),
                ("templateId", F::UInt32(1000)),
                ("curHp", F::Int64(990)),
                ("maxHp", F::Int64(1000)),
            ],
        ),
        (
            "S_EACH_SKILL_RESULT",
            vec![
                ("source", F::UInt64(1)),
                ("target", F::UInt64(99)),
                ("value", F::Int64(10)),
                ("type", F::Int32(1)),
            ],
        ),
    ] {
        let raw = frame(&mut dispatch, name, &values);
        dispatch.handle(raw, true, false).unwrap();
    }
    session.flush().unwrap();

    let mut evaluator = Evaluator::new(Rules {
        rules: vec![Rule {
            active: true,
            ingame: true,
            priority: 1,
            out_of_combat: false,
            ignore_classes: vec![],
            blacklist: vec![],
            ids: BTreeMap::from([(10153100, 1)]),
            types: vec![],
            target: Target::Boss,
            trigger: Trigger::MissingDuringFight,
            remaining: 0,
            rewarn: 25,
            skill: 0,
            only_reset: false,
            actions: vec![Notify {
                title: "Debilitate".into(),
                body: "Missing".into(),
                duration: 3000,
                sound: None,
                icon: String::new(),
                priority: 1,
                whisper: String::new(),
            }],
        }],
    });
    {
        let mut state = session.state.lock().unwrap();
        assert!(state.active_fight_bosses.contains(&99));
        assert!(state.fight_started.is_some());
        let notes = state.notifications(&mut evaluator, 0, true, true, false, false);
        assert_eq!(notes.len(), 1);
        assert_eq!(notes[0].title, "Debilitate");
    }

    // The boss is hurt, but the player left combat: no timed alert until the player is back.
    // Other players' status does not matter.
    for (step, (who, status, alerts)) in [(1u64, 0, 0), (55, 1, 0), (1, 1, 1), (55, 0, 1)].into_iter().enumerate() {
        let raw = frame(&mut dispatch, "S_USER_STATUS", &[("gameId", F::UInt64(who)), ("status", F::Int32(status))]);
        dispatch.handle(raw, true, false).unwrap();
        session.flush().unwrap();
        let now = (step as i64 + 1) * 300_000_000;
        let notes = session.state.lock().unwrap().notifications(&mut evaluator, now, true, true, false, false);
        assert_eq!(notes.len(), alerts, "step {step}");
    }

    // Exiting / zoning via S_LOAD_TOPO clears active boss combat status, resets NPC hp/alive, bumps reset_seq, and stops Debilitate,
    // while retaining current_boss/encounter summary until explicitly reset or engaging another boss.
    let reset_zone = frame(&mut dispatch, "S_LOAD_TOPO", &[("zone", F::Int32(7005))]);
    dispatch.handle(reset_zone, true, false).unwrap();
    session.flush().unwrap();
    {
        let mut state = session.state.lock().unwrap();
        assert!(state.active_fight_bosses.is_empty());
        assert!(state.fight_started.is_none());
        assert_eq!(state.meter.current_boss, Some(99));
        assert_eq!(state.location, Some((1, 1, 1)));
        let notes = state.notifications(&mut evaluator, 50_000_000, true, true, false, false);
        assert!(notes.is_empty(), "expected no notifications after S_LOAD_TOPO, got {notes:?}");
    }

    // Re-engage boss and verify S_NPC_OCCUPIER_INFO (cid=0) clears active fight too.
    for (name, values) in [
        (
            "S_BOSS_GAGE_INFO",
            vec![
                ("id", F::UInt64(99)),
                ("huntingZoneId", F::UInt32(9070)),
                ("templateId", F::UInt32(1000)),
                ("curHp", F::Int64(950)),
                ("maxHp", F::Int64(1000)),
            ],
        ),
        (
            "S_EACH_SKILL_RESULT",
            vec![
                ("source", F::UInt64(1)),
                ("target", F::UInt64(99)),
                ("value", F::Int64(50)),
                ("type", F::Int32(1)),
            ],
        ),
    ] {
        let raw = frame(&mut dispatch, name, &values);
        dispatch.handle(raw, true, false).unwrap();
    }
    session.flush().unwrap();
    assert!(session.state.lock().unwrap().active_fight_bosses.contains(&99));
    let occ = frame(
        &mut dispatch,
        "S_NPC_OCCUPIER_INFO",
        &[("npc", F::UInt64(99)), ("cid", F::UInt64(0))],
    );
    dispatch.handle(occ, true, false).unwrap();
    session.flush().unwrap();
    assert!(session.state.lock().unwrap().active_fight_bosses.is_empty());
    assert!(session.state.lock().unwrap().fight_started.is_none());

    let rpc = || session.state.lock().unwrap().discord_activity(&Default::default(), "en").unwrap();
    // The searching flag is authoritative for both entering and leaving a queue.
    let dm = frame(
        &mut dispatch,
        "S_CHANGE_EVENT_MATCHING_STATE",
        &[("searching", F::Bool(true)), ("dungeon", F::Bool(true))],
    );
    dispatch.handle(dm, true, false).unwrap();
    session.flush().unwrap();
    assert_eq!(rpc()["details"], "In dungeon matching");
    assert!(rpc().get("timestamps").is_some());
    let fin = frame(&mut dispatch, "S_CHANGE_EVENT_MATCHING_STATE", &[("searching", F::Bool(false))]);
    dispatch.handle(fin, true, false).unwrap();
    session.flush().unwrap();
    assert_eq!(rpc()["details"], "Idle");
    assert!(rpc().get("timestamps").is_none());

    // LFG: C_REGISTER_PARTY_INFO and S_SHOW_PARTY_MATCH_INFO
    let reg = frame(
        &mut dispatch,
        "C_REGISTER_PARTY_INFO",
        &[("isRaid", F::Byte(0)), ("message", F::String("RG fast run".into()))],
    );
    dispatch.handle(reg, false, false).unwrap();
    session.flush().unwrap();
    assert_eq!(rpc()["details"], "LFG | RG fast run");
    assert!(rpc().get("timestamps").is_some());

    // S_RETURN_TO_LOBBY clears location, matching, lfg
    let lobby = frame(&mut dispatch, "S_RETURN_TO_LOBBY", &[]);
    dispatch.handle(lobby, true, false).unwrap();
    session.flush().unwrap();
    {
        let state = session.state.lock().unwrap();
        assert!(state.location.is_none());
    }
    assert_eq!(rpc()["details"], "Character selection");
    assert!(rpc().get("timestamps").is_none());
}

#[test]
fn deterministic_packet_verification_for_damage_timer_dps_encounters_resets_and_reconnects() {
    use toolbox_meter::presentation;

    let Some(source) = toolbox_core::test_env::reference_dir() else { return; };
    let mut dispatch = Dispatch::new(
        Arc::new(ProtocolCatalog::load(&source.join("data"), "pc", 100).unwrap()),
        Arc::new(PaddingTable::default()),
        376012,
        100,
        2,
        "pc",
        false,
    );
    let mut catalog = Catalog::default();
    for (template, name, boss, max_hp) in [
        (1, "Boss Alpha", true, 1_000_000),
        (2, "Boss Beta", true, 2_000_000),
        (3, "Boss Gamma", true, 3_000_000),
        (99, "Fire Elemental", false, 0),
    ] {
        catalog.npcs.insert(
            (100, template),
            Npc {
                zone: 100,
                template,
                name: name.into(),
                area: "Test Arena".into(),
                boss,
                max_hp,
            },
        );
    }
    let time = Arc::new(AtomicI64::new(50_000_000)); // t = 5s
    let clock = time.clone();
    let session = Session::install(
        &mut dispatch,
        Arc::new(catalog),
        500,
        Options::default(),
        Arc::new(move || clock.load(Ordering::Acquire)),
    )
    .unwrap();

    // 1. Setup players & Boss Alpha at t = 5s, plus aggro and heal (not damage).
    for (name, values) in [
        (
            "S_LOGIN",
            vec![
                ("gameId", F::UInt64(1)),
                ("serverId", F::UInt32(500)),
                ("playerId", F::UInt32(42)),
                ("templateId", F::UInt32(10102)),
                ("name", F::String("Attacker".into())),
            ],
        ),
        (
            "S_SPAWN_USER",
            vec![
                ("gameId", F::UInt64(2)),
                ("serverId", F::UInt32(500)),
                ("playerId", F::UInt32(43)),
                ("templateId", F::UInt32(10602)),
                ("name", F::String("Brawler".into())),
            ],
        ),
        (
            "S_SPAWN_NPC",
            vec![
                ("gameId", F::UInt64(10)),
                ("huntingZoneId", F::UInt32(100)),
                ("templateId", F::UInt32(1)),
            ],
        ),
        (
            "S_BOSS_GAGE_INFO",
            vec![
                ("id", F::UInt64(10)),
                ("huntingZoneId", F::UInt32(100)),
                ("templateId", F::UInt32(1)),
                ("curHp", F::Int64(1_000_000)),
                ("maxHp", F::Int64(1_000_000)),
            ],
        ),
        (
            "S_NPC_STATUS",
            vec![
                ("gameId", F::UInt64(10)),
                ("target", F::UInt64(1)),
            ],
        ),
        (
            "S_EACH_SKILL_RESULT",
            vec![
                ("source", F::UInt64(1)),
                ("target", F::UInt64(1)),
                ("value", F::Int64(500)),
                ("type", F::Int32(2)), // heal
            ],
        ),
    ] {
        let raw = frame(&mut dispatch, name, &values);
        assert_eq!(
            dispatch.handle(raw.clone(), true, false).unwrap(),
            Some(raw),
            "non-blocking passthrough for {name}"
        );
    }
    session.flush().unwrap();
    {
        let state = session.state.lock().unwrap();
        assert!(state.errors.is_empty(), "{:?}", state.errors);
        let summary = state.meter.summary(Selection::All);
        assert_eq!(summary.begin, None, "timer must not start before first damage");
        assert_eq!(summary.end, None);
        assert_eq!(summary.interval(), 0);
        assert_eq!(summary.total_damage, 0);
        assert_eq!(presentation::per_second(0, summary.interval()), 0);
    }

    // 2. First counted damage event at t = 10s, plus predicted (fake=true) & write_raw_packet.
    time.store(100_000_000, Ordering::Release); // t = 10s
    let hit1 = frame(
        &mut dispatch,
        "S_EACH_SKILL_RESULT",
        &[
            ("source", F::UInt64(1)),
            ("target", F::UInt64(10)),
            ("value", F::Int64(1000)),
            ("type", F::Int32(1)),
            ("crit", F::Byte(0)),
        ],
    );
    assert_eq!(
        dispatch.handle(hit1.clone(), true, false).unwrap(),
        Some(hit1.clone())
    );
    // Generated/predicted packet (fake = true) must be excluded to prevent double counting.
    assert_eq!(
        dispatch.handle(hit1.clone(), true, true).unwrap(),
        Some(hit1.clone())
    );
    // Generated synthetic packet via write_raw_packet must also be excluded.
    dispatch.write_raw_packet(false, hit1).unwrap();
    session.flush().unwrap();
    {
        let state = session.state.lock().unwrap();
        let summary = state.meter.summary(Selection::All);
        assert_eq!(summary.total_damage, 1000);
        assert_eq!(summary.begin, Some(100_000_000));
        assert_eq!(summary.end, Some(100_000_000));
        assert_eq!(summary.interval(), 0);
        assert_eq!(
            presentation::per_second(summary.total_damage, summary.interval()),
            1000,
            "zero-duration interval handled safely"
        );
        let p1 = state
            .meter
            .entities
            .get(1)
            .and_then(|e| e.player())
            .and_then(|key| summary.players.iter().find(|p| p.key == key))
            .unwrap();
        assert_eq!(p1.damage.amount, 1000);
        assert_eq!(p1.damage.per_second(summary.interval()), 0.0);
    }

    // 3. Crit hit by player 2 + periodic DoT + duplicate periodic DoT at t = 15s.
    time.store(150_000_000, Ordering::Release); // t = 15s
    let crit_hit = frame(
        &mut dispatch,
        "S_EACH_SKILL_RESULT",
        &[
            ("source", F::UInt64(2)),
            ("target", F::UInt64(10)),
            ("value", F::Int64(2000)),
            ("type", F::Int32(1)),
            ("crit", F::Byte(1)),
        ],
    );
    dispatch.handle(crit_hit, true, false).unwrap();

    let dot = frame(
        &mut dispatch,
        "S_CREATURE_CHANGE_HP",
        &[
            ("target", F::UInt64(10)),
            ("source", F::UInt64(1)),
            ("curHp", F::UInt64(996_500)),
            ("maxHp", F::UInt64(1_000_000)),
            ("diff", F::Int64(-500)),
            ("type", F::UInt32(1)),
            ("crit", F::Byte(1)),
            ("abnormId", F::UInt32(777)),
        ],
    );
    for _ in 0..2 {
        dispatch.handle(dot.clone(), true, false).unwrap();
    }
    session.flush().unwrap();

    // 4. Spawn pet owned by player 1 and attribute pet hits at t = 30s.
    time.store(300_000_000, Ordering::Release); // t = 30s
    for (name, values) in [
        (
            "S_SPAWN_NPC",
            vec![
                ("gameId", F::UInt64(50)),
                ("owner", F::UInt64(1)),
                ("huntingZoneId", F::UInt32(100)),
                ("templateId", F::UInt32(99)),
            ],
        ),
        (
            "S_EACH_SKILL_RESULT",
            vec![
                ("source", F::UInt64(50)),
                ("owner", F::UInt64(0)),
                ("target", F::UInt64(10)),
                ("value", F::Int64(1500)),
                ("type", F::Int32(1)),
            ],
        ),
        (
            "S_EACH_SKILL_RESULT",
            vec![
                ("source", F::UInt64(50)),
                ("owner", F::UInt64(1)),
                ("target", F::UInt64(10)),
                ("value", F::Int64(2000)),
                ("type", F::Int32(1)),
            ],
        ),
    ] {
        let raw = frame(&mut dispatch, name, &values);
        dispatch.handle(raw, true, false).unwrap();
    }
    session.flush().unwrap();
    {
        let state = session.state.lock().unwrap();
        assert!(state.errors.is_empty(), "{:?}", state.errors);
        assert!(state.active_fight_bosses.contains(&10));
        let summary = state.meter.summary(Selection::Target(10));
        assert_eq!(summary.begin, Some(100_000_000));
        assert_eq!(summary.end, Some(300_000_000));
        assert_eq!(summary.interval(), 200_000_000); // 20s
        assert_eq!(summary.total_damage, 7000);
        assert_eq!(
            presentation::per_second(summary.total_damage, summary.interval()),
            350
        );
        let k1 = state.meter.entities.get(1).and_then(|e| e.player()).unwrap();
        let k2 = state.meter.entities.get(2).and_then(|e| e.player()).unwrap();
        let p1 = summary.players.iter().find(|p| p.key == k1).unwrap();
        let p2 = summary.players.iter().find(|p| p.key == k2).unwrap();
        assert_eq!(p1.damage.amount, 5000); // 1000 direct + 500 DoT + 1500 + 2000 pet
        assert_eq!(p1.damage.pet_amount, 3500);
        assert_eq!(p1.damage.critical_hits, 1);
        assert_eq!(p1.damage.per_second(summary.interval()), 250.0);
        assert_eq!(p2.damage.amount, 2000);
        assert_eq!(p2.damage.critical_hits, 1);
        assert_eq!(p2.damage.per_second(summary.interval()), 100.0);
    }

    // 5. Advance clock to t = 60s without new damage: timer and DPS remain frozen at 20s.
    time.store(600_000_000, Ordering::Release); // t = 60s
    for (name, values) in [
        (
            "S_NPC_STATUS",
            vec![
                ("gameId", F::UInt64(10)),
                ("target", F::UInt64(2)),
            ],
        ),
        (
            "S_EACH_SKILL_RESULT",
            vec![
                ("source", F::UInt64(1)),
                ("target", F::UInt64(1)),
                ("value", F::Int64(300)),
                ("type", F::Int32(2)), // heal
            ],
        ),
    ] {
        let raw = frame(&mut dispatch, name, &values);
        dispatch.handle(raw, true, false).unwrap();
    }
    session.flush().unwrap();
    {
        let state = session.state.lock().unwrap();
        let summary = state.meter.summary(Selection::Target(10));
        assert_eq!(summary.begin, Some(100_000_000));
        assert_eq!(summary.end, Some(300_000_000));
        assert_eq!(summary.interval(), 200_000_000);
        assert_eq!(
            presentation::per_second(summary.total_damage, summary.interval()),
            350
        );
    }

    // 6. Encounter switching: spawn Boss Beta at t = 40s & hit at 40s and 50s.
    time.store(400_000_000, Ordering::Release); // t = 40s
    for (name, values) in [
        (
            "S_SPAWN_NPC",
            vec![
                ("gameId", F::UInt64(11)),
                ("huntingZoneId", F::UInt32(100)),
                ("templateId", F::UInt32(2)),
            ],
        ),
        (
            "S_BOSS_GAGE_INFO",
            vec![
                ("id", F::UInt64(11)),
                ("huntingZoneId", F::UInt32(100)),
                ("templateId", F::UInt32(2)),
                ("curHp", F::Int64(2_000_000)),
                ("maxHp", F::Int64(2_000_000)),
            ],
        ),
        (
            "S_EACH_SKILL_RESULT",
            vec![
                ("source", F::UInt64(1)),
                ("target", F::UInt64(11)),
                ("value", F::Int64(4000)),
                ("type", F::Int32(1)),
            ],
        ),
    ] {
        let raw = frame(&mut dispatch, name, &values);
        dispatch.handle(raw, true, false).unwrap();
    }
    time.store(500_000_000, Ordering::Release); // t = 50s
    let hit_b2 = frame(
        &mut dispatch,
        "S_EACH_SKILL_RESULT",
        &[
            ("source", F::UInt64(2)),
            ("target", F::UInt64(11)),
            ("value", F::Int64(2000)),
            ("type", F::Int32(1)),
        ],
    );
    dispatch.handle(hit_b2, true, false).unwrap();
    session.flush().unwrap();
    {
        let state = session.state.lock().unwrap();
        let s_alpha = state.meter.summary(Selection::Target(10));
        assert_eq!(s_alpha.total_damage, 7000);
        assert_eq!(s_alpha.interval(), 200_000_000);

        let s_beta = state.meter.summary(Selection::Target(11));
        assert_eq!(s_beta.total_damage, 6000);
        assert_eq!(s_beta.begin, Some(400_000_000));
        assert_eq!(s_beta.end, Some(500_000_000));
        assert_eq!(s_beta.interval(), 100_000_000); // 10s
        assert_eq!(
            presentation::per_second(s_beta.total_damage, s_beta.interval()),
            600
        );

        let s_all = state.meter.summary(Selection::All);
        assert_eq!(s_all.total_damage, 13_000);
        assert_eq!(s_all.interval(), 400_000_000); // 50s - 10s = 40s
    }

    // 7. Boss reset & manual reset: boss reset retains encounter until manual reset, then reset clears all.
    let occ_reset = frame(
        &mut dispatch,
        "S_NPC_OCCUPIER_INFO",
        &[("npc", F::UInt64(11)), ("cid", F::UInt64(0))],
    );
    dispatch.handle(occ_reset, true, false).unwrap();
    session.flush().unwrap();
    {
        let mut state = session.state.lock().unwrap();
        assert_eq!(state.meter.summary(Selection::Target(11)).total_damage, 6000);
        state.reset_current();
        assert_eq!(state.meter.summary(Selection::Target(11)).total_damage, 0);
        assert_eq!(state.meter.summary(Selection::Target(10)).total_damage, 7000);
        state.reset();
        assert_eq!(state.meter.summary(Selection::All).total_damage, 0);
        assert_eq!(state.meter.summary(Selection::All).interval(), 0);
    }

    // 8. Reconnect: S_RETURN_TO_LOBBY + S_LOGIN with new gameId=99 attributes new damage to same PlayerKey(500, 42).
    time.store(700_000_000, Ordering::Release); // t = 70s
    for (name, values) in [
        ("S_RETURN_TO_LOBBY", vec![]),
        (
            "S_LOGIN",
            vec![
                ("gameId", F::UInt64(99)),
                ("serverId", F::UInt32(500)),
                ("playerId", F::UInt32(42)),
                ("templateId", F::UInt32(10102)),
                ("name", F::String("Attacker".into())),
            ],
        ),
        (
            "S_SPAWN_NPC",
            vec![
                ("gameId", F::UInt64(12)),
                ("huntingZoneId", F::UInt32(100)),
                ("templateId", F::UInt32(3)),
            ],
        ),
        (
            "S_BOSS_GAGE_INFO",
            vec![
                ("id", F::UInt64(12)),
                ("huntingZoneId", F::UInt32(100)),
                ("templateId", F::UInt32(3)),
                ("curHp", F::Int64(3_000_000)),
                ("maxHp", F::Int64(3_000_000)),
            ],
        ),
        (
            "S_EACH_SKILL_RESULT",
            vec![
                ("source", F::UInt64(99)),
                ("target", F::UInt64(12)),
                ("value", F::Int64(2500)),
                ("type", F::Int32(1)),
            ],
        ),
    ] {
        let raw = frame(&mut dispatch, name, &values);
        dispatch.handle(raw, true, false).unwrap();
    }
    session.flush().unwrap();
    {
        let state = session.state.lock().unwrap();
        assert!(state.errors.is_empty(), "{:?}", state.errors);
        assert_eq!(state.meter.me, Some(99));
        let summary = state.meter.summary(Selection::Target(12));
        assert_eq!(summary.total_damage, 2500);
        assert_eq!(summary.begin, Some(700_000_000));
        assert_eq!(summary.end, Some(700_000_000));
        assert_eq!(summary.interval(), 0);
        let p = summary.players.iter().find(|p| {
            p.key == toolbox_meter::entity::PlayerKey {
                server: 500,
                player: 42,
            }
        });
        assert_eq!(p.map(|p| p.damage.amount), Some(2500));
    }
}
#[test]
fn party_member_skills_and_crits_survive_fps_hit_other_mutation() {
    let Some(source) = toolbox_core::test_env::reference_dir() else { return; };
    let mut dispatch = Dispatch::new(
        Arc::new(ProtocolCatalog::load(&source.join("data"), "pc", 100).unwrap()),
        Arc::new(PaddingTable::default()),
        376012,
        100,
        2,
        "pc",
        false,
    );
    let mut catalog = Catalog::default();
    catalog.npcs.insert(
        (100, 1),
        Npc {
            zone: 100,
            template: 1,
            name: "Clawrider".into(),
            area: "Training Ground".into(),
            boss: true,
            max_hp: 10_000_000,
        },
    );
    catalog.insert_skill(
        "Castanic",
        "Female",
        "Valkyrie",
        250_101,
        Skill {
            id: 250_101,
            name: "Bloodflower".into(),
            chained: false,
            detail: "".into(),
            icon: "".into(),
        },
    );
    catalog.insert_skill(
        "Human",
        "Female",
        "Priest",
        110_101,
        Skill {
            id: 110_101,
            name: "Triple Nemesis".into(),
            chained: false,
            detail: "".into(),
            icon: "".into(),
        },
    );
    let catalog = Arc::new(catalog);

    // Simulate fps-utils hooks (order 0.0 / 100010.0) mutating and silencing other players' skills.
    dispatch
        .hook_parsed(
            "fps-utils",
            "S_ACTION_STAGE",
            None,
            HookOptions {
                order: 100010.0,
                filter: HookFilter {
                    fake: Some(false),
                    incoming: Some(true),
                    modified: None,
                    silenced: None,
                },
                once: false,
            },
            |_, packet, _, _| {
                if matches!(packet.get("gameId"), Some(F::UInt64(id)) if *id != 1) {
                    ParsedHookOutcome::Silenced
                } else {
                    ParsedHookOutcome::Pass
                }
            },
        )
        .unwrap();
    dispatch
        .hook_parsed(
            "fps-utils",
            "S_EACH_SKILL_RESULT",
            None,
            HookOptions {
                order: 0.0,
                filter: HookFilter {
                    fake: Some(false),
                    incoming: Some(true),
                    modified: None,
                    silenced: None,
                },
                once: false,
            },
            |_, packet, _, _| {
                let source = match packet.get("source") {
                    Some(F::UInt64(id)) => *id,
                    _ => 0,
                };
                let target = match packet.get("target") {
                    Some(F::UInt64(id)) => *id,
                    _ => 0,
                };
                if source != 1 && target != 1 {
                    packet.insert("skill".into(), F::SkillId(SkillId::from_u64(0)));
                    packet.insert("crit".into(), F::Bool(false));
                    packet.insert("type".into(), F::Int16(0));
                    packet.insert("templateId".into(), F::Int32(0));
                    packet.insert("time".into(), F::Int32(0));
                    ParsedHookOutcome::Modified
                } else {
                    ParsedHookOutcome::Pass
                }
            },
        )
        .unwrap();

    let session = Session::install(
        &mut dispatch,
        catalog.clone(),
        500,
        Options::default(),
        Arc::new(|| 100_000_000),
    )
    .unwrap();

    for (name, values) in [
        (
            "S_LOGIN",
            vec![
                ("gameId", F::UInt64(1)),
                ("serverId", F::UInt32(500)),
                ("playerId", F::UInt32(10)),
                ("templateId", F::UInt32(10106)),
                ("name", F::String("nigiri".into())),
            ],
        ),
        (
            "S_SPAWN_USER",
            vec![
                ("gameId", F::UInt64(2)),
                ("serverId", F::UInt32(500)),
                ("playerId", F::UInt32(20)),
                ("templateId", F::Int32(10813)), // Castanic Female Valkyrie
                ("name", F::String("khaslana".into())),
            ],
        ),
        (
            "S_SPAWN_USER",
            vec![
                ("gameId", F::UInt64(3)),
                ("serverId", F::UInt32(500)),
                ("playerId", F::UInt32(30)),
                ("templateId", F::Int32(0)), // Missing template at spawn; backfilled on hit
                ("name", F::String("rize".into())),
            ],
        ),
        (
            "S_SPAWN_NPC",
            vec![
                ("gameId", F::UInt64(10)),
                ("huntingZoneId", F::UInt32(100)),
                ("templateId", F::UInt32(1)),
            ],
        ),
        (
            "S_BOSS_GAGE_INFO",
            vec![
                ("id", F::UInt64(10)),
                ("huntingZoneId", F::UInt32(100)),
                ("templateId", F::UInt32(1)),
                ("curHp", F::Int64(10_000_000)),
                ("maxHp", F::Int64(10_000_000)),
            ],
        ),
        (
            "S_ACTION_STAGE",
            vec![
                ("gameId", F::UInt64(2)),
                ("target", F::UInt64(10)),
                ("skill", F::SkillId(SkillId::from_u64(250_101))),
                ("stage", F::Int32(0)),
            ],
        ),
        (
            "S_EACH_SKILL_RESULT",
            vec![
                ("source", F::UInt64(2)),
                ("target", F::UInt64(10)),
                ("templateId", F::Int32(10813)),
                ("skill", F::SkillId(SkillId::from_u64(250_101))),
                ("value", F::Int64(500_000)),
                ("type", F::Int16(1)),
                ("crit", F::Bool(true)),
            ],
        ),
        (
            "S_EACH_SKILL_RESULT",
            vec![
                ("source", F::UInt64(3)),
                ("target", F::UInt64(10)),
                ("templateId", F::Int32(10907)), // Popori/Elin Priest (fallback to Human Female entry)
                ("skill", F::SkillId(SkillId::from_u64(110_101))),
                ("value", F::Int64(200_000)),
                ("type", F::Int16(1)),
                ("crit", F::Bool(true)),
            ],
        ),
    ] {
        let raw = frame(&mut dispatch, name, &values);
        dispatch.handle(raw, true, false).unwrap();
    }
    session.flush().unwrap();

    let state = session.state.lock().unwrap();
    assert!(state.errors.is_empty(), "{:?}", state.errors);

    let valk_report = report::player(
        &state.meter,
        &catalog,
        toolbox_meter::entity::PlayerKey {
            server: 500,
            player: 20,
        },
        Selection::Target(10),
    )
    .expect("Valkyrie party member report missing");
    assert_eq!(valk_report.player.damage.amount, 500_000);
    assert_eq!(valk_report.player.damage.direct_hits, 1);
    assert_eq!(valk_report.player.damage.direct_critical_hits, 1);
    let dmg_group = valk_report
        .groups
        .iter()
        .find(|g| g.kind == DamageKind::Damage)
        .expect("Damage skill group missing");
    assert_eq!(dmg_group.name, "Bloodflower");
    assert_eq!(dmg_group.variants[0].id, 250_101);
    assert_eq!(dmg_group.stats.direct_critical_hits, 1);
    let cast_group = valk_report
        .groups
        .iter()
        .find(|g| g.kind == DamageKind::Counter)
        .expect("Cast counter group missing");
    assert_eq!(cast_group.name, "Bloodflower");
    assert_eq!(cast_group.stats.hits, 1);

    let priest_report = report::player(
        &state.meter,
        &catalog,
        toolbox_meter::entity::PlayerKey {
            server: 500,
            player: 30,
        },
        Selection::Target(10),
    )
    .expect("Priest party member report missing");
    let priest_dmg = priest_report
        .groups
        .iter()
        .find(|g| g.kind == DamageKind::Damage)
        .expect("Priest damage group missing");
    assert_eq!(priest_dmg.name, "Triple Nemesis");
    assert_eq!(priest_dmg.variants[0].id, 110_101);
    assert_eq!(priest_dmg.stats.direct_critical_hits, 1);
}


/// Packets say what is on a player only while they are in sight, and under the id they have then.
#[test]
fn party_alerts_only_look_at_members_who_are_here() {
    use toolbox_meter::{
        entity::PlayerKey,
        events::{Evaluator, Rules},
    };
    const SHAKAN: u32 = 805102;
    let mut catalog = Catalog::default();
    let mut shakan = catalog.hotdots.get(8888889).into_owned();
    (shakan.id, shakan.name) = (SHAKAN, "Blessing of Shakan III".into());
    catalog.hotdots.entries.insert(SHAKAN, shakan);
    let Some((mut dispatch, session)) = setup_with(Arc::new(catalog), Arc::new(|| 10_000_000)) else { return };
    let mut send = |name: &str, values: &[(&str, F)]| {
        let raw = frame(&mut dispatch, name, values);
        dispatch.handle(raw, true, false).unwrap();
        session.flush().unwrap();
        let state = session.state.lock().unwrap();
        assert!(state.errors.is_empty(), "{name}: {:?}", state.errors);
    };
    let user = |id: u64, player: u32, name: &str| {
        vec![
            ("gameId", F::UInt64(id)),
            ("serverId", F::UInt32(500)),
            ("playerId", F::UInt32(player)),
            ("templateId", F::UInt32(10102)),
            ("name", F::String(name.into())),
            ("alive", F::Bool(true)),
        ]
    };
    let blessed = |id: u64| {
        vec![
            ("target", F::UInt64(id)),
            ("source", F::UInt64(1)),
            ("id", F::UInt32(SHAKAN)),
            ("stacks", F::Int32(1)),
        ]
    };
    let boss = [
        ("id", F::UInt64(99)),
        ("huntingZoneId", F::UInt32(9070)),
        ("templateId", F::UInt32(1000)),
        ("curHp", F::Int64(900)),
        ("maxHp", F::Int64(1000)),
    ];
    let rules = Rules::parse("<events><abnormality ingame=\"true\" target=\"PartySelfExcluded\" trigger=\"MissingDuringFight\" remaining_seconds_before_trigger=\"0\" rewarn_timeout_seconds=\"10\"><abnormalities><abnormality>805102</abnormality></abnormalities><actions><notify><balloon title_text=\"{player_name}\"/></notify></actions></abnormality></events>").unwrap();
    // Everyone who is called out in a minute.
    let called = || {
        let mut evaluator = Evaluator::new(rules.clone());
        let mut state = session.state.lock().unwrap();
        let mut names: Vec<_> = (0..60)
            .flat_map(|second| state.notifications(&mut evaluator, second * 10_000_000, true, true, false, false))
            .map(|note| note.title)
            .collect();
        names.sort();
        names.dedup();
        names
    };
    let nobody: [&str; 0] = [];

    // A character from before is not a member of the party that this one has.
    send("S_LOGIN", &user(5, 40, "Alt"));
    send("S_RETURN_TO_LOBBY", &[]);
    send("S_LOGIN", &user(1, 41, "Me"));
    for player in [41, 42, 43] {
        session.state.lock().unwrap().party.insert(PlayerKey { server: 500, player });
    }
    send("S_LOAD_TOPO", &[("zone", F::Int32(9070))]);
    send("S_SPAWN_USER", &user(20, 42, "Slayer"));
    send("S_SPAWN_USER", &user(30, 43, "Archer"));
    send("S_BOSS_GAGE_INFO", &boss);
    assert_eq!(called(), ["Archer", "Slayer"]);
    send("S_ABNORMALITY_BEGIN", &blessed(20));
    assert_eq!(called(), ["Archer"], "Only one of them has it");
    send("S_ABNORMALITY_BEGIN", &blessed(30));
    assert_eq!(called(), nobody);

    // Resetting the numbers doesn't take anyone's buffs.
    session.state.lock().unwrap().reset();
    send("S_BOSS_GAGE_INFO", &boss);
    assert_eq!(called(), nobody, "After a reset");

    // Everyone gets a new id in another area.
    send("S_LOAD_TOPO", &[("zone", F::Int32(9070))]);
    for (id, player, name) in [(21, 42, "Slayer"), (31, 43, "Archer")] {
        send("S_SPAWN_USER", &user(id, player, name));
        send("S_ABNORMALITY_BEGIN", &blessed(id));
    }
    send("S_BOSS_GAGE_INFO", &boss);
    assert_eq!(called(), nobody, "After changing areas");

    // Out of sight: nobody knows. Back with a new id, with the buff and then without it.
    send("S_DESPAWN_USER", &[("gameId", F::UInt64(21))]);
    assert_eq!(called(), nobody, "Out of sight");
    send("S_SPAWN_USER", &user(22, 42, "Slayer"));
    send("S_ABNORMALITY_BEGIN", &blessed(22));
    assert_eq!(called(), nobody, "Back again");
    // The old id was never taken away this time.
    send("S_SPAWN_USER", &user(23, 42, "Slayer"));
    send("S_ABNORMALITY_BEGIN", &blessed(23));
    assert_eq!(called(), nobody, "Under a new id");
    send("S_ABNORMALITY_END", &[("target", F::UInt64(23)), ("id", F::UInt32(SHAKAN))]);
    assert_eq!(called(), ["Slayer"], "It really ended");

    // The dead are left alone until they stand up.
    send("S_CREATURE_LIFE", &[("gameId", F::UInt64(23)), ("alive", F::Bool(false))]);
    assert_eq!(called(), nobody, "Dead");
    send("S_CREATURE_LIFE", &[("gameId", F::UInt64(23)), ("alive", F::Bool(true))]);
    assert_eq!(called(), ["Slayer"], "Alive again");
}
