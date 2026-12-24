//! TCC in a pretend game: what it hears, what it keeps from the game and what it sends.
use serde_json::{json, Value};
use std::{
    fs,
    sync::{atomic::{AtomicU64, Ordering}, Arc, Mutex},
    time::{Duration, Instant},
};
use toolbox_core::{PaddingTable, ProtocolCatalog, ProxyConnection};
use toolbox_native::{profile::{Module, Profile}, session::{ClientServices, ModSession}, transport::ConnectionHandler};
use toolbox_mod_tcc::Host;
use toolbox_tcc::{Action, GameAction as A, Tcc};

#[path = "support/built_in.rs"]
mod built_in;

/// There is one TCC for the whole program, so each test gets it for itself and new. It is always
/// the one built into this test, since the tests look into it.
fn alone() -> std::sync::MutexGuard<'static, ()> {
    static ALONE: Mutex<()> = Mutex::new(());
    let alone = ALONE.lock().unwrap_or_else(|failed| failed.into_inner());
    built_in::use_mods();
    toolbox_native::plugins::use_built_in(&[&toolbox_mod_tcc::PLUGIN]);
    (toolbox_mod_tcc::OWN_WINDOWS.end)();
    alone
}
struct Game {
    s: ModSession,
    host: Arc<Host>,
    broker: Arc<toolbox_native::query::Broker>,
    asked: Arc<Mutex<Vec<Value>>>,
    time: Arc<AtomicU64>,
    _root: tempfile::TempDir,
}
fn module(id: &str) -> Module {
    Module {
        id: id.into(), enabled: true, implementation: "native-fixture".into(), source_hash: String::new(), settings_hash: String::new(),
        dependencies: vec![], conflicts: vec![], reason: "Fixture".into(), command_prefix: String::new(), reloadable: true,
    }
}
fn copy(from: &std::path::Path, to: &std::path::Path) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap().flatten() {
        let target = to.join(entry.file_name());
        if entry.path().is_dir() { copy(&entry.path(), &target) } else { fs::copy(entry.path(), target).unwrap(); }
    }
}
impl Game {
    fn new() -> Option<Self> { Self::with(["command", "tera-game-state", "tcc"].map(module).into(), None) }
    fn with(modules: Vec<Module>, files: Option<&std::path::Path>) -> Option<Self> {
        let source = toolbox_native::test_env::reference_dir()?;
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        // Dynamic Day always runs; its own switch decides whether it does anything.
        for id in modules.iter().filter(|m| m.enabled || m.id == "dynamic-day").map(|m| m.id.as_str()) {
            if let Some(files) = files.map(|files| files.join(id)).filter(|files| files.exists()) { copy(&files, &root.join("modules").join(id)); }
        }
        fs::create_dir_all(root.join("modules/command")).unwrap();
        fs::write(root.join("modules/command/config.json"), json!({"version":3,"data":{"silent_mode":false,"login_message":false,"private_channel_name":"Toolbox","public_enable":true,"hide_module_names":false}}).to_string()).unwrap();
        let (asked, time) = (Arc::new(Mutex::new(vec![])), Arc::new(AtomicU64::new(10_000)));
        let questions = asked.clone();
        let clock = |start: u64| { let time = time.clone(); move || start + time.load(Ordering::Acquire) };
        let broker = toolbox_native::query::Broker::new(Arc::new(move |_, _, question| { questions.lock().unwrap().push(question); Ok(()) }), Arc::new(clock(0)));
        let data = toolbox_native::client_data::ClientData::start(1, 100, broker.clone()).unwrap();
        loop {
            let Some(question) = asked.lock().unwrap().pop() else { break };
            let question: Value = question;
            let rows = if question["query"] == "/UserData/Template/" { json!([{"attributes":{"id":10101,"class":"warrior","race":"human","gender":"male"}}]) } else { json!([]) };
            broker.receive(1, json!({"id":question["id"],"success":true,"data":rows})).unwrap();
            data.poll().unwrap();
        }
        let host = toolbox_mod_tcc::host();
        let shared = Arc::new(toolbox_native::ports::Shared::default());
        let catalog = Arc::new(ProtocolCatalog::load(&source.join("data"), "pc", 100).unwrap());
        let padding = Arc::new(PaddingTable::load_from_file(&source.join("node_modules/tera-network-proxy/lib/connection/integrity/data/padding.json")).unwrap());
        let mut connection = ProxyConnection::new(catalog, padding, 376012, 100, 2, "pc", true);
        connection.state = 2;
        connection.dispatch.set_sysmsg_map([("SMT_FRIEND_SEND_HELLO".to_owned(), 7), ("SMT_FRIEND_RECEIVE_HELLO".to_owned(), 8)].into());
        let config = Profile {
            format_version: 2, interface_listen: "127.0.0.1:0".parse().unwrap(), protocol_version: 376012, major_patch_version: 100, minor_patch_version: 2,
            platform: "pc".into(), camera_enabled: false, modules, camera_settings: "camera-control.json".into(),
            ..serde_json::from_str(include_str!("../../release/defaults/profile.json")).unwrap()
        };
        let services = ClientServices {
            shared: Some(shared), game_pid: 4242, input: None, web: None, external: None, client_id: 1, server_id: json!(2800), server_name: "Asura".into(),
            language: "eur".into(), queries: broker.clone(), data: Some(data), settings: toolbox_native::settings::Bank::new(root), random: Arc::new(|| 0.5),
        };
        let s = ModSession::with_clock_services(root, &config, connection, Arc::new(|_| Ok(())),
            "eme", "live", Arc::new(clock(0)), Arc::new(clock(1_700_000_000_000)), services).unwrap();
        Some(Self { s, host, broker, asked, time, _root: temp })
    }
    /// The game (or another mod, `fake`) gets a packet; whether it reaches the game.
    fn packet(&mut self, name: &str, value: Value, fake: bool) -> bool {
        let d = &mut self.s.connection().dispatch;
        let version = d.get_compiled_definition(name, None).unwrap().0;
        let fields = toolbox_native::packet::event(d, name, version, &value).unwrap();
        let raw = d.write_packet_bytes(name, Some(version), &fields).unwrap();
        d.handle(raw, name.starts_with("S_"), fake).unwrap().is_some()
    }
    /// Wait until the worker has caught up.
    fn until(&self, what: &str, ready: impl Fn(&Tcc) -> bool) {
        let tcc = self.host.state().expect("TCC runs");
        let start = Instant::now();
        while !ready(&tcc.lock()) { assert!(start.elapsed() < Duration::from_secs(5), "{what}"); std::thread::sleep(Duration::from_millis(5)); }
    }
    /// Change a setting; the network side follows within a tick of the worker.
    fn set(&self, change: impl FnOnce(&mut toolbox_tcc::settings::Settings)) {
        self.host.state().unwrap().lock().edit_settings(change);
        std::thread::sleep(Duration::from_millis(250));
    }
    fn sent(&mut self) -> Vec<(String, Value)> {
        let d = &mut self.s.connection().dispatch;
        std::mem::take(&mut d.emitted_packets).into_iter().map(|packet| {
            let name = d.name_for_opcode(packet.opcode).unwrap().to_owned();
            let fields = toolbox_native::game_model::packet(&d.parse_packet(&name, None, &packet.data).unwrap());
            (name, Value::Object(fields))
        }).collect()
    }
    fn login(&mut self) {
        self.packet("S_LOGIN", json!({"gameId":"1","playerId":77,"serverId":2800,"name":"Me","templateId":10101,"level":70,"alive":true}), false);
        self.packet("S_LOAD_TOPO", json!({"zone":7031}), false);
        self.packet("S_SPAWN_ME", json!({"gameId":"1","alive":true}), false);
        self.until("logged in", |t| t.game.me.name == "Me");
    }
}

