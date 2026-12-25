use super::*;

#[test]
fn numbers_are_read_the_way_they_are_written() {
    let of = |key: &str, raw: &str| number(limit_of(key).unwrap(), raw);
    assert_eq!(of("ai.limit.size", " 20,000 "), Ok(json!(20000)));
    assert_eq!(of("ai.limit.cleanup", "25%"), Ok(json!(0.25)));
    assert_eq!(of("ai.limit.interval", "0"), Ok(json!(0)));
    for (key, raw) in [
        ("ai.limit.size", "0"), ("ai.limit.size", "many"), ("ai.limit.cleanup", "0"), ("ai.limit.cleanup", "101"),
        ("ai.limit.interval", "1441"), ("ai.limit.interval", "-1"), ("ai.limit.write", "0"),
    ] {
        assert!(of(key, raw).is_err(), "{key} {raw}");
    }
    assert_eq!([0, 999, 1000, 1234567].map(grouped), ["0", "999", "1,000", "1,234,567"]);
    assert_eq!(channel_name("whisper_Bob"), "Whisper: Bob");
    assert_eq!(channel_name("chat_2"), "Guild");
    assert_eq!(channel_name("chat_99"), "Channel 99");
}

#[test]
fn every_choice_is_one_the_mod_takes() {
    let mut data = options::defaults();
    for (field, _, _, _, choices) in LIMITS {
        for (value, _) in choices {
            let value = if field == PERCENT { json!(value) } else { json!(*value as u64) };
            options::set(&mut data, field, value.clone()).unwrap();
            assert_eq!(self::field(&data, field), Some(&value));
        }
        assert!(choices.iter().any(|(value, _)| Some(*value) == self::field(&options::defaults(), field).unwrap().as_f64()), "{field}");
    }
    for preset in PRESETS.iter().filter(|preset| !preset.address.is_empty()) {
        let name = free_name(&data, preset.name);
        services::add(&mut data, &name, preset.address, "key", preset.provider).unwrap();
        assert_eq!(free_name(&data, preset.name), format!("{}-2", preset.name));
    }
    assert_eq!(services::custom(&data).len(), PRESETS.len() - 1);
}

#[cfg(feature = "ui-verify")]
mod page {
    use super::*;
    use page_test::Page;
    use std::sync::Arc;
    use std::io::{Read, Write};

