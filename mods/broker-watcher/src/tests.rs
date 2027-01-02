use super::{
    catalog::{
        build_asura_376012_search_packet, default_981035_search_packet_b64, is_random_roll,
        is_support_option, is_supported_mahtnan_item, support_roll_stat, ASURA_PROTOCOL_VERSION,
        DEFAULT_ITEM_ID, DEFAULT_SCOPE, STORM_SUPPRESSOR_V_ID,
    },
    engine::{format_gold, html_escape, install, PAGE, SEARCH},
    store::{default_settings_doc, validate_query_packet, validate_settings_doc, EquipmentRules},
    tooltip::{build_request, decode_detail, matches_rules, ListingRow},
    ID,
};
use toolbox_native::{
    chat::Chat,
    client_data::ClientData,
    game::{GameState, State as GameLifecycleState},
    game_model::Model,
    plugins::host,
    ports::{Millis, Services},
    query::Broker,
    runtime::{Owner, Runtime, Scope},
    session::ClientServices,
    settings::Bank,
};
use base64::{engine::general_purpose::STANDARD, Engine as _};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    fs,
    path::Path,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Mutex,
    },
    time::Instant,
};
use toolbox_core::{Dispatch, FieldValue, PaddingTable, ProtocolCatalog};

fn load_real_376012_dispatch() -> Dispatch {
    let data_dir = toolbox_native::test_env::release_dir()
        .map(|dir| dir.join("data"))
        .unwrap_or_else(|| {
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .ancestors()
                .nth(2)
                .unwrap()
                .join("release")
                .join("data")
        });
    let catalog = Arc::new(ProtocolCatalog::load(&data_dir, "pc", 100).expect("load data.json"));
    let padding =
        Arc::new(PaddingTable::load_from_file(&data_dir.join("padding.json")).expect("load padding.json"));
    Dispatch::new(
        catalog,
        padding,
        ASURA_PROTOCOL_VERSION,
        100,
        2,
        "pc",
        true,
    )
}

struct Harness {
    _temp: tempfile::TempDir,
    root: std::path::PathBuf,
    now: Arc<AtomicU64>,
    runtime: Runtime,
    dispatch: Dispatch,
    _chat: Arc<Chat>,
    _game: Arc<GameState>,
    _model: Arc<Model>,
    port: toolbox_plugin::ports::Port,
    owner: Owner,
}

impl Harness {
    fn new(settings_override: Option<Value>) -> Self {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().to_path_buf();
        if let Some(doc) = settings_override {
            let dir = root.join("modules").join("broker-watcher");
            fs::create_dir_all(&dir).unwrap();
            fs::write(
                dir.join("settings.json"),
                serde_json::to_vec_pretty(&doc).unwrap(),
            )
            .unwrap();
        }

        let now = Arc::new(AtomicU64::new(1_796_300_000_000));
        let now_rt = Arc::clone(&now);
        let clock: Millis = Arc::new(move || now_rt.load(Ordering::SeqCst));

        let mut runtime = Runtime::default();
        runtime.set_clock(clock.clone());
        let mut dispatch = load_real_376012_dispatch();

        let bank = Bank::new(&root);
        let cmd_settings = bank.get("command").unwrap();
        cmd_settings
            .change("login_message", json!(false), false)
            .unwrap();
        let chat = Chat::install(&mut runtime, &mut dispatch, cmd_settings, "gf", "live").unwrap();

        let game_owner = runtime.load("tera-game-state", Scope::Network(1)).unwrap();
        let game = GameState::install(&mut runtime, &game_owner, &mut dispatch, Arc::new(Instant::now)).unwrap();
        let broker = Broker::new(Arc::new(|_, _, _| Ok(())), clock.clone());
        let client_data = ClientData::start(1, 100, broker.clone()).unwrap();
        let model = Model::install(
            client_data.clone(),
            &mut runtime,
            &game_owner,
            &mut dispatch,
            clock.clone(),
        )
        .unwrap();

        let services = Services {
            shared: Default::default(),
            wake: Arc::new(Mutex::new(None)),
            ping: Arc::new(Mutex::new(None)),
            tcp_stats: Arc::new(Mutex::new(toolbox_native::tcp_stats::Sampler::default())),
            library: Arc::new(Mutex::new(None)),
            publisher: "gf".into(),
            game: game.clone(),
            model: Some(model.clone()),
            client: Some(ClientServices {
                shared: None,
                game_pid: 0,
                input: None,
                web: None,
                external: None,
                client_id: 1,
                server_id: json!(500),
                server_name: "Asura".into(),
                language: "eur".into(),
                queries: broker,
                data: Some(client_data),
                settings: bank.clone(),
                random: Arc::new(|| 0.5),
            }),
            settings: bank,
            random: Arc::new(|| 0.5),
            labels: HashMap::from([("broker-watcher".into(), "Broker Watcher".into())]),
            reloadable: HashSet::from(["broker-watcher".into()]),
            lancer_blocks_predicted: Default::default(),
            ping_cache: Default::default(),
        };

        let owner = runtime.load("broker-watcher", Scope::Network(1)).unwrap();
        let port = install(
            &root,
            &mut host::runtime(&runtime),
            &owner,
            &mut dispatch,
            chat.clone(),
            clock,
            &host::services(ID, &services),
        )
        .unwrap();

        Self {
            _temp: temp,
            root,
            now,
            runtime,
            dispatch,
            _chat: chat,
            _game: game,
            _model: model,
            port,
            owner,
        }
    }

    fn advance_ms(&mut self, delta: u64) {
        let next = self.now.fetch_add(delta, Ordering::SeqCst) + delta;
        self.runtime.advance(&mut self.dispatch, next).unwrap();
    }

