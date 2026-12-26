#[path = "support/built_in.rs"]
mod built_in;
mod support;
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    fs,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc,
    },
};
use toolbox_core::{FieldValue, PaddingTable, ProtocolCatalog, ProxyConnection};
use toolbox_native::{
    profile::{Module, Profile},
    session::ModSession,
    transport::ConnectionHandler,
};

fn decode_hex(text: &str) -> Vec<u8> {
    (0..text.len())
        .step_by(2)
        .map(|index| u8::from_str_radix(&text[index..index + 2], 16).unwrap())
        .collect()
}
fn hex(data: &[u8]) -> String {
    data.iter().map(|byte| format!("{byte:02x}")).collect()
}
fn module(id: &str) -> Module {
    Module {
        id: id.into(),
        enabled: true,
        implementation: "native-fixture".into(),
        source_hash: String::new(),
        settings_hash: String::new(),
        dependencies: vec![],
        conflicts: vec![],
        reason: "Fixture".into(),
        command_prefix: String::new(),
        reloadable: matches!(id, "afker" | "macro-maker" | "auto-wine" | "true-everful-nostrum" | "achievement-tracker"),
    }
}
/// The settings file of the command module.
fn command_settings() -> Value {
    json!({"version":3,"data":{"silent_mode":false,"login_message":false,"private_channel_name":"Toolbox","public_enable":true,"hide_module_names":false}})
}
/// Gives Fps Utils the names of skills and NPCs.
fn copy_fps_data(source: &std::path::Path, root: &std::path::Path) {
    let directory = root.join("modules/fps-utils/lib/data");
    fs::create_dir_all(&directory).unwrap();
    for file in fs::read_dir(source.join("mods/fps-utils-master/lib/data")).unwrap() {
        let file = file.unwrap();
        if file.path().extension().is_some_and(|extension| extension == "json") {
            fs::copy(file.path(), directory.join(file.file_name())).unwrap();
        }
    }
}
fn connection(source: &std::path::Path) -> ProxyConnection {
    let catalog = Arc::new(ProtocolCatalog::load(&source.join("data"), "pc", 100).unwrap());
    let padding = source.join("node_modules/tera-network-proxy/lib/connection/integrity/data/padding.json");
    let padding = Arc::new(PaddingTable::load_from_file(&padding).unwrap());
    let mut connection = ProxyConnection::new(catalog, padding, 376012, 100, 2, "pc", true);
    connection.state = 2;
    connection
}
fn profile(modules: Vec<Module>) -> Profile {
    built_in::use_mods();
    Profile {
        format_version: 2,
        interface_listen: "127.0.0.1:0".parse().unwrap(),
        protocol_version: 376012,
        major_patch_version: 100,
        minor_patch_version: 2,
        platform: "pc".into(),
        camera_enabled: false,
        modules,
        camera_settings: "camera-control.json".into(),
        check_integrity: true,
    }
}
fn client_services(
    queries: Arc<toolbox_native::query::Broker>,
    data: Arc<toolbox_native::client_data::ClientData>,
    settings: Arc<toolbox_native::settings::Bank>,
) -> toolbox_native::session::ClientServices {
    toolbox_native::session::ClientServices {
        shared: None,
        game_pid: 0,
        input: None,
        web: None,
        external: None,
        client_id: 1,
        server_id: json!(1),
        server_name: "Tera Europe MT".into(),
        language: "eur".into(),
        queries,
        data: Some(data),
        settings,
        random: Arc::new(|| 0.5),
    }
}
/// Handles one packet like the game connection does, and then lets the mods work.
/// Returns whether the packet went on to where it was going.
fn packet(session: &mut ModSession, name: &str, version: u32, value: Value) -> bool {
    let dispatch = &mut session.connection().dispatch;
    let fields = toolbox_native::packet::event(dispatch, name, version, &value).unwrap();
    let raw = dispatch.write_packet_bytes(name, Some(version), &fields).unwrap();
    let passed = dispatch.handle(raw, name.starts_with('S'), false).unwrap().is_some();
    session.tick().unwrap();
    passed
}
fn session(root: &std::path::Path, id: &str, time: Arc<AtomicU64>) -> Option<ModSession> {
    session_input(root, id, time, None)
}
fn session_input(
    root: &std::path::Path,
    id: &str,
    time: Arc<AtomicU64>,
    input: Option<Arc<dyn toolbox_native::input::Factory>>,
) -> Option<ModSession> {
    session_input_settings(root, id, time, input, None)
}
fn session_input_settings(
    root: &std::path::Path,
    id: &str,
    time: Arc<AtomicU64>,
    input: Option<Arc<dyn toolbox_native::input::Factory>>,
    bank: Option<Arc<toolbox_native::settings::Bank>>,
) -> Option<ModSession> {
    fs::create_dir_all(root.join("modules/command")).unwrap();
    fs::write(root.join("modules/command/config.json"),serde_json::to_vec(&command_settings()).unwrap()).unwrap();
    fs::create_dir_all(root.join(format!("modules/{id}"))).unwrap();
    let (filename, settings) = match id {
        "macro-maker" => (
            "config.json",
            json!({"enabled":true,"repeaterStartSuspended":true,"repeaterOnlyInCombat":false}),
        ),
        "fps-utils" => (
            "config.json",
            json!({"version":19,"data":toolbox_native::fps::settings::defaults()}),
        ),
        "translate-chat" => (
            "config.json",
            json!({"version":2,"data":{"enabled":true,"sourceLang":"auto","targetLang":"de","sendMode":false,"sendLang":"de"}}),
        ),
        "dynamic-day" => (
            "settings.json",
            json!({"version":3,"data":{"timeType":"static","staticTime":"day","updateTryDelay":1800000,"delayAtSpawn":3000,"transitionTime":5}}),
        ),
        "afker" => (
            "config.json",
            json!({"version":81.3,"data":{"enabled":true,"logs":false}}),
        ),
        "tera-guide" => ("config.json",json!({"version":1.19,"data":{"enabled":true,"language":"en","stream":false,"lNotice":false,"gNotice":false,"spawnObject":true,"speech":{"enabled":false,"rate":2,"volume":100,"gender":"female"},"cc":["</font><font color=\"#ffff00\">"],"debug":{"all":false,"chat":false},"dungeons":{"2105":{"name":"Draakon Arena","verbose":true,"spawnObject":true}}}})),
        "auto-pet" => (
            "config.json",
            json!({"version":2,"data":{"enabled":true,"petFood":[{"id":100,"name":"Food","cd":2}],"feedWhenBelow":90,"servantsList":{"1_10":{"id":"123","dbid":"456","name":"Pet"}},"characters":{}}}),
        ),
        "auto-vanguard" => (
            "config.json",
            json!({"version":4,"data":{"enabled":true,"exclude":{}}}),
        ),
        "auto-banker" => (
            "config.json",
            json!({"version":3,"data":{"enabled":true,"blacklist":{},"delay":150}}),
        ),
        "instant-everything" => (
            "config.json",
            json!({"version":1,"data":{"enchant":true,"upgrade":true,"soulbind":true,"merge":true,"dismantle":true}}),
        ),
        "justspamf" => ("config.json", json!({"version":4,"data":{"enabled":true}})),
        "no-more-motes" => (
            "settings.json",
            json!({"version":1,"data":{"enabled":true,"mysticMode":false}}),
        ),
        "auto-cutscene" => ("config.json", json!({"enable":true})),
        "salt-remover" => ("config.json", json!({"enabled":true})),
        "lotus-cycle" => (
            "config.json",
            serde_json::from_str(include_str!("../assets/lotus-cycle/default-config.json")).unwrap(),
        ),
        _ => ("config.json", json!({})),
    };
    let path = root.join(format!("modules/{id}/{filename}"));
    if !matches!(id, "macro-maker" | "dynamic-day") || !path.is_file() {
        fs::write(path, serde_json::to_vec(&settings).unwrap()).unwrap();
    }
    let source = toolbox_native::test_env::reference_dir()?;
    // A test that brings its own macros doesn't need the reference ones.
    if id == "macro-maker" && !root.join("modules/macro-maker/macros/Warrior.json").exists() {
        let data = toolbox_native::test_env::docs_json("native-macro-reference.json")?;
        fs::create_dir_all(root.join("modules/macro-maker/macros")).unwrap();
        fs::write(
            root.join("modules/macro-maker/macros/Warrior.json"),
            serde_json::to_vec(&data["definition"]).unwrap(),
        )
        .unwrap();
    }
    if id == "battle-notify" && !root.join("modules/battle-notify/config/common.json").exists() {
        let data = toolbox_native::test_env::docs_json("native-battle-reference.json")?;
        fs::create_dir_all(root.join("modules/battle-notify/config")).unwrap();
        for (name, value) in data["configs"].as_object().unwrap() {
            fs::write(
                root.join("modules/battle-notify/config")
                    .join(format!("{name}.json")),
                serde_json::to_vec(value).unwrap(),
            )
            .unwrap();
        }
    }
    if id == "fps-utils" {
        copy_fps_data(&source, root);
    }
    if id == "translate-chat" {
        let data = root.join("modules/translate-chat/lib/language-detector/data");
        fs::create_dir_all(&data).unwrap();
        for name in ["lang.json", "unicode_blocks.json"] {
            fs::copy(
                source
                    .join("mods/translate-chat/lib/language-detector/data")
                    .join(name),
                data.join(name),
            )
            .unwrap();
        }
    }
    if id == "dynamic-day" {
        fs::create_dir_all(root.join("modules/dynamic-day/data")).unwrap();
        fs::copy(
            source.join("mods/dynamic-day/data/aero.json"),
            root.join("modules/dynamic-day/data/aero.json"),
        )
        .unwrap();
    }
    if id == "auto-loot" {
        let text = fs::read_to_string(source.join("mods/auto-loot/config.js")).unwrap();
        let data = toolbox_native::const_data::object(&text).unwrap();
        fs::write(
            root.join("modules/auto-loot/config.json"),
            serde_json::to_vec(&data).unwrap(),
        )
        .unwrap();
    }
    if id == "auto-banker" {
        fs::create_dir_all(root.join("modules/auto-banker/defs")).unwrap();
        for name in ["C_PUT_WARE_ITEM.3.def", "S_VIEW_WARE_EX.2.def"] {
            fs::copy(
                source.join("mods/auto-banker-master/defs").join(name),
                root.join("modules/auto-banker/defs").join(name),
            )
            .unwrap();
        }
    }
    if id == "auto-pot" {
        for name in ["config.json", "hp.json", "mp.json"] {
            fs::copy(
                source.join("mods/auto-pot").join(name),
                root.join("modules/auto-pot").join(name),
            )
            .unwrap();
        }
    }
    if id == "auto-pet" {
        fs::create_dir_all(root.join("modules/auto-pet/defs")).unwrap();
        for name in [
            "C_REQUEST_SPAWN_SERVANT.1.def",
            "C_REQUEST_SPAWN_SERVANT.2.def",
            "C_START_SERVANT_ACTIVE_SKILL.1.def",
            "C_START_SERVANT_ACTIVE_SKILL.2.def",
            "S_START_COOLTIME_SERVANT_SKILL.1.def",
            "S_UPDATE_SERVANT_INFO.1.def",
        ] {
            fs::copy(
                source.join("mods/auto-pet/defs").join(name),
                root.join("modules/auto-pet/defs").join(name),
            )
            .unwrap();
        }
    }
    if id == "friendlist-fix" {
        for name in ["S_FRIEND_LIST.99.def", "S_UPDATE_FRIEND_INFO.99.def"] {
            fs::copy(
                source.join("mods/friendlist-fix-main").join(name),
                root.join("modules/friendlist-fix").join(name),
            )
            .unwrap();
        }
    }
    let mut connection = connection(&source);
    connection.dispatch.set_sysmsg_map(BTreeMap::from([
        ("SMT_ITEM_USED".into(), 123),
        ("SMT_OTHER".into(), 124),
    ]));
    let needs_model = (matches!(id, "fps-utils" | "broker-watcher" | "pinger.js") && bank.is_some()) || matches!(
        id,
        "translate-chat"
            | "translate-chat-ai"
            | "battle-notify"
            | "macro-maker"
            | "bugfix"
            | "dynamic-day"
            | "backstabs-manager"
            | "nomoreinventorylag-master"
            | "no-more-delayed-buffs"
            | "barsetrum.js"
            | "auto-vanguard"
            | "auto-loot"
            | "auto-banker"
            | "instant-everything"
            | "auto-pot"
            | "auto-wine"
            | "true-everful-nostrum"
            | "lotus-cycle"
            | "card-fusion"
            | "tera-guide"
            | "generic-box-opener-item-user"
            | "auto-pet"
            | "auto-negotiate"
            | "yarm"
    );
    let mut modules = vec![module("command"), module(id)];
    if id == "dynamic-day" && bank.is_some() {
        modules[1].enabled = false;
    }
    if id=="tera-guide" {
        modules[1].dependencies=vec!["library".into()];
        modules.push(module("library"));
    }
    if id == "macro-maker" {
        modules.push(module("library"));
    }
    let services = if needs_model {
        modules.push(module("tera-game-state"));
        let requests = Arc::new(std::sync::Mutex::new(Vec::<Value>::new()));
        let sent = requests.clone();
        let holder: Arc<std::sync::Mutex<Option<std::sync::Weak<toolbox_native::query::Broker>>>> =
            Arc::new(std::sync::Mutex::new(None));
        let weak = holder.clone();
        let broker = toolbox_native::query::Broker::new(
            Arc::new(move |client, _, payload| {
                if payload["query"]
                    .as_str()
                    .is_some_and(|query| query.starts_with("/SkillData/"))
                {
                    if let Some(broker) = weak
                        .lock()
                        .unwrap()
                        .as_ref()
                        .and_then(std::sync::Weak::upgrade)
                    {
                        broker.receive(client,json!({"id":payload["id"],"success":true,"data":[{"attributes":{"id":123,"type":"CatchBack"}},{"attributes":{"id":320100,"type":"catchback"}},{"attributes":{"id":124,"type":"other"}}]}))?;
                    }
                } else if payload["query"] == "/ItemData/Item@id=?/" {
                    if let Some(broker) = weak.lock().unwrap().as_ref().and_then(std::sync::Weak::upgrade) {
                        broker.receive(client,json!({"id":payload["id"],"success":true,"data":[{"attributes":{"id":152898,"requiredLevel":20}},{"attributes":{"id":184659}},{"attributes":{"id":100451,"requiredLevel":20}},{"attributes":{"id":89067,"requiredLevel":1}},{"attributes":{"id":207546,"requiredLevel":1}},{"attributes":{"id":150534,"requiredLevel":60}}]}))?;
                    }
                } else {
                    sent.lock().unwrap().push(payload);
                }
                Ok(())
            }),
            Arc::new(|| 0),
        );
        *holder.lock().unwrap() = Some(Arc::downgrade(&broker));
        let data = toolbox_native::client_data::ClientData::start(1, 100, broker.clone()).unwrap();
        let class = if id == "barsetrum.js" {
            "assassin"
        } else {
            "warrior"
        };
        let mut users = vec![json!({"attributes":{"id":10101,"class":class,"race":"human","gender":"male"}}),json!({"attributes":{"id":10102,"class":"berserker","race":"human","gender":"male"}})];
        if id == "auto-wine" {
            for (index, class) in ["warrior","berserker","glaiver","lancer","archer","slayer","fighter","sorcerer","soulless","engineer","assassin","elementalist","priest","unknown"].into_iter().enumerate() {
                users.push(json!({"attributes":{"id":12000+index,"class":class,"race":"human","gender":"male"}}));
            }
        }
        let answers = [
            json!(users),
            json!([]),
            json!([{"attributes":{"id":13,"channelType":"dungeon"}},{"attributes":{"id":90,"channelType":"battleField"}},{"attributes":{"id":152,"channelType":"citywar"}}]),
            if id=="card-fusion" { json!([301001,301002,301003,301004,341034,301005,301006].map(|id|json!({"attributes":{"id":id,"combatItemType":"COLLECTION_CARD","rareGrade":if id==301005{0}else{2}}}))) } else { json!([]) },
            json!([]),
            json!([{"attributes":{"id":300,"name":"Test Buff","time":100},"children":[]}]),
            json!([]),
        ];
        for (index, answer) in answers.into_iter().enumerate() {
            let query = requests.lock().unwrap()[index].clone();
            broker
                .receive(1, json!({"id":query["id"],"success":true,"data":answer}))
                .unwrap();
            data.poll().unwrap();
        }
        let settings = bank.unwrap_or_else(|| toolbox_native::settings::Bank::new(root));
        Some(toolbox_native::session::ClientServices {
            input,
            web: Some(Arc::new(support::Translator)),
            ..client_services(broker.clone(), data, settings)
        })
    } else {
        None
    };
    let config = profile(modules);
    let elapsed = time.clone();
    let wall_time = time.clone();
    let clock: toolbox_native::ports::Millis = Arc::new(move || elapsed.load(Ordering::Acquire));
    let wall: toolbox_native::ports::Millis =
        Arc::new(move || 1700000000000 + wall_time.load(Ordering::Acquire));
    if let Some(services) = services {
        Some(ModSession::with_clock_services(
            root,
            &config,
            connection,
            Arc::new(|_| Ok(())),
            "eme",
            "live",
            clock,
            wall,
            services,
        )
        .unwrap())
    } else {
        Some(ModSession::with_clock(
            root,
            &config,
            connection,
            Arc::new(|_| Ok(())),
            "eme",
            "live",
            clock,
            wall,
        )
        .unwrap())
    }
}
#[test]
fn logger_network_scope_drives_capture_commands_requests_and_releases_every_old_generation() {
    let directory = tempfile::tempdir().unwrap();
    let time = Arc::new(AtomicU64::new(0));
    let Some(mut session) = session(directory.path(), "packet-logger", time.clone()) else { return; };
    let shared = session.shared.clone();
    let registry = &shared.logger;
    let views = registry.snapshot();
    assert_eq!(views.len(), 1);
    let id = views[0].id;
    let dispatch = &mut session.connection().dispatch;
    let raw = dispatch
        .write_packet_bytes("S_PING", Some(1), &BTreeMap::new())
        .unwrap();
    dispatch.handle(raw, true, false).unwrap();
    time.store(100, Ordering::Release);
    session.tick().unwrap();
    assert_eq!(registry.snapshot()[0].state.packets, ["S_PING"]);
    assert!(session.execute("logger").unwrap());
    assert!(registry.snapshot()[0].state.open_requested);
    let (wake, ready) = std::sync::mpsc::channel();
    session.set_waker(Arc::new(move || {
        let _ = wake.send(());
    }));
    ready
        .recv_timeout(std::time::Duration::from_secs(1))
        .unwrap();
    let endpoint = shared.clone();
    let request = std::thread::spawn(move || endpoint.logger.request(id, "pause", Value::Null));
    ready
        .recv_timeout(std::time::Duration::from_secs(1))
        .unwrap();
    session.before_packet().unwrap();
    assert_eq!(request.join().unwrap().unwrap(), json!({}));
    assert!(registry.snapshot()[0].state.paused);
    let endpoint = shared.clone();
    let request = std::thread::spawn(move || endpoint.logger.request(id, "pause", Value::Null));
    ready
        .recv_timeout(std::time::Duration::from_secs(1))
        .unwrap();
    session.execute("toolbox unload packet-logger").unwrap();
    assert!(request.join().unwrap().is_err());
    assert!(registry.snapshot().is_empty());
    assert!(!session.execute("logger").unwrap());
    session.execute("toolbox load packet-logger").unwrap();
    let reloaded = registry.snapshot();
    assert_eq!(reloaded.len(), 1);
    assert_ne!(reloaded[0].id, id);
    assert!(!reloaded[0].state.paused);
    assert!(reloaded[0].state.packets.is_empty());
    assert!(session.runtime_errors().is_empty());
    drop(session);
    assert!(registry.snapshot().is_empty());
}
#[test]
fn battle_notifications_match_source_conditions_targets_and_exact_message_packets() {
    let Some(reference) =
        toolbox_native::test_env::docs_json("native-battle-reference.json")
    else {
        return;
    };
    assert_eq!(reference["runtime"]["electron"], "16.0.2");
    let temporary = tempfile::tempdir().unwrap();
    let time = Arc::new(AtomicU64::new(0));
    let Some(mut session) = session(temporary.path(), "battle-notify", time.clone()) else { return; };
    let mut logged = 0;
    for (index, case) in reference["cases"].as_array().unwrap().iter().enumerate() {
        let forwarded = if let Some(name) = case["name"].as_str() {
            session
                .connection()
                .dispatch
                .handle(
                    decode_hex(case["input"].as_str().unwrap()),
                    name.starts_with('S'),
                    case["fake"].as_bool().unwrap(),
                )
                .unwrap()
                .map(|packet| json!(hex(&packet)))
                .unwrap_or(Value::Null)
        } else {
            time.store(case["time"].as_u64().unwrap(), Ordering::Release);
            Value::Null
        };
        session.tick().unwrap();
        assert!(
            session.runtime_errors().is_empty(),
            "Battle case {index}: {:?}",
            session.runtime_errors()
        );
        assert!(
            session.connection().dispatch.hook_errors.is_empty(),
            "Battle hooks at {index}: {:?}",
            session.connection().dispatch.hook_errors
        );
        // This oracle instantiates Battle Notify and game state only. Command's
        // private-channel startup packet is covered by the shared-mod oracle.
        let join = session
            .connection()
            .dispatch
            .opcode_for_name("S_JOIN_PRIVATE_CHANNEL")
            .unwrap();
        let sent: Vec<_> = session
            .connection()
            .dispatch
            .emitted_packets
            .drain(..)
            .filter(|packet| packet.opcode != join)
            .map(|packet| {
                assert!(!packet.outgoing);
                hex(&packet.data)
            })
            .collect();
        assert_eq!(forwarded, case["forwarded"], "Battle forwarding at {index}");
        assert_eq!(
            json!(sent),
            case["sent"],
            "Battle notifications at {index}: {case}"
        );
        let logs = session.logs();
        let expected: Vec<_> = case["warnings"]
            .as_array()
            .unwrap()
            .iter()
            .map(|value| {
                value
                    .as_str()
                    .unwrap()
                    .strip_prefix("Error: ")
                    .unwrap_or(value.as_str().unwrap())
            })
            .collect();
        assert_eq!(logs[logged..], expected, "Battle warnings at {index}");
        logged = logs.len();
    }
}
#[test]
fn macro_focus_repeaters_selection_reload_and_teardown_own_all_input_callbacks() {
    let temporary = tempfile::tempdir().unwrap();
    let root = temporary.path();
    fs::create_dir_all(root.join("modules/macro-maker")).unwrap();
    fs::write(
        root.join("modules/macro-maker/config.json"),
        serde_json::to_vec(
            &json!({"enabled":true,"repeaterStartSuspended":true,"repeaterOnlyInCombat":true}),
        )
        .unwrap(),
    )
    .unwrap();
    let recorder = Arc::new(support::InputRecorder::default());
    let bank = toolbox_native::settings::Bank::new(root);
    let Some(mut session) = session_input_settings(
        root,
        "macro-maker",
        recorder.time.clone(),
        Some(recorder.clone()),
        Some(bank.clone()),
    ) else { return; };
    let definition = |key: &str| json!({"enabled":true,"toggleRepeaterKey":"down","hotkeys":{"q":{"enabled":true,"repeater":true,"onPress":{"action":"keyTap","key":key,"holdDuration":20}}},"skills":{}});
    for (file, key) in [
        ("Hero-1.json", "1"),
        ("Hero.json", "2"),
        ("Warrior.json", "3"),
    ] {
        fs::write(
            root.join("modules/macro-maker/macros").join(file),
            serde_json::to_vec(&definition(key)).unwrap(),
        )
        .unwrap();
    }
    packet(
        &mut session,
        "S_LOGIN",
        14,
        json!({"gameId":111,"templateId":10101,"name":"Hero","alive":true}),
    );
    let first = recorder.latest();
    // With repeaterOnlyInCombat enabled, the manual toggle key cannot turn repeaters on out of combat.
    first.event("down", true);
    first.event("down", false);
    session.tick().unwrap();
    first.event("q", true);
    session.tick().unwrap();
    recorder.time.store(1, Ordering::Release);
    session.tick().unwrap();
    assert_eq!(
        recorder.take(),
        vec![json!({"time":1,"key":"1","gesture":"down"})],
        "Suspended repeater still runs normal hotkey actions"
    );
    first.event("q", false);
    session.tick().unwrap();
    packet(
        &mut session,
        "S_USER_STATUS",
        3,
        json!({"gameId":111,"status":1}),
    );
    // Manual toggle key cannot disable repeaters during combat either.
    first.event("down", true);
    first.event("down", false);
    session.tick().unwrap();
    first.event("q", true);
    session.tick().unwrap();
    assert_eq!(
        recorder.take(),
        vec![json!({"time":1,"key":"q","gesture":"tap"})]
    );
    recorder.time.store(2, Ordering::Release);
    session.tick().unwrap();
    let events = recorder.take();
    assert!(events.iter().any(|e| e["key"] == "q"));
    assert!(events.iter().any(|e| e["key"] == "1"));
    first.focused.store(false, Ordering::Release);
    recorder.time.store(3, Ordering::Release);
    session.tick().unwrap();
    assert!(recorder.take().is_empty());
    first.event("q", false);
    session.tick().unwrap();
    first.focused.store(true, Ordering::Release);
    // Leave combat before testing a reload out of combat.
    packet(
        &mut session,
        "S_USER_STATUS",
        3,
        json!({"gameId":111,"status":0}),
    );
    // Saving and waiting does not reload until the settings-close notification.
    let config_file = root.join("modules/macro-maker/config.json");
    let mut changed: Value = serde_json::from_slice(&fs::read(&config_file).unwrap()).unwrap();
    changed["repeaterStartSuspended"] = json!(false);
    fs::write(&config_file, serde_json::to_vec(&changed).unwrap()).unwrap();
    session.tick().unwrap();
    assert!(!first.closed.load(Ordering::Acquire));
    // Owned delayed key-ups and repeater callbacks are revoked before replacement.
    bank.request_macro_config_reload();
    bank.request_macro_config_reload();
    session.tick().unwrap();
    assert!(first.closed.load(Ordering::Acquire));
    let second = recorder.latest();
    assert!(!Arc::ptr_eq(&first, &second));
    recorder.time.store(100, Ordering::Release);
    session.tick().unwrap();
    assert!(
        recorder.take().is_empty(),
        "Old hold/repeater timers survived reload"
    );
    second.event("q", true);
    session.tick().unwrap();
    recorder.time.store(101, Ordering::Release);
    session.tick().unwrap();
    assert_eq!(
        recorder.take(),
        vec![json!({"time":101,"key":"1","gesture":"down"})]
    );
    session.execute("macro").unwrap();
    assert!(second.closed.load(Ordering::Acquire));
    recorder.time.store(200, Ordering::Release);
    session.tick().unwrap();
    assert!(recorder.take().is_empty());
    session.execute("macro").unwrap();
    assert!(!recorder.latest().closed.load(Ordering::Acquire));
    packet(&mut session, "S_RETURN_TO_LOBBY", 1, json!({}));
    assert!(recorder.latest().closed.load(Ordering::Acquire));
    fs::remove_file(root.join("modules/macro-maker/macros/Hero-1.json")).unwrap();
    packet(
        &mut session,
        "S_LOGIN",
        14,
        json!({"gameId":112,"templateId":10101,"name":"Hero","alive":true}),
    );
    recorder.latest().event("q", true);
    session.tick().unwrap();
    recorder.time.store(201, Ordering::Release);
    session.tick().unwrap();
    assert_eq!(
        recorder.take(),
        vec![json!({"time":201,"key":"2","gesture":"down"})]
    );
    packet(&mut session, "S_RETURN_TO_LOBBY", 1, json!({}));
    fs::remove_file(root.join("modules/macro-maker/macros/Hero.json")).unwrap();
    packet(
        &mut session,
        "S_LOGIN",
        14,
        json!({"gameId":113,"templateId":10101,"name":"Hero","alive":true}),
    );
    recorder.latest().event("q", true);
    session.tick().unwrap();
    recorder.time.store(202, Ordering::Release);
    session.tick().unwrap();
    assert_eq!(
        recorder.take(),
        vec![json!({"time":202,"key":"3","gesture":"down"})]
    );
    assert!(
        session.runtime_errors().is_empty(),
        "{:?}",
        session.runtime_errors()
    );
    assert!(session.connection().dispatch.hook_errors.is_empty());
    drop(session);
    assert!(recorder
        .clients
        .lock()
        .unwrap()
        .iter()
        .all(|client| client.closed.load(Ordering::Acquire)));
}

#[test]
fn macro_windows_toggle_works_during_text_focus_once_per_press_and_stops_held_repeaters() {
    let temporary = tempfile::tempdir().unwrap();
    let root = temporary.path();
    let recorder = Arc::new(support::InputRecorder::default());
    let Some(mut session) = session_input(
        root,
        "macro-maker",
        recorder.time.clone(),
        Some(recorder.clone()),
    ) else { return; };
    fs::write(root.join("modules/macro-maker/macros/Warrior.json"),serde_json::to_vec(&json!({
        "enabled":true,"toggleRepeaterKey":"down",
        "hotkeys":{"q":{"enabled":true,"repeater":true,"onPress":{"action":"keyTap","key":"1"}}},"skills":{}
    })).unwrap()).unwrap();
    {
        let dispatch = &mut session.connection().dispatch;
        let event = toolbox_native::packet::event(
            dispatch,
            "S_LOGIN",
            14,
            &json!({"gameId":111,"templateId":10101,"name":"Hero","alive":true}),
        )
        .unwrap();
        let raw = dispatch
            .write_packet_bytes("S_LOGIN", Some(14), &event)
            .unwrap();
        dispatch.handle(raw, true, false).unwrap();
    }
    session.tick().unwrap();
    let input = recorder.latest();
    assert_eq!(
        input
            .global_control
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .key
            .code,
        40
    );
    // Windows detects the control even if chat/another foreground window
    // makes the ordinary game-focus guard false. Holding it is only one toggle.
    input.event("enter", true);
    input.event("enter", false);
    input.focused.store(false, Ordering::Release);
    input.event("down", true);
    session.tick().unwrap();
    input.event("down", true);
    session.tick().unwrap();
    input.event("down", false);
    session.tick().unwrap();
    input.event("q", true);
    session.tick().unwrap();
    assert!(
        recorder.take().is_empty(),
        "Ordinary macros must not play outside the game"
    );
    input.event("q", false);
    session.tick().unwrap();
    input.focused.store(true, Ordering::Release);
    input.event("escape", true);
    input.event("escape", false);
    input.event("q", true);
    session.tick().unwrap();
    assert!(
        recorder.take().iter().any(|e| e["key"] == "q"),
        "Global toggle did not enable the repeater"
    );
    // Turn off while q is still physically held. It must stop immediately,
    // including when the toggle itself begins Windows key autorepeat.
    input.event("down", true);
    session.tick().unwrap();
    input.event("down", true);
    session.tick().unwrap();
    recorder.time.store(5, Ordering::Release);
    session.tick().unwrap();
    assert!(
        !recorder.take().iter().any(|e| e["key"] == "q"),
        "A held repeater survived toggle-off"
    );
    input.event("down", false);
    input.event("q", false);
    session.tick().unwrap();
    input.event("q", true);
    session.tick().unwrap();
    recorder.time.store(6, Ordering::Release);
    session.tick().unwrap();
    let ordinary = recorder.take();
    assert!(
        ordinary.iter().any(|e| e["key"] == "1"),
        "Toggle-off changed normal hotkey actions"
    );
    assert!(!ordinary.iter().any(|e| e["key"] == "q"));
    input.event("q", false);
    session.tick().unwrap();
    // Check both control directions from text focus, not just enabling.
    for expected in [true, false] {
        input.focused.store(false, Ordering::Release);
        input.event("down", true);
        session.tick().unwrap();
        input.event("down", false);
        session.tick().unwrap();
        input.focused.store(true, Ordering::Release);
        input.event("q", true);
        session.tick().unwrap();
        let repeats = recorder.take().iter().any(|e| e["key"] == "q");
        assert_eq!(
            repeats, expected,
            "Control state was lost across text/game focus"
        );
        input.event("q", false);
        session.tick().unwrap();
    }
}
#[test]
fn macro_actions_match_original_source_without_any_os_input() {
    let Some(reference) =
        toolbox_native::test_env::docs_json("native-macro-reference.json")
    else {
        return;
    };
    assert_eq!(reference["runtime"]["electron"], "16.0.2");
    let temporary = tempfile::tempdir().unwrap();
    let recorder = Arc::new(support::InputRecorder::default());
    let Some(mut session) = session_input(
        temporary.path(),
        "macro-maker",
        recorder.time.clone(),
        Some(recorder.clone()),
    ) else { return; };
    for (index, case) in reference["cases"].as_array().unwrap().iter().enumerate() {
        let forwarded = match case["kind"].as_str().unwrap() {
            "packet" => session
                .connection()
                .dispatch
                .handle(
                    decode_hex(case["input"].as_str().unwrap()),
                    case["name"].as_str().unwrap().starts_with("S_"),
                    case["fake"].as_bool().unwrap(),
                )
                .unwrap()
                .map(|packet| json!(hex(&packet)))
                .unwrap_or(Value::Null),
            "advance" => {
                recorder
                    .time
                    .store(case["time"].as_u64().unwrap(), Ordering::Release);
                Value::Null
            }
            "hotkey" => {
                recorder.latest().event(case["key"].as_str().unwrap(), true);
                Value::Null
            }
            kind => panic!("Unknown macro fixture operation {kind}"),
        };
        session.tick().unwrap();
        let sent: Vec<_> = session
            .connection()
            .dispatch
            .emitted_packets
            .drain(..)
            .map(|packet| json!({"incoming":!packet.outgoing,"hex":hex(&packet.data)}))
            .collect();
        assert!(
            session.runtime_errors().is_empty(),
            "Macro case {index}: {:?}",
            session.runtime_errors()
        );
        assert!(
            session.connection().dispatch.hook_errors.is_empty(),
            "Macro hooks at {index}: {:?}",
            session.connection().dispatch.hook_errors
        );
        assert_eq!(forwarded, case["forwarded"], "Macro forwarding at {index}");
        assert_eq!(json!(sent), case["sent"], "Macro messages at {index}");
        assert_eq!(
            json!(recorder.take()),
            case["inputEvents"],
            "Macro input at {index}: {case}"
        );
    }
    assert_eq!(reference["cases"].as_array().unwrap().last().unwrap()["errors"].as_array().unwrap().len(),1,"Known source delayed callback after disable; native cancels it instead of dereferencing a dead helper");
    drop(session);
    assert!(recorder
        .clients
        .lock()
        .unwrap()
        .iter()
        .all(|client| client.closed.load(Ordering::Acquire)));
}

