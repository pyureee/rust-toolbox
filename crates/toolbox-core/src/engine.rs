use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::VecDeque;
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

pub const EVENT_PREFIX: &str = "@@TTB_EVENT@@";
pub const MAX_LOG_CAPACITY: usize = 2000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum EngineBackend {
    Rust,
    RustTcp,
    Legacy,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum EngineStatus {
    Stopped,
    Starting,
    Ready {
        pid: u32,
        listen_ip: String,
        listen_port: u16,
        loaded_mods: usize,
    },
    Running {
        pid: u32,
        listen_ip: String,
        listen_port: u16,
        active_connections: usize,
    },
    Failed(String),
}

impl EngineStatus {
    pub fn label(&self) -> &'static str {
        match self {
            EngineStatus::Stopped => "Stopped",
            EngineStatus::Starting => "Starting...",
            EngineStatus::Ready { .. } => "Ready (Waiting for game)",
            EngineStatus::Running { .. } => "Running (Connected)",
            EngineStatus::Failed(_) => "Failed",
        }
    }

    pub fn is_active(&self) -> bool {
        matches!(
            self,
            EngineStatus::Starting | EngineStatus::Ready { .. } | EngineStatus::Running { .. }
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum LogLevel {
    Info,
    Warn,
    Error,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LogEntry {
    pub timestamp_ms: u64,
    pub level: LogLevel,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SettingsWindowState {
    pub mod_name: String,
    pub title: String,
    pub is_open: bool,
    pub settings: Value,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EngineSnapshot {
    pub backend: EngineBackend,
    pub status: EngineStatus,
    pub logs: Vec<LogEntry>,
    pub total_logs_received: u64,
    pub settings_windows: Vec<SettingsWindowState>,
    pub last_transition_ms: Option<f64>,
}

struct SharedState {
    status: EngineStatus,
    logs: VecDeque<LogEntry>,
    total_logs_received: u64,
    settings_windows: Vec<SettingsWindowState>,
    start_instant: Option<Instant>,
    last_transition_ms: Option<f64>,
    dirty: bool,
    wake_ui: Option<async_channel::Sender<()>>,
    catalog_dirty: bool,
}

impl Default for SharedState {
    fn default() -> Self {
        Self {
            status: EngineStatus::Stopped,
            logs: VecDeque::with_capacity(MAX_LOG_CAPACITY),
            total_logs_received: 0,
            settings_windows: Vec::new(),
            start_instant: None,
            last_transition_ms: None,
            dirty: true,
            wake_ui: None,
            catalog_dirty: false,
        }
    }
}

impl SharedState {
    fn mark_dirty(&mut self) {
        if !self.dirty {
            if let Some(wake) = &self.wake_ui {
                let _ = wake.try_send(());
            }
        }
        self.dirty = true;
    }
    fn push_log(&mut self, level: LogLevel, message: impl Into<String>) {
        let msg = message.into();
        for line in msg.lines() {
            let trimmed = line.trim_end();
            if trimmed.is_empty() {
                continue;
            }
            if self.logs.len() >= MAX_LOG_CAPACITY {
                self.logs.pop_front();
            }
            let timestamp_ms = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_millis() as u64)
                .unwrap_or(0);
            self.logs.push_back(LogEntry {
                timestamp_ms,
                level: level.clone(),
                message: trimmed.to_string(),
            });
            self.total_logs_received += 1;
        }
        self.mark_dirty();
    }
}

pub struct EngineSupervisor {
    backend: EngineBackend,
    profile_root: PathBuf,
    state: Arc<Mutex<SharedState>>,
    child: Mutex<Option<Child>>,
    control_stream: Arc<Mutex<Option<TcpStream>>>,
    lifecycle: Mutex<()>,
    reader: Mutex<Option<thread::JoinHandle<()>>>,
    cancel_reader: Arc<AtomicBool>,
    profile_lock: Mutex<Option<fs::File>>,
    startup_cancel: Arc<AtomicBool>,
}

impl EngineSupervisor {
    pub fn new(profile_root: PathBuf) -> Self {
        Self::with_backend(profile_root, EngineBackend::Rust)
    }

    pub fn with_backend(profile_root: PathBuf, backend: EngineBackend) -> Self {
        let profile_root = crate::profile::normalize_windows_path(&profile_root);
        let state = Arc::new(Mutex::new(SharedState::default()));
        {
            let mut guard = state.lock().unwrap();
            guard.push_log(
                LogLevel::Info,
                format!(
                    "[launcher] Profile loaded from {}",
                    profile_root.to_string_lossy()
                ),
            );
        }
        Self {
            backend,
            profile_root,
            state,
            child: Mutex::new(None),
            control_stream: Arc::new(Mutex::new(None)),
            lifecycle: Mutex::new(()),
            reader: Mutex::new(None),
            cancel_reader: Arc::new(AtomicBool::new(false)),
            profile_lock: Mutex::new(None),
            startup_cancel: Arc::new(AtomicBool::new(false)),
        }
    }

    pub fn profile_root(&self) -> &Path {
        &self.profile_root
    }

    pub fn status(&self) -> EngineStatus {
        self.state.lock().unwrap().status.clone()
    }

    pub fn take_dirty(&self) -> bool {
        let mut guard = self.state.lock().unwrap();
        let was_dirty = guard.dirty;
        guard.dirty = false;
        was_dirty
    }

    pub fn subscribe_changes(&self) -> async_channel::Receiver<()> {
        let (tx, rx) = async_channel::bounded(1);
        let mut state = self.state.lock().unwrap();
        if state.dirty {
            let _ = tx.try_send(());
        }
        state.wake_ui = Some(tx);
        rx
    }

    pub fn snapshot(&self) -> EngineSnapshot {
        let guard = self.state.lock().unwrap();
        EngineSnapshot {
            backend: self.backend,
            status: guard.status.clone(),
            logs: guard.logs.iter().cloned().collect(),
            total_logs_received: guard.total_logs_received,
            settings_windows: guard.settings_windows.clone(),
            last_transition_ms: guard.last_transition_ms,
        }
    }

    pub fn push_log(&self, level: LogLevel, message: impl Into<String>) {
        let mut guard = self.state.lock().unwrap();
        guard.push_log(level, message);
    }

    pub fn clear_logs(&self) {
        let mut guard = self.state.lock().unwrap();
        guard.logs.clear();
        guard.mark_dirty();
    }

    pub fn catalog_changed(&self) {
        let mut state = self.state.lock().unwrap();
        state.catalog_dirty = true;
        state.mark_dirty();
    }

    pub fn take_catalog_dirty(&self) -> bool {
        std::mem::take(&mut self.state.lock().unwrap().catalog_dirty)
    }

    pub fn with_stopped_engine<T>(&self, operation: impl FnOnce() -> Result<T>) -> Result<T> {
        let _transition = self.lifecycle.lock().unwrap();
        if self.status().is_active() {
            bail!("Stop the engine before changing module files");
        }
        {
            let mut child = self.child.lock().unwrap();
            if let Some(host) = child.as_mut() {
                if host.try_wait()?.is_none() {
                    bail!("Stop the engine before changing module files");
                }
            }
            child.take();
        }
        self.close_reader();
        self.profile_lock.lock().unwrap().take();
        operation()
    }

    pub fn start(&self) -> Result<()> {
        self.start_host(false)
    }

    /// A GUI smoke test binds an ephemeral loopback port without watching for a game.
    pub fn start_fixture(&self) -> Result<()> {
        self.start_host(true)
    }

    fn start_host(&self, fixture: bool) -> Result<()> {
        let _transition = self.lifecycle.lock().unwrap();
        if !crate::profile::is_toolbox_profile(&self.profile_root) {
            bail!("Import an existing Toolbox folder before starting the engine");
        }
        {
            let mut child_guard = self.child.lock().unwrap();
            if let Some(child) = child_guard.as_mut() {
                if child.try_wait()?.is_none() {
                    bail!("Engine is already running");
                }
                *child_guard = None;
            }
        }
        self.close_reader();
        self.profile_lock.lock().unwrap().take();
        let profile_lock = crate::profile::lock_profile(&self.profile_root)?;
        self.startup_cancel.store(false, Ordering::Release);
        crate::management::recover_unlocked(&self.profile_root)?;
        crate::profile::disable_shinra_auto_update(&self.profile_root)?;
        if self.startup_cancel.load(Ordering::Acquire) {
            bail!("Engine startup cancelled");
        }
        self.cancel_reader.store(false, Ordering::Release);

        let electron_exe = self
            .profile_root
            .join("node_modules")
            .join("electron")
            .join("dist")
            .join("electron.exe");
        if !electron_exe.exists() {
            let msg = format!("Compatibility host not found at {}", electron_exe.display());
            let mut guard = self.state.lock().unwrap();
            guard.status = EngineStatus::Failed(msg.clone());
            guard.push_log(LogLevel::Error, format!("[launcher] {}", msg));
            bail!("{}", msg);
        }

        let adapter_path = write_compat_host_script(&self.profile_root)?;
        let native_path = if self.backend != EngineBackend::Legacy {
            Some(stage_native_connection(&self.profile_root)?)
        } else {
            None
        };
        let user_data_dir = self.profile_root.join("userData");
        fs::create_dir_all(&user_data_dir)?;

        let listener = TcpListener::bind("127.0.0.1:0")
            .context("Failed to bind local control channel listener")?;
        let control_port = listener.local_addr()?.port();
        listener.set_nonblocking(true)?;

        {
            let mut guard = self.state.lock().unwrap();
            guard.status = EngineStatus::Starting;
            guard.start_instant = Some(Instant::now());
            guard.last_transition_ms = None;
            guard.push_log(
                LogLevel::Info,
                "[toolbox] Starting compatibility engine host...",
            );
        }

        let mut cmd = Command::new(&electron_exe);
        cmd.current_dir(&self.profile_root)
            .arg(&adapter_path)
            .arg(format!("--user-data-dir={}", user_data_dir.display()))
            .env_remove("ELECTRON_RUN_AS_NODE")
            .env("ELECTRON_NO_ATTACH_CONSOLE", "1")
            .env("TTB_CONTROL_PORT", control_port.to_string())
            .env("TTB_GUI_FIXTURE", if fixture { "1" } else { "0" })
            .env(
                "TTB_NATIVE_TRANSPORT",
                if self.backend == EngineBackend::RustTcp {
                    "tcp"
                } else {
                    "stream"
                },
            )
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        if let Some(native_path) = native_path {
            cmd.env("TTB_NATIVE_CONNECTION", native_path);
        } else {
            cmd.env_remove("TTB_NATIVE_CONNECTION");
        }

        let child = cmd.spawn().map_err(|error| {
            let msg = format!("Failed to spawn compatibility host: {error}");
            let mut state = self.state.lock().unwrap();
            state.status = EngineStatus::Failed(msg.clone());
            state.push_log(LogLevel::Error, msg);
            error
        })?;
        let child_pid = child.id();
        *self.child.lock().unwrap() = Some(child);
        *self.profile_lock.lock().unwrap() = Some(profile_lock);

        let state_clone = Arc::clone(&self.state);
        let control_stream_clone = Arc::clone(&self.control_stream);
        let cancelled = self.cancel_reader.clone();
        *self.reader.lock().unwrap() = Some(thread::spawn(move || {
            let deadline = Instant::now() + Duration::from_secs(15);
            while !cancelled.load(Ordering::Acquire) {
                let (stream, _) = match listener.accept() {
                    Ok(connection) => connection,
                    Err(err)
                        if err.kind() == std::io::ErrorKind::WouldBlock
                            && Instant::now() < deadline =>
                    {
                        thread::sleep(Duration::from_millis(20));
                        continue;
                    }
                    Err(_) => break,
                };
                if stream.set_nonblocking(false).is_err() {
                    break;
                }
                let _ = stream.set_nodelay(true);
                {
                    let mut slot = control_stream_clone.lock().unwrap();
                    if cancelled.load(Ordering::Acquire) {
                        break;
                    }
                    let Ok(writer) = stream.try_clone() else {
                        break;
                    };
                    let _ = writer.set_write_timeout(Some(Duration::from_secs(2)));
                    *slot = Some(writer);
                }
                let reader = BufReader::new(stream);
                for line in reader.lines().map_while(Result::ok) {
                    if let Some(json_str) = line.strip_prefix(EVENT_PREFIX) {
                        handle_host_event(&state_clone, child_pid, json_str);
                    } else if !line.trim().is_empty() {
                        let mut guard = state_clone.lock().unwrap();
                        guard.push_log(LogLevel::Info, line);
                    }
                }
                break;
            }
            *control_stream_clone.lock().unwrap() = None;
            let mut guard = state_clone.lock().unwrap();
            if matches!(
                guard.status,
                EngineStatus::Starting | EngineStatus::Ready { .. } | EngineStatus::Running { .. }
            ) {
                guard.status = if cancelled.load(Ordering::Acquire) {
                    EngineStatus::Stopped
                } else {
                    EngineStatus::Failed("Compatibility host control connection closed".into())
                };
                guard.settings_windows.clear();
                guard.push_log(LogLevel::Info, "[toolbox] Engine host process exited.");
            }
        }));

        Ok(())
    }

    pub fn send_command(&self, cmd_json: &Value) -> Result<()> {
        let deadline = Instant::now() + Duration::from_secs(3);
        loop {
            {
                let mut stream_guard = self.control_stream.lock().unwrap();
                if let Some(stream) = stream_guard.as_mut() {
                    let line = format!("{}\n", serde_json::to_string(cmd_json)?);
                    stream.write_all(line.as_bytes())?;
                    stream.flush()?;
                    return Ok(());
                }
            }
            if Instant::now() >= deadline {
                bail!("Engine host control stream is not connected");
            }
            thread::sleep(Duration::from_millis(20));
        }
    }

    pub fn open_mod_settings(&self, mod_name: &str) -> Result<()> {
        self.send_command(&serde_json::json!({
            "cmd": "open_settings",
            "mod": mod_name,
        }))
    }

    pub fn update_mod_setting(&self, mod_name: &str, key: &str, value: Value) -> Result<()> {
        self.send_command(&serde_json::json!({
            "cmd": "update_setting",
            "mod": mod_name,
            "key": key,
            "value": value,
        }))
    }

    pub fn close_mod_settings(&self, mod_name: &str) -> Result<()> {
        self.send_command(&serde_json::json!({
            "cmd": "close_settings",
            "mod": mod_name,
        }))
    }

    fn close_reader(&self) {
        self.cancel_reader.store(true, Ordering::Release);
        if let Some(socket) = self.control_stream.lock().unwrap().take() {
            let _ = socket.shutdown(std::net::Shutdown::Both);
        }
        if let Some(reader) = self.reader.lock().unwrap().take() {
            let _ = reader.join();
        }
    }

    pub fn stop(&self) -> Result<()> {
        self.cancel_startup();
        let _transition = self.lifecycle.lock().unwrap();
        let mut child_opt = self.child.lock().unwrap().take();
        if let Some(ref mut child) = child_opt {
            if child.try_wait()?.is_none() {
                let _ = self.send_command(&serde_json::json!({ "cmd": "stop" }));
            }
            let deadline = Instant::now() + Duration::from_secs(4);
            loop {
                if let Ok(Some(_)) = child.try_wait() {
                    break;
                }
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    break;
                }
                thread::sleep(Duration::from_millis(40));
            }
        }

        self.close_reader();
        self.profile_lock.lock().unwrap().take();
        let mut guard = self.state.lock().unwrap();
        guard.status = EngineStatus::Stopped;
        guard.settings_windows.clear();
        guard.push_log(LogLevel::Info, "[toolbox] Engine stopped.");
        Ok(())
    }

    pub fn cancel_startup(&self) {
        self.startup_cancel.store(true, Ordering::Release);
    }

    pub fn wait_for_ready(&self, timeout: Duration) -> Result<EngineStatus> {
        let deadline = Instant::now() + timeout;
        loop {
            let st = self.status();
            match st {
                EngineStatus::Ready { .. } | EngineStatus::Running { .. } => return Ok(st),
                EngineStatus::Failed(ref err) => bail!("Engine failed to start: {}", err),
                _ => {}
            }
            if Instant::now() >= deadline {
                bail!(
                    "Timed out waiting for engine Ready state (current: {:?})",
                    st
                );
            }
            thread::sleep(Duration::from_millis(25));
        }
    }
}

impl Drop for EngineSupervisor {
    fn drop(&mut self) {
        let _ = self.stop();
    }
}

fn handle_host_event(state: &Arc<Mutex<SharedState>>, child_pid: u32, json_str: &str) {
    let Ok(val) = serde_json::from_str::<Value>(json_str) else {
        return;
    };
    let Some(event_type) = val.get("type").and_then(|v| v.as_str()) else {
        return;
    };
    let mut guard = state.lock().unwrap();
    match event_type {
        "log" => {
            let level = match val.get("level").and_then(|v| v.as_str()).unwrap_or("info") {
                "warn" => LogLevel::Warn,
                "error" => LogLevel::Error,
                _ => LogLevel::Info,
            };
            if let Some(msg) = val.get("message").and_then(|v| v.as_str()) {
                guard.push_log(level, msg);
            }
        }
        "state" => {
            let state_name = val.get("state").and_then(|v| v.as_str()).unwrap_or("");
            match state_name {
                "starting" => {
                    guard.status = EngineStatus::Starting;
                }
                "ready" => {
                    let listen_ip = val
                        .get("listen_ip")
                        .and_then(|v| v.as_str())
                        .unwrap_or("127.0.0.10")
                        .to_string();
                    let listen_port = val
                        .get("listen_port")
                        .and_then(|v| v.as_u64())
                        .unwrap_or(9250) as u16;
                    let loaded_mods =
                        val.get("loaded_mods").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
                    if let Some(t0) = guard.start_instant {
                        guard.last_transition_ms = Some(t0.elapsed().as_secs_f64() * 1000.0);
                    }
                    guard.status = EngineStatus::Ready {
                        pid: child_pid,
                        listen_ip,
                        listen_port,
                        loaded_mods,
                    };
                }
                "running" => {
                    let listen_ip = val
                        .get("listen_ip")
                        .and_then(|v| v.as_str())
                        .unwrap_or("127.0.0.10")
                        .to_string();
                    let listen_port = val
                        .get("listen_port")
                        .and_then(|v| v.as_u64())
                        .unwrap_or(9250) as u16;
                    let active_connections = val
                        .get("active_connections")
                        .and_then(|v| v.as_u64())
                        .unwrap_or(1) as usize;
                    guard.status = EngineStatus::Running {
                        pid: child_pid,
                        listen_ip,
                        listen_port,
                        active_connections,
                    };
                }
                "stopped" => {
                    guard.status = EngineStatus::Stopped;
                    guard.settings_windows.clear();
                }
                "failed" => {
                    let detail = val
                        .get("detail")
                        .and_then(|v| v.as_str())
                        .unwrap_or("Unknown engine error")
                        .to_string();
                    guard.status = EngineStatus::Failed(detail);
                }
                _ => {}
            }
            guard.mark_dirty();
        }
        "settings_window" => {
            let mod_name = val
                .get("mod")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let ev = val.get("event").and_then(|v| v.as_str()).unwrap_or("");
            let title = val
                .get("title")
                .and_then(|v| v.as_str())
                .unwrap_or(&mod_name)
                .to_string();
            let settings = val.get("settings").cloned().unwrap_or(Value::Null);

            let is_open = ev != "closed";
            if let Some(existing) = guard
                .settings_windows
                .iter_mut()
                .find(|w| w.mod_name == mod_name)
            {
                existing.title = title.clone();
                existing.is_open = is_open;
                existing.settings = settings.clone();
            } else {
                guard.settings_windows.push(SettingsWindowState {
                    mod_name: mod_name.clone(),
                    title: title.clone(),
                    is_open,
                    settings: settings.clone(),
                });
            }
            guard.push_log(
                LogLevel::Info,
                format!("[settings-ui] {} window {}: {}", mod_name, ev, title),
            );
            guard.mark_dirty();
        }
        _ => {}
    }
}

pub fn write_compat_host_script(profile_root: &Path) -> Result<PathBuf> {
    let dir = profile_root.join(".toolbox-rust-compat");
    fs::create_dir_all(&dir)?;
    let script_path = dir.join("compat-host.js");
    fs::write(&script_path, COMPAT_HOST_JS)?;
    Ok(script_path)
}

pub fn stage_native_connection(profile_root: &Path) -> Result<PathBuf> {
    use sha2::{Digest, Sha256};
    let executable = std::env::current_exe()?;
    let binary = executable
        .parent()
        .context("Missing executable folder")?
        .join("toolbox_node.dll");
    let bytes = fs::read(&binary).with_context(|| format!(
        "Rust connection module is missing at {}. Build toolbox-node with the launcher or select --engine legacy.", binary.display()))?;
    let hash = format!("{:x}", Sha256::digest(&bytes));
    let dir = profile_root.join(".toolbox-rust-compat");
    fs::create_dir_all(&dir)?;
    let staged = dir.join(format!("toolbox-native-{hash}.node"));
    if !staged.exists() {
        crate::profile::atomic_write(&staged, &bytes)?;
    }
    crate::profile::atomic_write(
        &dir.join("native-connection.js"),
        include_bytes!("native_connection.js"),
    )?;
    Ok(staged)
}

const COMPAT_HOST_JS: &str = r#"'use strict';
require('module').wrapper[0] += `'use strict';`;

const fs = require('fs');
const path = require('path');
const net = require('net');
const readline = require('readline');
const EventEmitter = require('events');
const { app } = require('electron');

const profileRoot = path.resolve(__dirname, '..');
process.chdir(profileRoot);

const EVENT_PREFIX = '@@TTB_EVENT@@';
const controlPort = Number(process.env.TTB_CONTROL_PORT || 0);
let controlSocket = null;
let controlConnected = false;
let shuttingDown = false;
const pendingEvents = [];

function emitEvent(payload) {
    const line = EVENT_PREFIX + JSON.stringify(payload) + '\n';
    if (controlSocket && controlConnected) {
        try {
            controlSocket.write(line);
        } catch (_) {}
    } else if (controlPort > 0) {
        pendingEvents.push(line);
    }
}

console.log = (...args) => {
    const msg = args.map(a => typeof a === 'string' ? a : (a && a.stack ? a.stack : String(a))).join(' ');
    for (const line of msg.split(/\r?\n/)) {
        if (line.trim().length > 0) {
            emitEvent({ type: 'log', level: 'info', message: line });
        }
    }
};

console.warn = (...args) => {
    const msg = args.map(a => typeof a === 'string' ? a : (a && a.stack ? a.stack : String(a))).join(' ');
    for (const line of msg.split(/\r?\n/)) {
        const trimmed = line.trim();
        if (!trimmed) continue;
        const clean = trimmed.startsWith('warn:') ? trimmed.slice(5) : trimmed;
        emitEvent({ type: 'log', level: 'warn', message: clean });
    }
};

console.error = (...args) => {
    const msg = args.map(a => typeof a === 'string' ? a : (a && a.stack ? a.stack : String(a))).join(' ');
    for (const line of msg.split(/\r?\n/)) {
        const trimmed = line.trim();
        if (!trimmed) continue;
        if (trimmed.startsWith('warn:')) {
            emitEvent({ type: 'log', level: 'warn', message: trimmed.slice(5) });
        } else {
            emitEvent({ type: 'log', level: 'error', message: trimmed });
        }
    }
};

// Keep Electron alive when mod-owned windows close (since the old main window is suppressed).
app.on('window-all-closed', (e) => {
    e.preventDefault();
});

app.commandLine.appendSwitch('autoplay-policy', 'no-user-gesture-required');
app.commandLine.appendSwitch('force_low_power_gpu');

let proxy = null;
let proxyConfig = null;
const activeSettingsUIs = new Map();
const offlineNetworkMods = new Map();
let sharedOfflineDispatch = null;

function bindSettingsInstance(instance) {
    if (!instance || !instance.ui || !instance.ui.mod || !instance.ui.mod.info) return;
    const modName = (instance.ui.mod.info.name || 'unknown').toLowerCase();
    const guiTitle = (instance.ui.options && instance.ui.options.title) || `${modName} - Settings`;
    activeSettingsUIs.set(modName, instance);

    if (!instance.__ttbBound) {
        instance.__ttbBound = true;
        instance.on('update', (updatedSettings) => {
            try {
                if (instance.ui && instance.ui.mod) {
                    instance.ui.mod.settings = updatedSettings;
                    if (typeof instance.ui.mod.saveSettings === 'function') {
                        instance.ui.mod.saveSettings();
                    }
                }
            } catch (_) {}
            emitEvent({
                type: 'settings_window',
                mod: modName,
                event: 'updated',
                title: guiTitle,
                settings: updatedSettings
            });
        });
    }
}

function hookTeraModUI() {
    try {
        const modUiPath = path.join(profileRoot, 'node_modules', 'tera-mod-ui', 'settings.js');
        const Settings = require(modUiPath);
        if (Settings.__ttbHooked) return;
        Settings.__ttbHooked = true;

        const origOn = Settings.prototype.on;
        const origShow = Settings.prototype.show;
        const origClose = Settings.prototype.close;

        Settings.prototype.on = function(event, listener) {
            const res = origOn.call(this, event, listener);
            if (event === 'update' && !this.__ttbBound) {
                bindSettingsInstance(this);
            }
            return res;
        };

        Settings.prototype.show = function(...args) {
            bindSettingsInstance(this);
            const modName = ((this.ui && this.ui.mod && this.ui.mod.info && this.ui.mod.info.name) || 'unknown').toLowerCase();
            const guiTitle = (this.ui && this.ui.options && this.ui.options.title) || `${modName} - Settings`;

            const res = origShow.apply(this, args);
            if (this.ui && this.ui.window) {
                const win = this.ui.window;
                win.once('closed', () => {
                    emitEvent({
                        type: 'settings_window',
                        mod: modName,
                        event: 'closed',
                        title: guiTitle,
                        settings: this.settings
                    });
                });
                win.webContents.once('did-finish-load', () => {
                    emitEvent({
                        type: 'settings_window',
                        mod: modName,
                        event: 'opened',
                        title: guiTitle,
                        settings: this.settings
                    });
                });
            }
            return res;
        };

        Settings.prototype.close = function(...args) {
            return origClose.apply(this, args);
        };
    } catch (e) {
        console.error('[adapter] Failed to hook tera-mod-ui:', e);
    }

    // Guard external-interface RpcServer against removing its 'error' listener before async EADDRINUSE fires
    try {
        const rpcPath = path.join(profileRoot, 'mods', 'external-interface', 'lib', 'rpc-server.js');
        if (fs.existsSync(rpcPath)) {
            const { RpcServer } = require(rpcPath);
            if (RpcServer && !RpcServer.__ttbHooked) {
                RpcServer.__ttbHooked = true;
                RpcServer.prototype.stop = function() {
                    if (this.server) {
                        this.server.removeAllListeners('request');
                        this.server.removeAllListeners('connection');
                        this.server.removeAllListeners('listening');
                        if (this.server.listenerCount('error') === 0) {
                            this.server.on('error', () => {});
                        }
                        try { this.server.close(); } catch (_) {}
                    }
                };
            }
        }
    } catch (_) {}

    // The bundled ping helper requires elevation. Keep the mod usable through
    // its existing fallback when Windows refuses that helper.
    try {
        const pingPath = path.join(profileRoot, 'mods', 'ping', 'index.js');
        if (fs.existsSync(pingPath)) {
            const exports = require(pingPath);
            if (typeof exports.NetworkMod === 'function' && !exports.__rustHelperGuard) {
                const OriginalPing = exports.NetworkMod;
                exports.NetworkMod = class extends OriginalPing {
                    constructor(mod) {
                        super(mod);
                        if (this.ping_checker) this.ping_checker.on('error', error => {
                            console.warn('[ping] ConnectionStats helper unavailable (' + error.code + '); using the built-in fallback.');
                            this.setup_old_ping_detection();
                        });
                    }
                };
                exports.__rustHelperGuard = true;
            }
        }
    } catch (error) { console.warn('[ping] Could not install helper error handler:', error.message); }
}

function checkPortAvailable(host, port) {
    return new Promise((resolve) => {
        const tester = net.createServer()
            .once('error', () => resolve(false))
            .once('listening', () => {
                tester.close(() => resolve(true));
            })
            .listen(port, host);
    });
}

function getOrCreateOfflineDispatch(modManager) {
    if (sharedOfflineDispatch) return sharedOfflineDispatch;

    const clientInterfaceStub = new EventEmitter();
    clientInterfaceStub.setMaxListeners(0);
    clientInterfaceStub.info = {
        arch: 'x64',
        publisher: 'eme',
        platform: 'pc',
        environment: 'live',
        language: 'usa',
        majorPatchVersion: 100,
        minorPatchVersion: 2,
        protocolVersion: 376012,
        path: profileRoot
    };
    clientInterfaceStub.configureCameraShake = () => {};
    clientInterfaceStub.flashWindow = () => {};
    clientInterfaceStub.hasFocus = () => Promise.resolve(true);
    clientInterfaceStub.queryData = () => Promise.resolve([]);
    clientInterfaceStub.installGPK = () => {};
    clientInterfaceStub.injectDLL = () => {};

    modManager.loadAllClient(clientInterfaceStub);

    let protocolMap = {};
    let sysmsgMap = {};
    try {
        const dataJsonPath = path.join(profileRoot, 'data', 'data.json');
        if (fs.existsSync(dataJsonPath)) {
            const rawData = JSON.parse(fs.readFileSync(dataJsonPath, 'utf8'));
            if (rawData.maps && rawData.maps['376012']) {
                protocolMap = Object.assign({}, rawData.maps['376012']);
            }
        }
    } catch (_) {}

    const Dispatch = require(path.join(profileRoot, 'node_modules', 'tera-network-proxy', 'lib', 'connection', 'dispatch'));
    const connectionStub = {
        metadata: {
            publisher: 'eme',
            platform: 'pc',
            environment: 'live',
            language: 'usa',
            majorPatchVersion: 100,
            minorPatchVersion: 2,
            protocolVersion: 376012,
            maps: { protocol: protocolMap, sysmsg: sysmsgMap },
            dataFolder: path.join(profileRoot, 'data'),
            serverId: 1,
            serverList: {}
        },
        serverConnection: { remoteAddress: '127.0.0.1' },
        clientInterfaceConnection: clientInterfaceStub,
        sendClient: () => {},
        sendServer: () => {}
    };
    sharedOfflineDispatch = new Dispatch(connectionStub);
    for (const coreMod of ['command', 'tera-game-state', 'library']) {
        const m = modManager.get(coreMod);
        if (m && !offlineNetworkMods.has(coreMod)) {
            try {
                m.loadNetworkInstance(sharedOfflineDispatch, false);
                offlineNetworkMods.set(coreMod, sharedOfflineDispatch);
            } catch (_) {}
        }
    }
    return sharedOfflineDispatch;
}

async function openModSettingsWindow(modName) {
    if (!proxy || !proxy.modManager) {
        throw new Error('Proxy is not running');
    }
    const lower = modName.toLowerCase();
    let mod = proxy.modManager.get(lower);
    if (!mod) {
        mod = proxy.modManager.load(lower, true);
    }
    if (!mod) {
        throw new Error(`Mod "${modName}" is not loaded`);
    }

    if (activeSettingsUIs.has(lower)) {
        const existingUi = activeSettingsUIs.get(lower);
        existingUi.show();
        return;
    }

    // Instantiate an offline NetworkMod session if no live client is connected yet
    if (!offlineNetworkMods.has(lower)) {
        const offlineDispatch = getOrCreateOfflineDispatch(proxy.modManager);
        const NetModInterface = mod.loadNetworkInstance(offlineDispatch, false);
        if (NetModInterface) {
            offlineNetworkMods.set(lower, offlineDispatch);
        }
    }

    // Wait up to 2500ms in case the mod initializes its GUI asynchronously.
    const waitDeadline = Date.now() + 2500;
    while (!activeSettingsUIs.has(lower) && Date.now() < waitDeadline) {
        await new Promise(r => setTimeout(r, 25));
    }

    if (activeSettingsUIs.has(lower)) {
        activeSettingsUIs.get(lower).show();
        return;
    }

    // Fallback if mod defines settings_structure.js directly
    const structurePath = path.join(mod.info.path, 'settings_structure.js');
    if (fs.existsSync(structurePath)) {
        const SettingsUI = require('tera-mod-ui').Settings;
        const ui = new SettingsUI(mod, require(structurePath), mod.settings);
        ui.on('update', (settings) => {
            mod.settings = settings;
            mod.saveSettings();
        });
        activeSettingsUIs.set(lower, ui);
        ui.show();
        return;
    }

    throw new Error(`Mod "${modName}" did not register a settings UI`);
}

function updateModSettingValue(modName, key, value) {
    const lower = modName.toLowerCase();
    const ui = activeSettingsUIs.get(lower);
    if (!ui) {
        throw new Error(`No active settings UI for "${modName}"`);
    }
    ui.settings[key] = value;
    ui.emit('update', ui.settings);
    if (ui.ui && ui.ui.window && !ui.ui.window.isDestroyed()) {
        ui.update(ui.settings);
    }
}

function closeModSettingsWindow(modName) {
    const lower = modName.toLowerCase();
    const ui = activeSettingsUIs.get(lower);
    if (ui) {
        ui.close();
    }
}

async function startEngine() {
    emitEvent({ type: 'state', state: 'starting' });
    hookTeraModUI();

    const { initGlobalSettings, setHighestProcessPriority } = require(path.join(profileRoot, 'bin', 'utils'));
    const { loadConfig } = require(path.join(profileRoot, 'bin', 'config'));
    const { InitializeDefaultInstance } = require(path.join(profileRoot, 'node_modules', 'tera-toolbox-mui'));

    await initGlobalSettings(false);
    proxyConfig = loadConfig(false);
    InitializeDefaultInstance(proxyConfig.uilanguage || 'en');

    global.TeraProxy.GUIMode = true;
    global.TeraProxy.DevMode = !!proxyConfig.devmode;
    global.TeraProxy.GUITheme = (proxyConfig.gui && proxyConfig.gui.theme) || 'dark';

    const listenHost = proxyConfig.interface_listenip || '127.0.0.10';
    let listenPort = proxyConfig.interface_listenport || 9250;
    if (process.env.TTB_GUI_FIXTURE === '1') {
        proxyConfig.interface_listenport = 0;
        proxyConfig.listenport = 0;
    } else if (!await checkPortAvailable(listenHost, listenPort)) {
        throw Error(`Game interface ${listenHost}:${listenPort} is already in use. Exit the other Toolbox before starting this profile.`);
    }

    const modsFolder = path.join(profileRoot, 'mods');
    const dataFolder = path.join(profileRoot, 'data');
    const TeraProxy = require(path.join(profileRoot, 'bin', 'proxy'));

    let nativeRuntime;
    if (process.env.TTB_NATIVE_CONNECTION) {
        nativeRuntime = require(path.join(__dirname, 'native-connection.js'))(profileRoot, process.env.TTB_NATIVE_CONNECTION);
        // connection-manager may have been loaded earlier through a mod's imports.
        delete require.cache[require.resolve(path.join(profileRoot, 'bin', 'connection-manager'))];
        console.log('[engine] Rust framing and encryption active; JavaScript mod dispatcher active.');
    }

    proxy = new TeraProxy(modsFolder, dataFolder, proxyConfig);
    if (process.env.TTB_GUI_FIXTURE === '1') proxy.listenPort = 0;
    const connectionsChanged = count => {
        if (!proxy || !proxy.clientInterfaceServer) return;
        const address = proxy.clientInterfaceServer.server.address();
        if (!address) return;
        emitEvent({type:'state',state:count ? 'running' : 'ready',listen_ip:address.address,
            listen_port:address.port,active_connections:count,loaded_mods:proxy.modManager ? proxy.modManager.loadedMods.size : 0});
    };
    if (nativeRuntime && process.env.TTB_NATIVE_TRANSPORT === 'tcp') {
        nativeRuntime.installRuntime(proxy, connectionsChanged);
        console.log('[engine] Rust TCP transport active.');
    } else {
        const manager = proxy.connectionManager;
        const active = manager.activeConnections;
        const add = active.add.bind(active);
        const remove = active.delete.bind(active);
        active.add = value => {
            const result=add(value);
            manager.hasActiveConnections=active.size>0;
            connectionsChanged(active.size);
            return result;
        };
        active.delete = value => {
            const result=remove(value);
            manager.hasActiveConnections=active.size>0;
            connectionsChanged(active.size);
            return result;
        };
    }
    try {
        setHighestProcessPriority();
    } catch (_) {}

    proxy.clientInterfaceServer.server.once('listening', () => {
        emitEvent({
            type: 'state',
            state: 'ready',
            listen_ip: listenHost,
            listen_port: proxy.clientInterfaceServer.server.address().port,
            loaded_mods: proxy.modManager ? proxy.modManager.loadedMods.size : 0
        });
    });

    proxy.clientInterfaceServer.server.once('error', (err) => {
        emitEvent({
            type: 'state',
            state: 'failed',
            detail: err ? err.message : 'clientInterfaceServer error'
        });
        setTimeout(() => app.exit(1), 50);
    });

    if (process.env.TTB_GUI_FIXTURE === '1') {
        proxy.clientInterfaceServer.server.listen(0, listenHost);
    } else {
        proxy.run();
    }
}

function stopEngine() {
    for (const [, ui] of activeSettingsUIs.entries()) {
        try { ui.close(); } catch (_) {}
    }
    activeSettingsUIs.clear();

    if (proxy && proxy.modManager) {
        for (const [modName, dispatch] of offlineNetworkMods.entries()) {
            try {
                const mod = proxy.modManager.get(modName);
                if (mod) mod.unloadNetworkInstance(dispatch, false);
            } catch (_) {}
        }
    }
    offlineNetworkMods.clear();
    sharedOfflineDispatch = null;

    if (proxy) {
        try {
            proxy.destructor();
        } catch (e) {
            console.error('[adapter] Error stopping proxy:', e);
        }
        proxy = null;
    }

    try {
        const { setNormalProcessPriority } = require(path.join(profileRoot, 'bin', 'utils'));
        setNormalProcessPriority();
    } catch (_) {}

    emitEvent({ type: 'state', state: 'stopped' });
}

function handleCommandLine(line) {
    const trimmed = line.trim();
    if (!trimmed) return;
    try {
        const msg = JSON.parse(trimmed);
        switch (msg.cmd) {
            case 'open_settings':
                Promise.resolve(openModSettingsWindow(msg.mod)).catch((e) => {
                    console.error('[adapter] Command error:', e.message || e);
                });
                break;
            case 'update_setting':
                updateModSettingValue(msg.mod, msg.key, msg.value);
                break;
            case 'close_settings':
                closeModSettingsWindow(msg.mod);
                break;
            case 'stop':
                shuttingDown = true;
                stopEngine();
                setTimeout(() => app.exit(0), 50);
                break;
            case 'quit':
                shuttingDown = true;
                stopEngine();
                app.exit(0);
                break;
        }
    } catch (e) {
        console.error('[adapter] Command error:', e.message || e);
    }
}

if (controlPort > 0) {
    controlSocket = net.connect(controlPort, '127.0.0.1', () => {
        controlSocket.setNoDelay(true);
        controlConnected = true;
        while (pendingEvents.length > 0) {
            const line = pendingEvents.shift();
            try { controlSocket.write(line); } catch (_) {}
        }
    });
    controlSocket.on('error', () => {});
    controlSocket.on('close', () => {
        controlConnected = false;
        if (!shuttingDown) {
            shuttingDown = true;
            stopEngine();
            app.exit(1);
        }
    });
    const rl = readline.createInterface({ input: controlSocket });
    rl.on('line', handleCommandLine);
}

app.whenReady().then(() => {
    startEngine().catch((err) => {
        emitEvent({
            type: 'state',
            state: 'failed',
            detail: err ? (err.stack || err.message || String(err)) : 'Startup failed'
        });
        setTimeout(() => app.exit(1), 50);
    });
});
"#;
