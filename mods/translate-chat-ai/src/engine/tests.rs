use super::*;
use crate::{
    services::{add, choose, set_models, Provider},
    web::{Ask, Head, Later, Take},
};
use std::time::{Duration, Instant};
use toolbox_core::{Dispatch, PaddingTable, ProtocolCatalog};
use toolbox_native::{
    client_data::ClientData,
    game::GameState,
    plugins::host,
    query::Broker,
    runtime::{Runtime as Host, Scope},
    settings::Bank,
};

/// Google and an AI that answer when the test says what.
#[derive(Default)]
struct Fake {
    asked: Mutex<Vec<Ask>>,
    answers: Mutex<Vec<(String, Result<String, Kind>)>>,
}
impl Fake {
    fn answer(&self, text: &str, translation: &str) {
        self.answers.lock().unwrap().push((text.into(), Ok(translation.into())));
    }
    fn fail(&self, text: &str, kind: Kind) {
        self.answers.lock().unwrap().push((text.into(), Err(kind)));
    }
    fn asked(&self) -> usize {
        self.asked.lock().unwrap().len()
    }
}
impl Web for Fake {
    fn ask<'a>(&'a self, ask: Ask, take: Take<'a>) -> Later<'a, Result<Head, Failure>> {
        Box::pin(async move {
            let all = format!("{} {}", ask.url, ask.body.clone().unwrap_or_default());
            let text = all.replace('+', " ").replace("%23", "#");
            let is_ai = ask.body.is_some();
            self.asked.lock().unwrap().push(ask);
            let answer = loop {
                let found = {
                    let mut answers = self.answers.lock().unwrap();
                    let at = answers.iter().position(|(part, _)| text.contains(part));
                    at.map(|at| answers.remove(at).1)
                };
                match found {
                    Some(answer) => break answer.map_err(|kind| Failure::of(kind, "no"))?,
                    None => tokio::time::sleep(Duration::from_millis(1)).await,
                }
            };
            let body = if is_ai { json!({"choices":[{"message":{"content":answer}}]}) } else { json!([[[answer]]]) };
            let head = Head { status: 200, ..Head::default() };
            take(&head, body.to_string().as_bytes());
            Ok(head)
        })
    }
}

