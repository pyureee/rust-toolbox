//! Development client-interface endpoint. It never scans or modifies a game.
use anyhow::{bail, ensure, Context, Result};
use serde_json::{json, value::RawValue, Value};
use std::{
    collections::HashMap,
    io::{Read, Write},
    net::{IpAddr, Shutdown, SocketAddr, TcpListener, TcpStream, ToSocketAddrs},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    thread::{self, JoinHandle},
    time::Duration,
};

const MAX_FRAME: usize = 1024 * 1024;
const MAX_CLIENTS: usize = 16;
const MAX_ROUTES: usize = 128;

/// Resolve an original server record using its negotiated client metadata.
/// Callbacks must return promptly and must not wait for client input or stop().
pub type Redirect = Arc<dyn Fn(&Value, &Value) -> Result<SocketAddr> + Send + Sync>;
#[derive(Debug)]
pub enum ClientEvent<'a> {
    Info {
        client_id: u64,
        metadata: Value,
        just_started: bool,
        peer: Peer,
    },
    Ready {
        client_id: u64,
        metadata: Value,
        peer: Peer,
    },
    Data {
        client_id: u64,
        command: String,
        data: Value,
    },
    QueryResult {
        client_id: u64,
        data: &'a RawValue,
    },
    Tick,
    Disconnected {
        client_id: u64,
    },
}
pub type Observer = Arc<dyn Fn(ClientEvent<'_>) -> Result<()> + Send + Sync>;
#[derive(Clone, Debug)]
pub struct Peer {
    writer: Arc<Mutex<TcpStream>>,
    ready: Arc<AtomicBool>,
    stopped: Arc<AtomicBool>,
}
impl Peer {
    pub fn send(&self, command: &str, data: Value) -> Result<()> {
        ensure!(
            self.ready.load(Ordering::Acquire) && !self.stopped.load(Ordering::Acquire),
            "Client interface is not ready"
        );
        send(
            &mut self.writer.lock().unwrap(),
            &json!({"command":command,"data":data}),
        )
    }
}
impl Peer {
    pub fn startup(&self, command: &str, data: Value) -> Result<()> {
        ensure!(
            matches!(command, "resume" | "installgpks") && !self.stopped.load(Ordering::Acquire),
            "Invalid startup control"
        );
        send(
            &mut self.writer.lock().unwrap(),
            &json!({"command":command,"data":data}),
        )
    }
}
struct Client {
    control: TcpStream,
    writer: Arc<Mutex<TcpStream>>,
    ready: Arc<AtomicBool>,
}
type Clients = Arc<Mutex<HashMap<u64, Client>>>;

pub struct InterfaceServer {
    address: SocketAddr,
    stopped: Arc<AtomicBool>,
    clients: Clients,
    accept: Option<JoinHandle<()>>,
    live: bool,
}

impl InterfaceServer {
    pub fn bind(address: SocketAddr, redirect: Redirect) -> Result<Self> {
        Self::bind_configured(address, redirect, Arc::new(|_| Ok(())), MAX_FRAME, None)
    }
    pub fn bind_observed(
        address: SocketAddr,
        redirect: Redirect,
        observer: Observer,
    ) -> Result<Self> {
        Self::bind_configured(address, redirect, observer, 64 * 1024 * 1024, None)
    }
    pub(crate) fn bind_game(
        address: SocketAddr,
        redirect: Redirect,
        observer: Observer,
        patch: (u32, u32),
    ) -> Result<Self> {
        Self::bind_configured(address, redirect, observer, 64 * 1024 * 1024, Some(patch))
    }
    fn bind_configured(
        address: SocketAddr,
        redirect: Redirect,
        observer: Observer,
        frame_limit: usize,
        live: Option<(u32, u32)>,
    ) -> Result<Self> {
        ensure!(
            address.ip().is_loopback(),
            "Native development interface requires loopback"
        );
        // A requested port belongs to this instance or startup fails. Never
        // silently select a port that an existing client helper would not use.
        let listener = TcpListener::bind(address).context("Binding native client interface")?;
        let address = listener.local_addr()?;
        let stopped = Arc::new(AtomicBool::new(false));
        let clients: Clients = Arc::new(Mutex::new(HashMap::new()));
        let stop = stopped.clone();
        let registry = clients.clone();
        let accept = thread::Builder::new()
            .name("native-interface-accept".into())
            .spawn(move || {
                let mut next_id = 1u64;
                let mut workers: Vec<JoinHandle<()>> = Vec::new();
                for incoming in listener.incoming() {
                    if stop.load(Ordering::Acquire) {
                        break;
                    }
                    let Ok(stream) = incoming else {
                        break;
                    };
                    let mut remaining = Vec::with_capacity(workers.len());
                    for worker in workers.drain(..) {
                        if worker.is_finished() {
                            let _ = worker.join();
                        } else {
                            remaining.push(worker);
                        }
                    }
                    workers = remaining;
                    let id = next_id;
                    next_id = next_id.wrapping_add(1);
                    let mut locked = registry.lock().unwrap();
                    if stop.load(Ordering::Acquire) {
                        break;
                    }
                    if locked.len() >= MAX_CLIENTS {
                        continue;
                    }
                    let Ok(control) = stream.try_clone() else {
                        continue;
                    };
                    let Ok(outbound) = stream.try_clone() else {
                        continue;
                    };
                    let _ = outbound.set_write_timeout(Some(Duration::from_millis(250)));
                    let writer = Arc::new(Mutex::new(outbound));
                    let ready = Arc::new(AtomicBool::new(false));
                    locked.insert(
                        id,
                        Client {
                            control,
                            writer: writer.clone(),
                            ready: ready.clone(),
                        },
                    );
                    drop(locked);
                    let registry = registry.clone();
                    let stop = stop.clone();
                    let redirect = redirect.clone();
                    let observer = observer.clone();
                    let worker_registry = registry.clone();
                    match thread::Builder::new()
                        .name("native-interface-client".into())
                        .spawn(move || {
                            let _registration = Registration {
                                id,
                                clients: worker_registry,
                                observer: observer.clone(),
                            };
                            let _ = serve(
                                id,
                                stream,
                                writer,
                                ready,
                                &stop,
                                &redirect,
                                &observer,
                                frame_limit,
                                live,
                            );
                        }) {
                        Ok(worker) => workers.push(worker),
                        Err(_) => {
                            registry.lock().unwrap().remove(&id);
                        }
                    }
                }
                for worker in workers {
                    let _ = worker.join();
                }
            })?;
        Ok(Self {
            address,
            stopped,
            clients,
            accept: Some(accept),
            live: live.is_some(),
        })
    }

    pub fn address(&self) -> SocketAddr {
        self.address
    }

    /// Send a serialized frame to each negotiated interface. No child process
    /// is involved. Each socket has a 250 ms write timeout; failed writes are
    /// returned to the caller rather than silently dropping camera commands.
    pub fn broadcast(&self, command: &str, data: Value) -> Result<usize> {
        ensure!(
            !self.stopped.load(Ordering::Acquire),
            "Native interface is stopped"
        );
        let writers: Vec<_> = self
            .clients
            .lock()
            .unwrap()
            .values()
            .filter(|client| client.ready.load(Ordering::Acquire))
            .map(|client| client.writer.clone())
            .collect();
        let frame = json!({"command":command,"data":data});
        let mut sent = 0;
        for writer in writers {
            send(&mut writer.lock().unwrap(), &frame)?;
            sent += 1;
        }
        Ok(sent)
    }

    /// Send to the interface that owns a network session. The ID comes from
    /// __nativeClientId in redirect metadata, never from a client's own input.
    pub fn send_to(&self, client_id: u64, command: &str, data: Value) -> Result<()> {
        ensure!(
            !self.stopped.load(Ordering::Acquire),
            "Native interface is stopped"
        );
        let writer = {
            let clients = self.clients.lock().unwrap();
            let client = clients
                .get(&client_id)
                .context("Client interface is disconnected")?;
            ensure!(
                client.ready.load(Ordering::Acquire),
                "Client interface is not ready"
            );
            client.writer.clone()
        };
        send(
            &mut writer.lock().unwrap(),
            &json!({"command":command,"data":data}),
        )?;
        Ok(())
    }

    pub fn stop(&mut self) {
        if self.stopped.swap(true, Ordering::AcqRel) {
            return;
        }
        for client in self.clients.lock().unwrap().values() {
            if self.live {
                let _ = send(
                    &mut client.writer.lock().unwrap(),
                    &json!({"command":"resume","data":{}}),
                );
            }
            let _ = client.control.shutdown(Shutdown::Both);
        }
        // Wake accept without a polling loop or a detached worker.
        let _ = TcpStream::connect_timeout(&self.address, Duration::from_millis(100));
        if let Some(accept) = self.accept.take() {
            let _ = accept.join();
        }
    }
}

impl Drop for InterfaceServer {
    fn drop(&mut self) {
        self.stop();
    }
}

struct Registration {
    id: u64,
    clients: Clients,
    observer: Observer,
}
impl Drop for Registration {
    fn drop(&mut self) {
        let client = self.clients.lock().unwrap().remove(&self.id);
        if let Some(client) = client {
            let _ = client.control.shutdown(Shutdown::Both);
        }
        let _ = (self.observer)(ClientEvent::Disconnected { client_id: self.id });
    }
}

#[derive(Default)]
struct Negotiation {
    client_id: u64,
    metadata: Option<Value>,
    ready: bool,
    routes: HashMap<String, (Value, SocketAddr)>,
    live: bool,
}

fn uint32(data: &Value, key: &str, positive: bool) -> Result<u32> {
    let value = data
        .get(key)
        .and_then(Value::as_u64)
        .and_then(|value| u32::try_from(value).ok())
        .with_context(|| format!("Expected {key} as uint32"))?;
    ensure!(!positive || value != 0, "Expected nonzero {key}");
    Ok(value)
}

impl Negotiation {
    fn handle(&mut self, message: Value, redirect: &Redirect) -> Result<Option<Value>> {
        let command = message
            .get("command")
            .and_then(Value::as_str)
            .context("Missing command")?;
        let data = message.get("data").cloned().unwrap_or_else(|| json!({}));
        ensure!(data.is_object(), "Expected command data as object");
        match command {
            "info" => {
                ensure!(self.metadata.is_none(), "info was already received");
                uint32(&data, "majorPatchVersion", true)?;
                let minor = if data.get("minorPatchVersion").is_some() {
                    uint32(&data, "minorPatchVersion", false)?
                } else {
                    0
                };
                ensure!(
                    data.get("error")
                        .and_then(Value::as_str)
                        .is_none_or(str::is_empty),
                    "Client reported an initialization error"
                );
                let language = data
                    .get("language")
                    .and_then(Value::as_str)
                    .context("Missing client language")?
                    .to_ascii_lowercase();
                let publisher = match language.as_str() {
                    "usa" => "eme",
                    "eur" | "fra" | "ger" | "rus" => "gf",
                    "kor" => "bh",
                    "jpn" => "pm",
                    "tw" => "m5",
                    _ => bail!("Unsupported client language"),
                };
                let mut metadata = data;
                let fields = metadata.as_object_mut().unwrap();
                fields.remove("just_started");
                fields.insert("minorPatchVersion".into(), json!(minor));
                fields.insert("language".into(), json!(language));
                fields.insert("publisher".into(), json!(publisher));
                fields.insert("platform".into(), json!("pc"));
                fields.insert("environment".into(), json!("live"));
                fields.insert("__nativeClientId".into(), json!(self.client_id));
                self.metadata = Some(metadata);
                Ok(None)
            }
            "ready" => {
                ensure!(!self.ready, "ready was already received");
                let metadata = self.metadata.as_mut().context("info must precede ready")?;
                uint32(&data, "protocolVersion", true)?;
                if let Some(protocol) = data.get("protocol") {
                    let map = protocol
                        .as_object()
                        .context("Expected protocol map as object")?;
                    ensure!(
                        map.values().all(|value| value
                            .as_u64()
                            .is_some_and(|value| value <= u16::MAX.into())),
                        "Invalid protocol opcode"
                    );
                }
                if let Some(sysmsg) = data.get("sysmsg") {
                    ensure!(sysmsg.is_object(), "Expected sysmsg map as object");
                }
                for key in ["protocolVersion", "protocol", "sysmsgVersion", "sysmsg"] {
                    if let Some(value) = data.get(key) {
                        metadata[key] = value.clone();
                    }
                }
                if metadata.get("protocol").is_none() {
                    metadata["protocol"] = json!({});
                }
                self.ready = true;
                Ok(None)
            }
            "get_sls" => {
                ensure!(self.ready, "ready must precede get_sls");
                let servers = data
                    .get("servers")
                    .and_then(Value::as_array)
                    .context("Expected servers array")?;
                ensure!(
                    servers.len() <= MAX_ROUTES,
                    "Too many servers in one request"
                );
                let mut result = data.clone();
                let mut proxies = Vec::new();
                let mut originals = Vec::new();
                for server in servers {
                    let mut patched = server.clone();
                    ensure!(server.is_object(), "Expected server record as object");
                    let id = server.get("id").context("Missing server ID")?;
                    ensure!(id.is_string() || id.is_u64(), "Invalid server ID");
                    let host = server
                        .get("address")
                        .or_else(|| server.get("ip"))
                        .and_then(Value::as_str)
                        .context("Missing server address")?;
                    let port = server
                        .get("port")
                        .and_then(Value::as_u64)
                        .and_then(|port| u16::try_from(port).ok())
                        .filter(|port| *port != 0)
                        .context("Invalid server port")?;
                    let ip: IpAddr = match host.parse() {
                        Ok(ip) => ip,
                        Err(error) => {
                            ensure!(
                                self.live,
                                "Development server address must be a literal loopback IP: {error}"
                            );
                            (host, port)
                                .to_socket_addrs()?
                                .find(|address| address.is_ipv4())
                                .context("Game server has no IPv4 address")?
                                .ip()
                        }
                    };
                    ensure!(
                        self.live || ip.is_loopback(),
                        "Native development routes require loopback upstreams"
                    );
                    ensure!(
                        !ip.is_unspecified() && !ip.is_multicast(),
                        "Invalid game server address"
                    );
                    let endpoint = SocketAddr::new(ip, port);
                    // Repeated originals use the same listener. A list that is
                    // already patched is returned without routing it again.
                    let already_proxied = self
                        .routes
                        .values()
                        .any(|(route_id, destination)| route_id == id && destination == &endpoint);
                    if already_proxied {
                        proxies.push(patched);
                        continue;
                    }
                    let destination = {
                        let key = format!("{id}\0{endpoint}");
                        if let Some((_, destination)) = self.routes.get(&key) {
                            *destination
                        } else {
                            ensure!(
                                self.routes.len() < MAX_ROUTES,
                                "Too many routes for one client"
                            );
                            let destination = redirect(server, self.metadata.as_ref().unwrap())?;
                            ensure!(
                                destination.ip().is_loopback() && destination.port() != 0,
                                "Redirect must be a bound loopback endpoint"
                            );
                            self.routes.insert(key, (id.clone(), destination));
                            destination
                        }
                    };
                    patched["ip"] = json!(destination.ip().to_string());
                    patched["port"] = json!(destination.port());
                    patched.as_object_mut().unwrap().remove("address");
                    if self.live {
                        // Match normal Toolbox: a tagged proxy entry followed
                        // by the original direct server, preserving all fields.
                        // Reprocessing an already-expanded list must not add a
                        // second proxy record or recursively proxy that socket.
                        let proxy_present = servers.iter().any(|other| {
                            other.get("id") == Some(id)
                                && other
                                    .get("ip")
                                    .and_then(Value::as_str)
                                    .and_then(|ip| ip.parse::<IpAddr>().ok())
                                    == Some(destination.ip())
                                && other.get("port").and_then(Value::as_u64)
                                    == Some(destination.port().into())
                                && other.get("address").is_none()
                        });
                        if !proxy_present {
                            if let Some(title) = patched["title"].as_str() {
                                if !title.ends_with(" (Toolbox)") {
                                    patched["title"] = json!(format!("{title} (Toolbox)"));
                                }
                            }
                            proxies.push(patched);
                        }
                        originals.push(server.clone());
                    } else {
                        proxies.push(patched);
                    }
                }
                proxies.extend(originals);
                result["servers"] = json!(proxies);
                Ok(Some(json!({"command":"sls", "data":result})))
            }
            _ => Ok(Some(
                json!({"command":"error", "data":{"message":"Unsupported native development command", "command":command}}),
            )),
        }
    }
}

fn send(stream: &mut TcpStream, value: &Value) -> Result<()> {
    let bytes = serde_json::to_vec(value)?;
    ensure!(
        bytes.len() <= MAX_FRAME,
        "Interface response exceeds frame limit"
    );
    stream.write_all(&bytes)?;
    stream.write_all(&[0])?;
    Ok(())
}

fn serve(
    client_id: u64,
    mut stream: TcpStream,
    writer: Arc<Mutex<TcpStream>>,
    ready: Arc<AtomicBool>,
    stopped: &Arc<AtomicBool>,
    redirect: &Redirect,
    observer: &Observer,
    frame_limit: usize,
    live: Option<(u32, u32)>,
) -> Result<()> {
    stream.set_nodelay(true)?;
    // On Windows, shutdown through a cloned handle does not reliably wake a
    // pending synchronous read. Keep an independent bound on worker exit so
    // stop never depends on the peer closing or a long TCP timeout expiring.
    stream.set_read_timeout(Some(Duration::from_millis(100)))?;
    let mut negotiation = Negotiation {
        client_id,
        live: live.is_some(),
        ..Negotiation::default()
    };
    let mut pending = Vec::new();
    #[cfg(feature = "memory-profile")]
    let memory_buffer = crate::memory_profile::BufferMetrics::new(client_id);
    let mut bytes = Box::new([0u8; 65536]);
    while !stopped.load(Ordering::Acquire) {
        let size = match stream.read(bytes.as_mut_slice()) {
            Ok(size) => size,
            Err(error)
                if matches!(
                    error.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ) =>
            {
                observer(ClientEvent::Tick)?;
                continue;
            }
            Err(_) if stopped.load(Ordering::Acquire) => break,
            Err(error) => return Err(error.into()),
        };
        if size == 0 {
            break;
        }
        let mut rest = &bytes[..size];
        while let Some(zero_pos) = rest.iter().position(|&b| b == 0) {
            if pending.len() + zero_pos > frame_limit {
                let _ = send(
                    &mut writer.lock().unwrap(),
                    &json!({"command":"error","data":{"message":"Interface frame exceeds limit"}}),
                );
                bail!("Interface frame exceeds limit");
            }
            if zero_pos > 0 {
                pending.extend_from_slice(&rest[..zero_pos]);
            }
            rest = &rest[zero_pos + 1..];
            if pending.is_empty() {
                continue;
            }
            #[cfg(feature = "memory-profile")]
            memory_buffer.observe(&pending);
            let result = (|| {
                if live.is_some() && negotiation.ready {
                    if let Some(data) = raw_query_result(&pending) {
                        observer(ClientEvent::QueryResult { client_id, data })?;
                        return Ok(None);
                    }
                }
                serde_json::from_slice(&pending)
                .context("Malformed interface JSON")
                .and_then(|mut message: Value| {
                    let command = message["command"].as_str().unwrap_or("").to_owned();
                    let just_started = command == "info" && message["data"]["just_started"] == true;
                    if command == "info" {
                        if let Some((major, minor)) = live {
                            if message["data"]["error"].as_str().is_some_and(|error| {
                                error.to_ascii_lowercase().contains("patch version")
                            }) {
                                message["data"]["majorPatchVersion"] = json!(major);
                                message["data"]["minorPatchVersion"] = json!(minor);
                                message["data"]
                                    .as_object_mut()
                                    .context("Invalid client info")?
                                    .remove("error");
                            }
                        }
                    }
                    if matches!(command.as_str(), "dcresult" | "hasfocus")
                        || live.is_some() && command == "installgpksresult"
                    {
                        ensure!(
                            negotiation.ready
                                || command == "installgpksresult" && negotiation.metadata.is_some(),
                            "ready must precede client results"
                        );
                        let data = message["data"].take();
                        observer(ClientEvent::Data {
                            client_id,
                            command,
                            data,
                        })?;
                        return Ok(None);
                    }
                    let was_ready = negotiation.ready;
                    let handled = negotiation.handle(message, redirect);
                    if handled.is_err() && live.is_some() && just_started {
                        let _ = send(
                            &mut writer.lock().unwrap(),
                            &json!({"command":"resume","data":{}}),
                        );
                    }
                    let reply = handled?;
                    ready.store(negotiation.ready, Ordering::Release);
                    if command == "info" && live.is_some() {
                        let outcome = observer(ClientEvent::Info {
                            client_id,
                            metadata: negotiation.metadata.clone().unwrap(),
                            just_started,
                            peer: Peer {
                                writer: writer.clone(),
                                ready: ready.clone(),
                                stopped: stopped.clone(),
                            },
                        });
                        if outcome.is_err() && just_started {
                            let _ = send(
                                &mut writer.lock().unwrap(),
                                &json!({"command":"resume","data":{}}),
                            );
                        }
                        outcome?;
                    }
                    if !was_ready && negotiation.ready {
                        observer(ClientEvent::Ready {
                            client_id,
                            metadata: negotiation.metadata.clone().unwrap(),
                            peer: Peer {
                                writer: writer.clone(),
                                ready: ready.clone(),
                                stopped: stopped.clone(),
                            },
                        })?;
                    }
                    Ok(reply)
                })
            })();
            ready.store(negotiation.ready, Ordering::Release);
            recycle_frame_buffer(&mut pending);
            #[cfg(feature = "memory-profile")]
            memory_buffer.observe(&pending);
            match result {
                Ok(Some(reply)) => send(&mut writer.lock().unwrap(), &reply)?,
                Ok(None) => {}
                Err(error) => {
                    let _ = send(
                        &mut writer.lock().unwrap(),
                        &json!({"command":"error","data":{"message":error.to_string()}}),
                    );
                    return Err(error);
                }
            }
        }
        if !rest.is_empty() {
            if pending.len() + rest.len() > frame_limit {
                let _ = send(
                    &mut writer.lock().unwrap(),
                    &json!({"command":"error","data":{"message":"Interface frame exceeds limit"}}),
                );
                bail!("Interface frame exceeds limit");
            }
            pending.extend_from_slice(rest);
        }
    }
    Ok(())
}

fn raw_query_result(frame: &[u8]) -> Option<&RawValue> {
    #[derive(serde::Deserialize)]
    struct Envelope<'a> {
        #[serde(borrow)]
        command: std::borrow::Cow<'a, str>,
        #[serde(borrow)]
        data: &'a RawValue,
    }
    let message: Envelope<'_> = serde_json::from_slice(frame).ok()?;
    (message.command == "dcresult").then_some(message.data)
}

