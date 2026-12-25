//! Native External Interface: global JSON-RPC and raw packet stream.
//! Callers mutate dispatch only through the owning network-session mailbox.
use crate::{
    chat::Chat,
    ports::{Port, Services},
    runtime::{Owner, Runtime},
    transport::WakeSlot,
};
use anyhow::{ensure, Context, Result};
use crossbeam_channel::{bounded, Sender};
use indexmap::IndexMap;
use serde_json::{json, Value};
use std::{
    collections::{HashMap, VecDeque},
    io::{BufRead, BufReader, Read, Write},
    net::{Shutdown, SocketAddr, TcpListener, TcpStream},
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Arc, Mutex,
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};
use toolbox_core::{Dispatch, HookOptions, RawHookOutcome};
type Answer = std::result::Result<Option<Value>, String>;
struct Task {
    method: String,
    params: Value,
    reply: Sender<Answer>,
    live: Arc<AtomicBool>,
}
#[derive(Clone)]
pub struct Connection {
    pub hub: Arc<Hub>,
    pub language: String,
    pub server: Value,
}
pub struct Info {
    pub language: String,
    pub server: Value,
    pub protocol: u32,
    pub major: u32,
    pub minor: u32,
}
struct Endpoint {
    info: Info,
    active: AtomicBool,
    pending: Mutex<VecDeque<Task>>,
    /// Whether `pending` may have something. Asked around every packet, so without the lock.
    waiting: AtomicBool,
    wake: WakeSlot,
}
impl Endpoint {
    fn submit(&self, method: &str, params: Value) -> Answer {
        let (tx, rx) = bounded(1);
        let live = Arc::new(AtomicBool::new(true));
        {
            let mut pending = self.pending.lock().unwrap();
            if !self.active.load(Ordering::Acquire) {
                return Err("Error: Network session is closed".into());
            }
            if pending.len() >= 256 {
                return Err("Error: Native RPC queue is full".into());
            }
            pending.push_back(Task {
                method: method.into(),
                params,
                reply: tx,
                live: live.clone(),
            });
            self.waiting.store(true, Ordering::Release);
        }
        if let Some(wake) = self.wake.lock().unwrap().clone() {
            wake();
        }
        rx.recv_timeout(Duration::from_secs(2)).unwrap_or_else(|_| {
            live.store(false, Ordering::Release);
            Err("Error: Native RPC request timed out".into())
        })
    }
    fn close(&self) {
        self.active.store(false, Ordering::Release);
        for task in self.pending.lock().unwrap().drain(..) {
            let _ = task
                .reply
                .try_send(Err("Error: Network session is closed".into()));
        }
    }
}
struct Data {
    caching: bool,
    cache: Vec<Vec<u8>>,
    bytes: usize,
    peers: HashMap<u64, Sender<Vec<u8>>>,
}
struct Shared {
    sessions: Mutex<IndexMap<u64, Arc<Endpoint>>>,
    next: AtomicU64,
    generation: AtomicU64,
    data: Mutex<Data>,
}
impl Shared {
    fn active(&self) -> Option<Arc<Endpoint>> {
        self.sessions
            .lock()
            .unwrap()
            .values()
            .find(|endpoint| endpoint.active.load(Ordering::Acquire))
            .cloned()
    }
    fn rpc(&self, request: &Value) -> Value {
        let method = request["method"].as_str().unwrap_or("");
        let endpoint = self.active();
        let result: Answer = (|| {
            Ok(match method{
        "getToolboxPID"=>Some(json!(std::process::id())),"getLanguage"=>Some(json!(if let Some(endpoint)=&endpoint{region(&endpoint.info.language)?}else{""})),"getServerInfo"=>Some(endpoint.as_ref().map(|endpoint|endpoint.info.server.clone()).unwrap_or(Value::Null)),"getServerId"|"getServer"=>Some(endpoint.as_ref().map(|endpoint|endpoint.info.server["id"].clone()).unwrap_or(json!(0))),
        "getProtocolVersion"=>Some(json!(endpoint.as_ref().ok_or_else(||"TypeError: Cannot read properties of undefined (reading 'protocolVersion')".to_owned())?.info.protocol)),"getReleaseVersion"=>{let endpoint=endpoint.as_ref().ok_or_else(||"TypeError: Cannot read properties of undefined (reading 'majorPatchVersion')".to_owned())?;Some(json!(endpoint.info.major*100+endpoint.info.minor))},
        "dumpMapSync"|"addHooks"|"removeHooks"|"addDefinition"|"addOpcode"=>return endpoint.as_ref().ok_or_else(||"Error: No active network connection".to_owned())?.submit(method,request["params"].clone()),
        _=>return Err("TypeError: this[request.method] is not a function".into())})
        })();
        let mut response = json!({"jsonrpc":"2.0"});
        if let Some(id) = request.get("id") {
            response["id"] = id.clone();
        }
        match result {
            Ok(Some(value)) => response["result"] = value,
            Ok(None) => {}
            Err(error) => response["error"] = json!({"code":-1,"message":error}),
        }
        response
    }
    fn broadcast(&self, bytes: &[u8]) -> Result<()> {
        let mut data = self.data.lock().unwrap();
        if data.caching {
            ensure!(
                data.bytes + bytes.len() <= 4 * 1024 * 1024,
                "External Interface login cache exceeds 4 MiB"
            );
            data.bytes += bytes.len();
            data.cache.push(bytes.to_vec());
        }
        let before = data.peers.len();
        data.peers
            .retain(|_, peer| peer.try_send(bytes.to_vec()).is_ok());
        if data.peers.len() != before {
            self.generation.fetch_add(1, Ordering::Release);
        }
        Ok(())
    }
    fn selected(&self) {
        let mut data = self.data.lock().unwrap();
        data.caching = false;
        data.cache.clear();
        data.bytes = 0;
    }
}
pub fn region(language: &str) -> std::result::Result<&'static str, String> {
    match language.to_uppercase().as_str() {
        "EUR" | "FRA" | "GER" => Ok("EU"),
        "RUS" => Ok("RU"),
        "KOR" => Ok("KR"),
        "JPN" => Ok("JP"),
        "TW" => Ok("TW"),
        _ => Err(format!("Error: Invalid language \"{language}\"!")),
    }
}
type Handler = Arc<dyn Fn(u64, TcpStream, Arc<AtomicBool>) -> Result<()> + Send + Sync>;
struct Host {
    address: SocketAddr,
    stopped: Arc<AtomicBool>,
    sockets: Arc<Mutex<HashMap<u64, TcpStream>>>,
    worker: Option<JoinHandle<()>>,
}
impl Host {
    fn bind(address: SocketAddr, handler: Handler) -> Result<Self> {
        ensure!(
            address.ip().is_loopback(),
            "External Interface must use loopback"
        );
        let listener = TcpListener::bind(address).context("Binding External Interface")?;
        let address = listener.local_addr()?;
        let stopped = Arc::new(AtomicBool::new(false));
        let sockets: Arc<Mutex<HashMap<u64, TcpStream>>> = Arc::new(Mutex::new(HashMap::new()));
        let owned = sockets.clone();
        let stop = stopped.clone();
        let worker = thread::Builder::new()
            .name("external-interface-listener".into())
            .spawn(move || {
                let mut next = 0;
                let mut workers: Vec<JoinHandle<()>> = vec![];
                for incoming in listener.incoming() {
                    if stop.load(Ordering::Acquire) {
                        break;
                    }
                    let Ok(stream) = incoming else {
                        break;
                    };
                    let mut at = 0;
                    while at < workers.len() {
                        if workers[at].is_finished() {
                            let _ = workers.swap_remove(at).join();
                        } else {
                            at += 1;
                        }
                    }
                    if owned.lock().unwrap().len() >= 32 {
                        let _ = stream.shutdown(Shutdown::Both);
                        continue;
                    }
                    let Ok(control) = stream.try_clone() else {
                        continue;
                    };
                    next += 1;
                    let id = next;
                    owned.lock().unwrap().insert(id, control);
                    let handler = handler.clone();
                    let connections = owned.clone();
                    let stop = stop.clone();
                    match thread::Builder::new()
                        .name("external-interface-peer".into())
                        .spawn(move || {
                            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(
                                || handler(id, stream, stop),
                            ));
                            if let Some(stream) = connections.lock().unwrap().remove(&id) {
                                let _ = stream.shutdown(Shutdown::Both);
                            }
                        }) {
                        Ok(worker) => workers.push(worker),
                        Err(_) => {
                            if let Some(stream) = owned.lock().unwrap().remove(&id) {
                                let _ = stream.shutdown(Shutdown::Both);
                            }
                        }
                    }
                }
                for stream in owned.lock().unwrap().values() {
                    let _ = stream.shutdown(Shutdown::Both);
                }
                for worker in workers {
                    let _ = worker.join();
                }
            })?;
        Ok(Self {
            address,
            stopped,
            sockets,
            worker: Some(worker),
        })
    }
    fn stop(&mut self) {
        self.stopped.store(true, Ordering::Release);
        for stream in self.sockets.lock().unwrap().values() {
            let _ = stream.shutdown(Shutdown::Both);
        }
        if let Some(worker) = self.worker.take() {
            // Connecting wakes the listener. If that never works, Stop must not wait for it forever.
            let woken = (0..20).any(|_| {
                worker.is_finished()
                    || TcpStream::connect_timeout(&self.address, Duration::from_millis(100)).is_ok()
            });
            if woken {
                let _ = worker.join();
            }
        }
    }
}
impl Drop for Host {
    fn drop(&mut self) {
        self.stop();
    }
}
pub struct Hub {
    shared: Arc<Shared>,
    http: Mutex<Option<Host>>,
    data: Mutex<Option<Host>>,
    data_bind: SocketAddr,
}
impl Hub {
    pub fn bind(http: SocketAddr, data: SocketAddr) -> Result<Arc<Self>> {
        ensure!(
            data.ip().is_loopback(),
            "External data interface must use loopback"
        );
        let shared = Arc::new(Shared {
            sessions: Mutex::new(IndexMap::new()),
            next: AtomicU64::new(1),
            generation: AtomicU64::new(1),
            data: Mutex::new(Data {
                caching: true,
                cache: vec![],
                bytes: 0,
                peers: HashMap::new(),
            }),
        });
        let state = shared.clone();
        let host = Host::bind(
            http,
            Arc::new(move |_, stream, stop| http_peer(stream, stop, state.clone())),
        )?;
        Ok(Arc::new(Self {
            shared,
            http: Mutex::new(Some(host)),
            data: Mutex::new(None),
            data_bind: data,
        }))
    }
    pub fn production() -> Result<Arc<Self>> {
        if cfg!(test) {
            // Another toolbox may be open on this PC.
            return Self::bind("127.0.0.1:0".parse()?, "127.0.0.1:0".parse()?);
        }
        Self::bind("127.0.0.61:5300".parse()?, "127.0.0.60:5301".parse()?)
    }
    pub fn http_address(&self) -> Option<SocketAddr> {
        self.http.lock().unwrap().as_ref().map(|host| host.address)
    }
    pub fn peer_count(&self) -> usize {
        self.shared.data.lock().unwrap().peers.len()
    }
    pub fn data_address(&self) -> Option<SocketAddr> {
        self.data.lock().unwrap().as_ref().map(|host| host.address)
    }
    pub fn generation(&self) -> u64 {
        self.shared.generation.load(Ordering::Acquire)
    }
    pub fn rpc(&self, request: &Value) -> Value {
        self.shared.rpc(request)
    }
    fn attach(&self, info: Info, wake: WakeSlot) -> Result<(u64, Arc<Endpoint>)> {
        let mut host = self.data.lock().unwrap();
        if host.is_none() {
            let state = self.shared.clone();
            *host = Some(Host::bind(
                self.data_bind,
                Arc::new(move |id, stream, stop| data_peer(id, stream, stop, state.clone())),
            )?);
            self.shared.generation.fetch_add(1, Ordering::Release);
        }
        let id = self.shared.next.fetch_add(1, Ordering::Relaxed);
        let endpoint = Arc::new(Endpoint {
            info,
            active: AtomicBool::new(true),
            pending: Mutex::new(VecDeque::new()),
            waiting: AtomicBool::new(false),
            wake,
        });
        self.shared
            .sessions
            .lock()
            .unwrap()
            .insert(id, endpoint.clone());
        self.shared.data.lock().unwrap().caching = true;
        Ok((id, endpoint))
    }
    fn detach(&self, id: u64) {
        let empty = {
            let mut sessions = self.shared.sessions.lock().unwrap();
            if let Some(endpoint) = sessions.shift_remove(&id) {
                endpoint.close();
            }
            sessions.is_empty()
        };
        if empty {
            if let Some(mut host) = self.data.lock().unwrap().take() {
                host.stop();
            }
            let mut data = self.shared.data.lock().unwrap();
            data.cache.clear();
            data.bytes = 0;
            data.caching = true;
            data.peers.clear();
            self.shared.generation.fetch_add(1, Ordering::Release);
        }
    }
    pub fn stop(&self) {
        let endpoints: Vec<_> = self
            .shared
            .sessions
            .lock()
            .unwrap()
            .drain(..)
            .map(|(_, endpoint)| endpoint)
            .collect();
        for endpoint in endpoints {
            endpoint.close();
        }
        if let Some(mut http) = self.http.lock().unwrap().take() {
            http.stop();
        }
        if let Some(mut data) = self.data.lock().unwrap().take() {
            data.stop();
        }
        self.shared.data.lock().unwrap().peers.clear();
        self.shared.generation.fetch_add(1, Ordering::Release);
    }
}
impl Drop for Hub {
    fn drop(&mut self) {
        self.stop();
    }
}
fn data_peer(
    id: u64,
    mut stream: TcpStream,
    stopped: Arc<AtomicBool>,
    state: Arc<Shared>,
) -> Result<()> {
    stream.set_nodelay(true)?;
    stream.set_write_timeout(Some(Duration::from_millis(500)))?;
    stream.set_read_timeout(Some(Duration::from_millis(100)))?;
    let (tx, rx) = bounded::<Vec<u8>>(128);
    let cached = {
        let mut data = state.data.lock().unwrap();
        data.peers.insert(id, tx);
        state.generation.fetch_add(1, Ordering::Release);
        if data.caching {
            data.cache.clone()
        } else {
            vec![]
        }
    };
    let closed = Arc::new(AtomicBool::new(false));
    let read_closed = closed.clone();
    let stop = stopped.clone();
    let mut input = stream.try_clone()?;
    let reader = thread::Builder::new()
        .name("external-data-reader".into())
        .spawn(move || {
            let mut bytes = [0u8; 512];
            while !stop.load(Ordering::Acquire) {
                match input.read(&mut bytes) {
                    Ok(0) => break,
                    Ok(_) => {}
                    Err(error)
                        if matches!(
                            error.kind(),
                            std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock
                        ) =>
                    {
                        continue
                    }
                    Err(_) => break,
                }
            }
            read_closed.store(true, Ordering::Release);
        })?;
    let result = (|| -> Result<()> {
        for bytes in cached {
            stream.write_all(&bytes)?;
        }
        while !stopped.load(Ordering::Acquire) && !closed.load(Ordering::Acquire) {
            match rx.recv_timeout(Duration::from_millis(50)) {
                Ok(bytes) => stream.write_all(&bytes)?,
                Err(crossbeam_channel::RecvTimeoutError::Timeout) => continue,
                Err(_) => break,
            }
        }
        Ok(())
    })();
    if state.data.lock().unwrap().peers.remove(&id).is_some() {
        state.generation.fetch_add(1, Ordering::Release);
    }
    let _ = stream.shutdown(Shutdown::Both);
    let _ = reader.join();
    result
}
fn line(
    reader: &mut BufReader<TcpStream>,
    stop: &AtomicBool,
    deadline: Instant,
) -> Result<Vec<u8>> {
    let mut out = vec![];
    loop {
        ensure!(
            !stop.load(Ordering::Acquire) && Instant::now() < deadline,
            "External HTTP request expired"
        );
        let bytes = match reader.fill_buf() {
            Ok(bytes) => bytes,
            Err(error)
                if matches!(
                    error.kind(),
                    std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock
                ) =>
            {
                continue
            }
            Err(error) => return Err(error.into()),
        };
        ensure!(!bytes.is_empty(), "External HTTP connection closed");
        let count = bytes
            .iter()
            .position(|byte| *byte == b'\n')
            .map(|at| at + 1)
            .unwrap_or(bytes.len());
        let ended = bytes[count - 1] == b'\n';
        out.extend_from_slice(&bytes[..count]);
        reader.consume(count);
        ensure!(out.len() <= 65536, "External HTTP header exceeds limit");
        if ended {
            return Ok(out);
        }
    }
}
fn exact(
    reader: &mut BufReader<TcpStream>,
    stop: &AtomicBool,
    deadline: Instant,
    count: usize,
) -> Result<Vec<u8>> {
    ensure!(count <= 1024 * 1024, "External HTTP body exceeds limit");
    let mut out = vec![0; count];
    let mut at = 0;
    while at < count {
        ensure!(
            !stop.load(Ordering::Acquire) && Instant::now() < deadline,
            "External HTTP body expired"
        );
        match reader.read(&mut out[at..]) {
            Ok(0) => anyhow::bail!("External HTTP body is incomplete"),
            Ok(n) => at += n,
            Err(error)
                if matches!(
                    error.kind(),
                    std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock
                ) =>
            {
                continue
            }
            Err(error) => return Err(error.into()),
        }
    }
    Ok(out)
}
fn http_peer(mut stream: TcpStream, stop: Arc<AtomicBool>, state: Arc<Shared>) -> Result<()> {
    stream.set_read_timeout(Some(Duration::from_millis(100)))?;
    stream.set_write_timeout(Some(Duration::from_millis(500)))?;
    let mut reader = BufReader::new(stream.try_clone()?);
    for _ in 0..100 {
        let deadline = Instant::now() + Duration::from_secs(2);
        let request = line(&mut reader, &stop, deadline)?;
        let request = std::str::from_utf8(&request)?;
        ensure!(request.starts_with("POST "), "External RPC requires POST");
        let mut length = 0;
        let mut chunked = false;
        let mut close = false;
        loop {
            let header = line(&mut reader, &stop, deadline)?;
            if header == b"\r\n" || header == b"\n" {
                break;
            }
            let header = std::str::from_utf8(&header)?;
            if let Some((key, value)) = header.split_once(':') {
                let value = value.trim();
                match key.to_ascii_lowercase().as_str() {
                    "content-length" => length = value.parse()?,
                    "transfer-encoding" => chunked = value.eq_ignore_ascii_case("chunked"),
                    "connection" => close = value.eq_ignore_ascii_case("close"),
                    _ => {}
                }
            }
        }
        let body = if chunked {
            let mut out = vec![];
            loop {
                let size = line(&mut reader, &stop, deadline)?;
                let size = std::str::from_utf8(&size)?
                    .trim()
                    .split(';')
                    .next()
                    .unwrap();
                let size = usize::from_str_radix(size, 16)?;
                if size == 0 {
                    loop {
                        let trailer = line(&mut reader, &stop, deadline)?;
                        if trailer == b"\r\n" || trailer == b"\n" {
                            break;
                        }
                    }
                    break;
                }
                ensure!(
                    out.len() + size <= 1024 * 1024,
                    "External HTTP body exceeds limit"
                );
                out.extend(exact(&mut reader, &stop, deadline, size)?);
                ensure!(
                    exact(&mut reader, &stop, deadline, 2)? == b"\r\n",
                    "Invalid HTTP chunk delimiter"
                );
            }
            out
        } else {
            exact(&mut reader, &stop, deadline, length)?
        };
        let request: Value = serde_json::from_slice(&body)?;
        let response = serde_json::to_vec(&state.rpc(&request))?;
        write!(stream,"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nUser-Agent: externalinterface\r\nConnection: {}\r\nKeep-Alive: timeout=1, max=100\r\n\r\n",response.len(),if close{"close"}else{"Keep-Alive"})?;
        stream.write_all(&response)?;
        if close || stop.load(Ordering::Acquire) {
            break;
        }
    }
    Ok(())
}
struct Network {
    id: u64,
    hub: Arc<Hub>,
    endpoint: Arc<Endpoint>,
    runtime: Runtime,
    owner: Owner,
    hooks: Mutex<IndexMap<String, u64>>,
    chat: Arc<Chat>,
}
impl Network {
    fn add(&self, dispatch: &mut Dispatch, name: &str) -> Result<()> {
        if self.hooks.lock().unwrap().contains_key(name) {
            return Ok(());
        }
        let shared = self.hub.shared.clone();
        let runtime = self.runtime.clone();
        let result = runtime.clone().hook_raw(
            &self.owner,
            dispatch,
            name,
            HookOptions {
                order: f64::NEG_INFINITY,
                ..Default::default()
            },
            move |_, _, data, _, _, _| {
                if let Err(error) = shared.broadcast(data) {
                    runtime.record_error(format!("External Interface: {error:#}"));
                }
                RawHookOutcome::Pass
            },
        );
        if let Ok(hook) = result {
            self.hooks.lock().unwrap().insert(name.into(), hook);
        }
        Ok(())
    }
    fn remove(&self, dispatch: &mut Dispatch, name: &str) {
        if let Some(hook) = self.hooks.lock().unwrap().shift_remove(name) {
            dispatch.unhook(hook);
        }
    }
    fn command(&self, dispatch: &mut Dispatch, args: &[String]) -> Result<()> {
        match args.first().map(String::as_str) {
            Some("add") => self.add(
                dispatch,
                args.get(1).map(String::as_str).unwrap_or("undefined"),
            )?,
            Some("rem") => self.remove(
                dispatch,
                args.get(1).map(String::as_str).unwrap_or("undefined"),
            ),
            Some("print") => self.chat.log("Installed hooks: undefined"),
            _ => {}
        }
        Ok(())
    }
    fn mutate(
        &self,
        dispatch: &mut Dispatch,
        method: &str,
        params: &Value,
    ) -> Result<Option<Value>> {
        match method {
            "dumpMapSync" => {
                let kind = params["mapType"].as_str().unwrap_or("");
                let map = dispatch.named_map(kind);
                let text = map
                    .into_iter()
                    .map(|(name, code)| format!("{name} {code}\n"))
                    .collect::<String>();
                std::fs::write(
                    params["path"].as_str().context("Missing export path")?,
                    text,
                )?;
                Ok(Some(json!(true)))
            }
            "addHooks" | "removeHooks" => {
                for name in params["hooks"].as_array().context("Missing hook list")? {
                    let name = name
                        .as_str()
                        .map(str::to_owned)
                        .unwrap_or_else(|| name.to_string());
                    if method == "addHooks" {
                        self.add(dispatch, &name)?;
                    } else {
                        self.remove(dispatch, &name);
                    }
                }
                Ok(None)
            }
            "addDefinition" => {
                let name = params["opcodeName"]
                    .as_str()
                    .context("Missing opcode name")?;
                let version = u32::try_from(
                    params["version"]
                        .as_u64()
                        .context("Missing definition version")?,
                )?;
                dispatch.add_definition(
                    name,
                    version,
                    params["def"].as_str().context("Missing definition text")?,
                    false,
                )?;
                Ok(None)
            }
            "addOpcode" => {
                dispatch.add_opcode(
                    params["opcodeName"]
                        .as_str()
                        .context("Missing opcode name")?,
                    u16::try_from(params["opcode"].as_u64().context("Invalid opcode")?)?,
                );
                Ok(None)
            }
            _ => anyhow::bail!("Unsupported External Interface mutation"),
        }
    }
    fn poll(&self, dispatch: &mut Dispatch) {
        if !self.endpoint.waiting.load(Ordering::Acquire) {
            return;
        }
        self.endpoint.waiting.store(false, Ordering::Release);
        let tasks: Vec<_> = self.endpoint.pending.lock().unwrap().drain(..).collect();
        for task in tasks {
            if !task.live.load(Ordering::Acquire) {
                continue;
            }
            let result = if self.endpoint.active.load(Ordering::Acquire) {
                self.mutate(dispatch, &task.method, &task.params)
                    .map_err(|error| format!("Error: {error:#}"))
            } else {
                Err("Error: Network session is closed".into())
            };
            let _ = task.reply.try_send(result);
        }
    }
}
impl Drop for Network {
    fn drop(&mut self) {
        self.hub.detach(self.id);
    }
}
pub(crate) fn install(
    runtime: &mut Runtime,
    owner: &Owner,
    dispatch: &mut Dispatch,
    chat: Arc<Chat>,
    services: &Services,
) -> Result<Port> {
    let connection = services
        .client
        .as_ref()
        .and_then(|client| client.external.clone())
        .context("External Interface global host is unavailable")?;
    let hub = connection.hub;
    let (id, endpoint) = hub.attach(
        Info {
            language: connection.language,
            server: connection.server,
            protocol: dispatch.protocol_version,
            major: dispatch.major_patch_version,
            minor: dispatch.minor_patch_version,
        },
        services.wake.clone(),
    )?;
    let network = Arc::new(Network {
        id,
        hub: hub.clone(),
        endpoint,
        runtime: runtime.clone(),
        owner: owner.clone(),
        hooks: Mutex::new(IndexMap::new()),
        chat,
    });
    for name in ["C_CHECK_VERSION", "C_LOGIN_ARBITER"] {
        network.add(dispatch, name)?;
    }
    let state = hub.shared.clone();
    runtime.hook_raw(
        owner,
        dispatch,
        "C_SELECT_USER",
        HookOptions::default(),
        move |_, _, _, _, _, _| {
            state.selected();
            RawHookOutcome::Pass
        },
    )?;
    let state = network.clone();
    runtime.register_command(owner, &["ext"], move |_, dispatch, args| {
        state.command(dispatch, args)?;
        Ok(Value::Null)
    })?;
    let state = network.clone();
    let poll = Arc::new(move |dispatch: &mut Dispatch| {
        state.poll(dispatch);
        Ok(())
    });
    Ok(Port {
        owner: owner.clone(),
        settings: None,
        save: false,
        cleanup: Some(Arc::new(move || {
            hub.detach(id);
        })),
        poll: Some(poll),
        save_state: None,
        restore_state: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_quiet_peer_waits_for_data_instead_of_asking_all_the_time() {
        let (tx, rx) = bounded(1);
        let mut host = Host::bind(
            "127.0.0.1:0".parse().unwrap(),
            Arc::new(move |_, mut stream, _| {
                stream.set_read_timeout(Some(Duration::from_millis(100)))?;
                let started = Instant::now();
                let quiet = stream.read(&mut [0u8; 8]).is_err();
                tx.send((quiet, started.elapsed()))?;
                Ok(())
            }),
        )
        .unwrap();
        let _peer = TcpStream::connect(host.address).unwrap();
        let (quiet, waited) = rx.recv_timeout(Duration::from_secs(2)).unwrap();
        assert!(quiet && waited >= Duration::from_millis(50), "{waited:?}");
        let started = Instant::now();
        host.stop();
        assert!(started.elapsed() < Duration::from_secs(1));
        assert!(TcpListener::bind(host.address).is_ok());
    }
}