struct Game {
    root: tempfile::TempDir,
    runtime: Host,
    dispatch: Dispatch,
    bank: Arc<Bank>,
    port: Port,
    web: Arc<Fake>,
    _game: Arc<GameState>,
}
impl Game {
    fn new(publisher: &str, change: impl FnOnce(&mut Value)) -> Self {
        let root = tempfile::tempdir().unwrap();
        let mut data = crate::options::defaults();
        change(&mut data);
        let folder = root.path().join("modules").join(ID);
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("config.json"), json!({"version":3,"data":data}).to_string()).unwrap();
        let mut runtime = Host::default();
        let clock: Millis = Arc::new(|| 1_000);
        runtime.set_clock(clock.clone());
        let files = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../release/data");
        let catalog = Arc::new(ProtocolCatalog::load(&files, "pc", 100).unwrap());
        let mut dispatch = Dispatch::new(catalog, Arc::new(PaddingTable::default()), 376012, 100, 2, "pc", false);
        let bank = Bank::new(root.path());
        let command = bank.get("command").unwrap();
        command.change("login_message", json!(false), false).unwrap();
        let chat = toolbox_native::chat::Chat::install(&mut runtime, &mut dispatch, command, publisher, "live").unwrap();
        let state = runtime.load("tera-game-state", Scope::Network(1)).unwrap();
        let game = GameState::install(&mut runtime, &state, &mut dispatch, Arc::new(Instant::now)).unwrap();
        let asked = Arc::new(Mutex::new(Value::Null));
        let sent = asked.clone();
        let broker = Broker::new(
            Arc::new(move |_, _, question| {
                *sent.lock().unwrap() = question;
                Ok(())
            }),
            clock.clone(),
        );
        let client = ClientData::start(1, 100, broker.clone()).unwrap();
        // Who can play, and nothing about anything else.
        let players = json!([{"attributes":{"id":10101,"class":"warrior","race":"human","gender":"male"}}]);
        for rows in std::iter::once(players).chain(std::iter::repeat_n(json!([]), 6)) {
            let id = asked.lock().unwrap()["id"].clone();
            broker.receive(1, json!({"id":id,"success":true,"data":rows})).unwrap();
            client.poll().unwrap();
        }
        let model = toolbox_native::game_model::Model::install(client, &mut runtime, &state, &mut dispatch, clock).unwrap();
        let services = toolbox_native::ports::Services {
            shared: Default::default(),
            wake: Default::default(),
            ping: Default::default(),
            tcp_stats: Default::default(),
            library: Default::default(),
            publisher: publisher.into(),
            game: game.clone(),
            model: Some(model),
            client: None,
            settings: bank.clone(),
            random: Arc::new(|| 0.5),
            labels: Default::default(),
            reloadable: Default::default(),
            lancer_blocks_predicted: Default::default(),
            ping_cache: Default::default(),
        };
        let owner = runtime.load(ID, Scope::Network(1)).unwrap();
        let web = Arc::new(Fake::default());
        let port = install_with(
            root.path(),
            &mut host::runtime(&runtime),
            &owner,
            &mut dispatch,
            chat,
            &host::services(ID, &services),
            web.clone(),
        )
        .unwrap();
        let mut game = Self { root, runtime, dispatch, bank, port, web, _game: game };
        game.packet("S_LOGIN", 14, json!({"gameId":1001,"templateId":10101,"playerId":42,"name":"Me","level":70,"alive":true}));
        game.packet("S_SPAWN_ME", 3, json!({}));
        // Toolbox holds back what mods say in the first two seconds.
        for time in [1_000, 9_000] {
            game.runtime.advance(&mut game.dispatch, time).unwrap();
        }
        game.said();
        game
    }
    /// Returns whether the message goes on.
    fn packet(&mut self, name: &str, version: u32, value: Value) -> bool {
        let event = toolbox_native::packet::event(&mut self.dispatch, name, version, &value).unwrap();
        let raw = self.dispatch.write_packet_bytes(name, Some(version), &event).unwrap();
        self.dispatch.handle(raw, name.starts_with('S'), false).unwrap().is_some()
    }
    fn hear(&mut self, channel: u32, name: &str, text: &str) -> bool {
        self.packet("S_CHAT", 3, json!({"channel":channel,"gameId":222,"name":name,"message":format!("<FONT>{text}</FONT>")}))
    }
    fn write(&mut self, channel: u32, text: &str) -> bool {
        self.packet("C_CHAT", 1, json!({"channel":channel,"message":format!("<FONT>{text}</FONT>")}))
    }
    fn poll(&mut self) {
        self.port.poll.clone().unwrap()(&mut self.dispatch).unwrap();
    }
    /// Everything the mod added since the last time, in order.
    fn said(&mut self) -> Vec<String> {
        self.poll();
        let packets = std::mem::take(&mut self.dispatch.emitted_packets);
        let mut said = vec![];
        for packet in packets {
            let Some(name) = self.dispatch.name_for_opcode(packet.opcode).map(str::to_owned) else { continue };
            if !matches!(name.as_str(), "S_CHAT" | "S_WHISPER" | "S_PRIVATE_CHAT" | "C_CHAT" | "C_WHISPER") {
                continue;
            }
            let version = if name.starts_with('C') || name == "S_PRIVATE_CHAT" { 1 } else { 3 };
            let event = self.dispatch.parse_packet(&name, Some(version), &packet.data).unwrap();
            said.push(format!("{name} {}", text::plain(text_of(&event, "message"))));
        }
        said
    }
    /// Waits until the mod said this much.
    fn wait(&mut self, count: usize) -> Vec<String> {
        let (start, mut said) = (Instant::now(), vec![]);
        while said.len() < count {
            assert!(start.elapsed() < Duration::from_secs(10), "Only {said:?}");
            said.extend(self.said());
            std::thread::sleep(Duration::from_millis(1));
        }
        assert_eq!(said.len(), count, "{said:?}");
        said
    }
    fn wait_asked(&mut self, count: usize) {
        let start = Instant::now();
        while self.web.asked() < count {
            assert!(start.elapsed() < Duration::from_secs(10));
            self.poll();
            std::thread::sleep(Duration::from_millis(1));
        }
        assert_eq!(self.web.asked(), count);
    }
    fn change(&mut self, key: &str, value: Value) {
        self.bank.get(ID).unwrap().change(key, value, false).unwrap();
    }
}
fn with_ai(data: &mut Value) {
    add(data, "mine", "https://ai.example/v1", "secret", Provider::Ai).unwrap();
    set_models(data, "mine", &["org/model-x-chat".into()]).unwrap();
    choose(data, Way::Receive, "mine", "").unwrap();
    choose(data, Way::Send, "mine", "").unwrap();
}
const HELLO: &str = "wo ist der Heiler heute";
const BYE: &str = "wir gehen jetzt alle nach Hause";