/// Large datacenter replies must not keep their peak receive allocation for
/// the entire game session. Ordinary control frames retain a warm buffer.
fn recycle_frame_buffer(pending: &mut Vec<u8>) {
    if pending.capacity() > 256 * 1024 {
        *pending = Vec::with_capacity(16 * 1024);
    } else {
        pending.clear();
    }
}

#[cfg(test)]
mod frame_memory_tests {
    use super::recycle_frame_buffer;
    #[test]
    fn completed_large_frames_release_capacity_and_small_frames_reuse_storage() {
        let mut small = Vec::with_capacity(4096);
        small.extend_from_slice(b"small control frame");
        let original = small.as_ptr();
        recycle_frame_buffer(&mut small);
        assert!(small.is_empty());
        assert_eq!(small.capacity(), 4096);
        assert_eq!(small.as_ptr(), original);
        let mut large = vec![1; 1024 * 1024];
        recycle_frame_buffer(&mut large);
        assert!(large.is_empty());
        assert!(large.capacity() <= 16 * 1024);
        // The cap is only retained idle storage, never a limit on a later frame.
        large.extend(std::iter::repeat_n(7, 512 * 1024));
        assert_eq!(large.len(), 512 * 1024);
        assert!(large.iter().all(|byte| *byte == 7));
        recycle_frame_buffer(&mut large);
        assert!(large.capacity() <= 16 * 1024);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;
    use std::time::Instant;
    #[test]
    fn live_startup_resumes_before_ready_applies_selected_patch_fallback_and_routes_literal_game_servers(
    ) {
        let events = Arc::new(Mutex::new(vec![]));
        let seen = events.clone();
        let mut server = InterfaceServer::bind_game(
            "127.0.0.1:0".parse().unwrap(),
            Arc::new(|server, _| {
                assert_eq!(server["ip"], "203.0.113.1");
                Ok("127.0.0.1:32100".parse().unwrap())
            }),
            Arc::new(move |event| {
                match event {
                    ClientEvent::Info {
                        metadata,
                        peer,
                        just_started,
                        ..
                    } => {
                        assert!(just_started);
                        assert_eq!(metadata["majorPatchVersion"], 100);
                        assert_eq!(metadata["minorPatchVersion"], 2);
                        assert!(peer.startup("dcquery", json!({})).is_err());
                        peer.startup("resume", json!({}))?;
                        seen.lock().unwrap().push("info");
                    }
                    ClientEvent::Ready { .. } => seen.lock().unwrap().push("ready"),
                    _ => {}
                }
                Ok(())
            }),
            (100, 2),
        )
        .unwrap();
        let mut client = connect(&server);
        client.write_all(&frame("info",json!({"pid":42,"arch":"x64","language":"USA","majorPatchVersion":0,"minorPatchVersion":0,"error":"Unable to detect patch version","just_started":true}))).unwrap();
        assert_eq!(read(&mut client), json!({"command":"resume","data":{}}));
        client
            .write_all(&frame("ready", json!({"protocolVersion":376012})))
            .unwrap();
        client
            .write_all(&frame(
                "get_sls",
                json!({"servers":[{"id":1,"ip":"203.0.113.1","port":10001}]}),
            ))
            .unwrap();
        let response = read(&mut client);
        assert_eq!(response["command"], "sls");
        assert_eq!(response["data"]["servers"][0]["ip"], "127.0.0.1");
        assert_eq!(response["data"]["servers"][0]["port"], 32100);
        assert_eq!(*events.lock().unwrap(), ["info", "ready"]);
        server.stop();
    }
    #[test]
    fn live_server_list_preserves_direct_entry_and_tags_proxy_without_duplicates() {
        let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let count = calls.clone();
        let original = json!({"id":500,"category":"PVP","name":"Asura (ExitLag)","title":"Asura (ExitLag) (4)","address":"1.2.3.5","ip":"1.2.3.5","port":7701,"population":"Low"});
        let expected = original.clone();
        let mut server = InterfaceServer::bind_game(
            "127.0.0.1:0".parse().unwrap(),
            Arc::new(move |server, _| {
                assert_eq!(server, &expected);
                count.fetch_add(1, Ordering::Relaxed);
                Ok("127.0.0.20:32001".parse().unwrap())
            }),
            Arc::new(|_| Ok(())),
            (100, 2),
        )
        .unwrap();
        let mut client = connect(&server);
        client
            .write_all(&frame(
                "info",
                json!({"language":"USA","majorPatchVersion":100,"minorPatchVersion":2}),
            ))
            .unwrap();
        client
            .write_all(&frame("ready", json!({"protocolVersion":376012})))
            .unwrap();
        let request = json!({"default_server_id":500,"extra":true,"servers":[original.clone()]});
        client
            .write_all(&frame("get_sls", request.clone()))
            .unwrap();
        let response = read(&mut client);
        let servers = response["data"]["servers"].as_array().unwrap();
        assert_eq!(servers.len(), 2);
        assert_eq!(servers[0]["title"], "Asura (ExitLag) (4) (Toolbox)");
        assert_eq!(servers[0]["ip"], "127.0.0.20");
        assert_eq!(servers[0]["port"], 32001);
        assert!(servers[0].get("address").is_none());
        assert_eq!(servers[1], original);
        assert_eq!(response["data"]["default_server_id"], 500);
        for input in [request, response["data"].clone()] {
            client.write_all(&frame("get_sls", input)).unwrap();
            assert_eq!(read(&mut client), response);
        }
        assert_eq!(calls.load(Ordering::Relaxed), 1);
        server.stop();
    }
    #[test]
    fn live_initialization_error_releases_a_suspended_client_before_closing_its_socket() {
        let mut server = InterfaceServer::bind_game(
            "127.0.0.1:0".parse().unwrap(),
            Arc::new(|_, _| panic!("No routes on startup failure")),
            Arc::new(|_| Ok(())),
            (100, 2),
        )
        .unwrap();
        let mut client = connect(&server);
        client.write_all(&frame("info",json!({"pid":42,"arch":"x64","language":"USA","majorPatchVersion":0,"error":"Unsupported initialization","just_started":true}))).unwrap();
        assert_eq!(read(&mut client)["command"], "resume");
        assert_eq!(read(&mut client)["command"], "error");
        server.stop();
    }

    fn frame(command: &str, data: Value) -> Vec<u8> {
        let mut frame = serde_json::to_vec(&json!({"command":command,"data":data})).unwrap();
        frame.push(0);
        frame
    }
    fn read(stream: &mut TcpStream) -> Value {
        let mut bytes = Vec::new();
        loop {
            let mut byte = [0];
            stream.read_exact(&mut byte).unwrap();
            if byte[0] == 0 {
                break;
            }
            bytes.push(byte[0]);
        }
        serde_json::from_slice(&bytes).unwrap()
    }
    fn connect(server: &InterfaceServer) -> TcpStream {
        let stream = TcpStream::connect(server.address()).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(3)))
            .unwrap();
        stream
            .set_write_timeout(Some(Duration::from_secs(3)))
            .unwrap();
        stream
    }
    fn negotiate(stream: &mut TcpStream) {
        stream.write_all(&frame("info",json!({"majorPatchVersion":100,"minorPatchVersion":2,"language":"USA","just_started":false}))).unwrap();
        stream
            .write_all(&frame(
                "ready",
                json!({"protocolVersion":1,"protocol":{"S_PING":1},"sysmsg":{"SMT_TEST":2}}),
            ))
            .unwrap();
    }

    #[test]
    fn fragmented_and_coalesced_frames_preserve_fields_and_reuse_routes() {
        let calls = Arc::new(AtomicUsize::new(0));
        let count = calls.clone();
        let mut server = InterfaceServer::bind(
            "127.0.0.1:0".parse().unwrap(),
            Arc::new(move |record, metadata| {
                assert_eq!(record["id"], 5);
                assert_eq!(metadata["language"], "usa");
                assert_eq!(metadata["publisher"], "eme");
                assert_eq!(metadata["protocolVersion"], 1);
                assert_eq!(metadata["protocol"]["S_PING"], 1);
                assert!(metadata.get("just_started").is_none());
                count.fetch_add(1, Ordering::Relaxed);
                Ok("127.0.0.1:34567".parse().unwrap())
            }),
        )
        .unwrap();
        let mut stream = connect(&server);
        let info = frame(
            "info",
            json!({"majorPatchVersion":100,"language":"USA","just_started":false}),
        );
        stream.write_all(&info[..7]).unwrap();
        let mut rest = info[7..].to_vec();
        rest.extend(frame(
            "ready",
            json!({"protocolVersion":1,"protocol":{"S_PING":1}}),
        ));
        let request = json!({"default_server_id":5,"extra":true,"servers":[{"id":5,"address":"127.0.0.1","ip":"127.0.0.1","port":23456,"title":"Keep me","extra":{"a":1}}]});
        rest.extend(frame("get_sls", request.clone()));
        stream.write_all(&rest).unwrap();
        let reply = read(&mut stream);
        assert_eq!(reply["command"], "sls");
        assert_eq!(reply["data"]["default_server_id"], 5);
        assert_eq!(reply["data"]["servers"][0]["title"], "Keep me");
        assert_eq!(reply["data"]["servers"][0]["extra"]["a"], 1);
        assert_eq!(reply["data"]["servers"][0]["port"], 34567);
        assert!(reply["data"]["servers"][0].get("address").is_none());
        stream.write_all(&frame("get_sls", request)).unwrap();
        assert_eq!(read(&mut stream), reply);
        stream
            .write_all(&frame("get_sls", reply["data"].clone()))
            .unwrap();
        assert_eq!(read(&mut stream), reply);
        assert_eq!(calls.load(Ordering::Relaxed), 1);
        let address = server.address();
        let started = Instant::now();
        server.stop();
        assert!(started.elapsed() < Duration::from_secs(2));
        assert!(TcpStream::connect(address).is_err());
        assert!(server.clients.lock().unwrap().is_empty());
        TcpListener::bind(address).unwrap();
        server.stop();
    }

    #[test]
    fn invalid_sequence_and_non_loopback_routes_fail_explicitly() {
        let mut server = InterfaceServer::bind(
            "127.0.0.1:0".parse().unwrap(),
            Arc::new(|_, _| panic!("must not redirect")),
        )
        .unwrap();
        let mut stream = connect(&server);
        stream
            .write_all(&frame("ready", json!({"protocolVersion":1})))
            .unwrap();
        assert_eq!(read(&mut stream)["command"], "error");
        let mut byte = [0];
        assert_eq!(stream.read(&mut byte).unwrap(), 0);
        let mut stream = connect(&server);
        negotiate(&mut stream);
        stream
            .write_all(&frame(
                "get_sls",
                json!({"servers":[{"id":1,"ip":"8.8.8.8","port":80}]}),
            ))
            .unwrap();
        assert_eq!(read(&mut stream)["command"], "error");
        server.stop();
    }

    #[test]
    fn unsupported_commands_frame_limits_exact_port_and_idle_shutdown() {
        let mut server = InterfaceServer::bind(
            "127.0.0.1:0".parse().unwrap(),
            Arc::new(|_, _| Ok("127.0.0.1:12345".parse().unwrap())),
        )
        .unwrap();
        assert!(InterfaceServer::bind(server.address(), Arc::new(|_, _| unreachable!())).is_err());
        assert!(InterfaceServer::bind(
            "0.0.0.0:0".parse().unwrap(),
            Arc::new(|_, _| unreachable!())
        )
        .is_err());
        let mut stream = connect(&server);
        negotiate(&mut stream);
        stream.write_all(&frame("unsupported", json!({}))).unwrap();
        assert_eq!(read(&mut stream)["command"], "error");
        stream
            .write_all(&frame("get_sls", json!({"servers":[]})))
            .unwrap();
        assert_eq!(read(&mut stream)["command"], "sls");
        drop(stream);
        let mut oversized = connect(&server);
        oversized.write_all(&vec![b'x'; MAX_FRAME + 1]).unwrap();
        assert_eq!(read(&mut oversized)["command"], "error");
        let _idle = connect(&server);
        let started = Instant::now();
        server.stop();
        assert!(started.elapsed() < Duration::from_secs(2));
        assert!(server.clients.lock().unwrap().is_empty());
    }

    #[test]
    fn broadcast_targets_ready_clients_with_complete_frames() {
        let mut server = InterfaceServer::bind(
            "127.0.0.1:0".parse().unwrap(),
            Arc::new(|_, _| unreachable!()),
        )
        .unwrap();
        let _not_ready = connect(&server);
        assert_eq!(
            server
                .broadcast("camerashake", json!({"enabled":false}))
                .unwrap(),
            0
        );
        let mut ready = connect(&server);
        negotiate(&mut ready);
        // A response after ready synchronizes the worker before broadcasting.
        ready
            .write_all(&frame("get_sls", json!({"servers":[]})))
            .unwrap();
        assert_eq!(read(&mut ready)["command"], "sls");
        assert_eq!(
            server
                .broadcast("camerashake", json!({"enabled":false,"power":1,"speed":1}))
                .unwrap(),
            1
        );
        assert_eq!(
            read(&mut ready),
            json!({"command":"camerashake","data":{"enabled":false,"power":1,"speed":1}})
        );
        server.stop();
        assert!(server.broadcast("camerashake", json!({})).is_err());
    }

    #[test]
    fn targeted_send_uses_server_assigned_owner_without_affecting_other_clients() {
        let ids = Arc::new(Mutex::new(Vec::new()));
        let received = ids.clone();
        let mut server = InterfaceServer::bind(
            "127.0.0.1:0".parse().unwrap(),
            Arc::new(move |_, metadata| {
                received
                    .lock()
                    .unwrap()
                    .push(metadata["__nativeClientId"].as_u64().unwrap());
                Ok("127.0.0.1:12345".parse().unwrap())
            }),
        )
        .unwrap();
        let request = json!({"servers":[{"id":1,"ip":"127.0.0.1","port":23456}]});
        let mut first = connect(&server);
        first
            .write_all(&frame(
                "info",
                json!({"majorPatchVersion":100,"language":"USA","__nativeClientId":999}),
            ))
            .unwrap();
        first
            .write_all(&frame("ready", json!({"protocolVersion":1})))
            .unwrap();
        first.write_all(&frame("get_sls", request.clone())).unwrap();
        assert_eq!(read(&mut first)["command"], "sls");
        let mut second = connect(&server);
        negotiate(&mut second);
        second.write_all(&frame("get_sls", request)).unwrap();
        assert_eq!(read(&mut second)["command"], "sls");
        let ids = ids.lock().unwrap().clone();
        assert_eq!(ids.len(), 2);
        assert_ne!(ids[0], 999);
        assert_ne!(ids[0], ids[1]);
        server
            .send_to(ids[1], "camerashake", json!({"enabled":false}))
            .unwrap();
        assert_eq!(
            read(&mut second),
            json!({"command":"camerashake","data":{"enabled":false}})
        );
        first
            .set_read_timeout(Some(Duration::from_millis(100)))
            .unwrap();
        let mut byte = [0];
        let error = first.read(&mut byte).unwrap_err();
        assert!(matches!(
            error.kind(),
            std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
        ));
        assert!(server.send_to(999, "camerashake", json!({})).is_err());
        let started = Instant::now();
        server.stop();
        assert!(started.elapsed() < Duration::from_secs(2));
        assert!(server.clients.lock().unwrap().is_empty());
    }
}