    fn login_and_spawn(&mut self, player_name: &str) {
        let login_raw = self
            .dispatch
            .write_packet_bytes(
                "S_LOGIN",
                Some(14),
                &BTreeMap::from([
                    ("gameId".into(), FieldValue::UInt64(1001)),
                    ("templateId".into(), FieldValue::UInt32(10101)),
                    ("playerId".into(), FieldValue::UInt32(42)),
                    ("name".into(), FieldValue::String(player_name.into())),
                    ("level".into(), FieldValue::Int16(70)),
                    ("alive".into(), FieldValue::Bool(true)),
                ]),
            )
            .unwrap();
        self.dispatch.handle(login_raw, true, false).unwrap();

        let spawn_raw = self
            .dispatch
            .write_packet_bytes("S_SPAWN_ME", Some(3), &BTreeMap::new())
            .unwrap();
        self.dispatch.handle(spawn_raw, true, false).unwrap();
        // Flush S_SPAWN_ME chat init timer at +0ms.
        self.advance_ms(0);
        assert_eq!(self._game.snapshot().state, GameLifecycleState::Ingame);
        assert!(!self._game.snapshot().loading);
        self.dispatch.drain_emitted_packets();
    }

    fn run_cmd(&mut self, cmd: &[&str]) -> Vec<String> {
        self.dispatch.drain_emitted_packets();
        let args: Vec<String> = cmd.iter().map(|s| (*s).to_owned()).collect();
        self.runtime.execute(&mut self.dispatch, &args).unwrap();
        self.drain_chat_messages()
    }

    fn drain_chat_messages(&mut self) -> Vec<String> {
        let mut out = Vec::new();
        for pkt in self.dispatch.drain_emitted_packets() {
            if !pkt.outgoing && self.dispatch.name_for_opcode(pkt.opcode) == Some("S_PRIVATE_CHAT")
            {
                if let Ok(parsed) = self
                    .dispatch
                    .parse_packet("S_PRIVATE_CHAT", Some(1), &pkt.data)
                {
                    if let Some(FieldValue::String(msg)) = parsed.get("message") {
                        out.push(msg.clone());
                    }
                }
            }
        }
        out
    }

    fn send_broker_list(&mut self, page: i32, page_count: i32, listings: Vec<FieldValue>) -> bool {
        let raw = self
            .dispatch
            .write_packet_bytes(
                "S_TRADE_BROKER_WAITING_ITEM_LIST",
                Some(1),
                &BTreeMap::from([
                    ("page".into(), FieldValue::Int32(page)),
                    ("pageCount".into(), FieldValue::Int32(page_count)),
                    ("listings".into(), FieldValue::Array(listings)),
                ]),
            )
            .unwrap();
        self.dispatch.handle(raw, true, false).unwrap().is_none()
    }

    fn send_tooltip(&mut self, dbid: u64, item_id: u32, passivities: &[i32]) -> bool {
        let raw = make_tooltip_packet(&mut self.dispatch, dbid, dbid, item_id, 0, passivities);
        self.dispatch.handle(raw, true, false).unwrap().is_none()
    }
}

fn make_listing(
    listing: u32,
    unk2: u32,
    item: i32,
    quantity: i16,
    price: i64,
    buyout: i64,
    offline: i32,
    seller: &str,
) -> FieldValue {
    FieldValue::Object(BTreeMap::from([
        ("listing".into(), FieldValue::UInt32(listing)),
        ("unk2".into(), FieldValue::UInt32(unk2)),
        ("unk3".into(), FieldValue::Int32(0)),
        ("item".into(), FieldValue::Int32(item)),
        ("quantity".into(), FieldValue::Int16(quantity)),
        ("unk5".into(), FieldValue::Int16(0)),
        ("unk6".into(), FieldValue::Byte(0)),
        ("unk7".into(), FieldValue::Int32(0)),
        ("unk8".into(), FieldValue::Int32(0)),
        ("price".into(), FieldValue::Int64(price)),
        ("buyout".into(), FieldValue::Int64(buyout)),
        ("offline".into(), FieldValue::Int32(offline)),
        ("unk12".into(), FieldValue::Int32(1)),
        ("itemLevel".into(), FieldValue::Int32(1141309440)),
        ("tier".into(), FieldValue::Int32(23)),
        ("unk15".into(), FieldValue::Int32(0)),
        ("unk16".into(), FieldValue::Int32(0)),
        ("unk17".into(), FieldValue::Int32(0)),
        ("unk18".into(), FieldValue::Int32(0)),
        ("unk19".into(), FieldValue::Int32(1)),
        ("unk20".into(), FieldValue::Int32(0)),
        ("unk21".into(), FieldValue::Byte(0)),
        ("name".into(), FieldValue::String(seller.into())),
    ]))
}

fn make_tooltip_packet(
    dispatch: &mut Dispatch,
    dbid: u64,
    dbid2: u64,
    item_id: u32,
    active_set: i32,
    passivities: &[i32],
) -> Vec<u8> {
    let mut padded = passivities.to_vec();
    while padded.len() < 15 {
        padded.push(0);
    }
    let set0 = FieldValue::Object(BTreeMap::from([
        ("index".into(), FieldValue::UInt32(active_set as u32)),
        ("masterworkBonus".into(), FieldValue::Int32(0)),
        ("itemLevel".into(), FieldValue::Float(540.0)),
        ("minItemLevel".into(), FieldValue::Float(540.0)),
        ("maxItemLevel".into(), FieldValue::Float(558.0)),
        (
            "passivities".into(),
            FieldValue::Array(padded.into_iter().map(FieldValue::Int32).collect()),
        ),
    ]));
    let mut fields = BTreeMap::new();
    fields.insert("type".into(), FieldValue::Int32(13));
    fields.insert("dbid".into(), FieldValue::UInt64(dbid));
    fields.insert("id".into(), FieldValue::UInt32(item_id));
    fields.insert("dbid2".into(), FieldValue::UInt64(dbid2));
    fields.insert("passivitySet".into(), FieldValue::Int32(active_set));
    fields.insert("passivitySets".into(), FieldValue::Array(vec![set0]));
    fields.insert("crystals".into(), FieldValue::Array(vec![]));
    fields.insert("mergedPassivities".into(), FieldValue::Array(vec![]));
    fields.insert("statComparison".into(), FieldValue::Array(vec![]));
    fields.insert("soulboundName".into(), FieldValue::String(String::new()));
    dispatch
        .write_packet_bytes("S_SHOW_ITEM_TOOLTIP", Some(14), &fields)
        .unwrap()
}