#[test]
fn berserker_slot_one_repeat_uses_independent_delivery_and_skill_37_cancels_it() {
    let temporary = tempfile::tempdir().unwrap();
    let recorder = Arc::new(support::InputRecorder::default());
    recorder.independent_repeats.store(true, Ordering::Release);
    let Some(mut session) = session_input(
        temporary.path(),
        "macro-maker",
        recorder.time.clone(),
        Some(recorder.clone()),
    ) else { return; };
    let definition = json!({"enabled":true,"toggleRepeaterKey":"down","hotkeys":{},"skills":{
        "36":{"enabled":true,"onCast":[{"action":"keyRepeat","key":"1","duration":500,"interval":1,"delay":1,"stopOnNextCast":true}]},
        "37":{"enabled":true,"onCast":[{"action":"keyRepeat","key":"f12","duration":500,"interval":1,"delay":1,"stopOnNextCast":true}]}
    }});
    fs::write(
        temporary
            .path()
            .join("modules/macro-maker/macros/Berserker.json"),
        serde_json::to_vec(&definition).unwrap(),
    )
    .unwrap();
    packet(
        &mut session,
        "S_LOGIN",
        14,
        json!({"gameId":111,"templateId":10102,"name":"Hero","alive":true}),
    );
    packet(
        &mut session,
        "S_ACTION_STAGE",
        9,
        json!({"gameId":111,"skill":{"id":360100},"stage":0,"speed":2.6111112}),
    );
    recorder.time.store(1, Ordering::Release);
    session.tick().unwrap();
    let input = recorder.latest();
    {
        let repeats = input.repeats.lock().unwrap();
        assert_eq!(repeats.len(), 1);
        assert_eq!(repeats[0].binding.name, "1");
        assert_eq!(repeats[0].duration, std::time::Duration::from_millis(500));
        assert_eq!(repeats[0].interval, std::time::Duration::from_millis(1));
        let (expected, last) = repeats[0].stop_on_cast.as_ref().unwrap();
        assert_eq!((*expected, last.load(Ordering::Acquire)), (36, 36));
    }
    packet(
        &mut session,
        "S_ACTION_STAGE",
        9,
        json!({"gameId":111,"skill":{"id":370100},"stage":0,"speed":2.6111112}),
    );
    recorder.time.store(2, Ordering::Release);
    session.tick().unwrap();
    {
        let repeats = input.repeats.lock().unwrap();
        assert_eq!(repeats.len(), 2);
        assert_eq!(
            repeats[0]
                .stop_on_cast
                .as_ref()
                .unwrap()
                .1
                .load(Ordering::Acquire),
            37
        );
        assert_eq!(repeats[1].binding.name, "f12");
    }
    assert!(session.runtime_errors().is_empty());
    drop(session);
    assert!(input.closed.load(Ordering::Acquire));
}
#[test]
fn berserker_rampage_stop_on_release_spams_only_while_held_during_unleash() {
    let temporary = tempfile::tempdir().unwrap();
    let recorder = Arc::new(support::InputRecorder::default());
    recorder.independent_repeats.store(true, Ordering::Release);
    let Some(mut session) = session_input(
        temporary.path(),
        "macro-maker",
        recorder.time.clone(),
        Some(recorder.clone()),
    ) else { return; };
    let definition = json!({
        "enabled": true,
        "toggleRepeaterKey": "down",
        "hotkeys": {},
        "skills": {
            "3": { "enabled": true, "key": "1", "repeater": false, "onCast": [] },
            "36": {
                "enabled": true,
                "key": "1",
                "repeater": false,
                "onPress": [
                    {
                        "action": "keyRepeat",
                        "key": "1",
                        "duration": 20000,
                        "interval": 1,
                        "fixedDelay": true,
                        "enableIfAbnormality": 401705,
                        "stopOnRelease": true
                    }
                ],
                "onCast": []
            }
        }
    });
    fs::write(
        temporary
            .path()
            .join("modules/macro-maker/macros/Berserker.json"),
        serde_json::to_vec(&definition).unwrap(),
    )
    .unwrap();
    packet(
        &mut session,
        "S_LOGIN",
        14,
        json!({"gameId": 111, "templateId": 10102, "name": "Hero", "alive": true}),
    );
    let input = recorder.latest();
    // Outside Unleash, holding 1 (Thunderstrike) must not start a repeat job.
    input.event("1", true);
    session.tick().unwrap();
    assert!(input.repeats.lock().unwrap().is_empty());
    input.event("1", false);
    session.tick().unwrap();

    // Activate Unleash (401705): pressing 1 starts repeating immediately; OS autorepeat is ignored.
    packet(
        &mut session,
        "S_ABNORMALITY_BEGIN",
        4,
        json!({"target": 111, "source": 111, "id": 401705, "duration": 18000, "stacks": 1}),
    );
    input.event("1", true);
    session.tick().unwrap();
    input.event("1", true);
    session.tick().unwrap();
    {
        let repeats = input.repeats.lock().unwrap();
        assert_eq!(repeats.len(), 1);
        assert_eq!(repeats[0].binding.name, "1");
        assert_eq!(repeats[0].interval, std::time::Duration::from_millis(1));
        assert!(repeats[0].keep_alive.as_ref().unwrap()());
    }
    // Releasing 1 stops the repeat immediately.
    input.event("1", false);
    assert!(!input.repeats.lock().unwrap()[0].keep_alive.as_ref().unwrap()());
    session.tick().unwrap();

    // Pressing 1 again resumes; losing focus or Unleash ending stops it even while held.
    input.event("1", true);
    session.tick().unwrap();
    {
        let repeats = input.repeats.lock().unwrap();
        assert_eq!(repeats.len(), 2);
        assert!(repeats[1].keep_alive.as_ref().unwrap()());
        input.focused.store(false, Ordering::Release);
        assert!(!repeats[1].keep_alive.as_ref().unwrap()());
        input.focused.store(true, Ordering::Release);
        assert!(repeats[1].keep_alive.as_ref().unwrap()());
    }
    packet(
        &mut session,
        "S_ABNORMALITY_END",
        1,
        json!({"target": 111, "id": 401705}),
    );
    assert!(!input.repeats.lock().unwrap()[1].keep_alive.as_ref().unwrap()());
    input.event("1", false);
    assert!(session.runtime_errors().is_empty());
    drop(session);
    assert!(input.closed.load(Ordering::Acquire));
}
#[test]
fn physical_repeater_uses_independent_worker_and_stops_on_release_or_toggle() {
    let temporary = tempfile::tempdir().unwrap();
    let recorder = Arc::new(support::InputRecorder::default());
    recorder.independent_repeats.store(true, Ordering::Release);
    let Some(mut session) = session_input(
        temporary.path(),
        "macro-maker",
        recorder.time.clone(),
        Some(recorder.clone()),
    ) else { return; };
    let definition = json!({
        "enabled": true,
        "toggleRepeaterKey": "down",
        "hotkeys": {},
        "skills": {
            "34": { "enabled": true, "key": "v", "repeater": true }
        }
    });
    fs::write(
        temporary
            .path()
            .join("modules/macro-maker/macros/Berserker.json"),
        serde_json::to_vec(&definition).unwrap(),
    )
    .unwrap();
    packet(
        &mut session,
        "S_LOGIN",
        14,
        json!({"gameId": 111, "templateId": 10102, "name": "Hero", "alive": true}),
    );
    let input = recorder.latest();
    // Repeater starts suspended; pressing v does not start an independent repeat job.
    input.event("v", true);
    session.tick().unwrap();
    assert!(input.repeats.lock().unwrap().is_empty());
    input.event("v", false);
    session.tick().unwrap();

    // Toggle repeater ON via down arrow.
    input.event("down", true);
    input.event("down", false);
    session.tick().unwrap();

    // Holding v starts one independent 1ms repeat job; OS autorepeat does not duplicate it.
    input.event("v", true);
    session.tick().unwrap();
    input.event("v", true);
    session.tick().unwrap();
    {
        let repeats = input.repeats.lock().unwrap();
        assert_eq!(repeats.len(), 1);
        assert_eq!(repeats[0].binding.name, "v");
        assert_eq!(repeats[0].interval, std::time::Duration::from_millis(1));
        assert!(repeats[0].keep_alive.as_ref().unwrap()());
    }
    // Releasing v stops it immediately.
    input.event("v", false);
    assert!(!input.repeats.lock().unwrap()[0].keep_alive.as_ref().unwrap()());
    session.tick().unwrap();

    // Toggling repeater OFF while holding v stops it immediately too.
    input.event("v", true);
    session.tick().unwrap();
    assert_eq!(input.repeats.lock().unwrap().len(), 2);
    assert!(input.repeats.lock().unwrap()[1].keep_alive.as_ref().unwrap()());
    input.event("down", true);
    input.event("down", false);
    session.tick().unwrap();
    assert!(!input.repeats.lock().unwrap()[1].keep_alive.as_ref().unwrap()());
    input.event("v", false);
    assert!(session.runtime_errors().is_empty());
    drop(session);
    assert!(input.closed.load(Ordering::Acquire));
}
mod dynamic_day {
    use super::*;
    use std::time::Duration;

    #[derive(Debug, PartialEq)]
    enum Output {
        Aero(bool, f32, String),
        Chat(String),
        JoinedChannel,
    }

    struct Fixture {
        session: ModSession,
        time: Arc<AtomicU64>,
        directory: tempfile::TempDir,
        bank: Option<Arc<toolbox_native::settings::Bank>>,
    }

    impl Fixture {
        fn new(interval: u64, blend: Value) -> Option<Self> {
            Self::with_desktop_settings(interval, blend, false)
        }
        fn with_desktop_settings(interval: u64, blend: Value, desktop: bool) -> Option<Self> {
            let directory = tempfile::tempdir().unwrap();
            let settings = directory.path().join("modules/dynamic-day");
            fs::create_dir_all(&settings).unwrap();
            let mut initial = json!({"version": 3, "data": {
                "timeType": "static", "staticTime": "day", "updateTryDelay": interval,
                "delayAtSpawn": 3000, "transitionTime": blend,
            }});
            if !desktop {
                initial["data"]["enabled"] = json!(true);
            }
            fs::write(settings.join("settings.json"), initial.to_string()).unwrap();
            let time = Arc::new(AtomicU64::new(0));
            let bank = desktop.then(|| toolbox_native::settings::Bank::new(directory.path()));
            let session = session_input_settings(directory.path(), "dynamic-day", time.clone(), None, bank.clone())?;
            assert!(session
                .active_modules()
                .iter()
                .any(|id| id == "dynamic-day"));
            Some(Self {
                session,
                time,
                directory,
                bank,
            })
        }

        fn desktop_update(&self, value: Value) {
            self.bank.as_ref().unwrap().update_dynamic_day(value.as_object().unwrap().clone()).unwrap();
        }

        fn packet(&mut self, name: &str, version: u32, data: Value, fake: bool) {
            let dispatch = &mut self.session.connection().dispatch;
            let fields = toolbox_native::packet::event(dispatch, name, version, &data).unwrap();
            let raw = dispatch
                .write_packet_bytes(name, Some(version), &fields)
                .unwrap();
            let forwarded = dispatch
                .handle(raw.clone(), name.starts_with("S_"), fake)
                .unwrap();
            assert_eq!(forwarded, (name != "C_CHAT").then_some(raw), "{name}");
            self.session.tick().unwrap();
        }

        fn login(&mut self) {
            self.packet(
                "S_LOGIN",
                14,
                json!({"gameId":111,"templateId":10101,"name":"Hero","alive":true}),
                false,
            );
            assert!(self.take().is_empty());
        }

        fn spawn(&mut self) {
            self.packet("S_SPAWN_ME", 3, json!({}), false);
            // The command module joins its chat channel on the first spawn.
            assert!(self
                .take()
                .iter()
                .all(|packet| *packet == Output::JoinedChannel));
        }

        fn topo(&mut self, quick: bool) {
            self.packet("S_LOAD_TOPO", 3, json!({"quick":quick}), false);
            assert!(self.take().is_empty());
        }

        fn finish_topo(&mut self) {
            self.packet("C_LOAD_TOPO_FIN", 1, json!({}), false);
            assert!(self.take().is_empty());
        }

        fn server_aero(&mut self, enabled: bool, blend: f32, aero: &str) {
            self.packet(
                "S_AERO",
                1,
                json!({"enabled":enabled,"blendTime":blend,"aeroSet":aero}),
                false,
            );
            assert!(self.take().is_empty());
        }

        fn command(&mut self, message: &str) -> Vec<Output> {
            self.packet("C_CHAT", 1, json!({"channel":18,"message":message}), false);
            self.take()
        }

        fn advance(&mut self, now: u64) {
            self.time.store(now, Ordering::Release);
            self.session.tick().unwrap();
        }

        fn take(&mut self) -> Vec<Output> {
            assert!(
                self.session.runtime_errors().is_empty(),
                "{:?}",
                self.session.runtime_errors()
            );
            let dispatch = &mut self.session.connection().dispatch;
            assert!(
                dispatch.hook_errors.is_empty(),
                "{:?}",
                dispatch.hook_errors
            );
            std::mem::take(&mut dispatch.emitted_packets)
                .into_iter()
                .map(|packet| {
                    assert!(!packet.outgoing && packet.fake);
                    match dispatch.name_for_opcode(packet.opcode).unwrap() {
                        "S_AERO" => {
                            let fields = dispatch
                                .parse_packet("S_AERO", Some(1), &packet.data)
                                .unwrap();
                            let (
                                FieldValue::Bool(enabled),
                                FieldValue::Float(blend),
                                FieldValue::String(aero),
                            ) = (&fields["enabled"], &fields["blendTime"], &fields["aeroSet"])
                            else {
                                panic!("Unexpected aero fields {fields:?}");
                            };
                            Output::Aero(*enabled, *blend, aero.clone())
                        }
                        "S_PRIVATE_CHAT" => {
                            let fields = dispatch
                                .parse_packet("S_PRIVATE_CHAT", Some(1), &packet.data)
                                .unwrap();
                            let FieldValue::String(message) = &fields["message"] else {
                                panic!("Unexpected chat fields {fields:?}");
                            };
                            Output::Chat(message.clone())
                        }
                        "S_JOIN_PRIVATE_CHANNEL" => Output::JoinedChannel,
                        name => panic!("Unexpected packet {name}"),
                    }
                })
                .collect()
        }

        fn take_enable(&mut self, expected_blend: f32) -> String {
            let outputs = self.take();
            let [Output::Aero(true, blend, aero)] = outputs.as_slice() else {
                panic!("Expected one aero enable, got {outputs:?}");
            };
            assert_eq!(*blend, expected_blend);
            assert!(!aero.is_empty());
            aero.clone()
        }
    }

    #[test]
    fn day_commands_and_desktop_share_the_same_switch() {
        let Some(mut game) = Fixture::with_desktop_settings(1800000, json!(5), true) else { return; };
        for (cmd, value) in [("dn on", true), ("dn off", false)] {
            assert!(game.session.execute(cmd).unwrap());
            game.session.tick().unwrap();
            let saved = game.bank.as_ref().unwrap().get("dynamic-day").unwrap().data();
            assert_eq!(saved["enabled"], value);
            assert_eq!(saved["staticTime"], "day");
        }
    }

    #[test]
    fn desktop_config_updates_and_default_off_apply_on_next_tick() {
        let Some(mut game) = Fixture::with_desktop_settings(1_800_000, json!(5), true) else { return; };
        game.login();
        game.desktop_update(json!({"timeType":"static","staticTime":"night"}));
        game.advance(1);
        assert!(game.take().is_empty(), "no appearance updates before spawn");
        game.spawn();
        game.advance(3001);
        assert!(game.take().is_empty(), "fresh Dynamic Day must be off");
        game.desktop_update(json!({"enabled":true}));
        game.advance(3002);
        let initial = game.take_enable(5.0);
        game.desktop_update(json!({"staticTime":"morning","transitionTime":0.5}));
        game.advance(3003);
        let changed = game.take();
        let [Output::Aero(false, 0.5, old), Output::Aero(true, 0.5, next)] = changed.as_slice()
        else { panic!("Expected a live look change: {changed:?}") };
        assert_eq!(*old, initial);
        assert_ne!(old, next);
        game.desktop_update(json!({"enabled":false}));
        game.advance(3004);
        assert_eq!(game.take(), [Output::Aero(false, 0.5, next.clone())]);
        assert_eq!(game.session.module_settings("dynamic-day").unwrap()["staticTime"], "morning");
        game.advance(4000);
        assert!(game.take().is_empty());
        game.desktop_update(json!({"enabled":true}));
        game.advance(4001);
        assert_eq!(game.take_enable(0.5), *next);
        let persisted = toolbox_native::settings::Bank::new(game.directory.path());
        assert_eq!(persisted.get("dynamic-day").unwrap().data()["enabled"], true);
        game.desktop_update(json!({"enabled":false}));
        let persisted = toolbox_native::settings::Bank::new(game.directory.path());
        assert_eq!(persisted.get("dynamic-day").unwrap().data()["enabled"], false);
    }

    #[test]
    fn random_button_rolls_once_and_leaves_fixed_preferences_unchanged() {
        let Some(mut game) = Fixture::with_desktop_settings(1000, json!(5), true) else { return; };
        assert!(game.bank.as_ref().unwrap().request_dynamic_day_roll().is_err());
        game.desktop_update(json!({"enabled":true,"timeType":"static","staticTime":"day"}));
        game.spawn();
        game.advance(3000);
        let initial_static = game.take_enable(5.0);
        let mut current = initial_static.clone();
        for tick in [3001, 3002] {
            game.bank.as_ref().unwrap().request_dynamic_day_roll().unwrap();
            game.advance(tick);
            let outputs = game.take();
            let [Output::Aero(false, _, previous), Output::Aero(true, _, next)] = outputs.as_slice()
            else { panic!("Expected exactly one new look: {outputs:?}") };
            assert_eq!(*previous, current);
            assert_ne!(previous, next);
            current = next.clone();
        }
        game.advance(36_000_000);
        assert!(game.take().is_empty(), "Fixed must not automatically reroll");
        let bank = toolbox_native::settings::Bank::new(game.directory.path());
        let saved = bank.get("dynamic-day").unwrap().data();
        assert_eq!(saved["timeType"], "static");
        assert_eq!(saved["staticTime"], "day");
        assert!(game.bank.as_ref().unwrap().dynamic_day_random_active());
        assert!(!bank.dynamic_day_random_active(), "a new Toolbox session restores saved mode");
        game.desktop_update(json!({"timeType":"static"}));
        assert!(!game.bank.as_ref().unwrap().dynamic_day_random_active());
        game.advance(36_000_001);
        assert_eq!(game.take(), [Output::Aero(false, 5.0, current), Output::Aero(true, 5.0, initial_static)]);
    }
    #[test]
    fn first_spawn_sends_only_aero_and_same_map_spawns_leave_it_active() {
        let Some(mut game) = Fixture::new(1_800_000, json!(5)) else { return; };
        game.login();
        game.spawn();
        game.advance(2999);
        assert!(game.take().is_empty());
        game.advance(3000);
        game.take_enable(5.0);

        game.spawn();
        game.advance(6000);
        assert!(game.take().is_empty());
        game.topo(true);
        game.spawn();
        game.advance(9000);
        assert!(game.take().is_empty());
    }

    #[test]
    fn full_load_waits_for_both_spawn_and_topology_finish_in_either_order() {
        for spawn_first in [true, false] {
            let Some(mut game) = Fixture::new(1000, json!(5)) else { return; };
            game.login();
            game.topo(false);
            if spawn_first {
                game.spawn();
                game.topo(true);
            } else {
                game.finish_topo();
            }
            game.advance(4000);
            assert!(game.take().is_empty(), "spawn_first = {spawn_first}");
            if spawn_first {
                game.finish_topo();
            } else {
                game.spawn();
            }
            game.advance(6999);
            assert!(game.take().is_empty());
            game.advance(7000);
            let aero = game.take_enable(5.0);

            game.topo(false);
            game.spawn();
            game.finish_topo();
            game.advance(10000);
            assert_eq!(game.take_enable(1.0), aero);
        }
    }

    #[test]
    fn rapid_spawns_debounce_and_topology_or_lobby_cancels_pending_work() {
        let Some(mut game) = Fixture::new(1_800_000, json!(5)) else { return; };
        game.login();
        game.spawn();
        game.advance(1000);
        game.spawn();
        game.advance(3000);
        assert!(game.take().is_empty());
        game.advance(4000);
        game.take_enable(5.0);

        game.spawn();
        game.topo(false);
        game.advance(8000);
        assert!(game.take().is_empty());
        game.spawn();
        game.topo(false);
        game.finish_topo();
        game.advance(12000);
        assert!(game.take().is_empty());

        game.spawn();
        game.topo(false);
        game.spawn();
        game.packet("S_RETURN_TO_LOBBY", 1, json!({}), false);
        game.finish_topo();
        game.advance(16000);
        assert!(game.take().is_empty());
    }

    #[test]
    fn relog_replaces_timers_and_lobby_or_exit_cancels_both() {
        for (leave, version) in [("S_RETURN_TO_LOBBY", 1), ("S_EXIT", 3)] {
            let Some(mut game) = Fixture::new(1000, json!(5)) else { return; };
            game.login();
            game.spawn();
            game.advance(20);
            game.login();
            game.advance(980);
            // The first interval would be due in 20 ms if it survived the relog.
            assert_eq!(game.session.wait_duration(), Duration::from_millis(40));
            game.advance(1020);
            game.take_enable(5.0);
            // The old spawn timer would now be the next deadline after the interval.
            game.advance(2020);
            game.advance(2950);
            assert_eq!(game.session.wait_duration(), Duration::from_millis(70));
            game.spawn();
            game.packet(leave, version, json!({}), false);
            game.advance(3000);
            assert_eq!(game.session.wait_duration(), Duration::from_millis(100));
            game.advance(5920);
            assert_eq!(game.session.wait_duration(), Duration::from_millis(100));
            game.advance(6000);
            assert!(game.take().is_empty());
        }
    }

    #[test]
    fn real_server_aeros_hold_off_spawns_and_intervals_until_clear_settles() {
        let Some(mut game) = Fixture::new(1000, json!(5)) else { return; };
        game.login();
        game.spawn();
        game.advance(3000);
        let day = game.take_enable(5.0);

        game.topo(false);
        game.finish_topo();
        game.spawn();
        game.server_aero(true, 1.0, "first-server-aero");
        game.server_aero(true, 1.0, "second-server-aero");
        game.advance(4000);
        game.server_aero(false, 1.0, "first-server-aero");
        game.advance(5950);
        assert_eq!(game.session.wait_duration(), Duration::from_millis(100));
        game.advance(7000);
        assert!(game.take().is_empty());

        game.server_aero(false, 2.25, "");
        game.advance(8000);
        game.advance(9499);
        assert!(game.take().is_empty());
        game.advance(9500);
        assert_eq!(game.take_enable(1.0), day);

        game.server_aero(false, 0.0, "");
        game.advance(9600);
        game.server_aero(true, 1.0, "third-server-aero");
        game.advance(10000);
        assert!(game.take().is_empty());
        game.server_aero(false, 0.0, "");
        game.packet(
            "S_AERO",
            1,
            json!({"enabled":true,"blendTime":0,"aeroSet":"fake-aero"}),
            true,
        );
        game.advance(10499);
        assert!(game.take().is_empty());
        game.advance(10500);
        assert_eq!(game.take_enable(1.0), day);

        game.server_aero(false, 1.0, &day);
        game.advance(11500);
        assert!(game.take().is_empty());
        game.advance(11749);
        assert!(game.take().is_empty());
        game.advance(11750);
        assert_eq!(game.take_enable(1.0), day);
        game.server_aero(false, 2.0, "");
        game.topo(false);
        game.advance(14000);
        assert!(game.take().is_empty());
    }

    #[test]
    fn named_server_aeros_restore_only_when_dynamic_day_is_inactive() {
        let Some(mut game) = Fixture::new(1_800_000, json!(5)) else { return; };
        game.login();
        game.spawn();
        game.server_aero(true, 1.0, "intro");
        game.advance(3000);
        assert!(game.take().is_empty());
        game.server_aero(false, 1.0, "intro");
        game.advance(4249);
        assert!(game.take().is_empty());
        game.advance(4250);
        let day = game.take_enable(5.0);

        game.server_aero(true, 1.0, "boss");
        game.server_aero(false, 1.0, "boss");
        game.advance(5499);
        assert_eq!(game.session.wait_duration(), Duration::from_millis(100));
        game.advance(5500);
        assert!(game.take().is_empty());

        game.topo(false);
        game.finish_topo();
        game.spawn();
        game.server_aero(true, 1.0, "intro");
        game.advance(8500);
        assert!(game.take().is_empty());
        game.server_aero(false, 1.0, "intro");
        game.advance(9749);
        assert!(game.take().is_empty());
        game.advance(9750);
        assert_eq!(game.take_enable(1.0), day);
    }

    #[test]
    fn day_and_roll_switch_in_order_and_roll_avoids_the_current_choice() {
        let Some(mut game) = Fixture::new(1_800_000, json!(5)) else { return; };
        game.spawn();
        game.advance(3000);
        let day = game.take_enable(5.0);
        let output = game.command("DN DAY night");
        let [Output::Aero(false, 5.0, previous), Output::Aero(true, 5.0, night)] =
            output.as_slice()
        else {
            panic!("Unexpected day switch {output:?}");
        };
        assert_eq!(previous, &day);
        assert_ne!(night, &day);
        let mut active = night.clone();
        for _ in 0..8 {
            let output = game.command("dN rOlL");
            let [Output::Chat(message), Output::Aero(false, 5.0, previous), Output::Aero(true, 5.0, next)] =
                output.as_slice()
            else {
                panic!("Unexpected roll {output:?}");
            };
            assert_eq!(message, "[DD] Applying different aero based on day time");
            assert_eq!(previous, &active);
            assert_ne!(next, &active);
            active = next.clone();
        }
        game.topo(false);
        assert_eq!(
            game.command("dn roll"),
            [Output::Chat(
                "[DD] Applying different aero based on day time".into()
            )],
        );
        game.spawn();
        game.finish_topo();
        game.advance(6000);
        assert_ne!(game.take_enable(1.0), active);
    }

    #[test]
    fn invalid_transition_times_never_reach_the_wire() {
        for (value, expected) in [
            (json!(-1), 5.0),
            (json!("NaN"), 5.0),
            (json!("Infinity"), 5.0),
            (json!("invalid"), 5.0),
            (Value::Null, 5.0),
            (json!(100), 60.0),
            (json!(0), 0.0),
        ] {
            let Some(mut game) = Fixture::new(1_800_000, value) else { return; };
            game.spawn();
            game.advance(3000);
            game.take_enable(expected);
        }
    }

    #[test]
    fn commands_keep_their_chat_messages_and_settings_behavior() {
        let Some(mut game) = Fixture::new(1_800_000, json!(5)) else { return; };
        game.spawn();
        game.advance(3000);
        game.take_enable(5.0);
        let path = game
            .directory
            .path()
            .join("modules/dynamic-day/settings.json");
        let original = fs::read(&path).unwrap();
        let mut expected = game.session.module_settings("dynamic-day").unwrap();
        for (command, message, setting) in [
            ("dn", " Invalid command!", None),
            ("dn unknown", " Invalid command!", None),
            ("dn type", "[DD] Invalid time type parameter!", None),
            ("dn type STATIC", "[DD] Invalid time type parameter!", None),
            ("dn day bogus", "[DD] Invalid day type parameter!", None),
            ("dn day", "[DD] Invalid day type parameter!", None),
            (
                "DN TYPE local",
                "[DD] Time type changed to \"local\"",
                Some(("timeType", json!("local"))),
            ),
            (
                "dn day night",
                "[DD] You can't manually change current status - time type is not static",
                None,
            ),
            (
                "dn type server",
                "[DD] Time type changed to \"server\"",
                Some(("timeType", json!("server"))),
            ),
            (
                "dn type static",
                "[DD] Time type changed to \"static\"",
                Some(("timeType", json!("static"))),
            ),
            (
                "dn WeAtHeR",
                "[DD] Apply weather: true",
                Some(("useWeather", json!(true))),
            ),
            (
                "dn weather",
                "[DD] Apply weather: false",
                Some(("useWeather", json!(false))),
            ),
        ] {
            assert_eq!(
                game.command(command),
                [Output::Chat(message.into())],
                "{command}"
            );
            if let Some((key, value)) = setting {
                expected[key] = value;
            }
            assert_eq!(
                game.session.module_settings("dynamic-day").unwrap(),
                expected
            );
            assert_eq!(fs::read(&path).unwrap(), original);
        }
        let packets = game.command("dn DAY morning-weather");
        assert!(matches!(
            packets.as_slice(),
            [Output::Aero(false, 5.0, _), Output::Aero(true, 5.0, _)]
        ));
        expected["staticTime"] = json!("morning-weather");
        assert_eq!(
            game.session.module_settings("dynamic-day").unwrap(),
            expected
        );
        assert_eq!(fs::read(&path).unwrap(), original);
    }
}

#[test]
fn compact_ports_match_original_electron_packet_bytes_and_command_effects() {
    let Some(reference) =
        toolbox_native::test_env::docs_json("native-mod-batch-reference.json")
    else {
        return;
    };
    assert_eq!(reference["runtime"]["electron"], "16.0.2");
    for (id, cases) in reference["fixtures"].as_object().unwrap() {
        if id == "cards" {
            // The historical Electron fixture also records the retired changer.
            continue;
        }
        if id == "dynamic-day" {
            // The historical fixture records the removed NPC spawnScript 105 and despawn.
            continue;
        }
        if id == "ping" {
            // Part of Ping Remover now, with its own tests.
            continue;
        }
        let temp = tempfile::tempdir().unwrap();
        let time = Arc::new(AtomicU64::new(0));
        let Some(mut session) = session(temp.path(), id, time.clone()) else { return; };
        for (index, case) in cases.as_array().unwrap().iter().enumerate() {
            let forwarded = if case["kind"] == "packet" {
                let incoming = case["name"].as_str().unwrap().starts_with("S_");
                session
                    .connection()
                    .dispatch
                    .handle(
                        decode_hex(case["input"].as_str().unwrap()),
                        incoming,
                        case["fake"].as_bool().unwrap_or(false),
                    )
                    .unwrap()
                    .map(|packet| hex(&packet))
                    .map(Value::String)
                    .unwrap_or(Value::Null)
            } else {
                time.store(case["time"].as_u64().unwrap(), Ordering::Release);
                Value::Null
            };
            session.tick().unwrap();
            if id == "fps-utils" {
                assert_eq!(
                    json!(session.logs()),
                    case["console"],
                    "FPS console at {index}"
                );
                assert_eq!(
                    normalize(session.module_settings(id).unwrap()),
                    normalize(case["settings"].clone()),
                    "FPS settings at {index}"
                );
            }
            assert!(
                session.runtime_errors().is_empty(),
                "{id} case {index}: {:?}",
                session.runtime_errors()
            );
            let sent: Vec<_> = session
                .connection()
                .dispatch
                .emitted_packets
                .drain(..)
                .map(|packet| json!({"incoming":!packet.outgoing,"hex":hex(&packet.data)}))
                .collect();
            assert_eq!(
                forwarded, case["forwarded"],
                "{id} case {index} forward: {}",
                case["name"]
            );
            assert_eq!(
                json!(sent),
                case["sent"],
                "{id} case {index} sent: {}",
                case["name"]
            );
            assert!(
                session.connection().dispatch.hook_errors.is_empty(),
                "{id} case {index}: {:?}",
                session.connection().dispatch.hook_errors
            );
            if id == "afker" && case["saved"].as_u64().unwrap() > 0 {
                let saved: Value = serde_json::from_slice(
                    &fs::read(temp.path().join("modules/afker/config.json")).unwrap(),
                )
                .unwrap();
                assert_eq!(saved["data"], case["settings"]);
            }
        }
    }
}

#[test]
fn chat_commands_execute_synchronously_and_unload_reload_drop_old_callbacks() {
    let temp = tempfile::tempdir().unwrap();
    let time = Arc::new(AtomicU64::new(0));
    let Some(mut session) = session(temp.path(), "auto-cutscene", time.clone()) else { return; };
    assert_eq!(session.active_modules(), ["auto-cutscene"]);
    // A registered command unloads its own module through the shared handle;
    // the next dispatch sees no stale command or packet hook.
    assert!(session.execute("toolbox unload auto-cutscene").unwrap());
    assert!(session.active_modules().is_empty());
    assert!(!session.execute("skip").unwrap());
    assert!(session.execute("toolbox load auto-cutscene").unwrap());
    assert!(session.execute("skip").unwrap());
    let dispatch = &mut session.connection().dispatch;
    let packet = dispatch
        .write_packet_bytes(
            "S_PLAY_MOVIE",
            Some(1),
            &BTreeMap::from([("movie".into(), FieldValue::Int32(99))]),
        )
        .unwrap();
    assert!(dispatch
        .handle(packet.clone(), true, false)
        .unwrap()
        .is_some());
    assert!(session.execute("toolbox reload auto-cutscene").unwrap());
    assert!(session
        .connection()
        .dispatch
        .handle(packet.clone(), true, false)
        .unwrap()
        .is_some());
    assert!(session.execute("toolbox unload auto-cutscene 1").unwrap());
    assert!(session.execute("toolbox load auto-cutscene 1").unwrap());
    // A full reload keeps the saved off state until the user toggles again.
    assert!(session.connection().dispatch.handle(packet.clone(), true, false).unwrap().is_some());
    assert!(!toolbox_native::frontend::saved_features::read(&temp.path().join("modules"))["auto-cutscene"].effective(true));
    assert!(session.execute("skip").unwrap());
    assert!(toolbox_native::frontend::saved_features::read(&temp.path().join("modules"))["auto-cutscene"].effective(true));
    assert!(session
        .connection()
        .dispatch
        .handle(packet, true, false)
        .unwrap()
        .is_none());
}

#[test]
fn auto_wine_matches_original_class_refresh_lifecycle_and_mystic_boss_traces() {
    fn packet(session: &mut ModSession, name: &str, version: u32, data: Value, fake: bool) {
        let dispatch = &mut session.connection().dispatch;
        let event = toolbox_native::packet::event(dispatch,name,version,&data).unwrap();
        let raw = dispatch.write_packet_bytes(name,Some(version),&event).unwrap();
        dispatch.handle(raw,name.starts_with('S'),fake).unwrap();
    }
    let Some(reference) = toolbox_native::test_env::docs_json("auto-wine-reference-aad3854/parity.json") else { return; };
    let classes = ["warrior","berserker","glaiver","lancer","archer","slayer","fighter","sorcerer","soulless","engineer","assassin","elementalist","priest","unknown"];
    for scenario in reference["scenarios"].as_array().unwrap() {
        let temp = tempfile::tempdir().unwrap();
        let time = Arc::new(AtomicU64::new(0));
        let Some(mut session) = session(temp.path(),"auto-wine",time.clone()) else { return; };
        session.connection().dispatch.emitted_packets.clear();
        for (index,step) in scenario["steps"].as_array().unwrap().iter().enumerate() {
            let class_id = ||12000 + classes.iter().position(|class|Some(*class)==step["class"].as_str()).unwrap();
            match step["kind"].as_str().unwrap() {
                "tick" => { time.store(step["time"].as_u64().unwrap(),Ordering::Release); }
                "login" => packet(&mut session,"S_LOGIN",14,json!({"gameId":111,"templateId":class_id(),"name":"Hero","alive":true,"status":0}),false),
                "spawn" => packet(&mut session,"S_SPAWN_ME",3,json!({"alive":true,"loc":{"x":10,"y":20,"z":30},"w":0}),false),
                "inventory" => packet(&mut session,"S_ITEMLIST",4,json!({"gameId":111,"container":step["container"],"pocket":step["pocket"],"numPockets":2,"size":40,"first":true,"more":false,"lastInBatch":true,"items":step["items"]}),false),
                "combat" => packet(&mut session,"S_USER_STATUS",3,json!({"gameId":111,"status":if step["value"]==true {1} else {0}}),false),
                "life" => packet(&mut session,"S_CREATURE_LIFE",3,json!({"gameId":111,"alive":step["value"]}),false),
                "mount" => packet(&mut session,"S_MOUNT_VEHICLE",2,json!({"gameId":111,"id":123,"skill":456}),false),
                "dismount" => packet(&mut session,"S_UNMOUNT_VEHICLE",2,json!({"gameId":111}),false),
                "loading" => packet(&mut session,"S_LOAD_TOPO",3,json!({"zone":13}),false),
                "buff" => {
                    let name=step["name"].as_str().unwrap();
                    packet(&mut session,name,match name {"S_ABNORMALITY_BEGIN"=>4,"S_ABNORMALITY_REFRESH"=>2,_=>1},json!({"target":step["target"],"id":step["id"],"duration":step["duration"],"stacks":1}),false);
                }
                "cooldown" => packet(&mut session,"S_START_COOLTIME_ITEM",1,json!({"item":step["item"],"cooldown":step["seconds"]}),false),
                "packet" => {
                    let name=step["name"].as_str().unwrap();
                    let version=match name {"C_PLAYER_LOCATION"=>5,"S_START_COOLTIME_ITEM"=>1,"S_SPAWN_NPC"=>11,"S_NPC_STATUS"=>2,_=>3};
                    packet(&mut session,name,version,step["fields"].clone(),step["fake"].as_bool().unwrap_or(false));
                }
                "template" => packet(&mut session,"TTB_S_CHANGE_HERO",1,json!({"gameId":111,"templateId":class_id()}),false),
                "exit" => packet(&mut session,"S_RETURN_TO_LOBBY",1,json!({}),false),
                "command" => { assert!(session.execute(step["line"].as_str().unwrap()).unwrap()); }
                "unload" => { assert!(session.execute("toolbox unload auto-wine").unwrap());assert!(!session.execute("wine").unwrap()); }
                "reload" => { assert!(session.execute("toolbox load auto-wine").unwrap()); }
                kind => panic!("Unknown fixture step: {kind}"),
            }
            session.tick().unwrap();
            assert!(session.runtime_errors().is_empty(),"{} #{index}: {:?}",scenario["name"],session.runtime_errors());
            assert_eq!(session.module_settings("auto-wine").unwrap()["enabled"],step["enabled"]);
            let dispatch = &mut session.connection().dispatch;
            assert!(dispatch.hook_errors.is_empty(),"{} #{index}: {:?}",scenario["name"],dispatch.hook_errors);
            let wine_code=dispatch.opcode_for_name("C_USE_ITEM").unwrap();
            let chat_code=dispatch.opcode_for_name("S_PRIVATE_CHAT").unwrap();
            let emitted:Vec<_>=dispatch.emitted_packets.drain(..).collect();
            let actual:Vec<_>=emitted.iter().filter(|p|p.outgoing && u16::from_le_bytes([p.data[2],p.data[3]])==wine_code).map(|p|hex(&p.data)).collect();
            let expected:Vec<_>=step["expected"].as_array().unwrap().iter().map(|p| {
                assert_eq!(p["time"],json!(time.load(Ordering::Acquire)));
                let event=toolbox_native::packet::event(dispatch,"C_USE_ITEM",3,&p["data"]).unwrap();
                hex(&dispatch.write_packet_bytes("C_USE_ITEM",Some(3),&event).unwrap())
            }).collect();
            assert_eq!(actual,expected,"{} #{index}: {}",scenario["name"],step["kind"]);
            for message in step["messages"].as_array().unwrap() {
                let text=message.as_str().unwrap();
                assert!(emitted.iter().any(|p| {
                    if p.outgoing || u16::from_le_bytes([p.data[2],p.data[3]])!=chat_code {return false;}
                    let data=dispatch.parse_packet("S_PRIVATE_CHAT",Some(1),&p.data).unwrap();
                    matches!(data.get("message"),Some(FieldValue::String(message)) if message.contains(text))
                }),"{} #{index}: missing command feedback {text}",scenario["name"]);
            }
        }
    }
}

