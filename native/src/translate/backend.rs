//! Owned asynchronous HTTP work. Dropping a module cancels requests and joins
//! its reactor; completions never write game packets from an HTTP callback.
use crate::transport::WakeSlot;
use anyhow::{ensure, Context, Result};
use serde_json::Value;
use std::{
    sync::{Arc, Mutex},
    thread::{self, JoinHandle},
    time::Duration,
};
#[derive(Clone, Debug)]
pub struct Request {
    pub id: u64,
    pub text: String,
    pub target: String,
    pub source: String,
}
pub struct Completion {
    pub id: u64,
    pub result: std::result::Result<Option<String>, String>,
}
pub trait Backend: Send + Sync {
    fn submit(&self, request: Request) -> Result<()>;
    fn take(&self) -> Vec<Completion>;
    fn close(&self);
}
pub trait BackendFactory: Send + Sync {
    fn create(&self, wake: WakeSlot) -> Result<Arc<dyn Backend>>;
}
pub struct NativeFactory {
    endpoint: String,
}
impl NativeFactory {
    pub fn production() -> Arc<dyn BackendFactory> {
        Arc::new(Self {
            endpoint: "https://translate.google.com/translate_a/single".into(),
        })
    }
    pub fn loopback(endpoint: &str) -> Result<Arc<dyn BackendFactory>> {
        let url = reqwest::Url::parse(endpoint)?;
        ensure!(
            url.scheme() == "http"
                && url
                    .host_str()
                    .and_then(|host| host.parse::<std::net::IpAddr>().ok())
                    .is_some_and(|ip| ip.is_loopback()),
            "Translation fixture endpoint must use HTTP loopback"
        );
        Ok(Arc::new(Self {
            endpoint: endpoint.into(),
        }))
    }
}
struct Native {
    requests: Mutex<Option<tokio::sync::mpsc::Sender<Request>>>,
    completed: crossbeam_channel::Receiver<Completion>,
    shutdown: tokio::sync::watch::Sender<bool>,
    worker: Mutex<Option<JoinHandle<()>>>,
}
impl BackendFactory for NativeFactory {
    fn create(&self, wake: WakeSlot) -> Result<Arc<dyn Backend>> {
        let (tx, mut rx) = tokio::sync::mpsc::channel::<Request>(128);
        let (done, completed) = crossbeam_channel::bounded(256);
        let (shutdown, mut stop) = tokio::sync::watch::channel(false);
        let (ready, started) = crossbeam_channel::bounded(1);
        let endpoint = self.endpoint.clone();
        let worker=thread::Builder::new().name("native-chat-translation".into()).spawn(move||{let runtime=match tokio::runtime::Builder::new_current_thread().enable_all().build(){Ok(runtime)=>runtime,Err(error)=>{let _=ready.send(Err(error.to_string()));return;}};runtime.block_on(async move{let client=match reqwest::Client::builder().no_proxy().hickory_dns(true).connect_timeout(Duration::from_secs(5)).timeout(Duration::from_secs(15)).build(){Ok(client)=>client,Err(error)=>{let _=ready.send(Err(error.to_string()));return;}};let _=ready.send(Ok(()));let mut jobs=tokio::task::JoinSet::new();loop{tokio::select!{biased;
        changed=stop.changed()=>{if changed.is_err()||*stop.borrow(){break;}},
        request=rx.recv(),if jobs.len()<16=>{let Some(request)=request else{break};let client=client.clone();let endpoint=endpoint.clone();jobs.spawn(async move{let id=request.id;let result=fetch(&client,&endpoint,&request).await.map_err(|error|format!("{error:#}"));Completion{id,result}});},
        result=jobs.join_next(),if !jobs.is_empty()=>{if let Some(Ok(result))=result{let _=done.try_send(result);if let Some(wake)=wake.lock().unwrap().clone(){wake();}}}
    }}jobs.abort_all();while jobs.join_next().await.is_some(){};});})?;
        match started.recv_timeout(Duration::from_secs(5)) {
            Ok(Ok(())) => Ok(Arc::new(Native {
                requests: Mutex::new(Some(tx)),
                completed,
                shutdown,
                worker: Mutex::new(Some(worker)),
            })),
            other => {
                let _ = shutdown.send(true);
                let _ = worker.join();
                anyhow::bail!(
                    "Starting native translator: {}",
                    match other {
                        Ok(Err(error)) => error,
                        _ => "reactor did not start".into(),
                    }
                )
            }
        }
    }
}
impl Backend for Native {
    fn submit(&self, request: Request) -> Result<()> {
        self.requests
            .lock()
            .unwrap()
            .as_ref()
            .context("Translator is closed")?
            .try_send(request)
            .context("Translator request queue is full or closed")?;
        Ok(())
    }
    fn take(&self) -> Vec<Completion> {
        self.completed.try_iter().collect()
    }
    fn close(&self) {
        self.requests.lock().unwrap().take();
        let _ = self.shutdown.send(true);
        if let Some(worker) = self.worker.lock().unwrap().take() {
            let _ = worker.join();
        }
    }
}
impl Drop for Native {
    fn drop(&mut self) {
        self.close();
    }
}
pub const AGENT: &str =
    "AndroidTranslate/5.3.0.RC02.130475354-53000263 5.1 phone TRANSLATE_OPM5_TEST_1";
