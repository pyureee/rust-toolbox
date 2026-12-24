//! Requests of downloaded mods to servers on the internet. One thread does them all; it starts
//! with the first request.
use anyhow::{ensure, Context, Result};
use std::{
    sync::{Arc, Mutex, OnceLock, Weak},
    thread,
    time::Duration,
};
use tokio::sync::{mpsc, Notify};
use toolbox_plugin::{
    transport::Wake,
    web::{Answer, Reply, Request, Web},
};

/// So many requests at once; others wait.
const AT_ONCE: usize = 16;
const WAITING: usize = 128;

type Outcome = std::result::Result<Answer, String>;
/// Where the answer goes.
struct Slot(Mutex<Option<Outcome>>);
struct Job {
    request: Request,
    slot: Weak<Slot>,
    wake: Option<Wake>,
    /// Nobody wants the answer anymore.
    dropped: Arc<Notify>,
}
struct Internet(OnceLock<std::result::Result<mpsc::Sender<Job>, String>>);
struct Pending(Arc<Slot>, Arc<Notify>);
impl Reply for Pending {
    fn poll(&self) -> Option<Outcome> {
        self.0 .0.lock().unwrap().take()
    }
}
impl Drop for Pending {
    fn drop(&mut self) {
        self.1.notify_one();
    }
}

