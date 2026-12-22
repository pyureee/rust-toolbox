//! Standalone socket lifecycle. There is no Node callback or process launcher.
use anyhow::{ensure, Context, Result};
use crossbeam_channel::{bounded, Receiver, Sender};
use std::{
    collections::HashMap,
    io::{Read, Write},
    net::{Shutdown, SocketAddr, TcpListener, TcpStream},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Arc, Mutex,
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};
use toolbox_core::proxy::ProxyConnection;

const QUEUE_CHUNKS: usize = 16;
const READ_BYTES: usize = 16384;
const MAX_RECYCLE_BYTES: usize = 64 * 1024;
const MAX_CONNECTIONS: usize = 32;
const MAX_OUTPUT_BYTES: usize = 16 * 1024 * 1024;
const TERA_HANDSHAKE_MARKER: [u8; 4] = [1, 0, 0, 0];
const HANDSHAKE_KEY_BYTES: usize = 128;

/// Configuration for Fast-RTT Auto-Connect during the TERA key exchange.
/// Loaded from `<profile_root>/fast-connect.json` (when present) on each new
/// game connection so changes take effect on the next login without restarting.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct FastConnectConfig {
    pub enabled: bool,
    pub target_rtt_ms: u64,
    pub max_attempts: usize,
    pub concurrency: usize,
    pub settle_ms: u64,
    pub attempt_timeout_ms: u64,
    pub max_total_ms: u64,
}

impl Default for FastConnectConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            target_rtt_ms: 160,
            max_attempts: 20,
            concurrency: 3,
            settle_ms: 600,
            attempt_timeout_ms: 3000,
            max_total_ms: 14_000,
        }
    }
}

impl FastConnectConfig {
    /// A zero target means there is no early-stop threshold (Auto).
    pub fn target_met(&self, rtt: Duration) -> bool {
        self.target_rtt_ms != 0 && rtt <= Duration::from_millis(self.target_rtt_ms)
    }

    fn target_label(&self) -> String {
        if self.target_rtt_ms == 0 {
            "auto (lowest measured RTT)".into()
        } else {
            format!("target <= {}ms", self.target_rtt_ms)
        }
    }

    pub fn disabled() -> Self {
        Self {
            enabled: false,
            ..Self::default()
        }
    }

    pub fn sanitized(mut self) -> Self {
        self.max_attempts = self.max_attempts.clamp(1, 30);
        self.concurrency = self.concurrency.clamp(1, 4);
        self.settle_ms = self.settle_ms.min(2000);
        self.attempt_timeout_ms = self.attempt_timeout_ms.clamp(200, 10_000);
        self.max_total_ms = self.max_total_ms.clamp(500, 25_000);
        self
    }

    pub fn load_or_default(path: &Path) -> (Self, Option<String>) {
        let bytes = match std::fs::read(path) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return (Self::default(), None);
            }
            Err(error) => {
                return (
                    Self::default(),
                    Some(format!(
                        "[fast-connect] Could not read {}: {error}; using defaults",
                        path.display()
                    )),
                );
            }
        };
        match serde_json::from_slice::<Self>(&bytes) {
            Ok(config) => (config.sanitized(), None),
            Err(error) => (
                Self::default(),
                Some(format!(
                    "[fast-connect] Invalid {}: {error}; using defaults",
                    path.display()
                )),
            ),
        }
    }
}

#[derive(Clone, Debug)]
pub enum FastConnectPolicy {
    Disabled,
    Static(FastConnectConfig),
    /// Live TERA route policy: reads `<path>` on each connection and enables
    /// `fast-connect` only for TERA Asura Launcher's built-in ExitLag, while
    /// automatically bypassing standalone `ExitLag.exe` and direct routes.
    LauncherExitLagFile { path: PathBuf, server_name: String },
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum FastConnectRoute {
    Enable {
        reason: &'static str,
        guard_standalone_exitlag_peer: bool,
    },
    Bypass {
        reason: &'static str,
    },
}

struct ResolvedFastConnect {
    config: FastConnectConfig,
    guard_standalone_exitlag_peer: bool,
    stage_notes: Vec<String>,
}

fn is_launcher_exitlag_server(server_name: &str, target: SocketAddr) -> bool {
    server_name.to_ascii_lowercase().contains("exitlag")
        || matches!(
            target.ip(),
            std::net::IpAddr::V4(ip) if ip == std::net::Ipv4Addr::new(1, 2, 3, 5)
        )
}

fn decide_fast_connect(
    server_name: &str,
    target: SocketAddr,
    env: &crate::tcp_stats::RouteEnvironment,
) -> FastConnectRoute {
    let launcher_server = is_launcher_exitlag_server(server_name, target);
    if target.ip().is_loopback() {
        if let Some(owner) = env.target_listener_owner.as_deref() {
            if crate::tcp_stats::is_launcher_exitlag_exe(owner) {
                return FastConnectRoute::Enable {
                    reason: "TERA Asura Launcher ExitLag loopback listener",
                    guard_standalone_exitlag_peer: true,
                };
            }
            if crate::tcp_stats::is_standalone_exitlag_exe(owner) {
                return FastConnectRoute::Bypass {
                    reason: "standalone ExitLag app loopback listener (ExitLag.exe)",
                };
            }
        }
        if env.exitlag_app_running {
            return FastConnectRoute::Bypass {
                reason: "standalone ExitLag app (ExitLag.exe) active",
            };
        }
        if launcher_server {
            return FastConnectRoute::Enable {
                reason: "TERA Asura Launcher ExitLag route",
                guard_standalone_exitlag_peer: true,
            };
        }
        return FastConnectRoute::Bypass {
            reason: "non-ExitLag loopback route",
        };
    }

    if env.exitlag_app_running {
        if env.launcher_exitlag_active && launcher_server {
            return FastConnectRoute::Enable {
                reason: "TERA Asura Launcher ExitLag route (with ExitLag.exe peer guard)",
                guard_standalone_exitlag_peer: true,
            };
        }
        return FastConnectRoute::Bypass {
            reason: "standalone ExitLag app (ExitLag.exe) active",
        };
    }

    if launcher_server || env.launcher_exitlag_active {
        return FastConnectRoute::Enable {
            reason: "TERA Asura Launcher ExitLag route",
            guard_standalone_exitlag_peer: true,
        };
    }

    FastConnectRoute::Bypass {
        reason: "direct non-ExitLag route",
    }
}

impl FastConnectPolicy {
    fn resolve(&self, target: SocketAddr) -> ResolvedFastConnect {
        match self {
            Self::Disabled => ResolvedFastConnect {
                config: FastConnectConfig::disabled(),
                guard_standalone_exitlag_peer: false,
                stage_notes: Vec::new(),
            },
            Self::Static(config) => ResolvedFastConnect {
                config: config.clone().sanitized(),
                guard_standalone_exitlag_peer: false,
                stage_notes: Vec::new(),
            },
            Self::LauncherExitLagFile { path, server_name } => {
                let (mut config, warning) = FastConnectConfig::load_or_default(path);
                let mut stage_notes = Vec::new();
                if let Some(warning) = warning {
                    stage_notes.push(warning);
                }
                if !config.enabled {
                    return ResolvedFastConnect {
                        config,
                        guard_standalone_exitlag_peer: false,
                        stage_notes,
                    };
                }
                let env = crate::tcp_stats::inspect_route_environment(target);
                match decide_fast_connect(server_name, target, &env) {
                    FastConnectRoute::Enable {
                        reason,
                        guard_standalone_exitlag_peer,
                    } => {
                        stage_notes.push(format!(
                            "[fast-connect] Enabled for {reason} (server=\"{server_name}\", target={target})"
                        ));
                        ResolvedFastConnect {
                            config,
                            guard_standalone_exitlag_peer,
                            stage_notes,
                        }
                    }
                    FastConnectRoute::Bypass { reason } => {
                        config.enabled = false;
                        stage_notes.push(format!(
                            "[fast-connect] Bypassed: {reason} (server=\"{server_name}\", target={target})"
                        ));
                        ResolvedFastConnect {
                            config,
                            guard_standalone_exitlag_peer: false,
                            stage_notes,
                        }
                    }
                }
            }
        }
    }
}
pub type Wake = Arc<dyn Fn() + Send + Sync>;
pub type WakeSlot = Arc<Mutex<Option<Wake>>>;

/// Process-local 1 ms timer resolution guard held while a proxy session runs so
/// short PR/macro timer waits do not oversleep on Windows' 15.6 ms system tick.
/// Windows 11 ignores that resolution, and slows the process down, once its window
/// is minimized or behind the game, so it is asked not to do either meanwhile.
struct TimerPrecision(bool);
#[cfg(windows)]
fn keep_speed_in_background(keep: bool) {
    use windows_sys::Win32::System::Threading::*;
    let set = |mask| {
        let state = PROCESS_POWER_THROTTLING_STATE {
            Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION,
            ControlMask: mask,
            StateMask: 0,
        };
        let size = std::mem::size_of_val(&state) as u32;
        let state = std::ptr::from_ref(&state).cast();
        unsafe { SetProcessInformation(GetCurrentProcess(), ProcessPowerThrottling, state, size) != 0 }
    };
    let speed = PROCESS_POWER_THROTTLING_EXECUTION_SPEED;
    if !keep {
        set(0);
    } else if !set(speed | PROCESS_POWER_THROTTLING_IGNORE_TIMER_RESOLUTION) {
        set(speed); // Windows 10 always keeps the timer resolution and refuses the question.
    }
}
/// How many sessions hold a [`TimerPrecision`]; the last one gives it back.
#[cfg(windows)]
static PRECISE: Mutex<usize> = Mutex::new(0);
impl TimerPrecision {
    fn new() -> Self {
        #[cfg(windows)]
        {
            let mut sessions = PRECISE.lock().unwrap();
            if *sessions == 0 {
                keep_speed_in_background(true);
            }
            *sessions += 1;
            Self(unsafe { windows_sys::Win32::Media::timeBeginPeriod(1) } == 0)
        }
        #[cfg(not(windows))]
        {
            Self(false)
        }
    }
}
impl Drop for TimerPrecision {
    fn drop(&mut self) {
        #[cfg(windows)]
        {
            if self.0 {
                unsafe {
                    windows_sys::Win32::Media::timeEndPeriod(1);
                }
            }
            let mut sessions = PRECISE.lock().unwrap();
            *sessions -= 1;
            if *sessions == 0 {
                keep_speed_in_background(false);
            }
        }
    }
}

fn raise_thread_priority() {
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::System::Threading::{
            GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_ABOVE_NORMAL,
        };
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_ABOVE_NORMAL);
    }
}

