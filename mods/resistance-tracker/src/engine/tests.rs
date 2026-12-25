use super::*;
use crate::defaults;
use std::sync::atomic::{AtomicU64, Ordering};
use toolbox_core::{Dispatch, PaddingTable, ProtocolCatalog};
use toolbox_native::{
    chat::Chat,
    client_data::ClientData,
    plugins::host,
    ports::Services,
    query::Broker,
    runtime::{Runtime, Scope},
    session::ClientServices,
    settings::Settings,
};

fn load_asura_catalog() -> Option<Arc<ProtocolCatalog>> {
    let profile = toolbox_native::test_env::release_dir()?;
    Some(Arc::new(ProtocolCatalog::load(&profile.join("data"), "pc", 100).unwrap()))
}

fn new_dispatch(catalog: Arc<ProtocolCatalog>, protocol_version: u32) -> Dispatch {
    Dispatch::new(
        catalog,
        Arc::new(PaddingTable::default()),
        protocol_version,
        100,
        2,
        "pc",
        false,
    )
}

fn wire_packet(d: &mut Dispatch, name: &str, data: Value) -> Option<Vec<u8>> {
    let (v, _) = d.get_compiled_definition(name, None).unwrap();
    let fields = packet::event(d, name, v, &data).unwrap();
    let bytes = d.write_packet_bytes(name, Some(v), &fields).unwrap();
    d.handle(bytes, name.starts_with("S_"), false).unwrap()
}

fn emitted_packets(d: &mut Dispatch, name: &str) -> Vec<BTreeMap<Name, FieldValue>> {
    let Some(code) = d.opcode_for_name(name) else {
        return Vec::new();
    };
    let raw: Vec<Vec<u8>> = d
        .emitted_packets
        .iter()
        .filter(|pkt| pkt.opcode == code)
        .map(|pkt| pkt.data.clone())
        .collect();
    raw.into_iter()
        .map(|bytes| d.parse_packet(name, None, &bytes).unwrap())
        .collect()
}

struct TestHarness {
    _root: tempfile::TempDir,
    runtime: Runtime,
    dispatch: Dispatch,
    chat: Arc<Chat>,
    settings: Arc<Settings>,
    port: Port,
    clock_ms: Arc<AtomicU64>,
    broker: Arc<Broker>,
    queries: Arc<Mutex<Vec<(u64, String, Value)>>>,
    data: Arc<ClientData>,
}

