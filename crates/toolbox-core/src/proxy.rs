use crate::crypto::PaddingTable;
use crate::dispatch::Dispatch;
use crate::protocol::ProtocolCatalog;
use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::fs;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;

pub fn publisher_from_language(language: &str) -> Result<&'static str> {
    match language.to_ascii_uppercase().as_str() {
        "USA" => Ok("EME"),
        "EUR" | "FRA" | "GER" | "RUS" => Ok("GF"),
        "KOR" => Ok("BH"),
        "JPN" => Ok("PM"),
        "TW" => Ok("M5"),
        other => bail!("Invalid language \"{}\"!", other),
    }
}

pub fn is_gpk_compatible(data: &[u8], arch: &str) -> bool {
    if data.len() < 6 {
        return false;
    }
    let magic = u32::from_le_bytes([data[0], data[1], data[2], data[3]]);
    if magic != 0x9E2A_83C1 {
        return false;
    }
    let file_version = u16::from_le_bytes([data[4], data[5]]);
    match arch {
        "ia32" => file_version <= 610,
        "x64" => file_version >= 897,
        _ => true,
    }
}

#[derive(Debug, Clone)]
struct InstalledGpkEntry {
    hash: String,
    count: usize,
}

/// Native Rust port of `node_modules/tera-client-interface/GPKManager.js`.
#[derive(Debug, Default)]
pub struct GpkManager {
    pub folder_name: String,
    installed_files: HashMap<PathBuf, InstalledGpkEntry>,
}

impl GpkManager {
    pub fn new(folder_name: impl Into<String>) -> Self {
        Self {
            folder_name: folder_name.into(),
            installed_files: HashMap::new(),
        }
    }

    pub fn gpk_folder_path(&self, client_folder: &Path) -> PathBuf {
        client_folder
            .join("S1Game")
            .join("CookedPC")
            .join(&self.folder_name)
    }

    pub fn full_path(&self, client_folder: &Path, filename: &str) -> PathBuf {
        self.gpk_folder_path(client_folder).join(filename)
    }

    pub fn has_installed(&self, client_folder: &Path) -> bool {
        let folder = self.gpk_folder_path(client_folder);
        self.installed_files.keys().any(|p| p.starts_with(&folder))
    }

    pub fn initialize(&self, client_folder: &Path) {
        if !self.has_installed(client_folder) {
            // Files from another installation belong to that installation.
            let _ = fs::remove_dir(self.gpk_folder_path(client_folder));
        }
    }

    pub fn install(
        &mut self,
        client_folder: &Path,
        filename: &str,
        from_path: &Path,
        arch: &str,
    ) -> Result<PathBuf> {
        for part in [&*self.folder_name, filename] {
            if part.is_empty()
                || Path::new(part)
                    .components()
                    .any(|component| !matches!(component, std::path::Component::Normal(_)))
            {
                bail!("Expected a relative GPK path");
            }
        }
        let full_path = self.full_path(client_folder, filename);
        let contents = fs::read(from_path)
            .with_context(|| format!("Failed to read GPK source {}", from_path.display()))?;
        if !is_gpk_compatible(&contents, arch) {
            bail!(
                "Trying to install incompatible GPK file: {}",
                full_path.display()
            );
        }

        let mut hasher = Sha256::new();
        hasher.update(&contents);
        let from_hash = format!("{:X}", hasher.finalize());

        if let Some(entry) = self.installed_files.get_mut(&full_path) {
            if entry.hash != from_hash {
                bail!(
                    "Trying to install two different GPK files with the same name: {}",
                    full_path.display()
                );
            }
            entry.count += 1;
            return Ok(full_path);
        }

        let parent = full_path
            .parent()
            .context("Missing GPK destination folder")?;
        fs::create_dir_all(client_folder)?;
        let canonical_root = client_folder.canonicalize()?;
        let mut current = client_folder.to_owned();
        for part in parent.strip_prefix(client_folder)?.components() {
            current.push(part);
            if current.exists() {
                if !current.canonicalize()?.starts_with(&canonical_root) {
                    bail!("GPK destination is outside the client folder");
                }
            } else {
                fs::create_dir(&current)?;
            }
        }
        let mut staged = tempfile::NamedTempFile::new_in(parent)?;
        staged.write_all(&contents)?;
        staged.persist_noclobber(&full_path).with_context(|| {
            format!("Installing GPK without overwriting {}", full_path.display())
        })?;

        self.installed_files.insert(
            full_path.clone(),
            InstalledGpkEntry {
                hash: from_hash,
                count: 1,
            },
        );
        Ok(full_path)
    }