#[test]
fn it_hears_the_game_and_keeps_only_replaced_windows_from_it() {
    let _alone = alone();
    let Some(mut game) = Game::new() else { return };
    game.login();
    game.until("knows the game", |t| t.game.connected);
    game.set(|s| s.lfg_window_settings.enabled = true);
    game.until("knows the server", |t| t.game.server.name == "Asura");
    assert_eq!(game.host.game(), 4242);
    // The party finder is TCC's, so the game doesn't open its own.
    assert!(!game.packet("S_SHOW_PARTY_MATCH_INFO", json!({"pageCurrent":0,"pageCount":0,"listings":[]}), false));
    game.set(|s| s.lfg_window_settings.enabled = false);
    assert!(game.packet("S_SHOW_PARTY_MATCH_INFO", json!({"pageCurrent":0,"pageCount":0,"listings":[]}), false));
    assert!(game.packet("S_CREATURE_LIFE", json!({"gameId":"1","alive":true}), false));
    assert_eq!(game.s.runtime_errors(), Vec::<String>::new());
}

#[test]
fn every_click_reaches_the_game() {
    let _alone = alone();
    let Some(mut game) = Game::new() else { return };
    game.login();
    game.s.tick().unwrap();
    game.sent();
    let name = || "Friend".to_owned();
    let clicks: Vec<(A, &str, Value)> = vec![
        (A::RequestPartyInfo { player_id: 5, server_id: 1 }, "C_REQUEST_PARTY_INFO", json!({"playerId":5})),
        (A::ApplyToGroup { player_id: 5, server_id: 1 }, "C_APPLY_PARTY", json!({"playerId":5})),
        (A::FriendUser { name: name(), message: "Hi".into() }, "C_ADD_FRIEND", json!({"name":"Friend","message":"Hi"})),
        (A::UnfriendUser { name: name() }, "C_DELETE_FRIEND", json!({"name":"Friend"})),
        (A::BlockUser { name: name(), server_id: 1 }, "C_BLOCK_USER", json!({"name":"Friend"})),
        (A::UnblockUser { name: name() }, "C_REMOVE_BLOCKED_USER", json!({"name":"Friend"})),
        (A::SetInvitePower { server_id: 1, player_id: 5, can_invite: true }, "C_CHANGE_PARTY_MEMBER_AUTHORITY", json!({"serverId":1,"playerId":5,"canInvite":true})),
        (A::DelegateLeader { server_id: 1, player_id: 5 }, "C_CHANGE_PARTY_MANAGER", json!({"serverId":1,"playerId":5})),
        (A::KickUser { server_id: 1, player_id: 5 }, "C_BAN_PARTY_MEMBER", json!({"serverId":1,"playerId":5})),
        (A::InspectUser { name: name(), server_id: 1 }, "C_REQUEST_USER_PAPERDOLL_INFO", json!({"name":"Friend","zoom":false})),
        (A::InspectUserByGameId { game_id: 9_000_000_000_000_000_001 }, "C_REQUEST_USER_PAPERDOLL_INFO_WITH_GAMEID", json!({"gameId":"9000000000000000001"})),
        (A::GroupInviteUser { name: name(), raid: true }, "C_REQUEST_CONTRACT", json!({"type":4,"name":"Friend","data":[1]})),
        (A::GuildInviteUser { name: name() }, "C_INVITE_USER_TO_GUILD", json!({"name":"Friend"})),
        (A::AcceptBrokerOffer { player_id: 0x0102, listing_id: 7 }, "C_REQUEST_CONTRACT", json!({"type":35,"data":[2,1,0,0,7,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0]})),
        (A::DeclineBrokerOffer { player_id: 5, listing_id: 7 }, "C_TRADE_BROKER_REJECT_SUGGEST", json!({"playerId":5,"listing":7})),
        (A::DeclineUserGroupApply { player_id: 5, server_id: 1 }, "C_PARTY_APPLICATION_DENIED", json!({"pid":5})),
        (A::PublicizeListing, "C_REQUEST_PARTY_MATCH_LINK", json!({})),
        (A::RemoveListing, "C_UNREGISTER_PARTY_INFO", json!({"unk1":20,"minLevel":1,"maxLevel":65,"unk3":3})),
        (A::RequestListingsPage { page: 2 }, "C_REQUEST_PARTY_MATCH_INFO_PAGE", json!({"page":2,"unk1":3})),
        (A::AskInteractive { server_id: 1, name: name() }, "C_ASK_INTERACTIVE", json!({"unk":1,"serverId":1,"name":"Friend"})),
        (A::RequestExTooltip { item_uid: 77, owner: "Me".into() }, "C_SHOW_ITEM_TOOLTIP_EX", json!({"type":17,"dbid":"77"})),
        (A::RequestNonDbItemInfo { item_id: 88 }, "C_REQUEST_NONDB_ITEM_INFO", json!({"item":88})),
        (A::RegisterListing { message: "LFM".into(), raid: false }, "C_REGISTER_PARTY_INFO", json!({"message":"LFM"})),
        (A::DisbandGroup, "C_DISMISS_PARTY", json!({})),
        (A::LeaveGroup, "C_LEAVE_PARTY", json!({})),
        (A::RequestListingCandidates, "C_REQUEST_CANDIDATE_LIST", json!({})),
        (A::ForceSystemMessage { message: "@1".into() }, "S_SYSTEM_MESSAGE", json!({"message":"@1"})),
        (A::ReturnToLobby, "C_RETURN_TO_LOBBY", json!({})),
        (A::ResetInstance, "C_RESET_ALL_DUNGEON", json!({})),
        (A::ChatLink { data: ":tcc:".into() }, "S_CHAT", json!({"channel":18,"name":"tccChatLink","message":":tcc:"})),
    ];
    for (click, packet, fields) in clicks {
        game.host.carry_out(Action::Game(click.clone()));
        game.s.tick().unwrap();
        let sent = game.sent();
        assert_eq!(game.s.runtime_errors(), Vec::<String>::new(), "{click:?}");
        let [(name, got)] = &sent[..] else { panic!("{click:?} sent {sent:?}") };
        assert_eq!(name, packet);
        for (field, value) in fields.as_object().unwrap() {
            let got = if got[field]["data"].is_array() { &got[field]["data"] } else { &got[field] };
            let same = got == value || got.to_string().trim_matches('"') == value.to_string().trim_matches('"') || (value == &json!([1]) && !got.is_null());
            assert!(same, "{click:?}: {field} is {got}, not {value}");
        }
    }
    game.host.carry_out(Action::Game(A::RequestListings { min_level: 70, max_level: 1 }));
    game.s.tick().unwrap();
    let sent = game.sent();
    assert_eq!(sent.iter().map(|(name, _)| name.as_str()).collect::<Vec<_>>(), ["C_PARTY_MATCH_WINDOW_CLOSED", "C_REQUEST_PARTY_MATCH_INFO"]);
    assert_eq!((&sent[1].1["minlvl"], &sent[1].1["maxlvl"]), (&json!(1), &json!(1)));
}