pub fn url(endpoint: &str, target: &str) -> String {
    format!("{endpoint}?client=at&dt=t&dt=ld&dt=qca&dt=rm&dt=bd&dj=1&hl={target}&ie=UTF-8&oe=UTF-8&inputm=2&otf=2&iid=1dd3b944-fa62-4b55-b330-74909a99969e")
}
fn encode(value: &str) -> String {
    let mut result = String::new();
    for byte in value.bytes() {
        match byte {
            b'0'..=b'9' | b'a'..=b'z' | b'A'..=b'Z' | b'*' | b'-' | b'.' | b'_' => {
                result.push(char::from(byte))
            }
            b' ' => result.push('+'),
            _ => {
                use std::fmt::Write;
                let _ = write!(result, "%{byte:02X}");
            }
        }
    }
    result
}
pub fn form(request: &Request) -> String {
    format!(
        "sl={}&tl={}&q={}",
        encode(&request.source),
        encode(&request.target),
        encode(&request.text)
    )
}
fn string(value: &Value) -> String {
    match value {
        Value::Null => "null".into(),
        Value::String(value) => value.clone(),
        Value::Number(value) => crate::js_number::display(value.as_f64().unwrap_or(f64::NAN)),
        Value::Bool(value) => value.to_string(),
        Value::Array(values) => values
            .iter()
            .map(|v| {
                if v.is_null() {
                    String::new()
                } else {
                    string(v)
                }
            })
            .collect::<Vec<_>>()
            .join(","),
        Value::Object(_) => "[object Object]".into(),
    }
}
pub fn parse(body: &[u8]) -> Result<Option<String>> {
    let data: Value = serde_json::from_slice(body).context("Invalid translation response JSON")?;
    let sentence = data["sentences"]
        .as_array()
        .and_then(|sentences| sentences.first())
        .context("Translation response has no sentences")?;
    Ok(Some(
        sentence
            .get("trans")
            .map(string)
            .unwrap_or_else(|| "undefined".into()),
    ))
}
async fn fetch(
    client: &reqwest::Client,
    endpoint: &str,
    request: &Request,
) -> Result<Option<String>> {
    let mut response = client
        .post(url(endpoint, &request.target))
        .header(
            reqwest::header::CONTENT_TYPE,
            "application/x-www-form-urlencoded;charset=utf-8",
        )
        .header(reqwest::header::USER_AGENT, AGENT)
        .body(form(request))
        .send()
        .await?;
    ensure!(
        response
            .content_length()
            .is_none_or(|size| size <= 1024 * 1024),
        "Translation response exceeds 1 MiB"
    );
    let mut body = vec![];
    while let Some(chunk) = response.chunk().await? {
        ensure!(
            body.len() + chunk.len() <= 1024 * 1024,
            "Translation response exceeds 1 MiB"
        );
        body.extend_from_slice(&chunk);
    }
    parse(&body)
}