    pub fn uninstall(&mut self, client_folder: &Path, filename: &str) {
        let full_path = self.full_path(client_folder, filename);
        self.uninstall_full_path(&full_path);
    }

    fn uninstall_full_path(&mut self, full_path: &Path) {
        let Some(entry) = self.installed_files.get_mut(full_path) else {
            return;
        };
        if entry.count > 1 {
            entry.count -= 1;
        } else {
            match fs::remove_file(full_path) {
                Ok(()) => {
                    self.installed_files.remove(full_path);
                }
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                    self.installed_files.remove(full_path);
                }
                Err(_) => {} // Retain ownership so a subsequent cleanup can retry.
            }
        }
    }

    pub fn uninstall_all(&mut self, client_folder: &Path) {
        let folder = self.gpk_folder_path(client_folder);
        let keys: Vec<PathBuf> = self
            .installed_files
            .keys()
            .filter(|p| p.starts_with(&folder))
            .cloned()
            .collect();
        if keys.is_empty() {
            return;
        }
        for k in keys {
            self.uninstall_full_path(&k);
        }
        if !self.has_installed(client_folder) && folder.exists() {
            let _ = fs::remove_dir(&folder);
        }
    }
}

const OUTPUT_SHRINK_THRESHOLD: usize = 256 * 1024;
const OUTPUT_RETAIN_CAPACITY: usize = 64 * 1024;
const SCRATCH_ACTION_RETAIN: usize = 64;

/// Paired TERA game-client <-> proxy <-> game-server session state machine (`state: -1 -> 0 -> 1 -> 2`).
pub struct ProxyConnection {
    pub state: i32,
    wire: crate::wire::WireSession,
    pub dispatch: Dispatch,
    pub to_client_bytes: Vec<u8>,
    pub to_server_bytes: Vec<u8>,
    scratch_actions: Vec<crate::wire::WireAction>,
}

impl ProxyConnection {
    pub fn new(
        catalog: Arc<ProtocolCatalog>,
        padding_table: Arc<PaddingTable>,
        protocol_version: u32,
        major_patch_version: u32,
        minor_patch_version: u32,
        platform: impl Into<String>,
        check_integrity: bool,
    ) -> Self {
        let dispatch = Dispatch::new(
            catalog,
            padding_table,
            protocol_version,
            major_patch_version,
            minor_patch_version,
            platform,
            check_integrity,
        );
        Self {
            state: -1,
            wire: crate::wire::WireSession::new(protocol_version, major_patch_version),
            dispatch,
            to_client_bytes: Vec::new(),
            to_server_bytes: Vec::new(),
            scratch_actions: Vec::new(),
        }
    }

    pub fn clear_and_trim_outputs(&mut self) {
        self.to_client_bytes.clear();
        if self.to_client_bytes.capacity() > OUTPUT_SHRINK_THRESHOLD {
            self.to_client_bytes.shrink_to(OUTPUT_RETAIN_CAPACITY);
        }
        self.to_server_bytes.clear();
        if self.to_server_bytes.capacity() > OUTPUT_SHRINK_THRESHOLD {
            self.to_server_bytes.shrink_to(OUTPUT_RETAIN_CAPACITY);
        }
    }

    pub fn flush_emitted_packets(&mut self) -> Result<()> {
        if self.dispatch.emitted_packets.is_empty() {
            return Ok(());
        }
        let emitted = self.dispatch.drain_emitted_packets();
        for pkt in emitted {
            if pkt.outgoing {
                self.wire
                    .encode_into(false, &pkt.data, &mut self.to_server_bytes)?;
            } else {
                self.wire
                    .encode_into(true, &pkt.data, &mut self.to_client_bytes)?;
            }
        }
        Ok(())
    }

    /// Processes raw bytes arriving from the remote TERA game server.
    pub fn on_server_data(&mut self, data: &[u8]) -> Result<()> {
        let mut actions = std::mem::take(&mut self.scratch_actions);
        actions.clear();
        let fed = self.wire.feed_into(true, data, &mut actions);
        self.state = self.wire.state();
        let result = fed.and_then(|()| self.dispatch_actions(&mut actions, None));
        self.restore_scratch_actions(actions);
        result
    }

    /// Processes owned raw bytes arriving from the remote TERA game server without re-copying.
    pub fn on_server_vec(&mut self, data: Vec<u8>) -> Result<()> {
        let mut actions = std::mem::take(&mut self.scratch_actions);
        actions.clear();
        let fed = self.wire.feed_owned_into(true, data, &mut actions);
        self.state = self.wire.state();
        let result = fed.and_then(|()| self.dispatch_actions(&mut actions, None));
        self.restore_scratch_actions(actions);
        result
    }