/// A game with True Everful Nostrum in it. The character is level 65, in the open
/// world, with the EU nostrum on the premium item bar.
struct NostrumGame {
    session: ModSession,
    bank: Arc<toolbox_native::settings::Bank>,
    time: Arc<AtomicU64>,
    folder: tempfile::TempDir,
}
/// The premium item bar slot one use names: set, slot, type and item.
type Used = [i64; 4];
const EU_NOSTRUM: i64 = 152898;
const EU_SLOT: Used = [533, 3, 1, EU_NOSTRUM];
/// This one has no required level in the test game, and noctenium needs level 20.
const NA_NOSTRUM: i64 = 184659;
const NOCTENIUM: i64 = 100451;
const NOTHING: [Used; 0] = [];
impl NostrumGame {
    fn start() -> Option<Self> {
        let folder = tempfile::tempdir().unwrap();
        let bank = toolbox_native::settings::Bank::new(folder.path());
        let time = Arc::new(AtomicU64::new(0));
        let mut session =
            session_input_settings(folder.path(), "true-everful-nostrum", time.clone(), None, Some(bank.clone()))?;
        session.connection().dispatch.set_sysmsg_map(BTreeMap::from([
            ("SMT_ITEM_USED".into(), 123),
            ("SMT_OTHER".into(), 124),
            ("SMT_CANT_USE_ITEM_COOLTIME".into(), 125),
        ]));
        Some(Self { session, bank, time, folder })
    }
    fn open() -> Option<Self> {
        let mut game = Self::start()?;
        game.login(65);
        game.bar(&[EU_SLOT]);
        Some(game)
    }
    fn packet(&mut self, name: &str, version: u32, value: Value) -> bool {
        let passed = packet(&mut self.session, name, version, value);
        let errors = &self.session.connection().dispatch.hook_errors;
        assert!(errors.is_empty(), "{errors:?}");
        assert!(self.session.runtime_errors().is_empty(), "{:?}", self.session.runtime_errors());
        passed
    }
    fn login(&mut self, level: u32) {
        self.packet("S_LOGIN", 14, json!({"gameId":111,"templateId":10101,"name":"Hero","level":level,"alive":true}));
        self.go(1);
    }
    fn go(&mut self, zone: u32) {
        self.packet("S_LOAD_TOPO", 3, json!({"zone":zone}));
        self.packet("S_SPAWN_ME", 3, json!({"gameId":111,"alive":true}));
    }
    fn bar(&mut self, items: &[Used]) {
        let sets: Vec<_> = items
            .iter()
            .map(|[set, slot, kind, id]| json!({"id":set,"inventory":[{"slot":slot,"unk1":1,"type":kind,"id":id,"amount":-1}]}))
            .collect();
        self.packet("S_PREMIUM_SLOT_DATALIST", 2, json!({"sets":sets}));
    }
    fn buff(&mut self, id: u32, left: u64) {
        self.packet("S_ABNORMALITY_BEGIN", 4, json!({"target":111,"id":id,"duration":left,"stacks":1}));
    }
    fn end(&mut self, id: u32) {
        self.packet("S_ABNORMALITY_END", 1, json!({"target":111,"id":id}));
    }
    fn alive(&mut self, alive: bool) {
        self.packet("S_CREATURE_LIFE", 3, json!({"gameId":111,"alive":alive}));
    }
    fn set(&self, key: &str, value: Value) {
        // The same call the settings page and the My Mods switch make while Toolbox runs.
        self.bank.get("true-everful-nostrum").unwrap().change(key, value, true).unwrap();
    }
    fn saved(&self) -> Value {
        let file = self.folder.path().join("modules/true-everful-nostrum/config.json");
        serde_json::from_slice(&fs::read(file).unwrap()).unwrap()
    }
    /// Lets this much time pass. Returns everything the mod sent to the server.
    fn wait(&mut self, time: u64) -> Vec<Used> {
        self.session.connection().dispatch.emitted_packets.clear();
        for _ in 0..time / 50 {
            self.time.fetch_add(50, Ordering::AcqRel);
            self.session.tick().unwrap();
        }
        assert!(self.session.runtime_errors().is_empty(), "{:?}", self.session.runtime_errors());
        let d = &mut self.session.connection().dispatch;
        std::mem::take(&mut d.emitted_packets)
            .into_iter()
            .filter(|packet| packet.outgoing)
            .map(|packet| {
                assert_eq!(d.name_for_opcode(packet.opcode), Some("C_USE_PREMIUM_SLOT"));
                let fields = d.parse_packet("C_USE_PREMIUM_SLOT", Some(1), &packet.data).unwrap();
                ["set", "slot", "type", "id"]
                    .map(|name| toolbox_native::game_model::value(&fields[name]).as_i64().unwrap())
            })
            .collect()
    }
    /// Whether a system message of the game still shows.
    fn shows(&mut self, message: &str) -> bool {
        self.packet("S_SYSTEM_MESSAGE", 1, json!({"message":message}))
    }
    /// Runs a chat command and returns what it answers.
    fn command(&mut self, line: &str) -> Vec<String> {
        self.session.connection().dispatch.emitted_packets.clear();
        assert!(self.session.execute(line).unwrap(), "{line}");
        let d = &mut self.session.connection().dispatch;
        std::mem::take(&mut d.emitted_packets)
            .into_iter()
            .map(|packet| {
                assert_eq!(d.name_for_opcode(packet.opcode), Some("S_PRIVATE_CHAT"));
                let fields = d.parse_packet("S_PRIVATE_CHAT", Some(1), &packet.data).unwrap();
                toolbox_native::game_model::value(&fields["message"]).as_str().unwrap().to_owned()
            })
            .collect()
    }
}

#[test]
fn nostrum_and_noctenium_are_used_when_a_minute_or_less_is_left() {
    let Some(mut game) = NostrumGame::open() else { return; };
    assert_eq!(game.wait(950), NOTHING, "It waits a second after entering the game");
    assert_eq!(game.wait(50), [EU_SLOT]);
    assert_eq!(game.wait(3_000), [EU_SLOT; 3], "It tries again until the buff is there");
    for buff in [4020, 4021, 4024, 4025, 4030, 4031, 4032, 4033, 4040, 4041, 4042, 4043, 4044, 4045, 6090, 6091, 6092] {
        game.buff(buff, 63_000);
        assert_eq!(game.wait(2_000), NOTHING, "{buff}");
        assert_eq!(game.wait(1_000), [EU_SLOT], "{buff}: exactly a minute is left");
        game.end(buff);
        assert_eq!(game.wait(1_000), [EU_SLOT], "{buff}");
    }
    // Noctenium has its own buff, and stronger ones of any length stop it.
    let noctenium = [533, 4, 1, NOCTENIUM];
    game.bar(&[EU_SLOT, noctenium]);
    assert_eq!(game.wait(1_000), [EU_SLOT, noctenium]);
    game.buff(4030, 600_000);
    assert_eq!(game.wait(1_000), [noctenium]);
    game.buff(5010009, 62_000);
    assert_eq!(game.wait(1_000), NOTHING);
    assert_eq!(game.wait(1_000), [noctenium]);
    for stronger in [920, 921, 922] {
        game.buff(stronger, 1_500);
        assert_eq!(game.wait(1_000), NOTHING, "{stronger}");
        assert_eq!(game.wait(1_000), [noctenium], "{stronger}");
    }
    game.packet("S_PREMIUM_SLOT_OFF", 1, json!({}));
    game.end(4030);
    assert_eq!(game.wait(5_000), NOTHING, "Elite status ran out");
}

#[test]
fn nostrum_follows_the_premium_bar_and_the_required_level() {
    let Some(mut game) = NostrumGame::start() else { return; };
    game.login(19);
    game.bar(&[EU_SLOT, [533, 4, 1, NOCTENIUM]]);
    assert_eq!(game.wait(3_000), NOTHING, "Both need level 20");
    game.packet("S_USER_LEVELUP", 2, json!({"gameId":111,"level":20}));
    assert_eq!(game.wait(1_000), [EU_SLOT, [533, 4, 1, NOCTENIUM]]);
    // The nostrum seen last is the one that is used, in one list or over several.
    game.bar(&[[1, 1, 1, EU_NOSTRUM], [2, 2, 1, NA_NOSTRUM]]);
    assert_eq!(game.wait(1_000), [[2, 2, 1, NA_NOSTRUM], [533, 4, 1, NOCTENIUM]]);
    game.bar(&[[3, 3, 1, EU_NOSTRUM]]);
    assert_eq!(game.wait(1_000), [[3, 3, 1, EU_NOSTRUM], [533, 4, 1, NOCTENIUM]]);
    // A list without them does not take them away, and neither do these.
    game.bar(&[[4, 4, 1, 6552], [5, 5, 3, NA_NOSTRUM], [6, 6, 1, 201005]]);
    assert_eq!(game.wait(1_000), [[3, 3, 1, EU_NOSTRUM], [533, 4, 1, NOCTENIUM]]);
    // Another character starts with an empty bar.
    game.packet("S_RETURN_TO_LOBBY", 1, json!({}));
    assert_eq!(game.wait(3_000), NOTHING);
    game.login(1);
    assert_eq!(game.wait(3_000), NOTHING);
    game.bar(&[[2, 2, 1, NA_NOSTRUM]]);
    assert_eq!(game.wait(1_000), [[2, 2, 1, NA_NOSTRUM]], "This one has no required level");
}

#[test]
fn nostrum_uses_the_chosen_multi_nostrum() {
    let Some(mut game) = NostrumGame::open() else { return; };
    let power = [533, 7, 1, 89067];
    let crit = [533, 8, 1, 207546];
    let choose = |game: &NostrumGame, value: &str| game.set("multi_nostrum", json!(value));
    // The order on the bar does not matter, and Multi-Nostrum goes before the others.
    for bar in [[power, crit, EU_SLOT], [EU_SLOT, crit, power]] {
        game.bar(&bar);
        for (value, expected) in [("power", power), ("crit", crit), ("power", power)] {
            choose(&game, value);
            game.session.tick().unwrap();
            assert_eq!(game.wait(1_000), [expected], "{value}");
        }
    }
    // A new choice waits for the buff that is there.
    game.buff(4042, 62_000);
    choose(&game, "crit");
    game.session.tick().unwrap();
    assert_eq!(game.wait(1_000), NOTHING);
    assert_eq!(game.wait(1_000), [crit]);
    for (code, item) in [(123, 89067), (125, 89067), (123, 207546), (125, 207546)] {
        assert!(!game.shows(&format!("@{code}\u{b}ItemName\u{b}@item:{item}")));
    }
    // Without the chosen one, the other is used, whatever is saved.
    for only in [power, crit] {
        game.packet("S_PREMIUM_SLOT_OFF", 1, json!({}));
        game.bar(&[only]);
        for value in ["power", "crit", "something else"] {
            choose(&game, value);
            game.session.tick().unwrap();
            assert_eq!(game.wait(1_000), [only], "{value}");
        }
    }
}

const CRIT: Used = [533, 8, 1, 207546];
const CANEPHORA: Used = [533, 9, 1, 150534];

/// Multi-Nostrum and the potion on the bar, with the switch on.
fn canephora_game() -> Option<NostrumGame> {
    let mut game = NostrumGame::open()?;
    game.bar(&[EU_SLOT, CRIT, CANEPHORA]);
    game.set("canephora", json!(true));
    game.session.tick().unwrap();
    Some(game)
}

#[test]
fn canephora_follows_a_multi_nostrum_that_worked() {
    let Some(mut game) = canephora_game() else { return; };
    let used = |code: u32| format!("@{code}\u{b}ItemName\u{b}@item:150534");
    assert_eq!(game.wait(1_000), [CRIT]);
    // The server answers after 150 ms. The potion comes 350 ms after the nostrum, once.
    assert_eq!(game.wait(150), NOTHING);
    game.buff(4042, 1_800_000);
    assert_eq!(game.wait(150), NOTHING);
    assert_eq!(game.wait(50), [CANEPHORA]);
    game.buff(4955, 1_800_000);
    assert!(!game.shows(&used(123)) && !game.shows(&used(125)));
    assert_eq!(game.wait(60_000), NOTHING);
    // It comes with the next nostrum again, even while the old potion still works a little.
    game.buff(4042, 60_000);
    game.buff(4955, 62_000);
    assert_eq!(game.wait(1_000), [CRIT]);
    game.buff(4042, 1_800_000);
    assert_eq!(game.wait(350), [CANEPHORA]);
    game.buff(4955, 1_800_000);
    assert_eq!(game.wait(60_000), NOTHING);
    // Nothing is taken for a potion that ends by itself.
    game.end(4955);
    assert_eq!(game.wait(10_000), NOTHING);
    // With the switch off the nostrum comes alone, and the message is the player's own.
    game.set("canephora", json!(false));
    game.session.tick().unwrap();
    game.end(4042);
    assert_eq!(game.wait(1_000), [CRIT]);
    game.buff(4042, 1_800_000);
    assert_eq!(game.wait(10_000), NOTHING);
    assert!(game.shows(&used(123)));
}

#[test]
fn canephora_is_tried_three_times_and_only_when_it_can_be_used() {
    // Refused each time.
    let Some(mut game) = canephora_game() else { return; };
    assert_eq!(game.wait(1_000), [CRIT]);
    game.buff(4042, 1_800_000);
    assert_eq!(game.wait(60_000), [CANEPHORA; 3]);
    // The nostrum itself is refused: no potion until that works.
    game.end(4042);
    assert_eq!(game.wait(5_000), [CRIT; 5]);
    game.buff(4042, 1_800_000);
    assert_eq!(game.wait(400), [CANEPHORA]);
    game.buff(4955, 1_800_000);
    // On a mount or dead right after the nostrum: it waits, and still comes.
    for dead in [false, true] {
        game.end(4042);
        game.end(4955);
        assert_eq!(game.wait(1_000).last(), Some(&CRIT));
        game.buff(4042, 1_800_000);
        if dead {
            game.alive(false);
        } else {
            game.packet("S_MOUNT_VEHICLE", 2, json!({"gameId":111,"id":123,"skill":456}));
        }
        assert_eq!(game.wait(60_000), NOTHING, "{dead}");
        if dead {
            game.alive(true);
        } else {
            game.packet("S_UNMOUNT_VEHICLE", 2, json!({"gameId":111}));
        }
        assert_eq!(game.wait(400), [CANEPHORA], "{dead}");
        game.buff(4955, 1_800_000);
        assert_eq!(game.wait(5_000), NOTHING, "{dead}");
    }
    // Switched off, or back in the lobby, before it came.
    for lobby in [false, true] {
        game.end(4042);
        game.end(4955);
        assert_eq!(game.wait(1_000), [CRIT]);
        if lobby {
            game.packet("S_RETURN_TO_LOBBY", 1, json!({}));
            game.login(65);
        } else {
            game.set("canephora", json!(false));
        }
        game.buff(4042, 1_800_000);
        assert_eq!(game.wait(10_000), NOTHING, "{lobby}");
        game.set("canephora", json!(true));
        game.session.tick().unwrap();
    }
}

#[test]
fn canephora_needs_a_multi_nostrum_a_place_on_the_bar_and_the_level() {
    // Everful Nostrum has no Bravery to replace.
    for (level, bar, first) in [
        (65, vec![EU_SLOT, CANEPHORA], EU_SLOT),
        (65, vec![EU_SLOT, CRIT], CRIT),
        (59, vec![CRIT, CANEPHORA], CRIT),
    ] {
        let Some(mut game) = NostrumGame::start() else { return; };
        game.login(level);
        game.bar(&bar);
        game.set("canephora", json!(true));
        game.session.tick().unwrap();
        assert_eq!(game.wait(1_000), [first]);
        game.buff(4042, 1_800_000);
        assert_eq!(game.wait(20_000), NOTHING, "{level} {bar:?}");
    }
}

#[test]
fn nostrum_does_nothing_for_players_without_one_on_the_premium_bar() {
    let Some(mut game) = NostrumGame::start() else { return; };
    let used = |item: i64| format!("@123\u{b}ItemName\u{b}@item:{item}");
    game.login(65);
    for bar in [&[][..], &[[533, 7, 1, 6553], [533, 1, 3, EU_NOSTRUM], [533, 2, 1, 201005]]] {
        if !bar.is_empty() {
            game.bar(bar);
        }
        for zone in [1, 13, 90, 152] {
            game.go(zone);
            for (key, value) in [("civil_unrest", true), ("dungeon_only", true), ("dungeon_only", false), ("civil_unrest", false)] {
                game.set(key, json!(value));
                assert_eq!(game.wait(5_000), NOTHING, "Zone {zone}");
            }
            game.alive(false);
            game.alive(true);
            assert_eq!(game.wait(5_000), NOTHING, "Zone {zone}");
            for message in [used(6553), used(6552), "@124".into(), "@1".into(), "Hello".into()] {
                assert!(game.shows(&message), "{message:?}");
            }
        }
    }
    assert_eq!(game.session.logs(), Vec::<String>::new());
}

#[test]
fn nostrum_waits_wherever_it_must_not_be_used() {
    let Some(mut game) = NostrumGame::open() else { return; };
    let one = [EU_SLOT];
    assert_eq!(game.wait(1_000), one);
    game.alive(false);
    assert_eq!(game.wait(3_000), NOTHING, "Dead");
    game.alive(true);
    assert_eq!(game.wait(950), NOTHING, "A new wait starts after a revive");
    assert_eq!(game.wait(50), one);
    game.packet("S_MOUNT_VEHICLE", 2, json!({"gameId":111,"id":123,"skill":456}));
    assert_eq!(game.wait(3_000), NOTHING, "On a mount");
    game.packet("S_UNMOUNT_VEHICLE", 2, json!({"gameId":111}));
    assert_eq!(game.wait(1_000), one);
    for end in ["S_ACCEPT_CONTRACT", "S_REJECT_CONTRACT", "S_CANCEL_CONTRACT"] {
        game.packet("S_REQUEST_CONTRACT", 1, json!({"senderId":111,"type":3,"id":7}));
        assert_eq!(game.wait(3_000), NOTHING, "Trading");
        game.packet(end, 1, json!({"senderId":111,"type":3,"id":7}));
        assert_eq!(game.wait(1_000), one, "{end}");
    }
    game.packet("S_LOAD_TOPO", 3, json!({"zone":13}));
    assert_eq!(game.wait(3_000), NOTHING, "Loading");
    game.packet("S_SPAWN_ME", 3, json!({"gameId":111,"alive":true}));
    assert_eq!(game.wait(1_000), one, "Dungeon");
    game.set("civil_unrest", json!(true));
    game.go(90);
    assert_eq!(game.wait(5_000), NOTHING, "Never in a battleground");
    game.go(152);
    assert_eq!(game.wait(1_000), one, "Civil Unrest, switched on");
    game.set("civil_unrest", json!(false));
    assert_eq!(game.wait(5_000), NOTHING, "Civil Unrest, as it comes");
    game.set("dungeon_only", json!(true));
    game.set("civil_unrest", json!(true));
    for (zone, expected) in [(1, 0), (13, 1), (90, 0), (152, 0)] {
        game.go(zone);
        assert_eq!(game.wait(1_000).len(), expected, "Only in dungeons, zone {zone}");
    }
    game.set("dungeon_only", json!(false));
    game.go(1);
    assert_eq!(game.wait(1_000), one);
}

#[test]
fn nostrum_keeps_phoenix_always_and_revive_protection_when_asked() {
    let Some(mut game) = NostrumGame::open() else { return; };
    let noctenium = [533, 4, 1, NOCTENIUM];
    game.bar(&[noctenium]);
    for keep in [false, true] {
        game.set("keep_resurrection_invincibility", json!(keep));
        game.buff(6007, 60_000);
        assert_eq!(game.wait(1_000), [noctenium], "Phoenix, {keep}");
        game.end(6007);
        assert_eq!(game.wait(1_000), [EU_SLOT, noctenium], "{keep}");
        game.buff(1134, 1_500);
        let first = if keep { vec![noctenium] } else { vec![EU_SLOT, noctenium] };
        assert_eq!(game.wait(1_000), first, "Revive protection, {keep}");
        assert_eq!(game.wait(1_000), [EU_SLOT, noctenium], "It is over, {keep}");
    }
}

#[test]
fn nostrum_hides_only_the_messages_about_its_own_items() {
    let Some(mut game) = NostrumGame::open() else { return; };
    let about = |code: u32, item: i64| format!("@{code}\u{b}ItemName\u{b}@item:{item}");
    for item in [EU_NOSTRUM, NA_NOSTRUM, NOCTENIUM] {
        assert!(!game.shows(&about(123, item)), "Used {item}");
        assert!(!game.shows(&about(125, item)), "Not ready {item}");
        assert!(game.shows(&about(124, item)), "Something else about {item}");
    }
    for other in [about(123, 6552), about(125, 6552), about(123, 201005), "@123".into(), "@999".into(), "Hello".into()] {
        assert!(game.shows(&other), "{other:?}");
    }
    // The page's switch works on the next message, both ways.
    game.set("hide_message", json!(false));
    assert!(game.shows(&about(123, EU_NOSTRUM)) && game.shows(&about(125, NOCTENIUM)));
    game.set("hide_message", json!(true));
    assert!(!game.shows(&about(123, EU_NOSTRUM)) && !game.shows(&about(125, NOCTENIUM)));
}

#[test]
fn nostrum_page_changes_and_chat_commands_reach_the_running_game() {
    let Some(mut game) = NostrumGame::open() else { return; };
    let one = [EU_SLOT];
    assert_eq!(game.wait(1_000), one);
    // A change on the page starts a new wait with the new time.
    assert_eq!(game.wait(500), NOTHING);
    game.set("interval", json!(2_500));
    game.session.tick().unwrap();
    assert_eq!(game.wait(2_450), NOTHING);
    assert_eq!(game.wait(50), one);
    assert_eq!(game.wait(5_000), [EU_SLOT; 2]);
    game.set("interval", json!(500));
    game.session.tick().unwrap();
    assert_eq!(game.wait(5_000), [EU_SLOT; 10]);
    // The switch in My Mods.
    game.set("enabled", json!(false));
    assert_eq!(game.wait(5_000), NOTHING);
    game.set("enabled", json!(true));
    game.session.tick().unwrap();
    assert_eq!(game.wait(500), one);
    // Chat turns it off and on without a new wait, and saves that.
    game.set("interval", json!(1_000));
    game.session.tick().unwrap();
    assert_eq!(game.wait(600), NOTHING);
    assert_eq!(game.command("ten off"), ["[TEN] disabled"]);
    assert_eq!(game.saved()["data"]["enabled"], false);
    assert_eq!(game.wait(2_000), NOTHING);
    assert_eq!(game.command("ten ON"), ["[TEN] enabled"]);
    assert_eq!(game.wait(350), NOTHING);
    assert_eq!(game.wait(50), one);
    assert_eq!(game.saved()["version"].as_f64(), Some(3.));
    assert_eq!(
        game.saved()["data"],
        json!({"enabled":true,"multi_nostrum":"crit","canephora":false,"hide_duration":true,"hide_message":true,
            "keep_resurrection_invincibility":false,"dungeon_only":false,"civil_unrest":false,"interval":1000})
    );
    // Anything else opens the settings page, and changes nothing.
    assert_eq!(game.bank.take_window_request(), None);
    for line in ["ten", "ten settings"] {
        assert_eq!(game.command(line), Vec::<String>::new());
        assert_eq!(game.bank.take_window_request().as_deref(), Some("true-everful-nostrum"));
    }
    assert!(game.bank.get("true-everful-nostrum").unwrap().enabled("enabled"));
}

#[test]
fn nostrum_keeps_working_after_a_reload_and_stops_when_unloaded() {
    let Some(mut game) = NostrumGame::open() else { return; };
    assert_eq!(game.wait(1_000), [EU_SLOT]);
    assert!(game.session.execute("toolbox reload true-everful-nostrum").unwrap());
    assert_eq!(game.wait(2_000), [EU_SLOT; 2], "The game sends its bar only once");
    assert!(game.session.execute("toolbox unload true-everful-nostrum").unwrap());
    assert_eq!(game.wait(5_000), NOTHING);
    assert!(!game.session.execute("ten on").unwrap());
    assert!(game.shows(&format!("@123\u{b}ItemName\u{b}@item:{EU_NOSTRUM}")));
    assert!(game.session.execute("toolbox load true-everful-nostrum").unwrap());
    game.go(1);
    game.alive(false);
    game.alive(true);
    game.bar(&[EU_SLOT]);
    assert_eq!(game.wait(1_000), [EU_SLOT]);
}

#[test]
fn guide_preserves_saved_switch_through_login_relog_and_unload(){
    fn packet(session:&mut ModSession,name:&str,version:u32,value:Value){let dispatch=&mut session.connection().dispatch;let fields=toolbox_native::packet::event(dispatch,name,version,&value).unwrap();let raw=dispatch.write_packet_bytes(name,Some(version),&fields).unwrap();let forwarded=dispatch.handle(raw.clone(),name.starts_with('S'),false).unwrap();if name=="S_ACTION_STAGE"{assert_eq!(forwarded,Some(raw),"Guide must pass combat packets unchanged");}session.tick().unwrap();}
    let temp=tempfile::tempdir().unwrap();let time=Arc::new(AtomicU64::new(0));
    let bank = toolbox_native::settings::Bank::new(temp.path());
    let Some(mut session)=session_input_settings(temp.path(),"tera-guide",time.clone(),None,Some(bank.clone())) else { return; };
    assert_eq!(session.module_settings("tera-guide").unwrap()["enabled"],true,"Guide must use the saved switch");
    session.execute("guide").unwrap();assert_eq!(session.module_settings("tera-guide").unwrap()["enabled"],false);
    assert!(!toolbox_native::frontend::saved_features::read(&temp.path().join("modules"))["tera-guide"].effective(true));
    packet(&mut session,"S_LOGIN",14,json!({"gameId":111,"templateId":10101,"name":"Hero","alive":true}));
    assert_eq!(session.module_settings("tera-guide").unwrap()["enabled"],false,"Login must preserve a pre-login toggle");
    packet(&mut session,"S_LOAD_TOPO",3,json!({"zone":2105}));
    packet(&mut session,"S_SPAWN_ME",3,json!({"alive":true,"loc":{"x":0,"y":0,"z":0},"w":0}));
    packet(&mut session,"S_SPAWN_NPC",11,json!({"gameId":222,"huntingZoneId":2105,"templateId":1000,"aggressive":true,"relation":12,"visible":true,"loc":{"x":10,"y":20,"z":30},"w":0}));
    let action=json!({"gameId":222,"stage":0,"skill":{"id":106,"npc":true,"type":1},"loc":{"x":10,"y":20,"z":30},"w":0});
    session.connection().dispatch.emitted_packets.clear();packet(&mut session,"S_ACTION_STAGE",9,action.clone());assert!(session.connection().dispatch.emitted_packets.is_empty(),"Guide must stay quiet while off");
    session.execute("guide").unwrap();session.connection().dispatch.emitted_packets.clear();packet(&mut session,"S_ACTION_STAGE",9,action);
    assert!(!session.connection().dispatch.emitted_packets.is_empty(),"Session enable must activate dungeon messages");
    let switch = bank.get("tera-guide").unwrap();
    switch.change("enabled", json!(false), true).unwrap();
    session.tick().unwrap();
    assert_eq!(session.module_settings("tera-guide").unwrap()["enabled"], false);
    session.execute("guide").unwrap();
    assert!(switch.enabled("enabled"));
    session.execute("guide gui").unwrap();let dispatch=&mut session.connection().dispatch;let code=dispatch.opcode_for_name("S_ANNOUNCE_UPDATE_NOTIFICATION").unwrap();assert!(dispatch.emitted_packets.iter().any(|packet|u16::from_le_bytes([packet.data[2],packet.data[3]])==code),"Original in-game settings GUI must open");
    fn menu(session:&mut ModSession)->String{
        let dispatch=&mut session.connection().dispatch;
        let opcode=dispatch.opcode_for_name("S_ANNOUNCE_UPDATE_NOTIFICATION").unwrap();
        let raw=dispatch.emitted_packets.iter().rev().find(|p|u16::from_le_bytes([p.data[2],p.data[3]])==opcode).unwrap().data.clone();
        let fields=dispatch.parse_packet("S_ANNOUNCE_UPDATE_NOTIFICATION",Some(1),&raw).unwrap();
        match &fields["body"] { FieldValue::String(body)=>body.clone(), _=>panic!("Guide menu has no text body") }
    }
    assert!(menu(&mut session).contains("guide gui 2;"));
    packet(&mut session,"C_ADMIN",1,json!({"command":"guide gui 2;"}));
    let second=menu(&mut session);
    assert!(second.contains("&lt;2/5&gt;"),"The in-game Next link must open page two");
    assert!(second.contains("guide gui 1;"));
    assert!(second.contains("guide spawnObject 3106;guide gui"));
    packet(&mut session,"C_ADMIN",1,json!({"command":"guide spawnObject 3106;guide gui;"}));
    assert_eq!(session.module_settings("tera-guide").unwrap()["dungeons"]["3106"]["spawnObject"],false);
    assert!(menu(&mut session).contains("&lt;2/5&gt;"),"Changing a dungeon setting keeps the current page");
    packet(&mut session,"S_RETURN_TO_LOBBY",1,json!({}));assert_eq!(session.module_settings("tera-guide").unwrap()["enabled"],true);
    packet(&mut session,"S_LOGIN",14,json!({"gameId":111,"templateId":10101,"name":"Hero","alive":true}));assert_eq!(session.module_settings("tera-guide").unwrap()["enabled"],true,"Relog must keep Guide on");
    assert!(toolbox_native::frontend::saved_features::read(&temp.path().join("modules"))["tera-guide"].effective(true));
    session.execute("toolbox unload tera-guide").unwrap();assert!(!session.active_modules().contains(&"tera-guide".to_string()));assert!(!session.execute("guide").unwrap());
    assert!(session.runtime_errors().is_empty(),"{:?}",session.runtime_errors());assert!(session.connection().dispatch.hook_errors.is_empty(),"{:?}",session.connection().dispatch.hook_errors);
    assert_eq!(serde_json::from_slice::<Value>(&std::fs::read(temp.path().join("modules/tera-guide/config.json")).unwrap()).unwrap()["data"]["enabled"],true);
}

#[test]
fn guide_page_changes_reach_the_running_game() {
    use toolbox_native::guide::menu::{apply, color, Action};
    /// What the game shows when the boss attacks: (packet, its text), and how many markers.
    fn attack(session: &mut ModSession) -> (Vec<(String, Value)>, usize) {
        attack_with(session, 106)
    }
    fn attack_with(session: &mut ModSession, skill: u32) -> (Vec<(String, Value)>, usize) {
        session.connection().dispatch.emitted_packets.clear();
        packet(session, "S_ACTION_STAGE", 9, json!({"gameId":222,"stage":0,"skill":{"id":skill,"npc":true,"type":1},"loc":{"x":10,"y":20,"z":30},"w":0}));
        let dispatch = &mut session.connection().dispatch;
        let sent: Vec<_> = dispatch.emitted_packets.iter().filter(|p| !p.outgoing).map(|p| p.data.clone()).collect();
        let mut messages = vec![];
        let mut markers = 0;
        for data in sent {
            let code = u16::from_le_bytes([data[2], data[3]]);
            for (name, version) in [("S_DUNGEON_EVENT_MESSAGE", 2), ("S_CHAT", 3), ("S_PRIVATE_CHAT", 1)] {
                if dispatch.opcode_for_name(name) == Some(code) {
                    let fields = dispatch.parse_packet(name, Some(version), &data).unwrap();
                    let Some(FieldValue::String(text)) = fields.get("message") else { panic!("{name} has no text") };
                    messages.push((name.to_owned(), json!(text)));
                }
            }
            markers += ["S_SPAWN_DROPITEM", "S_SPAWN_COLLECTION", "S_SPAWN_BUILD_OBJECT"]
                .iter()
                .filter(|name| dispatch.opcode_for_name(name) == Some(code))
                .count();
        }
        (messages, markers)
    }
    let temp = tempfile::tempdir().unwrap();
    let bank = toolbox_native::settings::Bank::new(temp.path());
    let time = Arc::new(AtomicU64::new(0));
    let Some(mut session) = session_input_settings(temp.path(), "tera-guide", time.clone(), None, Some(bank.clone())) else { return; };
    packet(&mut session, "S_LOGIN", 14, json!({"gameId":111,"templateId":10101,"name":"Hero","alive":true}));
    packet(&mut session, "S_LOAD_TOPO", 3, json!({"zone":2105}));
    packet(&mut session, "S_SPAWN_ME", 3, json!({"alive":true,"loc":{"x":0,"y":0,"z":0},"w":0}));
    // The Toolbox chat channel opens a moment after entering the game.
    for now in [1, 3000, 9000] {
        time.store(now, Ordering::Relaxed);
        session.tick().unwrap();
    }
    packet(&mut session, "S_SPAWN_NPC", 11, json!({"gameId":222,"huntingZoneId":2105,"templateId":1000,"aggressive":true,"relation":12,"visible":true,"loc":{"x":10,"y":20,"z":30},"w":0}));
    let saved = bank.get("tera-guide").unwrap();
    let press = |session: &mut ModSession, action: Action| {
        saved.mutate(true, |cfg| apply(cfg, &action)).unwrap();
        session.tick().unwrap();
    };
    let names = |shown: &[(String, Value)]| shown.iter().map(|(name, _)| name.clone()).collect::<Vec<_>>();

    let (first, _) = attack(&mut session);
    assert_eq!(names(&first), ["S_DUNGEON_EVENT_MESSAGE"], "Messages start on the screen");
    assert!(first[0].1.as_str().unwrap().starts_with(color("cy")));
    press(&mut session, Action::Color("clb"));
    assert!(attack(&mut session).0[0].1.as_str().unwrap().starts_with(color("clb")));
    press(&mut session, Action::Switch("lNotice", true));
    assert_eq!(names(&attack(&mut session).0), ["S_CHAT"]);
    press(&mut session, Action::Switch("lNotice", false));
    press(&mut session, Action::Switch("gNotice", true));
    let mut both = names(&attack(&mut session).0);
    both.sort();
    assert_eq!(both, ["S_CHAT", "S_DUNGEON_EVENT_MESSAGE"]);
    press(&mut session, Action::Switch("stream", true));
    assert_eq!(names(&attack(&mut session).0), ["S_PRIVATE_CHAT"]);
    press(&mut session, Action::Switch("stream", false));
    press(&mut session, Action::Switch("gNotice", false));
    press(&mut session, Action::Dungeons("verbose", vec!["2105".into()], false));
    assert!(attack(&mut session).0.is_empty(), "This dungeon's messages are off");
    press(&mut session, Action::Dungeons("verbose", vec!["2105".into()], true));
    assert_eq!(attack(&mut session).0.len(), 1);

    // Gossamer Vault has Russian text.
    packet(&mut session, "S_LOAD_TOPO", 3, json!({"zone":3101}));
    packet(&mut session, "S_SPAWN_ME", 3, json!({"alive":true,"loc":{"x":0,"y":0,"z":0},"w":0}));
    packet(&mut session, "S_SPAWN_NPC", 11, json!({"gameId":222,"huntingZoneId":3101,"templateId":1000,"aggressive":true,"relation":12,"visible":true,"loc":{"x":10,"y":20,"z":30},"w":0}));
    let spoken = |shown: Vec<(String, Value)>| shown[0].1.as_str().unwrap().rsplit('>').next().unwrap().to_owned();
    assert_eq!(spoken(attack_with(&mut session, 112).0), "Left + Right");
    // Every change below is made in the middle of the fight.
    press(&mut session, Action::Language("ru"));
    assert_eq!(spoken(attack_with(&mut session, 112).0), "Лево + Право");
    assert!(attack_with(&mut session, 127).1 > 0, "This attack draws markers");
    for (off, on) in [
        (Action::Switch("spawnObject", false), Action::Switch("spawnObject", true)),
        (Action::Dungeons("spawnObject", vec!["3101".into()], false), Action::Dungeons("spawnObject", vec!["3101".into()], true)),
        (Action::Switch("stream", true), Action::Switch("stream", false)),
    ] {
        press(&mut session, off.clone());
        let (messages, markers) = attack_with(&mut session, 127);
        assert_eq!((messages.len(), markers), (1, 0), "{off:?}");
        press(&mut session, on.clone());
        assert!(attack_with(&mut session, 127).1 > 0, "{on:?}");
    }
    // The in-game menu shows and keeps what the page saved.
    press(&mut session, Action::Speed(7));
    session.execute("guide voice").unwrap();
    let speech = session.module_settings("tera-guide").unwrap()["speech"].clone();
    assert_eq!((speech["enabled"].as_bool(), speech["rate"].as_f64()), (Some(true), Some(7.)));
    assert!(session.runtime_errors().is_empty(), "{:?}", session.runtime_errors());
}

fn normalize(value: Value) -> Value {
    match value {
        Value::Number(number) => number
            .as_f64()
            .filter(|value| value.fract() == 0.0 && value.abs() <= 9007199254740991.0)
            .map(|value| json!(value as i64))
            .unwrap_or(Value::Number(number)),
        Value::Array(values) => Value::Array(values.into_iter().map(normalize).collect()),
        Value::Object(values) => Value::Object(
            values
                .into_iter()
                .map(|(key, value)| (key, normalize(value)))
                .collect(),
        ),
        value => value,
    }
}

