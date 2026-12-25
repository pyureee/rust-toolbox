//! What the mod sends and does with the answers, with a server made of memory.
use anyhow::Result;
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, HashMap},
    path::PathBuf,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Mutex, Weak,
    },
};
use toolbox_core::{Dispatch, PaddingTable, ProtocolCatalog};
use toolbox_mod_translate_chat::{
    backend::{self, Backend, Request},
    detect::{normalize_na, sanitize, Detector},
    ID, PLUGIN,
};
use toolbox_native::{chat::Chat, client_data::ClientData, game_model::Model, runtime::Runtime};
use toolbox_plugin::{
    api,
    runtime::Scope,
    transport::Wake,
    web::{self, Answer, Reply, Web},
};

type Slot = Mutex<Option<std::result::Result<Answer, String>>>;
struct Asked {
    request: web::Request,
    slot: Weak<Slot>,
    wake: Option<Wake>,
}
impl Asked {
    fn answer(&self, answer: std::result::Result<Answer, String>) {
        // Like the app: nothing rings if the mod let go of the reply.
        if let Some(slot) = self.slot.upgrade() {
            *slot.lock().unwrap() = Some(answer);
            (self.wake.as_ref().unwrap())();
        }
    }
    fn say(&self, status: u16, body: &str) {
        self.answer(Ok(Answer { status, body: body.into() }));
    }
}
#[derive(Default)]
struct Server(Mutex<Vec<Asked>>);
struct Pending(Arc<Slot>);
impl Reply for Pending {
    fn poll(&self) -> Option<std::result::Result<Answer, String>> {
        self.0.lock().unwrap().take()
    }
}
impl Web for Server {
    fn send(&self, request: web::Request, wake: Option<Wake>) -> Result<Box<dyn Reply>> {
        let slot = Arc::new(Slot::default());
        self.0.lock().unwrap().push(Asked { request, slot: Arc::downgrade(&slot), wake });
        Ok(Box::new(Pending(slot)))
    }
}
impl Server {
    fn next(&self) -> Asked {
        self.0.lock().unwrap().remove(0)
    }
}
fn request(id: u64, text: &str) -> Request {
    Request { id, text: text.into(), target: "de".into(), source: "auto".into() }
}
fn source() -> Option<PathBuf> {
    toolbox_native::test_env::reference_path("mods/translate-chat")
}

