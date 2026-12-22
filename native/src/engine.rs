use crate::{
    camera::{CameraBridge, CameraSession, CameraStore},
    interface::InterfaceServer,
    profile::Profile,
    transport::{Event, Listener},
};
use anyhow::{ensure, Context, Result};
use serde::Serialize;
use serde_json::{json, Value};
use std::{
    collections::HashSet,
    fs::{self, File},
    net::{IpAddr, SocketAddr, ToSocketAddrs},
    path::Path,
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Arc, Mutex,
    },
};
use toolbox_core::{PaddingTable, ProtocolCatalog, ProxyConnection};

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Snapshot {
    pub status: String,
    pub interface_address: Option<SocketAddr>,
    pub active_connections: usize,
    pub running_connections: usize,
    pub listeners: usize,
    pub errors: Vec<String>,
    pub messages: Vec<String>,
}

struct State {
    console: crate::console::Buffer,
    snapshot: Snapshot,
    active: HashSet<(usize, u64)>,
    running: HashSet<(usize, u64)>,
    next_route: usize,
    snapshot_seq: Arc<AtomicU64>,
    has_console: Arc<AtomicBool>,
    wake: Option<crate::transport::Wake>,
}
impl State {
    /// Something the window shows has changed.
    fn changed(&self) {
        self.snapshot_seq.fetch_add(1, Ordering::Release);
        if let Some(wake) = &self.wake {
            wake();
        }
    }
}
fn message(state: &mut State, text: String) {
    if state.snapshot.messages.len() == 128 {
        state.snapshot.messages.remove(0);
    }
    state.snapshot.messages.push(text);
    state.changed();
}

pub struct Engine {
    pub logger: Arc<crate::logger::registry::Registry>,
    external: Option<Arc<crate::external::Hub>>,
    interface: Arc<Mutex<Option<InterfaceServer>>>,
    listeners: Arc<Mutex<Vec<(u64, Listener)>>>,
    bridge: Option<Arc<crate::bridge::Bridge>>,
    state: Arc<Mutex<State>>,
    snapshot_seq: Arc<AtomicU64>,
    has_console: Arc<AtomicBool>,
    pub camera: Arc<CameraStore>,
    pub queries: Arc<crate::query::Broker>,
    pub clients: Arc<Mutex<std::collections::HashMap<u64, Arc<crate::client_data::ClientData>>>>,
    pub settings: Arc<crate::settings::Bank>,
    profile_lock: Option<File>,
}

