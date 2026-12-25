//! Requests to the translation services, and what can go wrong with them.
use crate::text::say;
use anyhow::Result;
use regex::Regex;
use serde_json::{json, Map, Value};
use std::{error::Error as _, future::Future, io, pin::Pin, sync::{Arc, LazyLock}, time::Duration};

pub const CHROME: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/133.0.0.0 Safari/537.36";
/// More than any service answers.
const MOST_BYTES: usize = 16 * 1024 * 1024;

#[derive(Clone, Debug, PartialEq)]
pub enum Kind {
    /// The whole message took too long.
    TaskTimeout(Duration),
    RequestTimeout(Duration),
    NotDelivered,
    UnsupportedTarget(String),
    NoSuchHost,
    Refused,
    Network,
    Other,
}
#[derive(Clone, Debug, PartialEq)]
pub struct Failure {
    pub kind: Kind,
    pub message: String,
    pub status: Option<u16>,
    pub body: Value,
}
impl Failure {
    pub fn new(message: impl Into<String>) -> Self {
        Self { kind: Kind::Other, message: message.into(), status: None, body: Value::Null }
    }
    pub fn of(kind: Kind, message: impl Into<String>) -> Self {
        Self { kind, ..Self::new(message) }
    }
    pub fn status(message: impl Into<String>, status: u16, body: Value) -> Self {
        Self { status: Some(status), body, ..Self::new(message) }
    }
    /// A service said no in its answer.
    pub fn rejected(provider: &str, body: Value, status: &Value) -> Self {
        let status = status.as_u64().filter(|status| (400..600).contains(status)).unwrap_or(502);
        Self::status(format!("{provider} translation response rejected"), status as u16, body)
    }
    pub fn unsupported(provider: &str, language: &str) -> Self {
        let message = format!("{provider} does not support target language {language}");
        Self { status: Some(400), ..Self::of(Kind::UnsupportedTarget(language.into()), message) }
    }
    /// A short reason in the user's language.
    pub fn reason(&self, language: &str) -> String {
        let tell = |key: &str| say(language, key, &[]);
        let seconds = |time: &Duration| (time.as_secs_f64().round() as u64).to_string();
        match &self.kind {
            Kind::TaskTimeout(time) => return say(language, "translationTaskTimeoutError", &[&seconds(time)]),
            Kind::RequestTimeout(time) => return say(language, "translationRequestTimeoutError", &[&seconds(time)]),
            Kind::NotDelivered => return tell("chatMessageDeliveryFailed"),
            Kind::UnsupportedTarget(target) => return say(language, "unsupportedTargetLanguage", &[target]),
            Kind::NoSuchHost => return tell("dnsResolutionError"),
            Kind::Refused => return tell("connectionRefusedError"),
            Kind::Network => return tell("networkConnectionError"),
            Kind::Other => {}
        }
        if let Some(status) = self.status {
            return tell(match status {
                400 => "badRequestError",
                401 => "unauthorizedError",
                403 => "forbiddenError",
                404 => "notFoundError",
                408 => "requestTimeoutError",
                413 => "contentTooLargeError",
                429 => "rateLimitError",
                456 => "quotaExceededError",
                500 => "serverError",
                502 => "gatewayError",
                503 => "serviceUnavailableError",
                504 => "gatewayTimeoutError",
                other => return say(language, "httpError", &[&other.to_string()]),
            });
        }
        static WORDS: LazyLock<[(Regex, &str); 7]> = LazyLock::new(|| {
            [
                ("(?i)invalid.*key|api.*key.*invalid", "invalidApiKeyError"),
                ("(?i)rate.*limit|too.*many.*requests", "rateLimitError"),
                ("(?i)quota.*exceeded|insufficient.*quota", "quotaExceededError"),
                ("(?i)model.*not.*found", "modelNotFoundError"),
                ("(?i)context.*length|too.*long", "contextLengthExceededError"),
                ("(?i)JSON|parse|syntax", "jsonParseError"),
                ("(?i)invalid.*response|empty.*response", "invalidResponseError"),
            ]
            .map(|(words, key)| (Regex::new(words).expect("The words are valid"), key))
        });
        let known = WORDS.iter().find(|(words, _)| words.is_match(&self.message));
        tell(known.map_or("unknownError", |(_, key)| key))
    }
}
/// Addresses can have a message or a key in them.
fn without_addresses(text: &str) -> String {
    static ADDRESS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"(?i)https?://[^\s"'<>]+"#).unwrap());
    ADDRESS.replace_all(text, "[URL]").into_owned()
}
fn network(error: &reqwest::Error) -> Failure {
    let mut message = error.to_string();
    let (mut kind, mut cause) = (Kind::Network, error.source());
    while let Some(reason) = cause {
        message = format!("{message}: {reason}");
        match reason.downcast_ref::<io::Error>().map(io::Error::kind) {
            Some(io::ErrorKind::ConnectionRefused) => kind = Kind::Refused,
            Some(io::ErrorKind::TimedOut) => kind = Kind::RequestTimeout(TIMEOUT),
            _ => {}
        }
        cause = reason.source();
    }
    if message.contains("dns error") {
        kind = Kind::NoSuchHost;
    }
    Failure::of(kind, without_addresses(&message))
}
/// The longest time for one request.
pub const TIMEOUT: Duration = Duration::from_secs(90);

