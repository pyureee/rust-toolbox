//! How to ask each service for a translation, and how to read its answer.
use crate::{
    context::{Entry, MOST},
    services::{deepl_address, Pick, Provider},
    text::{code, decode_html, escape_html, given, google_code},
    thinking,
    web::{json as ask_json, read_json, whole, Ask, Failure, Head, Log, Web, CHROME},
};
use regex::Regex;
use serde_json::{json, Map, Value};
use std::{
    collections::hash_map::RandomState,
    hash::{BuildHasher, Hasher},
    sync::LazyLock,
};

/// What people said before, for the services that can use it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Before {
    pub entries: Vec<Entry>,
    /// Whether the settings ask for earlier messages, even if there are none yet.
    pub wanted: bool,
    pub sender: String,
    pub me: String,
}
pub struct Request<'a> {
    pub text: &'a str,
    pub source: &'a str,
    pub target: &'a str,
    pub pick: &'a Pick,
    pub thinking: &'a str,
    pub before: &'a Before,
}
type Answer = Result<String, Failure>;

pub async fn translate(web: &dyn Web, request: &Request<'_>, log: &Log) -> Answer {
    let name = request.pick.service.provider.name();
    let answer = match request.pick.service.provider {
        Provider::Google => google(web, request, log).await,
        Provider::Microsoft => microsoft(web, request, log).await,
        Provider::Lara => lara(web, request, log).await,
        Provider::Alibaba => alibaba(web, request, log).await,
        Provider::Yandex => yandex(web, request, log).await,
        Provider::Doubao => doubao(web, request, log).await,
        Provider::DeepL => deepl(web, request, log).await,
        Provider::Bilibili | Provider::Ai => ai(web, request, log).await,
    };
    answer.inspect_err(|failure| log.failed(name, failure))
}
fn filled(text: &str, provider: &str) -> Answer {
    match text.trim() {
        "" => Err(Failure::new(format!("Invalid {provider} translation response"))),
        text => Ok(text.into()),
    }
}
/// The texts in a list, put together. All of them have to be there.
fn joined<'a>(list: Option<impl IntoIterator<Item = Option<&'a str>>>, provider: &str) -> Answer {
    let texts: Option<Vec<&str>> = list.and_then(|list| list.into_iter().collect());
    let texts = texts.filter(|texts| texts.iter().all(|text| !text.trim().is_empty()));
    filled(&texts.unwrap_or_default().concat(), provider)
}
fn address(base: &str, query: &[(&str, &str)]) -> String {
    reqwest::Url::parse_with_params(base, query).expect("The addresses are valid").into()
}
fn query_json(query: &[(&str, &str)]) -> Value {
    Value::Object(query.iter().map(|(name, value)| ((*name).to_owned(), json!(value))).collect())
}
/// Random numbers for names of sessions. They keep no secrets.
fn random() -> u64 {
    RandomState::new().build_hasher().finish()
}
fn random_hex() -> String {
    format!("{:016x}{:016x}", random(), random())
}
fn random_uuid() -> String {
    let hex = random_hex();
    format!("{}-{}-4{}-a{}-{}", &hex[..8], &hex[8..12], &hex[13..16], &hex[17..20], &hex[20..])
}

async fn google(web: &dyn Web, request: &Request<'_>, log: &Log) -> Answer {
    let (source, target) = (google_code(request.source), google_code(request.target));
    let query = [("client", "gtx"), ("sl", source), ("tl", target), ("dt", "t"), ("q", request.text)];
    log.write("Google GTX", "Request", json!({"body":query_json(&query)}));
    let ask = Ask::new(address("https://translate.googleapis.com/translate_a/single", &query)).header("User-Agent", CHROME);
    let body = ask_json(web, ask, "Google GTX", log).await?;
    let parts = body[0].as_array().ok_or_else(|| Failure::new("Invalid Google GTX response"))?;
    Ok(parts.iter().filter_map(|part| part[0].as_str()).collect())
}