impl TestHarness {
    fn new(protocol_version: u32, config_json: Option<Value>, preload_dc: bool) -> Option<Self> {
        let root = tempfile::tempdir().unwrap();
        if let Some(cfg) = config_json {
            let mod_dir = root.path().join("modules/resistance-tracker");
            std::fs::create_dir_all(&mod_dir).unwrap();
            std::fs::write(
                mod_dir.join("config.json"),
                serde_json::to_vec_pretty(&cfg).unwrap(),
            )
            .unwrap();
        }
        let catalog = load_asura_catalog()?;
        let mut dispatch = new_dispatch(catalog, 376012);
        let mut runtime = Runtime::default();
        let owner = runtime.load("resistance-tracker", Scope::Network(1)).unwrap();
        let settings_bank = toolbox_native::settings::Bank::new(root.path());
        let clock_ms = Arc::new(AtomicU64::new(1_000_000));
        let clock_ref = clock_ms.clone();
        let clock: Millis = Arc::new(move || clock_ref.load(Ordering::Acquire));
        runtime.set_clock(clock.clone());

        let queries = Arc::new(Mutex::new(Vec::new()));
        let q_out = queries.clone();
        let broker = Broker::new(
            Arc::new(move |client, command, data| {
                q_out
                    .lock()
                    .unwrap()
                    .push((client, command.to_owned(), data));
                Ok(())
            }),
            clock.clone(),
        );

        let data = ClientData::start(1, 100, broker.clone()).unwrap();
        if preload_dc {
            let results = [
                json!([]),
                json!([]),
                json!([]),
                json!([]),
                json!([]),
                json!([
                    {
                        "attributes": { "id": 5001 },
                        "children": [{ "attributes": { "id": 1, "method": 2, "tickInterval": 0, "type": 1003, "value": -1000 } }]
                    },
                    {
                        "attributes": { "id": 5002 },
                        "children": [{ "attributes": { "id": 1, "method": 3, "tickInterval": 0, "type": 1004, "value": 0.8 } }]
                    },
                    {
                        "attributes": { "id": 203 },
                        "children": [{ "attributes": { "id": 1, "method": 2, "tickInterval": 0, "type": 1003, "value": 0 } }]
                    },
                    {
                        "attributes": { "id": 9999 },
                        "children": [{ "attributes": { "id": 1, "method": 2, "tickInterval": 0, "type": 1, "value": 500 } }]
                    }
                ]),
                json!([]),
            ];
            for (index, answer) in results.into_iter().enumerate() {
                let req = queries.lock().unwrap()[index].2.clone();
                broker
                    .receive(1, json!({ "id": req["id"], "success": true, "data": answer }))
                    .unwrap();
                data.poll().unwrap();
            }
            assert!(data.has_abnormalities());
            assert!(data.ready());
            queries.lock().unwrap().clear();
        }

        let random = toolbox_native::random::system();
        let services = Services {
            shared: Arc::new(Default::default()),
            wake: Default::default(),
            ping: Default::default(),
            tcp_stats: Default::default(),
            library: Default::default(),
            publisher: "eme".into(),
            game: Arc::new(toolbox_native::game::GameState::default()),
            model: None,
            client: Some(ClientServices {
                shared: None,
                game_pid: 0,
                input: None,
                web: None,
                external: None,
                client_id: 1,
                server_id: json!(1),
                server_name: "fixture".into(),
                language: String::new(),
                queries: broker.clone(),
                data: Some(data.clone()),
                settings: settings_bank.clone(),
                random: random.clone(),
            }),
            settings: settings_bank.clone(),
            random,
            labels: Default::default(),
            reloadable: Default::default(),
            lancer_blocks_predicted: Default::default(),
            ping_cache: Default::default(),
        };

        let cmd_settings = settings_bank.get("command").unwrap();
        cmd_settings.change("login_message", json!(false), false).unwrap();
        let chat = Chat::install(&mut runtime, &mut dispatch, cmd_settings, "eme", "live").unwrap();
        dispatch.protocol_version = protocol_version;
        let settings = settings_bank.get("resistance-tracker").unwrap();
        let port = install(
            root.path(),
            &mut host::runtime(&runtime),
            &owner,
            &mut dispatch,
            chat.clone(),
            clock,
            &host::services(ID, &services),
        )
        .unwrap();

        Some(Self {
            _root: root,
            runtime,
            dispatch,
            chat,
            settings,
            port,
            clock_ms,
            broker,
            queries,
            data,
        })
    }

    fn spawn_player(&mut self, game_id: u64) {
        wire_packet(
            &mut self.dispatch,
            "S_LOGIN",
            json!({ "gameId": game_id, "templateId": 10101, "alive": true, "name": "Tester" }),
        );
        wire_packet(
            &mut self.dispatch,
            "S_SPAWN_ME",
            json!({ "gameId": game_id, "alive": true, "loc": { "x": 0, "y": 0, "z": 0 } }),
        );
        self.advance(0);
        self.advance(2500);
        self.dispatch.emitted_packets.clear();
    }

    fn advance(&mut self, delta_ms: u64) {
        let next = self.clock_ms.fetch_add(delta_ms, Ordering::AcqRel) + delta_ms;
        self.runtime.advance(&mut self.dispatch, next).unwrap();
    }

    fn exec(&mut self, line: &str) {
        let args = toolbox_native::commands::parse_args(line).unwrap();
        let res = self.runtime.execute(&mut self.dispatch, &args).unwrap();
        assert!(res.is_some(), "Command not found: {line}");
    }

    fn poll(&mut self) {
        if let Some(poll) = &self.port.poll {
            poll(&mut self.dispatch).unwrap();
        }
    }
}

