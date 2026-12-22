//! Native Camera Control using the owned runtime and root game-state service.
//!
//! The full command/chat and tera-game-state services are separate migration
//! work. This module exposes the camera command handler to the native host and
//! consumes only the three loading events required by the original mod.
use anyhow::{bail, ensure, Context, Result};
use serde_json::{json, Map, Value};
use std::{
    collections::{BTreeMap, VecDeque},
    fs::{self, File, OpenOptions},
    io::Write,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use toolbox_core::{FieldValue, HookOptions, ProxyConnection};

const CAMERA: &str = "camera-control";
const APPLY_DELAY: Duration = Duration::from_millis(1000);

pub type CameraBridge = Arc<dyn Fn(Value) -> Result<()> + Send + Sync>;
pub type Clock = Arc<dyn Fn() -> Instant + Send + Sync>;

struct StoreState {
    document: Value,
    generation: u64,
}

/// Shared native settings owner. Runtime reads never access a JS schema or
/// migrator. A sibling lock prevents two processes from overwriting settings.
pub struct CameraStore {
    path: PathBuf,
    state: Mutex<StoreState>,
    _lock: File,
}

fn defaults() -> Value {
    json!({"shakeEnabled":true,"shakePower":1,"shakeSpeed":1,
        "fovEnabled":false,"fovValue":71,"distanceEnabled":false,"distanceValue":170})
}

fn validate_data(data: &Value) -> Result<()> {
    ensure!(data.is_object(), "Camera settings data must be an object");
    for key in ["shakeEnabled", "fovEnabled", "distanceEnabled"] {
        ensure!(data[key].is_boolean(), "Camera {key} must be a boolean");
    }
    for key in ["shakePower", "shakeSpeed", "fovValue", "distanceValue"] {
        ensure!(
            data[key].as_f64().is_some_and(f64::is_finite),
            "Camera {key} must be a finite number"
        );
    }
    Ok(())
}

fn migrate(document: Option<Value>) -> Result<Value> {
    let Some(mut document) = document else {
        return Ok(json!({"version":2,"data":defaults()}));
    };
    ensure!(document.is_object(), "Camera settings must be an object");
    if document.get("version").is_none() {
        let mut data = defaults();
        data.as_object_mut()
            .unwrap()
            .extend(document.as_object().unwrap().clone());
        validate_data(&data)?;
        return Ok(json!({"version":2,"data":data}));
    }
    match document["version"].as_f64() {
        Some(2.0) => {}
        Some(1.0) => {
            let mut data = document["data"]
                .as_object()
                .context("Invalid v1 camera data")?
                .clone();
            for (old, new) in [
                ("enabled", "shakeEnabled"),
                ("power", "shakePower"),
                ("speed", "shakeSpeed"),
            ] {
                if let Some(value) = data.remove(old) {
                    data.insert(new.into(), value);
                } else {
                    data.remove(new);
                }
            }
            let standard = defaults();
            for key in ["fovEnabled", "fovValue", "distanceEnabled", "distanceValue"] {
                data.insert(key.into(), standard[key].clone());
            }
            document["version"] = json!(2);
            document["data"] = Value::Object(data);
        }
        _ => bail!("Unsupported camera settings version"),
    }
    validate_data(&document["data"])?;
    Ok(document)
}

impl CameraStore {
    pub fn load(path: &Path) -> Result<Arc<Self>> {
        let parent = path
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        fs::create_dir_all(parent)?;
        let filename = path
            .file_name()
            .context("Choose a camera settings filename")?
            .to_string_lossy();
        let lock = OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(parent.join(format!(".{filename}.lock")))?;
        lock.try_lock()
            .context("Camera settings are already open in another process")?;
        let saved = match fs::read(path) {
            Ok(bytes) => {
                Some(serde_json::from_slice(&bytes).context("Reading camera settings JSON")?)
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
            Err(error) => return Err(error.into()),
        };
        let document = migrate(saved)?;
        Ok(Arc::new(Self {
            path: path.to_owned(),
            state: Mutex::new(StoreState {
                document,
                generation: 0,
            }),
            _lock: lock,
        }))
    }

    pub fn snapshot(&self) -> (u64, Value) {
        let state = self.state.lock().unwrap();
        (state.generation, state.document["data"].clone())
    }

    pub fn generation(&self) -> u64 {
        self.state.lock().unwrap().generation
    }

    fn change(&self, changes: impl FnOnce(&mut Map<String, Value>) -> Result<()>) -> Result<Value> {
        let mut state = self.state.lock().unwrap();
        let mut next = state.document.clone();
        changes(next["data"].as_object_mut().unwrap())?;
        validate_data(&next["data"])?;
        let parent = self
            .path
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        let mut staged = tempfile::NamedTempFile::new_in(parent)?;
        staged.write_all(&serde_json::to_vec_pretty(&next)?)?;
        staged.as_file().sync_all()?;
        staged
            .persist(&self.path)
            .context("Saving native camera settings")?;
        state.document = next;
        state.generation = state.generation.wrapping_add(1);
        Ok(state.document["data"].clone())
    }

    /// UI edits use the original schema's ranges. Command input follows the
    /// original command conversion and may intentionally fall outside them.
    pub fn set(&self, key: &str, value: Value) -> Result<Value> {
        match key {
            "shakeEnabled" | "fovEnabled" | "distanceEnabled" => {
                ensure!(value.is_boolean(), "Expected a boolean")
            }
            "shakePower" | "shakeSpeed" => bounded(&value, 0.0, 100.0)?,
            "fovValue" => bounded(&value, 30.0, 120.0)?,
            "distanceValue" => bounded(&value, 10.0, 1000.0)?,
            _ => bail!("Unknown camera setting: {key}"),
        }
        self.change(|data| {
            data.insert(key.into(), value);
            Ok(())
        })
    }

    /// Handler for arguments following the `camera` command. The native host
    /// routes `show_settings` into its UI when a view is available.
    pub fn command(&self, args: &[String]) -> Result<Value> {
        let Some(command) = args.first() else {
            return Ok(json!({"show_settings":true}));
        };
        match command.as_str() {
            "shake" => {
                let enabled = args
                    .get(1)
                    .context("camera shake requires on or off")?
                    .eq_ignore_ascii_case("on");
                let power = number_or(args.get(2), 1.0)?;
                let speed = number_or(args.get(3), 1.0)?;
                self.change(|data| {
                    data.insert("shakeEnabled".into(), json!(enabled));
                    data.insert("shakePower".into(), json!(power));
                    data.insert("shakeSpeed".into(), json!(speed));
                    Ok(())
                })?;
                Ok(
                    json!({"message":format!("Shaking {}!", if enabled {"enabled"} else {"disabled"})}),
                )
            }
            "fov" | "distance" => {
                let (enabled_key, value_key, fallback, label) = if command == "fov" {
                    ("fovEnabled", "fovValue", 71.0, "FOV")
                } else {
                    ("distanceEnabled", "distanceValue", 170.0, "Distance")
                };
                let disabled = args.get(1).is_some_and(|value| value == "disable");
                let value = number_or(args.get(1), fallback)?;
                self.change(|data| {
                    data.insert(enabled_key.into(), json!(!disabled));
                    if !disabled {
                        data.insert(value_key.into(), json!(value));
                    }
                    Ok(())
                })?;
                Ok(
                    json!({"message":if disabled {format!("{label} disabled!")} else {format!("{label} set to {value}!")}}),
                )
            }
            _ => bail!("Unknown camera command: {command}"),
        }
    }
}

fn bounded(value: &Value, min: f64, max: f64) -> Result<()> {
    let number = value.as_f64().context("Expected a number")?;
    ensure!(
        number.is_finite() && (min..=max).contains(&number),
        "Value must be within {min} to {max}"
    );
    Ok(())
}

fn number_or(value: Option<&String>, fallback: f64) -> Result<f64> {
    let Some(value) = value else {
        return Ok(fallback);
    };
    let text =
        value.trim_matches(|character: char| character.is_whitespace() || character == '\u{feff}');
    let radix = [
        ("0x", 16),
        ("0X", 16),
        ("0b", 2),
        ("0B", 2),
        ("0o", 8),
        ("0O", 8),
    ]
    .into_iter()
    .find_map(|(prefix, radix)| text.strip_prefix(prefix).map(|digits| (digits, radix)));
    let number = if text.is_empty() {
        0.0
    } else if let Some((digits, radix)) = radix {
        if digits.is_empty() {
            f64::NAN
        } else {
            digits
                .chars()
                .try_fold(0.0, |number, digit| {
                    digit
                        .to_digit(radix)
                        .filter(|_| digit.is_ascii())
                        .map(|digit| number * f64::from(radix) + f64::from(digit))
                })
                .unwrap_or(f64::NAN)
        }
    } else {
        // Rust also accepts spellings such as "inf" that JS Number rejects.
        let number = text.parse::<f64>().unwrap_or(f64::NAN);
        if number.is_infinite()
            && text
                .chars()
                .any(|character| character.is_alphabetic() && !matches!(character, 'e' | 'E'))
            && !matches!(text, "Infinity" | "+Infinity" | "-Infinity")
        {
            f64::NAN
        } else {
            number
        }
    };
    if number.is_nan() || number == 0.0 {
        return Ok(fallback);
    }
    // JSON and the native settings contract cannot persist Infinity. Reject it
    // rather than silently changing the requested setting to null.
    ensure!(number.is_finite(), "Camera command number must be finite");
    Ok(number)
}

struct LoadingState {
    deadlines: VecDeque<Instant>,
    player: u64,
    dead: bool,
}

pub struct CameraSession {
    connection: ProxyConnection,
    store: Arc<CameraStore>,
    bridge: CameraBridge,
    loading: Arc<Mutex<LoadingState>>,
    generation: u64,
    enabled: bool,
    clock: Clock,
    pub(crate) runtime: crate::runtime::Runtime,
    pub(crate) game: Arc<crate::game::GameState>,
}

impl CameraSession {
    pub fn new(
        connection: ProxyConnection,
        store: Arc<CameraStore>,
        bridge: CameraBridge,
    ) -> Result<Self> {
        Self::new_with_clock(connection, store, bridge, Arc::new(Instant::now))
    }

    pub fn new_with_clock(
        connection: ProxyConnection,
        store: Arc<CameraStore>,
        bridge: CameraBridge,
        clock: Clock,
    ) -> Result<Self> {
        Self::new_selected_with_clock(connection, store, bridge, clock, true)
    }

    pub fn new_selected_with_clock(
        mut connection: ProxyConnection,
        store: Arc<CameraStore>,
        bridge: CameraBridge,
        clock: Clock,
        enabled: bool,
    ) -> Result<Self> {
        let loading = Arc::new(Mutex::new(LoadingState {
            deadlines: VecDeque::new(),
            player: 0,
            dead: false,
        }));
        let mut runtime = crate::runtime::Runtime::default();
        let game_owner = runtime.load("tera-game-state", crate::runtime::Scope::Network(1))?;
        let game = crate::game::GameState::install(
            &mut runtime,
            &game_owner,
            &mut connection.dispatch,
            clock.clone(),
        )?;
        if enabled {
            let state = loading.clone();
            game.subscribe(Arc::new(move |event, now| {
                if event == crate::game::Event::LeaveLoadingScreen {
                    let mut state = state.lock().unwrap();
                    state.dead = false;
                    state.deadlines.push_back(now + APPLY_DELAY);
                }
            }));
            let owner = runtime.load(CAMERA, crate::runtime::Scope::Network(1))?;
            let commands = store.clone();
            runtime.register_command(&owner, &["camera"], move |_, _, args| {
                commands.command(args)
            })?;
            // The game puts its own camera back when you die or revive, and
            // reviving nearby has no loading screen to trigger the timer above.
            for name in ["S_SPAWN_ME", "S_CREATURE_LIFE"] {
                if connection.dispatch.opcode_for_name(name).is_none()
                    || connection
                        .dispatch
                        .get_compiled_definition(name, Some(3))
                        .is_err()
                {
                    continue;
                }
                let state = loading.clone();
                let time = clock.clone();
                let mut options = HookOptions::default();
                options.filter.silenced = None;
                runtime.hook_parsed_readonly(
                    &owner,
                    &mut connection.dispatch,
                    name,
                    3,
                    options,
                    move |_, event, _, _| {
                        let (Some(FieldValue::UInt64(id)), Some(FieldValue::Bool(alive))) =
                            (event.get("gameId"), event.get("alive"))
                        else {
                            return None;
                        };
                        let mut state = state.lock().unwrap();
                        if name == "S_SPAWN_ME" {
                            state.player = *id;
                        } else if state.player != *id {
                            return None;
                        }
                        if state.dead == *alive {
                            state.dead = !alive;
                            state.deadlines.push_back(time() + APPLY_DELAY);
                        }
                        None
                    },
                )?;
            }
            for (event, key) in [
                ("S_STEER_DEBUG_COMMAND", "fovEnabled"),
                ("S_DUNGEON_CAMERA_SET", "distanceEnabled"),
            ] {
                let settings = store.clone();
                runtime.hook_event(
                    &owner,
                    &mut connection.dispatch,
                    event,
                    HookOptions::default(),
                    move |_, _| {
                        if settings.snapshot().1[key].as_bool().unwrap_or(false) {
                            Some(false)
                        } else {
                            None
                        }
                    },
                )?;
            }
        }
        let generation = store.snapshot().0;
        Ok(Self {
            connection,
            store,
            bridge,
            loading,
            generation,
            enabled,
            clock,
            runtime,
            game,
        })
    }

    pub fn tick_at(&mut self, now: Instant) -> Result<()> {
        if !self.enabled || self.connection.state != 2 {
            return Ok(());
        }
        let due = |deadlines: &VecDeque<Instant>| deadlines.front().is_some_and(|at| *at <= now);
        // Asked after every packet, and nearly always there is nothing to do.
        if self.store.generation() == self.generation && !due(&self.loading.lock().unwrap().deadlines) {
            return Ok(());
        }
        let (generation, settings) = self.store.snapshot();
        if generation != self.generation {
            self.apply(&settings)?;
            self.generation = generation;
        }
        loop {
            if !due(&self.loading.lock().unwrap().deadlines) {
                break;
            }
            self.apply(&settings)?;
            self.loading.lock().unwrap().deadlines.pop_front();
        }
        Ok(())
    }

    pub fn dispatch_mut(&mut self) -> &mut toolbox_core::Dispatch {
        &mut self.connection.dispatch
    }

    pub fn execute(&mut self, args: &[String]) -> Result<Option<Value>> {
        self.runtime.execute(&mut self.connection.dispatch, args)
    }

    fn apply(&mut self, settings: &Value) -> Result<()> {
        (self.bridge)(
            json!({"enabled":settings["shakeEnabled"],"power":settings["shakePower"],"speed":settings["shakeSpeed"]}),
        )?;
        if settings["fovEnabled"].as_bool().unwrap() {
            let value = settings["fovValue"].as_f64().unwrap();
            self.connection.dispatch.write_message(
                false,
                "S_STEER_DEBUG_COMMAND",
                Some(1),
                &BTreeMap::from([("command".into(), FieldValue::String(format!("fov {value}")))]),
            )?;
        }
        if settings["distanceEnabled"].as_bool().unwrap() {
            // The protocol fields are uint32. Match JS Number -> uint32
            // truncation and wrapping, including finite command-only values.
            let distance = settings["distanceValue"]
                .as_f64()
                .unwrap()
                .trunc()
                .rem_euclid(4294967296.0) as u32;
            self.connection.dispatch.write_message(
                false,
                "S_DUNGEON_CAMERA_SET",
                Some(1),
                &BTreeMap::from([
                    ("enabled".into(), FieldValue::Bool(true)),
                    ("default".into(), FieldValue::UInt32(distance)),
                    ("max".into(), FieldValue::UInt32(distance)),
                ]),
            )?;
        }
        Ok(())
    }
}

impl crate::transport::ConnectionHandler for CameraSession {
    fn connection(&mut self) -> &mut ProxyConnection {
        &mut self.connection
    }
    fn tick(&mut self) -> Result<()> {
        self.tick_at((self.clock)())
    }
}

impl Drop for CameraSession {
    fn drop(&mut self) {
        self.game
            .shutdown((self.clock)(), &mut self.connection.dispatch);
        self.runtime.shutdown(&mut self.connection.dispatch);
        self.loading.lock().unwrap().deadlines.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use toolbox_core::{PaddingTable, ProtocolCatalog};

    #[test]
    fn settings_migrate_preserve_unknown_fields_and_save_without_js_files() {
        let temporary = tempfile::tempdir().unwrap();
        let path = temporary.path().join("camera-control.json");
        fs::write(&path, r#"{"version":1,"rootExtra":"keep","data":{"enabled":false,"power":2,"speed":3,"custom":"keep","fovEnabled":true}}"#).unwrap();
        let store = CameraStore::load(&path).unwrap();
        assert_eq!(store.snapshot().1["shakeEnabled"], false);
        assert_eq!(store.snapshot().1["fovEnabled"], false);
        assert_eq!(store.snapshot().1["custom"], "keep");
        assert!(store.snapshot().1.get("enabled").is_none());
        assert!(CameraStore::load(&path).is_err());
        store.set("fovValue", json!(90)).unwrap();
        drop(store);
        let saved: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        assert_eq!(saved["version"], 2);
        assert_eq!(saved["rootExtra"], "keep");
        assert_eq!(saved["data"]["custom"], "keep");
        let store = CameraStore::load(&path).unwrap();
        assert_eq!(store.snapshot().1["fovValue"], 90);
        drop(store);
        fs::write(&path, r#"{"shakeEnabled":false,"fovValue":88,"unknown":1}"#).unwrap();
        let store = CameraStore::load(&path).unwrap();
        assert_eq!(store.snapshot().1["fovValue"], 88);
        assert_eq!(store.snapshot().1["unknown"], 1);
        drop(store);
        let unsupported = r#"{"version":3,"data":{}}"#;
        fs::write(&path, unsupported).unwrap();
        assert!(CameraStore::load(&path).is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), unsupported);
    }

    #[test]
    fn commands_follow_number_fallbacks_and_ui_edits_keep_schema_bounds() {
        let temporary = tempfile::tempdir().unwrap();
        let store = CameraStore::load(&temporary.path().join("camera-control.json")).unwrap();
        let command = |args: &[&str]| {
            store.command(&args.iter().map(|item| item.to_string()).collect::<Vec<_>>())
        };
        assert_eq!(command(&[]).unwrap()["show_settings"], true);
        command(&["shake", "ON", "0", "bad"]).unwrap();
        assert_eq!(store.snapshot().1["shakePower"], 1.0);
        assert_eq!(store.snapshot().1["shakeSpeed"], 1.0);
        command(&["fov", "0x60"]).unwrap();
        assert_eq!(store.snapshot().1["fovValue"], 96.0);
        command(&["fov", "disable"]).unwrap();
        assert_eq!(store.snapshot().1["fovEnabled"], false);
        assert_eq!(store.snapshot().1["fovValue"], 96.0);
        command(&["distance", "-1.5"]).unwrap();
        assert_eq!(store.snapshot().1["distanceValue"], -1.5);
        assert!(store.set("distanceValue", json!(-1.5)).is_err());
        assert!(store.set("unknown", json!(true)).is_err());
        assert!(command(&["fov", "Infinity"]).is_err());
        store.set("shakePower", json!(0)).unwrap();
        assert_eq!(store.snapshot().1["shakePower"], 0);
    }

    fn connection(folder: &Path) -> ProxyConnection {
        let data = folder.join("data");
        fs::create_dir_all(data.join("definitions")).unwrap();
        fs::write(data.join("data.json"),r#"{"maps":{"1":{"S_LOGIN":1,"S_LOAD_TOPO":2,"S_SPAWN_ME":3,"S_STEER_DEBUG_COMMAND":4,"S_DUNGEON_CAMERA_SET":5}}}"#).unwrap();
        fs::write(
            data.join("definitions/S_STEER_DEBUG_COMMAND.1.def"),
            "string command",
        )
        .unwrap();
        fs::write(
            data.join("definitions/S_DUNGEON_CAMERA_SET.1.def"),
            "bool enabled\nuint32 default\nuint32 max",
        )
        .unwrap();
        ProxyConnection::new(
            Arc::new(ProtocolCatalog::load(&data, "pc", 100).unwrap()),
            Arc::new(PaddingTable::default()),
            1,
            100,
            0,
            "pc",
            false,
        )
    }

    #[test]
    fn loading_timers_active_edits_and_fake_packet_filters_match_camera_behavior() {
        let temporary = tempfile::tempdir().unwrap();
        let store = CameraStore::load(&temporary.path().join("camera-control.json")).unwrap();
        let now = Instant::now();
        let clock = Arc::new(Mutex::new(now));
        let calls = Arc::new(Mutex::new(Vec::new()));
        let captured = calls.clone();
        let time = clock.clone();
        let mut session = CameraSession::new_with_clock(
            connection(temporary.path()),
            store.clone(),
            Arc::new(move |value| {
                captured.lock().unwrap().push(value);
                Ok(())
            }),
            Arc::new(move || *time.lock().unwrap()),
        )
        .unwrap();
        session.connection.state = 2;
        session.tick_at(now).unwrap();
        assert!(calls.lock().unwrap().is_empty());
        // A first stray spawn does not leave a loading screen.
        session
            .connection
            .dispatch
            .handle(vec![4, 0, 3, 0], true, false)
            .unwrap();
        session.tick_at(now + Duration::from_secs(2)).unwrap();
        assert!(calls.lock().unwrap().is_empty());
        session
            .connection
            .dispatch
            .handle(vec![4, 0, 1, 0], true, false)
            .unwrap();
        session
            .connection
            .dispatch
            .handle(vec![4, 0, 3, 0], true, false)
            .unwrap();
        session
            .connection
            .dispatch
            .handle(vec![4, 0, 3, 0], true, false)
            .unwrap();
        session.tick_at(now + Duration::from_millis(999)).unwrap();
        assert!(calls.lock().unwrap().is_empty());
        session.tick_at(now + Duration::from_millis(1000)).unwrap();
        assert_eq!(calls.lock().unwrap().len(), 1);
        session.tick_at(now + Duration::from_secs(2)).unwrap();
        assert_eq!(calls.lock().unwrap().len(), 1);
        store.set("fovEnabled", json!(true)).unwrap();
        store.set("fovValue", json!(90)).unwrap();
        store.command(&["distance".into(), "-1.5".into()]).unwrap();
        session.tick_at(now + Duration::from_secs(2)).unwrap();
        assert_eq!(calls.lock().unwrap().len(), 2);
        let packets = session.connection.dispatch.emitted_packets.clone();
        assert_eq!(packets.len(), 2);
        let fov = session
            .connection
            .dispatch
            .parse_packet("S_STEER_DEBUG_COMMAND", Some(1), &packets[0].data.clone())
            .unwrap();
        assert_eq!(fov["command"], FieldValue::String("fov 90".into()));
        let distance = session
            .connection
            .dispatch
            .parse_packet("S_DUNGEON_CAMERA_SET", Some(1), &packets[1].data.clone())
            .unwrap();
        assert_eq!(distance["default"], FieldValue::UInt32(u32::MAX));
        assert!(session.connection.dispatch.hook_errors.is_empty());
        assert!(session
            .connection
            .dispatch
            .handle(vec![4, 0, 4, 0], true, false)
            .unwrap()
            .is_none());
        assert!(session
            .connection
            .dispatch
            .handle(vec![4, 0, 5, 0], true, false)
            .unwrap()
            .is_none());
        assert!(session
            .connection
            .dispatch
            .handle(vec![4, 0, 4, 0], true, true)
            .unwrap()
            .is_some());
    }

    /// Packets shaped like the real S_CREATURE_LIFE.3 and S_SPAWN_ME.3.
    fn life(player: u64, alive: bool) -> Vec<u8> {
        let mut body = player.to_le_bytes().to_vec();
        body.extend([0; 12]);
        body.push(alive.into());
        packet(6, body)
    }
    fn spawn(player: u64, alive: bool) -> Vec<u8> {
        let mut body = player.to_le_bytes().to_vec();
        body.extend([0; 14]);
        body.push(alive.into());
        packet(3, body)
    }
    fn packet(code: u16, body: Vec<u8>) -> Vec<u8> {
        let mut out = (body.len() as u16 + 4).to_le_bytes().to_vec();
        out.extend(code.to_le_bytes());
        out.extend(body);
        out
    }

    #[test]
    fn dying_and_reviving_puts_the_saved_camera_back() {
        let temporary = tempfile::tempdir().unwrap();
        let data = temporary.path().join("data");
        drop(connection(temporary.path()));
        fs::write(data.join("data.json"),r#"{"maps":{"1":{"S_LOGIN":1,"S_LOAD_TOPO":2,"S_SPAWN_ME":3,"S_STEER_DEBUG_COMMAND":4,"S_DUNGEON_CAMERA_SET":5,"S_CREATURE_LIFE":6}}}"#).unwrap();
        for (name, fields) in [
            ("S_CREATURE_LIFE", "uint64 gameId\nvec3 loc\nbool alive"),
            ("S_SPAWN_ME", "uint64 gameId\nvec3 loc\nangle w\nbool alive"),
        ] {
            fs::write(data.join(format!("definitions/{name}.3.def")), fields).unwrap();
        }
        let connection = ProxyConnection::new(
            Arc::new(ProtocolCatalog::load(&data, "pc", 100).unwrap()),
            Arc::new(PaddingTable::default()),
            1,
            100,
            0,
            "pc",
            false,
        );
        let store = CameraStore::load(&temporary.path().join("camera-control.json")).unwrap();
        store.set("fovEnabled", json!(true)).unwrap();
        store.set("fovValue", json!(90)).unwrap();
        store.set("distanceEnabled", json!(true)).unwrap();
        store.set("distanceValue", json!(500)).unwrap();
        let start = Instant::now();
        let clock = Arc::new(Mutex::new(start));
        let time = clock.clone();
        let mut session = CameraSession::new_with_clock(
            connection,
            store,
            Arc::new(|_| Ok(())),
            Arc::new(move || *time.lock().unwrap()),
        )
        .unwrap();
        session.connection.state = 2;
        // Receive the packets, let the delay pass, then report how many times
        // the camera (FOV and distance together) was sent to the game.
        let mut step = |packets: Vec<Vec<u8>>| {
            for packet in packets {
                session.connection.dispatch.handle(packet, true, false).unwrap();
            }
            let before = session.connection.dispatch.emitted_packets.len();
            let now = *clock.lock().unwrap();
            session.tick_at(now + Duration::from_millis(999)).unwrap();
            assert_eq!(session.connection.dispatch.emitted_packets.len(), before);
            session.tick_at(now + APPLY_DELAY).unwrap();
            *clock.lock().unwrap() = now + Duration::from_secs(5);
            assert!(session.connection.dispatch.hook_errors.is_empty());
            (session.connection.dispatch.emitted_packets.len() - before) / 2
        };
        let (me, other) = (100, 200);
        let topo = || vec![4, 0, 2, 0];
        assert_eq!(step(vec![vec![4, 0, 1, 0], topo(), spawn(me, true)]), 1, "login");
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
}
