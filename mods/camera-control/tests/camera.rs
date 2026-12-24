//! The whole mod in a connection without a game.
use serde_json::{json, Value};
use std::{
    fs,
    path::Path,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Mutex,
    },
};
use toolbox_core::{FieldValue, PaddingTable, ProtocolCatalog, ProxyConnection};
use toolbox_mod_camera_control::{ID, PLUGIN};
use toolbox_native::{
    profile::{init_demo, Module, Profile},
    session::ModSession,

    transport::ConnectionHandler,
};

// The numbers of the messages in the demo profile, and one more.
const LOGIN: u16 = 4;
const TOPO: u16 = 5;
const SPAWN: u16 = 6;
const FOV: u16 = 7;
const DISTANCE: u16 = 8;
const LIFE: u16 = 99;

struct Game {
    session: ModSession,
    time: Arc<AtomicU64>,
    shakes: Arc<Mutex<Vec<Value>>>,
}
impl Game {
    /// `dies`: whether this patch has the messages about dying as the mod knows them.
    fn open(root: &Path, dies: bool) -> Self {
        toolbox_native::plugins::use_built_in(&[&PLUGIN]);
        init_demo(root).unwrap();
        let data = root.join("data");
        if dies {
            let mut numbers: Value = serde_json::from_slice(&fs::read(data.join("data.json")).unwrap()).unwrap();
            numbers["maps"]["1"]["S_CREATURE_LIFE"] = json!(LIFE);
            fs::write(data.join("data.json"), numbers.to_string()).unwrap();
            for (name, fields) in [
                ("S_CREATURE_LIFE", "uint64 gameId\nvec3 loc\nbool alive"),
                ("S_SPAWN_ME", "uint64 gameId\nvec3 loc\nangle w\nbool alive"),
            ] {
                fs::write(data.join(format!("definitions/{name}.3.def")), fields).unwrap();
            }
        }
        let catalog = Arc::new(ProtocolCatalog::load(&data, "pc", 100).unwrap());
        let mut connection = ProxyConnection::new(catalog, Arc::new(PaddingTable::default()), 1, 100, 0, "pc", false);
        connection.state = 2;
        let mut profile = Profile::load(root).unwrap();
        profile.modules.push(Module {
            id: ID.into(),
            enabled: true,
            implementation: "native-fixture".into(),
            source_hash: String::new(),
            settings_hash: String::new(),
            dependencies: vec![],
            conflicts: vec![],
            reason: String::new(),
            command_prefix: "Camera Control".into(),
            reloadable: false,
        });
        let (time, shakes) = (Arc::new(AtomicU64::new(0)), Arc::new(Mutex::new(Vec::new())));
        let (now, wall, calls) = (time.clone(), time.clone(), shakes.clone());
        let session = ModSession::with_clock(
            root,
            &profile,
            connection,
            Arc::new(move |how| {
                calls.lock().unwrap().push(how);
                Ok(())
            }),
            "eme",
            "live",
            Arc::new(move || now.load(Ordering::Acquire)),
            Arc::new(move || 1_700_000_000_000 + wall.load(Ordering::Acquire)),
        )
        .unwrap();
        assert_eq!(session.active_modules(), [ID], "{:?}", session.runtime_errors());
        Self { session, time, shakes }
    }
    /// Whether the message reaches the game.
    fn packet(&mut self, code: u16, body: &[u8], fake: bool) -> bool {
        let mut raw = (body.len() as u16 + 4).to_le_bytes().to_vec();
        raw.extend(code.to_le_bytes());
        raw.extend(body);
        self.session.connection().dispatch.handle(raw, true, fake).unwrap().is_some()
    }
    fn at(&mut self, time: u64) {
        self.time.store(time, Ordering::Release);
        self.session.tick().unwrap();
        assert_eq!(self.session.runtime_errors(), Vec::<String>::new());
        assert!(self.session.connection().dispatch.hook_errors.is_empty());
    }
    fn shaken(&self) -> usize {
        self.shakes.lock().unwrap().len()
    }
    fn say(&mut self, line: &str) {
        assert!(self.session.execute(line).unwrap());
    }
}