#[test]
fn math_parity_rounding_pierce_drop_and_effective_resistance() {
    // JS Math.round parity including negative half-way ties and IEEE-754 edge cases
    assert_eq!(math::js_round(0.5), 1);
    assert_eq!(math::js_round(-0.5), 0);
    assert_eq!(math::js_round(-1.5), -1);
    assert_eq!(math::js_round(-1.51), -2);
    assert_eq!(math::js_round(0.49999999999999994), 0);
    assert_eq!(math::js_round(-0.5000000000000001), -1);
    assert_eq!(math::js_round(f64::NAN), 0);

    // Pierce rate curve & cap
    assert_eq!(math::pierce_rate(-50.0), 0.0);
    assert_eq!(math::pierce_rate(0.0), 0.0);
    assert_eq!(math::pierce_rate(f64::NAN), 0.0);
    assert!((math::pierce_rate(10000.0) - 0.5).abs() < 1e-12);
    assert!((math::pierce_rate(40000.0) - 0.8).abs() < 1e-12);
    assert_eq!(math::pierce_rate(100000.0), 0.8);

    // Personal drop ignores non-positive base resistance and negative flat ignore
    assert_eq!(math::personal_drop(-5000.0, 0.5, 1000.0), 1000.0);
    assert_eq!(math::personal_drop(20000.0, 0.5, -100.0), 10000.0);
    assert_eq!(math::personal_drop(20000.0, 0.25, 1200.0), 6200.0);

    // Effective & true resistance rounding and -33333 floor clamp
    assert_eq!(math::effective_resistance(1000.0, 1000.5), 0);
    assert_eq!(math::effective_resistance(-30000.0, 5000.0), -33333);
    assert_eq!(math::compute_true_resistance(15000.0, 20000.0, 0.25, 1000.0), 9000);

    // Abnormality effects parsing (static, dynamic, multiplicative, tick skip, fallbacks)
    let abn = json!({
        "effects": [
            { "type": 1003, "method": 2, "tickInterval": 1000, "value": -9999 },
            { "type": 1003, "method": 2, "tick": 500, "value": -9999 },
            { "type": 1003, "method": 2, "tickInterval": 0, "value": -1200 },
            { "type": 1004, "method": 2, "value": 0 },
            { "type": 1003, "method": 3, "value": 0.85 },
            { "type": 1004, "method": 3, "value": 1.0 }
        ]
    });
    let meta = math::parse_abnormality_effects(12345, Some(&abn)).unwrap();
    assert_eq!(meta.phys_flat, -1200.0);
    assert_eq!(meta.mag_flat, 0.0);
    assert!((meta.phys_mult - 0.85).abs() < 1e-12);
    assert_eq!(meta.mag_mult, 1.0);
    assert!(meta.dynamic);
    assert!(meta.stackable);

    // Fallbacks when no 1003/1004 effects exist
    let fb_non_stack = math::parse_abnormality_effects(18852, Some(&json!({ "effects": [] }))).unwrap();
    assert_eq!(fb_non_stack.phys_flat, -5000.0);
    assert_eq!(fb_non_stack.mag_flat, -5000.0);
    assert!(!fb_non_stack.stackable);

    let fb_split = math::parse_abnormality_effects(31083060, None).unwrap();
    assert_eq!(fb_split.phys_flat, -5000.0);
    assert_eq!(fb_split.mag_flat, 10000.0);
    assert!(fb_split.stackable);

    assert!(math::parse_abnormality_effects(777777, Some(&json!({ "effects": [] }))).is_none());

    // Tooltip extraction & dual-shred mirroring
    assert!(math::extract_tooltip_values(Some(&json!([])), Some(203)).is_none());
    let dual = math::extract_tooltip_values(
        Some(&json!([{ "type": 1003, "value": -4321.9 }])),
        Some(203),
    )
    .unwrap();
    assert_eq!(dual.phys, -4321);
    assert_eq!(dual.mag, -4321);

    let single = math::extract_tooltip_values(
        Some(&json!([{ "type": 1004, "value": -2500.2 }])),
        Some(55555),
    )
    .unwrap();
    assert_eq!(single.phys, 0);
    assert_eq!(single.mag, -2500);
}

#[test]
fn protocol_binding_known_custom_and_conflict_guard() {
    let Some(catalog) = load_asura_catalog() else { return; };

    // 1. Known protocol 376012 binds 61950 and detects tooltip support
    let tmp = tempfile::tempdir().unwrap();
    let mut d = new_dispatch(catalog.clone(), 376012);
    let chat = Chat::install(
        &mut Runtime::default(),
        &mut d,
        Settings::load(&tmp.path().join("cmd.json"), "command").unwrap(),
        "eme",
        "live",
    )
    .unwrap();
    let info = protocol::install_protocol(&mut d, &defaults(), &*chat);
    assert!(info.ready);
    assert_eq!(info.opcode, Some(61950));
    assert!(info.can_request_tooltip);
    assert_eq!(d.opcode_for_name(protocol::PACKET_NAME), Some(61950));
    assert!(d.definition_source(protocol::PACKET_NAME, 1).is_ok());

    // 2. Unknown protocol without customOpcodes fails cleanly but registers /8 res command
    let Some(harness) = TestHarness::new(999999, None, false) else { return; };
    assert!(harness.dispatch.opcode_for_name(protocol::PACKET_NAME).is_none());
    assert!(harness
        .chat
        .logs()
        .iter()
        .any(|line| line.contains("No S_NPC_RESISTANCE opcode configured for protocol 999999")));
    drop(harness);

    // 3. Unknown protocol with customOpcodes binds cleanly
    let Some(harness_custom) = TestHarness::new(
        999999,
        Some(json!({ "version": 3, "data": { "customOpcodes": { "999999": "54321" } } })),
        false,
    ) else { return; };
    assert_eq!(
        harness_custom.dispatch.opcode_for_name(protocol::PACKET_NAME),
        Some(54321)
    );

    // 4. Opcode conflict guard refuses to overwrite existing mapping
    let mut d_conflict = new_dispatch(catalog, 376012);
    d_conflict.add_opcode("EXISTING_PACKET", 61950);
    let info_conflict = protocol::install_protocol(&mut d_conflict, &defaults(), &*chat);
    assert!(!info_conflict.ready);
    assert_eq!(d_conflict.name_for_opcode(61950), Some("EXISTING_PACKET"));
    assert!(d_conflict.opcode_for_name(protocol::PACKET_NAME).is_none());
}