#[test]
fn it_asks_the_game_for_data_and_listens_to_other_mods() {
    let _alone = alone();
    let Some(mut game) = Game::new() else { return };
    game.login();
    game.asked.lock().unwrap().clear();
    game.host.carry_out(Action::Query { id: 7, path: "/StrSheet_Item/String@id=?/".into(), arguments: vec!["88".into()], attribute: "string".into() });
    let question = game.asked.lock().unwrap().remove(0);
    assert_eq!((&question["query"], &question["arguments"]), (&json!("/StrSheet_Item/String@id=?/"), &json!([88])));
    assert!(game.broker.receive(1, json!({"id":question["id"],"success":true,"data":{"attributes":{"string":"Potion"}}})).unwrap());
    game.s.tick().unwrap();

    // The changed chat window of the game tells through the toolbox channel that it is open.
    game.packet("S_PRIVATE_CHAT", json!({"channel":11,"authorName":"","message":":tcc-chatMode:true"}), true);
    game.until("chat open", |t| t.game.in_game_chat_open);
    assert!(game.s.execute(":tcc-chatmode false").unwrap());
    game.until("chat closed", |t| !t.game.in_game_chat_open);
    let shown = |t: &Tcc| t.notifications.shown.iter().chain(&t.notifications.queue).any(|n| n.title == "Title" && n.text == "Text");
    assert!(game.s.execute("tcc notify Title Text 1 5").unwrap());
    game.until("notification", shown);

    // A hello from TCC's author.
    game.sent();
    let d = &mut game.s.connection().dispatch;
    let hello = d.build_system_message("SMT_FRIEND_RECEIVE_HELLO", &[("UserName".to_owned(), "Foglio".to_owned())].into()).unwrap();
    game.packet("S_SYSTEM_MESSAGE", json!({"message":hello}), false);
    let lit = |game: &mut Game| game.sent().into_iter().filter(|(name, _)| name == "S_USER_EFFECT").map(|(_, effect)| effect["operation"].clone()).collect::<Vec<_>>();
    assert_eq!(lit(&mut game), [json!(1)]);
    game.time.fetch_add(10_000, Ordering::AcqRel);
    game.s.tick().unwrap();
    assert_eq!(lit(&mut game), [json!(2)]);
    game.until("message names", |t| t.game.message_names.values().any(|name| name == "SMT_FRIEND_RECEIVE_HELLO"));

    // Back at the start of the game: the chat window is told how to behave two seconds later.
    game.set(|s| s.set_chat_enabled(true));
    game.sent();
    game.packet("C_LOAD_TOPO_FIN", json!({}), false);
    game.s.tick().unwrap();
    assert!(!game.sent().iter().any(|(name, _)| name == "S_CHAT"));
    game.time.fetch_add(2000, Ordering::AcqRel);
    game.s.tick().unwrap();
    let lines: Vec<_> = game.sent().into_iter().filter(|(name, _)| name == "S_CHAT").map(|(_, chat)| chat["message"].as_str().unwrap().to_owned()).collect();
    assert_eq!(lines, [":tcc-proxyOn:", ":tcc-chatOff:"]);
    assert_eq!(game.s.runtime_errors(), Vec::<String>::new());
}

