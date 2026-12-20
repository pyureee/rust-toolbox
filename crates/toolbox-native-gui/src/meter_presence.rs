//! Publisher for the launcher's selected Shinra network session. Only the
//! worker touches Discord's local pipe.
use serde_json::{json, Value};
use std::{
    collections::VecDeque,
    io::{self, Read, Write},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

const CLIENT_ID: &str = "448196693964488715";
const MAX_PAYLOAD: usize = 64 * 1024;
const WAIT_FOR_RESPONSE: Duration = Duration::from_secs(5);
const SEND_INTERVAL: Duration = Duration::from_secs(1);

/// Meter shutdown explicitly stops publication. Auto-hide and launcher
/// visibility do not affect a running meter's connection.
pub struct MeterRunning(pub bool);
impl gpui::Global for MeterRunning {}

#[derive(Default)]
struct Shared {
    desired: Mutex<Option<Arc<Value>>>,
    stop: AtomicBool,
}

pub struct Presence {
    shared: Arc<Shared>,
    worker: Option<JoinHandle<()>>,
}

impl Default for Presence {
    fn default() -> Self {
        let shared = Arc::new(Shared::default());
        #[cfg(feature = "memory-profile")]
        toolbox_native::memory_profile::register(&shared);
        Self { shared, worker: None }
    }
}

#[cfg(feature = "memory-profile")]
impl toolbox_native::memory_profile::Source for Shared {
    fn memory_stats(&self) -> Value {
        use toolbox_native::memory_profile::{json_heap, ByteEstimate};
        let activity = self.desired.lock().unwrap();
        let mut bytes = ByteEstimate::exact(16 + std::mem::size_of::<Self>());
        if let Some(activity) = activity.as_deref() {
            bytes.add(ByteEstimate::exact(16 + std::mem::size_of::<Value>()));
            bytes.add(json_heap(activity));
        }
        json!({"kind":"discord_presence","has_activity":activity.is_some(),"estimated_heap":bytes.json(),
            "limits":"Shared activity only. Worker buffers and Windows pipe resources are excluded."})
    }
}

impl Presence {
    pub fn update(&mut self, activity: Option<Value>) {
        let active = activity.is_some();
        let mut desired = self.shared.desired.lock().unwrap();
        if desired.as_deref() == activity.as_ref() {
            return;
        }
        *desired = activity.map(Arc::new);
        drop(desired);
        if let Some(worker) = &self.worker {
            worker.thread().unpark();
        } else if active {
            let shared = self.shared.clone();
            self.worker = thread::Builder::new()
                .name("shinra-presence".into())
                .spawn(move || run(shared))
                .ok();
            if self.worker.is_none() {
                *self.shared.desired.lock().unwrap() = None;
            }
        }
    }
}

impl Drop for Presence {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::Release);
        if let Some(worker) = self.worker.take() {
            worker.thread().unpark();
            let _ = worker.join();
        }
    }
}

struct Pending {
    nonce: String,
    sent_at: Instant,
    activity: Option<Arc<Value>>,
}

struct Peer {
    opened: Instant,
    ready: bool,
    input: Vec<u8>,
    output: VecDeque<Vec<u8>>,
    output_offset: usize,
    confirmed: Option<Arc<Value>>,
    pending: Option<Pending>,
    last_attempt: Option<Instant>,
    nonce: u64,
}

impl Peer {
    fn new(now: Instant) -> Self {
        Self {
            opened: now,
            ready: false,
            input: Vec::new(),
            output: VecDeque::from([json_frame(0, &json!({"v":1,"client_id":CLIENT_ID}))]),
            output_offset: 0,
            confirmed: None,
            pending: None,
            last_attempt: None,
            nonce: 0,
        }
    }