    /// Processes a caller-owned server read buffer in place so it can be recycled.
    pub fn on_server_in_place(&mut self, data: &mut Vec<u8>) -> Result<()> {
        let mut actions = std::mem::take(&mut self.scratch_actions);
        actions.clear();
        let fed = self.wire.feed_in_place_into(true, data, &mut actions);
        self.state = self.wire.state();
        let result = fed.and_then(|()| self.dispatch_actions(&mut actions, Some(data)));
        self.restore_scratch_actions(actions);
        result
    }

    /// Processes raw bytes arriving from the local TERA game client (`RealClient`).
    pub fn on_client_data(&mut self, data: &[u8]) -> Result<()> {
        let mut actions = std::mem::take(&mut self.scratch_actions);
        actions.clear();
        let fed = self.wire.feed_into(false, data, &mut actions);
        self.state = self.wire.state();
        let result = fed.and_then(|()| self.dispatch_actions(&mut actions, None));
        self.restore_scratch_actions(actions);
        result
    }

    /// Processes owned raw bytes arriving from the local TERA game client without re-copying.
    pub fn on_client_vec(&mut self, data: Vec<u8>) -> Result<()> {
        let mut actions = std::mem::take(&mut self.scratch_actions);
        actions.clear();
        let fed = self.wire.feed_owned_into(false, data, &mut actions);
        self.state = self.wire.state();
        let result = fed.and_then(|()| self.dispatch_actions(&mut actions, None));
        self.restore_scratch_actions(actions);
        result
    }

    /// Processes a caller-owned client read buffer in place so it can be recycled.
    pub fn on_client_in_place(&mut self, data: &mut Vec<u8>) -> Result<()> {
        let mut actions = std::mem::take(&mut self.scratch_actions);
        actions.clear();
        let fed = self.wire.feed_in_place_into(false, data, &mut actions);
        self.state = self.wire.state();
        let result = fed.and_then(|()| self.dispatch_actions(&mut actions, Some(data)));
        self.restore_scratch_actions(actions);
        result
    }

    fn restore_scratch_actions(&mut self, mut actions: Vec<crate::wire::WireAction>) {
        actions.clear();
        if actions.capacity() > SCRATCH_ACTION_RETAIN {
            actions.shrink_to(SCRATCH_ACTION_RETAIN);
        }
        self.scratch_actions = actions;
    }

