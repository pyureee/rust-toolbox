use serde_json::{json, Value};
use std::{
    io::{Read, Write},
    net::{TcpListener, TcpStream},
    sync::Arc,
    thread,
    time::{Duration, Instant},
};
use toolbox_core::{PaddingTable, ProtocolCatalog, ProxyConnection};
use toolbox_native::{
    external::{Connection, Hub},
    profile::{Module, Profile},
    query::Broker,
    session::{ClientServices, ModSession},
    transport::ConnectionHandler,
};
fn session(root: &std::path::Path, hub: Arc<Hub>, server: Value) -> Option<ModSession> {
    std::fs::create_dir_all(root.join("modules/command")).unwrap();
    std::fs::write(root.join("modules/command/config.json"),r#"{"version":3,"data":{"silent_mode":false,"login_message":false,"private_channel_name":"Toolbox","public_enable":true,"hide_module_names":false}}"#).unwrap();
    let source = toolbox_native::test_env::reference_dir()?;
    let mut connection = ProxyConnection::new(
        Arc::new(ProtocolCatalog::load(&source.join("data"), "pc", 100).unwrap()),
        Arc::new(PaddingTable::default()),
        376012,
        100,
        2,
        "pc",
        false,
    );
    connection.state = 2;
    let profile = Profile {
        format_version: 2,
        interface_listen: "127.0.0.1:0".parse().unwrap(),
        protocol_version: 376012,
        major_patch_version: 100,
        minor_patch_version: 2,
        platform: "pc".into(),
        camera_enabled: false,
        modules: vec![Module {
            id: "external-interface".into(),
            enabled: true,
            implementation: "native-fixture".into(),
            source_hash: String::new(),
            settings_hash: String::new(),
            dependencies: vec![],
            conflicts: vec![],
            reason: String::new(),
            command_prefix: "external-interface".into(),
            reloadable: false,
        }],
        camera_settings: "camera-control.json".into(),
        check_integrity: false,
    };
    Some(ModSession::new_with_services(
        root,
        &profile,
        connection,
        Arc::new(|_| Ok(())),
        "eme",
        "live",
        ClientServices {
            shared: None,
            game_pid: 0,
            input: None,
            web: None,
            external: Some(Connection {
                hub,
                language: "GER".into(),
                server: server.clone(),
            }),
            client_id: 1,
            server_id: server["id"].clone(),
            server_name: "Example".into(),
            language: "ger".into(),
            queries: Broker::new(Arc::new(|_, _, _| Ok(())), Arc::new(|| 0)),
            data: None,
            settings: toolbox_native::settings::Bank::new(root),
            random: Arc::new(|| 0.5),
        },
    )
    .unwrap())
}
fn rpc(hub: &Arc<Hub>, session: &mut ModSession, request: Value) -> Value {
    let hub = hub.clone();
    let worker = thread::spawn(move || hub.rpc(&request));
    let deadline = Instant::now() + Duration::from_secs(3);
    while !worker.is_finished() {
        assert!(Instant::now() < deadline);
        session.tick().unwrap();
        thread::sleep(Duration::from_millis(1));
    }
    worker.join().unwrap()
}
fn bytes(text: &str) -> Vec<u8> {
    (0..text.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&text[i..i + 2], 16).unwrap())
        .collect()
}
fn dispatch(session: &mut ModSession, raw: Vec<u8>, incoming: bool) {
    session
        .connection()
        .dispatch
        .handle(raw, incoming, false)
        .unwrap();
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
}
fn wait_peers(hub: &Hub, count: usize) {
    let deadline = Instant::now() + Duration::from_secs(2);
    while hub.peer_count() != count {
        assert!(Instant::now() < deadline, "peer count {}", hub.peer_count());
        thread::sleep(Duration::from_millis(1));
    }
}
#[test]
fn rpc_metadata_mutations_and_definitions_match_the_original_contract() {
    let Some(reference) =
        toolbox_native::test_env::docs_json("native-external-interface-reference.json")
    else {
        return;
    };
    let hub = Hub::bind(
        "127.0.0.1:0".parse().unwrap(),
        "127.0.0.1:0".parse().unwrap(),
    )
    .unwrap();
    let temp = tempfile::tempdir().unwrap();
    for case in reference["cases"].as_array().unwrap().iter().take(7) {
        let mut result = hub.rpc(&case["request"]);
        if case["request"]["method"] == "getToolboxPID" {
            assert_eq!(result["result"], json!(std::process::id()));
            result["result"] = json!("PID");
        }
        assert_eq!(result, case["response"]);
    }
    let Some(mut session) = session(
        temp.path(),
        hub.clone(),
        json!({"id":1,"name":"Example","address":"127.0.0.1","port":7801}),
    ) else {
        hub.stop();
        return;
    };
    for case in reference["cases"].as_array().unwrap().iter().skip(7) {
        let mut request = case["request"].clone();
        let export = request["method"] == "dumpMapSync";
        if export {
            request["params"]["path"] = json!(temp.path().join("map.txt"));
        }
        let result = rpc(&hub, &mut session, request);
        assert_eq!(result, case["response"], "{}", case["request"]);
        if export {
            let text = std::fs::read_to_string(temp.path().join("map.txt")).unwrap();
            assert!(text.lines().any(|line| line == "C_EXT_TEST 65333"));
        }
    }
    let event = toolbox_native::packet::event(
        &mut session.connection().dispatch,
        "C_EXT_TEST",
        1,
        &json!({"id":7,"text":"native"}),
    )
    .unwrap();
    let raw = session
        .connection()
        .dispatch
        .write_packet_bytes("C_EXT_TEST", Some(1), &event)
        .unwrap();
    assert_eq!(
        session
            .connection()
            .dispatch
            .parse_packet("C_EXT_TEST", Some(1), &raw)
            .unwrap(),
        event
    );
    for (language, expected) in reference["languages"].as_object().unwrap() {
        let actual = toolbox_native::external::region(language)
            .map(str::to_owned)
            .unwrap_or_else(|error| error);
        assert_eq!(json!(actual), *expected);
    }
    drop(session);
    assert_eq!(
        hub.rpc(&json!({"method":"getServerId","id":1}))["result"],
        0
    );
    hub.stop();
}
#[test]
fn raw_stream_replays_login_cache_then_streams_live_and_removes_owned_hooks() {
    let Some(reference) =
        toolbox_native::test_env::docs_json("native-external-interface-reference.json")
    else {
        return;
    };
    let hub = Hub::bind(
        "127.0.0.1:0".parse().unwrap(),
        "127.0.0.1:0".parse().unwrap(),
    )
    .unwrap();
    let temp = tempfile::tempdir().unwrap();
    let Some(mut session) = session(temp.path(), hub.clone(), json!({"id":1})) else {
        hub.stop();
        return;
    };
    for raw in reference["stream"]["initial"].as_array().unwrap() {
        dispatch(&mut session, bytes(raw.as_str().unwrap()), false);
    }
    let mut first = TcpStream::connect(hub.data_address().unwrap()).unwrap();
    first
        .set_read_timeout(Some(Duration::from_secs(1)))
        .unwrap();
    wait_peers(&hub, 1);
    let expected: Vec<_> = reference["stream"]["replay"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|v| bytes(v.as_str().unwrap()))
        .collect();
    let mut actual = vec![0; expected.len()];
    first.read_exact(&mut actual).unwrap();
    assert_eq!(actual, expected);
    let code = session
        .connection()
        .dispatch
        .opcode_for_name("C_SELECT_USER")
        .unwrap();
    dispatch(
        &mut session,
        vec![6, 0, code as u8, (code >> 8) as u8, 3, 0],
        false,
    );
    let mut second = TcpStream::connect(hub.data_address().unwrap()).unwrap();
    second
        .set_read_timeout(Some(Duration::from_millis(100)))
        .unwrap();
    wait_peers(&hub, 2);
    session.execute("ext add S_RESPONSE_GAMESTAT_PONG").unwrap();
    let raw = bytes(reference["stream"]["live"][0].as_str().unwrap());
    dispatch(&mut session, raw.clone(), true);
    let mut actual = vec![0; raw.len()];
    second.read_exact(&mut actual).unwrap();
    assert_eq!(actual, raw);
    // Source rem passes a name to an API requiring a hook handle and fails to
    // remove it. Native ownership fixes that defect; no duplicate/stale hook.
    session.execute("ext rem S_RESPONSE_GAMESTAT_PONG").unwrap();
    dispatch(
        &mut session,
        bytes(
            reference["stream"]["legacyAfterRemoval"][0]
                .as_str()
                .unwrap(),
        ),
        true,
    );
    assert!(second.read(&mut [0u8; 1]).is_err());
    let address = hub.data_address().unwrap();
    drop(session);
    assert!(hub.data_address().is_none());
    assert!(TcpListener::bind(address).is_ok());
    hub.stop();
}
fn http(address: std::net::SocketAddr, request: &Value, chunked: bool) -> Value {
    let mut stream = TcpStream::connect(address).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(2)))
        .unwrap();
    let body = serde_json::to_vec(request).unwrap();
    if chunked {
        write!(stream,"POST / HTTP/1.1\r\nHost: localhost\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n{:x}\r\n",body.len()).unwrap();
        stream.write_all(&body).unwrap();
        stream.write_all(b"\r\n0\r\n\r\n").unwrap();
    } else {
        write!(
            stream,
            "POST / HTTP/1.1\r\nHost: localhost\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            body.len()
        )
        .unwrap();
        stream.write_all(&body).unwrap();
    }
    let mut response = vec![];
    stream.read_to_end(&mut response).unwrap();
    let boundary = response.windows(4).position(|v| v == b"\r\n\r\n").unwrap() + 4;
    let headers = String::from_utf8_lossy(&response[..boundary]);
    let length = headers
        .lines()
        .find_map(|line| line.strip_prefix("Content-Length: "))
        .unwrap()
        .parse::<usize>()
        .unwrap();
    assert_eq!(response.len() - boundary, length);
    serde_json::from_slice(&response[boundary..]).unwrap()
}
#[test]
fn http_supports_chunked_json_unicode_and_releases_all_owned_ports() {
    let hub = Hub::bind(
        "127.0.0.1:0".parse().unwrap(),
        "127.0.0.1:0".parse().unwrap(),
    )
    .unwrap();
    let address = hub.http_address().unwrap();
    assert!(Hub::bind(address, "127.0.0.1:0".parse().unwrap()).is_err());
    let temp = tempfile::tempdir().unwrap();
    let Some(session) = session(
        temp.path(),
        hub.clone(),
        json!({"id":1,"name":"測試伺服器"}),
    ) else {
        hub.stop();
        return;
    };
    assert_eq!(
        http(address, &json!({"method":"getServerInfo","id":"雪"}), false)["result"]["name"],
        "測試伺服器"
    );
    assert_eq!(
        http(address, &json!({"method":"getServerId","id":2}), true)["result"],
        1
    );
    drop(session);
    hub.stop();
    assert!(TcpListener::bind(address).is_ok());
}
#[test]
fn reconnect_selects_a_live_session_and_pending_mutations_wake_the_actor() {
    let hub = Hub::bind(
        "127.0.0.1:0".parse().unwrap(),
        "127.0.0.1:0".parse().unwrap(),
    )
    .unwrap();
    let first = tempfile::tempdir().unwrap();
    let second = tempfile::tempdir().unwrap();
    let Some(session1) = session(first.path(), hub.clone(), json!({"id":1})) else { return; };
    let Some(mut session2) = session(second.path(), hub.clone(), json!({"id":2})) else { return; };
    assert_eq!(
        hub.rpc(&json!({"method":"getServerId","id":1}))["result"],
        1
    );
    drop(session1);
    assert_eq!(
        hub.rpc(&json!({"method":"getServerId","id":2}))["result"],
        2
    );
    let (tx, rx) = crossbeam_channel::bounded(8);
    session2.set_waker(Arc::new(move || {
        let _ = tx.try_send(());
    }));
    let _ = rx.try_recv();
    let remote = hub.clone();
    let request = thread::spawn(move || {
        remote.rpc(&json!({"method":"addOpcode","params":{"opcodeName":"C_WAKE_TEST","opcode":65332},"id":3}))
    });
    rx.recv_timeout(Duration::from_secs(1)).unwrap();
    session2.tick().unwrap();
    assert_eq!(request.join().unwrap(), json!({"jsonrpc":"2.0","id":3}));
    assert_eq!(
        session2
            .connection()
            .dispatch
            .opcode_for_name("C_WAKE_TEST"),
        Some(65332)
    );
    drop(session2);
    hub.stop();
}
#[test]
fn a_connected_program_gets_every_chosen_packet_unchanged_and_in_order() {
    let hub = Hub::bind(
        "127.0.0.1:0".parse().unwrap(),
        "127.0.0.1:0".parse().unwrap(),
    )
    .unwrap();
    let temp = tempfile::tempdir().unwrap();
    let Some(mut session) = session(temp.path(), hub.clone(), json!({"id":1})) else {
        hub.stop();
        return;
    };
    let mut code = |name| session.connection().dispatch.opcode_for_name(name).unwrap().to_le_bytes();
    let (select, pong) = (code("C_SELECT_USER"), code("S_RESPONSE_GAMESTAT_PONG"));
    dispatch(&mut session, vec![6, 0, select[0], select[1], 3, 0], false);
    let mut program = TcpStream::connect(hub.data_address().unwrap()).unwrap();
    program.set_read_timeout(Some(Duration::from_secs(1))).unwrap();
    wait_peers(&hub, 1);
    session.execute("ext add S_RESPONSE_GAMESTAT_PONG").unwrap();
    // Longer than the connection waits for data at a time.
    thread::sleep(Duration::from_millis(250));
    let mut sent = vec![];
    for number in 0..50u8 {
        let raw = vec![6, 0, pong[0], pong[1], number, 0];
        sent.extend_from_slice(&raw);
        dispatch(&mut session, raw, true);
    }
    let mut received = vec![0; sent.len()];
    program.read_exact(&mut received).unwrap();
    assert_eq!(received, sent);
    drop(program);
    wait_peers(&hub, 0);
    drop(session);
    hub.stop();
}