    fn receives(&mut self, bytes: &[u8]) -> io::Result<()> {
        self.input.extend_from_slice(bytes);
        let mut consumed = 0;
        while self.input.len() - consumed >= 8 {
            let frame = &self.input[consumed..];
            let opcode = u32::from_le_bytes(frame[..4].try_into().unwrap());
            let len = u32::from_le_bytes(frame[4..8].try_into().unwrap()) as usize;
            if len > MAX_PAYLOAD {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "Oversized Discord frame",
                ));
            }
            if frame.len() < 8 + len {
                break;
            }
            let payload = &frame[8..8 + len];
            match opcode {
                1 => {
                    let response: Value = serde_json::from_slice(payload)?;
                    if response["evt"] == "READY" {
                        self.ready = true;
                    }
                    if let Some(pending) = self
                        .pending
                        .as_ref()
                        .filter(|p| response["nonce"] == p.nonce)
                    {
                        if response["evt"] == "ERROR" {
                            let failed_to_clear = pending.activity.is_none();
                            self.pending = None;
                            if failed_to_clear {
                                return Err(io::Error::other("Discord rejected activity clear"));
                            }
                        } else if response["cmd"] == "SET_ACTIVITY" {
                            self.confirmed = self.pending.take().unwrap().activity;
                        }
                    }
                }
                2 => {
                    return Err(io::Error::new(
                        io::ErrorKind::ConnectionAborted,
                        "Discord closed the pipe",
                    ))
                }
                3 => {
                    if self.output.len() >= 16 {
                        return Err(io::Error::new(
                            io::ErrorKind::InvalidData,
                            "Too many Discord control frames",
                        ));
                    }
                    self.output.push_back(frame_bytes(4, payload));
                }
                _ => {}
            }
            consumed += 8 + len;
        }
        self.input.drain(..consumed);
        Ok(())
    }

    fn queue_update(&mut self, desired: Option<Arc<Value>>, now: Instant) -> io::Result<()> {
        if !self.ready {
            if now.duration_since(self.opened) >= WAIT_FOR_RESPONSE {
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "Discord did not send READY",
                ));
            }
            return Ok(());
        }
        // A clear supersedes a pending publication. Complete any partial
        // write before the clear to keep byte-mode framing synchronized.
        let clearing = desired.is_none()
            && (self.confirmed.is_some()
                || self.pending.as_ref().is_some_and(|p| p.activity.is_some()));
        if let Some(pending) = &self.pending {
            if !clearing || pending.activity.is_none() {
                if now.duration_since(pending.sent_at) >= WAIT_FOR_RESPONSE {
                    return Err(io::Error::new(
                        io::ErrorKind::TimedOut,
                        "Discord did not confirm activity",
                    ));
                }
                return Ok(());
            }
        }
        if !clearing
            && (desired == self.confirmed
                || self
                    .last_attempt
                    .is_some_and(|last| now.duration_since(last) < SEND_INTERVAL))
        {
            return Ok(());
        }
        let nonce = self.nonce.to_string();
        self.nonce = self.nonce.wrapping_add(1);
        let body = json!({"cmd":"SET_ACTIVITY","args":{"pid":std::process::id(),"activity":desired.as_deref()},"nonce":nonce});
        self.output.push_back(json_frame(1, &body));
        self.pending = Some(Pending {
            nonce,
            sent_at: now,
            activity: desired,
        });
        self.last_attempt = Some(now);
        Ok(())
    }

    fn write_pending(&mut self, pipe: &mut impl Write) -> io::Result<()> {
        while let Some(frame) = self.output.front() {
            match pipe.write(&frame[self.output_offset..]) {
                Ok(0) => break,
                Ok(written) => {
                    self.output_offset += written;
                    if self.output_offset == frame.len() {
                        self.output.pop_front();
                        self.output_offset = 0;
                    }
                }
                Err(err) if err.kind() == io::ErrorKind::WouldBlock => break,
                Err(err) => return Err(err),
            }
        }
        Ok(())
    }

    fn poll(
        &mut self,
        pipe: &mut (impl Read + Write),
        desired: Option<Arc<Value>>,
        now: Instant,
    ) -> io::Result<bool> {
        // Bounded reads keep shutdown and preference changes responsive.
        let mut buffer = [0; 8192];
        match pipe.read(&mut buffer) {
            Ok(0) => {
                return Err(io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    "Discord pipe ended",
                ))
            }
            Ok(count) => self.receives(&buffer[..count])?,
            Err(err) if err.kind() == io::ErrorKind::WouldBlock => {}
            Err(err) => return Err(err),
        }
        let none = desired.is_none();
        self.queue_update(desired, now)?;
        self.write_pending(pipe)?;
        Ok(!(none && self.confirmed.is_none() && self.pending.is_none()))
    }
}

fn frame_bytes(opcode: u32, body: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(body.len() + 8);
    out.extend(opcode.to_le_bytes());
    out.extend((body.len() as u32).to_le_bytes());
    out.extend(body);
    out
}