#[test]
fn search_packet_builder_matches_verified_asura_376012_layout() {
    let pkt = build_asura_376012_search_packet("occult shuriken mythical");
    assert_eq!(pkt.len(), 173);
    assert_eq!(u16::from_le_bytes([pkt[0], pkt[1]]), 173);
    assert_eq!(u16::from_le_bytes([pkt[2], pkt[3]]), 36295);
    assert_eq!(u16::from_le_bytes([pkt[12], pkt[13]]), 117);
    assert_eq!(u16::from_le_bytes([pkt[14], pkt[15]]), 167);
    assert_eq!(u16::from_le_bytes([pkt[16], pkt[17]]), 169);
    assert_eq!(u16::from_le_bytes([pkt[18], pkt[19]]), 171);

    // Verify exact match against CEM's native captured `dauntless lance mythical` packet!
    let reference = STANDARD
        .decode("rQDHjQsAAAB6xMgAdQCnAKkAqwABAAAARgAAAAAAAAAAAAAAAAAAAAAAAEQCAAD/////AAAAAAAAAAAAAAAAAAAAABoAAAAAAAAADwAAAAEAAAAAAAAAAAeBQhcAAAAAAAEAAAAAAAAAgEpdBQAAAAAAAAAAZABhAHUAbgB0AGwAZQBzAHMAIABsAGEAbgBjAGUAIABtAHkAdABoAGkAYwBhAGwAAAAAAAAAAAA=")
        .unwrap();
    let rebuilt_lance = build_asura_376012_search_packet("dauntless lance mythical");
    assert_eq!(rebuilt_lance, reference);

    // Default 981035 packet validates cleanly.
    let b64 = default_981035_search_packet_b64();
    let decoded = validate_query_packet(&b64).unwrap();
    assert_eq!(decoded, pkt);
}

#[test]
fn tooltip_request_rebuilds_native_captured_asura_376012_packet_byte_for_byte() {
    let mut dispatch = load_real_376012_dispatch();
    let listing = ListingRow {
        listing: 1_913_633,
        unk2: 131_967_015,
        unk3: 0,
        item: 981056,
        quantity: 1,
        total: 1_650_000_000,
        page: 5,
        name: "Everflow".into(),
    };
    let req = build_request(ASURA_PROTOCOL_VERSION, &listing, Some("Volframid")).unwrap();
    let raw = dispatch
        .write_packet_bytes("C_SHOW_ITEM_TOOLTIP_EX", Some(4), &req.to_fields())
        .unwrap();
    let captured = STANDARD
        .decode("OgDIdSYADQAAACeo3QcAAAAAITMdAAAAAAAAAAAAAAAAAP////9WAG8AbABmAHIAYQBtAGkAZAAAAA==")
        .unwrap();
    assert_eq!(raw, captured);

    // Nonzero unk3 or wrong protocol must be refused.
    let mut bad = listing.clone();
    bad.unk3 = 1;
    assert!(build_request(ASURA_PROTOCOL_VERSION, &bad, Some("Volframid")).is_none());
    assert!(build_request(381290, &listing, Some("Volframid")).is_none());
}