impl Engine {
    /// Demo/imported profiles stay in loopback mode. A checksum-pinned game
    /// bridge manifest explicitly enables discovery of newly launched games.
    pub fn start(root: &Path) -> Result<Self> {
        Self::start_with(root, Default::default())
    }
    /// With the TCC whose windows and settings outlive this run.
    pub fn start_with(root: &Path, tcc: Arc<crate::tcc::Host>) -> Result<Self> {
        let profile = Arc::new(Profile::load(root)?);
        profile.ensure_startable()?;
        let bridge = match crate::bridge::Config::load(root)? {
            Some(config) => Some(crate::bridge::Bridge::new(
                config,
                crate::ninja_skill_effects::Packages::load(root, &profile.modules)?,
            )),
            None => None,
        };
        let live = bridge.is_some();
        ensure!(
            !live || profile.interface_listen == "127.0.0.10:9250".parse()?,
            "The native game interface requires 127.0.0.10:9250"
        );
        let lock = fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(root.join("native.lock"))?;
        lock.try_lock()
            .context("Native profile is already running")?;
        let protocol_str = profile.protocol_version.to_string();
        let catalog = ProtocolCatalog::load_for_protocol(
            &root.join("data"),
            &profile.platform,
            profile.major_patch_version,
            Some(&protocol_str),
        )?;
        let catalog = Arc::new(catalog);
        #[cfg(feature="memory-profile")]
        crate::memory_profile::register(&catalog);
        ensure!(
            catalog.has_opcode_map(&protocol_str),
            "Native profile has no matching opcode map"
        );
        let mut padding = if profile.check_integrity {
            PaddingTable::load_from_file(&root.join("data/padding.json"))?
        } else {
            PaddingTable::default()
        };
        padding.retain_protocol_version(profile.protocol_version);
        let padding = Arc::new(padding);
        #[cfg(feature="memory-profile")]
        crate::memory_profile::register(&padding);
        let camera = CameraStore::load(&root.join(&profile.camera_settings))?;
        let external = if profile
            .modules
            .iter()
            .any(|module| module.enabled && module.id == "external-interface")
        {
            Some(crate::external::Hub::production()?)
        } else {
            None
        };
        let external_routes = external.clone();
        let logger = Arc::new(crate::logger::registry::Registry::with_tcc(tcc));
        let logger_routes = logger.clone();
        let settings_bank = crate::settings::Bank::new(root);
        let global_settings = settings_bank.clone();
        let random = crate::random::system();
        let listeners: Arc<Mutex<Vec<(u64, Listener)>>> = Arc::new(Mutex::new(Vec::new()));
        let interface: Arc<Mutex<Option<InterfaceServer>>> = Arc::new(Mutex::new(None));
        let peers: Arc<Mutex<std::collections::HashMap<u64, crate::interface::Peer>>> =
            Arc::new(Mutex::new(std::collections::HashMap::new()));
        let endpoint_for_queries = peers.clone();
        let epoch = std::time::Instant::now();
        let queries = crate::query::Broker::new(
            Arc::new(move |client, command, data| {
                let peer = endpoint_for_queries
                    .lock()
                    .unwrap()
                    .get(&client)
                    .cloned()
                    .context("Client interface is disconnected")?;
                peer.send(command, data)
            }),
            Arc::new(move || epoch.elapsed().as_millis() as u64),
        );
        let clients: Arc<
            Mutex<std::collections::HashMap<u64, Arc<crate::client_data::ClientData>>>,
        > = Arc::new(Mutex::new(std::collections::HashMap::new()));
        let snapshot_seq = Arc::new(AtomicU64::new(1));
        let has_console = Arc::new(AtomicBool::new(false));
        let state = Arc::new(Mutex::new(State {
            console:Default::default(),
            snapshot: Snapshot {
                status: "Starting".into(),
                interface_address: None,
                active_connections: 0,
                running_connections: 0,
                listeners: 0,
                errors: vec![],
                messages: vec![format!("[engine] Native protocol {} / patch {}.{} loaded; {} enabled modules registered", profile.protocol_version, profile.major_patch_version, profile.minor_patch_version, profile.modules.iter().filter(|m| m.enabled).count())],
            },
            active: HashSet::new(),
            running: HashSet::new(),
            next_route: 0,
            snapshot_seq: snapshot_seq.clone(),
            has_console: has_console.clone(),
            wake: None,
        }));
        let routes = listeners.clone();
        let route_state = state.clone();
        let endpoint = interface.clone();
        let settings = camera.clone();
        let selected = profile.clone();
        let root_path = root.to_owned();
        let query_events = queries.clone();
        let client_events = clients.clone();
        let client_routes = clients.clone();
        let query_routes = queries.clone();
        let initialize_client_data = profile
            .modules
            .iter()
            .any(|module| module.enabled && module.id == "tera-game-state");
        let disconnect_routes = listeners.clone();
        let client_bridge = bridge.clone();
        let ready_profile = profile.clone();
        let interface_state = state.clone();
        let redirect: crate::interface::Redirect = Arc::new(move |server, metadata| {
            ensure!(
                metadata["protocolVersion"].as_u64() == Some(u64::from(selected.protocol_version))
                    && metadata["majorPatchVersion"].as_u64()
                        == Some(u64::from(selected.major_patch_version))
                    && metadata["minorPatchVersion"].as_u64()
                        == Some(u64::from(selected.minor_patch_version)),
                "Client protocol does not match the selected native profile"
            );
            let host = server
                .get("address")
                .or_else(|| server.get("ip"))
                .and_then(Value::as_str)
                .context("Missing server IP")?;
            let port = server["port"]
                .as_u64()
                .and_then(|port| u16::try_from(port).ok())
                .context("Invalid server port")?;
            let host: IpAddr = match host.parse() {
                Ok(host) => host,
                Err(error) => {
                    ensure!(live, "Invalid development server IP: {error}");
                    (host, port)
                        .to_socket_addrs()?
                        .find(|address| address.is_ipv4())
                        .context("Game server has no IPv4 address")?
                        .ip()
                }
            };
            let target = SocketAddr::new(host, port);
            let route_client = metadata["__nativeClientId"]
                .as_u64()
                .context("Missing route client owner")?;
            ensure!(
                routes.lock().unwrap().len() < 64,
                "Native development route limit reached"
            );
            let route_id = {
                let mut state = route_state.lock().unwrap();
                let id = state.next_route;
                state.next_route = state
                    .next_route
                    .checked_add(1)
                    .context("Native route identity exhausted")?;
                id
            };
            let catalog = catalog.clone();
            let padding = padding.clone();
            let profile = selected.clone();
            let native_root = root_path.clone();
            let client_data = client_routes.clone();
            let query_provider = query_routes.clone();
            let module_settings = global_settings.clone();
            let random = random.clone();
            let settings = settings.clone();
            let metadata = metadata.clone();
            let server_info = server.clone();
            let external = external_routes.clone();
            let logger = logger_routes.clone();
            let server_id = server["id"].clone();
            let server_name = server["name"].as_str().unwrap_or("").to_owned();
            let bridge_endpoint = endpoint.clone();
            let observe = route_state.clone();
            let trace_state = route_state.clone();
            let fast_connect = if live {
                crate::transport::FastConnectPolicy::LauncherExitLagFile {
                    path: root_path.join("fast-connect.json"),
                    server_name: server_name.clone(),
                }
            } else {
                crate::transport::FastConnectPolicy::Disabled
            };
            let mut listener = Listener::bind_mode(
                if live { "127.0.0.20:0" } else { "127.0.0.1:0" }.parse()?,
                target,
                fast_connect,
                Arc::new(move |session_id| {
                    let mut connection = ProxyConnection::new(
                        catalog.clone(),
                        padding.clone(),
                        profile.protocol_version,
                        profile.major_patch_version,
                        profile.minor_patch_version,
                        &profile.platform,
                        profile.check_integrity,
                    );
                    // Client-supplied opcodes override bundled/custom mappings, as
                    // in the existing client's ready negotiation.
                    if let Some(map) = metadata["protocol"].as_object() {
                        for (name, value) in map {
                            connection.dispatch.add_opcode(
                                name,
                                u16::try_from(value.as_u64().context("Invalid opcode")?)?,
                            );
                        }
                    }
                    if let Some(map) = metadata["sysmsg"].as_object() {
                        let map = map
                            .iter()
                            .map(|(name, value)| {
                                Ok((
                                    name.clone(),
                                    u16::try_from(
                                        value.as_u64().context("Invalid system-message ID")?,
                                    )?,
                                ))
                            })
                            .collect::<Result<_>>()?;
                        connection.dispatch.set_sysmsg_map(map);
                    }
                    // Log packet identity/length/decision only. Login ticket,
                    // account details, chat and other packet bodies stay private.
                    // Automatically unhooks itself once all 4 diagnostic buckets are filled.
                    let trace = trace_state.clone();
                    let counts = [
                        std::sync::atomic::AtomicUsize::new(0),
                        std::sync::atomic::AtomicUsize::new(0),
                        std::sync::atomic::AtomicUsize::new(0),
                        std::sync::atomic::AtomicUsize::new(0),
                    ];
                    let diag_hook_id = Arc::new(std::sync::atomic::AtomicU64::new(0));
                    let diag_hook_id_cb = diag_hook_id.clone();
                    let registered_id = connection.dispatch.hook_raw("native-connection-diagnostics", "*",
                        toolbox_core::HookOptions {
                            order: f64::INFINITY,
                            filter: toolbox_core::HookFilter { fake: None, incoming: None, modified: None, silenced: None },
                            ..Default::default()
                        }, move |dispatch, opcode, bytes, incoming, fake, meta| {
                            let bucket = usize::from(incoming) * 2 + usize::from(fake);
                            let limit = if fake { 8 } else { 16 };
                            let current = counts[bucket].load(std::sync::atomic::Ordering::Relaxed);
                            if current < limit {
                                let count = counts[bucket].fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
                                if count <= limit {
                                    let name = dispatch.name_for_opcode(opcode).unwrap_or("unknown");
                                    message(&mut trace.lock().unwrap(), format!(
                                        "[route {route_id}, connection {session_id}] [packet] {} {name} opcode={opcode} length={} generated={fake} suppressed={}",
                                        if incoming { "server->client" } else { "client->server" }, bytes.len(), meta.silenced));
                                }
                                if counts[0].load(std::sync::atomic::Ordering::Relaxed) >= 16
                                    && counts[1].load(std::sync::atomic::Ordering::Relaxed) >= 8
                                    && counts[2].load(std::sync::atomic::Ordering::Relaxed) >= 16
                                    && counts[3].load(std::sync::atomic::Ordering::Relaxed) >= 8
                                {
                                    let id = diag_hook_id_cb.load(std::sync::atomic::Ordering::Acquire);
                                    if id != 0 {
                                        dispatch.unhook(id);
                                    }
                                }
                            }
                            toolbox_core::RawHookOutcome::Pass
                        })?;
                    diag_hook_id.store(registered_id, std::sync::atomic::Ordering::Release);
                    let has_mods = profile
                        .modules
                        .iter()
                        .any(|module| module.enabled && module.id != "camera-control");
                    if profile.camera_enabled || has_mods {
                        let endpoint = bridge_endpoint.clone();
                        let client_id = metadata["__nativeClientId"]
                            .as_u64()
                            .context("Missing native client owner")?;
                        let bridge: CameraBridge = Arc::new(move |data| {
                            endpoint
                                .lock()
                                .unwrap()
                                .as_ref()
                                .context("Native interface is stopped")?
                                .send_to(client_id, "camerashake", data)
                        });
                        if has_mods {
                            Ok(Box::new(crate::session::ModSession::new_with_services(
                                &native_root,
                                &profile,
                                connection,
                                settings.clone(),
                                bridge,
                                metadata["publisher"].as_str().unwrap_or("eme"),
                                metadata["environment"].as_str().unwrap_or("live"),
                                crate::session::ClientServices {
                                    logger: Some(logger.clone()),
                                    game_pid: metadata["pid"]
                                        .as_u64()
                                        .and_then(|pid| u32::try_from(pid).ok())
                                        .unwrap_or(0),
                                    input: None,
                                    translation: None,
                                    external: external.as_ref().map(|hub| {
                                        crate::external::Connection {
                                            hub: hub.clone(),
                                            language: metadata["language"]
                                                .as_str()
                                                .unwrap_or("")
                                                .into(),
                                            server: server_info.clone(),
                                        }
                                    }),
                                    client_id,
                                    server_id: server_id.clone(),
                                    server_name: server_name.clone(),
                                    language: metadata["language"]
                                        .as_str()
                                        .unwrap_or("")
                                        .into(),
                                    queries: query_provider.clone(),
                                    data: client_data.lock().unwrap().get(&client_id).cloned(),
                                    settings: module_settings.clone(),
                                    random: random.clone(),
                                },
                            )?))
                        } else {
                            Ok(Box::new(CameraSession::new(
                                connection,
                                settings.clone(),
                                bridge,
                            )?))
                        }
                    } else {
                        Ok(Box::new(connection))
                    }
                }),
                Arc::new(move |event| {
                    let mut state = observe.lock().unwrap();
                    match event {
                        Event::Open(id) => {
                            state.active.insert((route_id, id));
                            message(&mut state, format!("[proxy] Route {route_id}, connection {id}: accepted game connection; original server {target}"));
                        }
                        Event::Running(id) => {
                            state.running.insert((route_id, id));
                        }
                        Event::Closed(id, error) => {
                            state.active.remove(&(route_id, id));
                            state.running.remove(&(route_id, id));
                            if let Some(error) = error {
                                if state.snapshot.errors.len() == 64 {
                                    state.snapshot.errors.remove(0);
                                }
                                state.snapshot.errors.push(error);
                            }
                        }
                        Event::Diagnostic(_, error) => {
                            if state.snapshot.errors.len() == 64 {
                                state.snapshot.errors.remove(0);
                            }
                            state.snapshot.errors.push(error);
                        }
                        Event::Stage(id, text) => {
                            message(
                                &mut state,
                                format!("[route {route_id}, connection {id}] {text}"),
                            );
                        }
                        Event::Console(id, mut line) => {
                            line.message =
                                format!("[route {route_id}, connection {id}] {}", line.message);
                            state.console.push(line);
                            state.has_console.store(true, Ordering::Release);
                        }
                    }
                    state.snapshot.active_connections = state.active.len();
                    state.snapshot.running_connections = state.running.len();
                    if state.snapshot.status != "Stopping" && state.snapshot.status != "Stopped" {
                        state.snapshot.status = if state.running.is_empty() {
                            if state.active.is_empty() {
                                "Ready"
                            } else {
                                "Connecting"
                            }
                        } else {
                            "Running"
                        }
                        .into();
                    }
                    state.changed();
                }),
                live,
            )?;
            let address = listener.address();
            // Always lock listeners before state to keep a single global lock order.
            let mut routes = routes.lock().unwrap();
            if routes.len() >= 64 {
                drop(routes);
                listener.stop();
                anyhow::bail!("Native development route limit reached");
            }
            routes.push((route_client, listener));
            let mut state = route_state.lock().unwrap();
            state.snapshot.listeners = routes.len();
            message(&mut state, format!("[redirect] Game interface client {route_client}: server {} ({target}) -> local proxy {address}", server["name"].as_str().unwrap_or("")));
            Ok(address)
        });
        let observer: crate::interface::Observer = Arc::new(move |event| {
            use crate::interface::ClientEvent;
            match event {
                ClientEvent::Info {
                    client_id,
                    metadata,
                    just_started,
                    peer,
                } => {
                    if let Some(bridge) = &client_bridge {
                        if let Err(error) = bridge.info(client_id, &metadata, just_started, &peer) {
                            let mut state = interface_state.lock().unwrap();
                            if state.snapshot.errors.len() == 64 {
                                state.snapshot.errors.remove(0);
                            }
                            state
                                .snapshot
                                .errors
                                .push(format!("Game startup: {error:#}"));
                            state.changed();
                            return Err(error);
                        }
                    }
                }
                ClientEvent::Ready {
                    client_id,
                    peer,
                    metadata,
                } => {
                    ensure!(
                        metadata["protocolVersion"].as_u64()
                            == Some(ready_profile.protocol_version as u64)
                            && metadata["majorPatchVersion"].as_u64()
                                == Some(ready_profile.major_patch_version as u64)
                            && metadata["minorPatchVersion"].as_u64()
                                == Some(ready_profile.minor_patch_version as u64),
                        "Client protocol does not match the selected native profile"
                    );
                    peers.lock().unwrap().insert(client_id, peer);
                    message(&mut interface_state.lock().unwrap(), format!("[interface] Client {client_id}: protocol {} / patch {}.{} negotiated; ready for server-list redirection", ready_profile.protocol_version, ready_profile.major_patch_version, ready_profile.minor_patch_version));
                    if initialize_client_data {
                        let data = crate::client_data::ClientData::start(
                            client_id,
                            metadata["majorPatchVersion"].as_u64().unwrap_or(0) as u32,
                            query_events.clone(),
                        )?;
                        client_events.lock().unwrap().insert(client_id, data);
                    }
                }
                ClientEvent::Data {
                    client_id,
                    command,
                    data,
                } if command == "dcresult" => {
                    query_events.receive(client_id, data)?;
                    let cache = client_events.lock().unwrap().get(&client_id).cloned();
                    if let Some(cache) = cache {
                        let _ = cache.poll();
                    }
                }
                ClientEvent::QueryResult { client_id, data } => {
                    query_events.receive_raw(client_id, data)?;
                    let cache = client_events.lock().unwrap().get(&client_id).cloned();
                    if let Some(cache) = cache {
                        let _ = cache.poll();
                    }
                }
                ClientEvent::Data {
                    client_id,
                    command,
                    data,
                } if command == "installgpksresult" => {
                    if let Some(bridge) = &client_bridge {
                        bridge.packages_result(client_id, &data)?;
                    }
                }
                ClientEvent::Disconnected { client_id } => {
                    if let Some(bridge) = &client_bridge {
                        bridge.disconnected(client_id);
                    }
                    peers.lock().unwrap().remove(&client_id);
                    query_events.disconnect(client_id);
                    let cache = client_events.lock().unwrap().remove(&client_id);
                    if let Some(cache) = cache {
                        cache.close();
                    }
                    let removed = {
                        let mut routes = disconnect_routes.lock().unwrap();
                        let all = std::mem::take(&mut *routes);
                        let (mut keep, mut removed) = (vec![], vec![]);
                        for route in all {
                            if route.0 == client_id {
                                removed.push(route.1)
                            } else {
                                keep.push(route)
                            }
                        }
                        *routes = keep;
                        removed
                    };
                    for mut listener in removed {
                        listener.stop();
                    }
                    // Lock listeners before state to match redirect's lock order.
                    {
                        let routes = disconnect_routes.lock().unwrap();
                        let mut guard = interface_state.lock().unwrap();
                        guard.snapshot.listeners = routes.len();
                        guard.changed();
                    }
                }
                ClientEvent::Tick => {
                    if let Some(bridge) = &client_bridge {
                        bridge.poll_startup();
                    }
                    query_events.expire();
                    let caches: Vec<_> = client_events.lock().unwrap().values().cloned().collect();
                    for cache in caches {
                        let _ = cache.poll();
                    }
                }
                _ => {}
            }
            Ok(())
        });
        let server = if live {
            InterfaceServer::bind_game(
                profile.interface_listen,
                redirect,
                observer,
                (profile.major_patch_version, profile.minor_patch_version),
            )?
        } else {
            InterfaceServer::bind_observed(profile.interface_listen, redirect, observer)?
        };
        let address = server.address();
        *interface.lock().unwrap() = Some(server);
        if let Some(bridge) = &bridge {
            if let Err(error) = bridge.start() {
                let server = interface.lock().unwrap().take();
                if let Some(mut server) = server {
                    server.stop();
                }
                return Err(error);
            }
        }
        {
            let mut state = state.lock().unwrap();
            state.snapshot.interface_address = Some(address);
            state.snapshot.status = "Ready".into();
            message(
                &mut state,
                format!(
                    "[interface] Game-interface IPC listening on {address}; waiting for TERA{}",
                    if live {
                        " (launch the game after starting this engine)"
                    } else {
                        " (development loopback mode)"
                    }
                ),
            );
        }
        Ok(Self {
            logger,
            external,
            interface,
            listeners,
            bridge,
            state,
            snapshot_seq,
            has_console,
            camera,
            queries,
            clients,
            settings: settings_bank,
            profile_lock: Some(lock),
        })
    }