/// Factory runs on the owning session thread, once per accepted connection.
pub trait ConnectionHandler: Send {
    fn set_waker(&mut self, _wake: Wake) {}
    fn connection(&mut self) -> &mut ProxyConnection;
    fn connected(&mut self, _server: &TcpStream) -> Result<()> {
        Ok(())
    }
    /// Called once after the key exchange, before polling mod timers/mailboxes.
    fn running(&mut self) -> Result<Vec<String>> {
        Ok(vec![])
    }
    fn tick(&mut self) -> Result<()> {
        Ok(())
    }
    fn before_packet(&mut self) -> Result<()> {
        Ok(())
    }
    fn has_console_logs(&self) -> bool {
        true
    }
    fn diagnostics_generation(&mut self) -> Option<u64> {
        None
    }
    fn diagnostics(&mut self) -> Vec<String> {
        vec![]
    }
    fn take_console_logs(&mut self) -> Vec<crate::console::Line> {
        vec![]
    }
    fn wait_duration(&self) -> Duration {
        Duration::from_millis(100)
    }
}

impl ConnectionHandler for ProxyConnection {
    fn connection(&mut self) -> &mut ProxyConnection {
        self
    }
}

pub type ConnectionFactory = Arc<dyn Fn(u64) -> Result<Box<dyn ConnectionHandler>> + Send + Sync>;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    Open(u64),
    Running(u64),
    Closed(u64, Option<String>),
    Diagnostic(u64, String),
    Stage(u64, String),
    Console(u64, crate::console::Line),
}

pub type Observer = Arc<dyn Fn(Event) + Send + Sync>;

struct Active {
    client: TcpStream,
    server: Option<TcpStream>,
}
type Sessions = Arc<Mutex<HashMap<u64, Active>>>;

struct Registration {
    id: u64,
    sessions: Sessions,
}

impl Drop for Registration {
    fn drop(&mut self) {
        let active = self
            .sessions
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .remove(&self.id);
        if let Some(active) = active {
            let _ = active.client.shutdown(Shutdown::Both);
            if let Some(server) = active.server {
                let _ = server.shutdown(Shutdown::Both);
            }
        }
    }
}

fn guarded<T>(operation: impl FnOnce() -> Result<T>) -> Result<T> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(operation))
        .map_err(|_| anyhow::anyhow!("Native session callback panicked"))?
}

pub struct Listener {
    address: SocketAddr,
    stopped: Arc<AtomicBool>,
    sessions: Sessions,
    accept: Option<JoinHandle<()>>,
}

impl Listener {
    /// Development mode is restricted to loopback and never starts a scanner.
    pub fn bind(
        address: SocketAddr,
        target: SocketAddr,
        factory: ConnectionFactory,
        observer: Observer,
    ) -> Result<Self> {
        Self::bind_mode(
            address,
            target,
            FastConnectPolicy::Disabled,
            factory,
            observer,
            false,
        )
    }
    pub fn bind_with_fast_connect(
        address: SocketAddr,
        target: SocketAddr,
        fast_connect: FastConnectConfig,
        factory: ConnectionFactory,
        observer: Observer,
    ) -> Result<Self> {
        Self::bind_mode(
            address,
            target,
            FastConnectPolicy::Static(fast_connect),
            factory,
            observer,
            false,
        )
    }
    pub(crate) fn bind_mode(
        address: SocketAddr,
        target: SocketAddr,
        fast_connect: FastConnectPolicy,
        factory: ConnectionFactory,
        observer: Observer,
        live: bool,
    ) -> Result<Self> {
        ensure!(
            address.ip().is_loopback() && (live || target.ip().is_loopback()),
            "Native development listeners require loopback endpoints"
        );
        ensure!(
            target.port() != 0 && !target.ip().is_unspecified() && !target.ip().is_multicast(),
            "Invalid native upstream endpoint"
        );
        let listener = TcpListener::bind(address).context("Binding native listener")?;
        let address = listener.local_addr()?;
        let stopped = Arc::new(AtomicBool::new(false));
        let sessions: Sessions = Arc::new(Mutex::new(HashMap::new()));
        let stop = stopped.clone();
        let registry = sessions.clone();
        let accept = thread::Builder::new()
            .name("native-accept".into())
            .spawn(move || {
                let ids = AtomicU64::new(1);
                let mut workers: Vec<JoinHandle<()>> = Vec::new();
                for incoming in listener.incoming() {
                    if stop.load(Ordering::Acquire) {
                        break;
                    }
                    let Ok(client) = incoming else {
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
                    let id = ids.fetch_add(1, Ordering::Relaxed);
                    let mut locked = registry.lock().unwrap();
                    if stop.load(Ordering::Acquire) {
                        break;
                    }
                    if locked.len() >= MAX_CONNECTIONS {
                        continue;
                    }
                    let Ok(control) = client.try_clone() else {
                        continue;
                    };
                    locked.insert(
                        id,
                        Active {
                            client: control,
                            server: None,
                        },
                    );
                    drop(locked);
                    let registry = registry.clone();
                    let stop = stop.clone();
                    let fast_connect = fast_connect.clone();
                    let factory = factory.clone();
                    let observer = observer.clone();
                    // The guard is captured before spawning, so an OS thread
                    // creation failure also removes and closes this session.
                    let registration = Registration {
                        id,
                        sessions: registry.clone(),
                    };
                    let spawn =
                        thread::Builder::new()
                            .name("native-session".into())
                            .spawn(move || {
                                let result = guarded(|| {
                                    observer(Event::Open(id));
                                    serve(
                                        id,
                                        client,
                                        target,
                                        &fast_connect,
                                        &registry,
                                        &stop,
                                        &factory,
                                        &observer,
                                    )
                                });
                                drop(registration);
                                let _ = guarded(|| {
                                    observer(Event::Closed(
                                        id,
                                        result.err().map(|error| format!("{error:#}")),
                                    ));
                                    Ok(())
                                });
                            });
                    if let Ok(worker) = spawn {
                        workers.push(worker);
                    }
                }
                for worker in workers {
                    let _ = worker.join();
                }
            })?;
        Ok(Self {
            address,
            stopped,
            sessions,
            accept: Some(accept),
        })
    }

    pub fn address(&self) -> SocketAddr {
        self.address
    }
    pub fn active_connections(&self) -> usize {
        self.sessions.lock().unwrap().len()
    }

    pub fn stop(&mut self) {
        if self.stopped.swap(true, Ordering::AcqRel) {
            return;
        }
        // Hold the registry lock until all sockets have been interrupted. A
        // connecting worker must check the flag under that same lock.
        for active in self.sessions.lock().unwrap().values() {
            let _ = active.client.shutdown(Shutdown::Both);
            if let Some(server) = &active.server {
                let _ = server.shutdown(Shutdown::Both);
            }
        }
        let _ = TcpStream::connect_timeout(&self.address, Duration::from_millis(100));
        if let Some(accept) = self.accept.take() {
            let _ = accept.join();
        }
    }
}

impl Drop for Listener {
    fn drop(&mut self) {
        self.stop();
    }
}

enum Input {
    Wake,
    Bytes(bool, Vec<u8>),
    End(bool),
    Error(std::io::Error),
}

fn reader(
    mut stream: TcpStream,
    incoming: bool,
    tx: Sender<Input>,
    recycle: Receiver<Vec<u8>>,
    cancelled: Arc<AtomicBool>,
) -> std::io::Result<JoinHandle<()>> {
    thread::Builder::new()
        .name("native-socket-reader".into())
        .spawn(move || {
            raise_thread_priority();
            let mut bytes = [0u8; READ_BYTES];
            while !cancelled.load(Ordering::Acquire) {
                let message = match stream.read(&mut bytes) {
                    Ok(0) => Input::End(incoming),
                    Ok(n) => {
                        let mut buf = recycle
                            .try_recv()
                            .unwrap_or_else(|_| Vec::with_capacity(n.max(256)));
                        buf.clear();
                        buf.extend_from_slice(&bytes[..n]);
                        Input::Bytes(incoming, buf)
                    }
                    Err(error)
                        if matches!(
                            error.kind(),
                            std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                        ) =>
                    {
                        continue
                    }
                    Err(error) => Input::Error(error),
                };
                let ended = !matches!(message, Input::Bytes(..));
                if tx.send(message).is_err() || ended {
                    break;
                }
            }
        })
}

struct ProbeCandidate {
    server: TcpStream,
    s_key1: [u8; HANDSHAKE_KEY_BYTES],
    rtt: Duration,
    hello: Duration,
    attempt: usize,
}

struct FastConnectSelection {
    server: TcpStream,
    c_key1: [u8; HANDSHAKE_KEY_BYTES],
    s_key1: [u8; HANDSHAKE_KEY_BYTES],
}

fn is_cancelled(stopped: &AtomicBool, wave_cancel: &AtomicBool) -> bool {
    stopped.load(Ordering::Acquire) || wave_cancel.load(Ordering::Acquire)
}

/// Reads exactly `buf.len()` bytes while checking cancellation flags on every
/// read timeout tick and enforcing `deadline`. Returns `Ok(false)` if cancelled.
fn read_exact_with_stop(
    stream: &mut TcpStream,
    buf: &mut [u8],
    stopped: &AtomicBool,
    wave_cancel: &AtomicBool,
    deadline: Instant,
) -> std::io::Result<bool> {
    let mut offset = 0;
    while offset < buf.len() {
        if is_cancelled(stopped, wave_cancel) {
            return Ok(false);
        }
        if Instant::now() >= deadline {
            return Err(std::io::Error::new(
                std::io::ErrorKind::TimedOut,
                "Timed out waiting for handshake bytes",
            ));
        }
        match stream.read(&mut buf[offset..]) {
            Ok(0) => {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::UnexpectedEof,
                    "Peer closed socket during handshake",
                ));
            }
            Ok(n) => offset += n,
            Err(error)
                if matches!(
                    error.kind(),
                    std::io::ErrorKind::WouldBlock
                        | std::io::ErrorKind::TimedOut
                        | std::io::ErrorKind::Interrupted
                ) =>
            {
                continue;
            }
            Err(error) => return Err(error),
        }
    }
    Ok(true)
}