#[test]
fn a_closed_connection_leaves_no_game_behind() {
    let _alone = alone();
    let Some(mut game) = Game::new() else { return };
    game.login();
    let Game { s, host, .. } = game;
    drop(s);
    let start = Instant::now();
    while host.state().unwrap().lock().game.connected { assert!(start.elapsed() < Duration::from_secs(5)); std::thread::sleep(Duration::from_millis(5)); }
    assert_eq!(host.game(), 0);
}

/// A new installation with every mod of the release switched on, TCC too.
#[test]
fn tcc_gets_along_with_all_other_mods() {
    let _alone = alone();
    let repo = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../release");
    let shipped: Profile = serde_json::from_str(&fs::read_to_string(repo.join("defaults/profile.json")).unwrap()).unwrap();
    // One emulator at a time, and what needs the running app is tested with it.
    let modules: Vec<Module> = shipped.modules.into_iter().filter(|m| !matches!(m.id.as_str(), "ngsp_100" | "external-interface"))
        .map(|m| Module { enabled: true, dependencies: m.dependencies.into_iter().filter(|id| id != "ngsp_100" && id != "external-interface").collect(), conflicts: vec![], ..m }).collect();
    let count = modules.len();
    let Some(installed) = toolbox_native::test_env::release_path("modules") else { return };
    let Some(mut game) = Game::with(modules, Some(&installed)) else { return };
    assert_eq!(game.s.runtime_errors(), Vec::<String>::new());
    game.login();
    game.set(|s| s.set_chat_enabled(true));
    for second in 0..30 {
        game.packet("S_CREATURE_CHANGE_HP", json!({"target":"1","curHp":"900","maxHp":"1000","diff":"-100"}), false);
        game.packet("S_CHAT", json!({"channel":0,"gameId":"5","name":"Friend","message":format!("<FONT>hello {second}</FONT>")}), false);
        game.time.fetch_add(1000, Ordering::AcqRel);
        game.s.tick().unwrap();
        // Questions about the game's files are answered with nothing.
        for question in std::mem::take(&mut *game.asked.lock().unwrap()) { let _ = game.broker.receive(1, json!({"id":question["id"],"success":true,"data":[]})); }
    }
    game.until("chat arrives", |t| t.chat.messages.iter().any(|m| m.author == "Friend"));
    game.until("health arrives", |t| t.game.me.hp == 900.);
    assert_eq!(game.s.runtime_errors(), Vec::<String>::new());
    println!("{count} mods together");
}