#[test]
fn tooltip_decoder_decodes_real_captured_gauntlet_and_magic_shuriken_rolls() {
    let mut dispatch = load_real_376012_dispatch();
    let captured_gauntlet = STANDARD
        .decode("EgRGVgAAAAACADYBAAAAAAIAXgI0AQ0AAAAnqN0HAAAAAED4DgAnqN0HAAAAAAAAAAAAAAAAAAAAAAAAAAD/////AQAAAAEAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAP///////////v///////////////////wAAAAAAAAAAAAAAAAAAAAAAAAAA////////////////AAAAAAAAAAAAAAAAAAAAAAAAAAEApgMAADYBUgEPAG4BAAAAAAAAAAAAAAdEAAAHRACAC0RSAQAADwDmAQEAAAAAAAAAAAAHRAAAB0QAgAtEbgF2AfHVTQB2AX4B6NVNAH4BhgEF1k0AhgGOAYhuTgCOAZYB5NFNAJYBngEL0k0AngGmAQAAAACmAa4BAAAAAK4BtgEAAAAAtgG+AQAAAAC+AcYBAAAAAMYBzgEAAAAAzgHWAQAAAADWAd4BAAAAAN4BAAAAAAAA5gHuAQjWTQDuAfYB99VNAPYB/gHN1U0A/gEGAohuTgAGAg4C5NFNAA4CFgIL0k0AFgIeAgAAAAAeAiYCAAAAACYCLgIAAAAALgI2AgAAAAA2Aj4CAAAAAD4CRgIAAAAARgJOAgAAAABOAlYCAAAAAFYCAAAAAAAAXgICAwAAAAAY/P//GPz//xj8//8Y/P//GPz//wAAesQAAHrEAAB6xBj8//8Y/P//GPz//xj8//8AAHrEAAB6xAAAesQAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAP7+/v7+/v7+/v7+/v7+/v7+/v7+/v7+/v7+/v7+/v7+/v7+/v7+/v7+/v7+/v7+/v7+/v7+/v7+/v7+/v7+/v4CAwAAAQAAABj8//8Y/P//GPz//xj8//8Y/P//AAB6xAAAesQAAHrEGPz//xj8//8Y/P//GPz//wAAesQAAHrEAAB6xAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA/v7+/v7+/v7+/v7+/v7+/v7+/v7+/v7+/v7+/v7+/v7+/v7+/v7+/v7+/v7+/v7+/v7+/v7+/v7+/v7+/v7+/qYDAAAGALIDQPgOALIDwgPx1U0AAAAAAAAACEDCA9ID6NVNAPp+arx0k4g/0gPiAwXWTQAAAAAAAIBkQOID8gOIbk4AGy/dJAYB8D/yAwIE5NFNAAAAAAAAl7RAAgQAAAvSTQAAAAAAAAAmQA==")
        .unwrap();
    let parsed = dispatch
        .parse_packet("S_SHOW_ITEM_TOOLTIP", Some(14), &captured_gauntlet)
        .unwrap();
    let detail = decode_detail(981056, &parsed).unwrap();
    assert_eq!(detail.support_passivity, 5140104);
    assert_eq!(detail.support_rolls, [5100004, 5100043]);

    // Verify 981035 catalog membership & magic random rolls (5101006..5101065).
    assert!(is_supported_mahtnan_item(DEFAULT_ITEM_ID));
    assert!(is_support_option(STORM_SUPPRESSOR_V_ID as i32));
    assert!(is_random_roll(5101008)); // Magic Amplification 3
    assert!(is_random_roll(5101018)); // Magic Piercing 3
    assert!(is_random_roll(5101028)); // Ignore Magic Resistance 3
    assert_eq!(support_roll_stat(5100008), Some("Magic Amplification"));
    assert_eq!(support_roll_stat(5100018), Some("Magic Piercing"));
    assert_eq!(support_roll_stat(5100028), Some("Ignore Magic Resistance"));

    // Verify 981035 default rules match all combinations of (Magic Amp, Magic Piercing, Ignore Magic Res) x 5 ranks.
    let rules = default_settings_doc().watches[0].rules.clone().unwrap();
    let allowed_roll_ids: Vec<i32> = (5100006..=5100010)
        .chain(5100016..=5100020)
        .chain(5100026..=5100030)
        .collect();
    for &r1 in &allowed_roll_ids {
        for &r2 in &allowed_roll_ids {
            let raw = make_tooltip_packet(
                &mut dispatch,
                555,
                555,
                DEFAULT_ITEM_ID,
                0,
                &[5101008, 0, 5101029, STORM_SUPPRESSOR_V_ID as i32, r1, r2],
            );
            let ev = dispatch
                .parse_packet("S_SHOW_ITEM_TOOLTIP", Some(14), &raw)
                .unwrap();
            let d = decode_detail(DEFAULT_ITEM_ID, &ev).unwrap();
            assert!(matches_rules(&rules, &d));
        }
    }

    // Reject Storm Suppressor IV (5160087), Crit Factor (5100045), Magic Crit Power (5100040), Physical Amp (5100005).
    for (sup, r1, r2) in [
        (5160087, 5100010, 5100020),
        (STORM_SUPPRESSOR_V_ID as i32, 5100010, 5100045),
        (STORM_SUPPRESSOR_V_ID as i32, 5100040, 5100020),
        (STORM_SUPPRESSOR_V_ID as i32, 5100005, 5100030),
    ] {
        let raw = make_tooltip_packet(
            &mut dispatch,
            556,
            556,
            DEFAULT_ITEM_ID,
            0,
            &[5101008, 5101018, 5101028, sup, r1, r2],
        );
        let ev = dispatch
            .parse_packet("S_SHOW_ITEM_TOOLTIP", Some(14), &raw)
            .unwrap();
        let d = decode_detail(DEFAULT_ITEM_ID, &ev).unwrap();
        assert!(!matches_rules(&rules, &d));
    }

    // Reject Rage Suppressor V (5140045) which is outside client Mahtnan Group 1002.
    let raw_rage = make_tooltip_packet(
        &mut dispatch,
        557,
        557,
        DEFAULT_ITEM_ID,
        0,
        &[5101008, 5101018, 5101028, 5140045, 5100010, 5100020],
    );
    let ev_rage = dispatch
        .parse_packet("S_SHOW_ITEM_TOOLTIP", Some(14), &raw_rage)
        .unwrap();
    assert!(decode_detail(DEFAULT_ITEM_ID, &ev_rage).is_none());
}

