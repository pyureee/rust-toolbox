use serde_json::{json, Value};
use std::{
    fs,
    io::{BufRead, BufReader, Read, Write},
    net::{TcpListener, TcpStream},
    process::{Child, ChildStdin, Command, Stdio},
    sync::mpsc::{sync_channel, Receiver},
    thread,
    time::{Duration, Instant},
};
use toolbox_core::{FieldValue, PaddingTable, ProtocolCatalog, Session};
use toolbox_native::{engine::Engine, profile::init_demo};

struct Host {
    child: Child,
    input: Option<ChildStdin>,
    output: Receiver<Value>,
}
impl Host {
    fn start(root: &std::path::Path) -> (Self, Value) {
        let mut command = Command::new(env!("CARGO_BIN_EXE_toolbox-native"));
        command
            .args(["serve", "--profile"])
            .arg(root)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(0x08000000);
        }
        let mut child = command.spawn().unwrap();
        let input = child.stdin.take();
        let stdout = child.stdout.take().unwrap();
        let (tx, output) = sync_channel(32);
        thread::spawn(move || {
            for line in BufReader::new(stdout).lines() {
                let Ok(line) = line else { break };
                let Ok(value) = serde_json::from_str(&line) else {
                    break;
                };
                if tx.send(value).is_err() {
                    break;
                }
            }
        });
        let mut host = Self {
            child,
            input,
            output,
        };
        let ready = host.read();
        assert_eq!(ready["event"], "ready");
        (host, ready)
    }
    fn read(&mut self) -> Value {
        self.output
            .recv_timeout(Duration::from_secs(5))
            .expect("Native CLI reply timed out")
    }
    fn send(&mut self, value: Value) -> Value {
        writeln!(self.input.as_mut().unwrap(), "{value}").unwrap();
        self.input.as_mut().unwrap().flush().unwrap();
        self.read()
    }
    fn stop(&mut self) {
        self.input.take();
        let stopped = self.read();
        assert_eq!(stopped["event"], "stopped");
        assert_eq!(stopped["state"]["active_connections"], 0);
        let deadline = Instant::now() + Duration::from_secs(5);
        while self.child.try_wait().unwrap().is_none() {
            assert!(Instant::now() < deadline, "CLI shutdown timed out");
            thread::sleep(Duration::from_millis(5));
        }
        assert!(self.child.wait().unwrap().success());
    }
}
impl Drop for Host {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn frame(stream: &mut TcpStream, command: &str, data: Value) {
    let mut bytes = serde_json::to_vec(&json!({"command":command,"data":data})).unwrap();
    bytes.push(0);
    stream.write_all(&bytes).unwrap();
}
fn read_frame(stream: &mut TcpStream) -> Value {
    let mut bytes = Vec::new();
    loop {
        let mut b = [0];
        stream.read_exact(&mut b).unwrap();
        if b[0] == 0 {
            break;
        }
        bytes.push(b[0]);
    }
    serde_json::from_slice(&bytes).unwrap()
}
fn handshake(mut stream: TcpStream, server: bool) -> (TcpStream, Session) {
    stream
        .set_read_timeout(Some(Duration::from_secs(3)))
        .unwrap();
    stream.set_nodelay(true).unwrap();
    let mut crypto = Session::new(1, 100);
    crypto.client_keys = [[0x11; 128], [0x22; 128]];
    crypto.server_keys = [[0x33; 128], [0x44; 128]];
    let mut buffer = [0; 128];
    if server {
        stream.write_all(&[1, 0, 0, 0]).unwrap();
    } else {
        stream.read_exact(&mut buffer[..4]).unwrap();
        assert_eq!(&buffer[..4], &[1, 0, 0, 0]);
    }
    for i in 0..2 {
        if server {
            stream.read_exact(&mut buffer).unwrap();
            stream.write_all(&crypto.server_keys[i]).unwrap();
        } else {
            stream.write_all(&crypto.client_keys[i]).unwrap();
            stream.read_exact(&mut buffer).unwrap();
        }
    }
    crypto.init();
    (stream, crypto)
}

fn packet(stream: &mut TcpStream, crypto: &mut Session) -> Vec<u8> {
    let mut header = [0; 4];
    stream.read_exact(&mut header).unwrap();
    crypto.apply_from_server(&mut header);
    let size = u16::from_le_bytes([header[0], header[1]]) as usize;
    assert!(size >= 4);
    let mut tail = vec![0; size - 4];
    stream.read_exact(&mut tail).unwrap();
    crypto.apply_from_server(&mut tail);
    [header.to_vec(), tail].concat()
}

/// A game that is connected through Toolbox to a server that says nothing.
fn connect(interface_address: &str) -> (TcpStream, TcpStream, Session, String, thread::JoinHandle<()>) {
    let upstream = TcpListener::bind("127.0.0.1:0").unwrap();
    let target = upstream.local_addr().unwrap();
    let upstream_worker = thread::spawn(move || {
        let (stream, _) = upstream.accept().unwrap();
        let (mut stream, _crypto) = handshake(stream, true);
        // Keep the server idle: any camera packet must originate in Rust.
        let mut eof = [0; 1];
        assert_eq!(stream.read(&mut eof).unwrap(), 0);
    });
    let mut interface = TcpStream::connect(interface_address).unwrap();
    interface
        .set_read_timeout(Some(Duration::from_secs(3)))
        .unwrap();
    frame(
        &mut interface,
        "info",
        json!({"language":"USA","majorPatchVersion":100,"minorPatchVersion":0}),
    );
    frame(
        &mut interface,
        "ready",
        json!({"protocolVersion":1,"protocol":{},"sysmsg":{}}),
    );
    frame(
        &mut interface,
        "get_sls",
        json!({"servers":[{"id":1,"ip":"127.0.0.1","port":target.port(),"title":"Fixture"}],"default_server_id":1}),
    );
    let sls = read_frame(&mut interface);
    assert_eq!(sls["command"], "sls");
    let route = sls["data"]["servers"][0]["port"].as_u64().unwrap();
    let proxy_address = format!("127.0.0.1:{route}");
    let (client, crypto) = handshake(TcpStream::connect(&proxy_address).unwrap(), false);
    (interface, client, crypto, proxy_address, upstream_worker)
}

#[test]
fn camera_control_reaches_the_game_through_the_whole_engine() {
    let temporary = tempfile::tempdir().unwrap();
    let root = temporary.path().join("native");
    init_demo(&root).unwrap();
    toolbox_native::plugins::use_built_in(&[&toolbox_mod_camera_control::PLUGIN]);
    let mut config: Value = serde_json::from_slice(&fs::read(root.join("profile.json")).unwrap()).unwrap();
    config["modules"] = json!([{"id":"camera-control","enabled":true,"implementation":"native-fixture","sourceHash":"","settingsHash":"",
        "dependencies":[],"conflicts":[],"reason":"","commandPrefix":"Camera Control","reloadable":false}]);
    fs::write(root.join("profile.json"), serde_json::to_vec(&config).unwrap()).unwrap();
    let mut engine = Engine::start(&root).unwrap();
    let address = engine.snapshot().interface_address.unwrap().to_string();
    let (mut interface, mut client, mut crypto, _, upstream_worker) = connect(&address);
    let deadline = Instant::now() + Duration::from_secs(5);
    while engine.snapshot().status != "Running" {
        assert!(Instant::now() < deadline, "{:?}", engine.snapshot());
        thread::sleep(Duration::from_millis(5));
    }
    engine.control(json!({"command":"camera","args":["fov","95"]})).unwrap();
    let shake = read_frame(&mut interface);
    assert_eq!(shake["command"], "camerashake");
    let raw = packet(&mut client, &mut crypto);
    let catalog =
        std::sync::Arc::new(ProtocolCatalog::load(&root.join("data"), "pc", 100).unwrap());
    let mut dispatch = toolbox_core::Dispatch::new(
        catalog,
        std::sync::Arc::new(PaddingTable::default()),
        1,
        100,
        0,
        "pc",
        false,
    );
    assert_eq!(
        dispatch
            .parse_packet("S_STEER_DEBUG_COMMAND", Some(1), &raw)
            .unwrap()["command"],
        FieldValue::String("fov 95".into())
    );
    assert_eq!(engine.snapshot().errors, Vec::<String>::new());
    engine.stop();
    drop((client, interface));
    upstream_worker.join().unwrap();
}

#[test]
fn standalone_cli_routes_client_and_saves_camera_edits_without_legacy_runtime() {
    let temporary = tempfile::tempdir().unwrap();
    let root = temporary.path().join("native");
    init_demo(&root).unwrap();
    assert!(!root.join("node_modules").exists());
    assert!(!root.join("mods").exists());
    let (mut host, ready) = Host::start(&root);
    let interface_address = ready["state"]["interface_address"].as_str().unwrap().to_owned();
    let (interface, client, _crypto, proxy_address, upstream_worker) = connect(&interface_address);
    let changed = host.send(json!({"command":"camera","args":["fov","95"]}));
    assert_eq!(changed["ok"], true);
    let status = host.send(json!({"command":"status"}));
    assert_eq!(status["result"]["status"], "Running");
    let running = status["result"].clone();
    host.stop();
    drop(client);
    drop(interface);
    upstream_worker.join().unwrap();
    assert!(TcpStream::connect(&proxy_address).is_err());
    assert!(TcpStream::connect(&interface_address).is_err());
    let (mut host, _) = Host::start(&root);
    let saved = host.send(json!({"command":"settings"}));
    assert_eq!(saved["result"]["camera"]["fovValue"], 95.0);
    host.stop();
    // Root contains only native metadata/locks, settings and text definitions.
    let saved: Value =
        serde_json::from_slice(&fs::read(root.join("camera-control.json")).unwrap()).unwrap();
    assert_eq!(saved["data"]["fovValue"], 95.0);
    if let Some(directory) = std::env::var_os("TOOLBOX_NATIVE_EVIDENCE") {
        let path = std::path::PathBuf::from(directory);
        fs::create_dir_all(&path).unwrap();
        fs::write(path.join("native-host-verification.json"),serde_json::to_vec_pretty(&json!({
            "passed":true,"binary":env!("CARGO_BIN_EXE_toolbox-native"),"initial_state":ready,"running_state":running,
            "profile_runtime_files":"Native JSON, locks and .def files only; no mods or node_modules directory",
            "route":"info -> ready -> get_sls -> native listener -> encrypted session",
            "active_setting":"camera fov 95","persisted_fov":saved["data"]["fovValue"],
            "shutdown":"stdin EOF joins workers and releases both interface and game listener ports",
            "scope":"Synthetic loopback; no game, injector, scanner, real helper, GUI or all-mod qualification"
        })).unwrap()).unwrap();
    }
}

#[test]
fn encrypted_native_round_trip_measurement_keeps_all_500_responses_identical() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("native");
    init_demo(&root).unwrap();
    let mut config: Value =
        serde_json::from_slice(&fs::read(root.join("profile.json")).unwrap()).unwrap();
    config["cameraEnabled"] = json!(false);
    fs::write(
        root.join("profile.json"),
        serde_json::to_vec(&config).unwrap(),
    )
    .unwrap();
    let upstream = TcpListener::bind("127.0.0.1:0").unwrap();
    let target = upstream.local_addr().unwrap();
    let backend = thread::spawn(move || {
        let (stream, _) = upstream.accept().unwrap();
        let (mut stream, mut crypto) = handshake(stream, true);
        for _ in 0..550 {
            let mut raw = [0; 4];
            stream.read_exact(&mut raw).unwrap();
            crypto.apply_from_client(&mut raw);
            assert_eq!(raw, [4, 0, 2, 0]);
            let mut reply = [4, 0, 1, 0];
            crypto.apply_to_client(&mut reply);
            stream.write_all(&reply).unwrap();
        }
    });
    let mut engine = Engine::start(&root).unwrap();
    let mut interface = TcpStream::connect(engine.snapshot().interface_address.unwrap()).unwrap();
    interface
        .set_read_timeout(Some(Duration::from_secs(3)))
        .unwrap();
    frame(
        &mut interface,
        "info",
        json!({"language":"USA","majorPatchVersion":100}),
    );
    frame(&mut interface, "ready", json!({"protocolVersion":1}));
    frame(
        &mut interface,
        "get_sls",
        json!({"servers":[{"id":1,"ip":"127.0.0.1","port":target.port()}]}),
    );
    let route = read_frame(&mut interface)["data"]["servers"][0]["port"]
        .as_u64()
        .unwrap();
    let (mut client, mut crypto) = handshake(
        TcpStream::connect(format!("127.0.0.1:{route}")).unwrap(),
        false,
    );
    let mut samples = Vec::new();
    for index in 0..550 {
        let started = Instant::now();
        let mut request = [4, 0, 2, 0];
        crypto.apply_to_server(&mut request);
        client.write_all(&request).unwrap();
        assert_eq!(packet(&mut client, &mut crypto), [4, 0, 1, 0]);
        if index >= 50 {
            samples.push(started.elapsed().as_secs_f64() * 1_000_000.0);
        }
    }
    backend.join().unwrap();
    engine.stop();
    samples.sort_by(f64::total_cmp);
    if let Some(directory) = std::env::var_os("TOOLBOX_NATIVE_EVIDENCE") {
        let path = std::path::PathBuf::from(directory);
        fs::create_dir_all(&path).unwrap();
        fs::write(path.join("native-loopback-measurement.json"),serde_json::to_vec_pretty(&json!({
            "passed":true,"warmup":50,"samples":500,"unit":"microseconds per complete round trip",
            "p50":samples[249],"p95":samples[474],"p99":samples[494],"maximum":samples[499],
            "profile":"Synthetic protocol 1, integrity disabled, Camera Control disabled, no other mods",
            "conditions":"One logical CPU, Idle priority; release test harness and proxy in same process",
            "comparison":"Not a paired performance comparison with the hybrid; not a gameplay measurement"
        })).unwrap()).unwrap();
    }
}

#[test]
fn native_host_profile_lock_protocol_mismatch_and_restart_are_explicit() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("native");
    init_demo(&root).unwrap();
    let mut engine = Engine::start(&root).unwrap();
    assert!(Engine::start(&root).is_err());
    let address = engine.snapshot().interface_address.unwrap();
    let mut interface = TcpStream::connect(address).unwrap();
    interface
        .set_read_timeout(Some(Duration::from_secs(2)))
        .unwrap();
    frame(
        &mut interface,
        "info",
        json!({"language":"USA","majorPatchVersion":100}),
    );
    frame(&mut interface, "ready", json!({"protocolVersion":2}));
    frame(
        &mut interface,
        "get_sls",
        json!({"servers":[{"id":1,"ip":"127.0.0.1","port":12345}]}),
    );
    assert_eq!(read_frame(&mut interface)["command"], "error");
    assert_eq!(engine.snapshot().listeners, 0);
    engine.stop();
    drop(engine);
    let mut restarted = Engine::start(&root).unwrap();
    assert_eq!(restarted.snapshot().status, "Ready");
    restarted.stop();
    assert!(TcpStream::connect(address).is_err());
}