fn sleep_with_stop(
    duration: Duration,
    stopped: &AtomicBool,
    wave_cancel: &AtomicBool,
    deadline: Instant,
) -> bool {
    if duration.is_zero() {
        return !is_cancelled(stopped, wave_cancel);
    }
    let end = (Instant::now() + duration).min(deadline);
    while Instant::now() < end {
        if is_cancelled(stopped, wave_cancel) {
            return false;
        }
        let remaining = end.saturating_duration_since(Instant::now());
        thread::sleep(remaining.min(Duration::from_millis(25)));
    }
    !is_cancelled(stopped, wave_cancel)
}

fn probe_upstream_once(
    target: SocketAddr,
    c_key1: &[u8; HANDSHAKE_KEY_BYTES],
    settle: Duration,
    attempt_timeout: Duration,
    attempt: usize,
    stopped: &AtomicBool,
    wave_cancel: &AtomicBool,
) -> Result<Option<ProbeCandidate>> {
    if is_cancelled(stopped, wave_cancel) {
        return Ok(None);
    }
    let connect_started = Instant::now();
    let deadline = connect_started + attempt_timeout;
    let mut stream = TcpStream::connect_timeout(&target, attempt_timeout)
        .with_context(|| format!("Connecting native upstream {target}"))?;
    stream.set_nodelay(true)?;
    stream.set_write_timeout(Some(Duration::from_secs(2)))?;
    stream.set_read_timeout(Some(Duration::from_millis(100)))?;

    let mut hello = [0u8; 4];
    if !read_exact_with_stop(&mut stream, &mut hello, stopped, wave_cancel, deadline)
        .context("Reading upstream TERA handshake marker")?
    {
        let _ = stream.shutdown(Shutdown::Both);
        return Ok(None);
    }
    ensure!(
        hello == TERA_HANDSHAKE_MARKER,
        "Invalid upstream TERA handshake marker"
    );
    let hello_elapsed = connect_started.elapsed();

    if !sleep_with_stop(settle, stopped, wave_cancel, deadline) {
        let _ = stream.shutdown(Shutdown::Both);
        return Ok(None);
    }

    let rtt_started = Instant::now();
    stream
        .write_all(c_key1)
        .context("Writing client key1 to upstream probe")?;
    let mut s_key1 = [0u8; HANDSHAKE_KEY_BYTES];
    if !read_exact_with_stop(&mut stream, &mut s_key1, stopped, wave_cancel, deadline)
        .context("Reading upstream server key1")?
    {
        let _ = stream.shutdown(Shutdown::Both);
        return Ok(None);
    }
    let rtt = rtt_started.elapsed();

    Ok(Some(ProbeCandidate {
        server: stream,
        s_key1,
        rtt,
        hello: hello_elapsed,
        attempt,
    }))
}

fn is_connection_refused(error: &anyhow::Error) -> bool {
    error.chain().any(|cause| {
        cause
            .downcast_ref::<std::io::Error>()
            .is_some_and(|io| io.kind() == std::io::ErrorKind::ConnectionRefused)
    })
}

/// Checks non-destructively whether an idle candidate socket is still open
/// (peer has not sent FIN/RST while we probed later attempts).
fn is_candidate_alive(stream: &TcpStream) -> bool {
    let _ = stream.set_read_timeout(Some(Duration::from_millis(1)));
    let mut byte = [0u8; 1];
    let alive = match stream.peek(&mut byte) {
        Ok(0) => false,
        Ok(_) => true,
        Err(error)
            if matches!(
                error.kind(),
                std::io::ErrorKind::WouldBlock
                    | std::io::ErrorKind::TimedOut
                    | std::io::ErrorKind::Interrupted
            ) =>
        {
            true
        }
        Err(_) => false,
    };
    let _ = stream.set_read_timeout(Some(Duration::from_millis(100)));
    alive
}