async fn microsoft(web: &dyn Web, request: &Request<'_>, log: &Log) -> Answer {
    fn name(language: &str) -> &str {
        match code(language) {
            "no" => "nb",
            "tl" => "fil",
            "sr" => "sr-Cyrl",
            other => other,
        }
    }
    let source = given(request.source).map_or("", name);
    let query = [("from", source), ("to", name(request.target)), ("isEnterpriseClient", "false")];
    let body = json!([escape_html(request.text)]);
    log.write("Microsoft", "Request", json!({"parameters":query_json(&query),"body":body}));
    let ask = Ask::new(address(&request.pick.service.url, &query)).header("User-Agent", CHROME).json(&body);
    let body = ask_json(web, ask, "Microsoft", log).await?;
    let text = body[0]["translations"][0]["text"].as_str().unwrap_or_default();
    filled(&decode_html(text.trim()), "Microsoft")
}

async fn lara(web: &dyn Web, request: &Request<'_>, log: &Log) -> Answer {
    fn name(language: &str) -> &str {
        match code(language) {
            "zh-Hans" => "zh-CN",
            "zh-Hant" => "zh-TW",
            "no" => "nb-NO",
            other => other,
        }
    }
    let target = code(request.target);
    if matches!(target, "ku" | "sr") {
        return Err(Failure::unsupported("Lara", target));
    }
    let body = json!({
        "q": request.text,
        "source": given(request.source).map_or("", name),
        "target": name(target),
        "source_hint": "",
        "style": "faithful",
        "content_type": "text/plain",
        "adapt_to": [],
        "glossaries": [],
        "instructions": [],
    });
    log.write("Lara", "Request", json!({"body":body}));
    let ask = Ask::new(&request.pick.service.url).header("X-Lara-Client", "Webapp").header("User-Agent", CHROME).json(&body);
    let body = ask_json(web, ask, "Lara", log).await?;
    if body["status"] != 200 {
        let status = body["status"].clone();
        return Err(Failure::rejected("Lara", body, &status));
    }
    let list = body["content"]["translations"].as_array();
    joined(list.map(|list| list.iter().map(|item| item["translation"].as_str())), "Lara")
}

async fn alibaba(web: &dyn Web, request: &Request<'_>, log: &Log) -> Answer {
    fn name(language: &str) -> &str {
        match code(language) {
            "zh-Hans" => "zh",
            "zh-Hant" => "zh-tw",
            other => other,
        }
    }
    static TOKEN: LazyLock<[Regex; 2]> =
        LazyLock::new(|| ["^[A-Za-z0-9-]{1,128}$", "(?i)^X-[A-Za-z0-9_-]{1,80}$"].map(|form| Regex::new(form).unwrap()));
    let base = &request.pick.service.url;
    let ask = |path: &str| {
        let ask = Ask::new(format!("{base}{path}")).header("User-Agent", CHROME);
        ask.header("Referer", format!("{base}/")).header("Origin", base)
    };
    let session = ask_json(web, ask("/api/translate/csrftoken"), "Alibaba", &Log::default()).await?;
    let part = |name: &str, form: &Regex| session[name].as_str().filter(|text| form.is_match(text));
    let (Some(token), Some(header)) = (part("token", &TOKEN[0]), part("headerName", &TOKEN[1])) else {
        return Err(Failure::new("Invalid Alibaba session response"));
    };
    let edge = format!("----TranslateChat{}", random_hex());
    let mut fields = vec![
        ("query", request.text),
        ("srcLang", name(request.source)),
        ("tgtLang", name(request.target)),
        ("domain", "general"),
    ];
    log.write("Alibaba", "Request", json!({"body":query_json(&fields)}));
    fields.push(("_csrf", token));
    let form: String = fields
        .iter()
        .map(|(name, value)| format!("--{edge}\r\nContent-Disposition: form-data; name=\"{name}\"\r\n\r\n{value}\r\n"))
        .chain([format!("--{edge}--\r\n")])
        .collect();
    let ask = ask("/api/translate/text")
        .header(header, token)
        .header("Content-Type", format!("multipart/form-data; boundary={edge}"))
        .post(form);
    let body = ask_json(web, ask, "Alibaba", log).await?;
    if body["success"] != true {
        let status = body["code"].clone();
        return Err(Failure::rejected("Alibaba", body, &status));
    }
    let text = body["data"]["translateText"].as_str().unwrap_or_default();
    filled(&decode_html(text.trim()), "Alibaba")
}

