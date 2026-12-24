//! All currently recognized implementations in one isolated native session.
//! No game, scanner, injector, meter, input automation or visible UI is started.
#[path = "support/built_in.rs"]
mod built_in;
mod support;
use serde_json::{json, Value};
use std::sync::{
    atomic::{AtomicU64, Ordering},
    Arc, Mutex,
};
use toolbox_core::{Dispatch, PaddingTable, ProtocolCatalog, ProxyConnection, Session};
use toolbox_native::{
    camera::CameraStore,
    client_data::ClientData,
    profile::Profile,
    query::Broker,
    session::{ClientServices, ModSession},
    transport::ConnectionHandler,
};
#[test]
fn complete_import_preserves_flags_and_all_supported_ports_coexist_in_one_session() {
    built_in::use_mods();
    let Some(source) = toolbox_native::test_env::reference_dir() else {
        return;
    };
    let temporary = tempfile::tempdir().unwrap();
    let root = temporary.path().join("native");
    let imported = toolbox_native::import::import_profile(&source, &root, 376012, 100, 2).unwrap();
    assert!(!imported.source_changed);
    let mut profile = Profile::load(&root).unwrap();
    assert_eq!(profile.modules.len(), 42);
    assert_eq!(profile.modules.iter().filter(|m| m.enabled).count(), 41);
    assert!(
        !profile
            .modules
            .iter()
            .find(|m| m.id == "dynamic-day")
            .unwrap()
            .enabled
    );
    assert!(profile.ensure_startable().is_err());
    let other: Vec<_> = profile.modules.iter()
        .filter(|m| m.implementation != "native-fixture").map(|m| m.id.as_str()).collect();
    // The old Toolbox's own versions of these aren't the ones that were ported.
    assert_eq!(other, ["cards", "shinra-meter-asura", "tera-guide"]);
    // Qualification profile only: never changes the actual imported/preview flags.
    for module in &mut profile.modules {
        if module.implementation != "native-fixture" {
            module.enabled = false;
        }
    }
    // The newly requested port is not in the immutable legacy snapshot.
    // Add it to the coexistence session without changing import expectations.
    profile.modules.push(toolbox_native::profile::Module {
        id: "auto-wine".into(), enabled: true, implementation: "native-fixture".into(),
        source_hash: String::new(), settings_hash: String::new(),
        dependencies: vec!["command".into(),"tera-game-state".into()], conflicts: vec![],
        reason: "Native Auto Wine qualification".into(), command_prefix: "Auto Wine".into(), reloadable: true,
    });
    std::fs::create_dir_all(root.join("modules/auto-wine")).unwrap();
    std::fs::write(root.join("modules/auto-wine/config.json"),r#"{"version":1,"data":{"enabled":true}}"#).unwrap();
    profile.ensure_startable().unwrap();
    let catalog = Arc::new(ProtocolCatalog::load(&root.join("data"), "pc", 100).unwrap());
    let padding = Arc::new(PaddingTable::load_from_file(&root.join("data/padding.json")).unwrap());
    let mut connection = ProxyConnection::new(catalog, padding, 376012, 100, 2, "pc", true);
    let mut client_crypto = Session::new(376012, 100);
    client_crypto.client_keys = [[0x11; 128], [0x22; 128]];
    client_crypto.server_keys = [[0x33; 128], [0x44; 128]];
    connection.on_server_data(&[1, 0, 0, 0]).unwrap();
    for slot in 0..2 {
        connection
            .on_client_data(&client_crypto.client_keys[slot])
            .unwrap();
        connection
            .on_server_data(&client_crypto.server_keys[slot])
            .unwrap();
    }
    connection.to_client_bytes.clear();
    connection.to_server_bytes.clear();
    client_crypto.init();
    let mut server_crypto = client_crypto.clone_keys();
    let requests = Arc::new(Mutex::new(Vec::<Value>::new()));
    let sent = requests.clone();
    let holder: Arc<Mutex<Option<std::sync::Weak<Broker>>>> = Arc::new(Mutex::new(None));
    let weak = holder.clone();
    let broker = Broker::new(
        Arc::new(move |client, _, payload| {
            if payload["query"]
                .as_str()
                .is_some_and(|q| q.starts_with("/SkillData/"))
            {
                if let Some(broker) = weak
                    .lock()
                    .unwrap()
                    .as_ref()
                    .and_then(std::sync::Weak::upgrade)
                {
                    broker.receive(client, json!({"id":payload["id"],"success":true,"data":[]}))?;
                }
            } else {
                sent.lock().unwrap().push(payload);
            }
            Ok(())
        }),
        Arc::new(|| 0),
    );
    *holder.lock().unwrap() = Some(Arc::downgrade(&broker));
    let data = ClientData::start(1, 100, broker.clone()).unwrap();
    for (index, answer) in [
        json!([{"attributes":{"id":10101,"class":"warrior","race":"human","gender":"male"}}]),
        json!([]),
        json!([{"attributes":{"id":13,"channelType":"dungeon"}}]),
        json!([]),
        json!([]),
        json!([]),
        json!([]),
    ]
    .into_iter()
    .enumerate()
    {
        let request = requests.lock().unwrap()[index].clone();
        broker
            .receive(1, json!({"id":request["id"],"success":true,"data":answer}))
            .unwrap();
        data.poll().unwrap();
    }
    let camera = CameraStore::load(&root.join("camera-control.json")).unwrap();
    let bank = toolbox_native::settings::Bank::new(&root);
    let clock = Arc::new(AtomicU64::new(0));
    let elapsed = clock.clone();
    let wall = clock.clone();
    let mut session = ModSession::with_clock_services(
        &root,
        &profile,
        connection,
        camera,
        Arc::new(|_| Ok(())),
        "eme",
        "live",
        Arc::new(move || elapsed.load(Ordering::Acquire)),
        Arc::new(move || 1700000000000 + wall.load(Ordering::Acquire)),
        ClientServices {
            logger: None,
            game_pid: 0,
            input: Some(Arc::new(support::InputRecorder::default())),
            web: Some(Arc::new(support::Translator)),
            external: Some(toolbox_native::external::Connection {
                hub: toolbox_native::external::Hub::bind(
                    "127.0.0.1:0".parse().unwrap(),
                    "127.0.0.1:0".parse().unwrap(),
                )
                .unwrap(),
                language: "GER".into(),
                server: json!({"id":1}),
            }),
            client_id: 1,
            server_id: json!(1),
            server_name: "Offline fixture".into(),
            language: "ger".into(),
            queries: broker,
            data: Some(data),
            settings: bank,
            random: Arc::new(|| 0.5),
        },
    )
    .unwrap();
    let expected = profile
        .modules
        .iter()
        .filter(|module| {
            // Its switch is a setting, so it always runs.
            (module.enabled || module.id == "dynamic-day")
                && !matches!(
                    module.id.as_str(),
                    "camera-control" | "command" | "tera-game-state"
                )
        })
        .count();
    assert_eq!(session.active_modules().len(), expected);
    // All enabled ports must remain quiet at server/character selection, even
    // after encryption succeeds and multiple position intervals have elapsed.
    clock.store(5000, Ordering::Release);
    session.tick().unwrap();
    assert!(
        session.connection().dispatch.emitted_packets.is_empty(),
        "a mod sent a gameplay packet before character login"
    );
    // Reading account/language metadata must preserve authentication bytes.
    // This fixture uses synthetic values, never a real account or ticket.
    let fields = toolbox_native::packet::event(
        &mut session.connection().dispatch,
        "C_LOGIN_ARBITER",
        2,
        &json!({"language":0,"name":"Offline fixture"}),
    )
    .unwrap();
    let mut authentication = session
        .connection()
        .dispatch
        .write_packet_bytes("C_LOGIN_ARBITER", Some(2), &fields)
        .unwrap();
    let expected_authentication = authentication.clone();
    client_crypto.apply_to_server(&mut authentication);
    session
        .connection()
        .on_client_data(&authentication)
        .unwrap();
    let mut forwarded = std::mem::take(&mut session.connection().to_server_bytes);
    server_crypto.apply_from_client(&mut forwarded);
    assert_eq!(forwarded, expected_authentication);
    fn packet(dispatch: &mut Dispatch, name: &str, version: u32, data: Value) {
        let fields = toolbox_native::packet::event(dispatch, name, version, &data).unwrap();
        let raw = dispatch
            .write_packet_bytes(name, Some(version), &fields)
            .unwrap();
        dispatch.handle(raw, name.starts_with("S_"), false).unwrap();
    }
    packet(
        &mut session.connection().dispatch,
        "S_LOGIN_ACCOUNT_INFO",
        3,
        json!({"antiCheatChecksumSeed":12345}),
    );
    packet(
        &mut session.connection().dispatch,
        "S_LOGIN",
        14,
        json!({"gameId":111,"playerId":10,"serverId":1,"templateId":10101,"name":"Offline","alive":true}),
    );
    packet(
        &mut session.connection().dispatch,
        "S_LOAD_TOPO",
        3,
        json!({"zone":13}),
    );
    packet(
        &mut session.connection().dispatch,
        "S_SPAWN_ME",
        3,
        json!({"alive":true,"loc":{"x":0,"y":0,"z":0},"w":0}),
    );
    session.tick().unwrap();
    assert!(
        session.runtime_errors().is_empty(),
        "{:?}",
        session.runtime_errors()
    );
    assert!(
        session.connection().dispatch.hook_errors.is_empty(),
        "{:?}",
        session.connection().dispatch.hook_errors
    );
    assert!(session.library.lock().unwrap().as_ref().unwrap().is_me(111));
    assert!(session.ping.lock().unwrap().is_some());
    assert!(session.model.as_ref().unwrap().me.is(111));
    session.execute("toolbox unload library").unwrap();
    assert!(session.active_modules().contains(&"library".to_owned()), "Core mods stay");
    assert!(session.execute("toolbox unload ping").unwrap());
    assert!(!session
        .active_modules()
        .contains(&"ping-remover-legacy".to_owned()));
    assert!(!session.active_modules().contains(&"ping".to_owned()));
    assert!(!session.execute("pr tracker").unwrap());
    assert!(
        session.runtime_errors().is_empty(),
        "{:?}",
        session.runtime_errors()
    );
    drop(session);
}