/// Probes upstream connections during the TERA key1 exchange, measuring true
/// end-to-end RTT (`c_key1 -> s_key1`) before forwarding `s_key1` to the game
/// client. Automatically retries until an attempt meets `config.target_rtt_ms`
/// or returns the lowest-RTT live socket within the probe budget.
fn connect_fast_rtt(
    id: u64,
    client: &mut TcpStream,
    target: SocketAddr,
    config: &FastConnectConfig,
    guard_standalone_exitlag_peer: bool,
    stopped: &AtomicBool,
    observer: &Observer,
) -> Result<Option<FastConnectSelection>> {
    client.set_nodelay(true)?;
    client.set_write_timeout(Some(Duration::from_secs(2)))?;
    client.set_read_timeout(Some(Duration::from_millis(100)))?;

    client
        .write_all(&TERA_HANDSHAKE_MARKER)
        .context("Writing TERA handshake marker to game client")?;

    let no_cancel = AtomicBool::new(false);
    let mut c_key1 = [0u8; HANDSHAKE_KEY_BYTES];
    if !read_exact_with_stop(
        client,
        &mut c_key1,
        stopped,
        &no_cancel,
        Instant::now() + Duration::from_secs(10),
    )
    .context("Reading client key1 for fast-connect probe")?
    {
        return Ok(None);
    }

    let settle = Duration::from_millis(config.settle_ms);
    let max_attempt_timeout = Duration::from_millis(config.attempt_timeout_ms);
    let total_deadline = Instant::now() + Duration::from_millis(config.max_total_ms);
    let min_wave_remaining = settle + Duration::from_millis(400);

    observer(Event::Stage(
        id,
        format!(
            "[fast-connect] Probing {target} ({}, max {} attempts, settle {}ms, waves={})",
            config.target_label(), config.max_attempts, config.settle_ms, config.concurrency
        ),
    ));

    let mut best: Option<ProbeCandidate> = None;
    let mut last_error: Option<anyhow::Error> = None;
    let mut attempts_run = 0usize;
    let mut next_attempt = 1usize;
    let mut target_met = false;
    let mut standalone_exitlag_locked = false;

    while next_attempt <= config.max_attempts && !target_met {
        if stopped.load(Ordering::Acquire) {
            if let Some(prev) = best.take() {
                let _ = prev.server.shutdown(Shutdown::Both);
            }
            return Ok(None);
        }

        let remaining = total_deadline.saturating_duration_since(Instant::now());
        if next_attempt > 1 && best.is_some() && remaining < min_wave_remaining {
            observer(Event::Stage(
                id,
                format!(
                    "[fast-connect] Total probe budget ({}ms) reached after {attempts_run} attempt(s)",
                    config.max_total_ms
                ),
            ));
            break;
        }

        // Attempt 1 always runs solo so a good first roll opens only 1 socket.
        // Subsequent retries run in small parallel waves so all attempts settle
        // together within TERA's handshake timeout.
        let wave_size = if next_attempt == 1 {
            1
        } else {
            config
                .concurrency
                .min(config.max_attempts - next_attempt + 1)
        };
        let attempt_timeout = if best.is_some() {
            max_attempt_timeout.min(remaining.max(min_wave_remaining))
        } else {
            max_attempt_timeout
        };
        let wave_start = next_attempt;
        next_attempt += wave_size;

        let wave_cancel = AtomicBool::new(false);
        let mut abort_refused = false;
        let mut wave_stopped = false;

        if wave_size == 1 {
            let attempt = wave_start;
            attempts_run = attempts_run.max(attempt);
            let outcome = probe_upstream_once(
                target,
                &c_key1,
                settle,
                attempt_timeout,
                attempt,
                stopped,
                &wave_cancel,
            );
            match outcome {
                Ok(None) => wave_stopped = true,
                Ok(Some(candidate)) => {
                    if attempt == 1
                        && guard_standalone_exitlag_peer
                        && crate::tcp_stats::connected_peer_process_name(&candidate.server)
                            .as_deref()
                            .is_some_and(crate::tcp_stats::is_standalone_exitlag_exe)
                    {
                        observer(Event::Stage(
                            id,
                            format!(
                                "[fast-connect] Attempt 1 routed via standalone ExitLag.exe (rtt={}ms) — keeping socket without retries",
                                candidate.rtt.as_millis()
                            ),
                        ));
                        best = Some(candidate);
                        target_met = true;
                        standalone_exitlag_locked = true;
                    } else {
                        target_met = handle_probe_candidate(
                            id,
                            candidate,
                            config,
                            &mut best,
                            observer,
                        );
                    }
                }
                Err(error) => {
                    let refused = is_connection_refused(&error);
                    observer(Event::Stage(
                        id,
                        format!(
                            "[fast-connect] Attempt {attempt}/{} failed: {error:#}",
                            config.max_attempts
                        ),
                    ));
                    last_error = Some(error);
                    if best.is_none() && attempt == 1 && refused {
                        abort_refused = true;
                    }
                }
            }
        } else {
            let (tx, rx) = bounded::<(usize, Result<Option<ProbeCandidate>>)>(wave_size);
            thread::scope(|scope| {
                for offset in 0..wave_size {
                    let attempt = wave_start + offset;
                    let tx = tx.clone();
                    let wave_cancel_ref = &wave_cancel;
                    let c_key1_ref = &c_key1;
                    scope.spawn(move || {
                        let res = probe_upstream_once(
                            target,
                            c_key1_ref,
                            settle,
                            attempt_timeout,
                            attempt,
                            stopped,
                            wave_cancel_ref,
                        );
                        let _ = tx.send((attempt, res));
                    });
                }
                drop(tx);

                for (attempt, outcome) in rx {
                    attempts_run = attempts_run.max(attempt);
                    match outcome {
                        Ok(None) => {
                            if stopped.load(Ordering::Acquire) {
                                wave_stopped = true;
                            }
                        }
                        Ok(Some(candidate)) => {
                            if target_met || stopped.load(Ordering::Acquire) {
                                let _ = candidate.server.shutdown(Shutdown::Both);
                                continue;
                            }
                            if handle_probe_candidate(
                                id,
                                candidate,
                                config,
                                &mut best,
                                observer,
                            ) {
                                target_met = true;
                                wave_cancel.store(true, Ordering::Release);
                            }
                        }
                        Err(error) => {
                            if !target_met && !stopped.load(Ordering::Acquire) {
                                observer(Event::Stage(
                                    id,
                                    format!(
                                        "[fast-connect] Attempt {attempt}/{} failed: {error:#}",
                                        config.max_attempts
                                    ),
                                ));
                                last_error = Some(error);
                            }
                        }
                    }
                }
            });
        }

        if wave_stopped || stopped.load(Ordering::Acquire) {
            if let Some(prev) = best.take() {
                let _ = prev.server.shutdown(Shutdown::Both);
            }
            return Ok(None);
        }
        if abort_refused || target_met {
            break;
        }
        if next_attempt <= config.max_attempts
            && !sleep_with_stop(
                Duration::from_millis(25),
                stopped,
                &no_cancel,
                total_deadline,
            )
        {
            if let Some(prev) = best.take() {
                let _ = prev.server.shutdown(Shutdown::Both);
            }
            return Ok(None);
        }
    }

    match best {
        Some(winner) => {
            if !standalone_exitlag_locked && !config.target_met(winner.rtt) {
                let local = winner
                    .server
                    .local_addr()
                    .map(|addr| addr.to_string())
                    .unwrap_or_else(|_| "?".into());
                observer(Event::Stage(
                    id,
                    format!(
                        "[fast-connect] Keeping fastest route from attempt {}/{attempts_run}: rtt={}ms (local={local})",
                        winner.attempt,
                        winner.rtt.as_millis()
                    ),
                ));
            }
            Ok(Some(FastConnectSelection {
                server: winner.server,
                c_key1,
                s_key1: winner.s_key1,
            }))
        }
        None => Err(last_error
            .unwrap_or_else(|| anyhow::anyhow!("Connecting native upstream {target} failed"))),
    }
}

fn handle_probe_candidate(
    id: u64,
    candidate: ProbeCandidate,
    config: &FastConnectConfig,
    best: &mut Option<ProbeCandidate>,
    observer: &Observer,
) -> bool {
    let attempt = candidate.attempt;
    let rtt_ms = candidate.rtt.as_millis();
    let hello_ms = candidate.hello.as_millis();
    let local = candidate
        .server
        .local_addr()
        .map(|addr| addr.to_string())
        .unwrap_or_else(|_| "?".into());

    if config.target_met(candidate.rtt) {
        observer(Event::Stage(
            id,
            format!(
                "[fast-connect] Attempt {attempt}/{}: rtt={rtt_ms}ms (hello={hello_ms}ms, local={local}) — target <= {}ms met, locking route",
                config.max_attempts, config.target_rtt_ms
            ),
        ));
        if let Some(prev) = best.take() {
            let _ = prev.server.shutdown(Shutdown::Both);
        }
        *best = Some(candidate);
        return true;
    }

    let improved = match best.as_ref() {
        None => true,
        Some(prev) => !is_candidate_alive(&prev.server) || candidate.rtt < prev.rtt,
    };
    if improved {
        if let Some(prev) = best.take() {
            let _ = prev.server.shutdown(Shutdown::Both);
        }
        *best = Some(candidate);
    } else {
        let _ = candidate.server.shutdown(Shutdown::Both);
    }

    let best_ms = best.as_ref().map(|b| b.rtt.as_millis()).unwrap_or(rtt_ms);
    if config.target_rtt_ms == 0 {
        observer(Event::Stage(
            id,
            format!("[fast-connect] Attempt {attempt}/{}: rtt={rtt_ms}ms (auto, best={best_ms}ms)", config.max_attempts),
        ));
    } else if attempt < config.max_attempts {
        observer(Event::Stage(
            id,
            format!(
                "[fast-connect] Attempt {attempt}/{}: rtt={rtt_ms}ms (hello={hello_ms}ms, local={local}) — above {}ms target, retrying (best={best_ms}ms)",
                config.max_attempts, config.target_rtt_ms
            ),
        ));
    } else {
        observer(Event::Stage(
            id,
            format!(
                "[fast-connect] Attempt {attempt}/{}: rtt={rtt_ms}ms (hello={hello_ms}ms, local={local}) — above {}ms target",
                config.max_attempts, config.target_rtt_ms
            ),
        ));
    }
    false
}