async fn yandex(web: &dyn Web, request: &Request<'_>, log: &Log) -> Answer {
    let target = code(request.target);
    if matches!(target, "zh-Hant" | "ku" | "or" | "yo") {
        return Err(Failure::unsupported("Yandex", target));
    }
    fn name(language: &str) -> &str {
        if crate::text::is_chinese(language) { "zh" } else { language }
    }
    let id = format!("{}-0-0", random_uuid().replace('-', ""));
    let mut query = vec![("id", id.as_str()), ("srv", "android"), ("target_lang", name(target)), ("text", request.text)];
    if let Some(source) = given(request.source) {
        query.push(("source_lang", name(source)));
    }
    log.write("Yandex", "Request", json!({"body":query_json(&query)}));
    let ask = Ask::new(address(&request.pick.service.url, &query)).header("Content-Type", "application/json");
    let body = ask_json(web, ask.header("User-Agent", CHROME).post(String::new()), "Yandex", log).await?;
    if body["code"] != 200 {
        let status = body["code"].clone();
        return Err(Failure::rejected("Yandex", body, &status));
    }
    joined(body["text"].as_array().map(|list| list.iter().map(Value::as_str)), "Yandex")
}

async fn deepl(web: &dyn Web, request: &Request<'_>, log: &Log) -> Answer {
    const MOST_BYTES: usize = 128 * 1024;
    let too_large = || Failure::status("DeepL request body exceeds 128 KiB", 413, Value::Null);
    let base = deepl_address(&request.pick.service.url).ok_or_else(|| Failure::new("Invalid DeepL API base URL"))?;
    let key = request.pick.service.key.trim();
    if key.is_empty() {
        return Err(Failure::new("Endpoint API key not configured"));
    }
    let target = given(request.target).ok_or_else(|| Failure::unsupported("DeepL", request.target))?;
    let target = match target {
        "no" => "NB".into(),
        "en" => "EN-US".into(),
        "pt" => "PT-PT".into(),
        other => other.to_uppercase(),
    };
    let mut body = json!({"text":[request.text],"target_lang":target});
    if let Some(source) = given(request.source) {
        body["source_lang"] = match source {
            "no" => "NB".into(),
            source if crate::text::is_chinese(source) => "ZH".into(),
            source => source.to_uppercase().into(),
        };
    }
    let mut size = body.to_string().len();
    if size > MOST_BYTES {
        return Err(too_large());
    }
    size += ",\"context\":\"\"".len();
    // As many of the newest messages as fit.
    let mut lines = vec![];
    for entry in request.before.entries.iter().rev() {
        let line = said(entry);
        size += json!(line).to_string().len() - 2 + if lines.is_empty() { 0 } else { 2 };
        if size > MOST_BYTES {
            break;
        }
        lines.push(line);
    }
    if !lines.is_empty() {
        lines.reverse();
        body["context"] = lines.join("\n").into();
    }
    log.write("DeepL", "Request", json!({"body":body}));
    let ask = Ask::new(format!("{base}/v2/translate")).header("Authorization", format!("DeepL-Auth-Key {key}")).json(&body);
    // The key must not follow to another address.
    let body = ask_json(web, Ask { follow: false, ..ask }, "DeepL", log).await?;
    let one = body["translations"].as_array().filter(|list| list.len() == 1);
    filled(one.and_then(|list| list[0]["text"].as_str()).unwrap_or_default(), "DeepL")
}