#[test]
fn settings_defaults_and_migration_parity() {
    let dir = tempfile::tempdir().unwrap();

    // Missing file -> v3.0 defaults
    let missing_path = dir.path().join("missing.json");
    let s1 = Settings::load(&missing_path, "resistance-tracker").unwrap();
    assert_eq!(s1.data(), defaults());

    // Older version migration & invalid value coercion while preserving unknown keys
    let old_path = dir.path().join("old.json");
    std::fs::write(
        &old_path,
        serde_json::to_vec(&json!({
            "version": 1,
            "data": {
                "enabled": "yes",
                "mode": "bogus",
                "minThrottle": "1500.5",
                "debug": true,
                "customOpcodes": [],
                "overrides": null,
                "userNote": "keep"
            }
        }))
        .unwrap(),
    )
    .unwrap();
    let s2 = Settings::load(&old_path, "resistance-tracker").unwrap();
    let d2 = s2.data();
    assert_eq!(d2["enabled"], true);
    assert_eq!(d2["mode"], "accurate");
    assert_eq!(d2["minThrottle"], 1501);
    assert_eq!(d2["debug"], true);
    assert_eq!(d2["customOpcodes"], json!({}));
    assert_eq!(d2["overrides"], json!({}));
    assert_eq!(d2["userNote"], "keep");

    // Existing v3 config with missing keys & out-of-range throttle gets normalized too
    let v3_path = dir.path().join("v3.json");
    std::fs::write(
        &v3_path,
        serde_json::to_vec(&json!({
            "version": 3,
            "data": {
                "enabled": false,
                "minThrottle": 200
            }
        }))
        .unwrap(),
    )
    .unwrap();
    let s3 = Settings::load(&v3_path, "resistance-tracker").unwrap();
    let d3 = s3.data();
    assert_eq!(d3["enabled"], false);
    assert_eq!(d3["mode"], "accurate");
    assert_eq!(d3["minThrottle"], 20000);
    assert_eq!(d3["debug"], false);
    assert_eq!(d3["customOpcodes"], json!({}));
    assert_eq!(d3["overrides"], json!({}));

    // version: null -> defaults
    let null_ver_path = dir.path().join("null_ver.json");
    std::fs::write(
        &null_ver_path,
        serde_json::to_vec(&json!({ "version": null, "data": { "enabled": false } })).unwrap(),
    )
    .unwrap();
    let s4 = Settings::load(&null_ver_path, "resistance-tracker").unwrap();
    assert_eq!(s4.data(), defaults());
}

