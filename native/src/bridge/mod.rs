//! Native process discovery and ownership for the game's native interface DLL.
//! The Rust application contains no Node addon, Electron, JS interpreter or updater.
use anyhow::{Context, Result};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, HashSet},
    path::{Component, Path, PathBuf},
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Arc, Condvar, Mutex,
    },
    thread::{self, JoinHandle},
    time::Duration,
};
#[cfg(windows)]
mod windows;
pub const INTERFACE_SHA256: &str =
    "55efaed67f6b1a20d1e90f7c8dc8137c4cd221dfb8dc82bdd890cb4642271e26";
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Manifest {
    enabled: bool,
    interface_dll: PathBuf,
    sha256: String,
}
#[derive(Clone)]
pub struct Config {
    dll: PathBuf,
    sha256: String,
}
impl Config {
    pub fn load(root: &Path) -> Result<Option<Self>> {
        let path = root.join("game-client.json");
        if !path.try_exists()? {
            return Ok(None);
        }
        let manifest: Manifest = serde_json::from_slice(&std::fs::read(path)?)?;
        if !manifest.enabled {
            return Ok(None);
        }
        anyhow::ensure!(
            !manifest.interface_dll.as_os_str().is_empty()
                && manifest
                    .interface_dll
                    .components()
                    .all(|part| matches!(part, Component::Normal(_))),
            "Game interface must be inside the native profile"
        );
        let base = root.canonicalize()?;
        let dll = root.join(manifest.interface_dll).canonicalize()?;
        anyhow::ensure!(
            dll.starts_with(&base),
            "Game interface escaped the native profile"
        );
        anyhow::ensure!(
            manifest.sha256 == INTERFACE_SHA256,
            "Unrecognized native game interface revision"
        );
        let config = Self {
            dll,
            sha256: manifest.sha256,
        };
        config.verify()?;
        // The GPKs a native port installs itself (Ninja Skill Effects, Priest Colors) are allowed.
        fn packages(modules: &Path, directory: &Path) -> Result<()> {
            if !directory.exists() {
                return Ok(());
            }
            for entry in std::fs::read_dir(directory)? {
                let entry = entry?;
                if entry.file_type()?.is_dir() {
                    packages(modules, &entry.path())?;
                } else {
                    let own = entry.file_type()?.is_file()
                        && entry.path().strip_prefix(modules).is_ok_and(|path| {
                            let path = path.to_string_lossy().replace('\\', "/");
                            path == crate::ninja_skill_effects::PROFILE_PACKAGE
                                || path == crate::ninja_skill_effects::PROFILE_SELECTED
                                || path == crate::ninja_skill_effects::PROFILE_ANCHOR
                                || crate::priest_colors::PROFILE_PACKAGES.contains(&path.as_str())
                        });
                    anyhow::ensure!(
                        own || !entry
                            .path()
                            .extension()
                            .and_then(|ext| ext.to_str())
                            .is_some_and(|ext| ext.eq_ignore_ascii_case("gpk")),
                        "This profile contains a GPK that needs native installation support: {}",
                        entry.path().display()
                    );
                }
            }
            Ok(())
        }
        packages(&root.join("modules"), &root.join("modules"))?;
        Ok(Some(config))
    }
    fn verify(&self) -> Result<()> {
        anyhow::ensure!(
            format!("{:x}", Sha256::digest(std::fs::read(&self.dll)?)) == self.sha256,
            "Native game interface checksum mismatch"
        );
        Ok(())
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Process {
    pub pid: u32,
    pub created: u64,
    pub path: PathBuf,
}
impl Process {
    fn key(&self) -> (u32, u64) {
        (self.pid, self.created)
    }
}
/// Candidate PIDs include targets whose identity cannot yet be queried. This
/// keeps an inaccessible game present at startup out of our injection targets.
#[derive(Default)]
pub struct Discovery {
    pub processes: Vec<Process>,
    pub candidates: HashSet<u32>,
    pub diagnostics: Vec<String>,
}
fn candidate(
    pid: u32,
    name: &str,
    created: u64,
    path: Result<PathBuf>,
) -> (Process, Option<String>) {
    let (path, diagnostic) = match path {
        Ok(path) => (path, None),
        Err(error) => (PathBuf::from(name), Some(format!(
            "[process] PID {pid} ({name}): {error:#}; using Toolhelp executable name (full path is optional)"
        ))),
    };
    (Process { pid, created, path }, diagnostic)
}
pub trait Backend: Send + Sync {
    fn processes(&self) -> Result<Vec<Process>>;
    fn discover(&self) -> Result<Discovery> {
        let processes = self.processes()?;
        Ok(Discovery {
            candidates: processes.iter().map(|p| p.pid).collect(),
            processes,
            diagnostics: vec![],
        })
    }
    fn is_current(&self, process: &Process) -> Result<bool> {
        Ok(self
            .processes()?
            .iter()
            .any(|current| current.key() == process.key()))
    }
    fn inject(&self, process: &Process, dll: &Path) -> Result<()>;
}
pub struct NativeBackend;
impl Backend for NativeBackend {
    fn processes(&self) -> Result<Vec<Process>> {
        #[cfg(windows)]
        {
            Ok(windows::discover()?.processes)
        }
        #[cfg(not(windows))]
        {
            anyhow::bail!("Live game attachment requires Windows")
        }
    }
    fn discover(&self) -> Result<Discovery> {
        #[cfg(windows)]
        {
            windows::discover()
        }
        #[cfg(not(windows))]
        {
            anyhow::bail!("Live game attachment requires Windows")
        }
    }
    fn is_current(&self, process: &Process) -> Result<bool> {
        #[cfg(windows)]
        {
            windows::is_current(process)
        }
        #[cfg(not(windows))]
        {
            let _ = process;
            anyhow::bail!("Live game attachment requires Windows")
        }
    }
    fn inject(&self, process: &Process, dll: &Path) -> Result<()> {
        #[cfg(windows)]
        {
            windows::inject(process, dll)
        }
        #[cfg(not(windows))]
        {
            let _ = (process, dll);
            anyhow::bail!("Live game attachment requires Windows")
        }
    }
}
#[derive(Default)]
struct State {
    records: HashMap<u32, Process>,
    connected: HashSet<u64>,
    errors: Vec<String>,
    diagnostics: Vec<String>,
    startup: HashMap<u64, (crate::interface::Peer, std::time::Instant)>,
}
pub struct Bridge {
    config: Config,
    packages: crate::ninja_skill_effects::Packages,
    backend: Arc<dyn Backend>,
    state: Mutex<State>,
    generation: AtomicU64,
    stopped: AtomicBool,
    interval: AtomicU64,
    wake: (Mutex<()>, Condvar),
    worker: Mutex<Option<JoinHandle<()>>>,
}
fn eligible(process: &Process) -> bool {
    process.pid != std::process::id()
        && process
            .path
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| {
                name.eq_ignore_ascii_case("tera.exe") || name.eq_ignore_ascii_case("vteq.exe")
            })
}
impl Bridge {
    pub fn new(config: Config, packages: crate::ninja_skill_effects::Packages) -> Arc<Self> {
        Self::with_packages(config, Arc::new(NativeBackend), packages)
    }
    #[cfg(test)]
    fn with_backend(config: Config, backend: Arc<dyn Backend>) -> Arc<Self> {
        Self::with_packages(
            config,
            backend,
            crate::ninja_skill_effects::Packages::disabled(),
        )
    }
    fn with_packages(
        config: Config,
        backend: Arc<dyn Backend>,
        packages: crate::ninja_skill_effects::Packages,
    ) -> Arc<Self> {
        Arc::new(Self {
            config,
            packages,
            backend,
            state: Mutex::new(State::default()),
            generation: AtomicU64::new(1),
            stopped: AtomicBool::new(false),
            interval: AtomicU64::new(25),
            wake: (Mutex::new(()), Condvar::new()),
            worker: Mutex::new(None),
        })
    }
    pub fn generation(&self) -> u64 {
        self.generation.load(Ordering::Acquire)
    }
    pub fn start(self: &Arc<Self>) -> Result<()> {
        anyhow::ensure!(
            self.worker.lock().unwrap().is_none(),
            "Native scanner is already started"
        );
        // Already running games belong to their current session. Only a newly
        // launched process can become this scanner's attachment target.
        let discovery = self.backend.discover()?;
        let identified: HashSet<_> = discovery.processes.iter().map(|p| p.pid).collect();
        let mut uncertain: HashSet<_> = discovery
            .candidates
            .difference(&identified)
            .copied()
            .collect();
        for diagnostic in discovery.diagnostics {
            self.diagnostic(diagnostic);
        }
        let baseline: HashSet<_> = discovery
            .processes
            .into_iter()
            .filter(eligible)
            .map(|process| process.key())
            .collect();
        let bridge = self.clone();
        let handle = thread::Builder::new()
            .name("native-game-discovery".into())
            .spawn(move || {
                while !bridge.stopped.load(Ordering::Acquire) {
                    if let Err(error) = bridge.tick(&baseline, &mut uncertain) {
                        bridge.error(format!("{error:#}"));
                    }
                    let guard = bridge.wake.0.lock().unwrap();
                    if bridge.stopped.load(Ordering::Acquire) {
                        break;
                    }
                    let _ = bridge
                        .wake
                        .1
                        .wait_timeout(
                            guard,
                            Duration::from_millis(bridge.interval.load(Ordering::Acquire)),
                        )
                        .unwrap();
                }
            })?;
        *self.worker.lock().unwrap() = Some(handle);
        Ok(())
    }
    fn error(&self, error: String) {
        let mut state = self.state.lock().unwrap();
        if state.errors.last() == Some(&error) {
            return;
        }
        if state.errors.len() == 16 {
            state.errors.remove(0);
        }
        state.errors.push(error);
        self.generation.fetch_add(1, Ordering::Release);
    }
    fn diagnostic(&self, message: String) {
        let mut state = self.state.lock().unwrap();
        if state.diagnostics.contains(&message) {
            return;
        }
        if state.diagnostics.len() == 128 {
            state.diagnostics.remove(0);
        }
        state.diagnostics.push(message);
        self.generation.fetch_add(1, Ordering::Release);
    }
    pub fn diagnostics(&self) -> Vec<String> {
        self.state.lock().unwrap().diagnostics.clone()
    }
    pub fn poll_startup(&self) {
        let expired = {
            let mut state = self.state.lock().unwrap();
            let ids = state
                .startup
                .iter()
                .filter(|(_, (_, time))| time.elapsed() >= Duration::from_secs(5))
                .map(|(id, _)| *id)
                .collect::<Vec<_>>();
            ids.into_iter()
                .filter_map(|id| state.startup.remove(&id))
                .collect::<Vec<_>>()
        };
        for (peer, _) in expired {
            let _ = peer.startup("resume", serde_json::json!({}));
            self.error("Game package negotiation timed out; startup was released".into());
        }
    }
    fn tick(&self, baseline: &HashSet<(u32, u64)>, uncertain: &mut HashSet<u32>) -> Result<()> {
        self.poll_startup();
        let discovery = self.backend.discover()?;
        for diagnostic in discovery.diagnostics {
            self.diagnostic(diagnostic);
        }
        uncertain.retain(|pid| discovery.candidates.contains(pid));
        let processes = discovery.processes;
        let identities: HashMap<_, _> = processes
            .iter()
            .map(|process| (process.pid, process.created))
            .collect();
        self.state.lock().unwrap().records.retain(|pid, process| {
            discovery.candidates.contains(pid)
                && identities
                    .get(pid)
                    .is_none_or(|created| *created == process.created)
        });
        for process in processes.into_iter().filter(eligible) {
            if self.stopped.load(Ordering::Acquire) {
                break;
            }
            if baseline.contains(&process.key())
                || uncertain.contains(&process.pid)
                || self
                    .state
                    .lock()
                    .unwrap()
                    .records
                    .get(&process.pid)
                    .is_some_and(|known| known.created == process.created)
            {
                continue;
            }
            self.config.verify()?;
            self.diagnostic(format!(
                "[process] Detected TERA PID={} executable={}",
                process.pid,
                process.path.display()
            ));
            self.state
                .lock()
                .unwrap()
                .records
                .insert(process.pid, process.clone());
            if let Err(error) = self.backend.inject(&process, &self.config.dll) {
                self.state.lock().unwrap().records.remove(&process.pid);
                self.error(format!(
                    "[process] Could not attach native interface to PID {}: {error:#}",
                    process.pid
                ));
            } else {
                self.diagnostic(format!(
                    "[process] Native game interface loaded in PID {}",
                    process.pid
                ));
            }
        }
        Ok(())
    }
    pub fn info(
        &self,
        client: u64,
        metadata: &serde_json::Value,
        just_started: bool,
        peer: &crate::interface::Peer,
    ) -> Result<()> {
        let pid = metadata["pid"]
            .as_u64()
            .and_then(|pid| u32::try_from(pid).ok())
            .context("Game interface did not report its PID")?;
        let process = self
            .state
            .lock()
            .unwrap()
            .records
            .get(&pid)
            .cloned()
            .context(
                "This game predates native startup; restart TERA after starting the native engine",
            )?;
        anyhow::ensure!(
            self.backend.is_current(&process)?,
            "Game process identity changed"
        );
        anyhow::ensure!(
            metadata["arch"] == "x64",
            "This test package supports the 64-bit TERA client"
        );
        self.state.lock().unwrap().connected.insert(client);
        self.diagnostic(format!(
            "[interface] Game PID {pid} connected; negotiating packages/protocol"
        ));
        self.interval.store(1000, Ordering::Release);
        // Keep the DLL's package/startup handshake while using a distinct,
        // empty folder. Never mount or delete the old Toolbox's packages.
        if just_started {
            // Client mods stage their packages before the interface installs them.
            let lines = self.packages.launch(client, metadata);
            self.package_lines(client, lines);
            self.state
                .lock()
                .unwrap()
                .startup
                .insert(client, (peer.clone(), std::time::Instant::now()));
            peer.startup(
                "installgpks",
                serde_json::json!({"folder": crate::ninja_skill_effects::SESSION_FOLDER}),
            )?;
        }
        Ok(())
    }
    pub fn disconnected(&self, client: u64) {
        let connected = {
            let mut state = self.state.lock().unwrap();
            state.connected.remove(&client);
            state.startup.remove(&client);
            !state.connected.is_empty()
        };
        self.packages.disconnected(client);
        self.interval
            .store(if connected { 500 } else { 25 }, Ordering::Release);
        {
            let _wake = self.wake.0.lock().unwrap();
            self.wake.1.notify_all();
        }
    }
    pub fn errors(&self) -> Vec<String> {
        self.state.lock().unwrap().errors.clone()
    }
    fn package_lines(&self, client: u64, lines: Vec<crate::ninja_skill_effects::Line>) {
        for line in lines {
            let text = format!("[{}] Client {client}: {}", line.from, line.text);
            if line.error {
                self.error(text);
            } else {
                self.diagnostic(text);
            }
        }
    }
    /// `installgpksresult`: client mods finish their session packages, then the game resumes.
    pub fn packages_result(&self, client: u64, data: &serde_json::Value) -> Result<()> {
        let pending = self.state.lock().unwrap().startup.remove(&client);
        let lines = self
            .packages
            .packages_ready(client, data, pending.is_none());
        self.package_lines(client, lines);
        if let Some((peer, _)) = pending {
            peer.startup("resume", serde_json::json!({}))?;
        }
        Ok(())
    }
    pub fn stop(&self) {
        self.stopped.store(true, Ordering::Release);
        let pending = std::mem::take(&mut self.state.lock().unwrap().startup);
        for (_, (peer, _)) in pending {
            let _ = peer.startup("resume", serde_json::json!({}));
        }
        self.packages.stop();
        {
            let _wake = self.wake.0.lock().unwrap();
            self.wake.1.notify_all();
        }
        let handle = self.worker.lock().unwrap().take();
        if let Some(handle) = handle {
            let _ = handle.join();
        }
    }
}
impl Drop for Bridge {
    fn drop(&mut self) {
        self.stopped.store(true, Ordering::Release);
        {
            let _wake = self.wake.0.lock().unwrap();
            self.wake.1.notify_all();
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn profile_may_hold_only_the_packages_of_the_effect_mods() {
        let Some(dll) = crate::test_env::reference_path(
            "node_modules/tera-client-interface/tera-client-interface-64.dll",
        ) else {
            return;
        };
        let bytes = std::fs::read(&dll).unwrap();
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        std::fs::create_dir_all(root.join("bin")).unwrap();
        std::fs::write(root.join("bin/tera-client-interface-64.dll"), bytes).unwrap();
        std::fs::write(
            root.join("game-client.json"),
            format!(r#"{{"interfaceDll":"bin/tera-client-interface-64.dll","sha256":"{INTERFACE_SHA256}","enabled":true}}"#),
        )
        .unwrap();
        for own in ["NinjaSkillColors.gpk", "selected.gpk", "S1UI_CardComposeWindow.gpk"] {
            let own = root.join("modules/ninja-skill-effects/data").join(own);
            std::fs::create_dir_all(own.parent().unwrap()).unwrap();
            std::fs::write(&own, b"package").unwrap();
        }
        for own in crate::priest_colors::PROFILE_PACKAGES {
            let own = root.join("modules").join(own);
            std::fs::create_dir_all(own.parent().unwrap()).unwrap();
            std::fs::write(&own, b"package").unwrap();
        }
        assert!(Config::load(root).unwrap().is_some());
        for other in [
            "modules/priest-colors/sakura.gpk",
            "modules/priest-colors/data/Other.gpk",
            "modules/ninja-skill-effects/Other.gpk",
            "modules/ninja-skill-effects/selected.gpk",
            "modules/other/data/NinjaSkillColors.gpk",
        ] {
            let path = root.join(other);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, b"package").unwrap();
            let error = Config::load(root).err().unwrap().to_string();
            assert!(error.contains("needs native installation support"), "{error}");
            std::fs::remove_file(path).unwrap();
        }
    }
    /// The bridge stages the Ninja Skill Effects package selected in config.json before `installgpks`
    /// and reroutes the session maps before `resume`, with the game's real handshake order.
    #[test]
    fn native_bridge_reroutes_session_maps_before_resuming_startup() {
        use serde_json::json;
        use std::io::{Read, Write};
        let Some(docs) = crate::test_env::docs_dir() else {
            return;
        };
        let Some(cooked_src) = crate::test_env::game_cooked_pc() else {
            return;
        };
        let reference = docs.join("ninja-skill-effects-reference-17.0.0");
        let spec: serde_json::Value =
            serde_json::from_slice(&std::fs::read(reference.join("data/routes.json")).unwrap()).unwrap();
        let client_file = spec["client"]["file"].as_str().unwrap();
        let Ok(client_bytes) = std::fs::read(cooked_src.join(client_file)) else {
            eprintln!("Game client file not present; skipped");
            return;
        };
        let temporary = tempfile::tempdir().unwrap();
        let game = temporary.path().join("TERA");
        let cooked = game.join("S1Game/CookedPC");
        std::fs::create_dir_all(game.join("Binaries")).unwrap();
        std::fs::create_dir_all(cooked.join(client_file).parent().unwrap()).unwrap();
        std::fs::write(cooked.join(client_file), client_bytes).unwrap();
        let root = temporary.path().join("profile");
        let module = root.join("modules/ninja-skill-effects/data");
        std::fs::create_dir_all(&module).unwrap();
        for file in ["routes.json", "NinjaSkillColors.gpk", "palette.json", "extra.bin"] {
            std::fs::copy(reference.join("data").join(file), module.join(file)).unwrap();
        }
        std::fs::write(
            module.parent().unwrap().join("config.json"),
            r##"{"skills":{"Skyfall":"#FF4400","Inner Harmony":"default"}}"##,
        )
        .unwrap();
        std::fs::copy(
            docs.join("ninja-skill-effects-parity-13.0.0/S1UI_CardComposeWindow.gpk"),
            module.join("S1UI_CardComposeWindow.gpk"),
        )
        .unwrap();
        let modules = vec![crate::profile::Module {
            id: "ninja-skill-effects".into(),
            enabled: true,
            implementation: "native-fixture".into(),
            source_hash: String::new(),
            settings_hash: String::new(),
            dependencies: vec![],
            conflicts: vec![],
            reason: String::new(),
            command_prefix: String::new(),
            reloadable: false,
        }];
        let dll = temporary.path().join("fixture.dll");
        std::fs::write(&dll, b"fixture").unwrap();
        let config = Config {
            dll,
            sha256: format!("{:x}", Sha256::digest(b"fixture")),
        };
        let backend = Arc::new(Mock {
            processes: Mutex::new(vec![Process {
                pid: 125,
                created: 2,
                path: game.join("Binaries/TERA.exe"),
            }]),
            injected: Mutex::new(vec![]),
        });
        let bridge = Bridge::with_packages(
            config,
            backend,
            crate::ninja_skill_effects::Packages::load(&root, &modules).unwrap(),
        );
        bridge.tick(&HashSet::new(), &mut HashSet::new()).unwrap();
        let observed = bridge.clone();
        let mut server = crate::interface::InterfaceServer::bind_game(
            "127.0.0.1:0".parse().unwrap(),
            Arc::new(|_, _| panic!("No game routing in this fixture")),
            Arc::new(move |event| {
                match event {
                    crate::interface::ClientEvent::Info {
                        client_id,
                        metadata,
                        just_started,
                        peer,
                    } => observed.info(client_id, &metadata, just_started, &peer)?,
                    crate::interface::ClientEvent::Data {
                        client_id,
                        command,
                        data,
                    } if command == "installgpksresult" => {
                        observed.packages_result(client_id, &data)?
                    }
                    crate::interface::ClientEvent::Disconnected { client_id } => {
                        observed.disconnected(client_id)
                    }
                    _ => {}
                }
                Ok(())
            }),
            (100, 2),
        )
        .unwrap();
        let mut client = std::net::TcpStream::connect(server.address()).unwrap();
        client
            .set_read_timeout(Some(Duration::from_secs(10)))
            .unwrap();
        let write = |client: &mut std::net::TcpStream, command: &str, data: serde_json::Value| {
            let mut bytes = serde_json::to_vec(&json!({"command":command,"data":data})).unwrap();
            bytes.push(0);
            client.write_all(&bytes).unwrap();
        };
        let read = |client: &mut std::net::TcpStream| {
            let mut bytes = vec![];
            loop {
                let mut byte = [0];
                client.read_exact(&mut byte).unwrap();
                if byte[0] == 0 {
                    break;
                }
                bytes.push(byte[0]);
            }
            serde_json::from_slice::<serde_json::Value>(&bytes).unwrap()
        };
        write(
            &mut client,
            "info",
            json!({"pid":125,"arch":"x64","path":game.join("Binaries").to_string_lossy(),"language":"USA","majorPatchVersion":100,"minorPatchVersion":2,"just_started":true}),
        );
        assert_eq!(
            read(&mut client),
            json!({"command":"installgpks","data":{"folder":"_RustTB"}})
        );
        let session = cooked.join("_RustTB");
        assert_eq!(
            std::fs::read(session.join("NinjaSkillColors.gpk")).unwrap(),
            std::fs::read(module.join("selected.gpk")).unwrap()
        );
        assert!(session
            .join(format!("{}.gpk", crate::ninja_skill_effects::ANCHOR))
            .is_file());
        // The interface writes the session maps (anchor redirected), then reports.
        let (cpm, pm) = crate::ninja_skill_effects::write_test_maps(&cooked).unwrap();
        write(&mut client, "installgpksresult", json!({"success":true}));
        assert_eq!(read(&mut client), json!({"command":"resume","data":{}}));
        let rerouted = std::fs::read(session.join("cpm")).unwrap();
        assert_ne!(rerouted, cpm);
        // No screen package in this fixture client: pm is the game's own again.
        assert_eq!(std::fs::read(session.join("pm")).unwrap(), pm);
        assert!(crate::ninja_skill_effects::decode(&rerouted)
            .contains("!_RustTB\\NinjaSkillColors?"));
        assert!(bridge.errors().is_empty(), "{:?}", bridge.errors());
        assert!(bridge
            .diagnostics()
            .iter()
            .any(|line| line.ends_with(": Rerouted 3 effects in the Toolbox session cache.")));
        drop(client);
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while session.exists() && std::time::Instant::now() < deadline {
            thread::sleep(Duration::from_millis(20));
        }
        assert!(!session.exists(), "session folder removed when the game closes");
        server.stop();
        bridge.stop();
    }
    #[test]
    fn native_bridge_completes_empty_package_negotiation_before_resuming_startup() {
        use serde_json::json;
        use std::io::{Read, Write};
        let temporary = tempfile::tempdir().unwrap();
        let dll = temporary.path().join("fixture.dll");
        std::fs::write(&dll, b"fixture").unwrap();
        let config = Config {
            dll,
            sha256: format!("{:x}", Sha256::digest(b"fixture")),
        };
        let backend = Arc::new(Mock {
            processes: Mutex::new(vec![Process {
                pid: 124,
                created: 2,
                path: temporary.path().join("TERA.exe"),
            }]),
            injected: Mutex::new(vec![]),
        });
        let bridge = Bridge::with_backend(config, backend);
        bridge.tick(&HashSet::new(), &mut HashSet::new()).unwrap();
        let observed = bridge.clone();
        let mut server = crate::interface::InterfaceServer::bind_game(
            "127.0.0.1:0".parse().unwrap(),
            Arc::new(|_, _| panic!("No game routing in this fixture")),
            Arc::new(move |event| {
                match event {
                    crate::interface::ClientEvent::Info {
                        client_id,
                        metadata,
                        just_started,
                        peer,
                    } => observed.info(client_id, &metadata, just_started, &peer)?,
                    crate::interface::ClientEvent::Data {
                        client_id, command, ..
                    } if command == "installgpksresult" => observed.packages_result(client_id, &serde_json::Value::Null)?,
                    _ => {}
                }
                Ok(())
            }),
            (100, 2),
        )
        .unwrap();
        let mut client = std::net::TcpStream::connect(server.address()).unwrap();
        client
            .set_read_timeout(Some(Duration::from_secs(2)))
            .unwrap();
        let write = |client: &mut std::net::TcpStream, command: &str, data: serde_json::Value| {
            let mut bytes = serde_json::to_vec(&json!({"command":command,"data":data})).unwrap();
            bytes.push(0);
            client.write_all(&bytes).unwrap();
        };
        let read = |client: &mut std::net::TcpStream| {
            let mut bytes = vec![];
            loop {
                let mut byte = [0];
                client.read_exact(&mut byte).unwrap();
                if byte[0] == 0 {
                    break;
                }
                bytes.push(byte[0]);
            }
            serde_json::from_slice::<serde_json::Value>(&bytes).unwrap()
        };
        write(
            &mut client,
            "info",
            json!({"pid":124,"arch":"x64","language":"USA","majorPatchVersion":100,"minorPatchVersion":2,"just_started":true}),
        );
        assert_eq!(
            read(&mut client),
            json!({"command":"installgpks","data":{"folder":"_RustTB"}})
        );
        // An absent empty folder can be reported as unsuccessful. With no GPK
        // assets to install, startup must still be released, like the source.
        write(&mut client, "installgpksresult", json!({"success":false}));
        assert_eq!(read(&mut client), json!({"command":"resume","data":{}}));
        assert!(bridge.state.lock().unwrap().startup.is_empty());
        server.stop();
        bridge.stop();
    }
    struct Mock {
        processes: Mutex<Vec<Process>>,
        injected: Mutex<Vec<u32>>,
    }
    #[test]
    fn optional_path_denial_preserves_identity_and_discovery_continues() {
        let (fallback, warning) = candidate(
            11,
            "TeRa.ExE",
            17,
            Err(std::io::Error::from_raw_os_error(5).into()),
        );
        assert_eq!(fallback.path, PathBuf::from("TeRa.ExE"));
        assert!(eligible(&fallback));
        assert_eq!(fallback.key(), (11, 17));
        assert!(warning.unwrap().contains("PID 11"));
        let full = candidate(12, "VTEQ.exe", 18, Ok(PathBuf::from("C:/game/VTEQ.exe"))).0;
        let backend = Mock {
            processes: Mutex::new(vec![fallback.clone(), full]),
            injected: Mutex::new(vec![]),
        };
        assert_eq!(backend.discover().unwrap().processes.len(), 2);
        let mut different_metadata = fallback;
        different_metadata.path = PathBuf::from("C:/game/TERA.exe");
        assert!(backend.is_current(&different_metadata).unwrap());
        different_metadata.created += 1;
        assert!(!backend.is_current(&different_metadata).unwrap());
    }
    #[test]
    fn inaccessible_startup_candidate_is_excluded_and_does_not_block_a_new_game() {
        struct ScanBackend(Mutex<Discovery>, Mutex<Vec<u32>>);
        impl Backend for ScanBackend {
            fn processes(&self) -> Result<Vec<Process>> {
                Ok(self.0.lock().unwrap().processes.clone())
            }
            fn discover(&self) -> Result<Discovery> {
                let scan = self.0.lock().unwrap();
                Ok(Discovery {
                    processes: scan.processes.clone(),
                    candidates: scan.candidates.clone(),
                    diagnostics: scan.diagnostics.clone(),
                })
            }
            fn inject(&self, process: &Process, _: &Path) -> Result<()> {
                self.1.lock().unwrap().push(process.pid);
                Ok(())
            }
        }
        let temp = tempfile::tempdir().unwrap();
        let dll = temp.path().join("fixture.dll");
        std::fs::write(&dll, b"fixture").unwrap();
        let backend = Arc::new(ScanBackend(
            Mutex::new(Discovery {
                processes: vec![Process {
                    pid: 3,
                    created: 1,
                    path: "TERA.exe".into(),
                }],
                candidates: HashSet::from([1, 3]),
                diagnostics: vec![
                    "[process] PID 1 identity unavailable: os error 5; will retry discovery".into(),
                ],
            }),
            Mutex::new(vec![]),
        ));
        let bridge = Bridge::with_backend(
            Config {
                dll,
                sha256: format!("{:x}", Sha256::digest(b"fixture")),
            },
            backend.clone(),
        );
        let mut uncertain = HashSet::from([1]);
        bridge.tick(&HashSet::new(), &mut uncertain).unwrap();
        assert_eq!(*backend.1.lock().unwrap(), [3]);
        backend.0.lock().unwrap().processes.push(Process {
            pid: 1,
            created: 1,
            path: "TERA.exe".into(),
        });
        bridge.tick(&HashSet::new(), &mut uncertain).unwrap();
        assert_eq!(*backend.1.lock().unwrap(), [3]); // Still the pre-existing game.
        backend.0.lock().unwrap().candidates.remove(&1);
        backend.0.lock().unwrap().processes.retain(|p| p.pid != 1);
        bridge.tick(&HashSet::new(), &mut uncertain).unwrap();
        backend.0.lock().unwrap().candidates.insert(1);
        backend.0.lock().unwrap().processes.push(Process {
            pid: 1,
            created: 2,
            path: "TERA.exe".into(),
        });
        bridge.tick(&HashSet::new(), &mut uncertain).unwrap();
        assert_eq!(*backend.1.lock().unwrap(), [3, 1]);
        assert!(bridge.errors().is_empty());
        assert_eq!(
            bridge
                .diagnostics()
                .iter()
                .filter(|m| m.contains("identity unavailable"))
                .count(),
            1
        );
        bridge.stop();
    }
    impl Backend for Mock {
        fn processes(&self) -> Result<Vec<Process>> {
            Ok(self.processes.lock().unwrap().clone())
        }
        fn inject(&self, process: &Process, _: &Path) -> Result<()> {
            self.injected.lock().unwrap().push(process.pid);
            Ok(())
        }
    }
    #[test]
    fn scanner_never_claims_existing_games_and_distinguishes_process_id_reuse() {
        let temporary = tempfile::tempdir().unwrap();
        let dll = temporary.path().join("fixture.dll");
        std::fs::write(&dll, b"fixture").unwrap();
        let config = Config {
            dll,
            sha256: format!("{:x}", Sha256::digest(b"fixture")),
        };
        let old = Process {
            pid: 123,
            created: 1,
            path: temporary.path().join("TERA.exe"),
        };
        let current = Process {
            pid: 124,
            created: 2,
            path: temporary.path().join("TERA.exe"),
        };
        let unrelated = Process {
            pid: 125,
            created: 2,
            path: temporary.path().join("other.exe"),
        };
        let backend = Arc::new(Mock {
            processes: Mutex::new(vec![old.clone(), current.clone(), unrelated]),
            injected: Mutex::new(vec![]),
        });
        let bridge = Bridge::with_backend(config, backend.clone());
        let baseline = HashSet::from([old.key()]);
        bridge.tick(&baseline, &mut HashSet::new()).unwrap();
        bridge.tick(&baseline, &mut HashSet::new()).unwrap();
        assert_eq!(*backend.injected.lock().unwrap(), [124]);
        let mut replacement = current;
        replacement.created = 3;
        *backend.processes.lock().unwrap() = vec![old, replacement];
        bridge.tick(&baseline, &mut HashSet::new()).unwrap();
        assert_eq!(*backend.injected.lock().unwrap(), [124, 124]);
        bridge.stop();
    }
}