const PROMPT: &str = r#"As a veteran TERA player with extensive experience on the RU, EU, NA, KR, JP and TW servers, you are acting as a translation plugin assistant.
Your task is to translate real-time in-game chat messages according to the following rules:
1. Above all, translation accuracy is the top priority.
2. Translation style:
Use the natural communication style of MMORPG players.
Prefer concise and colloquial wording.
Do not over-translate.
3. Do not add quotes, explanations, or notes.
4. Output ONLY the translation.
Note "->" appears in chat history, it means "original -> translated"."#;
fn said(entry: &Entry) -> String {
    match &entry.original {
        Some(original) => format!("[{}]: {original} -> {}", entry.name, entry.message),
        None => format!("[{}]: {}", entry.name, entry.message),
    }
}
fn question(request: &Request) -> String {
    let before = request.before;
    let with_context = before.wanted || !before.entries.is_empty();
    let mut text = "[Context: TERA in-game chat window]\n".to_owned();
    if with_context {
        if !before.me.is_empty() {
            text += &format!("[Plugin user: {}]\n", before.me);
        }
        text += "[Recent Chat History]\n";
        let entries = &before.entries[before.entries.len().saturating_sub(MOST)..];
        if !entries.is_empty() {
            text += &(entries.iter().map(said).collect::<Vec<_>>().join("\n") + "\n");
        }
        text += "\n";
    }
    text += &format!("[Translate Current Message: {} -> {}]\n", code(request.source), code(request.target));
    if with_context && !before.sender.is_empty() {
        text += &format!("Sender: {}\n", before.sender);
    }
    text + &format!("Text:\n\"\"\"\n{}\n\"\"\"\nTranslation:", request.text)
}
/// The translation in an answer, without what the model thought first.
fn answered(content: &Value) -> Option<String> {
    static THOUGHT: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?is)<think(?:[\s/][^>]*)?>.*?</think\s*>|<thought(?:[\s/][^>]*)?>.*?</thought\s*>").unwrap()
    });
    static UNFINISHED: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)</?(?:think|thought)(?:[\s/>]|$)").unwrap());
    let text = match content {
        Value::String(text) => text.clone(),
        Value::Array(parts) => parts.iter().filter(|part| part["type"] == "text").filter_map(|part| part["text"].as_str()).collect(),
        _ => return None,
    };
    let text = THOUGHT.replace_all(&text, "");
    (!UNFINISHED.is_match(&text)).then(|| text.trim().to_owned()).filter(|text| !text.is_empty())
}
/// The same for Index-Translate, which leaves out where its thoughts start.
fn index_answered(content: &Value) -> Option<String> {
    static TAG: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)</?think\b").unwrap());
    let text = content.as_str()?;
    let text = text.split_once("</think>").map_or(text, |(_, after)| after).trim();
    (!text.is_empty() && !TAG.is_match(text)).then(|| text.to_owned())
}
async fn ai(web: &dyn Web, request: &Request<'_>, log: &Log) -> Answer {
    let Pick { service, model } = request.pick;
    let index = service.provider == Provider::Bilibili;
    for (part, missing) in
        [(&service.url, "Endpoint URL not configured"), (&service.key, "Endpoint API key not configured"), (model, "Model not specified")]
    {
        if part.is_empty() {
            return Err(Failure::new(missing));
        }
    }
    let mut body = Map::from_iter([
        ("model".to_owned(), json!(model)),
        ("messages".to_owned(), json!([{"role":"system","content":PROMPT},{"role":"user","content":question(request)}])),
        ("temperature".to_owned(), json!(1)),
    ]);
    body.extend(service.extra.clone());
    let mut body = thinking::apply(Value::Object(body), service, model, request.thinking)
        .map_err(|error| Failure::new(error.to_string()))?;
    if index {
        body["temperature"] = 0.into();
        body["stream"] = false.into();
        body["chat_template_kwargs"] = json!({"enable_thinking":false});
    }
    let name = service.provider.name();
    log.write(name, "Request", json!({"model":model,"body":body}));
    let ask = Ask::new(format!("{}/chat/completions", service.url))
        .header("Authorization", format!("Bearer {}", service.key))
        .header("User-Agent", if index { "Index-Translate-Client/1.0" } else { CHROME })
        .json(&body);
    let body = ask_json(web, ask, name, log).await?;
    let content = &body["choices"][0]["message"]["content"];
    let answer = if index { index_answered(content) } else { answered(content) };
    answer.ok_or_else(|| Failure::new(format!("Invalid {name} translation response")))
}

/// Asks an added service which models it has.
pub async fn models(web: &dyn Web, url: &str, key: &str) -> Result<Vec<String>, Failure> {
    let ask = Ask::new(format!("{url}/models")).header("Authorization", format!("Bearer {key}")).header("User-Agent", CHROME);
    let body = ask_json(web, ask, "AI", &Log::default()).await?;
    let list = [&body["data"], &body["models"]].into_iter().find_map(Value::as_array);
    let list = list.ok_or_else(|| Failure::new("Invalid models response"))?;
    let name = |item: &'_ Value| item.as_str().or_else(|| item["id"].as_str()).map(str::to_owned);
    let names: Vec<String> = list.iter().filter_map(name).collect();
    Ok(crate::services::model_list(names.iter().map(String::as_str)))
}