#[test]
fn card_fusion_waits_for_owned_contract_matching_results_and_updated_stacks() {
    const SLOT:&str="CU_ASURA_CARD_FUSION_SLOT";
    const START:&str="CU_ASURA_CARD_FUSION_START";
    const ACK:&str="SU_ASURA_CARD_FUSION_SLOT_ACK";
    const RESULT:&str="SU_ASURA_CARD_FUSION_RESULT";
    fn outgoing(session:&mut ModSession)->Vec<(String,Value)>{
        let d=&mut session.connection().dispatch;
        let sent=std::mem::take(&mut d.emitted_packets);
        sent.into_iter().filter(|p|p.outgoing).map(|p|{
            let name=d.name_for_opcode(p.opcode).unwrap().to_string();
            let v=if name=="C_USE_ITEM"{3}else{1};
            let fields=d.parse_packet(&name,Some(v),&p.data).unwrap();
            (name,Value::Object(toolbox_native::game_model::packet(&fields)))
        }).collect()
    }
    fn one(s:&mut ModSession,name:&str)->Value{
        let sent=outgoing(s);assert_eq!(sent.len(),1,"expected {name}, got {sent:?}");
        assert_eq!(sent[0].0,name);sent[0].1.clone()
    }
    let temp=tempfile::tempdir().unwrap();
    let time=Arc::new(AtomicU64::new(0));let Some(mut s)=session(temp.path(),"card-fusion",time.clone()) else { return; };
    assert!(s.execute("fuse").unwrap());assert!(outgoing(&mut s).is_empty());
    packet(&mut s,"S_LOGIN",14,json!({"gameId":111,"name":"Hero","templateId":10101,"alive":true}));
    packet(&mut s,"S_SPAWN_ME",3,json!({"alive":true}));
    let ids=[301001u32,301002,301003,301004,341034,301005,301006];
    let stock=|s:&mut ModSession,count:u64|{
        let items:Vec<_>=ids.iter().enumerate().map(|(slot,id)|json!({"id":id,"dbid":9007199254742000u64+slot as u64,"slot":slot,"amount":if slot>=4{99}else{count}})).collect();
        packet(s,"S_ITEMLIST",4,json!({"gameId":111,"container":0,"pocket":0,"size":50,"numPockets":1,"first":true,"lastInBatch":true,"items":items}));
    };
    let cards:Vec<_>=ids.iter().map(|id|json!({"cardId":id,"cardCount":if *id==301006{19}else{20}})).collect();
    stock(&mut s,3);packet(&mut s,"S_CARD_DATA",1,json!({"gameId":111,"cards":cards}));
    outgoing(&mut s);
    s.execute("cardfusion register").unwrap();let registration=one(&mut s,"C_USE_ITEM");
    assert_eq!(registration["id"],301006);assert_eq!(registration["amount"],1);
    packet(&mut s,"S_REGISTER_CARD",1,json!({"cardId":301006,"count":18}));
    assert!(outgoing(&mut s).is_empty());
    s.execute("fuse 2").unwrap();assert!(outgoing(&mut s).is_empty());
    s.execute("fuse").unwrap();let open=one(&mut s,"C_REQUEST_CONTRACT");assert_eq!(open["type"],103);
    assert!(!packet(&mut s,"S_REPLY_REQUEST_CONTRACT",1,json!({"type":103})));
    assert!(!packet(&mut s,"S_REQUEST_CONTRACT",1,json!({"type":103,"id":91,"senderId":111,"recipientId":0})));
    let mut action=one(&mut s,SLOT);assert_eq!(action["operation"],1);
    for i in 0..4 {
        let mut wrong=action.clone();wrong["requestId"]=json!(0);
        packet(&mut s,ACK,1,wrong);assert!(outgoing(&mut s).is_empty());
        assert!(!packet(&mut s,ACK,1,action));
        action=one(&mut s,SLOT);
        assert_eq!(action["slot"],i);assert_eq!(action["cardId"],ids[i as usize]);
        assert_eq!(action["dbid"],9007199254742000u64+i as u64);
    }
    action["remaining"]=json!(1);packet(&mut s,ACK,1,action);
    let mut request=one(&mut s,START);assert_eq!(request["option"],5);
    let mut unrelated=request.clone();unrelated["contractId"]=json!(92);
    assert!(packet(&mut s,RESULT,1,unrelated));assert!(outgoing(&mut s).is_empty());
    request["remaining"]=json!(0);request["rewardCardId"]=json!(301050);request["rewardAmount"]=json!(1);
    packet(&mut s,RESULT,1,request);assert_eq!(one(&mut s,"C_CANCEL_CONTRACT")["id"],91);
    packet(&mut s,"S_CANCEL_CONTRACT",1,json!({"type":103,"id":91}));
    stock(&mut s,3);assert!(outgoing(&mut s).is_empty());
    stock(&mut s,2);one(&mut s,"C_REQUEST_CONTRACT");
    time.store(4100,Ordering::Release);s.tick().unwrap();
    packet(&mut s,"S_REPLY_REQUEST_CONTRACT",1,json!({"type":103}));
    packet(&mut s,"S_REQUEST_CONTRACT",1,json!({"type":103,"id":92,"senderId":111,"recipientId":0}));
    assert_eq!(one(&mut s,"C_CANCEL_CONTRACT")["id"],92);
    packet(&mut s,"S_CANCEL_CONTRACT",1,json!({"type":103,"id":92}));
    assert!(outgoing(&mut s).is_empty());
    assert!(s.runtime_errors().is_empty(),"{:?}",s.runtime_errors());
}

/// A connection with these mods, for characters of these classes.
fn class_session(
    root: &std::path::Path,
    source: &std::path::Path,
    modules: &[&str],
    classes: &[(u32, &str)],
    abnormalities: &[u32],
    input: Arc<support::InputRecorder>,
    bank: Arc<toolbox_native::settings::Bank>,
) -> ModSession {
    let time = input.time.clone();
    let requests = Arc::new(std::sync::Mutex::new(Vec::<Value>::new()));
    let sent = requests.clone();
    let broker = toolbox_native::query::Broker::new(
        Arc::new(move |_, _, payload| {
            sent.lock().unwrap().push(payload);
            Ok(())
        }),
        Arc::new(|| 0),
    );
    let answer = || {
        let pending = std::mem::take(&mut *requests.lock().unwrap());
        let any = !pending.is_empty();
        for payload in pending {
            let users: Vec<_> = classes
                .iter()
                .map(|(id, class)| json!({"attributes":{"id":id,"class":class,"race":"human","gender":"male"}}))
                .collect();
            let query = payload["query"].as_str().unwrap_or("");
            let data = if query == "/UserData/" {
                json!([{"children":users}])
            } else if query.starts_with("/UserData") {
                json!(users)
            } else if query == "/WorldData/SkillConfig/" {
                json!([{"children":[]}])
            } else if query.starts_with("/Abnormality") {
                abnormalities.iter().map(|id| json!({"attributes":{"id":id,"time":20000},"children":[]})).collect()
            } else {
                json!([])
            };
            broker.receive(1, json!({"id":payload["id"],"success":true,"data":data})).unwrap();
        }
        any
    };
    let data = toolbox_native::client_data::ClientData::start(1, 100, broker.clone()).unwrap();
    while answer() {
        data.poll().unwrap();
    }
    let services = toolbox_native::session::ClientServices {
        input: Some(input),
        ..client_services(broker.clone(), data, bank)
    };
    let config = profile(modules.iter().copied().map(module).collect());
    let elapsed = time.clone();
    let mut session = ModSession::with_clock_services(
        root,
        &config,
        connection(source),
        Arc::new(|_| Ok(())),
        "eme",
        "live",
        Arc::new(move || elapsed.load(Ordering::Acquire)),
        Arc::new(move || 1700000000000 + time.load(Ordering::Acquire)),
        services,
    )
    .unwrap();
    for _ in 0..32 {
        answer();
        session.tick().unwrap();
    }
    session
}

#[test]
fn a_block_cancel_echo_does_not_stop_a_macro_while_ping_remover_plays_lancer() {
    // Recorded: Wallop after a block cancel. The late 20200 stage of that block
    // counted as the next cast and ended the Super Leap repeat.
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let Some(source) = toolbox_native::test_env::reference_dir() else { return; };
    let write = |path: &str, value: Value| {
        let path = root.join("modules").join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, serde_json::to_vec(&value).unwrap()).unwrap();
    };
    write("command/config.json", command_settings());
    write("macro-maker/config.json", json!({"enabled":true,"repeaterStartSuspended":true,"repeaterOnlyInCombat":true}));
    write("macro-maker/macros/Lancer.json", json!({"enabled":true,"toggleRepeaterKey":"down","skills":{"25":{"enabled":true,"key":"3","onCast":[
        {"action":"keyRepeat","inCombat":true,"key":"e","duration":1000,"interval":1,"delay":1,"enableIfAbnormality":"201903","stopOnNextCast":true}
    ]}}}));
    fn copy_tree(from: &std::path::Path, to: &std::path::Path) {
        fs::create_dir_all(to).unwrap();
        for entry in fs::read_dir(from).unwrap().map(Result::unwrap) {
            let to = to.join(entry.file_name());
            if entry.file_type().unwrap().is_dir() {
                copy_tree(&entry.path(), &to);
            } else {
                fs::copy(entry.path(), &to).unwrap();
            }
        }
    }
    let Some(installed) = toolbox_native::test_env::release_path("modules/ping-remover-legacy") else { return; };
    copy_tree(&installed, &root.join("modules/ping-remover-legacy"));
    let mut prediction: Value =
        serde_json::from_slice(&fs::read(installed.join("config.json")).unwrap()).unwrap();
    prediction["enabled"] = json!(true);
    prediction["lancer_entry_precast"] = json!({"enabled":false});
    write("ping-remover-legacy/config.json", prediction.clone());
    let bank = toolbox_native::settings::Bank::new(root);

    let recorder = Arc::new(support::InputRecorder {
        independent_repeats: true.into(),
        ..Default::default()
    });
    let time = recorder.time.clone();
    let mut s = class_session(
        root,
        &source,
        &["command", "library", "tera-game-state", "macro-maker", "ping-remover-legacy"],
        &[(10102, "lancer")],
        &[201700, 201830, 201831, 201903],
        recorder.clone(),
        bank.clone(),
    );
    fn stage(s: &mut ModSession, id: u32, skill: u32) {
        packet(s, "S_ACTION_STAGE", 9, json!({"gameId":111,"templateId":10102,"skill":{"type":1,"id":skill},"stage":0,"speed":1.0,"projectileSpeed":1.0,"id":id,"effectScale":1.0}));
    }
    fn enter(s: &mut ModSession) {
        packet(s, "S_LOGIN", 14, json!({"gameId":111,"templateId":10102,"level":70,"name":"Tank","alive":true}));
        packet(s, "S_SPAWN_ME", 3, json!({"gameId":111,"alive":true}));
        packet(s, "S_USER_STATUS", 3, json!({"gameId":111,"status":1}));
        packet(s, "S_ABNORMALITY_BEGIN", 4, json!({"target":111,"source":111,"id":201903,"duration":20000,"stacks":1}));
    }
    // The state of the running repeat, as the input thread checks it.
    let repeating = || {
        let input = recorder.latest();
        let repeats = input.repeats.lock().unwrap();
        repeats.last().is_some_and(|repeat| {
            repeat.binding.name == "e"
                && repeat.stop_on_cast.as_ref().is_some_and(|(skill, last)| last.load(Ordering::Acquire) == *skill)
        })
    };
    enter(&mut s);
    packet(&mut s, "S_PLAYER_STAT_UPDATE", 14, json!({"hp":100000,"maxHp":100000,"mp":5000,"maxMp":5000,"stamina":1500,"attackSpeed":120,"attackSpeedBonus":30,"alive":true}));
    packet(&mut s, "S_ITEMLIST", 4, json!({"gameId":111,"container":14,"pocket":0,"numPockets":1,"size":40,"first":true,"more":false,"lastInBatch":true,"items":[{"slot":1,"id":88001}]}));
    packet(&mut s, "S_SKILL_LIST", 2, json!({"skills":[{"id":251000,"active":true},{"id":20200,"active":true}]}));
    for _ in 0..8 {
        s.tick().unwrap();
    }
    time.store(100, Ordering::Release);
    packet(&mut s, "C_START_SKILL", 7, json!({"skill":{"type":1,"id":251000},"unk":true}));
    for at in 101..110 {
        time.store(at, Ordering::Release);
        s.tick().unwrap();
    }
    assert!(repeating(), "Wallop must start the Super Leap repeat");
    time.store(320, Ordering::Release);
    stage(&mut s, 1001, 20200);
    assert!(repeating(), "the server's answer to a block cancel is not a cast");

    // A block of the player's own still ends it.
    time.store(400, Ordering::Release);
    packet(&mut s, "S_ACTION_END", 5, json!({"gameId":111,"templateId":10102,"skill":{"type":1,"id":251000},"type":0,"id":1002}));
    time.store(3000, Ordering::Release);
    s.tick().unwrap();
    packet(&mut s, "C_PRESS_SKILL", 4, json!({"skill":{"type":1,"id":20200},"press":true}));
    assert!(!repeating(), "a manual block must stop the repeat");

    // Without Ping Remover the server's stage is the only sign of a block.
    packet(&mut s, "C_PRESS_SKILL", 4, json!({"skill":{"type":1,"id":20200},"press":false}));
    s.execute("pr off").unwrap();
    s.tick().unwrap();
    packet(&mut s, "S_RETURN_TO_LOBBY", 1, json!({}));
    enter(&mut s);
    time.store(8000, Ordering::Release);
    stage(&mut s, 2001, 251000);
    time.store(8005, Ordering::Release);
    s.tick().unwrap();
    assert!(repeating(), "Wallop must start the repeat without Ping Remover");
    stage(&mut s, 2002, 20200);
    assert!(!repeating(), "a real block must stop the repeat without Ping Remover");
    assert!(s.runtime_errors().is_empty(), "{:?}", s.runtime_errors());

    // Entry keys saved in the settings page reach the running Lancer without a restart.
    let mut save = |keyboard: Value| {
        prediction["lancer_entry_precast"] = json!({"enabled":true,"keyboard":keyboard});
        write("ping-remover-legacy/config.json", prediction.clone());
        bank.bump_mod_config("ping-remover-legacy");
        s.tick().unwrap();
        s.tick().unwrap();
        s.tick().unwrap();
        (recorder.latest(), s.runtime_errors().len())
    };
    let keys = json!({"enabled":true,"spring":"2","onslaught":"5","backstep":"6","block":"RButton"});
    let before = recorder.latest();
    let (monitor, errors) = save(keys.clone());
    assert!(!Arc::ptr_eq(&before, &monitor), "the new keys must open the key monitor");
    assert_eq!(errors, 0);
    // A broken key is reported once and does not stall the module.
    let mut broken = keys.clone();
    broken["spring"] = json!("");
    let (_, errors) = save(broken);
    assert!(monitor.closed.load(Ordering::Acquire));
    assert_eq!(errors, 1, "a failing reload must not repeat every tick");
    let (repaired, errors) = save(keys);
    assert!(!Arc::ptr_eq(&monitor, &repaired) && !repaired.closed.load(Ordering::Acquire));
    assert_eq!(errors, 1);
}

const BLAST: u32 = 111101;
const FINAL: u32 = 271110;

/// A Priest with Macro Maker and NGSP, both set up like a new installation.
struct Healer {
    root: tempfile::TempDir,
    input: Arc<support::InputRecorder>,
    session: ModSession,
    /// The last press that the server got, and how often NGSP sent it again.
    pressed: (Value, u32),
}
impl Healer {
    fn start(root: &std::path::Path, input: &Arc<support::InputRecorder>) -> Option<ModSession> {
        let source = toolbox_native::test_env::reference_dir()?;
        let bank = toolbox_native::settings::Bank::new(root);
        let modules = ["command", "library", "tera-game-state", "macro-maker", "ngsp_100"];
        let classes = [(10101, "warrior"), (10107, "priest")];
        let mut session = class_session(root, &source, &modules, &classes, &[], input.clone(), bank);
        login(&mut session, 10107);
        Some(session)
    }
    fn new() -> Option<Self> {
        let root = tempfile::tempdir().unwrap();
        let write = |path: &str, value: Value| {
            let path = root.path().join("modules").join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, serde_json::to_vec(&value).unwrap()).unwrap();
        };
        write("command/config.json", command_settings());
        for file in ["macro-maker/config.json", "macro-maker/macros/Priest.json", "macro-maker/macros/Warrior.json", "ngsp_100/config.json"] {
            let file = format!("modules/{file}");
            fs::create_dir_all(root.path().join(&file).parent().unwrap()).unwrap();
            fs::copy(toolbox_native::test_env::release_path(&file)?, root.path().join(&file)).unwrap();
        }
        let input = Arc::new(support::InputRecorder::default());
        let session = Self::start(root.path(), &input)?;
        Some(Self { root, input, session, pressed: Default::default() })
    }
    /// Closes the game and starts it again.
    fn restart(self) -> Self {
        let Self { root, input, session, .. } = self;
        assert!(session.runtime_errors().is_empty(), "{:?}", session.runtime_errors());
        drop(session);
        let session = Self::start(root.path(), &input).unwrap();
        Self { root, input, session, pressed: Default::default() }
    }
    fn wait(&mut self, time: u64) {
        for _ in 0..time {
            self.input.time.fetch_add(1, Ordering::AcqRel);
            self.session.tick().unwrap();
        }
        assert!(self.session.runtime_errors().is_empty(), "{:?}", self.session.runtime_errors());
    }
    fn command(&mut self, line: &str) -> String {
        self.sent();
        self.session.execute(line).unwrap();
        self.wait(1);
        let said: Vec<_> = self.sent().into_iter().filter(|(name, _)| name == "S_PRIVATE_CHAT").collect();
        assert_eq!(said.len(), 1, "{said:?}");
        said[0].1["message"].as_str().unwrap().to_owned()
    }
    /// Everything the mods sent to the game and the server since the last time. A press that
    /// NGSP sends again while the server hasn't answered isn't a new one: at most two, exactly the same.
    fn sent(&mut self) -> Vec<(String, Value)> {
        let dispatch = &mut self.session.connection().dispatch;
        let packets = std::mem::take(&mut dispatch.emitted_packets);
        let (last, again) = &mut self.pressed;
        packets
            .into_iter()
            .filter_map(|packet| {
                let known = [
                    ("C_START_SKILL", 7),
                    ("C_PRESS_SKILL", 4),
                    ("C_CAN_LOCKON_TARGET", 3),
                    ("S_CAN_LOCKON_TARGET", 3),
                    ("S_CANNOT_START_SKILL", 4),
                    ("S_ACTION_STAGE", 9),
                    ("S_ACTION_END", 5),
                    ("S_PRIVATE_CHAT", 1),
                ];
                let (name, version) = known
                    .into_iter()
                    .find(|(name, _)| dispatch.opcode_for_name(name) == Some(packet.opcode))?;
                let fields = dispatch.parse_packet(name, Some(version), &packet.data).unwrap();
                let fields = Value::Object(toolbox_native::game_model::packet(&fields));
                if name == "C_START_SKILL" {
                    if *last == fields && *again < 2 {
                        *again += 1;
                        return None;
                    }
                    (*last, *again) = (fields.clone(), 0);
                }
                Some((name.to_owned(), fields))
            })
            .collect()
    }
    /// The same, but only the names and skills.
    fn skills(&mut self) -> Vec<(String, u64)> {
        let sent = self.sent().into_iter();
        sent.map(|(name, packet)| (name, packet["skill"]["id"].as_u64().unwrap())).collect()
    }
    /// Sends a packet as the game or the server does, and returns how it arrives.
    fn packet(&mut self, name: &str, version: u32, value: Value) -> Option<(bool, Value)> {
        let dispatch = &mut self.session.connection().dispatch;
        let fields = toolbox_native::packet::event(dispatch, name, version, &value).unwrap();
        let raw = dispatch.write_packet_bytes(name, Some(version), &fields).unwrap();
        let out = dispatch.handle(raw.clone(), name.starts_with('S'), false).unwrap()?;
        let fields = dispatch.parse_packet(name, Some(version), &out).unwrap();
        Some((out == raw, Value::Object(toolbox_native::game_model::packet(&fields))))
    }
    fn press(&mut self, skill: u32) -> Option<(bool, Value)> {
        let sent = self.packet("C_START_SKILL", 7, json!({"skill":{"type":1,"id":skill},"w":1.5,"loc":{"x":500,"y":600,"z":700},"dest":{"x":510,"y":600,"z":700},"unk":true,"moving":false,"continue":false,"target":0,"unk2":false}));
        if let Some((_, packet)) = &sent {
            self.pressed = (packet.clone(), 0);
        }
        sent
    }
    fn stage(&mut self, id: u32, skill: u32) {
        self.packet("S_ACTION_STAGE", 9, json!({"gameId":111,"templateId":10107,"skill":{"type":1,"id":skill},"stage":0,"speed":1.0,"projectileSpeed":1.0,"id":id,"effectScale":1.0,"loc":{"x":500,"y":600,"z":700},"w":1.5}));
    }
    fn end(&mut self, id: u32, skill: u32) {
        self.packet("S_ACTION_END", 5, json!({"gameId":111,"templateId":10107,"skill":{"type":1,"id":skill},"type":0,"id":id,"loc":{"x":500,"y":600,"z":700},"w":1.5}));
    }
    /// Presses Final Reprisal and plays the server's side. Returns the skills it gets.
    fn combo(&mut self, id: u32) -> Vec<u64> {
        self.sent();
        let mut cast = vec![];
        let (_, first) = self.press(FINAL).unwrap();
        cast.push(first["skill"]["id"].as_u64().unwrap());
        self.wait(50);
        self.stage(id, cast[0] as u32);
        self.packet("S_START_COOLTIME_SKILL", 3, json!({"skill":{"type":1,"id":cast[0]},"cooldown":900}));
        self.wait(500);
        for (name, packet) in self.sent() {
            if name == "C_START_SKILL" {
                assert_eq!(packet["w"].as_f64().unwrap() as f32, first["w"].as_f64().unwrap() as f32);
                assert_eq!(packet["loc"], first["loc"]);
                assert_eq!(packet["dest"], first["dest"]);
                cast.push(packet["skill"]["id"].as_u64().unwrap());
                self.stage(id + 1, FINAL);
            }
        }
        self.end(id + 1, *cast.last().unwrap() as u32);
        self.wait(3000);
        cast
    }
}
fn login(session: &mut ModSession, template: u32) {
    packet(session, "S_LOGIN", 14, json!({"gameId":111,"templateId":template,"level":70,"name":"Hero","alive":true}));
    packet(session, "S_SKILL_LIST", 2, json!({"skills":[{"id":111100,"active":true},{"id":271100,"active":true}]}));
    packet(session, "S_LOAD_TOPO", 3, json!({"zone":2000}));
    packet(session, "S_SPAWN_ME", 3, json!({"gameId":111,"alive":true,"loc":{"x":500,"y":600,"z":700}}));
    packet(session, "S_PLAYER_STAT_UPDATE", 14, json!({"hp":100000,"maxHp":100000,"mp":5000,"maxMp":5000,"attackSpeed":105,"attackSpeedBonus":0,"alive":true}));
    packet(session, "S_ITEMLIST", 4, json!({"gameId":111,"container":14,"pocket":0,"numPockets":1,"size":40,"first":true,"more":false,"lastInBatch":true,"items":[{"slot":1,"id":88001}]}));
}

#[test]
fn priest_combo_is_off_until_its_command_and_then_stays_on() {
    let Some(mut game) = Healer::new() else { return; };
    let saved = game.root.path().join("modules/macro-maker/priest.json");
    let config = game.root.path().join("modules/macro-maker/config.json");
    let options = fs::read(&config).unwrap();
    game.wait(2000);
    let before = [vec![u64::from(FINAL)], vec![u64::from(BLAST), u64::from(FINAL)]];
    assert_eq!(game.combo(10), before[0]);
    assert!(game.press(FINAL).unwrap().0, "the packet must stay the same while it is off");
    game.wait(3000);
    // It doesn't give itself away.
    for line in ["mm", "mm other", "mm priest other", "mm priest debug"] {
        assert_eq!(game.command(line).split(']').next_back().unwrap().trim(), format!("Unknown command \"{line}\""));
    }
    assert!(!saved.exists());

    assert!(game.command("mm priest").contains("Priest helper is on."));
    assert_eq!(game.combo(20), before[1]);
    assert_eq!(game.combo(30), before[1]);
    // The next login, and a macro saved in the settings page.
    packet(&mut game.session, "S_RETURN_TO_LOBBY", 1, json!({}));
    login(&mut game.session, 10107);
    assert_eq!(game.combo(40), before[1]);
    game.session.execute("toolbox reload macro-maker").unwrap();
    game.wait(100);
    assert_eq!(game.combo(50), before[1]);
    // The next start of the game.
    let mut game = game.restart();
    game.wait(2000);
    assert_eq!(game.combo(60), before[1]);
    assert!(game.command("mm priest status").contains("Priest helper is on."));

    assert!(game.command("MM Priest Blast off").contains("auto Blast is off"));
    let mut game = game.restart();
    game.wait(2000);
    assert_eq!(game.combo(70), before[0]);
    assert!(game.command("mm priest blast").contains("auto Blast is on"));
    assert_eq!(game.combo(80), before[1]);

    assert!(game.command("mm priest").ends_with("Priest helper is off."));
    assert_eq!(game.combo(90), before[0]);
    let mut game = game.restart();
    game.wait(2000);
    assert_eq!(game.combo(100), before[0]);
    assert!(game.press(FINAL).unwrap().0);
    // The settings page shows everything in this file.
    assert_eq!(fs::read(&config).unwrap(), options);
}

#[test]
fn priest_combo_is_predicted_like_real_key_presses() {
    let Some(mut game) = Healer::new() else { return; };
    game.wait(2000);
    game.command("mm priest");
    game.sent();
    let seen = |name: &str, skill: u32| (name.to_owned(), u64::from(skill));
    assert_eq!(game.press(FINAL).unwrap().1["skill"]["id"], BLAST);
    assert_eq!(game.skills(), [seen("S_ACTION_STAGE", BLAST)]);
    game.wait(50);
    game.stage(10, BLAST);
    game.packet("S_START_COOLTIME_SKILL", 3, json!({"skill":{"type":1,"id":BLAST},"cooldown":900}));
    // Holding the key doesn't send anything twice.
    for _ in 0..30 {
        assert!(game.press(FINAL).is_none());
        game.wait(10);
    }
    assert_eq!(game.skills(), []);
    game.wait(150);
    // NGSP shows the second skill at once, in its version for after Blast.
    let chained = [seen("S_ACTION_END", BLAST), seen("S_ACTION_STAGE", FINAL + 1), seen("C_START_SKILL", FINAL)];
    assert_eq!(game.skills(), chained);
    game.stage(11, FINAL);
    game.end(11, FINAL);
    game.wait(5000);
    game.sent();
    // During Holy Burst the key waits, and then NGSP shows Blast at once.
    game.stage(12, 423120);
    assert!(game.press(FINAL).is_none());
    game.wait(100);
    assert_eq!(game.skills(), []);
    game.end(12, 423120);
    game.wait(10);
    let mut sent = game.skills();
    sent.sort();
    assert_eq!(sent, [seen("C_START_SKILL", BLAST), seen("S_ACTION_STAGE", BLAST)]);
    // NGSP doesn't touch what other mods send.
    game.wait(5000);
    game.sent();
    let dispatch = &mut game.session.connection().dispatch;
    let skill = json!({"skill":{"type":1,"id":FINAL},"w":1.5,"loc":{"x":500,"y":600,"z":700}});
    toolbox_native::packet::send(dispatch, "C_START_SKILL", 7, skill).unwrap();
    assert_eq!(game.skills(), [seen("C_START_SKILL", FINAL)]);
}

#[test]
fn priest_energy_stars_and_mana_charge_wait_for_the_skill_before() {
    let Some(mut game) = Healer::new() else { return; };
    game.wait(2000);
    game.command("mm priest");
    let log = game.command("mm priest debug");
    let log = log.split_once("Priest log is on: ").unwrap().1.to_owned();
    let (vortex, stars, release, charge) = (401010, 350400, 350410, 280200);
    let seen = |name: &str, skill: u32| (name.to_owned(), u64::from(skill));
    let mut id = 100;
    for allowed in [true, false] {
        game.wait(5000);
        game.sent();
        id += 10;
        let query = json!({"target":77,"skill":{"type":1,"id":stars}});
        game.stage(id, vortex);
        assert!(game.press(stars).is_none());
        assert!(game.packet("C_CAN_LOCKON_TARGET", 3, query.clone()).is_none());
        let release_at = json!({"skill":{"type":1,"id":release},"target":77,"w":1.5,"loc":{"x":500,"y":600,"z":700}});
        assert!(game.packet("C_START_SKILL", 7, release_at).is_none());
        game.wait(50);
        assert_eq!(game.skills(), []);
        game.end(id, vortex);
        game.wait(10);
        let sent = game.skills();
        assert_eq!(sent.iter().filter(|(name, _)| name == "C_START_SKILL").collect::<Vec<_>>(), [&seen("C_START_SKILL", stars)]);
        game.stage(id + 1, stars);
        game.wait(10);
        let sent = game.sent();
        assert_eq!(sent.len(), 1, "{sent:?}");
        assert_eq!((sent[0].0.as_str(), &sent[0].1["target"]), ("C_CAN_LOCKON_TARGET", &json!(77)));
        let mut answer = query;
        answer["success"] = json!(allowed);
        let (same, _) = game.packet("S_CAN_LOCKON_TARGET", 3, answer).unwrap();
        assert!(same);
        game.wait(10);
        let expected = if allowed { seen("C_START_SKILL", release) } else { seen("S_CANNOT_START_SKILL", stars) };
        assert_eq!(game.skills(), [expected]);
        game.end(id + 1, stars);
    }
    for held in [true, false] {
        game.wait(5000);
        game.sent();
        id += 10;
        let press = |press: bool| json!({"skill":{"type":1,"id":charge},"press":press,"w":1.5,"loc":{"x":500,"y":600,"z":700}});
        game.stage(id, vortex);
        assert!(game.packet("C_PRESS_SKILL", 4, press(true)).is_none());
        game.wait(50);
        if !held {
            assert!(game.packet("C_PRESS_SKILL", 4, press(false)).is_none());
        }
        game.end(id, vortex);
        game.wait(10);
        let sent = game.skills();
        assert_eq!(sent.contains(&seen("C_PRESS_SKILL", charge)), held, "{sent:?}");
    }
    assert!(game.command("mm priest debug").ends_with("Priest log is off."));
    let log = fs::read_to_string(log).unwrap();
    let kinds: std::collections::BTreeSet<_> = log
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap()["kind"].as_str().unwrap().to_owned())
        .collect();
    for kind in ["start", "queue", "send", "stage", "end", "input", "energy-lockon", "energy-input"] {
        assert!(kinds.contains(kind), "{kind}: {kinds:?}");
    }
}

#[test]
fn priest_combo_leaves_other_classes_and_ngsp_off_alone() {
    let Some(mut game) = Healer::new() else { return; };
    game.wait(2000);
    assert!(game.command("mm priest").ends_with("Priest helper is on."));
    game.command("ngsp off");
    assert!(game.command("mm priest status").ends_with("It starts working when NGSP is on."));
    assert!(game.press(FINAL).unwrap().0);
    game.command("ngsp on");
    assert!(!game.press(FINAL).unwrap().0);
    game.wait(5000);
    packet(&mut game.session, "S_RETURN_TO_LOBBY", 1, json!({}));
    login(&mut game.session, 10101);
    assert!(game.command("mm priest status").ends_with("It starts working when you play a Priest."));
    for skill in [10100, 40100, FINAL, 161110, 350400, 401010, 193010] {
        assert!(game.press(skill).unwrap().0, "{skill}");
        game.wait(200);
        game.sent();
    }
}

#[test]
fn ngsp_records_a_fight_and_saves_it_by_command() {
    let Some(mut game) = Healer::new() else { return; };
    game.wait(2000);
    let logs = game.root.path().join("modules/ngsp_100/logs");
    assert!(game.command("ngsp save early").contains("Nothing is recorded yet"));
    assert!(game.command("ngsp debug").contains("Recording started"));
    game.press(FINAL).unwrap();
    game.wait(3000);
    assert!(game.command("ngsp debug").contains("Recording stopped"));
    assert!(game.command("ngsp save Priest test").ends_with("Saved to modules/ngsp_100/logs/Priest test.txt"));
    let text = fs::read_to_string(logs.join("Priest test.txt")).unwrap();
    assert!(text.contains("character template:10107 class:6"), "{text}");
    assert!(text.contains(&format!("played skill:{FINAL} ")), "{text}");
    assert!(text.contains(&format!("NO ANSWER from the server in time skill:{FINAL}")), "{text}");
    // Recording is off again after a restart, and the saved file stays.
    let mut game = game.restart();
    game.wait(2000);
    assert!(game.command("ngsp save later").contains("Nothing is recorded yet"));
    assert_eq!(fs::read_dir(logs).unwrap().count(), 1);
}

#[test]
fn macros_follow_a_character_change_without_the_lobby() {
    let Some(mut game) = Healer::new() else { return; };
    for (file, key) in [("Priest", "1"), ("Warrior", "2")] {
        let path = game.root.path().join(format!("modules/macro-maker/macros/{file}.json"));
        let macros = json!({"enabled":true,"toggleRepeaterKey":"down","hotkeys":{"q":{"enabled":true,"repeater":false,"onPress":{"action":"keyTap","key":key}}},"skills":{}});
        fs::write(path, serde_json::to_vec(&macros).unwrap()).unwrap();
    }
    packet(&mut game.session, "S_RETURN_TO_LOBBY", 1, json!({}));
    login(&mut game.session, 10107);
    let press = |game: &mut Healer| {
        let input = game.input.latest();
        input.event("q", true);
        game.wait(5);
        input.event("q", false);
        game.wait(5);
        game.input.take().iter().map(|event| event["key"].clone()).collect::<Vec<_>>()
    };
    assert_eq!(press(&mut game), ["1"]);
    login(&mut game.session, 10101);
    assert_eq!(press(&mut game), ["2"]);
    login(&mut game.session, 10107);
    assert_eq!(press(&mut game), ["1"]);
}

/// Lotus Cycle 1.0.8: replays the traces recorded from the pinned original JavaScript
/// (`docs/lotus-cycle-parity-1.0.8/harness.cjs` -> `parity.json`) step by step and
/// requires identical server packets, identical blocked/hidden client packets, the same
/// chat feedback, and the same saved state and configuration files.
#[test]
fn lotus_cycle_matches_original_traces() {
    fn version(name: &str) -> u32 {
        match name {
            "S_LOGIN" => 14,
            "S_SKILL_LIST" | "S_PREMIUM_SLOT_DATALIST" | "S_ABNORMALITY_REFRESH" | "S_MOUNT_VEHICLE"
            | "S_UNMOUNT_VEHICLE" => 2,
            "S_SPAWN_ME" | "S_LOAD_TOPO" | "S_START_COOLTIME_SKILL" | "C_CANCEL_SKILL" | "S_CREATURE_LIFE" => 3,
            "S_ABNORMALITY_BEGIN" | "S_CANNOT_START_SKILL" | "C_PRESS_SKILL" => 4,
            "S_ACTION_END" | "C_PLAYER_LOCATION" => 5,
            "C_START_SKILL" | "C_START_TARGETED_SKILL" | "C_START_INSTANCE_SKILL" => 7,
            "S_ACTION_STAGE" => 9,
            _ => 1,
        }
    }
    fn encode(dispatch: &mut toolbox_core::Dispatch, name: &str, version: u32, data: &Value) -> Vec<u8> {
        let event = toolbox_native::packet::event(dispatch, name, version, data).unwrap();
        dispatch.write_packet_bytes(name, Some(version), &event).unwrap()
    }
    fn sorted_known(mut state: Value) -> Value {
        for character in state.as_object_mut().into_iter().flat_map(|map| map.values_mut()) {
            if let Some(known) = character.get_mut("knownCooldowns").and_then(Value::as_array_mut) {
                known.sort_by_key(|id| id.as_u64());
            }
        }
        state
    }
    let Some(reference) =
        toolbox_native::test_env::docs_json("lotus-cycle-parity-1.0.8/parity.json")
    else {
        return;
    };
    let scenarios = reference["scenarios"].as_array().unwrap();
    assert!(scenarios.len() >= 7);
    for scenario in scenarios {
        let name = scenario["name"].as_str().unwrap();
        let temp = tempfile::tempdir().unwrap();
        let time = Arc::new(AtomicU64::new(scenario["start"].as_u64().unwrap()));
        let Some(mut session) = session(temp.path(), "lotus-cycle", time.clone()) else { return; };
        assert!(session.runtime_errors().is_empty(), "{name}: {:?}", session.runtime_errors());
        session.connection().dispatch.emitted_packets.clear();
        for (index, step) in scenario["steps"].as_array().unwrap().iter().enumerate() {
            let expected = &step["expected"];
            let label = format!("{name} #{index} {}", step["kind"]);
            let mut passed = None;
            match step["kind"].as_str().unwrap() {
                "tick" => time.store(step["time"].as_u64().unwrap(), Ordering::Release),
                "packet" => {
                    let packet = step["name"].as_str().unwrap();
                    let dispatch = &mut session.connection().dispatch;
                    let raw = encode(dispatch, packet, version(packet), &step["data"]);
                    let fake = step["fake"].as_bool().unwrap_or(false);
                    passed = Some(dispatch.handle(raw, packet.starts_with('S'), fake).unwrap().is_some());
                }
                "command" => assert!(session.execute(step["line"].as_str().unwrap()).unwrap(), "{label}"),
                kind => panic!("Unknown fixture step: {kind}"),
            }
            assert_eq!(time.load(Ordering::Acquire), step["time"].as_u64().unwrap(), "{label}");
            session.tick().unwrap();
            assert!(session.runtime_errors().is_empty(), "{label}: {:?}", session.runtime_errors());
            if !expected["passed"].is_null() {
                assert_eq!(passed, expected["passed"].as_bool(), "{label}: blocked/passed");
            }
            let dispatch = &mut session.connection().dispatch;
            assert!(dispatch.hook_errors.is_empty(), "{label}: {:?}", dispatch.hook_errors);
            let chat_code = dispatch.opcode_for_name("S_PRIVATE_CHAT").unwrap();
            let emitted: Vec<_> = dispatch.emitted_packets.drain(..).collect();
            let actual: Vec<_> = emitted.iter().filter(|p| p.outgoing).map(|p| hex(&p.data)).collect();
            let wanted: Vec<_> = expected["emitted"]
                .as_array()
                .unwrap()
                .iter()
                .map(|p| {
                    let packet = p["name"].as_str().unwrap();
                    hex(&encode(dispatch, packet, p["version"].as_u64().unwrap() as u32, &p["data"]))
                })
                .collect();
            assert_eq!(actual, wanted, "{label}: server packets {}", expected["emitted"]);
            let chat: Vec<String> = emitted
                .iter()
                .filter(|p| !p.outgoing && u16::from_le_bytes([p.data[2], p.data[3]]) == chat_code)
                .filter_map(|p| {
                    let data = dispatch.parse_packet("S_PRIVATE_CHAT", Some(1), &p.data).unwrap();
                    match data.get("message") {
                        Some(FieldValue::String(message)) => Some(message.clone()),
                        _ => None,
                    }
                })
                .collect();
            let texts: Vec<&str> = expected["messages"]
                .as_array()
                .unwrap()
                .iter()
                .map(|m| m.as_str().unwrap().trim_start_matches("[Lotus Cycle] "))
                .collect();
            assert_eq!(chat.len(), texts.len(), "{label}: chat {chat:?} vs {texts:?}");
            for (message, text) in chat.iter().zip(&texts) {
                assert!(message.contains(text), "{label}: {message:?} lacks {text:?}");
            }
        }
        let folder = temp.path().join("modules/lotus-cycle");
        let state = fs::read(folder.join("state.json"))
            .ok()
            .map(|raw| serde_json::from_slice::<Value>(&raw).unwrap());
        // The module keeps wall-clock deadlines (the session wall clock is 1700000000000 + time).
        let mut wanted_state = sorted_known(scenario["finalState"].clone());
        for character in wanted_state.as_object_mut().into_iter().flat_map(|map| map.values_mut()) {
            for field in ["buffs", "cooldowns", "reuse"] {
                for until in character[field].as_object_mut().into_iter().flat_map(|map| map.values_mut()) {
                    *until = json!(until.as_u64().unwrap() + 1700000000000);
                }
            }
        }
        assert_eq!(
            state.map(sorted_known),
            Some(wanted_state).filter(|state| !state.is_null()),
            "{name}: state.json"
        );
        let config: Value = serde_json::from_slice(&fs::read(folder.join("config.json")).unwrap()).unwrap();
        assert_eq!(config, scenario["finalConfig"], "{name}: config.json");
    }
}

