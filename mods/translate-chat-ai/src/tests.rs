use super::*;
use crate::{
    context::Entry,
    options::defaults,
    services::{add, choose, set_models, Provider},
    web::{Ask, Head, Later, Take},
};
use serde_json::json;
use std::{future::Future, sync::Mutex};

/// A web where the test answers.
pub struct Fake<F> {
    pub asked: Mutex<Vec<Ask>>,
    answer: F,
}
impl<F: Fn(&Ask) -> Result<(u16, Vec<(&'static str, String)>, String), Kind> + Send + Sync> Fake<F> {
    pub fn new(answer: F) -> Self {
        Self { asked: Mutex::default(), answer }
    }
    fn body(&self, at: usize) -> Value {
        serde_json::from_str(self.asked.lock().unwrap()[at].body.as_ref().unwrap()).unwrap()
    }
}
impl<F: Fn(&Ask) -> Result<(u16, Vec<(&'static str, String)>, String), Kind> + Send + Sync> Web for Fake<F> {
    fn ask<'a>(&'a self, ask: Ask, take: Take<'a>) -> Later<'a, Result<Head, Failure>> {
        Box::pin(async move {
            let answer = (self.answer)(&ask);
            self.asked.lock().unwrap().push(ask);
            // Never answers.
            let (status, headers, body) = match answer {
                Err(Kind::Other) => std::future::pending().await,
                other => other.map_err(|kind| Failure::of(kind, "no"))?,
            };
            let headers = headers.into_iter().map(|(name, value)| (name.to_owned(), value)).collect();
            let head = Head { status, reason: String::new(), headers };
            for piece in body.as_bytes().chunks(7) {
                if take(&head, piece) {
                    break;
                }
            }
            Ok(head)
        })
    }
}
fn ok(body: Value) -> Result<(u16, Vec<(&'static str, String)>, String), Kind> {
    Ok((200, vec![], body.to_string()))
}
fn wait<T>(work: impl Future<Output = T>) -> T {
    // The clock jumps ahead whenever everything waits.
    let runtime = tokio::runtime::Builder::new_current_thread().enable_time().start_paused(true).build().unwrap();
    runtime.block_on(work)
}
fn service(name: &str) -> Service {
    let mut data = defaults();
    if name == "deepl" {
        add(&mut data, name, "https://api-free.deepl.com", "secret", Provider::DeepL).unwrap();
    }
    if name == "mine" {
        add(&mut data, name, "https://ai.example/v1", "secret", Provider::Ai).unwrap();
        set_models(&mut data, name, &["org/model-x".into()]).unwrap();
    }
    choose(&mut data, Way::Receive, name, "").unwrap();
    Service::of(&data, Way::Receive)
}
fn request(web: &dyn Web, name: &str, source: &str, target: &str, before: &Before) -> Result<String, Failure> {
    let service = service(name);
    let request = Request { text: "a <b> & c", source, target, pick: &service.pick, thinking: "default", before };
    wait(providers::translate(web, &request, &Log::default()))
}
fn plain(web: &dyn Web, name: &str, source: &str, target: &str) -> Result<String, Failure> {
    request(web, name, source, target, &Before::default())
}
fn query(ask: &Ask) -> Vec<(String, String)> {
    reqwest::Url::parse(&ask.url).unwrap().query_pairs().into_owned().collect()
}
fn pairs(list: &[(&str, &str)]) -> Vec<(String, String)> {
    list.iter().map(|(a, b)| ((*a).to_owned(), (*b).to_owned())).collect()
}

#[test]
fn the_simple_sites_get_what_they_expect() {
    let web = Fake::new(|_| ok(json!([[["eins ", "x"], ["zwei", "y"], [null, null]], null, "en"])));
    assert_eq!(plain(&web, "google", "zh-Hans", "zh-Hant").unwrap(), "eins zwei");
    let google = pairs(&[("client", "gtx"), ("sl", "zh"), ("tl", "zh-TW"), ("dt", "t"), ("q", "a <b> & c")]);
    assert_eq!(query(&web.asked.lock().unwrap()[0]), google);

    let web = Fake::new(|_| ok(json!([{"translations":[{"text":" a &lt;b&gt; &amp; c "}]}])));
    assert_eq!(plain(&web, "microsoft", "auto", "no").unwrap(), "a <b> & c");
    assert_eq!(web.body(0), json!(["a &lt;b&gt; &amp; c"]));
    assert_eq!(query(&web.asked.lock().unwrap()[0]), pairs(&[("from", ""), ("to", "nb"), ("isEnterpriseClient", "false")]));

    let web = Fake::new(|_| ok(json!({"status":200,"content":{"translations":[{"translation":"x "},{"translation":"y"}]}})));
    assert_eq!(plain(&web, "lara", "zh-Hans", "no").unwrap(), "x y");
    assert_eq!((web.body(0)["source"].clone(), web.body(0)["target"].clone()), (json!("zh-CN"), json!("nb-NO")));
    assert_eq!(plain(&web, "lara", "en", "ku").unwrap_err().kind, Kind::UnsupportedTarget("ku".into()));
    let web = Fake::new(|_| ok(json!({"status":429})));
    assert_eq!(plain(&web, "lara", "en", "de").unwrap_err().status, Some(429));

    let web = Fake::new(|_| ok(json!({"code":200,"text":["x"]})));
    assert_eq!(plain(&web, "yandex", "zh-Hant", "de").unwrap(), "x");
    let asked = query(&web.asked.lock().unwrap()[0]);
    assert!(asked[0].1.len() == 36 && asked[0].1.ends_with("-0-0"), "{asked:?}");
    assert_eq!(asked[1..], pairs(&[("srv", "android"), ("target_lang", "de"), ("text", "a <b> & c"), ("source_lang", "zh")]));
    assert!(plain(&web, "yandex", "en", "zh-Hant").is_err());
    let web = Fake::new(|_| Ok((503, vec![], "<html>".into())));
    assert_eq!(plain(&web, "yandex", "en", "de").unwrap_err().status, Some(503));
}

#[test]
fn alibaba_asks_for_a_token_first() {
    let web = Fake::new(|ask| match ask.body {
        None => ok(json!({"token":"abc-1","headerName":"X-XSRF-TOKEN"})),
        Some(_) => ok(json!({"success":true,"data":{"translateText":"x &#39;y&#39;"}})),
    });
    assert_eq!(plain(&web, "alibaba", "en", "zh-Hant").unwrap(), "x 'y'");
    let asked = web.asked.lock().unwrap();
    let form = asked[1].body.as_ref().unwrap();
    assert!(form.contains("name=\"tgtLang\"\r\n\r\nzh-tw\r\n") && form.contains("name=\"_csrf\"\r\n\r\nabc-1\r\n"));
    assert!(asked[1].headers.contains(&("X-XSRF-TOKEN".into(), "abc-1".into())));
    // A header with a line break could change the request.
    let web = Fake::new(|_| ok(json!({"token":"a\r\nX: y","headerName":"X-A"})));
    assert!(plain(&web, "alibaba", "en", "de").is_err());
}

#[test]
fn deepl_gets_the_key_only_at_its_own_address() {
    let entry = |message: &str, original: Option<&str>| Entry::sample("Ann", message, original);
    let before = Before { entries: vec![entry("old", None), entry("hallo", Some("hello"))], ..Before::default() };
    let web = Fake::new(|_| ok(json!({"translations":[{"text":"x"}]})));
    assert_eq!(request(&web, "deepl", "zh-Hant", "en", &before).unwrap(), "x");
    assert_eq!(
        web.body(0),
        json!({"text":["a <b> & c"],"target_lang":"EN-US","source_lang":"ZH","context":"[Ann]: old\n[Ann]: hello -> hallo"})
    );
    let asked = web.asked.lock().unwrap()[0].clone();
    assert!(!asked.follow && asked.url == "https://api-free.deepl.com/v2/translate");
    let web = Fake::new(|_| Ok((302, vec![("location", "https://evil.example".into())], String::new())));
    assert_eq!(request(&web, "deepl", "en", "de", &before).unwrap_err().status, Some(302));
    // Only the newest messages that fit go along.
    let long = Before { entries: vec![entry(&"\"".repeat(60_000), None), entry("new", None)], ..Before::default() };
    let web = Fake::new(|_| ok(json!({"translations":[{"text":"x"}]})));
    assert!(request(&web, "deepl", "en", "de", &long).is_ok());
    assert_eq!(web.body(0)["context"].as_str().unwrap().len(), 60_000 + "[Ann]: ".len() + "\n[Ann]: new".len());
    let longer = Before { entries: vec![entry(&"\"".repeat(70_000), None), entry("new", None)], ..Before::default() };
    assert!(request(&web, "deepl", "en", "de", &longer).is_ok());
    assert_eq!(web.body(1)["context"], "[Ann]: new");
}

#[test]
fn an_ai_gets_the_same_question_as_from_the_original() {
    let web = Fake::new(|_| ok(json!({"choices":[{"message":{"content":"<think>hm <b></think>\n x \n"}}]})));
    let before = Before {
        entries: vec![Entry::sample("Ann", "hallo", Some("hello"))],
        wanted: true,
        sender: "Bob".into(),
        me: "Me".into(),
    };
    assert_eq!(request(&web, "mine", "en", "zh-Hans", &before).unwrap(), "x");
    let body = web.body(0);
    assert_eq!((&body["model"], &body["temperature"]), (&json!("org/model-x"), &json!(1)));
    assert!(body["messages"][0]["content"].as_str().unwrap().ends_with("it means \"original -> translated\"."));
    assert_eq!(
        body["messages"][1]["content"],
        "[Context: TERA in-game chat window]\n[Plugin user: Me]\n[Recent Chat History]\n[Ann]: hello -> hallo\n\n[Translate Current Message: en -> zh-Hans]\nSender: Bob\nText:\n\"\"\"\na <b> & c\n\"\"\"\nTranslation:"
    );
    let asked = web.asked.lock().unwrap()[0].clone();
    assert_eq!(asked.url, "https://ai.example/v1/chat/completions");
    assert!(asked.headers.contains(&("Authorization".into(), "Bearer secret".into())));
    plain(&web, "mine", "auto", "de").unwrap();
    assert_eq!(
        web.body(1)["messages"][1]["content"],
        "[Context: TERA in-game chat window]\n[Translate Current Message: auto -> de]\nText:\n\"\"\"\na <b> & c\n\"\"\"\nTranslation:"
    );
    for (content, expected) in [
        (json!([{"type":"reasoning","text":"no"},{"type":"text","text":"a"},{"type":"text","text":"b"}]), Some("ab")),
        (json!("<think>never ends"), None),
        (json!(" "), None),
        (json!(null), None),
        (json!("<thinking of you>"), Some("<thinking of you>")),
    ] {
        let web = Fake::new(move |_| ok(json!({"choices":[{"message":{"content":content}}]})));
        assert_eq!(plain(&web, "mine", "en", "de").ok().as_deref(), expected);
    }
}

#[test]
fn index_translate_keeps_its_own_rules() {
    let web = Fake::new(|_| ok(json!({"choices":[{"message":{"content":"thoughts</think> x "}}]})));
    assert_eq!(plain(&web, "index-translate", "en", "de").unwrap(), "x");
    let body = web.body(0);
    assert_eq!(body["model"], "Index-Translate-35B-A3B");
    assert_eq!((&body["temperature"], &body["stream"], &body["chat_template_kwargs"]), (&json!(0), &json!(false), &json!({"enable_thinking":false})));
}

fn event(res: &str) -> String {
    format!("event: json\r\ndata: {}\r\n\r\n", json!({"code":0,"data":{"items":[{"index":0,"res":res}]}}))
}
#[test]
fn doubao_opens_the_site_and_reads_the_last_event() {
    let page = r#"<script>{\"web_id\":\"1234567890123456789\"}</script>"#;
    let doubao = |stream: String| {
        Fake::new(move |ask: &Ask| {
            Ok(match ask.url.as_str() {
                "https://www.doubao.com/" => {
                    (302, vec![("set-cookie", "a=1; x".into()), ("set-cookie", "ttwid=abc%7C1; Path=/".into()), ("location", "/chat/".into())], String::new())
                }
                "https://www.doubao.com/chat/" => (200, vec![], page.into()),
                _ => (200, vec![("content-type", "text/event-stream".into())], stream.clone()),
            })
        })
    };
    let web = doubao(format!(": hi\n\n{}{}event: done\ndata:\n\nnot read", event("ha"), event("hallo Wört")));
    assert_eq!(plain(&web, "doubao-web", "en", "zh-Hant").unwrap(), "hallo Wört");
    let asked = web.asked.lock().unwrap().clone();
    assert!(!asked[0].follow && asked[1].headers.contains(&("Cookie".into(), "ttwid=abc%7C1".into())));
    assert!(query(&asked[2]).contains(&("web_id".into(), "1234567890123456789".into())));
    assert_eq!(web.body(2), json!({"raw_text":["a <b> & c"],"target_lang":"zh-hant","translate_service":"1","frontend_source":1,"scene":2}));
    // An answer that stops in the middle, ends without a text or says no is a failure.
    for stream in [event("ha"), "event: done\ndata:\n\n".into(), "event: json\ndata: {\"code\":710012000}\n\n".into(), "event: other\n\n".into()] {
        assert!(plain(&doubao(stream), "doubao-web", "en", "de").is_err());
    }
    let away = Fake::new(|_: &Ask| Ok((302, vec![("location", "https://evil.example/".into())], String::new())));
    assert!(plain(&away, "doubao-web", "en", "de").is_err());
    assert_eq!(away.asked.lock().unwrap().len(), 1);
}

fn task(first: &str, second: Option<&str>) -> Task {
    Task {
        text: "looking for a healer to run this dungeon".into(),
        source: AUTO.into(),
        target: "de".into(),
        sending: false,
        cached: true,
        first: service(first),
        second: second.map(service),
        before: Before::default(),
    }
}
fn cache() -> (tempfile::TempDir, std::sync::Arc<Cache>) {
    let folder = tempfile::tempdir().unwrap();
    let cache = Cache::open(&cache::file(folder.path()));
    (folder, cache)
}
#[test]
fn the_same_text_is_only_translated_once() {
    let (_folder, cache) = cache();
    let web = Fake::new(|_| ok(json!([[["Heiler gesucht"]]])));
    let go = |task: &Task| wait(run(&web, &cache, &Log::default(), task)).result.unwrap();
    assert_eq!(go(&task("google", None)), Translated { text: "Heiler gesucht".into(), from: From::Service });
    assert_eq!(go(&task("google", None)).from, From::Cache);
    // Found out from the text.
    assert!(query(&web.asked.lock().unwrap()[0]).contains(&("sl".into(), "en".into())));
    assert_eq!(go(&Task { sending: true, ..task("google", None) }).from, From::Service);
    assert_eq!(go(&Task { cached: false, ..task("google", None) }).from, From::Service);
    assert_eq!(go(&Task { target: "en".into(), ..task("google", None) }).from, From::Skipped);
    let chinese = Task { text: "你好,有人一起打副本吗".into(), target: "zh-TW".into(), ..task("google", None) };
    assert_eq!(go(&chinese).from, From::Skipped);
    assert_eq!(web.asked.lock().unwrap().len(), 3);
}
#[test]
fn the_other_service_helps_out() {
    let (_folder, cache) = cache();
    let web = Fake::new(|ask| if ask.url.contains("google") { ok(json!([[["gut"]]])) } else { Err(Kind::Refused) });
    let outcome = wait(run(&web, &cache, &Log::default(), &task("yandex", Some("google"))));
    assert_eq!(outcome.result.unwrap().text, "gut");
    assert_eq!(outcome.first_failure.unwrap().kind, Kind::Refused);
    let outcome = wait(run(&web, &cache, &Log::default(), &Task { cached: false, ..task("yandex", None) }));
    assert_eq!((outcome.result.unwrap_err().kind, outcome.first_failure), (Kind::Refused, None));
}
#[test]
fn nothing_waits_forever() {
    let (_folder, cache) = cache();
    let web = Fake::new(|_| Err(Kind::Other));
    let outcome = wait(run(&web, &cache, &Log::default(), &task("yandex", Some("google"))));
    assert_eq!(outcome.first_failure.unwrap().kind, Kind::RequestTimeout(TIMEOUT));
    assert_eq!(outcome.result.unwrap_err().kind, Kind::RequestTimeout(FALLBACK));
    assert_eq!(wait(test(&web, &Log::default(), &service("lara"), "de")).unwrap_err().kind, Kind::RequestTimeout(TEST));
}
#[test]
fn a_test_uses_a_word_in_another_language() {
    let web = Fake::new(|_| ok(json!([[["Hallo"]]])));
    assert_eq!(wait(test(&web, &Log::default(), &service("google"), "de")).unwrap().0, "Hallo");
    wait(test(&web, &Log::default(), &service("google"), "auto")).unwrap();
    let asked = web.asked.lock().unwrap();
    assert_eq!(query(&asked[0])[1..3], pairs(&[("sl", "en"), ("tl", "de")]));
    assert_eq!(query(&asked[1])[1..3], pairs(&[("sl", "zh"), ("tl", "en")]));
}
#[test]
fn model_lists_come_in_different_shapes() {
    for body in [json!({"data":[{"id":"b"},{"id":"a"},{"id":"b"},{}]}), json!({"models":["b"," a "]})] {
        let web = Fake::new(move |_| ok(body.clone()));
        assert_eq!(wait(providers::models(&web, "https://ai.example/v1", "k")).unwrap(), ["b", "a"]);
    }
    let web = Fake::new(|_| ok(json!({})));
    assert!(wait(providers::models(&web, "https://ai.example/v1", "k")).is_err());
}
/// Asks the real services: `cargo test -p toolbox-mod-translate-chat-ai -- --ignored --nocapture`.
#[test]
#[ignore = "needs the internet"]
fn the_built_in_services_answer() {
    let web = crate::web::Internet::new().unwrap();
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    let mut failed = vec![];
    for service in services::all(&defaults()) {
        let name = service.name.clone();
        for target in ["de", "en"] {
            let pick = Pick { model: service.models.first().cloned().unwrap_or_default(), service: service.clone() };
            let service = Service { pick, thinking: "default".into() };
            match runtime.block_on(test(&web, &Log::default(), &service, target)) {
                Ok((text, time)) => println!("{name} {target}: {text} ({} ms)", time.as_millis()),
                Err(failure) => failed.push(format!("{name} {target}: {} {failure:?}", failure.reason("en"))),
            }
        }
    }
    assert!(failed.is_empty(), "{failed:#?}");
}