#[derive(Clone, Debug, PartialEq)]
pub struct Ask {
    pub url: String,
    pub headers: Vec<(String, String)>,
    /// Sends it with POST.
    pub body: Option<String>,
    /// Goes on to where the answer points. Otherwise that is the answer.
    pub follow: bool,
}
impl Ask {
    pub fn new(url: impl Into<String>) -> Self {
        Self { url: url.into(), headers: vec![], body: None, follow: true }
    }
    pub fn header(mut self, name: &str, value: impl Into<String>) -> Self {
        self.headers.push((name.into(), value.into()));
        self
    }
    pub fn post(self, body: String) -> Self {
        Self { body: Some(body), ..self }
    }
    pub fn json(self, body: &Value) -> Self {
        self.header("Content-Type", "application/json").post(body.to_string())
    }
}
/// The start of an answer.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Head {
    pub status: u16,
    pub reason: String,
    pub headers: Vec<(String, String)>,
}
impl Head {
    pub fn is_ok(&self) -> bool {
        (200..300).contains(&self.status)
    }
    pub fn all<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a str> {
        self.headers.iter().filter(move |(known, _)| known.eq_ignore_ascii_case(name)).map(|(_, value)| value.as_str())
    }
}
/// Gets each piece of an answer. `true` when it has all it needs.
pub type Take<'a> = &'a mut (dyn FnMut(&Head, &[u8]) -> bool + Send);
pub type Later<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;
/// The way to the services. Tests have their own.
pub trait Web: Send + Sync {
    fn ask<'a>(&'a self, ask: Ask, take: Take<'a>) -> Later<'a, Result<Head, Failure>>;
}

pub struct Internet {
    following: reqwest::Client,
    staying: reqwest::Client,
}
impl Internet {
    pub fn new() -> Result<Self> {
        let client = |follow| {
            let client = reqwest::Client::builder().no_hickory_dns().timeout(TIMEOUT).redirect(follow);
            client.pool_idle_timeout(Duration::from_secs(60)).build()
        };
        Ok(Self {
            following: client(reqwest::redirect::Policy::limited(20))?,
            staying: client(reqwest::redirect::Policy::none())?,
        })
    }
}
impl Web for Internet {
    fn ask<'a>(&'a self, ask: Ask, take: Take<'a>) -> Later<'a, Result<Head, Failure>> {
        Box::pin(async move {
            let client = if ask.follow { &self.following } else { &self.staying };
            let mut request = match &ask.body {
                Some(body) => client.post(&ask.url).body(body.clone()),
                None => client.get(&ask.url),
            };
            for (name, value) in &ask.headers {
                request = request.header(name, value);
            }
            let failed = |error: reqwest::Error| {
                if error.is_timeout() {
                    return Failure::of(Kind::RequestTimeout(TIMEOUT), "Translation request timed out");
                }
                if error.is_builder() {
                    return Failure::new(without_addresses(&error.to_string()));
                }
                network(&error)
            };
            let mut answer = request.send().await.map_err(failed)?;
            let text = |value: &[u8]| String::from_utf8_lossy(value).into_owned();
            let head = Head {
                status: answer.status().as_u16(),
                reason: answer.status().canonical_reason().unwrap_or_default().into(),
                headers: answer.headers().iter().map(|(name, value)| (name.to_string(), text(value.as_bytes()))).collect(),
            };
            let mut size = 0;
            while let Some(piece) = answer.chunk().await.map_err(failed)? {
                size += piece.len();
                if size > MOST_BYTES {
                    return Err(Failure::new("The answer is too large"));
                }
                if take(&head, &piece) {
                    break;
                }
            }
            Ok(head)
        })
    }
}