pub fn internet() -> Arc<dyn Web> {
    static INTERNET: OnceLock<Arc<Internet>> = OnceLock::new();
    INTERNET.get_or_init(|| Arc::new(Internet(OnceLock::new()))).clone()
}
impl Web for Internet {
    fn send(&self, request: Request, wake: Option<Wake>) -> Result<Box<dyn Reply>> {
        ensure!(matches!(request.method.as_str(), "GET" | "POST"), "Only GET and POST");
        let jobs = self.0.get_or_init(|| start().map_err(|error| format!("{error:#}")));
        let jobs = jobs.as_ref().map_err(|error| anyhow::anyhow!("{error}"))?;
        let reply = Pending(Arc::new(Slot(Mutex::new(None))), Default::default());
        let job = Job { request, slot: Arc::downgrade(&reply.0), wake, dropped: reply.1.clone() };
        jobs.try_send(job).context("Too many requests are waiting")?;
        Ok(Box::new(reply))
    }
}
fn start() -> Result<mpsc::Sender<Job>> {
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build()?;
    let client = reqwest::Client::builder().no_proxy().no_hickory_dns().connect_timeout(Duration::from_secs(5)).build()?;
    let (jobs, mut waiting) = mpsc::channel::<Job>(WAITING);
    thread::Builder::new().name("mod-web".into()).spawn(move || {
        runtime.block_on(async move {
            let mut running = tokio::task::JoinSet::new();
            loop {
                tokio::select! {
                    biased;
                    _ = running.join_next(), if !running.is_empty() => {}
                    job = waiting.recv(), if running.len() < AT_ONCE => {
                        let Some(job) = job else { break };
                        running.spawn(run(client.clone(), job));
                    }
                }
            }
        });
    })?;
    Ok(jobs)
}
async fn run(client: reqwest::Client, job: Job) {
    // A dropped reply also ends a request that is under way.
    let outcome = tokio::select! {
        biased;
        _ = job.dropped.notified() => return,
        outcome = fetch(&client, job.request) => outcome.map_err(|error| format!("{error:#}")),
    };
    if let Some(slot) = job.slot.upgrade() {
        *slot.0.lock().unwrap() = Some(outcome);
        if let Some(wake) = job.wake {
            wake();
        }
    }
}
async fn fetch(client: &reqwest::Client, request: Request) -> Result<Answer> {
    let method = if request.method == "GET" { reqwest::Method::GET } else { reqwest::Method::POST };
    let mut builder = client.request(method, &request.url).timeout(Duration::from_millis(request.timeout_ms.clamp(1, 60_000)));
    for (name, value) in &request.headers {
        builder = builder.header(name, value);
    }
    let mut response = builder.body(request.body).send().await?;
    let large = |size: usize| size > request.max_bytes;
    ensure!(!response.content_length().is_some_and(|size| large(size as usize)), "The answer is too large");
    let status = response.status().as_u16();
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await? {
        ensure!(!large(body.len() + chunk.len()), "The answer is too large");
        body.extend_from_slice(&chunk);
    }
    Ok(Answer { status, body })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        io::{BufRead, BufReader, Read, Write},
        net::{TcpListener, TcpStream},
        time::Instant,
    };

    fn request(address: std::net::SocketAddr, max_bytes: usize) -> Request {
        Request {
            method: "POST".into(),
            url: format!("http://{address}/translate_a/single?hl=de"),
            headers: vec![("content-type".into(), "text/plain;charset=utf-8".into()), ("user-agent".into(), "a mod".into())],
            body: b"snow".to_vec(),
            timeout_ms: 5_000,
            max_bytes,
        }
    }
    /// The first line and the headers, and what follows them.
    fn read_request(stream: &TcpStream) -> (String, Vec<u8>) {
        stream.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
        let mut reader = BufReader::new(stream);
        let mut header = String::new();
        while !header.ends_with("\r\n\r\n") {
            assert!(reader.read_line(&mut header).unwrap() > 0);
        }
        let length = header.to_lowercase().split("content-length: ").nth(1).unwrap().lines().next().unwrap().parse().unwrap();
        let mut body = vec![0; length];
        reader.read_exact(&mut body).unwrap();
        (header, body)
    }

    #[test]
    fn a_request_goes_out_as_the_mod_wrote_it_and_its_answer_wakes_the_mod() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let server = thread::spawn(move || {
            [(); 2].map(|_| {
                let (mut stream, _) = listener.accept().unwrap();
                let captured = read_request(&stream);
                stream.write_all(b"HTTP/1.1 429 Slow down\r\nContent-Length: 5\r\nConnection: close\r\n\r\nHallo").unwrap();
                captured
            })
        });
        let (rang, bell) = crossbeam_channel::bounded(4);
        let wake: Wake = Arc::new(move || rang.send(()).unwrap());
        let reply = internet().send(request(address, 5), Some(wake.clone())).unwrap();
        bell.recv_timeout(Duration::from_secs(3)).unwrap();
        let answer = reply.poll().unwrap().unwrap();
        assert_eq!((answer.status, answer.body.as_slice()), (429, b"Hallo".as_slice()));
        assert!(reply.poll().is_none());
        let long = internet().send(request(address, 4), Some(wake)).unwrap();
        bell.recv_timeout(Duration::from_secs(3)).unwrap();
        assert_eq!(long.poll().unwrap().unwrap_err(), "The answer is too large");
        for (header, body) in server.join().unwrap() {
            assert!(header.starts_with("POST /translate_a/single?hl=de HTTP/1.1"), "{header}");
            assert!(header.contains("content-type: text/plain;charset=utf-8") && header.contains("user-agent: a mod"), "{header}");
            assert_eq!(body, b"snow");
        }
    }
    #[test]
    fn a_dropped_reply_ends_a_request_that_is_under_way() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let (came, arrived) = crossbeam_channel::bounded(1);
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            read_request(&stream);
            came.send(()).unwrap();
            let start = Instant::now();
            // Nothing more to read means that the other side hung up.
            assert!(matches!(stream.read(&mut [0]), Ok(0) | Err(_)));
            start.elapsed()
        });
        let reply = internet().send(request(address, 5), Some(Arc::new(|| panic!("nobody waits for this")))).unwrap();
        arrived.recv_timeout(Duration::from_secs(3)).unwrap();
        drop(reply);
        assert!(server.join().unwrap() < Duration::from_secs(1));
    }
}