fn json_frame(opcode: u32, body: &Value) -> Vec<u8> {
    frame_bytes(
        opcode,
        &serde_json::to_vec(body).expect("Discord activity contains valid JSON"),
    )
}

#[cfg(windows)]
struct DiscordPipe(std::fs::File);

#[cfg(windows)]
impl Read for DiscordPipe {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        use std::os::windows::io::AsRawHandle;
        use std::ptr::null_mut;
        use windows_sys::Win32::System::Pipes::PeekNamedPipe;
        let mut available = 0;
        if unsafe {
            PeekNamedPipe(
                self.0.as_raw_handle() as _,
                null_mut(),
                0,
                null_mut(),
                &mut available,
                null_mut(),
            )
        } == 0
        {
            return Err(io::Error::last_os_error());
        }
        // A nonblocking Windows File can return Ok(0) for a live empty
        // pipe. Peek distinguishes that condition from a disconnected peer.
        if available == 0 {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        let length = buf.len().min(available as usize);
        self.0.read(&mut buf[..length])
    }
}

#[cfg(windows)]
impl Write for DiscordPipe {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.0.write(buf)
    }
    fn flush(&mut self) -> io::Result<()> {
        self.0.flush()
    }
}

#[cfg(windows)]
fn open_pipe(path: &str) -> io::Result<DiscordPipe> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::System::Pipes::{SetNamedPipeHandleState, PIPE_NOWAIT};
    let pipe = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(path)?;
    // Discord IPC is local and carries small frames. Nonblocking byte reads
    // and writes let the worker finish even when the peer stops responding.
    if unsafe {
        SetNamedPipeHandleState(
            pipe.as_raw_handle() as _,
            &PIPE_NOWAIT,
            std::ptr::null(),
            std::ptr::null(),
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    Ok(DiscordPipe(pipe))
}

fn run(shared: Arc<Shared>) {
    #[cfg(windows)]
    run_with_pipes(shared, || {
        (0..10).find_map(|index| open_pipe(&format!(r"\\.\pipe\discord-ipc-{index}")).ok())
    });
    #[cfg(not(windows))]
    let _ = shared;
}

#[cfg(any(windows, test))]
fn run_with_pipes<P: Read + Write>(shared: Arc<Shared>, mut connect: impl FnMut() -> Option<P>) {
    let mut connection: Option<(P, Peer)> = None;
    let mut retry = Instant::now();
    let mut shutdown_deadline = None;
    loop {
        let now = Instant::now();
        let stopping = shared.stop.load(Ordering::Acquire);
        let desired = if stopping {
            let deadline = shutdown_deadline.get_or_insert(now + Duration::from_millis(400));
            if now >= *deadline || connection.is_none() {
                break;
            }
            None
        } else {
            shared.desired.lock().unwrap().clone()
        };
        if connection.is_none() && desired.is_some() && now >= retry {
            connection = connect().map(|pipe| (pipe, Peer::new(now)));
            retry = now + WAIT_FOR_RESPONSE;
        }
        if let Some((pipe, peer)) = &mut connection {
            let result = peer.poll(pipe, desired.clone(), now);
            match result {
                Ok(true) => {}
                Ok(false) => {
                    connection = None;
                    retry = now;
                }
                Err(_) => {
                    connection = None;
                    retry = now + SEND_INTERVAL;
                }
            }
        } else if desired.is_none() {
            retry = now;
        }
        if connection.is_some() {
            thread::park_timeout(Duration::from_millis(50));
        } else if stopping {
            break;
        } else if desired.is_some() {
            thread::park_timeout(retry.saturating_duration_since(Instant::now()));
        } else {
            thread::park();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct FakePipe {
        incoming: VecDeque<Vec<u8>>,
        written: Vec<u8>,
        write_budget: Option<usize>,
    }

    impl FakePipe {
        fn send(&mut self, frame: Vec<u8>) {
            self.incoming.push_back(frame);
        }

        fn frame(&mut self) -> (u32, Vec<u8>) {
            let op = u32::from_le_bytes(self.written[..4].try_into().unwrap());
            let len = u32::from_le_bytes(self.written[4..8].try_into().unwrap()) as usize;
            let bytes: Vec<u8> = self.written.drain(..8 + len).collect();
            (op, bytes[8..].to_vec())
        }

        fn json(&mut self, op: u32) -> Value {
            let (actual, payload) = self.frame();
            assert_eq!(actual, op);
            serde_json::from_slice(&payload).unwrap()
        }
    }

    impl Read for FakePipe {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            let Some(bytes) = self.incoming.pop_front() else {
                return Err(io::ErrorKind::WouldBlock.into());
            };
            assert!(bytes.len() <= buf.len());
            buf[..bytes.len()].copy_from_slice(&bytes);
            Ok(bytes.len())
        }
    }

    impl Write for FakePipe {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            let count = self
                .write_budget
                .map_or(bytes.len(), |n| n.min(bytes.len()));
            if let Some(n) = &mut self.write_budget {
                *n -= count;
            }
            self.written.extend_from_slice(&bytes[..count]);
            Ok(count)
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    fn ack(request: &Value, error: bool) -> Vec<u8> {
        json_frame(
            1,
            &json!({"cmd":"SET_ACTIVITY","nonce":request["nonce"],"evt":if error {Some("ERROR")} else {None}}),
        )
    }

    #[test]
    fn discord_split_frames_ack_error_and_retry_then_reconnect() {
        let now = Instant::now();
        let desired = Some(Arc::new(json!({"details":"Idle"})));
        let mut pipe = FakePipe::default();
        let mut peer = Peer::new(now);
        assert!(peer.poll(&mut pipe, desired.clone(), now).unwrap());
        assert_eq!(pipe.json(0), json!({"v":1,"client_id":CLIENT_ID}));
        let ready = json_frame(1, &json!({"cmd":"DISPATCH","evt":"READY"}));
        for piece in [&ready[..3], &ready[3..9]] {
            pipe.send(piece.to_vec());
            peer.poll(&mut pipe, desired.clone(), now).unwrap();
            assert!(pipe.written.is_empty());
        }
        // A ping can arrive with the tail of another frame in the same read.
        let mut frames = ready[9..].to_vec();
        frames.extend(frame_bytes(3, &[0, 1, 2, 3]));
        pipe.send(frames);
        pipe.write_budget = Some(5);
        peer.poll(&mut pipe, desired.clone(), now).unwrap();
        assert_eq!(pipe.written.len(), 5);
        pipe.write_budget = None;
        peer.poll(&mut pipe, desired.clone(), now).unwrap();
        assert_eq!(pipe.frame(), (4, vec![0, 1, 2, 3]));
        let publish = pipe.json(1);
        assert_eq!(publish["args"]["activity"], *desired.as_deref().unwrap());
        assert!(peer.confirmed.is_none());
        pipe.send(ack(&publish, true));
        peer.poll(&mut pipe, desired.clone(), now).unwrap();
        assert!(pipe.written.is_empty());
        assert!(peer.confirmed.is_none());
        peer.poll(&mut pipe, desired.clone(), now + SEND_INTERVAL)
            .unwrap();
        let retry = pipe.json(1);
        assert_ne!(retry["nonce"], publish["nonce"]);
        pipe.send(ack(&retry, false));
        peer.poll(&mut pipe, desired.clone(), now + SEND_INTERVAL)
            .unwrap();
        assert_eq!(peer.confirmed, desired);
        peer.poll(&mut pipe, desired.clone(), now + SEND_INTERVAL * 2)
            .unwrap();
        assert!(pipe.written.is_empty());
        pipe.send(json_frame(2, &json!({"code":1000})));
        assert!(peer
            .poll(&mut pipe, desired.clone(), now + SEND_INTERVAL * 2)
            .is_err());
        let now = now + SEND_INTERVAL * 3;
        let mut peer = Peer::new(now);
        pipe.send(ready);
        peer.poll(&mut pipe, desired.clone(), now).unwrap();
        assert_eq!(pipe.json(0)["client_id"], CLIENT_ID);
        let replay = pipe.json(1);
        assert_eq!(replay["args"]["activity"], retry["args"]["activity"]);
        pipe.send(ack(&replay, false));
        peer.poll(&mut pipe, desired, now + SEND_INTERVAL).unwrap();
        assert!(pipe.written.is_empty());
    }

    #[test]
    fn discord_clear_preempts_waiting_publish_and_ignores_stale_ack() {
        let now = Instant::now();
        let mut pipe = FakePipe::default();
        let mut peer = Peer::new(now);
        pipe.send(json_frame(1, &json!({"evt":"READY"})));
        peer.poll(&mut pipe, Some(Arc::new(json!({"details":"Solo"}))), now)
            .unwrap();
        pipe.json(0);
        let publish = pipe.json(1);
        assert!(peer.poll(&mut pipe, None, now).unwrap());
        let clear = pipe.json(1);
        assert_eq!(clear["cmd"], "SET_ACTIVITY");
        assert_eq!(clear["args"]["activity"], Value::Null);
        assert_ne!(clear["nonce"], publish["nonce"]);
        pipe.send(ack(&publish, false));
        assert!(peer.poll(&mut pipe, None, now).unwrap());
        assert!(peer.confirmed.is_none());
        pipe.send(ack(&clear, false));
        assert!(!peer.poll(&mut pipe, None, now).unwrap());
        assert!(pipe.written.is_empty());
    }

    #[test]
    fn discord_worker_shutdown_does_not_wait_on_unresponsive_pipe() {
        let shared = Arc::new(Shared::default());
        *shared.desired.lock().unwrap() = Some(Arc::new(json!({"details":"Idle"})));
        let (start, connected) = std::sync::mpsc::channel();
        let worker = {
            let shared = shared.clone();
            thread::spawn(move || {
                run_with_pipes(shared, || {
                    start.send(()).ok();
                    Some(FakePipe {
                        write_budget: Some(0),
                        ..Default::default()
                    })
                })
            })
        };
        connected.recv_timeout(Duration::from_secs(2)).unwrap();
        let now = Instant::now();
        drop(Presence {
            shared,
            worker: Some(worker),
        });
        assert!(now.elapsed() < Duration::from_secs(2));
    }

    #[cfg(windows)]
    #[test]
    fn discord_frames_round_trip_on_isolated_windows_pipe() {
        use std::os::windows::io::FromRawHandle;
        use windows_sys::Win32::{
            Foundation::INVALID_HANDLE_VALUE,
            Storage::FileSystem::PIPE_ACCESS_DUPLEX,
            System::Pipes::{CreateNamedPipeW, PIPE_NOWAIT, PIPE_REJECT_REMOTE_CLIENTS},
        };

        // Use a unique name outside Discord's pipe namespace.
        let name = format!(r"\\.\pipe\rust-toolbox-rpc-test-{}", std::process::id());
        let wide: Vec<_> = name.encode_utf16().chain(Some(0)).collect();
        let raw = unsafe {
            CreateNamedPipeW(
                wide.as_ptr(),
                PIPE_ACCESS_DUPLEX,
                PIPE_NOWAIT | PIPE_REJECT_REMOTE_CLIENTS,
                1,
                4096,
                4096,
                1000,
                std::ptr::null(),
            )
        };
        assert_ne!(raw, INVALID_HANDLE_VALUE, "{}", io::Error::last_os_error());
        let mut server = unsafe { std::fs::File::from_raw_handle(raw as _) };
        let mut client = open_pipe(&name).unwrap();
        let now = Instant::now();
        let mut peer = Peer::new(now);
        let desired = Some(Arc::new(json!({"details":"Idle"})));
        let receive = |server: &mut std::fs::File, opcode: u32| {
            let mut header = [0u8; 8];
            server.read_exact(&mut header).unwrap();
            assert_eq!(u32::from_le_bytes(header[..4].try_into().unwrap()), opcode);
            let mut bytes = vec![0; u32::from_le_bytes(header[4..].try_into().unwrap()) as usize];
            server.read_exact(&mut bytes).unwrap();
            serde_json::from_slice::<Value>(&bytes).unwrap()
        };
        peer.poll(&mut client, desired.clone(), now).unwrap();
        assert_eq!(receive(&mut server, 0)["client_id"], CLIENT_ID);
        server
            .write_all(&json_frame(1, &json!({"evt":"READY"})))
            .unwrap();
        peer.poll(&mut client, desired.clone(), now).unwrap();
        let publish = receive(&mut server, 1);
        assert_eq!(publish["args"]["activity"]["details"], "Idle");
        server.write_all(&ack(&publish, false)).unwrap();
        peer.poll(&mut client, desired, now).unwrap();
        peer.poll(&mut client, None, now).unwrap();
        let clear = receive(&mut server, 1);
        assert!(clear["args"]["activity"].is_null());
        server.write_all(&ack(&clear, false)).unwrap();
        assert!(!peer.poll(&mut client, None, now).unwrap());
    }
}