/// Shows requests and answers on the Log page, if the user wants to see them.
#[derive(Clone, Default)]
pub struct Log(Option<Arc<dyn Fn(String) + Send + Sync>>);
impl Log {
    pub fn new(write: impl Fn(String) + Send + Sync + 'static) -> Self {
        Self(Some(Arc::new(write)))
    }
    pub fn is_on(&self) -> bool {
        self.0.is_some()
    }
    pub fn write(&self, provider: &str, title: &str, payload: Value) {
        let Some(write) = &self.0 else { return };
        let mut all = Map::from_iter([("provider".to_owned(), json!(provider))]);
        all.extend(payload.as_object().cloned().unwrap_or_default());
        write(format!("[TERA Translate API Log] {title}\n{}", readable(&all)));
    }
    pub fn failed(&self, provider: &str, failure: &Failure) {
        self.write(provider, "Request Failed", json!({"message":without_addresses(&failure.message),"status":failure.status}));
    }
}
/// The fields of a request below each other, with real line breaks.
fn readable(payload: &Map<String, Value>) -> String {
    const WIDTH: usize = 120;
    fn add(lines: &mut Vec<String>, text: &str, indent: usize) {
        let space = " ".repeat(indent);
        for line in text.replace("\r\n", "\n").split(['\r', '\n']) {
            let letters: Vec<char> = line.chars().collect();
            if letters.is_empty() {
                lines.push(space.clone());
            }
            for part in letters.chunks(WIDTH.saturating_sub(indent).max(1)) {
                lines.push(space.clone() + &part.iter().collect::<String>());
            }
        }
    }
    fn write(lines: &mut Vec<String>, label: &str, value: &Value, indent: usize) {
        let empty = |none: &str| format!("{label}:{none}");
        match value {
            Value::String(text) => {
                let line = format!("{label}: {}", if text.is_empty() { "\"\"" } else { text });
                if !text.contains(['\r', '\n']) && indent + line.chars().count() <= WIDTH {
                    return add(lines, &line, indent);
                }
                add(lines, &empty(""), indent);
                add(lines, text, indent + 2);
            }
            Value::Array(list) => {
                add(lines, &empty(if list.is_empty() { " []" } else { "" }), indent);
                for (at, item) in list.iter().enumerate() {
                    let role = item["role"].as_str().map_or_else(String::new, |role| format!(" ({role})"));
                    write(lines, &format!("[{at}]{role}"), item, indent + 2);
                }
            }
            Value::Object(fields) => {
                add(lines, &empty(if fields.is_empty() { " {}" } else { "" }), indent);
                for (name, field) in fields {
                    write(lines, name, field, indent + 2);
                }
            }
            other => add(lines, &format!("{label}: {other}"), indent),
        }
    }
    let mut lines = vec![];
    payload.iter().for_each(|(name, value)| write(&mut lines, name, value, 0));
    lines.join("\n")
}

/// Asks and reads a JSON answer.
pub async fn json(web: &dyn Web, ask: Ask, provider: &str, log: &Log) -> Result<Value, Failure> {
    let (head, raw) = whole(web, ask).await?;
    read_json(&head, &raw, provider, log)
}
pub async fn whole(web: &dyn Web, ask: Ask) -> Result<(Head, Vec<u8>), Failure> {
    let mut raw = vec![];
    let head = web
        .ask(ask, &mut |_, piece| {
            raw.extend_from_slice(piece);
            false
        })
        .await?;
    Ok((head, raw))
}
pub fn read_json(head: &Head, raw: &[u8], provider: &str, log: &Log) -> Result<Value, Failure> {
    let body = serde_json::from_slice::<Value>(raw);
    let title = if head.is_ok() { "Response" } else { "Error Response" };
    if log.is_on() {
        let mut entry = json!({"status":head.status,"statusText":head.reason});
        match &body {
            Ok(body) => entry["body"] = body.clone(),
            Err(error) => {
                entry["rawBody"] = String::from_utf8_lossy(raw).into();
                entry["parseError"] = error.to_string().into();
            }
        }
        log.write(provider, title, entry);
    }
    if !head.is_ok() {
        let message = format!("{provider} HTTP Error {}: {}", head.status, head.reason);
        return Err(Failure::status(message, head.status, body.unwrap_or(json!({}))));
    }
    body.map_err(|error| Failure::new(format!("invalid json response body: {error}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failures_have_a_reason_people_understand() {
        let is = |failure: Failure, key: &str| assert_eq!(failure.reason("en"), say("en", key, &[]), "{failure:?}");
        is(Failure::status("x", 429, Value::Null), "rateLimitError");
        is(Failure::status("x", 456, Value::Null), "quotaExceededError");
        is(Failure::rejected("Lara", json!({}), &json!(200)), "gatewayError");
        is(Failure::new("Invalid AI translation response"), "invalidResponseError");
        is(Failure::new("invalid json response body: x"), "jsonParseError");
        is(Failure::new("Model not specified"), "unknownError");
        is(Failure::of(Kind::Refused, ""), "connectionRefusedError");
        assert_eq!(Failure::status("x", 418, Value::Null).reason("en"), say("en", "httpError", &["418"]));
        assert!(Failure::of(Kind::TaskTimeout(Duration::from_secs(160)), "").reason("en").contains("160"));
        assert!(Failure::unsupported("Lara", "ku").reason("en").contains("ku"));
    }
    #[test]
    fn the_log_is_easy_to_read() {
        let payload = json!({"provider":"AI","body":{"model":"m","messages":[{"role":"user","content":"a\r\nb"}],"n":1,"e":{},"l":[]}});
        assert_eq!(
            readable(payload.as_object().unwrap()),
            "provider: AI\nbody:\n  model: m\n  messages:\n    [0] (user):\n      role: user\n      content:\n        a\n        b\n  n: 1\n  e: {}\n  l: []"
        );
        assert_eq!(without_addresses("at https://a.b/c?key=1 and"), "at [URL] and");
    }
}
