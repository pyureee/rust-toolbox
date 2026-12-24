//! Asks the translation server through the app. Closing it lets go of every request;
//! an answer never writes game packets by itself, it only wakes the mod.
use anyhow::{ensure, Context, Result};
use serde_json::Value;
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex},
};
use toolbox_plugin::{
    transport::{Wake, WakeSlot},
    web::{self, Reply, Web},
};
pub const ENDPOINT: &str = "https://translate.google.com/translate_a/single";
const WAITING: usize = 128;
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
pub struct Backend {
    web: Option<Arc<dyn Web>>,
    wake: WakeSlot,
    /// `None` once it is closed.
    waiting: Mutex<Option<BTreeMap<u64, Box<dyn Reply>>>>,
    /// The requests that were answered, in the order of the answers.
    answered: Arc<Mutex<Vec<u64>>>,
}
impl Backend {
    pub fn new(web: Option<Arc<dyn Web>>, wake: WakeSlot) -> Self {
        Self {
            web,
            wake,
            waiting: Mutex::new(Some(BTreeMap::new())),
            answered: Default::default(),
        }
    }
    pub fn submit(&self, request: Request) -> Result<()> {
        let mut waiting = self.waiting.lock().unwrap();
        let waiting = waiting.as_mut().context("Translator is closed")?;
        ensure!(waiting.len() < WAITING, "Translator request queue is full or closed");
        let web = self.web.as_ref().context("Translator can't reach the internet")?;
        let (id, answered, slot) = (request.id, self.answered.clone(), self.wake.clone());
        let wake: Wake = Arc::new(move || {
            answered.lock().unwrap().push(id);
            let wake = slot.lock().unwrap().clone();
            if let Some(wake) = wake {
                wake();
            }
        });
        let reply = web
            .send(message(&request), Some(wake))
            .context("Translator request queue is full or closed")?;
        waiting.insert(id, reply);
        Ok(())
    }
    pub fn take(&self) -> Vec<Completion> {
        let mut waiting = self.waiting.lock().unwrap();
        let Some(waiting) = waiting.as_mut() else {
            return vec![];
        };
        let mut ids = std::mem::take(&mut *self.answered.lock().unwrap());
        // An answer is there a moment before it rings.
        ids.extend(waiting.keys());
        let mut completed = vec![];
        for id in ids {
            let Some(answer) = waiting.get(&id).and_then(|reply| reply.poll()) else {
                continue;
            };
            waiting.remove(&id);
            let result = answer.and_then(|answer| parse(&answer.body).map_err(|error| format!("{error:#}")));
            completed.push(Completion { id, result });
        }
        completed
    }
    pub fn close(&self) {
        self.waiting.lock().unwrap().take();
    }
}
/// What the server is sent.
pub fn message(request: &Request) -> web::Request {
    web::Request {
        method: "POST".into(),
        url: url(ENDPOINT, &request.target),
        headers: vec![
            ("content-type".into(), "application/x-www-form-urlencoded;charset=utf-8".into()),
            ("user-agent".into(), AGENT.into()),
        ],
        body: form(request).into_bytes(),
        timeout_ms: 15_000,
        max_bytes: 1024 * 1024,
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
        Value::Number(value) => toolbox_plugin::js_number::display(value.as_f64().unwrap_or(f64::NAN)),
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