#[test]
fn macro_master_off_blocks_held_repeat_and_preserves_actions() {
    check_macro_controls(true, false, true);
}

#[test]
fn macro_toggle_key_off_does_not_register_or_pause_active_repeaters() {
    check_macro_controls(true, true, false);
}

#[test]
fn macro_class_off_keeps_repeaters_without_press_or_cast_scripts() {
    check_macro_controls(false, true, false);
    check_macro_controls(false, true, true);
}

#[test]
fn macro_class_and_repeater_off_open_no_input() {
    check_macro_controls(false, false, false);
}

fn check_macro_controls(macros: bool, master: bool, toggle: bool) {
    let temporary = tempfile::tempdir().unwrap();
    let root = temporary.path();
    fs::create_dir_all(root.join("modules/macro-maker")).unwrap();
    fs::write(root.join("modules/macro-maker/config.json"), serde_json::to_vec(&json!({
        "enabled":true, "repeaterEnabled":master, "toggleRepeaterKeyEnabled":toggle, "repeaterStartSuspended":toggle,
        "repeaterOnlyInCombat":false
    })).unwrap()).unwrap();
    let recorder = Arc::new(support::InputRecorder::default());
    let Some(mut session) = session_input(
        root,
        "macro-maker",
        recorder.time.clone(),
        Some(recorder.clone()),
    ) else { return; };
    fs::write(root.join("modules/macro-maker/macros/Warrior.json"),serde_json::to_vec(&json!({
        "enabled":macros,"toggleRepeaterKey":"down",
        "hotkeys":{"q":{"enabled":true,"repeater":true,"onPress":{"action":"keyTap","key":"1"}}},
        "skills":{
            "3":{"enabled":true,"key":"e","repeater":true,
                 "onPress":{"action":"keyTap","key":"2"},"onCast":{"action":"keyTap","key":"3"}},
            "4":{"enabled":false,"key":"r","repeaterOnly":true,"repeater":true,
                 "onPress":{"action":"keyTap","key":"4"}},
            "5":{"enabled":true,"key":"t","onPress":[
                {"action":"keyTap","key":"5","delay":5,"fixedDelay":true,"stopOnNextCast":true},
                {"action":"keyTap","key":"6","delay":5,"fixedDelay":true,"stopOnNextCast":false}]}
        }
    })).unwrap()).unwrap();
    {
        let dispatch = &mut session.connection().dispatch;
        let event = toolbox_native::packet::event(
            dispatch,
            "S_LOGIN",
            14,
            &json!({"gameId":111,"templateId":10101,"name":"Hero","alive":true}),
        )
        .unwrap();
        let raw = dispatch
            .write_packet_bytes("S_LOGIN", Some(14), &event)
            .unwrap();
        dispatch.handle(raw, true, false).unwrap();
    }
    session.tick().unwrap();
    if !macros && !master {
        assert!(recorder.clients.lock().unwrap().is_empty());
        return;
    }
    let input = recorder.latest();
    assert_eq!(input.global_control.lock().unwrap().is_some(), master && toggle);
    input.event("t", true);
    session.tick().unwrap();
    input.event("t", false);
    input.event("down", true);
    input.event("down", false);
    session.tick().unwrap();
    input.event("q", true);
    input.event("e", true);
    input.event("r", true);
    {
        let dispatch = &mut session.connection().dispatch;
        let event = toolbox_native::packet::event(dispatch, "S_ACTION_STAGE", 9,
            &json!({"gameId":111,"skill":{"id":30100},"stage":0,"speed":1.0})).unwrap();
        let raw = dispatch.write_packet_bytes("S_ACTION_STAGE", Some(9), &event).unwrap();
        dispatch.handle(raw, true, false).unwrap();
    }
    session.tick().unwrap();
    recorder.time.store(6, Ordering::Release);
    session.tick().unwrap();
    let played = recorder.take();
    for key in ["1", "2", "3"] {
        assert_eq!(played.iter().any(|e| e["key"] == key), macros, "{key}: {played:?}");
    }
    assert!(!played.iter().any(|e| e["key"] == "4"));
    assert!(!played.iter().any(|e| e["key"] == "5"), "Next cast should cancel the pending tap");
    assert_eq!(played.iter().any(|e| e["key"] == "6"), macros);
    for key in ["q", "e", "r"] {
        assert_eq!(played.iter().any(|e| e["key"] == key), master, "{key}: {played:?}");
    }
}

#[test]
fn mod_switch_commands_save_before_disconnect() {
    if toolbox_native::test_env::reference_dir().is_none() { return; }
    for (id, command, initial) in [
        ("anti-bodyblock", "bb", true), ("pinger.js", "pinger", true),
        ("barsetrum.js", "barsetrum", false), ("auto-banker", "banker", true),
        ("auto-pet", "pet", true), ("auto-cutscene", "skip", true),
        ("justspamf", "jsf", true), ("no-more-motes", "nmm", true),
        ("salt-remover", "salt", true), ("auto-vanguard", "vg", true),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let mut game = session(dir.path(), id, Arc::new(AtomicU64::new(0))).unwrap();
        for expected in [!initial, initial] {
            assert!(game.execute(command).unwrap(), "{command}");
            let flags = toolbox_native::frontend::saved_features::read(&dir.path().join("modules"));
            assert_eq!(flags[id].effective(true), expected, "{command}");
            assert_eq!(game.module_settings(id).unwrap()[if id == "auto-cutscene" { "enable" } else { "enabled" }], expected, "{command}");
        }
    }
}

#[test]
fn pinger_reports_the_connection_after_each_boss_fight() {
    let temp = tempfile::tempdir().unwrap();
    let time = Arc::new(AtomicU64::new(1_000_000));
    let bank = toolbox_native::settings::Bank::new(temp.path());
    let Some(mut game) = session_input_settings(temp.path(), "pinger.js", time.clone(), None, Some(bank.clone())) else { return; };
    let settings = bank.get("pinger.js").unwrap();
    // Answers this many pings, one a second, and returns the reports.
    let answer = |game: &mut ModSession, count: usize, ms: u64| {
        game.connection().dispatch.emitted_packets.clear();
        for _ in 0..count {
            time.fetch_add(ms, Ordering::Relaxed);
            packet(game, "S_RESPONSE_GAMESTAT_PONG", 1, json!({}));
            time.fetch_add(1000 - ms, Ordering::Relaxed);
            game.tick().unwrap();
        }
        let d = &mut game.connection().dispatch;
        std::mem::take(&mut d.emitted_packets)
            .into_iter()
            .filter_map(|p| {
                if d.name_for_opcode(p.opcode) != Some("S_PRIVATE_CHAT") { return None; }
                let fields = d.parse_packet("S_PRIVATE_CHAT", Some(1), &p.data).unwrap();
                Some(toolbox_native::game_model::value(&fields["message"]).as_str().unwrap().to_owned())
            })
            .filter(|text| text.contains("Connection:"))
            .collect::<Vec<_>>()
    };
    let spawn = |game: &mut ModSession| packet(game, "S_SPAWN_ME", 3, json!({"gameId":111,"alive":true}));
    let combat = |game: &mut ModSession, id: u64, on: bool| {
        packet(game, "S_USER_STATUS", 3, json!({"gameId":id,"status":i32::from(on)}));
    };
    let boss = |game: &mut ModSession, hp: i64| {
        packet(game, "S_BOSS_GAGE_INFO", 3, json!({"id":7,"huntingZoneId":3105,"templateId":1000,"curHp":hp,"maxHp":1000}));
    };
    let is_one = |said: Vec<String>, start: &str| assert!(said.len() == 1 && said[0].contains(start), "{start}: {said:?}");

    packet(&mut game, "S_LOGIN", 14, json!({"gameId":111,"name":"Hero","templateId":10101,"alive":true}));
    spawn(&mut game);
    answer(&mut game, 20, 900);
    // It is off until you turn it on.
    assert_eq!(settings.data()["reportAfterBoss"], false);
    combat(&mut game, 111, true);
    boss(&mut game, 900);
    answer(&mut game, 30, 50);
    boss(&mut game, 0);
    assert!(answer(&mut game, 30, 50).is_empty());

    settings.change("reportAfterBoss", json!(true), true).unwrap();
    // Longer than five minutes. Slow pings before and after it don't count.
    boss(&mut game, 1000);
    assert!(answer(&mut game, 5, 900).is_empty());
    boss(&mut game, 999);
    for hp in (100..500).rev() {
        boss(&mut game, hp);
        assert!(answer(&mut game, 1, 50).is_empty());
    }
    boss(&mut game, 0);
    is_one(answer(&mut game, 30, 900), "Boss fight (6 min 40 sec): average ping 5");

    // A party member's combat is not yours, and a wipe is told after the loading screen.
    combat(&mut game, 111, false);
    combat(&mut game, 222, true);
    boss(&mut game, 900);
    assert!(answer(&mut game, 60, 50).is_empty());
    combat(&mut game, 111, true);
    boss(&mut game, 800);
    assert!(answer(&mut game, 60, 50).is_empty());
    combat(&mut game, 111, false);
    packet(&mut game, "S_LOAD_TOPO", 3, json!({"zone":13}));
    assert!(answer(&mut game, 5, 900).is_empty());
    spawn(&mut game);
    is_one(answer(&mut game, 5, 900), "Boss fight (1 min): average ping 50 ms, ");
    assert!(answer(&mut game, 60, 50).is_empty());

    // Turned off in the middle of a fight.
    combat(&mut game, 111, true);
    boss(&mut game, 700);
    answer(&mut game, 30, 50);
    settings.change("reportAfterBoss", json!(false), true).unwrap();
    boss(&mut game, 0);
    assert!(answer(&mut game, 30, 50).is_empty());
    assert!(game.runtime_errors().is_empty(), "{:?}", game.runtime_errors());
    let saved: Value = serde_json::from_slice(&fs::read(temp.path().join("modules/pinger.js/config.json")).unwrap()).unwrap();
    assert_eq!(saved["reportAfterBoss"], false);
}

#[test]
fn pinger_report_sums_up_the_connection_without_loading_screens() {
    let temp = tempfile::tempdir().unwrap();
    let time = Arc::new(AtomicU64::new(1_000_000));
    let Some(mut game) = session(temp.path(), "pinger.js", time.clone()) else { return; };
    // Answers this many pings, one a second, each after `ms`.
    let answer = |game: &mut ModSession, count: usize, ms: u64| {
        for _ in 0..count {
            time.fetch_add(ms, Ordering::Relaxed);
            packet(game, "S_RESPONSE_GAMESTAT_PONG", 1, json!({}));
            time.fetch_add(1000 - ms, Ordering::Relaxed);
            game.tick().unwrap();
        }
    };
    let say = |game: &mut ModSession, line: &str| {
        game.connection().dispatch.emitted_packets.clear();
        assert!(game.execute(line).unwrap(), "{line}");
        let d = &mut game.connection().dispatch;
        let said: Vec<_> = std::mem::take(&mut d.emitted_packets)
            .into_iter()
            .filter(|p| d.name_for_opcode(p.opcode) == Some("S_PRIVATE_CHAT"))
            .collect();
        assert_eq!(said.len(), 1, "{line}");
        let fields = d.parse_packet("S_PRIVATE_CHAT", Some(1), &said[0].data).unwrap();
        toolbox_native::game_model::value(&fields["message"]).as_str().unwrap().to_owned()
    };
    let spawn = |game: &mut ModSession| packet(game, "S_SPAWN_ME", 3, json!({"gameId":111,"alive":true}));
    let good = "average ping 50 ms, average jitter <font color=\"#00FF00\">0 ms</font>, no ping spikes. \
        Connection: <font color=\"#00FF00\">Excellent</font>";

    packet(&mut game, "S_LOGIN", 14, json!({"gameId":111,"name":"Hero","templateId":10101,"alive":true}));
    spawn(&mut game);
    // Slow while the game loads: not part of the report.
    answer(&mut game, 14, 900);
    assert!(say(&mut game, "pinger report").contains("Not enough pings measured yet."));
    answer(&mut game, 31, 50);
    let report = say(&mut game, "Pinger REPORT");
    assert!(report.contains("Last 30 sec: ") && report.ends_with(good), "{report}");
    // The same goes for a later loading screen.
    packet(&mut game, "S_LOAD_TOPO", 3, json!({"zone":13}));
    answer(&mut game, 5, 900);
    spawn(&mut game);
    answer(&mut game, 14, 900);
    answer(&mut game, 300, 50);
    let report = say(&mut game, "pinger report");
    assert!(report.contains("Last 5 min: ") && report.ends_with(good), "{report}");
    // Asking for a report leaves the switch alone.
    assert!(say(&mut game, "pinger").ends_with("Pinger disabled."));
    assert!(say(&mut game, "pinger report").contains("Pinger is off."));
    assert!(say(&mut game, "pinger").ends_with("Pinger enabled."));
    // Switched on in the middle of the game, it doesn't know yet that you are in it.
    game.execute("toolbox unload pinger.js").unwrap();
    game.execute("toolbox load pinger.js").unwrap();
    assert!(say(&mut game, "pinger report").ends_with("Pinger starts measuring after your next loading screen."));
    assert!(game.runtime_errors().is_empty(), "{:?}", game.runtime_errors());
}

#[test]
fn auto_pot_follows_list_edits_live_and_saves_chat_switches() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let bank = toolbox_native::settings::Bank::new(root);
    let time = Arc::new(AtomicU64::new(0));
    let Some(mut s) = session_input_settings(root, "auto-pot", time.clone(), None, Some(bank.clone()))
    else {
        return;
    };
    // Drop to 40% HP with full MP and report which potions were used.
    fn hurt(session: &mut ModSession) -> Vec<Value> {
        session.connection().dispatch.emitted_packets.clear();
        packet(session, "S_PLAYER_STAT_UPDATE", 14,
            json!({"hp":40,"maxHp":100,"mp":100,"maxMp":100,"alive":true}));
        let d = &mut session.connection().dispatch;
        std::mem::take(&mut d.emitted_packets)
            .into_iter()
            .filter(|p| p.outgoing && d.name_for_opcode(p.opcode) == Some("C_USE_ITEM"))
            .collect::<Vec<_>>()
            .into_iter()
            .map(|p| toolbox_native::game_model::value(
                &d.parse_packet("C_USE_ITEM", Some(3), &p.data).unwrap()["id"]))
            .collect()
    }
    let folder = root.join("modules/auto-pot");
    let save = |name: &str, value: Value| {
        fs::write(folder.join(name), serde_json::to_vec(&value).unwrap()).unwrap();
        bank.bump_mod_config("auto-pot");
    };
    let potion = |at: u32| json!({"name":"Test","inBattleground":false,"inCombat":false,"use_at":at,"slay_at":30,"cd":10});
    save("config.json", json!({"enabled":true,"hp":false,"mp":false,"slaying":false,"notice":false,"delayafterRes":2000}));
    save("hp.json", json!({"6552":potion(80)}));
    packet(&mut s, "S_LOGIN", 14, json!({"gameId":111,"name":"Hero","templateId":10101,"alive":true}));
    packet(&mut s, "S_SPAWN_ME", 3, json!({"gameId":111,"alive":true}));
    packet(&mut s, "S_ITEMLIST", 4, json!({"gameId":111,"container":0,"pocket":0,"size":50,"numPockets":1,"first":true,"lastInBatch":true,
        "items":[{"id":6552,"dbid":1,"slot":0,"amount":5},{"id":77,"dbid":2,"slot":1,"amount":5}]}));
    assert!(hurt(&mut s).is_empty(), "HP potions are off");
    s.execute("pot hp").unwrap();
    let saved: Value = serde_json::from_slice(&fs::read(folder.join("config.json")).unwrap()).unwrap();
    assert_eq!(saved["hp"], true, "the chat switch is kept");
    assert_eq!(hurt(&mut s), [json!(6552)]);
    assert!(hurt(&mut s).is_empty(), "waiting for the cooldown");
    // A potion added ahead of it works at once, without opening the bag, and
    // the first one keeps its own cooldown.
    time.store(5_000, Ordering::Release);
    save("hp.json", json!({"6552":potion(80),"77":potion(90)}));
    s.tick().unwrap();
    assert_eq!(hurt(&mut s), [json!(77)]);
    time.store(10_500, Ordering::Release);
    s.tick().unwrap();
    assert_eq!(hurt(&mut s), [json!(6552)]);
    save("hp.json", json!({}));
    time.store(60_000, Ordering::Release);
    s.tick().unwrap();
    assert!(hurt(&mut s).is_empty(), "removed potions are not used");
    assert!(s.runtime_errors().is_empty(), "{:?}", s.runtime_errors());
}

#[test]
fn fps_page_buttons_save_what_the_in_game_menu_saves() {
    use toolbox_native::fps::menu::{apply, Action};
    let temp = tempfile::tempdir().unwrap();
    let Some(mut s) = session(temp.path(), "fps-utils", Arc::new(AtomicU64::new(10_000))) else {
        return;
    };
    let mut steps: Vec<String> = ["mode 0", "mode 1", "mode 2", "mode 3", "party", "mode 0", "party", "party"]
        .map(String::from)
        .to_vec();
    for button in [
        "hit other", "hit me", "hit damage", "hit all", "hit other", "hit me", "hit damage", "mode 2",
        "hit all", "guildlogo", "fireworks", "petspopup", "hpnumbers", "mpnumbers", "summons me",
        "summons", "pet me", "pet", "screenabns", "monsterdeathani", "npczoom", "npc",
        "skill blacklist", "abn all", "abn blacklist", "proj all", "proj blacklist", "raid",
        "dropitem", "pvptraps", "guardian", "muteothers", "stream", "npc hide 9 1000",
        "npc hide 9 2000", "npc hide 9 1000", "skill class lancer 3", "skill class lancer 5",
        "skill class lancer 3", "abn blacklist add 77", "abn blacklist add 78",
        "abn blacklist add 77", "abn blacklist remv 77", "proj blacklist remv 270120",
        "proj blacklist add 5", "hide someone", "hide other", "hide someone", "show someone",
    ] {
        steps.push(button.into());
        if !button.contains(' ') {
            steps.push(button.into());
        }
    }
    for name in [
        "warrior", "lancer", "slayer", "berserker", "sorcerer", "archer", "priest", "mystic",
        "reaper", "gunner", "brawler", "ninja", "valkyrie", "tank", "healer", "dps", "ranged",
    ] {
        steps.extend([format!("hide {name}"), format!("show {name}")]);
    }
    // Own its cooldown in the chat command, so it is only pressed once.
    steps.push("style".into());
    for step in steps {
        let mut expected = s.module_settings("fps-utils").unwrap();
        let action = Action::from_command(&format!("fps {step}")).expect(&step);
        // A refused button leaves everything as it was.
        let _ = apply(&mut expected, &action);
        s.execute(&format!("fps {step}")).unwrap();
        s.tick().unwrap();
        let mut actual = s.module_settings("fps-utils").unwrap();
        // The guild logo command is refused while players reload, unlike the page.
        if step == "guildlogo" || step == "style" {
            for key in ["Hideguildlogos", "ShowStyle"] {
                actual[key] = expected[key].clone();
            }
        }
        assert_eq!(normalize(actual), normalize(expected), "fps {step}");
        assert!(s.runtime_errors().is_empty(), "{:?}", s.runtime_errors());
    }
}

#[test]
fn fps_page_changes_show_and_hide_what_is_already_on_screen() {
    use toolbox_native::fps::menu::{apply, Action};
    let temp = tempfile::tempdir().unwrap();
    let bank = toolbox_native::settings::Bank::new(temp.path());
    let time = Arc::new(AtomicU64::new(10_000));
    let Some(mut s) =
        session_input_settings(temp.path(), "fps-utils", time.clone(), None, Some(bank.clone()))
    else {
        return;
    };
    fn sent(session: &mut ModSession) -> Vec<String> {
        let d = &mut session.connection().dispatch;
        std::mem::take(&mut d.emitted_packets)
            .into_iter()
            .map(|p| {
                let name = d.name_for_opcode(p.opcode).unwrap().to_string();
                let version = match name.as_str() {
                    "S_DESPAWN_USER" => 3,
                    "S_SPAWN_USER" => 16,
                    "S_DESPAWN_NPC" => 3,
                    "S_SPAWN_NPC" => 11,
                    "S_REQUEST_DESPAWN_SERVANT" => 1,
                    "C_SET_VISIBLE_RANGE" => 1,
                    _ => return name,
                };
                let fields = d.parse_packet(&name, Some(version), &p.data).unwrap();
                let key = if name == "C_SET_VISIBLE_RANGE" { "range" } else { "gameId" };
                format!("{name} {}", toolbox_native::game_model::value(&fields[key]))
            })
            .collect()
    }
    let settings = bank.get("fps-utils").unwrap();
    settings
        .mutate(true, |cfg| {
            for key in ["HideOthersSummons", "HideOthersServants"] {
                cfg[key] = json!(true);
            }
            for key in ["OnlyParty", "HideMyServants", "HideBlacklistedNpcs", "ShowStyle"] {
                cfg[key] = json!(false);
            }
            Ok(())
        })
        .unwrap();
    s.tick().unwrap();
    let press = |s: &mut ModSession, action: Action| {
        settings.mutate(true, |cfg| apply(cfg, &action)).unwrap();
        s.tick().unwrap();
        assert!(s.runtime_errors().is_empty(), "{:?}", s.runtime_errors());
        sent(s)
    };
    let nothing: [&str; 0] = [];
    packet(&mut s, "S_LOGIN", 14, json!({"gameId":1,"name":"Me","templateId":10101,"alive":true}));
    // Lancer in the party, Priest outside it.
    for (id, name, class) in [(11, "Tank", 10102), (12, "Healer", 10107)] {
        assert!(packet(&mut s, "S_SPAWN_USER", 16, json!({"gameId":id,"name":name,"templateId":class})));
    }
    packet(&mut s, "S_PARTY_MEMBER_LIST", 7, json!({"members":[{"name":"Tank"}]}));
    assert!(packet(&mut s, "S_SPAWN_NPC", 11, json!({"gameId":21,"huntingZoneId":9,"templateId":1000})));
    // Other players' summons start hidden.
    assert!(!packet(&mut s, "S_SPAWN_NPC", 11, json!({"gameId":22,"owner":11,"huntingZoneId":1023,"templateId":1023000})));
    packet(&mut s, "S_REQUEST_SPAWN_SERVANT", 4, json!({"gameId":31,"ownerId":1}));
    packet(&mut s, "S_REQUEST_SPAWN_SERVANT", 4, json!({"gameId":32,"ownerId":11}));
    sent(&mut s);

    assert_eq!(press(&mut s, Action::Role("healer".into())), ["S_DESPAWN_USER 12"]);
    assert_eq!(press(&mut s, Action::Mode(3)), ["S_DESPAWN_USER 11"]);
    // Leaving Max keeps the hidden class hidden.
    assert_eq!(press(&mut s, Action::Mode(1)), ["S_SPAWN_USER 11"]);
    assert_eq!(press(&mut s, Action::Class("priest".into())), ["S_SPAWN_USER 12"]);
    assert_eq!(press(&mut s, Action::Toggle("OnlyParty")), ["S_DESPAWN_USER 12"]);
    let hide = |name: &str, hide| Action::Player { name: name.into(), hide };
    assert_eq!(press(&mut s, hide("tank", true)), ["S_DESPAWN_USER 11"]);
    assert_eq!(press(&mut s, Action::Toggle("OnlyParty")), ["S_SPAWN_USER 12"]);
    assert_eq!(press(&mut s, hide("TANK", false)), ["S_SPAWN_USER 11"]);

    let npc = || Action::Npc { zone: "9".into(), template: "1000".into() };
    assert_eq!(press(&mut s, npc()), nothing, "the NPC list is off");
    assert_eq!(press(&mut s, Action::Toggle("HideBlacklistedNpcs")), ["S_DESPAWN_NPC 21"]);
    assert_eq!(press(&mut s, npc()), ["S_SPAWN_NPC 21"]);
    assert_eq!(press(&mut s, Action::Toggle("HideOthersSummons")), ["S_SPAWN_NPC 22"]);

    // Hiding other pets again leaves your own able to walk.
    assert_eq!(press(&mut s, Action::Toggle("HideOthersServants")), ["S_REQUEST_SPAWN_SERVANT"]);
    assert_eq!(press(&mut s, Action::Toggle("HideOthersServants")), ["S_REQUEST_DESPAWN_SERVANT 32"]);
    assert!(packet(&mut s, "S_NPC_LOCATION", 3, json!({"gameId":31})));
    assert!(!packet(&mut s, "S_NPC_LOCATION", 3, json!({"gameId":32})));

    // The game has not said how far it sees yet, so nobody is made to vanish.
    assert_eq!(press(&mut s, Action::Toggle("ShowStyle")), nothing);
    packet(&mut s, "C_SET_VISIBLE_RANGE", 1, json!({"range":2500}));
    sent(&mut s);
    assert_eq!(press(&mut s, Action::Toggle("ShowStyle")), ["C_SET_VISIBLE_RANGE 0"]);
    // A second change right away waits its turn instead of getting lost.
    assert_eq!(press(&mut s, Action::Toggle("ShowStyle")), nothing);
    let mut later = |ms| {
        time.fetch_add(ms, Ordering::AcqRel);
        s.tick().unwrap();
        sent(&mut s)
    };
    assert_eq!(later(1500), ["C_SET_VISIBLE_RANGE 2500"]);
    assert_eq!(later(1400), ["C_SET_VISIBLE_RANGE 0"]);
    assert_eq!(later(1500), ["C_SET_VISIBLE_RANGE 2500"]);
    assert_eq!(later(1400), nothing);
}

#[test]
fn fps_chat_commands_keep_the_screen_in_step_with_the_settings() {
    /// A game with a tank in the party, a priest outside it, two of one monster and a summon.
    fn start(root: &std::path::Path, time: Arc<AtomicU64>) -> Option<ModSession> {
        let bank = toolbox_native::settings::Bank::new(root);
        let mut s = session_input_settings(root, "fps-utils", time, None, Some(bank.clone()))?;
        let off = |cfg: &mut Value| {
            for (_, value) in cfg.as_object_mut().unwrap() {
                if value.is_boolean() {
                    *value = json!(false);
                }
            }
            cfg["Mode"] = json!(0);
            Ok(())
        };
        bank.get("fps-utils").unwrap().mutate(true, off).unwrap();
        s.tick().unwrap();
        packet(&mut s, "S_LOGIN", 14, json!({"gameId":1,"name":"Me","templateId":10101,"alive":true}));
        packet(&mut s, "S_SPAWN_ME", 3, json!({"gameId":1,"alive":true,"loc":{"x":0,"y":0,"z":0},"w":0}));
        for (id, name, class) in [(11, "Tank", 10102), (12, "Élan", 10107)] {
            packet(&mut s, "S_SPAWN_USER", 16, json!({"gameId":id,"name":name,"templateId":class}));
        }
        packet(&mut s, "S_PARTY_MEMBER_LIST", 7, json!({"members":[{"name":"Tank"}]}));
        for (id, owner, zone, template) in [(21, 0, 9, 1000), (22, 0, 9, 1000), (23, 11, 1023, 1023000)] {
            packet(&mut s, "S_SPAWN_NPC", 11, json!({"gameId":id,"owner":owner,"huntingZoneId":zone,"templateId":template}));
        }
        packet(&mut s, "C_SET_VISIBLE_RANGE", 1, json!({"range":2500}));
        Some(s)
    }
    fn run(s: &mut ModSession, command: &str) -> (Vec<String>, String) {
        s.execute(command).unwrap();
        s.tick().unwrap();
        let d = &mut s.connection().dispatch;
        let (mut screen, mut said) = (vec![], String::new());
        for p in std::mem::take(&mut d.emitted_packets) {
            let name = d.name_for_opcode(p.opcode).unwrap().to_string();
            let (version, key, short) = match name.as_str() {
                "S_PRIVATE_CHAT" => (1, "message", ""),
                "S_DESPAWN_USER" => (3, "gameId", "-"),
                "S_DESPAWN_NPC" => (3, "gameId", "-"),
                "S_SPAWN_USER" => (16, "gameId", "+"),
                "S_SPAWN_NPC" => (11, "gameId", "+"),
                "C_SET_VISIBLE_RANGE" => (1, "range", "range "),
                _ => continue,
            };
            let fields = d.parse_packet(&name, Some(version), &p.data).unwrap();
            let value = toolbox_native::game_model::value(&fields[key]);
            if short.is_empty() {
                said += value.as_str().unwrap();
            } else {
                screen.push(format!("{short}{value}").replace('"', ""));
            }
        }
        assert!(s.runtime_errors().is_empty(), "{command}: {:?}", s.runtime_errors());
        (screen, said)
    }
    // Every command, and all that it shows (+) or hides (-).
    let scenes: &[&[(&str, &[&str])]] = &[
        // Hidden players stay hidden.
        &[("fps hide priest", &["-12"]), ("fps 3", &["-11"]), ("fps 0", &["+11"]), ("fps show priest", &["+12"])],
        &[("fps hide ÉLAN", &["-12"]), ("fps party", &[]), ("fps party", &[]), ("fps show élan", &["+12"])],
        // Mode 3 hides everyone, whatever else is shown.
        &[("fps party", &["-12"]), ("fps 3", &["-11"]), ("fps 1", &["+11", "+12"])],
        &[("fps 3", &["-11", "-12"]), ("fps hide tank", &[]), ("fps show tank", &[]), ("fps 2", &["+11", "+12"])],
        // Summons come back, and every monster of a kind goes together.
        &[("fps summons", &["-23"]), ("fps summons", &["+23"])],
        &[("fps npc", &[]), ("fps npc hide 9 1000", &["-21", "-22"]), ("fps npc hide 9 1000", &["+21", "+22"])],
        &[("fps npc hide 9 1000", &[]), ("fps npc hide", &["-21", "-22"]), ("fps npc", &["+21", "+22"])],
        // Players already here lose their voices too. A second change waits its turn.
        &[("fps muteothers", &["range 0"]), ("fps style", &[])],
    ];
    let time = Arc::new(AtomicU64::new(10_000));
    for scene in scenes {
        let temp = tempfile::tempdir().unwrap();
        let Some(mut s) = start(temp.path(), time.clone()) else { return };
        run(&mut s, "fps list");
        for (command, expected) in *scene {
            assert_eq!(run(&mut s, command).0, *expected, "{command} in {scene:?}");
        }
    }

    // Wrong numbers are refused and nothing is saved. Every command answers.
    let temp = tempfile::tempdir().unwrap();
    let mut s = start(temp.path(), time.clone()).unwrap();
    for _ in 0..4 {
        time.fetch_add(1000, Ordering::AcqRel);
        s.tick().unwrap();
    }
    run(&mut s, "fps list");
    let before = s.module_settings("fps-utils").unwrap();
    for (command, answer) in [
        ("fps abn blacklist add abc", "'abc' is not a number"),
        ("fps proj blacklist add 1.5", "'1.5' is not a number"),
        ("fps abn blacklist add", "Type 'add' or 'remv', then a number"),
        ("fps dropitem hide abc", "'abc' is not a number"),
        ("fps screenabns hide -4", "'-4' is not a number"),
        ("fps npc hide 9 abc", "'abc' is not a number"),
        ("fps skill class lancer abc", "Skill numbers go from 0 to 49"),
        ("fps hide", "Type a player, class or role to hide"),
        ("fps show", "Type a player, class or role to show"),
        ("fps show nobody", "Already shown"),
        ("fps skill", "Type 'skill blacklist'"),
    ] {
        let (_, said) = run(&mut s, command);
        assert!(said.contains(answer), "{command}: {said}");
        assert_eq!(s.module_settings("fps-utils").unwrap(), before, "{command}");
    }
    assert!(run(&mut s, "fps screenabns hide").1.contains("Hidden"));
    assert!(run(&mut s, "fps screenabns hide").1.contains("Shown"));
}

#[test]
fn combat_repeater_works_at_every_boss() {
    let temporary = tempfile::tempdir().unwrap();
    let root = temporary.path();
    fs::create_dir_all(root.join("modules/macro-maker/macros")).unwrap();
    fs::write(
        root.join("modules/macro-maker/config.json"),
        serde_json::to_vec(&json!({"enabled":true,"repeaterOnlyInCombat":true})).unwrap(),
    )
    .unwrap();
    fs::write(
        root.join("modules/macro-maker/macros/Warrior.json"),
        serde_json::to_vec(&json!({"enabled":true,"toggleRepeaterKey":"down","hotkeys":{},
            "skills":{"1":{"enabled":true,"key":"q","repeater":true}}})).unwrap(),
    )
    .unwrap();
    let recorder = Arc::new(support::InputRecorder { independent_repeats: true.into(), ..Default::default() });
    let Some(mut s) = session_input(root, "macro-maker", recorder.time.clone(), Some(recorder.clone())) else { return };
    packet(&mut s, "S_LOGIN", 14, json!({"gameId":111,"templateId":10101,"name":"Hero","alive":true}));
    let keys = recorder.latest();
    let combat = |s: &mut ModSession, on: bool| {
        packet(s, "S_USER_STATUS", 3, json!({"gameId":111,"status":i32::from(on)}));
    };
    let key = |s: &mut ModSession, key: &str, down: bool| {
        keys.event(key, down);
        s.tick().unwrap();
    };
    // How many repeaters press the key now. Ended ones are dropped, as the real worker does.
    let running = || {
        let mut repeats = keys.repeats.lock().unwrap();
        repeats.retain(|job| job.keep_alive.as_ref().unwrap()());
        repeats.iter().filter(|job| !job.pause.as_ref().unwrap().load(Ordering::Acquire)).count()
    };
    let cast = |s: &mut ModSession| {
        packet(s, "C_START_SKILL", 7, json!({"skill":{"type":1,"id":10100},"unk":true}));
    };

    key(&mut s, "q", true);
    assert_eq!(running(), 0, "Not in combat yet");
    key(&mut s, "q", false);
    // Pressed at the first boss and held for the rest, while Windows keeps repeating it.
    for boss in 1..=3 {
        combat(&mut s, true);
        key(&mut s, "q", true);
        assert_eq!(running(), 1, "Boss {boss}");
        combat(&mut s, false);
        assert_eq!(running(), 0, "After boss {boss}");
    }
    // Pressing another key stops Windows from repeating the first one.
    combat(&mut s, true);
    assert_eq!(running(), 1);
    key(&mut s, "q", false);
    assert_eq!(running(), 0);

    // Enter answered a pop-up here, so no chat box is open. Skills still get cast.
    key(&mut s, "enter", true);
    key(&mut s, "enter", false);
    key(&mut s, "q", true);
    assert_eq!(running(), 0, "This could be the chat box");
    cast(&mut s);
    assert_eq!(running(), 0, "A skill from just before Enter");
    std::thread::sleep(std::time::Duration::from_millis(600));
    cast(&mut s);
    assert_eq!(running(), 1, "Skills can't be cast from the chat box");

    // A real chat message: paused while typing, and back once it is sent.
    key(&mut s, "enter", true);
    key(&mut s, "enter", false);
    assert_eq!(running(), 0);
    packet(&mut s, "C_CHAT", 1, json!({"channel":1,"message":"<FONT>hi</FONT>"}));
    assert_eq!(running(), 1);
    assert!(s.runtime_errors().is_empty(), "{:?}", s.runtime_errors());
}

#[test]
fn ui_commands_open_each_mods_window() {
    use toolbox_native::mod_windows::{requested, COMMANDS};
    let temp = tempfile::tempdir().unwrap();
    let bank = toolbox_native::settings::Bank::new(temp.path());
    let time = Arc::new(AtomicU64::new(10_000));
    let Some(mut s) = session_input_settings(temp.path(), "true-everful-nostrum", time, None, Some(bank.clone())) else {
        return;
    };
    bank.on_window_request(Arc::new(|| ()));
    // Ten is on here, and the others are off.
    for (command, id) in COMMANDS {
        for line in [format!("{command} ui"), format!("{} UI", command.to_uppercase())] {
            assert!(s.execute(&line).unwrap(), "{line}");
            let asked = bank.take_window_request().unwrap();
            assert_eq!(requested(&asked), Some((id, 0)), "{line}");
        }
    }
    // Typed in the game's chat.
    packet(&mut s, "C_CHAT", 1, json!({"channel":18,"message":"<FONT>cc ui</FONT>"}));
    assert_eq!(bank.take_window_request().as_deref(), Some("camera-control@0"));
    // Nothing else changes.
    assert!(!s.execute("cc").unwrap() && !s.execute("dd on").unwrap());
    assert_eq!(bank.take_window_request(), None);
    s.execute("ten").unwrap();
    assert_eq!(bank.take_window_request().as_deref(), Some("true-everful-nostrum"));
}