fn serve(
    id: u64,
    mut client: TcpStream,
    target: SocketAddr,
    fast_connect: &FastConnectPolicy,
    sessions: &Sessions,
    stopped: &AtomicBool,
    factory: &ConnectionFactory,
    observer: &Observer,
) -> Result<()> {
    raise_thread_priority();
    let _precision = TimerPrecision::new();
    let mut connection = factory(id)?;
    if stopped.load(Ordering::Acquire) {
        return Ok(());
    }

    let resolved = fast_connect.resolve(target);
    for note in resolved.stage_notes {
        observer(Event::Stage(id, note));
    }

    let mut server = if resolved.config.enabled {
        let Some(selected) = connect_fast_rtt(
            id,
            &mut client,
            target,
            &resolved.config,
            resolved.guard_standalone_exitlag_peer,
            stopped,
            observer,
        )?
        else {
            return Ok(());
        };
        // Synchronize ProxyConnection's handshake state with the key1 exchange
        // already performed on the winning upstream socket: [1,0,0,0] was
        // already written to `client`, `c_key1` was already written to `server`,
        // and `s_key1` remains queued in `to_client_bytes` for `pump()` to flush.
        let proxy = connection.connection();
        proxy
            .on_server_data(&TERA_HANDSHAKE_MARKER)
            .context("Replaying TERA handshake marker after fast-connect")?;
        proxy.to_client_bytes.clear();
        proxy
            .on_client_data(&selected.c_key1)
            .context("Replaying client key1 after fast-connect")?;
        proxy.to_server_bytes.clear();
        proxy
            .on_server_data(&selected.s_key1)
            .context("Replaying server key1 after fast-connect")?;
        observer(Event::Stage(
            id,
            format!(
                "[proxy] Connected upstream {target}; socket peer={}, local={}; completing TERA key2 exchange",
                selected.server.peer_addr()?,
                selected.server.local_addr()?
            ),
        ));
        selected.server
    } else {
        let server = TcpStream::connect_timeout(&target, Duration::from_secs(10))
            .with_context(|| format!("Connecting native upstream {target}"))?;
        observer(Event::Stage(
            id,
            format!(
                "[proxy] Connected upstream {target}; socket peer={}, local={}; waiting for TERA key exchange",
                server.peer_addr()?,
                server.local_addr()?
            ),
        ));
        server
    };
    connection.connected(&server)?;
    for socket in [&client, &server] {
        socket.set_nodelay(true)?;
        socket.set_write_timeout(Some(Duration::from_secs(2)))?;
        // Windows may leave an existing blocking read pending after shutdown
        // through a duplicate socket handle. Cancellation must remain bounded.
        socket.set_read_timeout(Some(Duration::from_millis(100)))?;
    }
    {
        let mut locked = sessions.lock().unwrap();
        if stopped.load(Ordering::Acquire) {
            return Ok(());
        }
        locked.get_mut(&id).context("Session was closed")?.server = Some(server.try_clone()?);
    }
    // Complete fallible cloning before starting either reader.
    let client_input = client.try_clone()?;
    let server_input = server.try_clone()?;
    let (tx, rx) = bounded(QUEUE_CHUNKS);
    let (client_recycle_tx, client_recycle_rx) = bounded(QUEUE_CHUNKS);
    let (server_recycle_tx, server_recycle_rx) = bounded(QUEUE_CHUNKS);
    let wake = tx.clone();
    connection.set_waker(Arc::new(move || {
        let _ = wake.try_send(Input::Wake);
    }));
    let cancelled = Arc::new(AtomicBool::new(false));
    let client_reader = reader(
        client_input,
        false,
        tx.clone(),
        client_recycle_rx,
        cancelled.clone(),
    )
    .context("Starting client socket reader")?;
    let server_reader = match reader(
        server_input,
        true,
        tx,
        server_recycle_rx,
        cancelled.clone(),
    ) {
        Ok(reader) => reader,
        Err(error) => {
            cancelled.store(true, Ordering::Release);
            let _ = client.shutdown(Shutdown::Both);
            let _ = server.shutdown(Shutdown::Both);
            drop(rx);
            let _ = client_reader.join();
            return Err(error).context("Starting server socket reader");
        }
    };
    // A handler or observer panic must return through the same socket/reader
    // cleanup as a normal I/O error, rather than detaching those threads.
    let result = guarded(|| {
        pump(
            id,
            connection.as_mut(),
            &mut client,
            &mut server,
            &rx,
            &client_recycle_tx,
            &server_recycle_tx,
            stopped,
            observer,
        )
    });
    cancelled.store(true, Ordering::Release);
    let _ = client.shutdown(Shutdown::Both);
    let _ = server.shutdown(Shutdown::Both);
    drop(rx); // Release a reader blocked on a full input queue before joining.
    let client_join = client_reader.join();
    let server_join = server_reader.join();
    result?;
    ensure!(
        client_join.is_ok() && server_join.is_ok(),
        "Native socket reader panicked"
    );
    Ok(())
}

fn write_pending(
    connection: &mut ProxyConnection,
    client: &mut TcpStream,
    server: &mut TcpStream,
) -> Result<()> {
    ensure!(
        connection.to_client_bytes.len() <= MAX_OUTPUT_BYTES
            && connection.to_server_bytes.len() <= MAX_OUTPUT_BYTES,
        "Native output exceeds 16 MiB per direction"
    );
    client.write_all(&connection.to_client_bytes)?;
    server.write_all(&connection.to_server_bytes)?;
    connection.clear_and_trim_outputs();
    Ok(())
}