#[test]
fn end_to_end_981035_scan_filters_announces_dedups_and_persists() {
    let mut h = Harness::new(None);
    h.login_and_spawn("NinjaTester");

    // Advance 1s -> triggers first scan sending C_TRADE_BROKER_WAITING_ITEM_LIST_NEW.
    h.advance_ms(1_000);
    let emitted = h.dispatch.drain_emitted_packets();
    assert_eq!(emitted.len(), 1);
    assert!(emitted[0].outgoing);
    assert_eq!(
        h.dispatch.name_for_opcode(emitted[0].opcode),
        Some(SEARCH)
    );

    // Server replies with page 0 of 1 containing:
    // - Rare 981033 (skip)
    // - Legendary 981034 (skip)
    // - Mythical 981035 dbid=101 (matching: Storm Suppressor V + Magic Amp 4 + Ignore Magic Res 5)
    // - Mythical 981035 dbid=102 (non-matching: Storm Suppressor V + Magic Amp 5 + Crit Factor 5)
    // - Mythical 981035 dbid=103 (matching: Storm Suppressor V + double Magic Piercing 3 & 5, online seller -> uses price)
    let silenced = h.send_broker_list(
        0,
        1,
        vec![
            make_listing(10, 90, 981033, 1, 100_000_000, 110_000_000, 1, "RareSeller"),
            make_listing(11, 91, 981034, 1, 200_000_000, 220_000_000, 1, "LegSeller"),
            make_listing(1001, 101, 981035, 1, 1_500_000_000, 1_650_000_000, 1, "Match<One>"),
            make_listing(1002, 102, 981035, 1, 1_800_000_000, 1_980_000_000, 1, "WrongRoll"),
            make_listing(1003, 103, 981035, 1, 2_000_005_000, 2_200_000_000, 0, "MatchTwo"),
        ],
    );
    assert!(silenced, "own background broker list must be silenced");

    // 1st tooltip request after 1s gap -> dbid 101.
    h.advance_ms(1_000);
    let pkts = h.dispatch.drain_emitted_packets();
    assert_eq!(pkts.len(), 1);
    assert_eq!(
        h.dispatch.name_for_opcode(pkts[0].opcode),
        Some("C_SHOW_ITEM_TOOLTIP_EX")
    );
    let req1 = h
        .dispatch
        .parse_packet("C_SHOW_ITEM_TOOLTIP_EX", Some(4), &pkts[0].data)
        .unwrap();
    assert_eq!(req1.get("dbid"), Some(&FieldValue::UInt64(101)));
    assert_eq!(req1.get("extraValue"), Some(&FieldValue::Int64(1001)));

    // Reply for dbid 101 (MATCH).
    assert!(h.send_tooltip(
        101,
        981035,
        &[5101008, 0, 5101029, STORM_SUPPRESSOR_V_ID as i32, 5100009, 5100030]
    ));

    // 2nd tooltip request after 1s gap -> dbid 102 (REJECTED roll).
    h.advance_ms(1_000);
    let pkts = h.dispatch.drain_emitted_packets();
    assert_eq!(pkts.len(), 1);
    assert!(h.send_tooltip(
        102,
        981035,
        &[5101008, 5101018, 5101028, STORM_SUPPRESSOR_V_ID as i32, 5100010, 5100045]
    ));

    // 3rd tooltip request after 1s gap -> dbid 103 (MATCH: duplicate Magic Piercing).
    h.advance_ms(1_000);
    let pkts = h.dispatch.drain_emitted_packets();
    assert_eq!(pkts.len(), 1);
    assert!(h.send_tooltip(
        103,
        981035,
        &[0, 0, 0, STORM_SUPPRESSOR_V_ID as i32, 5100018, 5100020]
    ));

    // Both matching listings announced on completion of page 0/1!
    let msgs = h.drain_chat_messages();
    assert_eq!(msgs.len(), 2);
    assert!(msgs[0].contains("Occult Mahtnan Shuriken (Mythical)"));
    assert!(msgs[0].contains("Page 1"));
    assert!(msgs[0].contains("Match&lt;One&gt;"));
    assert!(msgs[0].contains("165000g"));
    assert!(msgs[1].contains("MatchTwo"));
    assert!(msgs[1].contains("200000.5g"));

    // Status reflects 1 completed search, 3 checked, 0 unverified.
    let status = h.run_cmd(&["bw", "status"]);
    assert!(status[0].contains("completed searches 1 | details checked 3 | details unverified 0"));

    // state.json persisted with 2 seen keys.
    let state_path = h.root.join("modules").join("broker-watcher").join("state.json");
    let state_json: Value = serde_json::from_slice(&fs::read(state_path).unwrap()).unwrap();
    assert_eq!(state_json["seen"].as_array().unwrap().len(), 2);

    // Next cycle (1s nextItem + 60s interval): same listings are deduped, no new tooltip for 101/103!
    h.advance_ms(1_000);
    h.advance_ms(60_000);
    let pkts = h.dispatch.drain_emitted_packets();
    assert_eq!(pkts.len(), 1);
    assert_eq!(h.dispatch.name_for_opcode(pkts[0].opcode), Some(SEARCH));
    assert!(h.send_broker_list(
        0,
        1,
        vec![
            make_listing(1001, 101, 981035, 1, 1_500_000_000, 1_650_000_000, 1, "Match<One>"),
            make_listing(1003, 103, 981035, 1, 2_000_005_000, 2_200_000_000, 0, "MatchTwo"),
        ],
    ));
    let msgs2 = h.drain_chat_messages();
    assert!(msgs2.is_empty(), "already seen listings must not re-announce");
}

#[test]
fn manual_broker_preemption_drain_and_manual_tooltip_priority() {
    let mut h = Harness::new(None);
    h.login_and_spawn("NinjaTester");
    h.advance_ms(1_000);
    h.dispatch.drain_emitted_packets();

    assert!(h.send_broker_list(
        0,
        2,
        vec![make_listing(2001, 201, 981035, 1, 1_000_000_000, 1_100_000_000, 1, "SellerA")],
    ));
    // Trigger tooltip send for dbid 201.
    h.advance_ms(1_000);
    h.dispatch.drain_emitted_packets();

    // User manually hovers the EXACT SAME item (dbid 201) -> pauses watcher & clears tombstone!
    let hover_raw = h
        .dispatch
        .write_packet_bytes(
            "C_SHOW_ITEM_TOOLTIP_EX",
            Some(4),
            &BTreeMap::from([
                ("type".into(), FieldValue::Int32(13)),
                ("dbid".into(), FieldValue::UInt64(201)),
                ("extraValue".into(), FieldValue::Int64(2001)),
                ("compareWith".into(), FieldValue::UInt32(0)),
                (
                    "owner".into(),
                    FieldValue::Object(BTreeMap::from([
                        ("serverId".into(), FieldValue::UInt32(0)),
                        ("playerId".into(), FieldValue::UInt32(0xFFFF_FFFF)),
                        ("name".into(), FieldValue::String("NinjaTester".into())),
                    ])),
                ),
            ]),
        )
        .unwrap();
    h.dispatch.handle(hover_raw, false, false).unwrap();

    // Server reply for dbid 201 MUST pass through to the game UI (NOT silenced)!
    let silenced = h.send_tooltip(
        201,
        981035,
        &[5101008, 0, 0, STORM_SUPPRESSOR_V_ID as i32, 5100010, 5100020],
    );
    assert!(
        !silenced,
        "manual hover tooltip must reach native game client"
    );

    // Close broker -> 10s drain before resuming scans.
    let close_code = h.dispatch.opcode_for_name("C_TRADE_BROKER_CLOSE").unwrap();
    let mut close_pkt = vec![4u8, 0u8, 0u8, 0u8];
    close_pkt[2..4].copy_from_slice(&close_code.to_le_bytes());
    h.dispatch.handle(close_pkt, false, false).unwrap();

    h.advance_ms(5_000);
    assert!(
        h.dispatch.drain_emitted_packets().is_empty(),
        "must not scan during 10s drain"
    );
    h.advance_ms(5_000);
    let pkts = h.dispatch.drain_emitted_packets();
    assert_eq!(pkts.len(), 1);
    assert_eq!(h.dispatch.name_for_opcode(pkts[0].opcode), Some(SEARCH));
}