#[test]
fn clean_cached_override_accurate_prediction_and_commands_parity() {
    let Some(mut h) = TestHarness::new(376012, None, true) else { return; };
    h.spawn_player(72057594037927939);

    // Player stats: physPierce=10000 (rate=0.5), physIgnore=1000; magPierce=0, magIgnore=500
    wire_packet(
        &mut h.dispatch,
        "S_PLAYER_STAT_UPDATE",
        json!({
            "piercingPhysical": 6000.0,
            "piercingPhysicalBonus": 4000.0,
            "piercingMagical": 0.0,
            "piercingMagicalBonus": 0.0,
            "defenseReductionPhysical": 700,
            "defenseReductionPhysicalBonus": 300,
            "defenseReductionMagical": 500,
            "defenseReductionMagicalBonus": 0
        }),
    );

    // Player's own abnormality must be ignored
    wire_packet(
        &mut h.dispatch,
        "S_ABNORMALITY_BEGIN",
        json!({ "target": 72057594037927939_u64, "source": 72057594037927939_u64, "id": 5001, "duration": 10000, "stacks": 2 }),
    );

    // Boss 9001 (zone 100:200) spawns with 2 stacks of static shred 5001 (-2000 phys) and 0.8 mag mult 5002
    wire_packet(
        &mut h.dispatch,
        "S_BOSS_GAGE_INFO",
        json!({ "id": 9001, "huntingZoneId": 100, "templateId": 200, "target": 0, "curHp": 1000, "maxHp": 1000 }),
    );
    wire_packet(
        &mut h.dispatch,
        "S_ABNORMALITY_BEGIN",
        json!({ "target": 9001, "source": 1, "id": 5001, "duration": 10000, "stacks": 2 }),
    );
    wire_packet(
        &mut h.dispatch,
        "S_ABNORMALITY_BEGIN",
        json!({ "target": 9001, "source": 1, "id": 5002, "duration": 10000, "stacks": 1 }),
    );

    // Server sends raw phys=18000 (so clean base phys = 20000), mag=16000 (clean base mag = 20000)
    // Drop: phys = 20000 * 0.5 + 1000 = 11000 -> disp phys = 7000; mag = 500 -> disp mag = 15500
    let rewritten = wire_packet(
        &mut h.dispatch,
        protocol::PACKET_NAME,
        json!({ "gameId": 9001, "physicalResistance": 18000, "magicalResistance": 16000 }),
    )
    .unwrap();
    let parsed = h.dispatch.parse_packet(protocol::PACKET_NAME, Some(1), &rewritten).unwrap();
    assert_eq!(parsed["physicalResistance"], FieldValue::Int32(7000));
    assert_eq!(parsed["magicalResistance"], FieldValue::Int32(15500));

    // Stat update refreshes active boss immediately via synthetic packet
    h.dispatch.emitted_packets.clear();
    wire_packet(
        &mut h.dispatch,
        "S_PLAYER_STAT_UPDATE",
        json!({
            "piercingPhysical": 10000.0,
            "piercingPhysicalBonus": 0.0,
            "piercingMagical": 0.0,
            "piercingMagicalBonus": 0.0,
            "defenseReductionPhysical": 2000,
            "defenseReductionPhysicalBonus": 0,
            "defenseReductionMagical": 500,
            "defenseReductionMagicalBonus": 0
        }),
    );
    let sent = emitted_packets(&mut h.dispatch, protocol::PACKET_NAME);
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0]["physicalResistance"], FieldValue::Int32(6000));
    assert_eq!(sent[0]["magicalResistance"], FieldValue::Int32(15500));

    // Toggle OFF restores raw server values; toggle ON restores effective values
    h.dispatch.emitted_packets.clear();
    h.exec("res off");
    let off_sent = emitted_packets(&mut h.dispatch, protocol::PACKET_NAME);
    assert_eq!(off_sent.len(), 1);
    assert_eq!(off_sent[0]["physicalResistance"], FieldValue::Int32(18000));
    assert_eq!(off_sent[0]["magicalResistance"], FieldValue::Int32(16000));

    // Live GUI settings edit re-enables and refreshes on poll
    h.dispatch.emitted_packets.clear();
    h.settings.change("enabled", json!(true), false).unwrap();
    h.poll();
    let on_sent = emitted_packets(&mut h.dispatch, protocol::PACKET_NAME);
    assert_eq!(on_sent.len(), 1);
    assert_eq!(on_sent[0]["physicalResistance"], FieldValue::Int32(6000));

    // Despawn 9001, spawn 9002 with same 100:200 + dynamic shred 203 -> uses sessionBaseCache without tooltip request!
    wire_packet(&mut h.dispatch, "S_DESPAWN_NPC", json!({ "gameId": 9001, "type": 5 }));
    h.dispatch.emitted_packets.clear();
    wire_packet(
        &mut h.dispatch,
        "S_BOSS_GAGE_INFO",
        json!({ "id": 9002, "huntingZoneId": 100, "templateId": 200, "target": 0, "curHp": 1000, "maxHp": 1000 }),
    );
    wire_packet(
        &mut h.dispatch,
        "S_ABNORMALITY_BEGIN",
        json!({ "target": 9002, "source": 1, "id": 203, "duration": 10000, "stacks": 1 }),
    );
    assert!(emitted_packets(&mut h.dispatch, "C_REQUEST_ABNORMALITY_TOOLTIP_VALUE").is_empty());
    let cached_rw = wire_packet(
        &mut h.dispatch,
        protocol::PACKET_NAME,
        json!({ "gameId": 9002, "physicalResistance": 15000, "magicalResistance": 15000 }),
    )
    .unwrap();
    let cached_parsed = h.dispatch.parse_packet(protocol::PACKET_NAME, Some(1), &cached_rw).unwrap();
    // Base is still 20000/20000 -> drop 12000/500 -> 3000/14500
    assert_eq!(cached_parsed["physicalResistance"], FieldValue::Int32(3000));
    assert_eq!(cached_parsed["magicalResistance"], FieldValue::Int32(14500));

    // Unseen boss 9003 (100:201) with dynamic shred 203 in accurate mode -> requests tooltip + throttles + updates on reply
    h.dispatch.emitted_packets.clear();
    wire_packet(
        &mut h.dispatch,
        "S_BOSS_GAGE_INFO",
        json!({ "id": 9003, "huntingZoneId": 100, "templateId": 201, "target": 0, "curHp": 1000, "maxHp": 1000 }),
    );
    wire_packet(
        &mut h.dispatch,
        "S_ABNORMALITY_BEGIN",
        json!({ "target": 9003, "source": 1, "id": 203, "duration": 10000, "stacks": 1 }),
    );
    assert_eq!(
        emitted_packets(&mut h.dispatch, "C_REQUEST_ABNORMALITY_TOOLTIP_VALUE").len(),
        1
    );
    wire_packet(
        &mut h.dispatch,
        protocol::PACKET_NAME,
        json!({ "gameId": 9003, "physicalResistance": 10000, "magicalResistance": 10000 }),
    );
    // Still only 1 tooltip request before throttle expires on refresh with unchanged stacks
    h.advance(5000);
    wire_packet(
        &mut h.dispatch,
        "S_ABNORMALITY_REFRESH",
        json!({ "target": 9003, "id": 203, "duration": 10000, "stacks": 1 }),
    );
    assert_eq!(
        emitted_packets(&mut h.dispatch, "C_REQUEST_ABNORMALITY_TOOLTIP_VALUE").len(),
        1
    );
    // Receive tooltip value (-4000 phys -> mirrored to -4000 mag for dual shred 203)
    // Estimated base becomes 10000 - (-4000) = 14000 -> drop = 14000 * 0.5 + 2000 = 9000 -> disp phys = 1000, mag = 9500
    h.dispatch.emitted_packets.clear();
    wire_packet(
        &mut h.dispatch,
        "S_ABNORMALITY_TOOLTIP_VALUE",
        json!({ "gameId": 9003, "id": 203, "values": [{ "type": 1003, "value": -4000.0 }] }),
    );
    let updated = emitted_packets(&mut h.dispatch, protocol::PACKET_NAME);
    assert_eq!(updated.len(), 1);
    assert_eq!(updated[0]["physicalResistance"], FieldValue::Int32(1000));
    assert_eq!(updated[0]["magicalResistance"], FieldValue::Int32(9500));

    // After minThrottle elapses, refresh sends a new tooltip request
    h.exec("res delay 5000");
    h.advance(5000);
    h.dispatch.emitted_packets.clear();
    wire_packet(
        &mut h.dispatch,
        "S_ABNORMALITY_REFRESH",
        json!({ "target": 9003, "id": 203, "duration": 10000, "stacks": 1 }),
    );
    assert_eq!(
        emitted_packets(&mut h.dispatch, "C_REQUEST_ABNORMALITY_TOOLTIP_VALUE").len(),
        1
    );

    // Manual override commands (setbase / clearbase / status / reset / mode prediction / debug)
    h.dispatch.emitted_packets.clear();
    h.exec("res setbase 30000 10000");
    let ov_sent = emitted_packets(&mut h.dispatch, protocol::PACKET_NAME);
    assert_eq!(ov_sent.len(), 1);
    // drop phys = 30000*0.5 + 2000 = 17000 -> 10000 - 17000 = -7000; mag = 10000 - 500 = 9500
    assert_eq!(ov_sent[0]["physicalResistance"], FieldValue::Int32(-7000));
    assert_eq!(h.settings.data()["overrides"]["100:201"], json!({ "physical": 30000, "magical": 10000 }));

    h.exec("res status");
    h.exec("res debug");
    h.exec("res clearbase");
    assert!(h.settings.data()["overrides"].get("100:201").is_none());

    h.exec("res mode prediction");
    h.exec("res reset");
    h.dispatch.emitted_packets.clear();
    wire_packet(
        &mut h.dispatch,
        "S_BOSS_GAGE_INFO",
        json!({ "id": 9004, "huntingZoneId": 100, "templateId": 202, "target": 0, "curHp": 1000, "maxHp": 1000 }),
    );
    wire_packet(
        &mut h.dispatch,
        "S_ABNORMALITY_BEGIN",
        json!({ "target": 9004, "source": 1, "id": 203, "duration": 10000, "stacks": 1 }),
    );
    assert!(emitted_packets(&mut h.dispatch, "C_REQUEST_ABNORMALITY_TOOLTIP_VALUE").is_empty());
    let pred_rw1 = wire_packet(
        &mut h.dispatch,
        protocol::PACKET_NAME,
        json!({ "gameId": 9004, "physicalResistance": 15000, "magicalResistance": 10000 }),
    )
    .unwrap();
    let pred_p1 = h.dispatch.parse_packet(protocol::PACKET_NAME, Some(1), &pred_rw1).unwrap();
    // Predicted base = 15000/10000 -> drop 9500/500 -> 5500/9500
    assert_eq!(pred_p1["physicalResistance"], FieldValue::Int32(5500));
    assert_eq!(pred_p1["magicalResistance"], FieldValue::Int32(9500));

    // Prediction base stays frozen while dynamic shred remains active and raw resistance changes
    let pred_rw2 = wire_packet(
        &mut h.dispatch,
        protocol::PACKET_NAME,
        json!({ "gameId": 9004, "physicalResistance": 18000, "magicalResistance": 12000 }),
    )
    .unwrap();
    let pred_p2 = h.dispatch.parse_packet(protocol::PACKET_NAME, Some(1), &pred_rw2).unwrap();
    assert_eq!(pred_p2["physicalResistance"], FieldValue::Int32(8500));
    assert_eq!(pred_p2["magicalResistance"], FieldValue::Int32(11500));

    // Status message output verification (still in prediction mode while dynamic shred is active)
    h.dispatch.emitted_packets.clear();
    h.exec("res status");
    let chats: Vec<String> = emitted_packets(&mut h.dispatch, "S_PRIVATE_CHAT")
        .into_iter()
        .filter_map(|m| match m.get("message") {
            Some(FieldValue::String(s)) => Some(s.clone()),
            _ => None,
        })
        .collect();
    assert!(chats.iter().any(|c| c.contains("[BTR] Enabled: true | Mode: prediction")));
    assert!(chats.iter().any(|c| c.contains("Boss 100:202 [prediction]")));

    // Once dynamic shred ends, the next resistance tick captures and locks the clean base (18000/12000)
    wire_packet(
        &mut h.dispatch,
        "S_ABNORMALITY_END",
        json!({ "target": 9004, "id": 203 }),
    );
    let clean_rw = wire_packet(
        &mut h.dispatch,
        protocol::PACKET_NAME,
        json!({ "gameId": 9004, "physicalResistance": 18000, "magicalResistance": 12000 }),
    )
    .unwrap();
    let clean_p = h.dispatch.parse_packet(protocol::PACKET_NAME, Some(1), &clean_rw).unwrap();
    // Clean base 18000/12000 -> drop 18000*0.5 + 2000 = 11000 / 500 -> 7000 / 11500
    assert_eq!(clean_p["physicalResistance"], FieldValue::Int32(7000));
    assert_eq!(clean_p["magicalResistance"], FieldValue::Int32(11500));

    // Death via S_CREATURE_LIFE removes boss; S_LOAD_TOPO / S_RETURN_TO_LOBBY clear zone & stats
    wire_packet(
        &mut h.dispatch,
        "S_CREATURE_LIFE",
        json!({ "gameId": 9004, "loc": { "x": 0, "y": 0, "z": 0 }, "alive": false }),
    );
    wire_packet(
        &mut h.dispatch,
        "S_LOAD_TOPO",
        json!({ "zone": 7001, "loc": { "x": 0, "y": 0, "z": 0 }, "quick": false }),
    );
    wire_packet(&mut h.dispatch, "S_RETURN_TO_LOBBY", json!({}));

    assert!(h.dispatch.hook_errors.is_empty(), "{:?}", h.dispatch.hook_errors);
}