    /// `changed` rings whenever the state or the console has news, `page` when a chat
    /// command asks for a settings page. Both ring under locks, so they must not call back.
    pub fn on_news(&self, changed: crate::transport::Wake, page: crate::transport::Wake) {
        self.state.lock().unwrap().wake = Some(changed);
        self.settings.on_window_request(page);
    }
    #[cfg(test)]
    pub(crate) fn say(&self, text: &str) {
        message(&mut self.state.lock().unwrap(), text.into());
    }
    pub fn snapshot_generation(&self) -> (u64, u64, u64) {
        (
            self.snapshot_seq.load(Ordering::Acquire),
            self.bridge.as_ref().map_or(0, |bridge| bridge.generation()),
            self.external.as_ref().map_or(0, |hub| hub.generation()),
        )
    }
    pub fn has_console_logs(&self) -> bool {
        self.has_console.load(Ordering::Acquire)
    }
    pub fn snapshot(&self) -> Snapshot {
        let mut snapshot = self.state.lock().unwrap().snapshot.clone();
        if let Some(bridge) = &self.bridge {
            snapshot.errors.extend(bridge.errors());
            snapshot.messages.extend(bridge.diagnostics());
        }
        if let Some(hub) = &self.external {
            if let Some(address) = hub.http_address() {
                snapshot.messages.push(format!(
                    "[external-interface] JSON-RPC listening on {address}"
                ));
            }
            if let Some(address) = hub.data_address() {
                snapshot.messages.push(format!("[external-interface] Packet stream listening on {address}; {} peer(s) connected", hub.peer_count()));
            }
        }
        snapshot
    }
    pub fn take_console_logs(&self) -> Vec<crate::console::Line> {
        if !self.has_console.load(Ordering::Acquire) {
            return Vec::new();
        }
        let mut state = self.state.lock().unwrap();
        let lines = state.console.take();
        self.has_console.store(false, Ordering::Release);
        lines
    }