#[test]
fn multi_page_pagination_and_commands_and_capture() {
    // Plain watch (no rules) to verify multi-page pagination & stack unit price formatting.
    let custom = json!({
        "enabled": true,
        "intervalSeconds": 60,
        "watches": [{
            "id": 981035,
            "name": "Occult Mahtnan Shuriken (Mythical)",
            "query": {
                "packet": default_981035_search_packet_b64(),
                "scope": DEFAULT_SCOPE
            }
        }]
    });
    let mut h = Harness::new(Some(custom));
    h.login_and_spawn("NinjaTester");
    h.advance_ms(1_000);
    h.dispatch.drain_emitted_packets();

    // Page 0 of 2 -> requests page 1 after 1s gap.
    assert!(h.send_broker_list(
        0,
        2,
        vec![make_listing(3001, 301, 981035, 3, 1_000_000, 1_000_000, 0, "StackSeller")],
    ));
    h.advance_ms(1_000);
    let pkts = h.dispatch.drain_emitted_packets();
    assert_eq!(pkts.len(), 1);
    assert_eq!(h.dispatch.name_for_opcode(pkts[0].opcode), Some(PAGE));
    let page_req = h
        .dispatch
        .parse_packet(PAGE, Some(1), &pkts[0].data)
        .unwrap();
    assert_eq!(page_req.get("page"), Some(&FieldValue::UInt32(1)));

    // Page 1 of 2 (final page) -> announces both listings!
    assert!(h.send_broker_list(
        1,
        2,
        vec![make_listing(3002, 302, 981035, 1, 50_000_000, 50_000_000, 0, "PageTwoSeller")],
    ));
    let msgs = h.drain_chat_messages();
    assert_eq!(msgs.len(), 2);
    assert!(msgs[0].contains("Page 1") && msgs[0].contains("3 items, unit 33.3334g"));
    assert!(msgs[1].contains("Page 2") && msgs[1].contains("5000g"));

    // Commands: list, interval, off/on, capture on/off, watch/confirm.
    let list = h.run_cmd(&["bw", "list"]);
    assert!(list[0].contains("981035") && list[0].contains("ready"));

    let bad_interval = h.run_cmd(&["bw", "interval", "5"]);
    assert!(bad_interval[0].contains("10–3600"));

    let ok_interval = h.run_cmd(&["bw", "interval", "30"]);
    assert!(ok_interval[0].contains("Scan interval 30 seconds."));

    let cap_on = h.run_cmd(&["bw", "capture", "on"]);
    assert!(cap_on[0].contains("Broker capture ON"));
    let cap_off = h.run_cmd(&["bw", "capture", "off"]);
    assert!(cap_off[0].contains("Capture stopped: manual"));

    // Cleanup on unload.
    if let Some(cleanup) = h.port.cleanup.take() {
        cleanup();
    }
    h.runtime.unload(&h.owner, &mut h.dispatch);
}

#[test]
fn formatting_and_validation_invariants() {
    assert_eq!(format_gold(0), "0g");
    assert_eq!(format_gold(10_000), "1g");
    assert_eq!(format_gold(10_500), "1.05g");
    assert_eq!(format_gold(123_456_789_012_345_678), "12345678901234.5678g");
    assert_eq!(html_escape("<A & \"B\">"), "&lt;A &amp; &quot;B&quot;&gt;");

    let mut doc = default_settings_doc();
    assert!(validate_settings_doc(&doc).is_ok());

    doc.interval_seconds = 9;
    assert!(validate_settings_doc(&doc).is_err());
    doc.interval_seconds = 60;

    // Invalid supportPassivityIds (must include primary).
    doc.watches[0].rules = Some(EquipmentRules {
        support_passivity_id: STORM_SUPPRESSOR_V_ID,
        support_name: "Storm Suppressor V".into(),
        roll_count: 2,
        allowed_stats: vec!["Magic Amplification".into()],
        support_passivity_ids: Some(vec![5160087]),
    });
    assert!(validate_settings_doc(&doc).is_err());
}

#[test]
fn tooltip_timeout_skips_continues_and_silences_late_reply() {
    let mut h = Harness::new(None);
    h.login_and_spawn("NinjaTester");
    h.advance_ms(1_000);
    h.dispatch.drain_emitted_packets();

    assert!(h.send_broker_list(
        0,
        1,
        vec![
            make_listing(4001, 401, 981035, 1, 1_000_000_000, 1_100_000_000, 1, "SlowItem"),
            make_listing(4002, 402, 981035, 1, 1_200_000_000, 1_320_000_000, 1, "FastItem"),
        ],
    ));
    // Send tooltip 401 after 1s gap, then time out after 10s.
    h.advance_ms(1_000);
    assert_eq!(h.dispatch.drain_emitted_packets().len(), 1);
    h.advance_ms(10_000);

    // Next tooltip 402 sent after 1s gap.
    h.advance_ms(1_000);
    let pkts = h.dispatch.drain_emitted_packets();
    assert_eq!(pkts.len(), 1);
    let req2 = h
        .dispatch
        .parse_packet("C_SHOW_ITEM_TOOLTIP_EX", Some(4), &pkts[0].data)
        .unwrap();
    assert_eq!(req2.get("dbid"), Some(&FieldValue::UInt64(402)));

    // Late reply for timed-out dbid 401 MUST be silenced by 30s tombstone, NOT disturb 402!
    assert!(h.send_tooltip(
        401,
        981035,
        &[5101008, 0, 0, STORM_SUPPRESSOR_V_ID as i32, 5100010, 5100020]
    ));

    // Real reply for 402 matches and completes scan.
    assert!(h.send_tooltip(
        402,
        981035,
        &[5101008, 0, 0, STORM_SUPPRESSOR_V_ID as i32, 5100010, 5100030]
    ));
    let msgs = h.drain_chat_messages();
    assert_eq!(msgs.len(), 1);
    assert!(msgs[0].contains("FastItem"));

    let status = h.run_cmd(&["bw", "status"]);
    assert!(status[0].contains("details checked 1 | details unverified 1"));
}