fn pump(
    id: u64,
    handler: &mut dyn ConnectionHandler,
    client: &mut TcpStream,
    server: &mut TcpStream,
    rx: &Receiver<Input>,
    client_recycle: &Sender<Vec<u8>>,
    server_recycle: &Sender<Vec<u8>>,
    stopped: &AtomicBool,
    observer: &Observer,
) -> Result<()> {
    let mut client_ended = false;
    let mut server_ended = false;
    let mut reported = std::collections::HashSet::new();
    let mut last_diag_gen: Option<u64> = None;
    let started = std::time::Instant::now();
    let mut key2_sent: Option<Instant> = None;
    let mut byte_counts = [0u64; 2];
    while !stopped.load(Ordering::Acquire) && !(client_ended && server_ended) {
        // Modules may register hooks/queue startup writes in their constructors,
        // but no mod timer, mailbox or encryption may run before both key pairs.
        // Keep queued writes intact until the wire session can encrypt them.
        let running = handler.connection().state == 2;
        if running && !client_ended && !server_ended {
            handler.tick()?;
        }
        if handler.has_console_logs() {
            forward_console(id, handler, observer);
        }
        let diag_gen = handler.diagnostics_generation();
        if diag_gen.is_none() || diag_gen != last_diag_gen {
            last_diag_gen = diag_gen;
            for error in handler.diagnostics() {
                if reported.len() < 256 && reported.insert(error.clone()) {
                    observer(Event::Diagnostic(id, error));
                }
            }
        }
        if running {
            handler
                .connection()
                .flush_emitted_packets()
                .context("Encrypting queued native module packets after key exchange")?;
        }
        write_pending(handler.connection(), client, server)?;
        let wait = if running {
            handler.wait_duration()
        } else {
            Duration::from_millis(100)
        };
        let message = match rx.recv_timeout(wait) {
            Ok(message) => message,
            Err(crossbeam_channel::RecvTimeoutError::Timeout) => continue,
            Err(_) => break,
        };
        match message {
            Input::Wake => {}
            Input::Bytes(incoming, mut bytes) => {
                byte_counts[usize::from(incoming)] += bytes.len() as u64;
                if handler.connection().state == 2 {
                    handler.before_packet()?;
                }
                let connection = handler.connection();
                let previous = connection.state;
                let byte_len = bytes.len();
                let processed = if incoming {
                    connection.on_server_in_place(&mut bytes).with_context(|| {
                        format!(
                            "Native connection {id}: server stream, phase {previous}, {byte_len} bytes"
                        )
                    })
                } else {
                    connection.on_client_in_place(&mut bytes).with_context(|| {
                        format!(
                            "Native connection {id}: client stream, phase {previous}, {byte_len} bytes"
                        )
                    })
                };
                if bytes.capacity() > 0 && bytes.capacity() <= MAX_RECYCLE_BYTES {
                    bytes.clear();
                    let recycle = if incoming {
                        server_recycle
                    } else {
                        client_recycle
                    };
                    let _ = recycle.try_send(bytes);
                }
                processed?;
                // ProxyConnection drains nested synchronous writes before the
                // outer packet, encrypting in that exact order per direction.
                if previous == 1 && !incoming && !connection.to_server_bytes.is_empty() {
                    key2_sent = Some(Instant::now());
                }
                write_pending(connection, client, server)?;
                if previous != 2 && connection.state == 2 {
                    let key2_note = key2_sent
                        .map(|sent| format!(" (key2 rtt={}ms)", sent.elapsed().as_millis()))
                        .unwrap_or_default();
                    observer(Event::Stage(
                        id,
                        format!(
                            "[protocol] Key exchange complete{key2_note}; native framing and encryption initialized"
                        ),
                    ));
                    for message in handler.running()? {
                        observer(Event::Stage(id, message));
                    }
                    observer(Event::Running(id));
                }
            }
            Input::End(incoming) => {
                observer(Event::Stage(id, format!(
                    "[proxy] {} closed its send stream; phase={}, elapsed={}ms, client_bytes={}, server_bytes={}",
                    if incoming { "Upstream server" } else { "Game client" }, handler.connection().state,
                    started.elapsed().as_millis(), byte_counts[0], byte_counts[1])));
                // Preserve half-close: the peer can still return its final
                // response after receiving EOF, before closing its own side.
                if incoming {
                    server_ended = true;
                    let _ = client.shutdown(Shutdown::Write);
                } else {
                    client_ended = true;
                    let _ = server.shutdown(Shutdown::Write);
                }
            }
            Input::Error(error) => {
                if stopped.load(Ordering::Acquire) {
                    break;
                }
                return Err(error.into());
            }
        }
    }
    Ok(())
}
fn forward_console(id: u64, handler: &mut dyn ConnectionHandler, observer: &Observer) {
    for line in handler.take_console_logs() {
        observer(Event::Console(id, line));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;
    use toolbox_core::{PaddingTable, ProtocolCatalog};
    #[test]
    fn live_console_messages_reach_the_observer_once_with_their_original_level() {
        struct Logging {
            connection: ProxyConnection,
            lines: Vec<crate::console::Line>,
        }
        impl ConnectionHandler for Logging {
            fn connection(&mut self) -> &mut ProxyConnection {
                &mut self.connection
            }
            fn take_console_logs(&mut self) -> Vec<crate::console::Line> {
                std::mem::take(&mut self.lines)
            }
        }
        let line = crate::console::Line {
            level: crate::console::Level::Debug,
            message: "[PR][SPEED] R:1.59".into(),
        };
        let mut handler = Logging {
            connection: connection(),
            lines: vec![line.clone(), line.clone()],
        };
        let events = Arc::new(Mutex::new(Vec::new()));
        let sink = events.clone();
        let observer: Observer = Arc::new(move |event| sink.lock().unwrap().push(event));
        forward_console(7, &mut handler, &observer);
        forward_console(7, &mut handler, &observer);
        assert_eq!(
            *events.lock().unwrap(),
            vec![Event::Console(7, line.clone()), Event::Console(7, line)]
        );
    }

    fn connection() -> ProxyConnection {
        ProxyConnection::new(
            Arc::new(ProtocolCatalog::default()),
            Arc::new(PaddingTable::default()),
            1,
            100,
            0,
            "pc",
            false,
        )
    }

    fn running_connection() -> ProxyConnection {
        let mut connection = connection();
        connection.on_server_data(&[1, 0, 0, 0]).unwrap();
        for _ in 0..2 {
            connection.on_client_data(&[0x11; 128]).unwrap();
            connection.on_server_data(&[0x22; 128]).unwrap();
        }
        connection.to_client_bytes.clear();
        connection.to_server_bytes.clear();
        connection
    }

    struct FaultyHandler {
        connection: ProxyConnection,
        oversized: bool,
    }
    impl ConnectionHandler for FaultyHandler {
        fn connection(&mut self) -> &mut ProxyConnection {
            &mut self.connection
        }
        fn tick(&mut self) -> Result<()> {
            if self.oversized {
                self.connection
                    .to_client_bytes
                    .resize(MAX_OUTPUT_BYTES + 1, 0);
                Ok(())
            } else {
                panic!("intentional handler panic");
            }
        }
    }

    #[test]
    fn callback_panics_release_sessions_and_allow_joined_shutdown() {
        for fault in ["factory", "open", "tick", "closed"] {
            let upstream = TcpListener::bind("127.0.0.1:0").unwrap();
            let (tx, rx) = bounded(4);
            let factory: ConnectionFactory = Arc::new(move |_| {
                if fault == "factory" {
                    panic!("intentional factory panic");
                }
                if fault == "tick" {
                    return Ok(Box::new(FaultyHandler {
                        connection: running_connection(),
                        oversized: false,
                    }));
                }
                Ok(Box::new(connection()))
            });
            let observer: Observer = Arc::new(move |event| {
                if fault == "open" && matches!(event, Event::Open(_)) {
                    panic!("intentional open observer panic");
                }
                if fault == "closed" && matches!(event, Event::Closed(..)) {
                    panic!("intentional close observer panic");
                }
                if !matches!(event, Event::Stage(..)) {
                    tx.send(event).unwrap();
                }
            });
            let mut listener = Listener::bind(
                "127.0.0.1:0".parse().unwrap(),
                upstream.local_addr().unwrap(),
                factory,
                observer,
            )
            .unwrap();
            let address = listener.address();
            let mut client = TcpStream::connect(address).unwrap();
            client
                .set_read_timeout(Some(Duration::from_secs(2)))
                .unwrap();
            if fault == "closed" {
                assert_eq!(
                    rx.recv_timeout(Duration::from_secs(2)).unwrap(),
                    Event::Open(1)
                );
                // Stop closes an otherwise-idle session before invoking the
                // deliberately failing Closed observer.
                listener.stop();
            } else {
                let closed = loop {
                    let event = rx.recv_timeout(Duration::from_secs(2)).unwrap();
                    if matches!(event, Event::Closed(..)) {
                        break event;
                    }
                };
                assert!(
                    matches!(closed,Event::Closed(1,Some(message)) if message.contains("panicked"))
                );
                listener.stop();
            }
            assert_eq!(listener.active_connections(), 0);
            let mut byte = [0];
            assert!(matches!(client.read(&mut byte), Ok(0) | Err(_)));
            TcpListener::bind(address).unwrap();
        }
    }

    #[test]
    fn output_limit_closes_session_before_writing_oversized_bytes() {
        let upstream = TcpListener::bind("127.0.0.1:0").unwrap();
        let (tx, rx) = bounded(4);
        let mut listener = Listener::bind(
            "127.0.0.1:0".parse().unwrap(),
            upstream.local_addr().unwrap(),
            Arc::new(|_| {
                Ok(Box::new(FaultyHandler {
                    connection: running_connection(),
                    oversized: true,
                }))
            }),
            Arc::new(move |event| {
                if !matches!(event, Event::Stage(..)) {
                    tx.send(event).unwrap();
                }
            }),
        )
        .unwrap();
        let mut client = TcpStream::connect(listener.address()).unwrap();
        client
            .set_read_timeout(Some(Duration::from_secs(2)))
            .unwrap();
        assert_eq!(
            rx.recv_timeout(Duration::from_secs(2)).unwrap(),
            Event::Open(1)
        );
        assert!(
            matches!(rx.recv_timeout(Duration::from_secs(2)).unwrap(),Event::Closed(1,Some(message)) if message.contains("16 MiB"))
        );
        let mut byte = [0];
        assert!(matches!(client.read(&mut byte), Ok(0) | Err(_)));
        listener.stop();
        assert_eq!(listener.active_connections(), 0);
    }

    #[test]
    fn saturated_input_reader_unblocks_when_shutdown_drops_its_receiver() {
        let socket = TcpListener::bind("127.0.0.1:0").unwrap();
        let mut writer = TcpStream::connect(socket.local_addr().unwrap()).unwrap();
        writer
            .set_write_timeout(Some(Duration::from_secs(2)))
            .unwrap();
        let (stream, _) = socket.accept().unwrap();
        let control = stream.try_clone().unwrap();
        let (tx, rx) = bounded(1);
        let (_recycle_tx, recycle_rx) = bounded(1);
        let reader =
            reader(stream, false, tx, recycle_rx, Arc::new(AtomicBool::new(false))).unwrap();
        writer.write_all(&vec![0; READ_BYTES * 4]).unwrap();
        let deadline = Instant::now() + Duration::from_secs(2);
        while rx.is_empty() && Instant::now() < deadline {
            thread::yield_now();
        }
        assert_eq!(rx.len(), 1);
        assert!(!reader.is_finished());
        control.shutdown(Shutdown::Both).unwrap();
        drop(rx);
        let started = Instant::now();
        reader.join().unwrap();
        assert!(started.elapsed() < Duration::from_secs(2));
    }

    #[test]
    fn stopping_idle_session_releases_listener_and_all_socket_workers() {
        let upstream = TcpListener::bind("127.0.0.1:0").unwrap();
        let (accepted_tx, accepted_rx) = bounded(1);
        let target = upstream.local_addr().unwrap();
        let upstream_worker = thread::spawn(move || {
            let (mut stream, _) = upstream.accept().unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(2)))
                .unwrap();
            accepted_tx.send(()).unwrap();
            let mut byte = [0];
            assert!(matches!(stream.read(&mut byte), Ok(0) | Err(_)));
        });
        let mut listener = Listener::bind(
            "127.0.0.1:0".parse().unwrap(),
            target,
            Arc::new(|_| Ok(Box::new(connection()))),
            Arc::new(|_| {}),
        )
        .unwrap();
        let address = listener.address();
        let _client = TcpStream::connect(address).unwrap();
        accepted_rx.recv_timeout(Duration::from_secs(2)).unwrap();
        let started = Instant::now();
        listener.stop();
        assert!(started.elapsed() < Duration::from_secs(2));
        assert_eq!(listener.active_connections(), 0);
        upstream_worker.join().unwrap();
        TcpListener::bind(address).unwrap();
    }

    #[test]
    fn fast_connect_retries_slow_upstreams_locks_target_and_preserves_tera_encryption() {
        let upstream = TcpListener::bind("127.0.0.1:0").unwrap();
        let target = upstream.local_addr().unwrap();

        // Simulate 3 sequential connections: 150ms (slow), 130ms (slow), 10ms (meets <= 60ms target).
        let server_worker = thread::spawn(move || {
            let specs: [(u64, u8, u8); 3] = [(150, 0xA1, 0xB1), (130, 0xA2, 0xB2), (10, 0xA3, 0xB3)];
            let mut handlers = Vec::new();
            for (delay_ms, k1_byte, k2_byte) in specs {
                let (mut stream, _) = upstream.accept().unwrap();
                handlers.push(thread::spawn(move || {
                    stream.set_nodelay(true).unwrap();
                    stream
                        .set_read_timeout(Some(Duration::from_secs(4)))
                        .unwrap();
                    stream.write_all(&TERA_HANDSHAKE_MARKER).unwrap();
                    let mut c_key1 = [0u8; 128];
                    stream.read_exact(&mut c_key1).unwrap();
                    thread::sleep(Duration::from_millis(delay_ms));
                    let s_key1 = [k1_byte; 128];
                    stream.write_all(&s_key1).unwrap();

                    // Rejected probes should be closed by the proxy; the winning
                    // connection completes key2 and exchanges an encrypted packet.
                    let mut c_key2 = [0u8; 128];
                    if stream.read_exact(&mut c_key2).is_err() {
                        return false;
                    }
                    let s_key2 = [k2_byte; 128];
                    stream.write_all(&s_key2).unwrap();

                    let mut crypto = toolbox_core::crypto::Session::new(1, 100);
                    crypto.client_keys = [c_key1, c_key2];
                    crypto.server_keys = [s_key1, s_key2];
                    crypto.init();

                    let mut encrypted_req = [0u8; 8];
                    stream.read_exact(&mut encrypted_req).unwrap();
                    crypto.apply_from_client(&mut encrypted_req);
                    assert_eq!(encrypted_req, [8, 0, 1, 0, 0xDE, 0xAD, 0xBE, 0xEF]);

                    let mut encrypted_rep = [8, 0, 2, 0, 0xCA, 0xFE, 0xBA, 0xBE];
                    crypto.apply_to_client(&mut encrypted_rep);
                    stream.write_all(&encrypted_rep).unwrap();
                    true
                }));
            }
            let winners: Vec<bool> = handlers.into_iter().map(|h| h.join().unwrap()).collect();
            assert_eq!(winners, vec![false, false, true]);
        });

        let (tx, rx) = bounded(32);
        let fast_config = FastConnectConfig {
            enabled: true,
            target_rtt_ms: 60,
            max_attempts: 5,
            concurrency: 1,
            settle_ms: 0,
            attempt_timeout_ms: 2000,
            max_total_ms: 6000,
        };
        let mut listener = Listener::bind_with_fast_connect(
            "127.0.0.1:0".parse().unwrap(),
            target,
            fast_config,
            Arc::new(|_| Ok(Box::new(connection()))),
            Arc::new(move |event| {
                let _ = tx.send(event);
            }),
        )
        .unwrap();

        let mut client = TcpStream::connect(listener.address()).unwrap();
        client.set_nodelay(true).unwrap();
        client
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();

        let mut hello = [0u8; 4];
        client.read_exact(&mut hello).unwrap();
        assert_eq!(hello, TERA_HANDSHAKE_MARKER);

        let c_key1 = [0x11; 128];
        client.write_all(&c_key1).unwrap();
        let mut s_key1 = [0u8; 128];
        client.read_exact(&mut s_key1).unwrap();
        // Must have selected attempt #3 (the fast 10ms route).
        assert_eq!(s_key1, [0xA3; 128]);

        let c_key2 = [0x22; 128];
        client.write_all(&c_key2).unwrap();
        let mut s_key2 = [0u8; 128];
        client.read_exact(&mut s_key2).unwrap();
        assert_eq!(s_key2, [0xB3; 128]);

        let mut crypto = toolbox_core::crypto::Session::new(1, 100);
        crypto.client_keys = [c_key1, c_key2];
        crypto.server_keys = [s_key1, s_key2];
        crypto.init();

        let mut req = [8, 0, 1, 0, 0xDE, 0xAD, 0xBE, 0xEF];
        crypto.apply_to_server(&mut req);
        client.write_all(&req).unwrap();

        let mut rep = [0u8; 8];
        client.read_exact(&mut rep).unwrap();
        crypto.apply_from_server(&mut rep);
        assert_eq!(rep, [8, 0, 2, 0, 0xCA, 0xFE, 0xBA, 0xBE]);

        let mut saw_running = false;
        let deadline = Instant::now() + Duration::from_secs(2);
        while Instant::now() < deadline {
            if let Ok(event) = rx.recv_timeout(Duration::from_millis(50)) {
                if matches!(event, Event::Running(1)) {
                    saw_running = true;
                    break;
                }
            }
        }
        assert!(saw_running, "Expected Event::Running after key2 exchange");

        drop(client);
        server_worker.join().unwrap();
        listener.stop();
        assert_eq!(listener.active_connections(), 0);
    }

    #[test]
    fn fast_connect_falls_back_to_fastest_live_candidate_when_none_meet_target() {
        let upstream = TcpListener::bind("127.0.0.1:0").unwrap();
        let target = upstream.local_addr().unwrap();

        // All 3 exceed target (30ms), so attempt #2 (75ms) must win over 160ms and 180ms.
        let server_worker = thread::spawn(move || {
            let specs: [(u64, u8, u8); 3] = [(160, 0xC1, 0xD1), (75, 0xC2, 0xD2), (180, 0xC3, 0xD3)];
            let mut handlers = Vec::new();
            for (delay_ms, k1_byte, k2_byte) in specs {
                let (mut stream, _) = upstream.accept().unwrap();
                handlers.push(thread::spawn(move || {
                    stream.set_nodelay(true).unwrap();
                    stream
                        .set_read_timeout(Some(Duration::from_secs(4)))
                        .unwrap();
                    stream.write_all(&TERA_HANDSHAKE_MARKER).unwrap();
                    let mut c_key1 = [0u8; 128];
                    stream.read_exact(&mut c_key1).unwrap();
                    thread::sleep(Duration::from_millis(delay_ms));
                    stream.write_all(&[k1_byte; 128]).unwrap();

                    let mut c_key2 = [0u8; 128];
                    if stream.read_exact(&mut c_key2).is_err() {
                        return false;
                    }
                    stream.write_all(&[k2_byte; 128]).unwrap();
                    true
                }));
            }
            let winners: Vec<bool> = handlers.into_iter().map(|h| h.join().unwrap()).collect();
            assert_eq!(winners, vec![false, true, false]);
        });

        let fast_config = FastConnectConfig {
            enabled: true,
            target_rtt_ms: 30,
            max_attempts: 3,
            concurrency: 1,
            settle_ms: 0,
            attempt_timeout_ms: 2000,
            max_total_ms: 6000,
        };
        let mut listener = Listener::bind_with_fast_connect(
            "127.0.0.1:0".parse().unwrap(),
            target,
            fast_config,
            Arc::new(|_| Ok(Box::new(connection()))),
            Arc::new(|_| {}),
        )
        .unwrap();

        let mut client = TcpStream::connect(listener.address()).unwrap();
        client.set_nodelay(true).unwrap();
        client
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();

        let mut hello = [0u8; 4];
        client.read_exact(&mut hello).unwrap();
        assert_eq!(hello, TERA_HANDSHAKE_MARKER);
        client.write_all(&[0x33; 128]).unwrap();

        let mut s_key1 = [0u8; 128];
        client.read_exact(&mut s_key1).unwrap();
        assert_eq!(s_key1, [0xC2; 128]);

        client.write_all(&[0x44; 128]).unwrap();
        let mut s_key2 = [0u8; 128];
        client.read_exact(&mut s_key2).unwrap();
        assert_eq!(s_key2, [0xD2; 128]);

        drop(client);
        server_worker.join().unwrap();
        listener.stop();
    }

    #[test]
    fn fast_connect_config_file_loading_and_sanitization() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("fast-connect.json");

        // Missing file -> defaults with no warning.
        let (cfg, warn) = FastConnectConfig::load_or_default(&path);
        assert_eq!(cfg, FastConnectConfig::default());
        assert!(warn.is_none());

        // Custom file with out-of-range values gets clamped cleanly.
        std::fs::write(
            &path,
            r#"{"enabled":true,"targetRttMs":155,"maxAttempts":99,"concurrency":99,"settleMs":9999,"attemptTimeoutMs":50,"maxTotalMs":99999}"#,
        )
        .unwrap();
        let (cfg, warn) = FastConnectConfig::load_or_default(&path);
        assert!(warn.is_none());
        assert!(cfg.enabled);
        assert_eq!(cfg.target_rtt_ms, 155);
        assert_eq!(cfg.max_attempts, 30);
        assert_eq!(cfg.concurrency, 4);
        assert_eq!(cfg.settle_ms, 2000);
        assert_eq!(cfg.attempt_timeout_ms, 200);
        assert_eq!(cfg.max_total_ms, 25_000);

        // Invalid JSON -> safe defaults + warning message.
        std::fs::write(&path, b"{not valid json").unwrap();
        let (cfg, warn) = FastConnectConfig::load_or_default(&path);
        assert_eq!(cfg, FastConnectConfig::default());
        assert!(warn.is_some());
    }

    #[test]
    fn fast_connect_parallel_wave_selects_fast_candidate_and_cancels_slow_peers() {
        let upstream = TcpListener::bind("127.0.0.1:0").unwrap();
        let target = upstream.local_addr().unwrap();

        // Attempt 1 (solo): 140ms (slow -> triggers wave 2 of 3).
        // Wave 2 (3 parallel): 220ms, 10ms (fast winner!), 240ms.
        let server_worker = thread::spawn(move || {
            let specs: [(u64, u8, u8); 4] = [
                (140, 0xE1, 0xF1),
                (220, 0xE2, 0xF2),
                (10, 0xE3, 0xF3),
                (240, 0xE4, 0xF4),
            ];
            let mut handlers = Vec::new();
            for (delay_ms, k1_byte, k2_byte) in specs {
                let (mut stream, _) = upstream.accept().unwrap();
                handlers.push(thread::spawn(move || {
                    stream.set_nodelay(true).unwrap();
                    stream
                        .set_read_timeout(Some(Duration::from_secs(4)))
                        .unwrap();
                    if stream.write_all(&TERA_HANDSHAKE_MARKER).is_err() {
                        return false;
                    }
                    let mut c_key1 = [0u8; 128];
                    if stream.read_exact(&mut c_key1).is_err() {
                        return false;
                    }
                    thread::sleep(Duration::from_millis(delay_ms));
                    if stream.write_all(&[k1_byte; 128]).is_err() {
                        return false;
                    }
                    let mut c_key2 = [0u8; 128];
                    if stream.read_exact(&mut c_key2).is_err() {
                        return false;
                    }
                    stream.write_all(&[k2_byte; 128]).unwrap();
                    true
                }));
            }
            let winners: Vec<bool> = handlers.into_iter().map(|h| h.join().unwrap()).collect();
            assert_eq!(winners, vec![false, false, true, false]);
        });

        let fast_config = FastConnectConfig {
            enabled: true,
            target_rtt_ms: 60,
            max_attempts: 6,
            concurrency: 3,
            settle_ms: 50,
            attempt_timeout_ms: 2000,
            max_total_ms: 6000,
        };
        let mut listener = Listener::bind_with_fast_connect(
            "127.0.0.1:0".parse().unwrap(),
            target,
            fast_config,
            Arc::new(|_| Ok(Box::new(connection()))),
            Arc::new(|_| {}),
        )
        .unwrap();

        let mut client = TcpStream::connect(listener.address()).unwrap();
        client.set_nodelay(true).unwrap();
        client
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();

        let mut hello = [0u8; 4];
        client.read_exact(&mut hello).unwrap();
        client.write_all(&[0x55; 128]).unwrap();

        let mut s_key1 = [0u8; 128];
        client.read_exact(&mut s_key1).unwrap();
        assert_eq!(s_key1, [0xE3; 128]);

        client.write_all(&[0x66; 128]).unwrap();
        let mut s_key2 = [0u8; 128];
        client.read_exact(&mut s_key2).unwrap();
        assert_eq!(s_key2, [0xF3; 128]);

        drop(client);
        server_worker.join().unwrap();
        listener.stop();
    }

    #[test]
    fn fast_connect_route_classifier_separates_launcher_exitlag_from_standalone_exitlag_app() {
        use crate::tcp_stats::RouteEnvironment;
        let launcher_loopback: SocketAddr = "127.0.0.1:37694".parse().unwrap();
        let exitlag_loopback: SocketAddr = "127.0.0.1:46047".parse().unwrap();
        let virtual_launcher_ip: SocketAddr = "1.2.3.5:7701".parse().unwrap();
        let direct_asura_ip: SocketAddr = "103.109.101.234:7801".parse().unwrap();

        // 1. Launcher ExitLag loopback listener -> ENABLE even if standalone ExitLag.exe is idle in tray.
        let decision = decide_fast_connect(
            "Asura (ExitLag)",
            launcher_loopback,
            &RouteEnvironment {
                target_listener_owner: Some("launcher.exe".into()),
                exitlag_app_running: true,
                launcher_exitlag_active: true,
            },
        );
        assert!(matches!(
            decision,
            FastConnectRoute::Enable {
                guard_standalone_exitlag_peer: true,
                ..
            }
        ));

        // 2. Standalone ExitLag app loopback listener -> BYPASS.
        let decision = decide_fast_connect(
            "Asura (ExitLag)",
            exitlag_loopback,
            &RouteEnvironment {
                target_listener_owner: Some("ExitLag.exe".into()),
                exitlag_app_running: true,
                launcher_exitlag_active: false,
            },
        );
        assert!(matches!(decision, FastConnectRoute::Bypass { .. }));

        // 3. Standalone ExitLag app active on real Asura IP -> BYPASS.
        let decision = decide_fast_connect(
            "Asura",
            direct_asura_ip,
            &RouteEnvironment {
                target_listener_owner: None,
                exitlag_app_running: true,
                launcher_exitlag_active: false,
            },
        );
        assert!(matches!(decision, FastConnectRoute::Bypass { .. }));

        // 4. Standalone ExitLag app active with Launcher ExitLag OFF, even if server is named ExitLag -> BYPASS.
        let decision = decide_fast_connect(
            "Asura (ExitLag)",
            virtual_launcher_ip,
            &RouteEnvironment {
                target_listener_owner: None,
                exitlag_app_running: true,
                launcher_exitlag_active: false,
            },
        );
        assert!(matches!(decision, FastConnectRoute::Bypass { .. }));

        // 5. Launcher ExitLag via 1.2.3.5:7701 when standalone ExitLag.exe is closed -> ENABLE.
        let decision = decide_fast_connect(
            "Asura (ExitLag)",
            virtual_launcher_ip,
            &RouteEnvironment {
                target_listener_owner: None,
                exitlag_app_running: false,
                launcher_exitlag_active: false,
            },
        );
        assert!(matches!(
            decision,
            FastConnectRoute::Enable {
                guard_standalone_exitlag_peer: true,
                ..
            }
        ));

        // 6. Both ExitLag.exe in tray AND Launcher ExitLag active on "Asura (ExitLag)" -> ENABLE with Attempt-1 peer guard.
        let decision = decide_fast_connect(
            "Asura (ExitLag)",
            virtual_launcher_ip,
            &RouteEnvironment {
                target_listener_owner: None,
                exitlag_app_running: true,
                launcher_exitlag_active: true,
            },
        );
        assert!(matches!(
            decision,
            FastConnectRoute::Enable {
                guard_standalone_exitlag_peer: true,
                ..
            }
        ));

        // 7. Direct non-ExitLag route ("Asura") without any ExitLag -> BYPASS.
        let decision = decide_fast_connect(
            "Asura",
            direct_asura_ip,
            &RouteEnvironment {
                target_listener_owner: None,
                exitlag_app_running: false,
                launcher_exitlag_active: false,
            },
        );
        assert!(matches!(decision, FastConnectRoute::Bypass { .. }));
    }
}