    fn open() -> anyhow::Result<Page> {
        Page::open_with(ID, "config.json", 5000., |file| {
            // The way the mod saves them itself, after the first change.
            let mut data = options::defaults();
            services::tidy_context(&mut data, &Way::ALL);
            Ok(std::fs::write(file, json!({"version":options::VERSION,"data":data}).to_string())?)
        })
    }
    /// An AI service on this PC that knows three models. It answers everything with "Hallo".
    fn service() -> String {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}/v1", listener.local_addr().unwrap());
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let mut stream = stream.unwrap();
                let mut asked = Vec::new();
                let mut part = [0; 4096];
                loop {
                    let n = stream.read(&mut part).unwrap_or(0);
                    asked.extend_from_slice(&part[..n]);
                    let text = String::from_utf8_lossy(&asked).to_lowercase();
                    let body = text.split_once("\r\n\r\n").map(|(head, body)| {
                        let size = head.split("content-length: ").nth(1).and_then(|rest| rest.lines().next());
                        (body.len(), size.and_then(|size| size.trim().parse().ok()).unwrap_or(0))
                    });
                    if n == 0 || body.is_some_and(|(has, size)| has >= size) {
                        break;
                    }
                }
                let text = String::from_utf8_lossy(&asked);
                let (status, answer) = if !text.contains("secret-key-1234") {
                    ("401 Unauthorized", json!({"error":{"message":"no"}}))
                } else if text.starts_with("GET /v1/models ") {
                    ("200 OK", json!({"data":[{"id":"big"},{"id":"small"},{"id":"other"}]}))
                } else {
                    ("200 OK", json!({"choices":[{"message":{"content":"Hallo"},"finish_reason":"stop"}]}))
                };
                let answer = answer.to_string();
                let _ = write!(stream, "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{answer}", answer.len());
            }
        });
        address
    }

    #[test]
    fn languages_and_services_are_picked_for_each_way() -> anyhow::Result<()> {
        let mut page = open()?;
        let start = page.saved();
        for (key, last) in [(FROM, AUTO), (TO, "en"), (SEND_TO, "en")] {
            for code in ["ko", last] {
                page.click(key);
                page.click_saves(&format!("{key}.{code}"), key, json!(code));
                assert!(!page.shows(&format!("{key}.ko")), "{key} closed");
            }
            page.click(key);
            assert_eq!(page.shows(&format!("{key}.{AUTO}")), key == FROM);
            page.click(key);
        }
        page.click_saves(SEND, SEND, json!(false));
        page.click_saves(SEND, SEND, json!(true));
        for way in ["receive", "send", "fallback"] {
            // A site has no model, and can't look at earlier chat.
            assert!(!page.shows(&format!("ai.{way}.model")) && !page.shows(&format!("ai.{way}.seen")));
            for name in ["microsoft", "lara", "alibaba", "yandex", "doubao-web"] {
                page.click(&format!("ai.{way}.service"));
                page.click_saves(&format!("ai.{way}.service.{name}"), way, json!({"endpoint":name,"model":""}));
            }
            page.click(&format!("ai.{way}.service"));
            page.click(&format!("ai.{way}.service.index-translate"));
            assert_eq!(page.saved()[way]["endpoint"], "index-translate");
            assert_ne!(page.saved()[way]["model"], "");
            assert!(page.shows(&format!("ai.{way}.model")));
            assert_eq!(page.shows(&format!("ai.{way}.seen")), way != "fallback");
        }
        for (way, field) in [("receive", "receiveMaxMessages"), ("send", "sendMaxMessages")] {
            for count in [10, 0] {
                page.click(&format!("ai.{way}.seen"));
                page.click_changes(&format!("ai.{way}.seen.{count}"), |saved| saved["context"][field] = json!(count));
            }
        }
        for way in ["receive", "send", "fallback"] {
            page.click(&format!("ai.{way}.service"));
            page.click(&format!("ai.{way}.service.google"));
        }
        assert_eq!(page.saved(), start);
        assert_eq!(page.error(), None);
        page.close()
    }

    #[test]
    fn a_service_is_added_tested_used_and_removed() -> anyhow::Result<()> {
        let address = service();
        let mut page = open()?;
        let start = page.saved();
        page.click("ai.tab.Services");
        assert!(!page.shows(KEY));
        page.click("ai.new.OpenAI");
        assert!(page.shows(KEY) && !page.shows(ADDRESS));
        page.click("ai.new.Something Else");
        page.enter(ADDRESS, &address);
        page.enter(KEY, "wrong");
        page.enter(NAME, "google");
        // The name is taken, and nothing typed is lost.
        page.click_saves_nothing("ai.add");
        assert!(page.error().is_some_and(|error| error.contains("reserved")));
        page.click(NAME);
        page.press_key("ctrl-a");
        page.type_text("mine");
        page.press_key("enter");
        page.click("ai.add");
        assert_eq!(page.error(), None);
        assert_eq!(page.saved()["endpoints"]["mine"]["url"], address);
        page.settle();
        assert!(!page.shows("ai.model.small"), "the key is wrong");
        page.enter(OWN_KEY, "");
        assert_eq!(page.saved()["endpoints"]["mine"]["key"], "wrong");
        page.click(OWN_KEY);
        page.type_text("secret-key-1234");
        page.press_key("enter");
        assert_eq!(page.saved()["endpoints"]["mine"]["key"], "secret-key-1234");
        page.click("ai.own.get");
        page.settle();
        assert!(page.shows("ai.model.small"));
        // Typing finds a model right away.
        page.click(FIND_MODEL);
        page.type_text("SMA");
        assert!(page.shows("ai.model.small") && !page.shows("ai.model.big"));
        page.press_key("enter");
        page.click_changes("ai.model.small", |saved| saved["endpoints"]["mine"]["models"] = json!(["small"]));
        page.click(OWN_MODEL);
        page.type_text("typed");
        page.press_key("enter");
        assert_eq!(page.saved()["endpoints"]["mine"]["models"], json!(["small", "typed"]));
        page.click("ai.test.own.mine");
        page.settle();
        assert!(page.shows("ai.works.own.mine") && !page.shows("ai.fails.own.mine"));
        page.click("ai.use.receive.mine");
        assert_eq!(page.saved()["receive"], json!({"endpoint":"mine","model":"small"}));
        page.click("ai.tab.Chat");
        page.click("ai.receive.model");
        page.click_saves("ai.receive.model.typed", "receive", json!({"endpoint":"mine","model":"typed"}));
        page.click("ai.test.receive");
        page.settle();
        assert!(page.shows("ai.works.receive"));
        page.click("ai.tab.Services");
        page.click_saves_nothing("ai.own.remove");
        page.click_saves_nothing("ai.keep");
        page.click_saves_nothing("ai.own.remove");
        page.click("ai.sure");
        assert_eq!(page.saved(), start);
        assert_eq!(page.error(), None);
        page.close()
    }

    #[test]
    fn remembered_translations_are_found_and_forgotten() -> anyhow::Result<()> {
        let mut page = open()?;
        let file = page.memory();
        let cache = Cache::open(&file);
        for (to, text, result) in [("de", "hello", "hallo"), ("de", "bye", "tschüss"), ("fr", "hello", "bonjour")] {
            cache.set(&toolbox_native::translate_ai::cache::key(false, "en", to, text), result);
        }
        cache.save()?;
        drop(cache);
        let left = || Cache::open(&file).stats()["size"].clone();
        page.click("ai.tab.Memory");
        page.settle();
        page.enter(FIND, "HELLO");
        page.settle();
        assert!(page.shows("ai.found.1") && !page.shows("ai.found.2"));
        page.click("ai.forget.languages");
        page.click("ai.forget.to.fr");
        assert_eq!(left(), 3);
        page.click("ai.sure");
        page.settle();
        assert_eq!(left(), 2);
        assert!(page.shows("ai.forgot"));
        page.enter(FIND, "hello");
        page.settle();
        page.click("ai.forget.text");
        page.click("ai.sure");
        page.settle();
        assert_eq!(left(), 1);
        page.click("ai.forget.all");
        page.click("ai.keep");
        page.settle();
        assert_eq!(left(), 1);
        page.click("ai.forget.all");
        page.click("ai.sure");
        page.settle();
        assert_eq!(left(), 0);
        page.close()
    }

    #[test]
    fn the_other_settings_are_saved() -> anyhow::Result<()> {
        let mut page = open()?;
        let start = page.saved();
        page.click("ai.tab.Memory");
        page.click_saves(REMEMBER, REMEMBER, json!(false));
        page.click_saves(REMEMBER, REMEMBER, json!(true));
        for on in [false, true] {
            page.click_changes(ORIGINAL, |saved| saved["context"]["includeOriginal"] = json!(on));
        }
        page.click("ai.fine");
        page.click_changes("cache.maxSize.50000", |saved| saved["cache"]["maxSize"] = json!(50000));
        page.enter("ai.limit.size", "");
        assert!(page.error().is_some());
        page.type_text("20,000");
        page.press_key("enter");
        for (key, name, other, back) in [
            ("ai.limit.cleanup", "cleanupPercentage", "35", 0.2),
            ("ai.limit.interval", "autoSaveInterval", "7", 10.),
            ("ai.limit.write", "writeThreshold", "33", 100.),
        ] {
            page.click(key);
            page.type_text(other);
            page.press_key("enter");
            assert_ne!(page.saved()["cache"][name], start["cache"][name]);
            page.click(&format!("cache.{name}.{back}"));
        }
        assert_eq!(page.saved(), start);
        // These need a game.
        assert!(!page.shows("ai.earlier") && !page.shows("ai.memory.save"));
        page.click("ai.tab.More");
        page.click_saves("interfaceLanguage.de", LINES, json!("de"));
        page.click_saves("interfaceLanguage.en", LINES, json!("en"));
        page.click_saves_nothing("ai.log");
        assert_eq!(page.saved(), start);
        assert_eq!(page.error(), None);
        page.close()
    }

    #[test]
    fn a_running_game_is_asked_and_told() -> anyhow::Result<()> {
        let mut page = open()?;
        let desk = Desk::new(ID, 1, Arc::new(|| {}));
        let seat = desk.seat();
        let shown = desk.clone();
        page.change(|view, cx| view.preview_translate_ai_game(shown, cx));
        let mut order = |page: &mut Page, key: &str| {
            page.click(key);
            seat.orders()
        };
        order(&mut page, "ai.tab.More");
        assert_eq!(order(&mut page, "ai.log"), [json!({"log":true})]);
        order(&mut page, "ai.tab.Memory");
        let saved = order(&mut page, "ai.memory.save");
        assert!(saved[0]["cache"] == "save" && saved[0]["n"].is_u64(), "{saved:?}");
        assert_eq!(order(&mut page, "ai.earlier"), [json!({"page":1,"channel":null})]);
        assert!(page.shows("ai.earlier.1") && !page.shows("ai.earlier.2"));
        assert_eq!(order(&mut page, "ai.older"), [json!({"page":2,"channel":null})]);
        assert!(order(&mut page, "ai.newer").is_empty());
        assert_eq!(order(&mut page, "ai.channel.chat_2"), [json!({"page":1,"channel":"chat_2"})]);
        assert!(order(&mut page, "ai.earlier.forget").is_empty());
        assert_eq!(order(&mut page, "ai.sure"), [json!({"forget":true,"channel":"chat_2"}), json!({"page":1,"channel":null})]);
        page.close()?;
        // Nobody looks any more.
        assert_eq!(seat.orders(), [json!({"page":0,"channel":null})]);
        Ok(())
    }
}