#[test]
fn search_learning_confirm_and_disk_reload() {
    let mut h = Harness::new(None);
    h.login_and_spawn("NinjaTester");
    // Flush Chat's 2s post-spawn message queue so command output emits immediately.
    h.advance_ms(2_000);
    h.dispatch.drain_emitted_packets();

    let watch_msg = h.run_cmd(&["bw", "watch", "981068"]);
    assert!(watch_msg[0].contains("Watching item 981068"));

    // Confirm before searching fails cleanly.
    let err_msg = h.run_cmd(&["bw", "confirm"]);
    assert!(err_msg[0].contains("Search the watched item"));

    // Perform native search packet -> captured as candidate.
    let raw = build_asura_376012_search_packet("occult sleeves mythical");
    h.dispatch.handle(raw, false, false).unwrap();
    let captured_msg = h.drain_chat_messages();
    assert!(captured_msg[0].contains("Search captured for item 981068"));

    let saved_msg = h.run_cmd(&["bw", "confirm"]);
    assert!(saved_msg[0].contains("Search saved for item 981068"));

    let list = h.run_cmd(&["bw", "list"]);
    assert_eq!(list.len(), 2);
    assert!(list[1].contains("981068") && list[1].contains("ready"));

    // Edit settings.json on disk and run `bw reload`.
    let settings_file = h.root.join("modules").join("broker-watcher").join("settings.json");
    let mut doc: Value = serde_json::from_slice(&fs::read(&settings_file).unwrap()).unwrap();
    doc["intervalSeconds"] = json!(45);
    fs::write(&settings_file, serde_json::to_vec_pretty(&doc).unwrap()).unwrap();
    let reloaded = h.run_cmd(&["bw", "reload"]);
    assert!(reloaded[0].contains("Settings reloaded."));
    let status = h.run_cmd(&["bw", "status"]);
    assert!(status[0].contains("interval 45s"));

    // Corrupt settings.json on disk -> `bw reload` fails cleanly and preserves 45s in memory.
    doc["intervalSeconds"] = json!(3);
    fs::write(&settings_file, serde_json::to_vec_pretty(&doc).unwrap()).unwrap();
    let bad = h.run_cmd(&["bw", "reload"]);
    assert!(bad[0].contains("10–3600"));
    let status2 = h.run_cmd(&["bw", "status"]);
    assert!(status2[0].contains("interval 45s"));
}


#[test]
fn changes_on_the_settings_page_reach_a_running_game() {
    use super::store::{edit_watch, Row, WatchEdit};
    let query = json!({"packet": default_981035_search_packet_b64(), "scope": DEFAULT_SCOPE});
    let plain = |id: u32| json!({"id": id, "name": format!("Item {id}"), "query": query});
    let mut h = Harness::new(Some(json!({
        "enabled": true,
        "intervalSeconds": 600,
        "watches": [super::catalog::default_981035_watch(), plain(20), plain(30)],
    })));
    h.login_and_spawn("NinjaTester");
    h.advance_ms(2_000);
    h.dispatch.drain_emitted_packets();
    let settings = h.port.settings.clone().unwrap();
    let page = |h: &mut Harness, id: u32, edit: WatchEdit| {
        settings.mutate(true, |raw| edit_watch(raw, id, &edit)).unwrap();
        (h.port.poll.as_ref().unwrap())(&mut h.dispatch).unwrap();
    };
    let searches = |h: &mut Harness| {
        let sent = h.dispatch.drain_emitted_packets();
        sent.iter().filter(|p| h.dispatch.name_for_opcode(p.opcode) == Some(SEARCH)).count()
    };

    // Picking a stat changes what the very next check announces.
    let crit = |h: &mut Harness| {
        let listing = make_listing(1, 77, 981035, 1, 10_000, 10_000, 0, "Seller");
        assert!(h.send_broker_list(0, 1, vec![listing]));
        h.advance_ms(1_000);
        h.dispatch.drain_emitted_packets();
        // Storm Suppressor V, with Magic Amplification and Crit Factor.
        h.send_tooltip(77, 981035, &[0, 0, 0, STORM_SUPPRESSOR_V_ID as i32, 5100010, 5100045]);
        h.drain_chat_messages()
    };
    assert!(crit(&mut h).is_empty());
    page(&mut h, 981035, WatchEdit::Pick(Row::Stat, "Crit Factor".into()));
    // The mod looks again right away. Its last lookup of this listing has to expire first.
    h.advance_ms(1_000);
    assert_eq!(searches(&mut h), 1);
    for _ in 0..2 {
        assert!(h.send_broker_list(0, 1, vec![]));
        h.advance_ms(1_000);
        assert_eq!(searches(&mut h), 1, "The other two items");
    }
    assert!(h.send_broker_list(0, 1, vec![]));
    h.advance_ms(1_000);
    assert_eq!(searches(&mut h), 0);
    h.advance_ms(600_000);
    assert_eq!(searches(&mut h), 1);
    let found = crit(&mut h);
    assert!(found.len() == 1 && found[0].contains("Seller"), "{found:?}");
    h.advance_ms(1_000);
    assert_eq!(searches(&mut h), 1);

    // A removed item is dropped even while its answer is on the way.
    page(&mut h, 20, WatchEdit::Remove);
    let listing = make_listing(2, 78, 20, 1, 10_000, 10_000, 0, "Seller");
    assert!(h.send_broker_list(0, 1, vec![listing]));
    assert!(h.drain_chat_messages().is_empty());
    let list = h.run_cmd(&["bw", "list"]);
    assert_eq!(list.len(), 2);
    h.dispatch.drain_emitted_packets();

    // A shorter wait starts now, not after the old one runs out.
    h.advance_ms(1_000);
    for left in [1, 0] {
        assert!(h.send_broker_list(0, 1, vec![]));
        h.dispatch.drain_emitted_packets();
        h.advance_ms(1_000);
        assert_eq!(searches(&mut h), left);
    }
    settings.mutate(true, |raw| { raw["intervalSeconds"] = json!(10); Ok(()) }).unwrap();
    (h.port.poll.as_ref().unwrap())(&mut h.dispatch).unwrap();
    h.advance_ms(1_000);
    for left in [1, 0] {
        h.dispatch.drain_emitted_packets();
        assert!(h.send_broker_list(0, 1, vec![]));
        h.advance_ms(1_000);
        assert_eq!(searches(&mut h), left);
    }
    h.advance_ms(9_000);
    assert_eq!(searches(&mut h), 0);
    h.advance_ms(1_000);
    assert_eq!(searches(&mut h), 1);
}