#[test]
fn fps_menu_command_opens_the_toolbox_window_and_the_old_menu_still_works() {
    let temp = tempfile::tempdir().unwrap();
    let bank = toolbox_native::settings::Bank::new(temp.path());
    let time = Arc::new(AtomicU64::new(10_000));
    let Some(mut s) = session_input_settings(temp.path(), "fps-utils", time, None, Some(bank.clone())) else {
        return;
    };
    // Whether TERA was told to draw its own menu, and which game asked Toolbox for a window.
    let result = |s: &mut ModSession| {
        let d = &mut s.connection().dispatch;
        let drawn = std::mem::take(&mut d.emitted_packets)
            .into_iter()
            .any(|p| d.name_for_opcode(p.opcode) == Some("S_ANNOUNCE_UPDATE_NOTIFICATION"));
        let asked = bank.take_window_request().map(|id| toolbox_native::mod_windows::requested(&id).unwrap().1);
        (drawn, asked)
    };
    // Without the app there is no window to open.
    s.execute("fps").unwrap();
    assert_eq!(result(&mut s), (true, None));
    bank.on_window_request(Arc::new(|| ()));
    let game = Some(bank.fps_games()[0].id);
    for command in ["fps", "fps g", "fps gui", "!fps ui"] {
        s.execute(command).unwrap();
        assert_eq!(result(&mut s), (false, game), "{command}");
    }
    for command in ["fps old", "fps gui role", "fps gui npcsearch goblin", "fps help"] {
        s.execute(command).unwrap();
        assert_eq!(result(&mut s), (true, None), "{command}");
    }
    // A link in TERA's menu stays there.
    packet(&mut s, "C_ADMIN", 1, json!({"command":"fps hit me;fps gui"}));
    assert_eq!(result(&mut s), (true, None));
    s.execute("fps").unwrap();
    assert_eq!(result(&mut s), (false, game));
    assert!(s.runtime_errors().is_empty(), "{:?}", s.runtime_errors());
}

#[test]
fn fps_page_quick_links_and_player_list_use_the_running_game() {
    let temp = tempfile::tempdir().unwrap();
    let bank = toolbox_native::settings::Bank::new(temp.path());
    let time = Arc::new(AtomicU64::new(10_000));
    let Some(mut s) =
        session_input_settings(temp.path(), "fps-utils", time.clone(), None, Some(bank.clone()))
    else {
        return;
    };
    fn sent(session: &mut ModSession) -> Vec<String> {
        let d = &mut session.connection().dispatch;
        std::mem::take(&mut d.emitted_packets)
            .into_iter()
            .map(|p| d.name_for_opcode(p.opcode).unwrap().to_string())
            .filter(|name| !matches!(name.as_str(), "S_CHAT" | "S_PRIVATE_CHAT" | "S_WHISPER"))
            .collect()
    }
    let look = |s: &mut ModSession| {
        bank.fps_games();
        s.tick().unwrap();
        bank.fps_games().remove(0)
    };
    let before = look(&mut s);
    assert!(!before.in_game);
    // Nothing happens at the character screen.
    bank.fps_command(before.id, &["quicklink", "broker"]).unwrap();
    s.tick().unwrap();
    assert!(sent(&mut s).is_empty());

    packet(&mut s, "S_LOGIN", 14, json!({"gameId":1,"name":"Me","templateId":10101,"alive":true}));
    packet(&mut s, "S_SPAWN_USER", 16, json!({"gameId":11,"name":"Tank","templateId":10102}));
    sent(&mut s);
    let game = look(&mut s);
    assert!(game.in_game);
    assert_eq!((game.id, game.character.as_str()), (before.id, "Me"));
    assert_eq!(game.players, ["Tank"]);
    assert!(!game.effect_log && !game.projectile_log);

    bank.fps_command(game.id, &["abn", "log"]).unwrap();
    bank.fps_command(game.id, &["proj", "log"]).unwrap();
    let game = look(&mut s);
    assert!(game.effect_log && game.projectile_log);
    sent(&mut s);

    for (link, expected) in [
        ("parcel", "C_REQUEST_CONTRACT"),
        ("broker", "S_NPC_MENU_SELECT"),
        ("talents", "C_REQUEST_CONTRACT"),
        ("dressingroom", "C_REQUEST_CONTRACT"),
        ("hatrestyle", "C_REQUEST_CONTRACT"),
        ("reset", "C_RESET_ALL_DUNGEON"),
        ("drop", "C_LEAVE_PARTY"),
        ("disband", "C_DISMISS_PARTY"),
        ("lobby", "C_RETURN_TO_LOBBY"),
        ("instantexit", "S_EXIT"),
    ] {
        bank.fps_command(game.id, &["quicklink", link]).unwrap();
        s.tick().unwrap();
        assert_eq!(sent(&mut s), [expected], "{link}");
    }
    assert!(s.runtime_errors().is_empty(), "{:?}", s.runtime_errors());
    drop(s);
    assert!(bank.fps_games().is_empty());
    assert!(bank.fps_command(game.id, &["quicklink", "broker"]).is_err());
}

#[test]
fn broker_watcher_page_changes_apply_while_the_game_runs() {
    let temp = tempfile::tempdir().unwrap();
    let file = temp.path().join("modules/broker-watcher/settings.json");
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    // Any well-formed search will do: length 4, then the packet number.
    let query = json!({"packet":"BAAAAA==","scope":"eme/1/eur/376012"});
    let watch = |id: u32| json!({"id":id,"name":format!("Item {id}"),"query":query});
    fs::write(&file, json!({"enabled":true,"intervalSeconds":600,"watches":[watch(5),watch(6)]}).to_string()).unwrap();
    let bank = toolbox_native::settings::Bank::new(temp.path());
    let time = Arc::new(AtomicU64::new(10_000));
    let Some(mut s) =
        session_input_settings(temp.path(), "broker-watcher", time.clone(), None, Some(bank.clone()))
    else {
        return;
    };
    packet(&mut s, "S_LOGIN", 14, json!({"gameId":111,"templateId":10101,"name":"Hero","alive":true}));
    packet(&mut s, "S_LOAD_TOPO", 3, json!({"zone":13}));
    packet(&mut s, "S_SPAWN_ME", 3, json!({"alive":true,"loc":{"x":0,"y":0,"z":0},"w":0}));
    // How many broker searches the mod sends while this much time passes.
    let searches = |s: &mut ModSession, ms: u64| {
        for _ in 0..ms / 500 {
            time.fetch_add(500, Ordering::AcqRel);
            s.tick().unwrap();
        }
        let d = &mut s.connection().dispatch;
        std::mem::take(&mut d.emitted_packets)
            .into_iter()
            .filter(|p| d.name_for_opcode(p.opcode) == Some("C_TRADE_BROKER_WAITING_ITEM_LIST_NEW"))
            .count()
    };
    let nothing_for_sale = json!({"page":0,"pageCount":1,"listings":[]});
    let answer = |s: &mut ModSession| packet(s, "S_TRADE_BROKER_WAITING_ITEM_LIST", 1, nothing_for_sale.clone());
    let settings = bank.get("broker-watcher").unwrap();

    assert_eq!(searches(&mut s, 2_000), 1);
    answer(&mut s);
    assert_eq!(searches(&mut s, 2_000), 1);
    answer(&mut s);
    assert_eq!(searches(&mut s, 60_000), 0, "It waits ten minutes");
    // Ten seconds instead, and one item less.
    settings.change("intervalSeconds", json!(10), true).unwrap();
    settings.mutate(true, |raw| { raw["watches"].as_array_mut().unwrap().remove(0); Ok(()) }).unwrap();
    assert_eq!(searches(&mut s, 2_000), 1);
    answer(&mut s);
    assert_eq!(searches(&mut s, 8_000), 0);
    assert_eq!(searches(&mut s, 5_000), 1);
    answer(&mut s);
    // Turned off, it goes quiet.
    settings.change("enabled", json!(false), true).unwrap();
    assert_eq!(searches(&mut s, 60_000), 0);
    assert!(s.runtime_errors().is_empty(), "{:?}", s.runtime_errors());
}

#[test]
fn translate_chat_page_changes_apply_to_the_next_message() {
    let temp = tempfile::tempdir().unwrap();
    let bank = toolbox_native::settings::Bank::new(temp.path());
    let time = Arc::new(AtomicU64::new(0));
    let Some(mut s) =
        session_input_settings(temp.path(), "translate-chat", time, None, Some(bank.clone()))
    else {
        return;
    };
    // Returns whether the message itself passed, and every message added to the chat.
    fn say(session: &mut ModSession, name: &str, version: u32, value: Value) -> (bool, Vec<String>) {
        session.connection().dispatch.emitted_packets.clear();
        let passed = packet(session, name, version, value);
        assert!(session.runtime_errors().is_empty(), "{:?}", session.runtime_errors());
        let d = &mut session.connection().dispatch;
        let added = std::mem::take(&mut d.emitted_packets)
            .into_iter()
            .filter(|p| d.name_for_opcode(p.opcode) == Some(name))
            .collect::<Vec<_>>()
            .into_iter()
            .map(|p| {
                let fields = d.parse_packet(name, Some(version), &p.data).unwrap();
                toolbox_native::game_model::value(&fields["message"]).as_str().unwrap().to_owned()
            })
            .collect();
        (passed, added)
    }
    let hear = |s: &mut ModSession| {
        say(s, "S_CHAT", 3, json!({"channel":1,"gameId":222,"name":"Other","message":"<FONT>какой это язык</FONT>"}))
    };
    let send = |s: &mut ModSession| {
        say(s, "C_CHAT", 1, json!({"channel":1,"message":"<FONT>какой это язык</FONT>"}))
    };
    let settings = bank.get("translate-chat").unwrap();
    // The same call the settings page makes while Toolbox runs.
    let set = |key: &str, value: Value| {
        settings.change(key, value, true).unwrap();
    };
    let read = |text: &str| (true, vec![format!("<FONT>(Translated) {text}</FONT>")]);
    let nothing = || (true, Vec::<String>::new());
    assert_eq!(hear(&mut s), read("from auto to de"));
    set("targetLang", json!("ja"));
    assert_eq!(hear(&mut s), read("from auto to ja"));
    set("sourceLang", json!("ko"));
    assert_eq!(hear(&mut s), read("from ko to ja"));
    set("sourceLang", json!("auto"));
    assert_eq!(hear(&mut s), read("from auto to ja"));

    assert_eq!(send(&mut s), nothing());
    set("sendMode", json!(true));
    assert_eq!(send(&mut s), (false, vec!["<FONT>from auto to de</FONT>".to_owned()]));
    set("sendLang", json!("fr"));
    assert_eq!(send(&mut s), (false, vec!["<FONT>from auto to fr</FONT>".to_owned()]));
    set("sendMode", json!(false));
    assert_eq!(send(&mut s), nothing());

    set("enabled", json!(false));
    assert_eq!(hear(&mut s), nothing());
    let raw = fs::read(temp.path().join("modules/translate-chat/config.json")).unwrap();
    let saved: Value = serde_json::from_slice(&raw).unwrap();
    assert_eq!(
        saved["data"],
        json!({"enabled":false,"sourceLang":"auto","targetLang":"ja","sendMode":false,"sendLang":"fr"})
    );
}

/// A game with Achievement Tracker, whose questions to the game are answered by the test.
struct Achievements {
    s: ModSession,
    time: Arc<AtomicU64>,
    bank: Arc<toolbox_native::settings::Bank>,
    broker: Arc<toolbox_native::query::Broker>,
    asked: Arc<std::sync::Mutex<Vec<Value>>>,
    _root: tempfile::TempDir,
}
impl Achievements {
    fn new(modules: &[&str]) -> Option<Self> {
        Self::with(modules, None)
    }
    /// `bank`: of another connection in the same Toolbox.
    fn with(modules: &[&str], bank: Option<Arc<toolbox_native::settings::Bank>>) -> Option<Self> {
        let source = toolbox_native::test_env::reference_dir()?;
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        // Achievement Tracker itself gets no settings file, like in an old Toolbox folder.
        for (id, settings) in [
            ("command", command_settings()),
            ("fps-utils", json!({"version":19,"data":toolbox_native::fps::settings::defaults()})),
        ] {
            fs::create_dir_all(root.join("modules").join(id)).unwrap();
            fs::write(root.join("modules").join(id).join("config.json"), settings.to_string()).unwrap();
        }
        if modules.contains(&"fps-utils") {
            copy_fps_data(&source, root);
        }
        let asked = Arc::new(std::sync::Mutex::new(Vec::<Value>::new()));
        let questions = asked.clone();
        let time = Arc::new(AtomicU64::new(10_000));
        let clock = |start: u64| {
            let time = time.clone();
            move || start + time.load(Ordering::Acquire)
        };
        let broker = toolbox_native::query::Broker::new(
            Arc::new(move |_, _, question| {
                questions.lock().unwrap().push(question);
                Ok(())
            }),
            Arc::new(clock(0)),
        );
        let data = toolbox_native::client_data::ClientData::start(1, 100, broker.clone()).unwrap();
        loop {
            let Some(question) = asked.lock().unwrap().pop() else { break };
            let rows = if question["query"] == "/UserData/Template/" {
                json!([{"attributes":{"id":10101,"class":"warrior","race":"human","gender":"male"}}])
            } else {
                json!([])
            };
            broker.receive(1, json!({"id":question["id"],"success":true,"data":rows})).unwrap();
            data.poll().unwrap();
        }
        let bank = bank.unwrap_or_else(|| toolbox_native::settings::Bank::new(root));
        let services = client_services(broker.clone(), data, bank.clone());
        let modules = ["command", "tera-game-state"].iter().chain(modules).map(|id| module(id)).collect();
        let config = profile(modules);
        let s = ModSession::with_clock_services(
            root,
            &config,
            connection(&source),
            Arc::new(|_| Ok(())),
            "eme",
            "live",
            Arc::new(clock(0)),
            Arc::new(clock(1_700_000_000_000)),
            services,
        )
        .unwrap();
        let mut game = Self { s, time, bank, broker, asked, _root: temp };
        game.login("Me");
        Some(game)
    }
    fn screens(&self) -> toolbox_native::frontend::ModScreens {
        toolbox_native::frontend::ModScreens::of(&self.bank, self._root.path())
    }
    /// Whether the game gets the packet.
    fn packet(&mut self, name: &str, version: u32, value: Value, fake: bool) -> bool {
        let d = &mut self.s.connection().dispatch;
        let fields = toolbox_native::packet::event(d, name, version, &value).unwrap();
        let raw = d.write_packet_bytes(name, Some(version), &fields).unwrap();
        let sent = d.handle(raw.clone(), true, fake).unwrap();
        assert!(sent.as_ref().is_none_or(|sent| *sent == raw), "{name} was changed");
        sent.is_some()
    }
    fn login(&mut self, name: &str) {
        self.packet("S_LOGIN", 14, json!({"gameId":1,"playerId":77,"name":name,"templateId":10101,"alive":true}), false);
        self.packet("S_LOAD_TOPO", 3, json!({"zone":7031}), false);
        self.packet("S_SPAWN_ME", 3, json!({"gameId":1,"alive":true}), false);
        self.s.tick().unwrap();
        // The Toolbox chat channel opens two seconds later.
        self.time.fetch_add(2000, Ordering::AcqRel);
        self.s.tick().unwrap();
        self.shown();
    }
    fn send(&mut self, achievements: &[(i32, &[(i32, i32)])]) -> bool {
        let achievements: Vec<_> = achievements
            .iter()
            .map(|(id, amounts)| {
                let requirements: Vec<_> = amounts.iter().map(|(index, amount)| json!({"index":index,"amount":amount})).collect();
                json!({"id":id,"requirements":requirements})
            })
            .collect();
        let passed = self.packet("S_UPDATE_ACHIEVEMENT_PROGRESS", 1, json!({"achievements":achievements}), false);
        // A message never goes out before the update itself.
        assert!(self.s.connection().dispatch.emitted_packets.is_empty());
        passed
    }
    /// The game sends an update. Returns what the player sees.
    fn update(&mut self, achievements: &[(i32, &[(i32, i32)])]) -> Vec<String> {
        assert!(self.send(achievements));
        self.s.tick().unwrap();
        self.shown()
    }
    fn shown(&mut self) -> Vec<String> {
        let d = &mut self.s.connection().dispatch;
        let mut shown = Vec::new();
        for packet in std::mem::take(&mut d.emitted_packets) {
            let name = d.name_for_opcode(packet.opcode).unwrap().to_owned();
            let mut read = |name: &str, version| {
                toolbox_native::game_model::packet(&d.parse_packet(name, Some(version), &packet.data).unwrap())
            };
            match name.as_str() {
                "S_DUNGEON_EVENT_MESSAGE" => {
                    let event = read("S_DUNGEON_EVENT_MESSAGE", 2);
                    assert_eq!((&event["type"], &event["chat"], &event["channel"]), (&json!(33), &json!(false), &json!(0)));
                    shown.push(format!("screen: {}", event["message"].as_str().unwrap()));
                }
                "S_PRIVATE_CHAT" => {
                    let event = read("S_PRIVATE_CHAT", 1);
                    shown.push(format!("chat: {}", event["message"].as_str().unwrap()));
                }
                _ => {}
            }
        }
        shown
    }
    fn questions(&self) -> Vec<Value> {
        std::mem::take(&mut *self.asked.lock().unwrap())
    }
    /// The one open question.
    fn question(&self) -> Value {
        let mut questions = self.questions();
        assert_eq!(questions.len(), 1, "{questions:?}");
        questions.remove(0)
    }
    fn reply(&mut self, question: &Value, answer: Value) -> Vec<String> {
        let mut answer = answer;
        answer["id"] = question["id"].clone();
        assert!(self.broker.receive(1, answer).unwrap());
        self.s.tick().unwrap();
        self.shown()
    }
    /// Answers with what the game knows.
    fn answer(&mut self, question: &Value) -> Vec<String> {
        let condition = |data: Value| json!({"name":"Condition","attributes":data,"children":[]});
        let known = if question["query"] == "/AchievementList/Achievement@id=?/" {
            vec![
                json!({"name":"Achievement","attributes":{"id":7,"name":"@Achievement:1","grade":1},"children":[
                    condition(json!({"id":1,"max":10,"string":"@Achievement:2","templateId":5,"type":"kill"})),
                    condition(json!({"id":2,"max":5,"string":"@Achievement:3","templateId":5})),
                    condition(json!({"id":3,"max":5,"templateId":5})),
                    condition(json!({"id":4,"max":5,"string":"@Achievement:2","templateId":5,"type":"check"})),
                    {"name":"RewardList","attributes":{},"children":[]},
                ]}),
                json!({"name":"Achievement","attributes":{"id":8,"name":"@Achievement:4"},"children":[
                    condition(json!({"id":1,"max":3,"string":"@Achievement:5","templateId":5})),
                ]}),
                json!({"name":"Achievement","attributes":{"id":10,"name":"Secret"},"children":[]}),
            ]
        } else {
            assert_eq!(question["query"], "/StrSheet_Achievement/String@id=?/");
            [(1, "Slayer"), (2, "Kill monsters"), (3, "Kill bosses"), (4, "Explorer"), (5, "Visit towns")]
                .map(|(id, text)| json!({"name":"String","attributes":{"id":id,"string":text}}))
                .into()
        };
        let ids = question["arguments"][0].as_array().unwrap();
        let rows: Vec<_> = known.into_iter().filter(|row| ids.contains(&row["attributes"]["id"])).collect();
        self.reply(question, json!({"success":true,"data":rows}))
    }
    fn answer_all(&mut self) -> Vec<String> {
        let mut shown = Vec::new();
        loop {
            let questions = self.questions();
            if questions.is_empty() {
                return shown;
            }
            for question in questions {
                shown.extend(self.answer(&question));
            }
        }
    }
    /// The same call the settings page and My Mods make while Toolbox runs.
    fn set(&mut self, key: &str, on: bool) {
        self.bank.get("achievement-tracker").unwrap().change(key, json!(on), true).unwrap();
        self.s.tick().unwrap();
    }
    fn quiet(&self) {
        assert!(self.s.runtime_errors().is_empty(), "{:?}", self.s.runtime_errors());
        assert!(self.s.logs().is_empty(), "{:?}", self.s.logs());
    }
}
/// A message on the screen and the same one in the Toolbox chat channel.
fn both(text: &str) -> [String; 2] {
    [format!("screen: {text}"), format!("chat: [achievement-tracker] {text}")]
}
const NO_MESSAGE: [&str; 0] = [];

#[test]
fn achievement_steps_are_shown_from_the_second_update_on() {
    let Some(mut game) = Achievements::new(&["achievement-tracker"]) else { return };
    assert_eq!(game.update(&[(7, &[(1, 3), (2, 1), (3, 1), (4, 1)]), (8, &[(1, 1)])]), NO_MESSAGE);
    let question = game.question();
    assert_eq!(
        [&question["query"], &question["arguments"], &question["findall"], &question["children"], &question["attributeFilter"]],
        [&json!("/AchievementList/Achievement@id=?/"), &json!([[7, 8]]), &json!(true), &json!(true), &Value::Null]
    );
    assert_eq!(game.answer(&question), NO_MESSAGE);
    let question = game.question();
    assert_eq!(
        [&question["query"], &question["arguments"], &question["findall"]],
        [&json!("/StrSheet_Achievement/String@id=?/"), &json!([[1, 2, 3, 4, 5]]), &json!(true)]
    );
    assert_eq!(game.answer(&question), NO_MESSAGE, "The first update is only remembered");

    // Every requirement that went up gets its own message, in the order of the update.
    // Requirement 3 has no text in the game: the original shows "undefined" then.
    // Requirement 4 is a check and 5 is unknown: never shown.
    assert_eq!(
        game.update(&[(8, &[(1, 2)]), (7, &[(4, 2), (2, 5), (3, 2), (1, 4), (5, 9)])]),
        [
            both("Explorer: Visit towns (2/3)"),
            both("Slayer: Kill bosses (5/5)"),
            both("Slayer: undefined (2/5)"),
            both("Slayer: Kill monsters (4/10)"),
        ]
        .concat()
    );
    assert_eq!(game.update(&[(7, &[(1, 4)])]), NO_MESSAGE, "Nothing changed");
    assert_eq!(game.update(&[(7, &[(1, 11)])]), NO_MESSAGE, "Past the goal");
    assert_eq!(game.update(&[(7, &[(1, 2)])]), NO_MESSAGE, "Started over");
    assert_eq!(game.update(&[(7, &[(1, 3), (2, 6)])]), both("Slayer: Kill monsters (3/10)"));
    // The same achievement twice in one update.
    assert_eq!(game.update(&[(7, &[(1, 5)]), (7, &[(1, 6)])]), [both("Slayer: Kill monsters (5/10)"), both("Slayer: Kill monsters (6/10)")].concat());
    assert_eq!(game.update(&[]), NO_MESSAGE);
    assert!(game.questions().is_empty(), "Everything is asked for once");

    // Only updates that really come from the server count, unless another mod blocked them first.
    let fields = json!({"achievements":[{"id":7,"requirements":[{"index":1,"amount":7}]}]});
    assert!(game.packet("S_UPDATE_ACHIEVEMENT_PROGRESS", 1, fields.clone(), true));
    game.s.tick().unwrap();
    assert_eq!(game.shown(), NO_MESSAGE);
    let first = toolbox_core::HookOptions { order: -1.0, ..Default::default() };
    let block = |_: &mut toolbox_core::Dispatch, _: u16, _: &[u8], _: bool, _: bool, _: &toolbox_core::EventMetadata| toolbox_core::RawHookOutcome::Silenced;
    game.s.connection().dispatch.hook_raw("blocker", "S_UPDATE_ACHIEVEMENT_PROGRESS", first, block).unwrap();
    assert!(!game.packet("S_UPDATE_ACHIEVEMENT_PROGRESS", 1, fields, false));
    game.s.tick().unwrap();
    assert_eq!(game.shown(), NO_MESSAGE);
    game.s.connection().dispatch.unhook_module("blocker");
    assert_eq!(game.update(&[(7, &[(1, 7)])]), both("Slayer: Kill monsters (7/10)"));
    game.quiet();
}

#[test]
fn achievement_progress_is_kept_for_each_character_name() {
    let Some(mut game) = Achievements::new(&["achievement-tracker"]) else { return };
    game.update(&[(7, &[(1, 1)])]);
    game.answer_all();
    game.packet("S_RETURN_TO_LOBBY", 1, json!({}), false);
    game.login("Other");
    assert_eq!(game.update(&[(7, &[(1, 5)])]), NO_MESSAGE);
    assert_eq!(game.update(&[(7, &[(1, 6)])]), both("Slayer: Kill monsters (6/10)"));
    game.packet("S_RETURN_TO_LOBBY", 1, json!({}), false);
    game.login("Me");
    assert_eq!(game.update(&[(7, &[(1, 2)])]), both("Slayer: Kill monsters (2/10)"));
    // The name counts, so a new name starts new.
    game.packet("S_USER_CHANGE_NAME", 1, json!({"gameId":1,"name":"Renamed"}), false);
    assert_eq!(game.update(&[(7, &[(1, 3)])]), NO_MESSAGE);
    assert_eq!(game.update(&[(7, &[(1, 4)])]), both("Slayer: Kill monsters (4/10)"));

    // The name is read when the answers are in, not when the update came.
    assert_eq!(game.update(&[(8, &[(1, 1)])]), NO_MESSAGE);
    game.packet("S_RETURN_TO_LOBBY", 1, json!({}), false);
    game.login("Me");
    assert_eq!(game.answer_all(), NO_MESSAGE);
    assert_eq!(game.update(&[(8, &[(1, 2)])]), both("Explorer: Visit towns (2/3)"));
    // In the character list there is no name. That counts as a name of its own.
    game.packet("S_RETURN_TO_LOBBY", 1, json!({}), false);
    assert_eq!(game.update(&[(8, &[(1, 1)])]), NO_MESSAGE);
    assert_eq!(game.update(&[(8, &[(1, 2)])]), both("Explorer: Visit towns (2/3)"));
    game.quiet();
}

#[test]
fn achievement_updates_wait_only_for_their_own_answers() {
    let Some(mut game) = Achievements::new(&["achievement-tracker"]) else { return };
    game.update(&[(8, &[(1, 0)])]);
    game.answer_all();
    // The first update waits for 7. The second one knows everything and overtakes it.
    assert_eq!(game.update(&[(7, &[(1, 1)]), (8, &[(1, 1)])]), NO_MESSAGE);
    assert_eq!(game.update(&[(8, &[(1, 2)])]), both("Explorer: Visit towns (2/3)"));
    // The late one puts the older amount back without a message, so the next update tells it again.
    assert_eq!(game.answer_all(), NO_MESSAGE);
    assert_eq!(game.update(&[(8, &[(1, 2)])]), both("Explorer: Visit towns (2/3)"));
    assert_eq!(game.update(&[(7, &[(1, 2)])]), both("Slayer: Kill monsters (2/10)"));

    // Two quick updates about the same new achievement each ask, and stay in order.
    let Some(mut game) = Achievements::new(&["achievement-tracker"]) else { return };
    assert_eq!(game.update(&[(7, &[(1, 1)])]), NO_MESSAGE);
    assert_eq!(game.update(&[(7, &[(1, 2)])]), NO_MESSAGE);
    let questions = game.questions();
    assert_eq!(questions.len(), 2);
    assert_eq!(game.answer(&questions[0]), NO_MESSAGE);
    assert_eq!(game.answer(&questions[1]), NO_MESSAGE);
    let questions = game.questions();
    assert_eq!(questions.len(), 2);
    assert_eq!(game.answer(&questions[0]), NO_MESSAGE);
    assert_eq!(game.answer(&questions[1]), both("Slayer: Kill monsters (2/10)"));
    game.quiet();
}

#[test]
fn achievement_lookups_that_fail_stay_quiet_and_are_tried_again() {
    let Some(mut game) = Achievements::new(&["achievement-tracker"]) else { return };
    // An error, an empty answer and no answer at all: the update is forgotten.
    for (amount, answer) in [(1, json!({"success":false,"error":"busy"})), (2, json!({"success":true,"data":null}))] {
        assert_eq!(game.update(&[(7, &[(1, amount)])]), NO_MESSAGE);
        let question = game.question();
        assert_eq!(game.reply(&question, answer), NO_MESSAGE);
    }
    assert_eq!(game.update(&[(7, &[(1, 3)])]), NO_MESSAGE);
    let late = game.question();
    game.time.fetch_add(30_000, Ordering::AcqRel);
    game.broker.expire();
    game.s.tick().unwrap();
    assert!(!game.broker.receive(1, json!({"id":late["id"],"success":true,"data":[]})).unwrap());
    // The same for the texts. What is known by then is not asked for again.
    assert_eq!(game.update(&[(7, &[(1, 4)])]), NO_MESSAGE);
    let question = game.question();
    game.answer(&question);
    let question = game.question();
    assert_eq!(game.reply(&question, json!({"success":false})), NO_MESSAGE);
    assert_eq!(game.update(&[(7, &[(1, 5)])]), NO_MESSAGE);
    let question = game.question();
    assert_eq!(question["query"], "/StrSheet_Achievement/String@id=?/");
    assert_eq!(game.answer(&question), NO_MESSAGE, "None of the earlier updates were remembered");
    assert_eq!(game.update(&[(7, &[(1, 6)])]), both("Slayer: Kill monsters (6/10)"));

    // An achievement the game does not know is remembered without a message.
    assert_eq!(game.update(&[(9, &[(1, 1)]), (7, &[(1, 7)])]), NO_MESSAGE);
    assert_eq!(game.answer_all(), both("Slayer: Kill monsters (7/10)"));
    assert_eq!(game.update(&[(9, &[(1, 2)]), (7, &[(1, 8)])]), both("Slayer: Kill monsters (8/10)"));
    // One with an unreadable name: the whole update is ignored, every time.
    assert_eq!(game.update(&[(7, &[(1, 9)]), (10, &[(1, 1)])]), NO_MESSAGE);
    assert_eq!(game.answer_all(), NO_MESSAGE);
    assert_eq!(game.update(&[(7, &[(1, 9)]), (10, &[(1, 2)])]), NO_MESSAGE);
    assert_eq!(game.update(&[(7, &[(1, 9)])]), both("Slayer: Kill monsters (9/10)"));
    // Both are only asked for once.
    assert!(game.questions().is_empty());
    game.quiet();
}

#[test]
fn many_achievements_at_once_stay_light() {
    let Some(mut game) = Achievements::new(&["achievement-tracker"]) else { return };
    // One very long list, close to the largest packet there can be.
    let long: Vec<(i32, &[(i32, i32)])> = (1000..1900).map(|id| (id, &[(1, 1), (2, 1), (3, 1)][..])).collect();
    assert_eq!(game.update(&long), NO_MESSAGE);
    let mut asked = 0;
    loop {
        let questions = game.questions();
        let [question] = &questions[..] else { break };
        asked += 1;
        assert_eq!(game.answer(question), NO_MESSAGE);
    }
    assert_eq!(asked, 3, "900 achievements in parts of 400");

    // Many updates before the game answers: never more than eight open questions.
    for id in 1..=200 {
        assert_eq!(game.update(&[(id, &[(1, 1)])]), NO_MESSAGE);
    }
    let first = game.questions();
    assert_eq!(first.len(), 8);
    game.s.tick().unwrap();
    assert!(game.questions().is_empty());
    for question in first {
        game.answer(&question);
    }
    assert_eq!(game.answer_all(), NO_MESSAGE);
    // None of them got lost.
    assert_eq!(game.update(&[(7, &[(1, 2)]), (8, &[(1, 2)])]), [both("Slayer: Kill monsters (2/10)"), both("Explorer: Visit towns (2/3)")].concat());

    // A game that never answers cannot pile anything up, and it recovers.
    for id in 3000..4000 {
        game.update(&[(id, &[(1, 1)])]);
    }
    assert_eq!(game.questions().len(), 8);
    assert_eq!(game.broker.pending(), 8);
    for _ in 0..40 {
        game.time.fetch_add(30_000, Ordering::AcqRel);
        game.broker.expire();
        game.s.tick().unwrap();
        assert!(game.questions().len() <= 8);
    }
    assert_eq!(game.broker.pending(), 0);
    assert_eq!(game.update(&[(7, &[(1, 3)])]), both("Slayer: Kill monsters (3/10)"));
    game.quiet();
}

#[test]
fn achievement_memory_survives_a_reload_but_not_an_unload() {
    let Some(mut game) = Achievements::new(&["achievement-tracker"]) else { return };
    game.update(&[(7, &[(1, 1)])]);
    game.answer_all();
    assert!(game.s.execute("toolbox reload achievement-tracker").unwrap());
    game.s.tick().unwrap();
    game.shown();
    assert_eq!(game.update(&[(7, &[(1, 2)])]), both("Slayer: Kill monsters (2/10)"));
    // An update that is still being looked up is finished after the reload.
    assert_eq!(game.update(&[(7, &[(1, 3)]), (8, &[(1, 1)])]), NO_MESSAGE);
    game.questions();
    assert!(game.s.execute("toolbox reload achievement-tracker").unwrap());
    game.s.tick().unwrap();
    game.shown();
    assert_eq!(game.answer_all(), both("Slayer: Kill monsters (3/10)"));
    assert_eq!(game.update(&[(8, &[(1, 2)])]), both("Explorer: Visit towns (2/3)"));

    assert!(game.s.execute("toolbox unload achievement-tracker").unwrap());
    assert_eq!(game.broker.pending(), 0);
    game.shown();
    assert_eq!(game.update(&[(7, &[(1, 4)])]), NO_MESSAGE);
    assert!(game.s.execute("toolbox load achievement-tracker").unwrap());
    game.shown();
    assert_eq!(game.update(&[(7, &[(1, 5)])]), NO_MESSAGE);
    assert_eq!(game.answer_all(), NO_MESSAGE);
    assert_eq!(game.update(&[(7, &[(1, 6)])]), both("Slayer: Kill monsters (6/10)"));
    assert!(game.s.runtime_errors().is_empty(), "{:?}", game.s.runtime_errors());
}

#[test]
fn achievement_tracker_page_changes_apply_to_the_next_message() {
    let Some(mut game) = Achievements::new(&["achievement-tracker"]) else { return };
    game.update(&[(7, &[(1, 1)])]);
    game.answer_all();
    let [screen, chat] = both("Slayer: Kill monsters (2/10)");
    assert_eq!(game.update(&[(7, &[(1, 2)])]), [screen, chat], "Both are on without a settings file");
    game.set("screen", false);
    assert_eq!(game.update(&[(7, &[(1, 3)])]), both("Slayer: Kill monsters (3/10)")[1..]);
    // With both off nothing is shown, but steps are still remembered.
    game.set("chat", false);
    assert_eq!(game.update(&[(7, &[(1, 4)])]), NO_MESSAGE);
    game.set("screen", true);
    assert_eq!(game.update(&[(7, &[(1, 4)])]), NO_MESSAGE);
    assert_eq!(game.update(&[(7, &[(1, 5)])]), both("Slayer: Kill monsters (5/10)")[..1]);
    game.set("chat", true);

    // Off: it does nothing, and what was still being looked up is gone.
    game.update(&[(7, &[(1, 6)]), (8, &[(1, 1)])]);
    let question = game.question();
    game.set("enabled", false);
    assert_eq!(game.broker.pending(), 0);
    assert!(!game.broker.receive(1, json!({"id":question["id"],"success":true,"data":[]})).unwrap());
    assert_eq!(game.update(&[(7, &[(1, 7)]), (9, &[(1, 1)])]), NO_MESSAGE);
    assert!(game.questions().is_empty());
    // On again: like a fresh start, the first update is only remembered.
    game.set("enabled", true);
    assert_eq!(game.update(&[(7, &[(1, 8)])]), NO_MESSAGE);
    assert_eq!(game.answer_all(), NO_MESSAGE);
    assert_eq!(game.update(&[(7, &[(1, 9)])]), both("Slayer: Kill monsters (9/10)"));
    game.quiet();
    let saved = fs::read(game._root.path().join("modules/achievement-tracker/config.json")).unwrap();
    let saved: Value = serde_json::from_slice(&saved).unwrap();
    assert_eq!(saved, json!({"version":1.0,"data":{"enabled":true,"screen":true,"chat":true}}));
}

#[test]
fn achievement_tracker_still_sees_updates_that_fps_utils_hides() {
    // Fps Utils comes last in the original too, whichever of the two is loaded first.
    for modules in [["achievement-tracker", "fps-utils"], ["fps-utils", "achievement-tracker"]] {
        let Some(mut game) = Achievements::new(&modules) else { return };
        // Fps Utils lets the first two updates after a login through.
        assert!(game.send(&[(7, &[(1, 1)]), (8, &[])]));
        game.s.tick().unwrap();
        game.answer_all();
        assert!(game.send(&[(7, &[(1, 2)]), (8, &[])]));
        game.s.tick().unwrap();
        assert_eq!(game.shown(), both("Slayer: Kill monsters (2/10)"));
        // From then on it hides updates like this one from the game.
        assert!(!game.send(&[(7, &[(1, 3)]), (8, &[])]));
        game.s.tick().unwrap();
        assert_eq!(game.shown(), both("Slayer: Kill monsters (3/10)"), "{modules:?}");
        assert!(game.s.runtime_errors().is_empty(), "{:?}", game.s.runtime_errors());
    }
}