#[test]
fn lazy_dc_query_populates_meta_and_requests_tooltip_on_poll() {
    let Some(mut h) = TestHarness::new(376012, None, false) else { return; };
    assert!(!h.data.has_abnormalities());
    h.spawn_player(1001);
    wire_packet(
        &mut h.dispatch,
        "S_PLAYER_STAT_UPDATE",
        json!({
            "piercingPhysical": 10000.0,
            "piercingPhysicalBonus": 0.0,
            "piercingMagical": 0.0,
            "piercingMagicalBonus": 0.0,
            "defenseReductionPhysical": 1000,
            "defenseReductionPhysicalBonus": 0,
            "defenseReductionMagical": 0,
            "defenseReductionMagicalBonus": 0
        }),
    );

    wire_packet(
        &mut h.dispatch,
        "S_BOSS_GAGE_INFO",
        json!({ "id": 9100, "huntingZoneId": 300, "templateId": 400, "target": 0, "curHp": 500, "maxHp": 500 }),
    );
    wire_packet(
        &mut h.dispatch,
        "S_ABNORMALITY_BEGIN",
        json!({ "target": 9100, "source": 1, "id": 203, "duration": 10000, "stacks": 1 }),
    );
    wire_packet(
        &mut h.dispatch,
        protocol::PACKET_NAME,
        json!({ "gameId": 9100, "physicalResistance": 10000, "magicalResistance": 10000 }),
    );

    let pending_req = {
        let qs = h.queries.lock().unwrap();
        qs.iter()
            .find(|(_, _, data)| data["query"] == "/Abnormality/Abnormal@id=?")
            .map(|(_, _, data)| data.clone())
            .expect("Expected lazy dcquery for abnormality 203")
    };
    assert_eq!(pending_req["arguments"], json!([203]));

    h.broker
        .receive(
            1,
            json!({
                "id": pending_req["id"],
                "success": true,
                "data": [{
                    "attributes": { "id": 203 },
                    "children": [{ "attributes": { "id": 1, "method": 2, "tickInterval": 0, "type": 1003, "value": 0 } }]
                }]
            }),
        )
        .unwrap();

    h.dispatch.emitted_packets.clear();
    h.poll();
    let reqs = emitted_packets(&mut h.dispatch, "C_REQUEST_ABNORMALITY_TOOLTIP_VALUE");
    assert_eq!(reqs.len(), 1);
    assert_eq!(reqs[0]["gameId"], FieldValue::UInt64(9100));
    assert_eq!(reqs[0]["id"], FieldValue::UInt32(203));
    assert!(h.dispatch.hook_errors.is_empty(), "{:?}", h.dispatch.hook_errors);
}