#[test]
fn removing_the_item_being_added_does_not_leave_the_others_paused() {
    use super::store::{edit_watch, WatchEdit};
    let mut h = Harness::new(None);
    h.login_and_spawn("NinjaTester");
    h.advance_ms(2_000);
    h.dispatch.drain_emitted_packets();
    // A Shift + left-clicked item works as well as its number.
    let link = "<ChatLinkAction param=\"1#981068@123456@Me\">&lt;Occult Mahtnan Sleeves&gt;</ChatLinkAction>";
    let added = h.run_cmd(&["bw", "watch", link]);
    assert!(added[0].contains("Watching item 981068"), "{added:?}");
    assert!(h.run_cmd(&["bw", "status"])[0].contains("learning item 981068"));

    let settings = h.port.settings.clone().unwrap();
    settings.mutate(true, |raw| edit_watch(raw, 981068, &WatchEdit::Remove)).unwrap();
    (h.port.poll.as_ref().unwrap())(&mut h.dispatch).unwrap();
    h.dispatch.drain_emitted_packets();
    h.advance_ms(1_000);
    let sent = h.dispatch.drain_emitted_packets();
    assert_eq!(sent.len(), 1, "The item still on the list is checked again");
    assert_eq!(h.dispatch.name_for_opcode(sent[0].opcode), Some(SEARCH));
}

#[test]
fn page_edits_never_save_a_broken_list() {
    use super::store::{edit_watch, Row, WatchEdit};
    let stat = |name: &str| WatchEdit::Pick(Row::Stat, name.into());
    let mut raw = super::defaults();
    let start = raw.clone();
    edit_watch(&mut raw, DEFAULT_ITEM_ID, &stat("Magic Piercing")).unwrap();
    edit_watch(&mut raw, DEFAULT_ITEM_ID, &stat("Magic Piercing")).unwrap();
    assert_eq!(raw, start, "Dropping and picking a stat again changes nothing");
    // A Shuriken can't have Physical Piercing, and Luck doesn't exist.
    for bad in [stat("Luck"), stat(""), stat("Physical Piercing")] {
        assert!(edit_watch(&mut raw, DEFAULT_ITEM_ID, &bad).is_err());
    }
    assert!(edit_watch(&mut raw, 5, &stat("Max HP")).is_err(), "Not on the list");
    for name in ["Magic Piercing", "Magic Amplification", "Ignore Magic Resistance"] {
        edit_watch(&mut raw, DEFAULT_ITEM_ID, &stat(name)).unwrap();
    }
    let stats = raw["watches"][0]["rules"]["allowedStats"].as_array().unwrap();
    assert_eq!(stats.len(), 5, "Without a pick every stat counts again");
    edit_watch(&mut raw, 5, &WatchEdit::Remove).unwrap();
    assert_eq!(raw["watches"].as_array().unwrap().len(), 1);
    edit_watch(&mut raw, DEFAULT_ITEM_ID, &WatchEdit::Remove).unwrap();
    assert_eq!(raw["watches"], json!([]));
}

#[test]
fn support_options_and_stats_can_be_picked_for_an_item_added_in_game() {
    use super::store::{edit_watch, watch_rows, Row, WatchEdit};
    use super::tooltip::TooltipDetail;
    let mut raw = json!({"enabled": true, "intervalSeconds": 60, "watches": [
        {"id": 981020, "name": "Occult Mahtnan Staff (Mythical)"}, {"id": 20, "name": "Item 20"},
    ]});
    assert!(watch_rows(&raw["watches"][1]).is_none(), "Only gear with support options has buttons");
    assert!(edit_watch(&mut raw, 20, &WatchEdit::Pick(Row::Rank, "V".into())).is_err());

    for (row, name) in [
        (Row::Option, "Cruel Curse"), (Row::Option, "Storm Suppressor"), (Row::Rank, "IV"), (Row::Rank, "V"),
        (Row::Stat, "Magic Amplification"), (Row::Stat, "Magic Crit Power"),
    ] {
        edit_watch(&mut raw, 981020, &WatchEdit::Pick(row, name.into())).unwrap();
    }
    let rules: EquipmentRules = serde_json::from_value(raw["watches"][0]["rules"].clone()).unwrap();
    let fits = |support_passivity, support_rolls| matches_rules(&rules, &TooltipDetail { support_passivity, support_rolls });
    assert!(fits(5140020, [5100010, 5100040]), "Cruel Curse V");
    assert!(fits(5160087, [5100008, 5100008]), "Storm Suppressor IV, twice the same stat");
    assert!(!fits(5140018, [5100010, 5100040]), "Cruel Curse III");
    assert!(!fits(5140013, [5100010, 5100040]), "Magic Storm V");
    assert!(!fits(5140020, [5100010, 5100045]), "Crit Factor wasn't picked");
}

#[test]
fn every_item_offers_only_options_and_stats_that_exist() {
    use super::catalog::{possible_rolls, SUPPORT_ROLL_STAT_FAMILIES};
    let mut options = HashSet::new();
    let items: Vec<u32> = (981002..=981083).step_by(3).collect();
    for id in &items {
        let (names, stats) = possible_rolls(*id).unwrap();
        options.extend(names.iter().flat_map(|(_, ids)| *ids));
        let weapon_or_hands = *id <= 981038 || (981056..=981068).contains(id);
        assert_eq!(stats.len(), if weapon_or_hands { 5 } else { 8 }, "{id}");
        assert!(stats.iter().all(|stat| SUPPORT_ROLL_STAT_FAMILIES.contains(stat)));
    }
    assert_eq!((items.len(), options.len()), (28, 81));
    assert!(options.iter().all(|id| is_support_option(*id as i32)));
    assert_eq!(possible_rolls(981020).unwrap().1[0], "Magic Amplification");
    assert_eq!(possible_rolls(981071).unwrap().1[0], "Physical Resistance");
    assert!(possible_rolls(981021).is_none());
}