#[test]
fn achievement_tracker_settings_fill_in_what_is_missing() {
    let temp = tempfile::tempdir().unwrap();
    let file = temp.path().join("config.json");
    let load = || toolbox_native::settings::Settings::load(&file, "achievement-tracker");
    let all = |enabled: bool, screen: bool| json!({"enabled":enabled,"screen":screen,"chat":true});
    assert_eq!(load().unwrap().data(), all(true, true));
    assert!(!file.exists());
    for (saved, expected) in [
        (json!({"version":1,"data":{"enabled":false,"screen":false,"chat":true}}), all(false, false)),
        (json!({"version":1,"data":{"enabled":false}}), all(false, true)),
        (json!({"version":1,"data":{}}), all(true, true)),
        (json!({"enabled":false}), all(false, true)),
        (json!({}), all(true, true)),
    ] {
        fs::write(&file, saved.to_string()).unwrap();
        assert_eq!(load().unwrap().data(), expected, "{saved}");
    }
}

const DEATHS: &str = "party-deaths-notifier";
/// In a party with a lancer, a priest, an archer and a brawler, with the original's switches on.
fn deaths() -> Option<Achievements> {
    let mut game = Achievements::new(&[DEATHS])?;
    let settings = game.bank.get(DEATHS).unwrap();
    assert_eq!(settings.data()["enabled"], false, "Off until someone turns it on");
    settings.change("enabled", json!(true), true).unwrap();
    party(&mut game);
    Some(game)
}
fn party(game: &mut Achievements) {
    let member = |player: u32, class: u32| json!({"serverId":2,"playerId":player,"gameId":100 + player,"class":class,"name":format!("P{player}")});
    packet(&mut game.s, "S_PARTY_MEMBER_LIST", 7, json!({"members":[member(1, 1), member(2, 6), member(3, 5), member(4, 10), member(5, 7)]}));
    assert_eq!(beams(game), NO_MESSAGE);
}
/// The beams that came and went, and the chat messages, in order.
fn beams(game: &mut Achievements) -> Vec<String> {
    let d = &mut game.s.connection().dispatch;
    let mut seen = Vec::new();
    for sent in std::mem::take(&mut d.emitted_packets) {
        let name = d.name_for_opcode(sent.opcode).unwrap().to_owned();
        let mut read = |version| toolbox_native::game_model::packet(&d.parse_packet(&name, Some(version), &sent.data).unwrap());
        // The upper half is the server, the lower half the player.
        let who = |event: &serde_json::Map<String, Value>| {
            let id = event["gameId"].as_u64().unwrap();
            assert_eq!(id >> 32, 2);
            id as u32
        };
        seen.push(match name.as_str() {
            "S_SPAWN_DROPITEM" => {
                let event = read(9);
                let rest = ["amount", "expiry", "owners", "explode", "masterwork", "enchant", "source", "debug", "autoLoot", "ownerName"].map(|key| event[key].clone());
                assert_eq!(json!(rest), json!([1, 99999, [77], false, false, 0, 0, false, false, ""]));
                format!("beam {} item {} at {}", who(&event), event["item"], event["loc"])
            }
            "S_DESPAWN_DROPITEM" => format!("gone {}", who(&read(4))),
            "S_PRIVATE_CHAT" => read(1)["message"].as_str().unwrap().to_owned(),
            _ => continue,
        });
    }
    seen
}
/// What the player sees after one packet from the game.
fn seen(game: &mut Achievements, name: &str, version: u32, value: Value) -> Vec<String> {
    assert!(packet(&mut game.s, name, version, value), "{name}");
    beams(game)
}
fn dies(game: &mut Achievements, player: u32) -> Vec<String> {
    seen(game, "S_DEAD_LOCATION", 2, json!({"gameId":100 + player,"loc":{"x":10,"y":20,"z":300}}))
}
fn said(game: &mut Achievements, command: &str) -> Vec<String> {
    assert!(game.s.execute(command).unwrap());
    game.s.tick().unwrap();
    beams(game)
}
fn a_beam(player: u32, item: u32) -> String {
    format!(r#"beam {player} item {item} at {{"x":10.0,"y":20.0,"z":265.0}}"#)
}

#[test]
fn a_beam_shows_where_a_party_member_died() {
    let Some(mut game) = deaths() else { return };
    // Tanks, healers and everyone else have their own beam.
    for (player, item) in [(1, 88704), (2, 88873), (3, 88874), (4, 88704), (5, 88873)] {
        assert_eq!(dies(&mut game, player), [a_beam(player, item)]);
    }
    assert_eq!(dies(&mut game, 9), NO_MESSAGE, "Not in the party");
    // Dead again, or seen dead again: the beam moves.
    assert_eq!(dies(&mut game, 3), ["gone 3".into(), a_beam(3, 88874)]);
    let user = |player: u32, alive: bool| json!({"serverId":2,"playerId":player,"gameId":100 + player,"alive":alive,"loc":{"x":10,"y":20,"z":300}});
    assert_eq!(seen(&mut game, "S_SPAWN_USER", 16, user(2, false)), ["gone 2".into(), a_beam(2, 88873)]);
    assert_eq!(seen(&mut game, "S_SPAWN_USER", 16, user(2, true)), NO_MESSAGE);
    assert_eq!(seen(&mut game, "S_SPAWN_USER", 16, user(9, false)), NO_MESSAGE);
    // The game gave this member a new ID. The beam belongs to the player.
    let mut moved = user(1, false);
    moved["gameId"] = json!(555);
    assert_eq!(seen(&mut game, "S_SPAWN_USER", 16, moved), ["gone 1".into(), a_beam(1, 88704)]);
    game.quiet();
}

#[test]
fn a_beam_goes_away_with_the_reason_for_it() {
    let Some(mut game) = deaths() else { return };
    let stats = |player: u32, alive: u8| json!({"serverId":2,"playerId":player,"alive":alive});
    dies(&mut game, 1);
    assert_eq!(seen(&mut game, "S_PARTY_MEMBER_STAT_UPDATE", 3, stats(1, 0)), NO_MESSAGE);
    assert_eq!(seen(&mut game, "S_PARTY_MEMBER_STAT_UPDATE", 3, stats(2, 1)), NO_MESSAGE);
    assert_eq!(seen(&mut game, "S_PARTY_MEMBER_STAT_UPDATE", 3, stats(1, 1)), ["gone 1"]);
    assert_eq!(seen(&mut game, "S_PARTY_MEMBER_STAT_UPDATE", 3, stats(1, 1)), NO_MESSAGE, "Only once");

    // Type 1 is only out of view: that beam is the one worth seeing.
    dies(&mut game, 1);
    assert_eq!(seen(&mut game, "S_DESPAWN_USER", 3, json!({"gameId":101,"type":1})), NO_MESSAGE);
    assert_eq!(seen(&mut game, "S_DESPAWN_USER", 3, json!({"gameId":999,"type":0})), NO_MESSAGE);
    assert_eq!(seen(&mut game, "S_DESPAWN_USER", 3, json!({"gameId":101,"type":0})), ["gone 1"]);

    for (name, version) in [("S_LEAVE_PARTY_MEMBER", 2), ("S_BAN_PARTY_MEMBER", 1)] {
        dies(&mut game, 1);
        dies(&mut game, 2);
        assert_eq!(seen(&mut game, name, version, json!({"serverId":2,"playerId":2,"name":"P2"})), ["gone 2"]);
        assert_eq!(dies(&mut game, 2), NO_MESSAGE, "No longer in the party");
        assert_eq!(seen(&mut game, "S_LEAVE_PARTY", 1, json!({})), ["gone 1"]);
        assert_eq!(dies(&mut game, 1), NO_MESSAGE);
        party(&mut game);
    }
    for (name, version, value) in [("S_LOAD_TOPO", 3, json!({"zone":7032})), ("S_RETURN_TO_LOBBY", 1, json!({}))] {
        dies(&mut game, 3);
        dies(&mut game, 1);
        assert_eq!(seen(&mut game, name, version, value), ["gone 3", "gone 1"], "{name}");
        party(&mut game);
    }
    game.quiet();
}

#[test]
fn a_beam_cannot_be_picked_up() {
    let Some(mut game) = deaths() else { return };
    dies(&mut game, 1);
    let beam = (2u64 << 32) | 1;
    let mut loot = |id: u64| packet(&mut game.s, "C_TRY_LOOT_DROPITEM", 4, json!({"gameId":id}));
    assert!(!loot(beam));
    assert!(loot(beam + 1), "Real items can");
    // Not even by another mod.
    let dispatch = &mut game.s.connection().dispatch;
    assert!(!toolbox_native::packet::send(dispatch, "C_TRY_LOOT_DROPITEM", 4, json!({"gameId":beam})).unwrap());
    game.quiet();
}

#[test]
fn pdn_commands_answer_like_the_original() {
    let Some(mut game) = deaths() else { return };
    dies(&mut game, 1);
    // Off only stops new beams. The one that is there still goes away by itself.
    assert_eq!(said(&mut game, "pdn"), ["[PDN] Marking new targets were disabled"]);
    assert_eq!(dies(&mut game, 1), NO_MESSAGE);
    assert_eq!(dies(&mut game, 2), NO_MESSAGE);
    assert_eq!(seen(&mut game, "S_PARTY_MEMBER_STAT_UPDATE", 3, json!({"serverId":2,"playerId":1,"alive":1})), ["gone 1"]);
    assert_eq!(said(&mut game, "PDN"), ["[PDN] Marking new targets were enabled"]);
    assert_eq!(said(&mut game, "pdn Class"), ["[PDN] Class based beams were disabled"]);
    assert_eq!(dies(&mut game, 1), [a_beam(1, 88874)]);
    let file = game._root.path().join("modules/party-deaths-notifier/settings/settings.json");
    let saved: Value = serde_json::from_slice(&fs::read(file).unwrap()).unwrap();
    assert_eq!(saved, json!({"version":1.0,"data":{"enabled":true,"classBasedBeams":false,"beamsStyle":{"tank":88704,"healer":88873,"default":88874}}}));
    assert_eq!(said(&mut game, "pdn class"), ["[PDN] Class based beams were enabled"]);
    assert_eq!(dies(&mut game, 2), [a_beam(2, 88873)]);
    assert_eq!(said(&mut game, "pdn clear"), ["gone 1", "gone 2", "[PDN] All beams were forcefully removed!"]);
    assert_eq!(said(&mut game, "pdn clear"), ["[PDN] All beams were forcefully removed!"]);
    assert_eq!(said(&mut game, "pdn something"), NO_MESSAGE);

    // A reload does not forget the beams that are on the screen.
    dies(&mut game, 3);
    assert!(game.s.execute(&format!("toolbox reload {DEATHS}")).unwrap());
    beams(&mut game);
    assert_eq!(said(&mut game, "pdn clear"), ["gone 3", "[PDN] All beams were forcefully removed!"]);
}

#[test]
fn party_deaths_settings_keep_what_someone_chose() {
    let temp = tempfile::tempdir().unwrap();
    let file = temp.path().join("settings.json");
    let load = || toolbox_native::settings::Settings::load(&file, DEATHS).unwrap().data();
    let shipped: Value = serde_json::from_str(include_str!("../../release/modules/party-deaths-notifier/settings/settings.json")).unwrap();
    assert_eq!(load(), shipped["data"]);
    let mine = json!({"enabled":true,"classBasedBeams":false,"beamsStyle":{"tank":1,"healer":2,"default":3}});
    for saved in [json!({"version":1,"data":mine}), mine.clone()] {
        fs::write(&file, saved.to_string()).unwrap();
        assert_eq!(load(), mine);
    }
    // A file from before there were versions gets what it doesn't have.
    fs::write(&file, r#"{"enabled":true}"#).unwrap();
    assert_eq!(load(), json!({"enabled":true,"classBasedBeams":true,"beamsStyle":shipped["data"]["beamsStyle"]}));
}

const SWAPPER: &str = toolbox_native::emulator_swapper::ID;
use toolbox_native::emulator_swapper::{NGSP, PING_REMOVER};

/// Games that share one Toolbox, with the real skill tables of Ping Remover.
struct EmulatorGames {
    root: tempfile::TempDir,
    source: std::path::PathBuf,
    bank: Arc<toolbox_native::settings::Bank>,
    broker: Arc<toolbox_native::query::Broker>,
    asked: Arc<std::sync::Mutex<Vec<Value>>>,
    time: Arc<AtomicU64>,
    /// The emulator that is on in the mod list.
    listed: &'static str,
}
impl EmulatorGames {
    /// `swapper` holds its settings, if it is installed.
    fn new(listed: &'static str, swapper: Option<Value>) -> Option<Self> {
        let source = toolbox_native::test_env::reference_dir()?;
        let installed = toolbox_native::test_env::release_path("modules/ping-remover-legacy")?;
        let root = tempfile::tempdir().unwrap();
        fn copy_tree(from: &std::path::Path, to: &std::path::Path) {
            fs::create_dir_all(to).unwrap();
            for entry in fs::read_dir(from).unwrap().map(Result::unwrap) {
                let to = to.join(entry.file_name());
                if entry.file_type().unwrap().is_dir() {
                    copy_tree(&entry.path(), &to);
                } else {
                    fs::copy(entry.path(), &to).unwrap();
                }
            }
        }
        copy_tree(&installed.join("skills"), &root.path().join("modules/ping-remover-legacy/skills"));
        fs::copy(installed.join("skills.json"), root.path().join("modules/ping-remover-legacy/skills.json")).unwrap();
        let asked = Arc::new(std::sync::Mutex::new(Vec::new()));
        let sent = asked.clone();
        let broker = toolbox_native::query::Broker::new(
            Arc::new(move |_, _, payload| {
                sent.lock().unwrap().push(payload);
                Ok(())
            }),
            Arc::new(|| 0),
        );
        let games = Self {
            source,
            bank: toolbox_native::settings::Bank::new(root.path()),
            root,
            broker,
            asked,
            time: Arc::new(AtomicU64::new(0)),
            listed,
        };
        games.write("command", command_settings());
        // The one that is off in My Mods has its own switch off as well.
        let release = |id: &str| -> Value {
            let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../release/modules").join(id).join("config.json");
            serde_json::from_slice(&fs::read(path).unwrap()).unwrap()
        };
        for id in [PING_REMOVER, NGSP] {
            let mut settings = release(id);
            settings["enabled"] = json!(id == listed);
            games.write(id, settings);
        }
        if let Some(settings) = swapper {
            games.write(SWAPPER, settings);
        }
        Some(games)
    }
    fn file(&self, id: &str) -> std::path::PathBuf {
        self.root.path().join("modules").join(id).join("config.json")
    }
    fn write(&self, id: &str, value: Value) {
        fs::create_dir_all(self.file(id).parent().unwrap()).unwrap();
        fs::write(self.file(id), serde_json::to_vec(&value).unwrap()).unwrap();
    }
    fn saved(&self, id: &str) -> Value {
        serde_json::from_slice(&fs::read(self.file(id)).unwrap()).unwrap()
    }
    fn answer(&self) -> bool {
        let pending = std::mem::take(&mut *self.asked.lock().unwrap());
        let any = !pending.is_empty();
        for payload in pending {
            let users = json!([
                {"attributes":{"id":10101,"class":"warrior","race":"human","gender":"male"}},
                {"attributes":{"id":10102,"class":"lancer","race":"human","gender":"male"}},
                {"attributes":{"id":10106,"class":"archer","race":"human","gender":"male"}}
            ]);
            let query = payload["query"].as_str().unwrap_or("");
            let data = if query == "/UserData/" {
                json!([{"children":users}])
            } else if query.starts_with("/UserData") {
                users
            } else if query == "/WorldData/SkillConfig/" {
                json!([{"children":[]}])
            } else {
                json!([])
            };
            self.broker.receive(1, json!({"id":payload["id"],"success":true,"data":data})).unwrap();
        }
        any
    }
    fn open(&self, modules: &[&str]) -> ModSession {
        let data = toolbox_native::client_data::ClientData::start(1, 100, self.broker.clone()).unwrap();
        while self.answer() {
            data.poll().unwrap();
        }
        let mut modules: Vec<_> = modules.iter().copied().map(module).collect();
        for module in &mut modules {
            if [PING_REMOVER, NGSP].contains(&module.id.as_str()) {
                module.enabled = module.id == self.listed;
            }
            if [PING_REMOVER, NGSP, SWAPPER].contains(&module.id.as_str()) {
                module.dependencies = ["library", "tera-game-state"].map(str::to_owned).into();
            }
        }
        let elapsed = self.time.clone();
        let wall = self.time.clone();
        let mut game = ModSession::with_clock_services(
            self.root.path(),
            &profile(modules),
            connection(&self.source),
            Arc::new(|_| Ok(())),
            "eme",
            "live",
            Arc::new(move || elapsed.load(Ordering::Acquire)),
            Arc::new(move || 1700000000000 + wall.load(Ordering::Acquire)),
            toolbox_native::session::ClientServices {
                input: Some(Arc::new(support::InputRecorder::default())),
                ..client_services(self.broker.clone(), data, self.bank.clone())
            },
        )
        .unwrap();
        self.settle(&mut game);
        game
    }
    fn settle(&self, game: &mut ModSession) {
        for _ in 0..32 {
            self.answer();
            game.tick().unwrap();
        }
        assert!(game.runtime_errors().is_empty(), "{:?}", game.runtime_errors());
        let errors = &game.connection().dispatch.hook_errors;
        assert!(errors.is_empty(), "{errors:?}");
    }
    /// Logs in. The game sends all of this in one go, with no pause for the mods in between.
    fn login(&self, game: &mut ModSession, class: u32) {
        let id = u64::from(class) + 1000;
        let template = 10101 + class;
        let dispatch = &mut game.connection().dispatch;
        dispatch.emitted_packets.clear();
        for (name, version, value) in [
            ("S_LOGIN", 14, json!({"gameId":id,"templateId":template,"level":70,"name":"Someone","alive":true})),
            ("S_SKILL_LIST", 2, json!({"skills":[{"id":10100,"active":true},{"id":60100,"active":true},{"id":32061,"active":false}]})),
            ("S_ITEMLIST", 4, json!({"gameId":id,"container":14,"pocket":0,"numPockets":1,"size":40,"first":true,"more":false,"lastInBatch":true,"items":[{"slot":1,"id":88001}]})),
            ("S_PLAYER_STAT_UPDATE", 14, json!({"hp":100000,"maxHp":100000,"mp":5000,"maxMp":5000,"stamina":1500,"attackSpeed":120,"attackSpeedBonus":30,"alive":true})),
            ("S_LOAD_TOPO", 3, json!({"zone":2000,"loc":{"x":500,"y":600,"z":700}})),
            ("S_SPAWN_ME", 3, json!({"gameId":id,"alive":true,"loc":{"x":500,"y":600,"z":700}})),
            ("S_USER_STATUS", 3, json!({"gameId":id,"status":1})),
        ] {
            let fields = toolbox_native::packet::event(dispatch, name, version, &value).unwrap();
            let raw = dispatch.write_packet_bytes(name, Some(version), &fields).unwrap();
            assert!(dispatch.handle(raw, true, false).unwrap().is_some(), "{name} reaches the game");
            if name == "S_LOGIN" {
                assert!(dispatch.emitted_packets.is_empty(), "Swapping sends the game nothing");
            }
        }
        self.settle(game);
    }
    fn lobby(&self, game: &mut ModSession) {
        packet(game, "S_RETURN_TO_LOBBY", 1, json!({}));
    }
    /// Uses a skill and returns every packet the mods made for it.
    fn cast(&self, game: &mut ModSession, skill: u32) -> Vec<(bool, u16, String)> {
        self.time.fetch_add(5000, Ordering::AcqRel);
        self.settle(game);
        game.connection().dispatch.emitted_packets.clear();
        packet(game, "C_START_SKILL", 7, json!({"skill":{"type":1,"id":skill},"loc":{"x":500,"y":600,"z":700},"dest":{"x":0,"y":0,"z":0},"w":0,"unk":true}));
        let mut made = Vec::new();
        for _ in 0..60 {
            self.time.fetch_add(25, Ordering::AcqRel);
            game.tick().unwrap();
            let emitted = std::mem::take(&mut game.connection().dispatch.emitted_packets);
            made.extend(emitted.iter().map(|packet| (packet.outgoing, packet.opcode, hex(&packet.data))));
        }
        assert!(game.runtime_errors().is_empty(), "{:?}", game.runtime_errors());
        made
    }
    fn on(game: &ModSession) -> Vec<String> {
        game.active_modules().into_iter().filter(|id| [PING_REMOVER, NGSP].contains(&id.as_str())).collect()
    }
}
const EMULATORS: [&str; 7] =
    ["command", "library", "tera-game-state", "ngsp_100", "ping-remover-legacy", "emulator-swapper", "afker"];

#[test]
fn a_swapped_in_emulator_works_like_one_that_was_on_from_the_start() {
    for (emulator, before) in [(NGSP, PING_REMOVER), (PING_REMOVER, NGSP)] {
        let Some(plain) = EmulatorGames::new(emulator, None) else { return };
        let mut alone = plain.open(&["command", "library", "tera-game-state", emulator, "afker"]);
        let picks = json!({"enabled":true,"classes":{"warrior":emulator,"lancer":before}});
        let swapping = EmulatorGames::new(before, Some(picks)).unwrap();
        let mut swapped = swapping.open(&EMULATORS);
        assert_eq!(EmulatorGames::on(&swapped), [before], "Nothing is swapped before a login");
        plain.login(&mut alone, 0);
        swapping.login(&mut swapped, 0);
        assert_eq!(EmulatorGames::on(&swapped), [emulator]);
        // Its own switch was off. It is saved as on, and the rest of its settings stay.
        assert_eq!(swapping.saved(emulator), plain.saved(emulator));
        for skill in [10100, 60100] {
            let expected = plain.cast(&mut alone, skill);
            assert!(skill != 10100 || !expected.is_empty(), "{emulator} plays {skill} before the server answers");
            assert_eq!(swapping.cast(&mut swapped, skill), expected, "{emulator} {skill}");
        }
        // Back on this character after another one that used the other emulator.
        for class in [1, 0] {
            plain.lobby(&mut alone);
            swapping.lobby(&mut swapped);
            plain.login(&mut alone, class);
            swapping.login(&mut swapped, class);
        }
        assert_eq!(EmulatorGames::on(&swapped), [emulator]);
        // Only the number of the action differs: a swap starts counting again.
        let cast = |games: &EmulatorGames, game: &mut ModSession| {
            let made = games.cast(game, 10100);
            made.into_iter()
                .map(|(sent, code, data)| (sent, code, data.replace("02000000", "01000000")))
                .collect::<Vec<_>>()
        };
        let expected = cast(&plain, &mut alone);
        assert!(!expected.is_empty());
        assert_eq!(cast(&swapping, &mut swapped), expected, "{emulator}");
    }
}

#[test]
fn the_emulator_swapper_works_when_both_emulators_are_off() {
    // As after a new installation, where only the swapper was turned on.
    let picks = json!({"enabled":true,"classes":{"warrior":NGSP}});
    let Some(games) = EmulatorGames::new("", Some(picks)) else { return };
    let mut game = games.open(&EMULATORS);
    assert!(EmulatorGames::on(&game).is_empty());
    for (class, emulator) in [(0, NGSP), (1, PING_REMOVER), (0, NGSP)] {
        games.login(&mut game, class);
        assert_eq!(EmulatorGames::on(&game), [emulator]);
        assert_eq!(games.saved(emulator)["enabled"], true);
        assert!(class != 0 || !games.cast(&mut game, 10100).is_empty(), "{emulator} plays the skill before the server answers");
        games.lobby(&mut game);
    }
}

#[test]
fn the_emulator_follows_the_class_of_each_login() {
    let picks = json!({"enabled":true,"classes":{"warrior":NGSP,"lancer":PING_REMOVER}});
    let Some(games) = EmulatorGames::new(PING_REMOVER, Some(picks)) else { return };
    let mut game = games.open(&EMULATORS);
    // Archer was never set, so it uses Ping Remover. The same class again changes nothing.
    for (class, emulator) in [(0, NGSP), (0, NGSP), (5, PING_REMOVER), (0, NGSP), (1, PING_REMOVER), (0, NGSP)] {
        games.login(&mut game, class);
        assert_eq!(EmulatorGames::on(&game), [emulator], "class {class}");
        assert!(game.active_modules().contains(&"afker".to_owned()), "Other mods stay on");
        if class == 0 {
            assert!(!games.cast(&mut game, 10100).is_empty());
        }
        games.lobby(&mut game);
        assert_eq!(EmulatorGames::on(&game), [emulator], "Character selection changes nothing");
    }
    // A second game has its own emulator, and starts with the one that was used last.
    let mut second = games.open(&EMULATORS);
    assert_eq!(EmulatorGames::on(&second), [NGSP]);
    games.login(&mut second, 1);
    games.login(&mut game, 0);
    assert_eq!((EmulatorGames::on(&game), EmulatorGames::on(&second)), (vec![NGSP.into()], vec![PING_REMOVER.into()]));
    assert!(!games.cast(&mut game, 10100).is_empty());

    // The page changes the next login, not the character that is playing.
    let settings = games.bank.get(SWAPPER).unwrap();
    settings.change("classes", json!({"warrior":PING_REMOVER}), true).unwrap();
    games.settle(&mut game);
    assert_eq!(EmulatorGames::on(&game), [NGSP]);
    games.lobby(&mut game);
    games.login(&mut game, 0);
    assert_eq!(EmulatorGames::on(&game), [PING_REMOVER]);
    // Off, it leaves the emulators alone.
    settings.change("classes", json!({"warrior":NGSP}), true).unwrap();
    settings.change("enabled", json!(false), true).unwrap();
    games.lobby(&mut game);
    games.login(&mut game, 0);
    assert_eq!(EmulatorGames::on(&game), [PING_REMOVER]);
    settings.change("enabled", json!(true), true).unwrap();
    // Turned off in chat, the emulator is on again at the next login.
    game.execute("pr off").unwrap();
    games.settle(&mut game);
    settings.change("classes", json!({}), true).unwrap();
    games.lobby(&mut game);
    games.login(&mut game, 0);
    assert!(!games.cast(&mut game, 10100).is_empty());
}

#[test]
fn a_missing_emulator_leaves_the_other_one_on() {
    let picks = json!({"enabled":true,"classes":{"warrior":NGSP}});
    let Some(games) = EmulatorGames::new(PING_REMOVER, Some(picks)) else { return };
    let mut game = games.open(&["command", "library", "tera-game-state", "ping-remover-legacy", "emulator-swapper"]);
    let dispatch = &mut game.connection().dispatch;
    let login = json!({"gameId":1000,"templateId":10101,"level":70,"name":"Someone","alive":true});
    let fields = toolbox_native::packet::event(dispatch, "S_LOGIN", 14, &login).unwrap();
    let raw = dispatch.write_packet_bytes("S_LOGIN", Some(14), &fields).unwrap();
    assert!(dispatch.handle(raw, true, false).unwrap().is_some());
    assert_eq!(EmulatorGames::on(&game), [PING_REMOVER]);
    assert!(game.runtime_errors()[0].starts_with("[Emulator Swapper] Could not swap the emulator for this warrior"), "{:?}", game.runtime_errors());
}

#[test]
fn an_unloaded_swapper_sees_no_login() {
    let picks = json!({"enabled":true,"classes":{"warrior":NGSP}});
    let Some(games) = EmulatorGames::new(PING_REMOVER, Some(picks)) else { return };
    let mut game = games.open(&EMULATORS);
    for (command, emulator) in [("unload", PING_REMOVER), ("load", NGSP), ("reload", NGSP)] {
        assert!(game.execute(&format!("toolbox {command} emulator-swapper")).unwrap());
        games.login(&mut game, 0);
        assert_eq!(EmulatorGames::on(&game), [emulator], "{command}");
        games.lobby(&mut game);
    }
    // After an unload the class doesn't matter, and nothing is said about it.
    game.execute("toolbox unload emulator-swapper").unwrap();
    games.login(&mut game, 1);
    assert_eq!(EmulatorGames::on(&game), [NGSP]);
    let said = game.logs().iter().filter(|line| line.contains("[Emulator Swapper] NGSP is on for this character")).count();
    assert_eq!(said, 1, "{:?}", game.logs());
}

#[test]
fn scythes_are_counted_until_deadly_gamble_ends() {
    let Some(mut game) = Achievements::new(&["warrior-scythe-counter"]) else { return };
    let settings = game.bank.get("warrior-scythe-counter").unwrap();
    assert_eq!(settings.data(), json!({"enabled":false,"print_as_combat_message":true,"print_to_chat":true}));
    let gamble = |game: &mut Achievements, target: u32| {
        packet(&mut game.s, "S_ABNORMALITY_BEGIN", 4, json!({"target":target,"source":1,"id":100801,"duration":10_000,"stacks":1}));
    };
    let hit = |game: &mut Achievements, who: u32, skill: u32| {
        packet(&mut game.s, "S_ACTION_STAGE", 9, json!({"gameId":who,"templateId":10101,"skill":{"type":1,"npc":false,"huntingZoneId":0,"id":skill}}));
    };
    let wait = |game: &mut Achievements, ms: u64| {
        game.time.fetch_add(ms, Ordering::AcqRel);
        game.s.tick().unwrap();
        game.shown()
    };
    gamble(&mut game, 1);
    assert_eq!(wait(&mut game, 20_000), NO_MESSAGE, "Off until someone turns it on");
    settings.change("enabled", json!(true), true).unwrap();
    gamble(&mut game, 2);
    assert_eq!(wait(&mut game, 20_000), NO_MESSAGE, "Someone else's");

    gamble(&mut game, 1);
    for (who, skill) in [(1, 300900), (1, 300930), (1, 380100), (1, 410131), (1, 410130), (2, 300900)] {
        hit(&mut game, who, skill);
    }
    assert_eq!(wait(&mut game, 9_999), NO_MESSAGE);
    assert_eq!(wait(&mut game, 1), ["screen: AERIAL: 1 / SCYTHE: 3", "chat: [Scythes] AERIAL: 1 / SCYTHE: 3"]);
    // A new one in time starts again from nothing.
    gamble(&mut game, 1);
    hit(&mut game, 1, 380130);
    assert_eq!(wait(&mut game, 5_000), NO_MESSAGE);
    gamble(&mut game, 1);
    settings.change("print_to_chat", json!(false), true).unwrap();
    assert_eq!(wait(&mut game, 5_000), NO_MESSAGE);
    assert_eq!(wait(&mut game, 5_000), ["screen: AERIAL: 0 / SCYTHE: 0"]);
    assert_eq!(said(&mut game, "scythe"), ["[Scythes] disabled"].map(String::from));
}

#[test]
fn a_warriors_edge_is_shown_in_its_window() {
    let Some(mut game) = Achievements::new(&["warrior-edge-ui"]) else { return };
    let screen = game.screens().edges.remove(0);
    assert!(!screen.now().open, "There is no app to show a window");
    assert_eq!(said(&mut game, "edgeui"), ["[warrior-edge-ui] needs the Toolbox window"]);
    game.bank.on_window_request(Arc::new(|| {}));
    game.s.connection().dispatch.emitted_packets.clear();
    packet(&mut game.s, "S_RETURN_TO_LOBBY", 1, json!({}));
    game.login("Me");
    assert!(screen.now().open);
    packet(&mut game.s, "S_PLAYER_STAT_UPDATE", 14, json!({"edge":7}));
    assert_eq!(screen.now().edge, 7);
    assert_eq!(said(&mut game, "edgeui laurel champ"), ["[warrior-edge-ui] laurel set to champ"]);
    assert_eq!(said(&mut game, "edgeui laurel wood"), NO_MESSAGE);
    assert_eq!(said(&mut game, "edgeui scale 1.5"), ["[warrior-edge-ui] scale set to 1.5"]);
    assert_eq!((screen.laurel().as_str(), screen.scale()), ("champ", 1.5));
    packet(&mut game.s, "S_RETURN_TO_LOBBY", 1, json!({}));
    assert!(!screen.now().open);
    game.login("Me");
    assert!(screen.now().open);
    // The player closes it.
    screen.closed();
    assert!(!screen.now().open);
    packet(&mut game.s, "S_PLAYER_STAT_UPDATE", 14, json!({"edge":3}));
    assert_eq!(said(&mut game, "edgeui laurel gold"), NO_MESSAGE);
    assert!(Arc::ptr_eq(&screen, &game.screens().edges[0]) && !screen.now().open);
    said(&mut game, "edgeui");
    assert_eq!(screen.now(), toolbox_native::edge_ui::Now { open: true, edge: 0 });
    let bank = game.bank.clone();
    drop(game);
    assert!(!screen.now().open && bank.desks.of("warrior-edge-ui").is_empty());
}

/// Preset Switch in a game that has told it everything.
struct Presets {
    game: Achievements,
}
const PRESETS: &str = "preset-switch";
impl Presets {
    fn new() -> Option<Self> {
        let mut presets = Self { game: Achievements::new(&[PRESETS])? };
        presets.server("S_CREST_INFO", 2, json!({"points":9,"pointsActive":5,"crests":[
            {"id":1,"enable":true},{"id":2,"enable":true},{"id":3,"enable":false},{"id":4,"enable":false}]}));
        presets.server("S_LOAD_EP_INFO", 2, json!({"level":1,"activePreset":0}));
        presets.options(11);
        presets.gear(&[(1, 501), (6, 502)], &[(1, 601)]);
        presets.numbers("S_CHANGE_CARD_PRESET", &[0], true);
        presets.servant(700, 71, true);
        Some(presets)
    }
    fn server(&mut self, name: &str, version: u32, value: Value) {
        packet(&mut self.game.s, name, version, value);
    }
    fn options(&mut self, on: u32) {
        let option = |id: u32| json!({"group":10,"id":id,"active":id == on});
        self.server("S_RP_SKILL_POLISHING_LIST", 1, json!({"optionEffects":[option(11), option(12)],"levelEffects":[]}));
    }
    fn gear(&mut self, worn: &[(u32, u32)], bag: &[(u32, u32)]) {
        for (container, items) in [(14, worn), (0, bag)] {
            let items: Vec<_> = items.iter().map(|(slot, dbid)| json!({"id":dbid + 88000,"dbid":dbid,"ownerId":77,"slot":slot,"amount":1,
                "passivitySet":1,"crystals":[dbid + 9000, 0]})).collect();
            self.server("S_ITEMLIST", 4, json!({"gameId":1,"container":container,"pocket":0,"numPockets":1,"size":40,"first":true,"more":false,"lastInBatch":true,"items":items}));
        }
    }
    fn servant(&mut self, game: u32, dbid: u32, here: bool) {
        if here {
            self.server("S_REQUEST_SPAWN_SERVANT", 4, json!({"gameId":game,"dbid":dbid,"ownerId":1,"id":dbid + 1000,"type":0,"name":format!("Pet{dbid}")}));
        } else {
            self.server("S_REQUEST_DESPAWN_SERVANT", 1, json!({"gameId":game,"despawnType":0}));
        }
    }
    fn start(&mut self, name: &str) -> usize {
        if self.game.s.connection().dispatch.has_packet_padding(name) { 12 } else { 4 }
    }
    /// A packet that holds only numbers.
    fn numbers(&mut self, name: &str, numbers: &[u32], incoming: bool) {
        let mut raw = vec![0; self.start(name)];
        raw.extend(numbers.iter().flat_map(|number| number.to_le_bytes()));
        let d = &mut self.game.s.connection().dispatch;
        let length = raw.len() as u16;
        raw[..2].copy_from_slice(&length.to_le_bytes());
        raw[2..4].copy_from_slice(&d.opcode_for_name(name).unwrap().to_le_bytes());
        d.handle(raw, incoming, false).unwrap();
        self.game.s.tick().unwrap();
    }
    /// What went to the server and what the player saw since the last time, as text.
    fn seen(&mut self) -> Vec<String> {
        let names = ["C_LOAD_EP_PAGE", "C_RQ_SKILL_POLISHING_CHANGE_OPTION", "C_RQ_SKILL_POLISHING_LIST", "C_CHANGE_CARD_PRESET",
            "C_REQUEST_SPAWN_SERVANT", "C_CHANGE_EQUIP_PRESET", "C_CREST_APPLY", "C_CREST_APPLY_LIST", "S_PRIVATE_CHAT"];
        let starts = names.map(|name| (name, self.start(name)));
        let d = &mut self.game.s.connection().dispatch;
        std::mem::take(&mut d.emitted_packets).into_iter().filter_map(|sent| {
            let name = d.name_for_opcode(sent.opcode).unwrap().to_owned();
            let (_, start) = starts.iter().find(|(known, _)| *known == name)?;
            let mut read = |version| toolbox_native::game_model::packet(&d.parse_packet(&name, Some(version), &sent.data).unwrap());
            Some(match name.as_str() {
                "S_PRIVATE_CHAT" => read(1)["message"].as_str().unwrap().to_owned(),
                "C_CREST_APPLY" => format!("glyph {} {}", read(2)["id"], read(2)["enable"]),
                "C_CREST_APPLY_LIST" => format!("glyphs {}", read(2)["glyphs"]),
                _ => {
                    let numbers = sent.data[*start..].chunks(4).map(|bytes| u32::from_le_bytes(bytes.try_into().unwrap()).to_string());
                    let numbers = if name == "C_CHANGE_EQUIP_PRESET" { sent.data.len().to_string() } else { numbers.collect::<Vec<_>>().join(" ") };
                    format!("{name} {numbers}")
                }
            })
        }).collect()
    }
    fn wait(&mut self, ms: u64) -> Vec<String> {
        self.game.time.fetch_add(ms, Ordering::AcqRel);
        self.game.s.tick().unwrap();
        self.seen()
    }
    fn say(&mut self, command: &str) -> Vec<String> {
        assert!(self.game.s.execute(command).unwrap());
        self.game.s.tick().unwrap();
        self.seen()
    }
    /// The player switches a talent page and a skill option by hand once.
    fn learn(&mut self) {
        self.numbers("C_LOAD_EP_PAGE", &[5], false);
        self.server("TTB_S_LOAD_EP_PAGE", 1, json!({"activePreset":0}));
        self.numbers("C_RQ_SKILL_POLISHING_CHANGE_OPTION", &[10, 11], false);
        self.numbers("S_RP_SKILL_POLISHING_CHANGE_OPTION", &[11], true);
        self.numbers("C_RQ_SKILL_POLISHING_LIST", &[3], false);
        self.game.shown();
    }
}

#[test]
fn a_preset_brings_everything_back_step_by_step() {
    let Some(mut presets) = Presets::new() else { return };
    presets.learn();
    assert_eq!(presets.say("preset save tank"), [
        "[Preset Switch] Preset \"tank\" saved: equipment 2, glyphs 2, talent page 1, advancement options 1."]);
    // Now everything is different.
    presets.server("S_CREST_INFO", 2, json!({"crests":[{"id":1,"enable":true},{"id":2,"enable":false},{"id":3,"enable":true},{"id":4,"enable":false}]}));
    presets.server("TTB_S_LOAD_EP_PAGE", 1, json!({"activePreset":2}));
    presets.options(12);
    presets.gear(&[(1, 601), (6, 502)], &[(1, 501)]);
    presets.numbers("S_CHANGE_CARD_PRESET", &[3], true);
    presets.servant(700, 71, false);
    presets.seen();

    // The page after 0 is 5 more than the game's number for it, so the template holds.
    assert_eq!(presets.say("preset TANK"), ["C_LOAD_EP_PAGE 5"]);
    assert_eq!(presets.say("preset tank"), ["[Preset Switch] Please wait, a switch is already in progress."]);
    presets.server("TTB_S_LOAD_EP_PAGE", 1, json!({"activePreset":0}));
    assert_eq!(presets.seen(), NO_MESSAGE);
    assert_eq!(presets.wait(400), ["glyphs [1,2]"]);
    // The server refuses the list, so the glyphs go one by one, first the one to turn off.
    presets.server("S_CREST_CHANGE_FAIL", 1, json!({}));
    assert_eq!(presets.wait(400), ["glyph 3 false"]);
    presets.server("S_CREST_APPLY", 2, json!({"id":3,"enable":false}));
    assert_eq!(presets.wait(400), ["glyph 2 true"]);
    presets.server("S_CREST_APPLY", 2, json!({"id":2,"enable":true}));
    assert_eq!(presets.wait(400), NO_MESSAGE);
    assert_eq!(presets.wait(400), ["C_RQ_SKILL_POLISHING_CHANGE_OPTION 10 11"]);
    presets.numbers("S_RP_SKILL_POLISHING_CHANGE_OPTION", &[11], true);
    assert_eq!(presets.wait(400), ["C_RQ_SKILL_POLISHING_LIST 3"]);
    presets.options(11);
    // Header, two items and two crystals.
    let length = presets.start("C_CHANGE_EQUIP_PRESET") + 16 + 2 * 20 + 2 * 12;
    assert_eq!(presets.seen(), [format!("C_CHANGE_EQUIP_PRESET {length}")]);
    presets.gear(&[(1, 501), (6, 502)], &[(1, 601)]);
    assert_eq!(presets.wait(400), ["C_CHANGE_CARD_PRESET 0"]);
    presets.numbers("S_CHANGE_CARD_PRESET", &[0], true);
    assert_eq!(presets.wait(400), ["C_REQUEST_SPAWN_SERVANT 1 0 1071 71 0"]);
    presets.servant(701, 71, true);
    let done = presets.wait(400);
    assert_eq!(done, ["[Preset Switch] Preset \"tank\": talents: ok | glyphs: ok (window open: set one by one) | advancement: changed 1 | equipment: ok (1) | cards: ok | servant: ok (1)"]);
    let again = presets.say("preset tank");
    assert_eq!(again, NO_MESSAGE, "The step after a finished part waits for nothing");
    assert_eq!(presets.wait(400), ["[Preset Switch] Preset \"tank\": talents: already | glyphs: already | advancement: already 1 | equipment: already | cards: already | servant: already"]);
    presets.game.quiet();
}

#[test]
fn a_preset_without_answers_says_what_went_wrong() {
    let Some(mut presets) = Presets::new() else { return };
    let saved = presets.say("preset save dd");
    assert!(saved[1].contains("talent page 1") && saved[1].contains("11"), "{saved:?}");
    presets.say("preset part dd talents off");
    presets.say("preset part dd polish off");
    presets.say("preset glyphs dd off");
    presets.gear(&[(6, 502)], &[]);
    presets.numbers("S_CHANGE_CARD_PRESET", &[3], true);
    presets.seen();
    // The weapon is gone, so there is nothing to wear. The card preset never comes.
    assert_eq!(presets.say("preset dd").len(), 1);
    let mut seen = Vec::new();
    for _ in 0..10 {
        seen.extend(presets.wait(1000));
    }
    assert_eq!(seen.len(), 2, "{seen:?}");
    assert!(seen[1].contains("not in bag") && seen[1].contains("cards: the server did not confirm preset 1"), "{seen:?}");
    // Fighting, dead, or switched off.
    presets.server("S_USER_STATUS", 3, json!({"gameId":1,"status":1}));
    assert_eq!(presets.say("preset dd"), ["[Preset Switch] Cannot switch in combat."]);
    presets.server("S_USER_STATUS", 3, json!({"gameId":1,"status":0}));
    presets.say("preset off");
    assert_eq!(presets.say("preset dd"), ["[Preset Switch] The mod is disabled (preset on)."]);
    presets.say("preset on");
    // Leaving in the middle of a switch ends it.
    presets.say("preset dd");
    presets.server("S_RETURN_TO_LOBBY", 1, json!({}));
    presets.seen();
    assert_eq!(presets.wait(20_000), NO_MESSAGE);
    presets.game.login("Me");
    assert_eq!(presets.say("preset gone").len(), 1);
    presets.game.quiet();
}

#[test]
fn presets_are_saved_to_a_file_and_read_again() {
    let Some(mut presets) = Presets::new() else { return };
    presets.say("preset save dd");
    assert_eq!(presets.say("preset copy dd dd-boss").len(), 1);
    let said = presets.say("preset backup");
    let folder = presets.game._root.path().join("modules/preset-switch/backups");
    let file = fs::read_dir(&folder).unwrap().next().unwrap().unwrap().file_name().into_string().unwrap();
    assert!(said[0].contains(&file) && file.starts_with("presets-backup_"), "{said:?}");
    presets.say("preset del dd");
    let said = presets.say(&format!("preset import {file}"));
    assert!(said[0].contains("dd-boss → dd-boss-2"), "{said:?}");
    assert_eq!(presets.say("preset list"), ["[Preset Switch] Presets of Me: dd-boss, dd, dd-boss-2"]);
    assert_eq!(presets.say("preset lang ru"), ["[Preset Switch] Язык интерфейса: Русский."]);
    assert_eq!(presets.say("preset list"), ["[Preset Switch] Пресеты Me: dd-boss, dd, dd-boss-2"]);
}

#[test]
fn the_active_presets_servant_comes_after_entering_the_game() {
    let Some(mut presets) = Presets::new() else { return };
    presets.say("preset save dd");
    presets.say("preset dd");
    for _ in 0..5 {
        presets.wait(500);
    }
    presets.server("S_RETURN_TO_LOBBY", 1, json!({}));
    presets.game.login("Me");
    presets.seen();
    presets.game.s.connection().dispatch.emitted_packets.clear();
    presets.server("S_LOAD_TOPO", 3, json!({"zone":7031}));
    presets.server("S_SPAWN_ME", 3, json!({"gameId":1,"alive":true}));
    let mut seen = presets.seen();
    seen.extend(presets.wait(2500));
    assert_eq!(seen, ["C_REQUEST_SPAWN_SERVANT 1 0 1071 71 0"]);
}

#[test]
fn the_windows_get_news_and_their_buttons_work() {
    use toolbox_native::preset_switch::{Action, Level, Scope, Source};
    let Some(mut presets) = Presets::new() else { return };
    let screen = presets.game.screens().presets.remove(0);
    presets.game.bank.on_window_request(Arc::new(|| {}));
    assert!(!screen.windows().bar);
    presets.say("preset bar");
    assert!(screen.windows().bar && screen.in_game());
    let mut act = |action: Action| {
        screen.send(action);
        presets.game.s.tick().unwrap();
        presets.wait(120);
        let seen: Vec<_> = (0..20).flat_map(|_| presets.wait(500)).collect();
        (screen.view(), seen)
    };
    act(Action::Save("bad name".into()));
    assert_eq!(screen.view().report.as_ref().unwrap().level, Level::Error);
    let (view, _) = act(Action::Save("tank".into()));
    let tank = &view.presets[0];
    assert_eq!((view.character.as_deref(), tank.name.as_str(), tank.icon.as_str(), tank.active), (Some("Me"), "tank", "shield", true));
    assert_eq!(tank.equip.as_ref().unwrap().len(), 2);
    assert_eq!((tank.missing.len(), &view.current.crests), (2, &Some(2)));
    act(Action::Update("tank".into(), json!({"parts":{"talents":false,"polish":false},"icon":"axe","color":"#ff0000"})));
    let (view, _) = act(Action::SetScope("tank".into(), Scope::Shared));
    let tank = &view.presets[0];
    assert_eq!((tank.scope, tank.icon.as_str(), tank.missing.len(), &tank.characters), (Scope::Shared, "axe", 0, &vec!["Me".to_owned()]));
    act(Action::Copy("tank".into()));
    assert_eq!(screen.windows().edit, (1, "tank-2".into()));
    act(Action::Move("tank-2".into(), false));
    act(Action::Rename("tank-2".into(), "boss".into()));
    let (view, _) = act(Action::Set("gui.iconSize".into(), json!(500)));
    assert_eq!(view.presets.iter().map(|preset| preset.name.as_str()).collect::<Vec<_>>(), ["boss", "tank"]);
    assert_eq!(screen.settings.data()["gui"]["iconSize"], 96);
    let (view, said) = act(Action::Apply("boss".into(), Source::Bar));
    assert!(view.report.as_ref().unwrap().text.starts_with("\"boss\": "), "{:?}", view.report);
    // The manager is open but not on the screen, so the bar's button answers in the chat.
    assert_eq!(said.len(), 1, "{said:?}");
    act(Action::Delete("boss".into()));
    act(Action::CloseBar);
    assert!(!screen.windows().bar);
}

#[test]
fn another_connection_takes_the_windows_over() {
    let Some(mut presets) = Presets::new() else { return };
    presets.game.bank.on_window_request(Arc::new(|| {}));
    presets.say("preset bar");
    presets.say("preset gui");
    let first = presets.game.screens().presets.remove(0);
    assert!(first.windows().bar && first.windows().manager);
    first.manager_seen(true);
    let mut other = Achievements::with(&[PRESETS], Some(presets.game.bank.clone())).unwrap();
    other.s.tick().unwrap();
    let second = presets.game.screens().presets.remove(1);
    assert!(!first.windows().bar && !first.windows().manager);
    assert!(second.windows().bar && second.windows().manager && second.in_game());
    drop(other);
    assert!(!second.windows().bar);
    assert!(presets.game.screens().presets.iter().map(Arc::as_ptr).eq([Arc::as_ptr(&first)]));
}

#[test]
fn battle_notify_uses_changed_alerts_right_away_without_repeating_old_news() {
    let temp = tempfile::tempdir().unwrap();
    let folder = temp.path().join("modules/battle-notify/config");
    fs::create_dir_all(&folder).unwrap();
    let alert = |message: &str| json!([{"type":"Added","target":"Self","abnormalities":[100100],"message":message}]);
    fs::write(folder.join("warrior.json"), "[]").unwrap();
    fs::write(folder.join("common.json"), alert("first").to_string()).unwrap();
    fs::write(folder.join("common_styling.json"), "\"{chat}{white}\"").unwrap();
    let bank = toolbox_native::settings::Bank::new(temp.path());
    let time = Arc::new(AtomicU64::new(10_000));
    let Some(mut s) = session_input_settings(temp.path(), "battle-notify", time.clone(), None, Some(bank.clone())) else {
        return;
    };
    packet(&mut s, "S_LOGIN", 14, json!({"gameId":"42","templateId":10101,"name":"Me","alive":true}));
    let step = |s: &mut ModSession, time: &AtomicU64| -> Vec<String> {
        time.fetch_add(600, Ordering::AcqRel);
        s.tick().unwrap();
        time.fetch_add(600, Ordering::AcqRel);
        s.tick().unwrap();
        assert!(s.runtime_errors().is_empty(), "{:?}", s.runtime_errors());
        let d = &mut s.connection().dispatch;
        std::mem::take(&mut d.emitted_packets)
            .into_iter()
            .filter(|packet| d.name_for_opcode(packet.opcode) == Some("S_CHAT"))
            .map(|packet| packet.data.iter().filter(|byte| byte.is_ascii_graphic()).map(|byte| char::from(*byte)).collect())
            .collect()
    };
    let gain = |s: &mut ModSession| packet(s, "S_ABNORMALITY_BEGIN", 4, json!({"target":"42","id":100100,"duration":"60000","stacks":1}));
    step(&mut s, &time);
    gain(&mut s);
    let said = step(&mut s, &time);
    assert!(said.len() == 1 && said[0].contains("first"), "{said:?}");

    fs::write(folder.join("common.json"), alert("second").to_string()).unwrap();
    bank.bump_mod_config("battle-notify");
    assert_eq!(step(&mut s, &time), [""; 0], "The buff started before the change");
    gain(&mut s);
    let said = step(&mut s, &time);
    assert!(said.len() == 1 && said[0].contains("second"), "{said:?}");

    let mut off = alert("second");
    off[0]["enabled"] = json!(false);
    fs::write(folder.join("common.json"), off.to_string()).unwrap();
    bank.bump_mod_config("battle-notify");
    step(&mut s, &time);
    gain(&mut s);
    assert_eq!(step(&mut s, &time), [""; 0]);
}

/// Sends the question for the ping, answers it `wait` later and returns whether the game saw the answer.
fn measure(games: &EmulatorGames, game: &mut ModSession, wait: u64) -> bool {
    for _ in 0..700 {
        if !sent(game, "C_REQUEST_GAMESTAT_PING").is_empty() {
            games.time.fetch_add(wait, Ordering::AcqRel);
            return packet(game, "S_RESPONSE_GAMESTAT_PONG", 1, json!({}));
        }
        games.time.fetch_add(10, Ordering::AcqRel);
        game.tick().unwrap();
    }
    panic!("Nobody asked for the ping");
}
fn sent(game: &mut ModSession, name: &str) -> Vec<Vec<u8>> {
    let dispatch = &mut game.connection().dispatch;
    let code = dispatch.opcode_for_name(name);
    let packets = std::mem::take(&mut dispatch.emitted_packets);
    packets.into_iter().filter(|packet| Some(packet.opcode) == code).map(|packet| packet.data).collect()
}
fn samples(game: &ModSession) -> Option<Vec<f64>> {
    game.ping.lock().unwrap().as_ref().map(|ping| ping.samples())
}

#[test]
fn each_emulator_measures_the_ping_by_itself() {
    for emulator in [PING_REMOVER, NGSP] {
        let Some(games) = EmulatorGames::new(emulator, None) else { return };
        let mut game = games.open(&["command", "library", "tera-game-state", emulator]);
        games.login(&mut game, 0);
        for wait in [80, 60, 100] {
            assert!(!measure(&games, &mut game, wait), "{emulator}: the game must not see an answer it didn't ask for");
        }
        assert_eq!(samples(&game).unwrap(), [80., 60., 100.], "{emulator}");
        // The game's own question is answered after the measured ping, and stays here.
        sent(&mut game, "S_RESPONSE_GAMESTAT_PONG");
        assert!(!packet(&mut game, "C_REQUEST_GAMESTAT_PING", 1, json!({})));
        games.time.fetch_add(59, Ordering::AcqRel);
        game.tick().unwrap();
        assert!(sent(&mut game, "S_RESPONSE_GAMESTAT_PONG").is_empty());
        games.time.fetch_add(1, Ordering::AcqRel);
        game.tick().unwrap();
        assert_eq!(sent(&mut game, "S_RESPONSE_GAMESTAT_PONG").len(), 1, "{emulator}");
        // Reloading keeps what was measured. Off, nothing measures or answers.
        assert!(game.execute(&format!("toolbox reload {emulator}")).unwrap());
        assert_eq!(samples(&game).unwrap(), [80., 60., 100.], "{emulator}");
        assert!(game.execute(&format!("toolbox unload {emulator}")).unwrap());
        assert_eq!(samples(&game), None);
        assert!(packet(&mut game, "C_REQUEST_GAMESTAT_PING", 1, json!({})), "{emulator}");
        games.time.fetch_add(20_000, Ordering::AcqRel);
        games.settle(&mut game);
        assert!(sent(&mut game, "C_REQUEST_GAMESTAT_PING").is_empty(), "{emulator}");
    }
}

#[test]
fn turning_one_emulator_on_in_chat_turns_the_other_off_and_keeps_the_ping() {
    let Some(games) = EmulatorGames::new(PING_REMOVER, None) else { return };
    let mut game = games.open(&["command", "library", "tera-game-state", "ngsp_100", "ping-remover-legacy"]);
    games.login(&mut game, 0);
    measure(&games, &mut game, 70);
    for emulator in [NGSP, PING_REMOVER, NGSP] {
        assert!(game.execute(&format!("toolbox load {emulator}")).unwrap());
        assert_eq!(EmulatorGames::on(&game), [emulator]);
        assert_eq!(samples(&game).unwrap(), [70.], "{emulator}");
        games.settle(&mut game);
    }
    // One that can't start leaves the other one on.
    let Some(games) = EmulatorGames::new(PING_REMOVER, None) else { return };
    fs::write(games.file(NGSP), "damaged").unwrap();
    let mut game = games.open(&["command", "library", "tera-game-state", "ngsp_100", "ping-remover-legacy"]);
    games.login(&mut game, 0);
    measure(&games, &mut game, 70);
    assert!(!game.execute("toolbox load ngsp_100").is_ok_and(|loaded| loaded && EmulatorGames::on(&game) == [NGSP]));
    assert_eq!(EmulatorGames::on(&game), [PING_REMOVER]);
    assert_eq!(samples(&game).unwrap(), [70.]);
}

#[test]
fn the_ping_command_and_its_settings_belong_to_ping_remover() {
    let Some(games) = EmulatorGames::new(PING_REMOVER, None) else { return };
    let mut game = games.open(&["command", "library", "tera-game-state", "ngsp_100", "ping-remover-legacy"]);
    games.login(&mut game, 0);
    for wait in [80, 60, 100] {
        measure(&games, &mut game, wait);
    }
    sent(&mut game, "S_PRIVATE_CHAT");
    assert!(game.execute("ping").unwrap());
    let said = sent(&mut game, "S_PRIVATE_CHAT");
    let fields = game.connection().dispatch.parse_packet("S_PRIVATE_CHAT", Some(1), &said[0]).unwrap();
    let said = toolbox_native::game_model::value(&fields["message"]).to_string();
    assert!(said.contains("Ping: min=60 avg=80 max=100 variance=40 jitter=0"), "{said}");

    let ping = game.ping.lock().unwrap().clone().unwrap();
    let mut settings = games.saved(PING_REMOVER);
    // A size too small for any sample still keeps one. One that is missing or no number is as usual.
    for (size, kept) in [(json!(12), 11), (json!(5), 4), (json!(0), 1), (json!("9"), 8), (json!(null), 24), (json!("many"), 24)] {
        settings["maxPingCacheSize"] = size.clone();
        games.write(PING_REMOVER, settings.clone());
        let before = ping.samples();
        games.bank.bump_mod_config("another-mod");
        game.tick().unwrap();
        assert_eq!(ping.samples(), before, "Another mod's settings changed");
        games.bank.bump_mod_config(PING_REMOVER);
        game.tick().unwrap();
        for sample in 0..40 {
            ping.add_result(f64::from(sample));
        }
        assert_eq!(ping.samples().len(), kept, "{size}");
    }
    // With Fake Ping the game gets its answer at once.
    settings["fakePing"] = json!(true);
    games.write(PING_REMOVER, settings);
    games.bank.bump_mod_config(PING_REMOVER);
    game.tick().unwrap();
    sent(&mut game, "S_RESPONSE_GAMESTAT_PONG");
    assert!(!packet(&mut game, "C_REQUEST_GAMESTAT_PING", 1, json!({})));
    assert_eq!(sent(&mut game, "S_RESPONSE_GAMESTAT_PONG").len(), 1);

    // NGSP has "ngsp ping" for this.
    game.execute("toolbox load ngsp_100").unwrap();
    assert!(!game.execute("ping").unwrap());
}

fn release_relog_pet_session(
    root: &std::path::Path,
    time: Arc<AtomicU64>,
    pet_config: Value,
) -> ModSession {
    let release = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../release");
    fs::create_dir_all(root.join("modules/command")).unwrap();
    fs::write(
        root.join("modules/command/config.json"),
        serde_json::to_vec(&command_settings()).unwrap(),
    )
    .unwrap();
    fs::create_dir_all(root.join("modules/auto-pet/defs")).unwrap();
    fs::write(
        root.join("modules/auto-pet/config.json"),
        serde_json::to_vec(&pet_config).unwrap(),
    )
    .unwrap();
    for name in [
        "C_REQUEST_SPAWN_SERVANT.1.def",
        "C_REQUEST_SPAWN_SERVANT.2.def",
        "C_START_SERVANT_ACTIVE_SKILL.1.def",
        "C_START_SERVANT_ACTIVE_SKILL.2.def",
        "S_START_COOLTIME_SERVANT_SKILL.1.def",
        "S_UPDATE_SERVANT_INFO.1.def",
    ] {
        fs::copy(
            release.join("modules/auto-pet/defs").join(name),
            root.join("modules/auto-pet/defs").join(name),
        )
        .unwrap();
    }
    let catalog = Arc::new(ProtocolCatalog::load(&release.join("data"), "pc", 100).unwrap());
    let padding = Arc::new(PaddingTable::load_from_file(&release.join("data/padding.json")).unwrap());
    let mut conn = ProxyConnection::new(catalog, padding, 376012, 100, 2, "pc", true);
    conn.state = 2;

    let requests = Arc::new(std::sync::Mutex::new(Vec::<Value>::new()));
    let captured = requests.clone();
    let broker = toolbox_native::query::Broker::new(
        Arc::new(move |_, _, payload| {
            captured.lock().unwrap().push(payload);
            Ok(())
        }),
        Arc::new(|| 0),
    );
    let data = toolbox_native::client_data::ClientData::start(1, 100, broker.clone()).unwrap();
    let answers = [
        json!([{"attributes":{"id":10101,"class":"warrior","race":"human","gender":"male"}}]),
        json!([]),
        json!([]),
        json!([]),
        json!([]),
        json!([]),
        json!([]),
    ];
    for (index, answer) in answers.into_iter().enumerate() {
        let query = requests.lock().unwrap()[index].clone();
        broker
            .receive(1, json!({"id":query["id"],"success":true,"data":answer}))
            .unwrap();
        data.poll().unwrap();
    }
    let bank = toolbox_native::settings::Bank::new(root);
    let services = client_services(broker, data, bank);
    let config = profile(vec![
        module("command"),
        module("tera-game-state"),
        module("auto-pet"),
        module("yarm"),
    ]);
    let elapsed = time.clone();
    let wall_time = time.clone();
    ModSession::with_clock_services(
        root,
        &config,
        conn,
        Arc::new(|_| Ok(())),
        "eme",
        "live",
        Arc::new(move || elapsed.load(Ordering::Acquire)),
        Arc::new(move || 1700000000000 + wall_time.load(Ordering::Acquire)),
        services,
    )
    .unwrap()
}

fn login_char(session: &mut ModSession, player_id: u32, game_id: u64, name: &str, alive: bool) {
    packet(
        session,
        "S_LOGIN",
        14,
        json!({
            "gameId": game_id,
            "templateId": 10101,
            "playerId": player_id,
            "serverId": 1,
            "name": name,
            "level": 70,
            "status": 0,
            "alive": alive,
        }),
    );
}

#[test]
fn auto_pet_resets_state_and_cancels_timers_across_yarm_relog() {
    let dir = tempfile::tempdir().unwrap();
    let time = Arc::new(AtomicU64::new(0));
    let mut game = release_relog_pet_session(
        dir.path(),
        time.clone(),
        json!({
            "version": 2,
            "data": {
                "enabled": true,
                "petFood": [],
                "feedWhenBelow": 90,
                "servantsList": {
                    "1_10": {"id": "123", "dbid": "456", "name": "PetA"},
                    "1_20": {"id": "222", "dbid": "888", "name": "PetB"}
                },
                "characters": {
                    "10_1": {"name": "CharA", "enabled": true, "bondSkill": 777},
                    "20_1": {"name": "CharB", "enabled": true, "bondSkill": 888}
                }
            }
        }),
    );
    packet(
        &mut game,
        "S_GET_USER_LIST",
        18,
        json!({
            "characters": [
                {"id": 10, "name": "CharA", "class": 0, "position": 1},
                {"id": 20, "name": "CharB", "class": 1, "position": 2},
                {"id": 30, "name": "CharC", "class": 2, "position": 3}
            ]
        }),
    );

    // 1. Log in as CharA, auto-summon PetA, and put its bond skill on cooldown.
    login_char(&mut game, 10, 1001, "CharA", true);
    packet(&mut game, "S_VISIT_NEW_SECTION", 1, json!({}));
    sent(&mut game, "C_REQUEST_SPAWN_SERVANT");
    time.fetch_add(1500, Ordering::AcqRel);
    game.tick().unwrap();
    let spawns = sent(&mut game, "C_REQUEST_SPAWN_SERVANT");
    assert_eq!(spawns.len(), 1);
    let parsed = game
        .connection()
        .dispatch
        .parse_packet("C_REQUEST_SPAWN_SERVANT", Some(2), &spawns[0])
        .unwrap();
    assert_eq!(parsed["servantId"], FieldValue::Int32(123));
    assert_eq!(parsed["uniqueId"], FieldValue::Int32(456));

    packet(
        &mut game,
        "S_REQUEST_SPAWN_SERVANT",
        4,
        json!({"gameId": 9001, "dbid": 456, "ownerId": 1001, "id": 123, "name": "PetA"}),
    );
    let skills = sent(&mut game, "C_START_SERVANT_ACTIVE_SKILL");
    assert_eq!(skills.len(), 1);
    packet(
        &mut game,
        "S_START_COOLTIME_SERVANT_SKILL",
        1,
        json!({"cooltime": 5000}),
    );

    // 2. Relog to CharB via !relog CharB (server does NOT send S_REQUEST_DESPAWN_SERVANT).
    assert!(game.execute("relog CharB").unwrap());
    assert_eq!(sent(&mut game, "C_RETURN_TO_LOBBY").len(), 1);
    packet(&mut game, "S_PREPARE_RETURN_TO_LOBBY", 1, json!({"time": 10}));
    assert_eq!(sent(&mut game, "S_RETURN_TO_LOBBY").len(), 1);

    // CharA's skill cooldown timer must be cancelled on leave_game (no stale skill packets in lobby).
    time.fetch_add(6000, Ordering::AcqRel);
    game.tick().unwrap();
    assert!(sent(&mut game, "C_START_SERVANT_ACTIVE_SKILL").is_empty());
    assert!(sent(&mut game, "C_REQUEST_SPAWN_SERVANT").is_empty());

    // Server finishes lobby return -> YARM selects CharB -> CharB enters world.
    packet(&mut game, "S_RETURN_TO_LOBBY", 1, json!({}));
    game.tick().unwrap();
    let selects = sent(&mut game, "C_SELECT_USER");
    assert_eq!(selects.len(), 1);
    let select = game
        .connection()
        .dispatch
        .parse_packet("C_SELECT_USER", Some(1), &selects[0])
        .unwrap();
    assert_eq!(select["id"], FieldValue::Int32(20));

    login_char(&mut game, 20, 2002, "CharB", true);
    packet(&mut game, "S_VISIT_NEW_SECTION", 1, json!({}));
    time.fetch_add(1500, Ordering::AcqRel);
    game.tick().unwrap();
    let spawns = sent(&mut game, "C_REQUEST_SPAWN_SERVANT");
    assert_eq!(spawns.len(), 1, "CharB must auto-summon PetB after !relog");
    let parsed = game
        .connection()
        .dispatch
        .parse_packet("C_REQUEST_SPAWN_SERVANT", Some(2), &spawns[0])
        .unwrap();
    assert_eq!(parsed["servantId"], FieldValue::Int32(222));
    assert_eq!(parsed["uniqueId"], FieldValue::Int32(888));

    // Spawning PetB fires CharB's bond skill immediately (CharA's cooldown did not leak).
    packet(
        &mut game,
        "S_REQUEST_SPAWN_SERVANT",
        4,
        json!({"gameId": 9002, "dbid": 888, "ownerId": 2002, "id": 222, "name": "PetB"}),
    );
    let skills = sent(&mut game, "C_START_SERVANT_ACTIVE_SKILL");
    assert_eq!(skills.len(), 1);
    let skill = game
        .connection()
        .dispatch
        .parse_packet("C_START_SERVANT_ACTIVE_SKILL", Some(2), &skills[0])
        .unwrap();
    assert_eq!(skill["gameId"], FieldValue::UInt64(9002));
    assert_eq!(skill["skill"], FieldValue::Int32(888));

    // 3. Start an active summon interval on CharB, then !relog CharC (who has NO saved pet).
    packet(
        &mut game,
        "S_REQUEST_DESPAWN_SERVANT",
        1,
        json!({"gameId": 9002, "despawnType": 0}),
    );
    packet(&mut game, "S_VISIT_NEW_SECTION", 1, json!({}));
    assert!(game.execute("relog CharC").unwrap());
    packet(&mut game, "S_PREPARE_RETURN_TO_LOBBY", 1, json!({"time": 0}));
    packet(&mut game, "S_RETURN_TO_LOBBY", 1, json!({}));
    game.tick().unwrap();
    sent(&mut game, "C_SELECT_USER");
    login_char(&mut game, 30, 3003, "CharC", true);
    packet(&mut game, "S_VISIT_NEW_SECTION", 1, json!({}));
    sent(&mut game, "C_REQUEST_SPAWN_SERVANT");
    for _ in 0..4 {
        time.fetch_add(1500, Ordering::AcqRel);
        game.tick().unwrap();
        assert!(
            sent(&mut game, "C_REQUEST_SPAWN_SERVANT").is_empty(),
            "CharC has no saved pet and must never spam CharB's pet"
        );
    }

    // Running `pet save` on CharC before summoning a pet must NOT save CharB's stale pet.
    assert!(game.execute("pet save").unwrap());
    assert!(
        game.module_settings("auto-pet").unwrap()["servantsList"]
            .get("1_30")
            .is_none()
    );

    // 4. Direct S_LOGIN without S_RETURN_TO_LOBBY still resets summoned state and summons PetB.
    login_char(&mut game, 10, 1004, "CharA", true);
    packet(
        &mut game,
        "S_REQUEST_SPAWN_SERVANT",
        4,
        json!({"gameId": 9004, "dbid": 456, "ownerId": 1004, "id": 123, "name": "PetA"}),
    );
    login_char(&mut game, 20, 2005, "CharB", true);
    packet(&mut game, "S_VISIT_NEW_SECTION", 1, json!({}));
    sent(&mut game, "C_REQUEST_SPAWN_SERVANT");
    time.fetch_add(1500, Ordering::AcqRel);
    game.tick().unwrap();
    let spawns = sent(&mut game, "C_REQUEST_SPAWN_SERVANT");
    assert_eq!(spawns.len(), 1);
    let parsed = game
        .connection()
        .dispatch
        .parse_packet("C_REQUEST_SPAWN_SERVANT", Some(2), &spawns[0])
        .unwrap();
    assert_eq!(parsed["servantId"], FieldValue::Int32(222));
    assert_eq!(parsed["uniqueId"], FieldValue::Int32(888));
}

#[test]
fn yarm_blocks_relog_while_dead_or_in_combat_and_relogs_once_on_next() {
    let dir = tempfile::tempdir().unwrap();
    let time = Arc::new(AtomicU64::new(0));
    let mut game = release_relog_pet_session(
        dir.path(),
        time,
        json!({"version": 2, "data": {"enabled": false, "petFood": [], "feedWhenBelow": 90, "servantsList": {}, "characters": {}}}),
    );
    packet(
        &mut game,
        "S_GET_USER_LIST",
        18,
        json!({
            "characters": [
                {"id": 10, "name": "CharA", "class": 0, "position": 1},
                {"id": 20, "name": "CharB", "class": 1, "position": 2}
            ]
        }),
    );
    packet(&mut game, "C_SELECT_USER", 1, json!({"id": 10, "unk": 0}));
    login_char(&mut game, 10, 1001, "CharA", false);
    sent(&mut game, "C_RETURN_TO_LOBBY");

    // Dead: refuses to relog.
    assert!(game.execute("relog CharB").unwrap());
    assert!(sent(&mut game, "C_RETURN_TO_LOBBY").is_empty());

    // Alive, but in combat: refuses to relog.
    packet(
        &mut game,
        "S_CREATURE_LIFE",
        3,
        json!({"gameId": 1001, "alive": true, "resurrect": true}),
    );
    packet(
        &mut game,
        "S_USER_STATUS",
        3,
        json!({"gameId": 1001, "status": 1, "bySkill": false}),
    );
    assert!(game.execute("relog CharB").unwrap());
    assert!(sent(&mut game, "C_RETURN_TO_LOBBY").is_empty());

    // Out of combat: `relog nx` sends exactly one C_RETURN_TO_LOBBY and one C_SELECT_USER.
    packet(
        &mut game,
        "S_USER_STATUS",
        3,
        json!({"gameId": 1001, "status": 0, "bySkill": false}),
    );
    assert!(game.execute("relog nx").unwrap());
    assert_eq!(sent(&mut game, "C_RETURN_TO_LOBBY").len(), 1);
    packet(&mut game, "S_PREPARE_RETURN_TO_LOBBY", 1, json!({"time": 0}));
    assert_eq!(sent(&mut game, "S_RETURN_TO_LOBBY").len(), 1);
    packet(&mut game, "S_RETURN_TO_LOBBY", 1, json!({}));
    game.tick().unwrap();
    let selects = sent(&mut game, "C_SELECT_USER");
    assert_eq!(selects.len(), 1);
    let select = game
        .connection()
        .dispatch
        .parse_packet("C_SELECT_USER", Some(1), &selects[0])
        .unwrap();
    assert_eq!(select["id"], FieldValue::Int32(20));
}

#[test]
fn yarm_relog_swaps_between_ngsp_and_ping_remover_in_both_directions() {
    let picks = json!({"enabled":true,"classes":{"warrior":PING_REMOVER,"lancer":NGSP}});
    let Some(games) = EmulatorGames::new(PING_REMOVER, Some(picks)) else { return };
    let mut game = games.open(&[
        "command",
        "library",
        "tera-game-state",
        "yarm",
        NGSP,
        PING_REMOVER,
        SWAPPER,
    ]);
    // Register character list with YARM before first login.
    packet(
        &mut game,
        "S_GET_USER_LIST",
        18,
        json!({
            "characters": [
                {"id": 101, "name": "WarOne", "class": 0, "position": 1},
                {"id": 202, "name": "LanceTwo", "class": 1, "position": 2}
            ]
        }),
    );
    // Log into Warrior (Ping Remover).
    games.login(&mut game, 0);
    assert_eq!(EmulatorGames::on(&game), [PING_REMOVER]);
    assert!(!games.cast(&mut game, 10100).is_empty(), "Ping Remover predicts Warrior skill");

    // Trigger YARM relog while out of combat and verify the full lobby -> C_SELECT_USER handshake.
    let yarm_relog = |games: &EmulatorGames, game: &mut ModSession, current_id: u64, target: &str, expected_id: i32, next_class: u32| {
        packet(game, "S_USER_STATUS", 3, json!({"gameId": current_id, "status": 0, "bySkill": false}));
        game.connection().dispatch.emitted_packets.clear();
        assert!(game.execute(&format!("relog {target}")).unwrap());
        assert_eq!(sent(game, "C_RETURN_TO_LOBBY").len(), 1, "YARM sends C_RETURN_TO_LOBBY");
        packet(game, "S_PREPARE_RETURN_TO_LOBBY", 1, json!({"time": 0}));
        assert_eq!(sent(game, "S_RETURN_TO_LOBBY").len(), 1, "YARM sends fake S_RETURN_TO_LOBBY");
        games.lobby(game);
        game.tick().unwrap();
        let selects = sent(game, "C_SELECT_USER");
        assert_eq!(selects.len(), 1, "YARM selects {target}");
        let parsed = game.connection().dispatch.parse_packet("C_SELECT_USER", Some(1), &selects[0]).unwrap();
        assert_eq!(parsed["id"], FieldValue::Int32(expected_id));
        games.login(game, next_class);
    };

    // YARM relog: Warrior (Ping Remover) -> Lancer (NGSP).
    yarm_relog(&games, &mut game, 1000, "LanceTwo", 202, 1);
    assert_eq!(EmulatorGames::on(&game), [NGSP]);
    assert!(!games.cast(&mut game, 10100).is_empty(), "NGSP predicts Lancer skill after YARM relog");

    // YARM relog: Lancer (NGSP) -> Warrior (Ping Remover).
    yarm_relog(&games, &mut game, 1001, "WarOne", 101, 0);
    assert_eq!(EmulatorGames::on(&game), [PING_REMOVER]);
    assert!(!games.cast(&mut game, 10100).is_empty(), "Ping Remover predicts Warrior skill after YARM relog");

    // Swapping back to Ping Remover also succeeds if Ping Remover's config.json is absent.
    yarm_relog(&games, &mut game, 1000, "LanceTwo", 202, 1);
    assert_eq!(EmulatorGames::on(&game), [NGSP]);
    fs::remove_file(games.file(PING_REMOVER)).unwrap();
    yarm_relog(&games, &mut game, 1001, "WarOne", 101, 0);
    assert_eq!(EmulatorGames::on(&game), [PING_REMOVER]);
    assert!(!games.cast(&mut game, 10100).is_empty(), "Ping Remover works even when config.json was absent");
}