#[test]
fn messages_from_others_are_shown_in_order() {
    let mut game = Game::new("gf", |_| ());
    assert!(game.hear(1, "Ann", HELLO) && game.hear(1, "Bob", BYE));
    game.wait_asked(2);
    game.web.answer("alle", "bye");
    std::thread::sleep(Duration::from_millis(30));
    assert!(game.said().is_empty());
    game.web.answer("Heiler", "hello");
    assert_eq!(game.wait(2), ["S_CHAT (Google) hello", "S_CHAT (Google) bye"]);
    // The second time it is known.
    game.hear(1, "Ann", HELLO);
    assert_eq!(game.wait(1), ["S_CHAT (Cache) hello"]);
    // Nothing for your own ones, the right language, or when it is off.
    assert!(game.packet("S_CHAT", 3, json!({"channel":1,"gameId":1001,"name":"Me","message":HELLO})));
    assert!(game.packet("S_PRIVATE_CHAT", 1, json!({"channel":5,"authorName":"Me","message":HELLO})));
    assert!(game.hear(1, "Ann", "who wants to run a dungeon with me"));
    game.change("enabled", json!(false));
    assert!(game.hear(1, "Ann", "noch ein anderer Satz"));
    std::thread::sleep(Duration::from_millis(30));
    assert!(game.said().is_empty());
    assert_eq!(game.web.asked(), 2);
}

#[test]
fn your_own_messages_wait_for_their_turn() {
    let mut game = Game::new("gf", |_| ());
    assert!(!game.write(1, HELLO) && !game.write(1, BYE) && !game.write(2, "guten Morgen zusammen"));
    game.wait_asked(2);
    game.web.answer("Morgen", "good morning");
    assert_eq!(game.wait(2), ["C_CHAT good morning", "S_PRIVATE_CHAT [translate-chat-ai] (Google) guten Morgen zusammen"]);
    game.web.answer("Heiler", "hello");
    game.web.answer("alle", "bye");
    let said = game.wait(4);
    assert_eq!([&said[0], &said[2]], ["C_CHAT hello", "C_CHAT bye"]);
    // A # sends it as it is. So do links and Toolbox's own channel.
    assert!(!game.write(1, "nicht so#"));
    assert_eq!(game.said(), ["C_CHAT nicht so"]);
    assert!(!game.write(1, "<ChatLinkAction param=\"1#2\">&lt;Schwert&gt;</ChatLinkAction>"));
    assert_eq!(game.said(), ["C_CHAT Schwert"]);
    assert!(!game.write(1, "this one is in English already"));
    assert_eq!(game.wait(1), ["C_CHAT this one is in English already"]);
    let asked = game.web.asked();
    game.write(18, HELLO);
    assert!(game.said().iter().all(|line| !line.starts_with("C_CHAT")));
    assert_eq!(game.web.asked(), asked);
    game.change("sendMode", json!(false));
    assert!(game.write(1, HELLO));
    assert!(game.said().is_empty());
}

#[test]
fn failures_are_told() {
    let mut game = Game::new("gf", |data| choose(data, Way::Fallback, "mine", "").or_else(|_| {
        add(data, "mine", "https://ai.example/v1", "k", Provider::Ai)?;
        set_models(data, "mine", &["m".into()])?;
        choose(data, Way::Fallback, "mine", "")
    }).unwrap());
    let reason = |key: &str| say("en", key, &[]);
    game.web.fail("googleapis", Kind::Refused);
    game.web.answer("ai.example", "hello");
    game.hear(1, "Ann", HELLO);
    assert_eq!(game.wait(1), [format!("S_CHAT (m, {}) hello", reason("connectionRefusedError"))]);
    game.web.fail("googleapis", Kind::Refused);
    game.web.fail("ai.example", Kind::NoSuchHost);
    assert!(!game.write(1, BYE));
    let both = format!("{} / {}", reason("connectionRefusedError"), reason("dnsResolutionError"));
    assert_eq!(game.wait(1), [format!("S_PRIVATE_CHAT [translate-chat-ai] {}", say("en", "translationSendFailed", &[BYE, &both]))]);
}