#[test]
fn save_state_and_restore_state_preserve_session_and_refresh_on_poll() {
    let Some(mut h1) = TestHarness::new(376012, None, true) else { return; };
    let my_id = 72057594037927939_u64;
    h1.spawn_player(my_id);
    wire_packet(
        &mut h1.dispatch,
        "S_PLAYER_STAT_UPDATE",
        json!({
            "piercingPhysical": 10000.0,
            "piercingPhysicalBonus": 0.0,
            "piercingMagical": 0.0,
            "piercingMagicalBonus": 0.0,
            "defenseReductionPhysical": 1000,
            "defenseReductionPhysicalBonus": 0,
            "defenseReductionMagical": 0,
            "defenseReductionMagicalBonus": 0
        }),
    );
    wire_packet(
        &mut h1.dispatch,
        "S_BOSS_GAGE_INFO",
        json!({ "id": 9200, "huntingZoneId": 400, "templateId": 500, "target": 0, "curHp": 1000, "maxHp": 1000 }),
    );
    wire_packet(
        &mut h1.dispatch,
        "S_ABNORMALITY_BEGIN",
        json!({ "target": 9200, "source": 1, "id": 5001, "duration": 10000, "stacks": 1 }),
    );
    wire_packet(
        &mut h1.dispatch,
        protocol::PACKET_NAME,
        json!({ "gameId": 9200, "physicalResistance": 19000, "magicalResistance": 12000 }),
    );

    let saved = h1.port.save_state.as_ref().unwrap()();
    assert_eq!(saved["myGameId"], json!(my_id));
    assert_eq!(saved["activeBossId"], json!(9200_u64));

    // Restore into a new instance whose config has enabled=false -> poll immediately emits raw resistance
    let Some(mut h2) = TestHarness::new(
        376012,
        Some(json!({ "version": 3, "data": { "enabled": false } })),
        true,
    ) else { return; };
    h2.dispatch.emitted_packets.clear();
    h2.port.restore_state.as_ref().unwrap()(saved);
    h2.poll();

    let sent = emitted_packets(&mut h2.dispatch, protocol::PACKET_NAME);
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0]["gameId"], FieldValue::UInt64(9200));
    assert_eq!(sent[0]["physicalResistance"], FieldValue::Int32(19000));
    assert_eq!(sent[0]["magicalResistance"], FieldValue::Int32(12000));
    assert!(h1.dispatch.hook_errors.is_empty(), "{:?}", h1.dispatch.hook_errors);
    assert!(h2.dispatch.hook_errors.is_empty(), "{:?}", h2.dispatch.hook_errors);
}