#[test]
fn the_camera_is_set_after_loading_and_after_every_change() {
    let temporary = tempfile::tempdir().unwrap();
    let mut game = Game::open(&temporary.path().join("native"), false);
    game.at(0);
    // A first stray spawn does not leave a loading screen.
    game.packet(SPAWN, &[], false);
    game.at(2000);
    assert_eq!(game.shaken(), 0);
    game.packet(LOGIN, &[], false);
    game.packet(SPAWN, &[], false);
    game.packet(SPAWN, &[], false);
    game.at(2999);
    assert_eq!(game.shaken(), 0);
    game.at(3000);
    assert_eq!(*game.shakes.lock().unwrap(), [json!({"enabled":true,"power":1,"speed":1})]);
    game.at(5000);
    assert_eq!(game.shaken(), 1);
    // The server may set the camera as long as the player doesn't.
    assert!(game.packet(DISTANCE, &[0; 9], false));

    game.say("camera fov 90");
    game.say("CAMERA distance -1.5");
    let before = game.session.connection().dispatch.emitted_packets.len();
    game.at(5000);
    assert_eq!(game.shaken(), 2, "Both changes at once");
    let dispatch = &mut game.session.connection().dispatch;
    let sent: Vec<_> = dispatch.emitted_packets[before..].iter().map(|packet| packet.data.clone()).collect();
    assert_eq!(sent.len(), 2);
    let fov = dispatch.parse_packet("S_STEER_DEBUG_COMMAND", Some(1), &sent[0]).unwrap();
    assert_eq!(fov["command"], FieldValue::String("fov 90".into()));
    let distance = dispatch.parse_packet("S_DUNGEON_CAMERA_SET", Some(1), &sent[1]).unwrap();
    assert_eq!((&distance["default"], &distance["enabled"]), (&FieldValue::UInt32(u32::MAX), &FieldValue::Bool(true)));

    // Now only Toolbox sets it.
    for code in [FOV, DISTANCE] {
        assert!(!game.packet(code, &[], false));
        assert!(game.packet(code, &[], true));
    }
    game.say("camera shake off");
    game.at(5001);
    assert_eq!(game.shakes.lock().unwrap().last().unwrap()["enabled"], false);
    game.say("camera distance disable");
    assert!(game.packet(DISTANCE, &[], false));
    let saved: Value = serde_json::from_slice(&fs::read(temporary.path().join("native/camera-control.json")).unwrap()).unwrap();
    assert_eq!((&saved["data"]["fovValue"], &saved["data"]["distanceEnabled"]), (&json!(90.0), &json!(false)));
}

#[test]
fn dying_and_reviving_puts_the_saved_camera_back() {
    fn life(player: u64, alive: bool) -> (u16, Vec<u8>) {
        (LIFE, [&player.to_le_bytes()[..], &[0; 12], &[alive.into()]].concat())
    }
    fn spawn(player: u64, alive: bool) -> (u16, Vec<u8>) {
        (SPAWN, [&player.to_le_bytes()[..], &[0; 14], &[alive.into()]].concat())
    }
    let temporary = tempfile::tempdir().unwrap();
    let mut game = Game::open(&temporary.path().join("native"), true);
    let mut now = 0;
    // Gets the messages, lets the delay pass, and says how often the camera was set.
    let mut step = |messages: Vec<(u16, Vec<u8>)>| {
        for (code, body) in messages {
            game.packet(code, &body, false);
        }
        let before = game.shaken();
        game.at(now + 999);
        assert_eq!(game.shaken(), before);
        game.at(now + 1000);
        now += 5000;
        game.at(now);
        game.shaken() - before
    };
    let (me, other) = (100, 200);
    let topo = || (TOPO, vec![]);
    assert_eq!(step(vec![(LOGIN, vec![]), topo(), spawn(me, true)]), 1, "login");
    // Somebody else, or a repeated spawn, changes nothing.
    assert_eq!(step(vec![life(other, false), life(other, true)]), 0, "others");
    assert_eq!(step(vec![spawn(me, true)]), 0, "alive spawn");
    assert_eq!(step(vec![life(me, false)]), 1, "death");
    assert_eq!(step(vec![life(me, true)]), 1, "revived on the spot");
    assert_eq!(step(vec![life(me, false)]), 1, "second death");
    assert_eq!(step(vec![spawn(me, true)]), 1, "revived nearby, no loading screen");
    assert_eq!(step(vec![life(me, false)]), 1, "third death");
    assert_eq!(step(vec![topo(), spawn(me, true)]), 1, "revived after loading");
}