#[test]
fn an_ai_sees_what_was_said_in_the_channel() {
    let mut game = Game::new("gf", |data| {
        with_ai(data);
        data["context"]["receiveMaxMessages"] = 2.into();
        data["context"]["sendMaxMessages"] = 5.into();
    });
    let heard = |game: &mut Game, name: &str, text: &str, answer: &str| {
        game.web.answer("ai.example", answer);
        game.hear(3, name, text);
        game.wait(1).remove(0)
    };
    assert_eq!(heard(&mut game, "Ann", HELLO, "hello"), "S_CHAT (model-x) hello");
    assert_eq!(heard(&mut game, "Bob", BYE, "bye"), "S_CHAT (model-x +1) bye");
    game.web.answer("ai.example", "good morning");
    game.write(3, "guten Morgen zusammen");
    assert_eq!(game.wait(2)[1], "S_PRIVATE_CHAT [translate-chat-ai] (model-x +2) guten Morgen zusammen");
    assert_eq!(heard(&mut game, "Cid", "das ist noch eine Nachricht", "one more"), "S_CHAT (model-x +2) one more");
    let body = game.web.asked.lock().unwrap()[3].body.clone().unwrap();
    let body: Value = serde_json::from_str(&body).unwrap();
    let question = body["messages"][1]["content"].as_str().unwrap();
    let before = format!("[Plugin user: Me]\n[Recent Chat History]\n[Bob]: {BYE}\n[Me]: guten Morgen zusammen -> good morning\n\n");
    assert!(question.contains(&before) && question.contains("Sender: Cid\n"), "{question}");
    // Another channel has its own.
    game.web.answer("ai.example", "x");
    game.hear(4, "Ann", "etwas ganz anderes hier");
    assert_eq!(game.wait(1), ["S_CHAT (model-x) x"]);
}

#[test]
fn what_is_not_wanted_any_more_stops() {
    let mut game = Game::new("gf", |_| ());
    let cancelled = |count: &str| format!("S_PRIVATE_CHAT [translate-chat-ai] {}", say("en", "translationQueueCancelled", &[count]));
    game.packet("S_JOIN_PRIVATE_CHANNEL", 2, json!({"index":1,"channelId":77,"name":"x"}));
    assert!(!game.write(12, HELLO) && !game.write(12, BYE));
    game.wait_asked(1);
    // Another channel took its place: the messages must not go there.
    game.packet("S_JOIN_PRIVATE_CHANNEL", 2, json!({"index":1,"channelId":78,"name":"y"}));
    assert_eq!(game.said(), [cancelled("2")]);
    game.write(1, HELLO);
    game.hear(1, "Ann", BYE);
    game.change("sendMode", json!(false));
    assert_eq!(game.said(), [cancelled("1")]);
    game.web.answer("alle", "bye");
    assert_eq!(game.wait(1), ["S_CHAT (Google) bye"]);
}

#[test]
fn plain_letters_for_north_america() {
    let mut game = Game::new("eme", |data| data["targetLang"] = "fr".into());
    game.web.answer("Heiler", "Où est le guérisseur 你");
    game.hear(1, "Ann", HELLO);
    assert_eq!(game.wait(1), ["S_CHAT (Google) Ou est le guerisseur"]);
}

#[test]
fn the_page_sees_what_happens() {
    let mut game = Game::new("gf", with_ai);
    let desk = game.bank.desks.of(ID).remove(0);
    game.change("context", json!({"receiveMaxMessages":5,"sendMaxMessages":5,"includeOriginal":true}));
    desk.send(json!({"log":true,"page":1}));
    game.web.answer("ai.example", "hello");
    game.hear(1, "Ann", HELLO);
    game.wait(1);
    let view = desk.view();
    assert_eq!((&view["log"], &view["receive"], &view["send"]), (&json!(true), &json!({"model":"org/model-x-chat"}), &json!(null)));
    assert_eq!((&view["context"]["total"], &view["context"]["items"][0]["name"]), (&json!(1), &json!("Ann")));
    desk.send(json!({"cache":"search","text":"HELLO","n":7}));
    let view = desk.view();
    assert_eq!((&view["answer"]["n"], &view["answer"]["found"][0]["result"]), (&json!(7), &json!("hello")));
    desk.send(json!({"cache":"save"}));
    assert!(cache::file(&game.root.path().join("modules")).is_file());
    desk.send(json!({"forget":true}));
    assert_eq!(desk.view()["kept"], 0);
    // Its command opens the page.
    game.bank.on_window_request(Arc::new(|| ()));
    game.runtime.execute(&mut game.dispatch, &["tai".into()]).unwrap();
    assert_eq!(game.bank.take_window_request().as_deref(), Some(ID));
    game.port.cleanup.clone().unwrap()();
}