    fn dispatch_actions(
        &mut self,
        actions: &mut Vec<crate::wire::WireAction>,
        mut recycle_slot: Option<&mut Vec<u8>>,
    ) -> Result<()> {
        self.state = self.wire.state();
        for action in actions.drain(..) {
            if action.handshake {
                if action.incoming {
                    self.to_client_bytes.extend_from_slice(&action.data);
                } else {
                    self.to_server_bytes.extend_from_slice(&action.data);
                }
            } else {
                let result = self.dispatch.handle(action.data, action.incoming, false)?;
                self.flush_emitted_packets()?;
                if let Some(packet) = result {
                    if action.incoming {
                        self.wire
                            .encode_into(true, &packet, &mut self.to_client_bytes)?;
                    } else {
                        self.wire
                            .encode_into(false, &packet, &mut self.to_server_bytes)?;
                    }
                    if let Some(slot) = recycle_slot.as_deref_mut() {
                        if slot.capacity() == 0 && packet.capacity() <= OUTPUT_RETAIN_CAPACITY {
                            *slot = packet;
                        }
                    }
                }
            }
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ClientInterfaceInfo {
    pub pid: Option<u32>,
    pub arch: String,
    pub path: String,
    pub language: String,
    pub publisher: String,
    pub platform: String,
    pub environment: String,
    pub major_patch_version: u32,
    pub minor_patch_version: u32,
    pub protocol_version: u32,
}

/// Null-terminated JSON frame parser/serializer matching `node_modules/tera-client-interface/index.js`.
#[derive(Debug, Default)]
pub struct NullTerminatedJsonCodec {
    buf: Vec<u8>,
}

impl NullTerminatedJsonCodec {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn feed(&mut self, chunk: &[u8]) -> Vec<Result<Value>> {
        self.buf.extend_from_slice(chunk);
        let mut out = Vec::new();
        let mut start = 0usize;
        while let Some(rel_end) = self.buf[start..].iter().position(|&b| b == 0) {
            let end = start + rel_end;
            if end > start {
                let slice = &self.buf[start..end];
                let parsed = serde_json::from_slice::<Value>(slice)
                    .context("Malformed null-terminated JSON packet");
                out.push(parsed);
            }
            start = end + 1;
        }
        if start > 0 {
            self.buf.drain(..start);
        }
        out
    }

    pub fn encode(command: &str, data: Value) -> Vec<u8> {
        let mut v = serde_json::to_vec(&json!({
            "command": command,
            "data": data,
        }))
        .unwrap_or_default();
        v.push(0);
        v
    }
}

/// Native Rust `ClientInterfaceServer` handling `info`, `installgpksresult`, `ready`, `get_sls`, `dcresult`, and `hasfocus`.
pub struct NativeClientInterfaceServer {
    pub listen_host: String,
    pub listen_port: u16,
    pub proxy_listen_ip: String,
    pub next_proxy_port: Arc<Mutex<u16>>,
    pub gpk_manager: Arc<Mutex<GpkManager>>,
    pub catalog: Arc<ProtocolCatalog>,
    pub clients: Arc<Mutex<Vec<ClientInterfaceInfo>>>,
    pub dc_results: Arc<Mutex<HashMap<u64, Value>>>,
    stop_flag: Arc<AtomicBool>,
}

impl NativeClientInterfaceServer {
    pub fn bind_and_start(
        listen_host: &str,
        preferred_port: u16,
        proxy_listen_ip: &str,
        proxy_base_port: u16,
        catalog: Arc<ProtocolCatalog>,
    ) -> Result<Self> {
        let (listener, actual_port) = match TcpListener::bind((listen_host, preferred_port)) {
            Ok(l) => {
                let port = l.local_addr()?.port();
                (l, port)
            }
            Err(_) => {
                let l = TcpListener::bind((listen_host, preferred_port + 1))?;
                let port = l.local_addr()?.port();
                (l, port)
            }
        };
        listener.set_nonblocking(true)?;

        let stop_flag = Arc::new(AtomicBool::new(false));
        let gpk_manager = Arc::new(Mutex::new(GpkManager::new("_Toolbox")));
        let clients = Arc::new(Mutex::new(Vec::new()));
        let dc_results = Arc::new(Mutex::new(HashMap::new()));
        let next_proxy_port = Arc::new(Mutex::new(proxy_base_port));

        let stop_clone = Arc::clone(&stop_flag);
        let gpk_clone = Arc::clone(&gpk_manager);
        let catalog_clone = Arc::clone(&catalog);
        let clients_clone = Arc::clone(&clients);
        let dc_clone = Arc::clone(&dc_results);
        let proxy_ip_str = proxy_listen_ip.to_string();
        let next_port_clone = Arc::clone(&next_proxy_port);

        thread::spawn(move || {
            while !stop_clone.load(Ordering::Relaxed) {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        let _ = stream.set_nodelay(true);
                        let gpk = Arc::clone(&gpk_clone);
                        let cat = Arc::clone(&catalog_clone);
                        let cls = Arc::clone(&clients_clone);
                        let dcr = Arc::clone(&dc_clone);
                        let pip = proxy_ip_str.clone();
                        let nport = Arc::clone(&next_port_clone);
                        thread::spawn(move || {
                            handle_client_interface_socket(
                                &mut stream,
                                &gpk,
                                &cat,
                                &cls,
                                &dcr,
                                &pip,
                                &nport,
                            );
                        });
                    }
                    Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(std::time::Duration::from_millis(10));
                    }
                    Err(_) => break,
                }
            }
        });

        Ok(Self {
            listen_host: listen_host.to_string(),
            listen_port: actual_port,
            proxy_listen_ip: proxy_listen_ip.to_string(),
            next_proxy_port,
            gpk_manager,
            catalog,
            clients,
            dc_results,
            stop_flag,
        })
    }

    pub fn stop(&self) {
        self.stop_flag.store(true, Ordering::Relaxed);
    }
}