const DOUBAO: &str = "https://www.doubao.com";
fn is_cookie(value: &str) -> bool {
    static COOKIE: LazyLock<Regex> = LazyLock::new(|| Regex::new("^[A-Za-z0-9%._~|+/=-]{1,4096}$").unwrap());
    COOKIE.is_match(value)
}
/// Opens the site like a browser would, and returns the number and the cookie it gives a guest.
async fn doubao_session(web: &dyn Web) -> Result<(String, String), Failure> {
    static COOKIE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)(?:^|[,;]\s*)ttwid=([^;\r\n,]*)").unwrap());
    static NUMBER: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r#""web_id"\s*:\s*(?:"([1-9][0-9]{18})"|([1-9][0-9]{18})\s*[,}])"#).unwrap());
    static IN_PAGE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#""ttwid"\s*:\s*("[^"\r\n]*")"#).unwrap());
    static QUOTES: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"\\+""#).unwrap());
    let wrong = || Failure::new("Invalid Doubao home redirect");
    let (mut url, mut cookie, mut seen) = (format!("{DOUBAO}/"), String::new(), vec![]);
    for _ in 0..=3 {
        if seen.contains(&url) {
            return Err(wrong());
        }
        let mut ask = Ask { follow: false, ..Ask::new(&url) }.header("User-Agent", CHROME);
        if !cookie.is_empty() {
            ask = ask.header("Cookie", format!("ttwid={cookie}"));
        }
        let (head, raw) = whole(web, ask).await?;
        if let Some(found) = head.all("set-cookie").find_map(|line| COOKIE.captures(line)) {
            if !is_cookie(&found[1]) {
                return Err(Failure::new("Invalid Doubao anonymous session"));
            }
            cookie = found[1].to_owned();
        }
        if matches!(head.status, 301 | 302 | 303 | 307 | 308) {
            let base = reqwest::Url::parse(&url).map_err(|_| wrong())?;
            let next = head.all("location").next().and_then(|to| base.join(to).ok()).ok_or_else(wrong)?;
            let ours = next.origin() == base.origin() && next.username().is_empty() && next.password().is_none();
            if !ours {
                return Err(wrong());
            }
            seen.push(std::mem::replace(&mut url, next.into()));
            continue;
        }
        if !head.is_ok() {
            read_json(&head, &raw, "Doubao", &Log::default())?;
        }
        let page = String::from_utf8_lossy(&raw);
        let page = QUOTES.replace_all(&page, "\"");
        if cookie.is_empty() {
            let found = IN_PAGE.captures(&page).and_then(|found| serde_json::from_str(&found[1]).ok());
            cookie = found.unwrap_or_default();
        }
        let number = NUMBER.captures(&page).and_then(|found| Some(found.get(1).or(found.get(2))?.as_str().to_owned()));
        return match number {
            Some(number) if is_cookie(&cookie) => Ok((number, cookie)),
            _ => Err(Failure::status("Doubao anonymous session unavailable", 403, Value::Null)),
        };
    }
    Err(Failure::new("Too many Doubao home redirects"))
}
/// Doubao answers bit by bit. Each event has the whole translation so far.
#[derive(Default)]
struct Events {
    waiting: Vec<u8>,
    size: usize,
    result: String,
    end: Option<Result<(), Failure>>,
}
impl Events {
    const MOST: usize = 2_000_000;
    const MOST_ONE: usize = 256_000;
    /// Returns whether it is over.
    fn take(&mut self, piece: &[u8], log: &Log) -> bool {
        self.size += piece.len();
        self.waiting.extend_from_slice(piece);
        while self.end.is_none() {
            let blank = |from: usize| match &self.waiting[from..] {
                [b'\n', b'\n', ..] => Some(2),
                [b'\n', b'\r', b'\n', ..] => Some(3),
                _ => None,
            };
            let gap = (0..self.waiting.len()).find_map(|at| Some((at, blank(at)?)));
            if self.size > Self::MOST || gap.map_or(self.waiting.len(), |(at, _)| at) > Self::MOST_ONE {
                self.end = Some(Err(Failure::new("Doubao stream response too large")));
                break;
            }
            let Some((at, length)) = gap else { return false };
            let event: Vec<u8> = self.waiting.drain(..at + length).collect();
            self.end = self.event(&String::from_utf8_lossy(&event), log).transpose();
        }
        true
    }
    fn event(&mut self, block: &str, log: &Log) -> Result<Option<()>, Failure> {
        let (mut name, mut data) = ("", vec![]);
        for line in block.lines().filter(|line| !line.is_empty() && !line.starts_with(':')) {
            let (field, value) = line.split_once(':').unwrap_or((line, ""));
            let value = value.strip_prefix(' ').unwrap_or(value);
            match field {
                "event" => name = value,
                "data" => data.push(value),
                _ => {}
            }
        }
        let payload = data.join("\n");
        if log.is_on() {
            let body = serde_json::from_str(&payload).unwrap_or_else(|_| json!(payload));
            log.write("Doubao", "Response", json!({"event":name,"body":body}));
        }
        match name {
            "" if data.is_empty() => return Ok(None),
            "done" if payload.is_empty() && !self.result.trim().is_empty() => return Ok(Some(())),
            "done" => return Err(Failure::new("Invalid Doubao stream completion")),
            "json" => {}
            _ => return Err(Failure::new("Invalid Doubao stream event")),
        }
        let body: Value = serde_json::from_str(&payload).map_err(|error| Failure::new(format!("Invalid JSON: {error}")))?;
        if body["code"] != 0 {
            return Err(doubao_said_no(body));
        }
        let one = body["data"]["items"].as_array().filter(|items| items.len() == 1 && items[0]["index"] == 0);
        let text = one.and_then(|items| items[0]["res"].as_str()).filter(|text| !text.trim().is_empty());
        self.result = text.ok_or_else(|| Failure::new("Invalid Doubao translation snapshot"))?.into();
        Ok(None)
    }
}
fn doubao_said_no(body: Value) -> Failure {
    let status = match body["code"].as_u64() {
        Some(710_012_000 | 710_012_001) => json!(403),
        _ => body["code"].clone(),
    };
    Failure::rejected("Doubao", body, &status)
}
async fn doubao(web: &dyn Web, request: &Request<'_>, log: &Log) -> Answer {
    let target = match code(request.target) {
        target @ ("auto" | "be" | "eu" | "is" | "ku" | "or") => return Err(Failure::unsupported("Doubao", target)),
        "zh-Hans" => "zh",
        "zh-Hant" => "zh-hant",
        other => other,
    };
    let (number, cookie) = doubao_session(web).await?;
    let user = format!("{:018}", 100_000_000_000_000_000 + random() % 900_000_000_000_000_000);
    let tab = random_uuid();
    let query = [
        ("aid", "586864"),
        ("device_platform", "web"),
        ("tea_uuid", &user),
        ("version", "1.38.0"),
        ("use-olympus-account", "1"),
        ("language", "zh"),
        ("browser_language", "zh-CN"),
        ("real_aid", "586864"),
        ("pkg_type", "release_version"),
        ("device_id", &number),
        ("web_id", &number),
        ("is_new_user", "0"),
        ("region", "CN"),
        ("sys_region", "CN"),
        ("samantha_web", "1"),
        ("version_code", "20800"),
        ("pc_version", "1.38.0"),
        ("web_tab_id", &tab),
    ];
    let body = json!({"raw_text":[request.text],"target_lang":target,"translate_service":"1","frontend_source":1,"scene":2});
    log.write("Doubao", "Request", json!({"body":body}));
    let ask = Ask::new(address(&format!("{DOUBAO}/samantha/plugin/stream_article_translate"), &query))
        .header("Accept", "text/event-stream")
        .header("Agw-Js-Conv", "str")
        .header("Cookie", format!("ttwid={cookie}"))
        .header("Origin", DOUBAO)
        .header("Referer", format!("{DOUBAO}/"))
        .header("User-Agent", CHROME)
        .json(&body);
    let is_stream = |head: &Head| {
        let kind = head.all("content-type").next().unwrap_or_default().to_lowercase();
        head.is_ok() && !kind.contains("application/json")
    };
    let (mut events, mut raw) = (Events::default(), vec![]);
    let head = web
        .ask(ask, &mut |head, piece| {
            if is_stream(head) {
                return events.take(piece, log);
            }
            raw.extend_from_slice(piece);
            false
        })
        .await?;
    if !is_stream(&head) {
        return Err(doubao_said_no(read_json(&head, &raw, "Doubao", log)?));
    }
    events.end.unwrap_or_else(|| Err(Failure::new("Incomplete Doubao stream response")))?;
    filled(&events.result, "Doubao")
}