/// Every mod is off in a new installation, so each must work with only what My Mods turns on with it.
#[test]
fn each_mod_works_with_only_what_it_needs() {
    let _alone = alone();
    let repo = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../release");
    let shipped: Profile = serde_json::from_str(&fs::read_to_string(repo.join("defaults/profile.json")).unwrap()).unwrap();
    let Some(installed) = toolbox_native::test_env::release_path("modules") else { return };
    // External Interface needs the running app and is tested with it.
    let external = "external-interface";
    let ids: Vec<String> = shipped.modules.iter().map(|m| m.id.clone()).filter(|id| id != external).collect();
    let next = std::sync::atomic::AtomicUsize::new(0);
    let failed = Mutex::new(Vec::new());
    std::thread::scope(|scope| {
        for _ in 0..8 {
            scope.spawn(|| while let Some(id) = ids.get(next.fetch_add(1, Ordering::AcqRel)) {
                let mut needed = vec!["command".to_owned(), "tera-game-state".to_owned(), id.clone()];
                let mut at = 0;
                while at < needed.len() {
                    let more = shipped.modules.iter().find(|m| m.id == needed[at]).unwrap().dependencies.clone();
                    needed.extend(more);
                    at += 1;
                }
                let modules = shipped.modules.iter().cloned().map(|mut m| {
                    m.enabled = m.id != external && needed.contains(&m.id);
                    m.dependencies.retain(|id| id != external);
                    m
                }).collect();
                let mut game = Game::with(modules, Some(&installed)).unwrap();
                game.packet("S_LOGIN", json!({"gameId":"1","playerId":77,"serverId":2800,"name":"Me","templateId":10101,"level":70,"alive":true}), false);
                game.packet("S_LOAD_TOPO", json!({"zone":7031}), false);
                game.packet("S_SPAWN_ME", json!({"gameId":"1","alive":true}), false);
                for _ in 0..10 {
                    game.packet("S_CREATURE_CHANGE_HP", json!({"target":"1","curHp":"900","maxHp":"1000","diff":"-100"}), false);
                    game.time.fetch_add(1000, Ordering::AcqRel);
                    game.s.tick().unwrap();
                    for question in std::mem::take(&mut *game.asked.lock().unwrap()) { let _ = game.broker.receive(1, json!({"id":question["id"],"success":true,"data":[]})); }
                }
                let errors = game.s.runtime_errors();
                let running = matches!(id.as_str(), "command" | "tera-game-state") || game.s.active_modules().contains(id);
                if !errors.is_empty() || !running { failed.lock().unwrap().push(format!("{id}: running {running}, {errors:?}")); }
            });
        }
    });
    assert_eq!(*failed.lock().unwrap(), Vec::<String>::new());
}