#[test]
fn language_detection_sanitization_and_all_normalization_entries_match_source() {
    let Some(source) = source() else { return; };
    let Some(reference) =
        toolbox_native::test_env::docs_json("native-translation-text-reference.json")
    else {
        return;
    };
    let detector = Detector::with_locale(&source, reference["locale"].as_str().unwrap()).unwrap();
    for case in reference["cases"].as_array().unwrap() {
        let text = case["text"].as_str().unwrap();
        assert_eq!(sanitize(text), case["sanitized"], "sanitize {text:?}");
        assert_eq!(normalize_na(text), case["normalized"], "normalize {text:?}");
        let actual = detector.detect(text);
        let expected = case["scores"].as_array().unwrap();
        assert_eq!(actual.len(), expected.len(), "language count {text:?}");
        for ((language, score), expected) in actual.into_iter().zip(expected) {
            assert_eq!(json!(language), expected[0], "language {text:?}");
            assert!(
                (score - expected[1].as_f64().unwrap()).abs() < 1e-12,
                "score {text:?}"
            );
        }
    }
    assert_eq!(
        normalize_na(reference["normalization"]["text"].as_str().unwrap()),
        reference["normalization"]["output"]
    );
}
#[test]
fn the_language_is_detected_and_compared() {
    let Some(source) = source() else { return };
    let detector = Detector::with_locale(&source, "en-US").unwrap();
    assert!(detector.same_language("какой это язык", "ru"));
    assert!(!detector.same_language("какой это язык", "de"));
    assert!(detector.detect("ab").is_empty());
}
#[test]
fn chat_markup_is_removed_and_letters_are_made_plain() {
    // Everything from a "<" to the next ">" goes, as in the original.
    assert_eq!(sanitize("<FONT>a &lt;b&gt; 1 < 2</FONT> \u{a0}"), "a b 1");
    assert_eq!(sanitize("<>x"), "<>x");
    assert_eq!(normalize_na("Grüße 你好 "), normalize_na("Grüße"));
    assert!(normalize_na("Grüße").is_ascii());
}
#[test]
fn the_source_request_is_preserved_and_the_answer_wakes_the_mod() {
    let server = Arc::new(Server::default());
    let rang = Arc::new(AtomicU64::new(0));
    let count = rang.clone();
    let wake = Arc::new(Mutex::new(Some(Arc::new(move || {
        count.fetch_add(1, Ordering::AcqRel);
    }) as Wake)));
    let client = Backend::new(Some(server.clone()), wake);
    client.submit(request(1, "snow 雪 & +")).unwrap();
    assert!(client.take().is_empty());
    let asked = server.next();
    assert_eq!(asked.request.method, "POST");
    assert_eq!(
        asked.request.url,
        "https://translate.google.com/translate_a/single?client=at&dt=t&dt=ld&dt=qca&dt=rm&dt=bd&dj=1&hl=de&ie=UTF-8&oe=UTF-8&inputm=2&otf=2&iid=1dd3b944-fa62-4b55-b330-74909a99969e"
    );
    assert_eq!(asked.request.url, backend::url(backend::ENDPOINT, "de"));
    assert_eq!(
        asked.request.headers,
        [
            ("content-type".to_owned(), "application/x-www-form-urlencoded;charset=utf-8".to_owned()),
            ("user-agent".to_owned(), backend::AGENT.to_owned()),
        ]
    );
    assert_eq!(
        String::from_utf8(asked.request.body.clone()).unwrap(),
        "sl=auto&tl=de&q=snow+%E9%9B%AA+%26+%2B"
    );
    assert_eq!((asked.request.timeout_ms, asked.request.max_bytes), (15_000, 1024 * 1024));
    asked.say(200, r#"{"sentences":[{"trans":"Hallo Welt"}]}"#);
    assert_eq!(rang.load(Ordering::Acquire), 1);
    let results = client.take();
    assert_eq!(results.len(), 1);
    assert_eq!(results[0].id, 1);
    assert_eq!(results[0].result, Ok(Some("Hallo Welt".into())));
    assert!(client.take().is_empty());
    client.close();
    assert!(client.submit(request(1, "snow 雪 & +")).is_err());
}
#[test]
fn answers_come_in_their_own_order_and_failures_are_passed_on() {
    let server = Arc::new(Server::default());
    let client = Backend::new(Some(server.clone()), Default::default());
    for id in 1..=3 {
        client.submit(request(id, "hello")).unwrap();
    }
    let (one, two, three) = (server.next(), server.next(), server.next());
    three.answer(Err("no route".into()));
    one.say(429, "<html>");
    // Only the text of the answer counts, not its status.
    two.say(500, r#"{"sentences":[{"trans":"Hallo"}]}"#);
    let results: Vec<_> = client.take().into_iter().map(|done| (done.id, done.result)).collect();
    assert_eq!(results[0], (3, Err("no route".into())));
    assert_eq!(results[1].0, 1);
    assert!(results[1].1.as_ref().unwrap_err().starts_with("Invalid translation response JSON: "));
    assert_eq!(results[2], (2, Ok(Some("Hallo".into()))));
}
#[test]
fn no_more_than_128_requests_wait() {
    let server = Arc::new(Server::default());
    let client = Backend::new(Some(server.clone()), Default::default());
    for id in 0..128 {
        client.submit(request(id, "hello")).unwrap();
    }
    assert!(client.submit(request(128, "hello")).is_err());
    server.next().say(200, "{}");
    assert_eq!(client.take().len(), 1);
    client.submit(request(128, "hello")).unwrap();
    assert!(Backend::new(None, Default::default()).submit(request(0, "hello")).is_err());
}
#[test]
fn closing_lets_go_of_the_waiting_requests() {
    let server = Arc::new(Server::default());
    let client = Backend::new(Some(server.clone()), Default::default());
    client.submit(request(1, "hello")).unwrap();
    let asked = server.next();
    assert_eq!(asked.slot.strong_count(), 1);
    client.close();
    assert_eq!(asked.slot.strong_count(), 0);
    asked.say(200, r#"{"sentences":[{"trans":"Hallo"}]}"#);
    assert!(client.take().is_empty());
}
#[test]
fn settings_upgrade_preserves_unknown_data_and_provider_failures_are_explicit() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("config.json");
    std::fs::write(&path,r#"{"version":1,"root":"keep","data":{"enabled":false,"sourceLang":"ru","targetLang":"de","custom":{"x":1},"sendMode":true,"sendLang":"ja"}}"#).unwrap();
    let settings = toolbox_native::settings::Settings::load(&path, "translate-chat").unwrap();
    assert_eq!(
        settings.data(),
        json!({"enabled":false,"sourceLang":"ru","targetLang":"de","custom":{"x":1},"sendMode":false,"sendLang":"en"})
    );
    settings.save().unwrap();
    let disk: Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
    assert_eq!(disk["root"], "keep");
    assert!(backend::parse(b"not json").is_err());
    assert!(backend::parse(br#"{"sentences":[]}"#).is_err());
    assert_eq!(
        backend::parse(br#"{"sentences":[{"trans":null}]}"#).unwrap(),
        Some("null".into())
    );
    assert_eq!(
        backend::parse(br#"{"sentences":[{}]}"#).unwrap(),
        Some("undefined".into())
    );
}

struct NoQueries;
impl api::Broker for NoQueries {
    fn request(&self, _: u64, _: &api::Owner, _: api::Request, _: u64) -> Result<Box<dyn api::Ticket>> {
        anyhow::bail!("Not in this test")
    }
    fn request_streamed(
        &self,
        _: u64,
        _: &api::Owner,
        _: api::Request,
        _: u64,
        _: api::RawParser,
    ) -> Result<Box<dyn api::StreamTicket>> {
        anyhow::bail!("Not in this test")
    }
    fn bind_waker(&self, _: &api::Owner, _: api::WakeSlot) -> Result<Box<dyn api::WakeRegistration>> {
        anyhow::bail!("Not in this test")
    }
}
/// The whole mod in a connection without a game.
struct Game {
    dispatch: Dispatch,
    runtime: Runtime,
    port: api::Port,
    server: Arc<Server>,
    settings: Arc<toolbox_native::settings::Settings>,
    _root: tempfile::TempDir,
}
impl Game {
    fn open(publisher: &str) -> Option<Self> {
        let reference = toolbox_native::test_env::reference_dir()?;
        let root = tempfile::tempdir().unwrap();
        let data = root.path().join("modules/translate-chat/lib/language-detector/data");
        std::fs::create_dir_all(&data).unwrap();
        for name in ["lang.json", "unicode_blocks.json"] {
            std::fs::copy(source()?.join("lib/language-detector/data").join(name), data.join(name)).unwrap();
        }
        let catalog = Arc::new(ProtocolCatalog::load(&reference.join("data"), "pc", 100).unwrap());
        let mut dispatch = Dispatch::new(catalog, Arc::new(PaddingTable::default()), 376012, 100, 2, "pc", true);
        let mut runtime = Runtime::default();
        let clock: api::Millis = Arc::new(|| 1_000);
        runtime.set_clock(clock.clone());
        let bank = toolbox_native::settings::Bank::new(root.path());
        let chat = Chat::install(&mut runtime, &mut dispatch, bank.get("command").unwrap(), "gf", "live").unwrap();
        let state = runtime.load("tera-game-state", Scope::Network(1)).unwrap();
        let game = toolbox_native::game::GameState::install(&mut runtime, &state, &mut dispatch, Arc::new(std::time::Instant::now)).unwrap();
        let broker = toolbox_native::query::Broker::new(Arc::new(|_, _, _| Ok(())), clock.clone());
        let data = ClientData::start(1, 100, broker).unwrap();
        let model = Model::install(data, &mut runtime, &state, &mut dispatch, clock.clone()).unwrap();
        let server = Arc::new(Server::default());
        let random: api::Random = Arc::new(|| 0.5);
        let services = api::Services {
            wake: Default::default(),
            publisher: publisher.into(),
            settings: bank.clone(),
            random: random.clone(),
            game,
            model: Some(Arc::new(api::Model {
                me: model.me.clone(),
                inventory: model.inventory.clone(),
                party: model.party.clone(),
                glyphs: model.glyphs.clone(),
                talents: model.talents.clone(),
                contract: model.contract.clone(),
                start: Arc::new(|_, _| Ok(())),
            })),
            client: Some(api::ClientServices {
                game_pid: 0,
                client_id: 1,
                server_id: json!(1),
                server_name: "Tera Europe MT".into(),
                language: "eur".into(),
                queries: Arc::new(NoQueries),
                data: None,
                settings: bank.clone(),
                random,
                web: server.clone(),
            }),
            ping: Arc::new(|| None),
            library: Arc::new(|| None),
            labels: Arc::new(HashMap::new()),
            lancer_blocks_predicted: Default::default(),
        };
        let owner = runtime.load(ID, Scope::Network(1)).unwrap();
        let mut kit = toolbox_native::plugins::host::runtime(&runtime);
        let port = (PLUGIN.install)(root.path(), &mut kit, &owner, &mut dispatch, chat, clock, &services).unwrap();
        let settings = bank.get(ID).unwrap();
        Some(Self { dispatch, runtime, port, server, settings, _root: root })
    }
    /// Whether the message passed.
    fn packet(&mut self, name: &str, version: u32, value: Value) -> bool {
        let fields = toolbox_native::packet::event(&mut self.dispatch, name, version, &value).unwrap();
        let raw = self.dispatch.write_packet_bytes(name, Some(version), &fields).unwrap();
        self.dispatch.handle(raw, name.starts_with('S'), false).unwrap().is_some()
    }
    fn hear(&mut self, text: &str) -> bool {
        self.packet("S_CHAT", 3, json!({"channel":1,"gameId":222,"name":"Other","message":text}))
    }
    fn write(&mut self, text: &str) -> bool {
        self.packet("C_CHAT", 1, json!({"channel":1,"message":text}))
    }
    /// The texts that were added to the chat since the last time.
    fn added(&mut self, name: &str, version: u32) -> Vec<String> {
        (self.port.poll.as_ref().unwrap())(&mut self.dispatch).unwrap();
        assert!(self.dispatch.hook_errors.is_empty(), "{:?}", self.dispatch.hook_errors);
        let mut texts = vec![];
        for packet in std::mem::take(&mut self.dispatch.emitted_packets) {
            if self.dispatch.name_for_opcode(packet.opcode) == Some(name) {
                let fields: BTreeMap<_, _> = self.dispatch.parse_packet(name, Some(version), &packet.data).unwrap();
                texts.push(toolbox_native::game_model::value(&fields["message"]).as_str().unwrap().to_owned());
            }
        }
        texts
    }
    fn body(asked: &Asked) -> String {
        String::from_utf8(asked.request.body.clone()).unwrap()
    }
}
fn translation(text: &str) -> String {
    json!({"sentences":[{"trans":text}]}).to_string()
}
#[test]
fn the_mod_translates_both_ways_and_stops_cleanly() {
    let Some(mut game) = Game::open("gf") else { return };
    let text = "<FONT>какой это язык</FONT>";
    let query = "&q=%D0%BA%D0%B0%D0%BA%D0%BE%D0%B9+%D1%8D%D1%82%D0%BE+%D1%8F%D0%B7%D1%8B%D0%BA";
    game.settings.change("enabled", json!(true), false).unwrap();
    game.settings.change("sourceLang", json!("auto"), false).unwrap();
    game.settings.change("targetLang", json!("de"), false).unwrap();
    game.settings.change("sendLang", json!("fr"), false).unwrap();
    game.settings.change("sendMode", json!(false), false).unwrap();

    assert!(game.hear(text));
    assert!(game.added("S_CHAT", 3).is_empty());
    let asked = game.server.next();
    assert_eq!(Game::body(&asked), format!("sl=auto&tl=de{query}"));
    asked.say(200, &translation("Grüße"));
    assert_eq!(game.added("S_CHAT", 3), ["<FONT>(Translated) Grüße</FONT>"]);

    // The same text, or an error: nothing is added.
    assert!(game.hear(text));
    game.server.next().say(200, &translation("какой это язык"));
    assert!(game.hear(text));
    game.server.next().answer(Err("no route".into()));
    assert!(game.added("S_CHAT", 3).is_empty());

    assert!(game.write(text), "Your own words aren't translated yet");
    game.settings.change("sendMode", json!(true), false).unwrap();
    assert!(!game.write(text), "They wait for the answer");
    let asked = game.server.next();
    assert_eq!(Game::body(&asked), format!("sl=auto&tl=fr{query}"));
    asked.say(200, &translation("quelle langue"));
    assert_eq!(game.added("C_CHAT", 1), ["<FONT>quelle langue</FONT>"]);
    assert!(!game.write(text));
    game.server.next().answer(Err("no route".into()));
    assert_eq!(game.added("C_CHAT", 1), [text], "The original words are sent then");

    assert!(game.hear(text));
    let asked = game.server.next();
    assert_eq!(asked.slot.strong_count(), 1);
    (game.port.cleanup.as_ref().unwrap())();
    assert_eq!(asked.slot.strong_count(), 0);
    asked.say(200, &translation("Grüße"));
    assert!(game.added("S_CHAT", 3).is_empty());
    assert!(game.runtime.errors().is_empty());
}
#[test]
fn translations_are_plain_letters_on_eme() {
    let Some(mut game) = Game::open("eme") else { return };
    game.settings.change("enabled", json!(true), false).unwrap();
    game.settings.change("targetLang", json!("de"), false).unwrap();
    assert!(game.hear("какой это язык"));
    game.server.next().say(200, &translation("你好"));
    assert!(game.hear("какой это язык"));
    game.server.next().say(200, &translation("Hallo 你"));
    assert_eq!(game.added("S_CHAT", 3), ["<FONT>(Translated) Hallo</FONT>"]);
}