fn handle_client_interface_socket(
    stream: &mut TcpStream,
    gpk_manager: &Arc<Mutex<GpkManager>>,
    _catalog: &Arc<ProtocolCatalog>,
    clients: &Arc<Mutex<Vec<ClientInterfaceInfo>>>,
    dc_results: &Arc<Mutex<HashMap<u64, Value>>>,
    proxy_listen_ip: &str,
    next_proxy_port: &Arc<Mutex<u16>>,
) {
    let mut codec = NullTerminatedJsonCodec::new();
    let mut buf = [0u8; 4096];
    let mut info = ClientInterfaceInfo::default();
    let mut client_folder: Option<PathBuf> = None;

    while let Ok(n) = stream.read(&mut buf) {
        if n == 0 {
            break;
        }
        for frame in codec.feed(&buf[..n]) {
            let Ok(msg) = frame else {
                continue;
            };
            let cmd = msg.get("command").and_then(|v| v.as_str()).unwrap_or("");
            let data = msg.get("data").cloned().unwrap_or_else(|| json!({}));

            match cmd {
                "info" => {
                    let just_started = data
                        .get("just_started")
                        .and_then(|v| v.as_bool())
                        .unwrap_or(false);
                    let err_str = data.get("error").and_then(|v| v.as_str()).unwrap_or("");
                    if !err_str.is_empty() && !err_str.contains("patch version") {
                        if just_started {
                            let _ = stream
                                .write_all(&NullTerminatedJsonCodec::encode("resume", json!({})));
                        }
                        continue;
                    }
                    let mut major = data
                        .get("majorPatchVersion")
                        .and_then(|v| v.as_u64())
                        .unwrap_or(100) as u32;
                    let mut minor = data
                        .get("minorPatchVersion")
                        .and_then(|v| v.as_u64())
                        .unwrap_or(2) as u32;
                    if err_str.contains("patch version") {
                        major = 100;
                        minor = 2;
                    }
                    let lang = data
                        .get("language")
                        .and_then(|v| v.as_str())
                        .unwrap_or("usa")
                        .to_lowercase();
                    let pub_code = publisher_from_language(&lang)
                        .unwrap_or("EME")
                        .to_lowercase();
                    let path_str = data
                        .get("path")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_string();
                    if !path_str.is_empty() {
                        client_folder = Path::new(&path_str).parent().map(|p| p.to_path_buf());
                    }

                    info = ClientInterfaceInfo {
                        pid: data.get("pid").and_then(|v| v.as_u64()).map(|n| n as u32),
                        arch: data
                            .get("arch")
                            .and_then(|v| v.as_str())
                            .unwrap_or("x64")
                            .to_string(),
                        path: path_str,
                        language: lang,
                        publisher: pub_code,
                        platform: "pc".to_string(),
                        environment: "live".to_string(),
                        major_patch_version: major,
                        minor_patch_version: minor,
                        protocol_version: 0,
                    };

                    if client_folder.is_some() {
                        if just_started {
                            let _ = stream.write_all(&NullTerminatedJsonCodec::encode(
                                "installgpks",
                                json!({ "folder": "_Toolbox" }),
                            ));
                        }
                    }
                }
                "installgpksresult" => {
                    let _ = stream.write_all(&NullTerminatedJsonCodec::encode("resume", json!({})));
                }
                "ready" => {
                    info.protocol_version = data
                        .get("protocolVersion")
                        .and_then(|v| v.as_u64())
                        .unwrap_or(381290) as u32;
                    if let Ok(mut list) = clients.lock() {
                        list.push(info.clone());
                    }
                }
                "dcresult" => {
                    if let Some(id) = data.get("id").and_then(|v| v.as_u64()) {
                        if let Ok(mut map) = dc_results.lock() {
                            map.insert(id, data);
                        }
                    }
                }
                "get_sls" => {
                    let mut out_data = data.clone();
                    if let Some(servers) = data.get("servers").and_then(|v| v.as_array()) {
                        let mut proxied = Vec::new();
                        let mut orig_filtered = Vec::new();
                        for s in servers {
                            let ip = s.get("ip").and_then(|v| v.as_str()).unwrap_or("");
                            if ip == proxy_listen_ip {
                                continue;
                            }
                            orig_filtered.push(s.clone());
                            let mut patched = s.clone();
                            if let Some(obj) = patched.as_object_mut() {
                                let title = obj
                                    .get("title")
                                    .and_then(|v| v.as_str())
                                    .unwrap_or("Server");
                                obj.insert(
                                    "title".to_string(),
                                    json!(format!("{} (Toolbox)", title)),
                                );
                                let alloc_port = {
                                    let mut p = next_proxy_port.lock().unwrap();
                                    let cur = *p;
                                    *p += 1;
                                    cur
                                };
                                obj.insert("ip".to_string(), json!(proxy_listen_ip));
                                obj.insert("port".to_string(), json!(alloc_port));
                                obj.remove("address");
                            }
                            proxied.push(patched);
                        }
                        proxied.extend(orig_filtered);
                        if let Some(root_obj) = out_data.as_object_mut() {
                            root_obj.insert("servers".to_string(), Value::Array(proxied));
                        }
                    }
                    let _ = stream.write_all(&NullTerminatedJsonCodec::encode("sls", out_data));
                }
                _ => {}
            }
        }
    }

    if let Some(cf) = client_folder {
        if let Ok(mut gpk) = gpk_manager.lock() {
            gpk.uninstall_all(&cf);
        }
    }
}