    pub fn control(&self, message: Value) -> Result<Value> {
        match message["command"].as_str() {
            Some("set") => self.camera.set(
                message["key"]
                    .as_str()
                    .context("Missing camera setting key")?,
                message["value"].clone(),
            ),
            Some("camera") => {
                let args = message["args"]
                    .as_array()
                    .context("Expected camera args array")?
                    .iter()
                    .map(|value| {
                        value
                            .as_str()
                            .map(str::to_owned)
                            .context("Expected string argument")
                    })
                    .collect::<Result<Vec<_>>>()?;
                self.camera.command(&args)
            }
            Some("status") => Ok(serde_json::to_value(self.snapshot())?),
            Some("logger") => self.logger.request(
                message["session"]
                    .as_u64()
                    .context("Expected logger session")?,
                message["action"]
                    .as_str()
                    .context("Expected logger action")?,
                message["args"].clone(),
            ),
            Some("settings") => Ok(json!({"camera": self.camera.snapshot().1})),
            _ => anyhow::bail!("Unknown native control command"),
        }
    }

    pub fn stop(&mut self) {
        if let Some(bridge) = self.bridge.take() {
            bridge.stop();
        }
        {
            let mut state = self.state.lock().unwrap();
            state.snapshot.status = "Stopping".into();
            state.changed();
        }
        // Never hold the endpoint mutex while waiting for interface callbacks.
        let endpoint = self.interface.lock().unwrap().take();
        if let Some(mut server) = endpoint {
            server.stop();
        }
        let listeners = std::mem::take(&mut *self.listeners.lock().unwrap());
        for (_, mut listener) in listeners {
            listener.stop();
        }
        self.logger.stop();
        if let Some(external) = self.external.take() {
            external.stop();
        }
        let mut state = self.state.lock().unwrap();
        state.snapshot.status = "Stopped".into();
        state.snapshot.interface_address = None;
        state.snapshot.listeners = 0;
        state.changed();
        self.profile_lock.take();
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        self.stop();
    }
}
