use super::*;
use toolbox_native::{
    chat::Chat, client_data::ClientData, game::GameState, game_model::Model, library_state::Library, ping::Ping,
    plugins::host, ports::Millis, query::Broker, runtime::{Runtime, Scope}, settings::Settings,
};
use std::{
    sync::atomic::{AtomicU64, Ordering},
    time::Instant,
};
use toolbox_core::{Dispatch, PaddingTable, ProtocolCatalog};

struct Sandbox {
    dispatch: Dispatch,
    actor: Arc<Ngsp>,
    library: Arc<Library>,
    runtime: Runtime,
    time: Arc<AtomicU64>,
    _directory: tempfile::TempDir,
}

impl Sandbox {
    fn new() -> Option<Self> {
        let folder = tempfile::tempdir().unwrap();
        let profile = toolbox_native::test_env::release_dir()?;
        let catalog = ProtocolCatalog::load(&profile.join("data"), "pc", 100).unwrap();
        let mut dispatch = Dispatch::new(
            Arc::new(catalog),
            Arc::new(PaddingTable::default()),
            376012,
            100,
            2,
            "pc",
            false,
        );
        let mut runtime = Runtime::default();
        let time = Arc::new(AtomicU64::new(1000));
        let wall = time.clone();
        let clock: Millis = Arc::new(move || wall.load(Ordering::Relaxed));
        runtime.set_clock(clock.clone());
        let core = runtime.load("ngsp-test-core", Scope::Network(1)).unwrap();
        let owner = runtime.load("ngsp_100", Scope::Network(1)).unwrap();
        let game =
            GameState::install(&mut runtime, &core, &mut dispatch, Arc::new(Instant::now)).unwrap();
        let library = Library::install(&mut runtime, &core, &mut dispatch, clock.clone()).unwrap();
        let request = Arc::new(Mutex::new(Value::Null));
        let sent = request.clone();
        let broker = Broker::new(
            Arc::new(move |_, _, payload| {
                *sent.lock().unwrap() = payload;
                Ok(())
            }),
            clock.clone(),
        );
        let data = ClientData::start(1, 100, broker.clone()).unwrap();
        for rows in [
            json!([
                {"attributes":{"id":10101,"class":"warrior","race":"human","gender":"male"}},
                {"attributes":{"id":10102,"class":"lancer","race":"human","gender":"male"}},
                {"attributes":{"id":10104,"class":"berserker","race":"human","gender":"male"}},
                {"attributes":{"id":10107,"class":"priest","race":"human","gender":"male"}},
                {"attributes":{"id":10108,"class":"elementalist","race":"human","gender":"male"}}
            ]),
            json!([]),
            json!([]),
            json!([]),
            json!([]),
            json!([]),
            json!([]),
        ] {
            let id = request.lock().unwrap()["id"].clone();
            broker
                .receive(1, json!({"id":id,"success":true,"data":rows}))
                .unwrap();
            data.poll().unwrap();
        }
        let model =
            Model::install(data, &mut runtime, &core, &mut dispatch, clock.clone()).unwrap();
        for feature in ["me.abnormalities", "inventory", "glyphs", "talents"] {
            model.initialize(&mut dispatch, feature).unwrap();
        }
        let ping = Ping::prediction_fixture(
            library.clone(),
            runtime.clone(),
            core,
            clock.clone(),
            50.0,
            10.0,
        );
        let chat = Chat::install(
            &mut runtime,
            &mut dispatch,
            Settings::load(&folder.path().join("command.json"), "command").unwrap(),
            "eme",
            "live",
        )
        .unwrap();
        let actor = Arc::new(Ngsp {
            rules: Rules::load().unwrap(),
            game,
            library: library.clone(),
            model: host::game_model(&model),
            ping,
            settings: Settings::load(&folder.path().join("ngsp.json"), "ngsp_100").unwrap(),
            replay: Arc::default(),
            log: log::Log::new(folder.path().join("logs")),
            session: Mutex::new(Session::default()),
            owner,
            runtime: host::runtime(&runtime),
            clock,
        });
        actor
            .install_hooks(&mut host::runtime(&runtime), &mut dispatch, chat)
            .unwrap();
        let mut sandbox = Self {
            dispatch,
            actor,
            library,
            runtime,
            time,
            _directory: folder,
        };
        sandbox.packet(
            "S_LOGIN",
            14,
            json!({"gameId":111, "templateId":10101,"alive":true,"name":"Fixture"}),
            false,
        );
        sandbox.packet(
            "S_SPAWN_ME",
            3,
            json!({"gameId":111,"alive":true,"loc":{"x":500,"y":600,"z":700}}),
            false,
        );
        sandbox.library.seed_guide_reference(
            json!({
                "gameId":111,"templateId":10101,"job":0,"alive":true,
                "inven":{"weapon":true},"attackSpeed":120,"attackSpeedBonus":30,"stamina":100
            }),
            json!({"gameId":222}),
        );
        sandbox.dispatch.emitted_packets.clear();
        Some(sandbox)
    }

    fn packet(
        &mut self,
        name: &str,
        version: u32,
        data: Value,
        fake: bool,
    ) -> (Vec<u8>, Option<Vec<u8>>) {
        let event = toolbox_native::packet::event(&mut self.dispatch, name, version, &data).unwrap();
        let input = self
            .dispatch
            .write_packet_bytes(name, Some(version), &event)
            .unwrap();
        let output = self
            .dispatch
            .handle(input.clone(), name.starts_with("S_"), fake)
            .unwrap();
        assert!(
            self.runtime.errors().is_empty(),
            "{:?}",
            self.runtime.errors()
        );
        assert!(
            self.dispatch.hook_errors.is_empty(),
            "{:?}",
            self.dispatch.hook_errors
        );
        (input, output)
    }

    fn start(&mut self, fake: bool) {
        let (sent, forwarded) = self.packet(
            "C_START_SKILL",
            7,
            json!({
                "skill":10100, "loc":{"x":500,"y":600,"z":700}, "w":0
            }),
            fake,
        );
        assert_eq!(forwarded, Some(sent));
    }

    #[track_caller]
    fn received(&mut self, name: &str, version: u32) -> Packet {
        let packets = std::mem::take(&mut self.dispatch.emitted_packets);
        assert!(packets.iter().all(|packet| !packet.outgoing));
        let opcode = self.dispatch.opcode_for_name(name).unwrap();
        let mut matching = packets.into_iter().filter(|packet| packet.opcode == opcode);
        let emitted = matching.next().expect("Expected NGSP client packet");
        assert!(matching.next().is_none());
        self.dispatch
            .parse_packet(name, Some(version), &emitted.data)
            .unwrap()
    }

    fn stage(&mut self, id: u32, stage: u32, skill: u32) -> (Vec<u8>, Option<Vec<u8>>) {
        self.packet(
            STAGE.0,
            STAGE.1,
            json!({
                "skill":skill, "gameId":111, "templateId":10101, "id":id, "stage":stage,
                "loc":{"x":500,"y":600,"z":700}, "dest":{"x":0,"y":0,"z":0}, "w":0,
                "speed":1.25, "projectileSpeed":1.25, "effectScale":1.0, "animSeq":[]
            }),
            false,
        )
    }
}

impl Sandbox {
    /// Lets time pass and gives back what NGSP sent, in short.
    fn wait(&mut self, ms: u64) -> Vec<String> {
        for _ in 0..ms {
            let now = self.time.fetch_add(1, Ordering::Relaxed) + 1;
            self.runtime.clone().advance(&mut self.dispatch, now).unwrap();
        }
        self.shown()
    }

    fn shown(&mut self) -> Vec<String> {
        let packets = std::mem::take(&mut self.dispatch.emitted_packets);
        packets.into_iter().filter_map(|packet| {
            let name = self.dispatch.name_for_opcode(packet.opcode).unwrap().to_owned();
            if name == "S_JOIN_PRIVATE_CHANNEL" {
                return None;
            }
            let version = match name.as_str() {
                "S_ACTION_STAGE" => 9,
                "S_ACTION_END" => 5,
                "S_CANNOT_START_SKILL" => 4,
                "S_CONNECT_SKILL_ARROW" => 3,
                "C_START_SKILL" => 7,
                "C_PRESS_SKILL" => 4,
                name => panic!("{name}"),
            };
            let fields = self.dispatch.parse_packet(&name, Some(version), &packet.data).unwrap();
            let id = skill(&fields).unwrap().id;
            Some(match name.as_str() {
                "S_ACTION_STAGE" => format!("play {id} part {}", integer(&fields, "stage").unwrap()),
                "S_ACTION_END" => format!("end {id} type {}", toolbox_native::game_model::value(&fields["type"])),
                name => format!("{name} {id}"),
            })
        }).collect()
    }

    /// Presses a skill; whether the server gets the press.
    fn press(&mut self, skill: u32) -> bool {
        let data = json!({"skill":skill, "loc":{"x":500,"y":600,"z":700}, "w":0});
        self.packet("C_START_SKILL", 7, data, false).1.is_some()
    }

    fn wait_for_end(&mut self, distance: f64) {
        let now = self.time.fetch_add(1, Ordering::Relaxed) + 1;
        self.runtime.clone().advance(&mut self.dispatch, now).unwrap();
        let chat = self.dispatch.opcode_for_name("S_JOIN_PRIVATE_CHANNEL");
        self.dispatch.emitted_packets.retain(|packet| Some(packet.opcode) != chat);
        let end = self.received(END.0, END.1);
        let F::Vec3(loc) = end["loc"] else { panic!() };
        assert!((loc.x - 500.0 - distance).abs() < 0.01 && loc.y == 600.0, "{loc:?}");
        assert_eq!(end["type"], F::Int32(0));
    }

    fn server_end(&mut self, id: u32, skill: u32, reason: i32) -> bool {
        let end = json!({"id":id,"gameId":111,"templateId":10101,"type":reason,"skill":skill,"loc":{"x":550,"y":650,"z":750},"w":0});
        self.packet(END.0, END.1, end, false).1.is_some()
    }
}

#[test]
fn a_skill_is_played_to_its_end_and_the_servers_packets_change_nothing() {
    let Some(mut sandbox) = Sandbox::new() else { return; };
    sandbox.start(true);
    assert!(sandbox.dispatch.emitted_packets.is_empty());
    sandbox.start(false);
    let shown = sandbox.received(STAGE.0, STAGE.1);
    assert_eq!(integer(&shown, "id"), Some(u64::from(FIRST_LOCAL_ID)));
    assert_eq!(shown["speed"], F::Float(1.25));
    assert!(sandbox.stage(42, 0, 10100).1.is_none());
    // 566.4 at a speed of 1.25.
    assert!(sandbox.wait(453).is_empty(), "Answered, so it isn't sent again");
    sandbox.wait_for_end(47.534);
    assert!(!sandbox.server_end(42, 10100, 0));
    assert!(sandbox.shown().is_empty());
}

#[test]
fn the_next_skill_starts_before_the_server_ended_the_last_one() {
    let Some(mut sandbox) = Sandbox::new() else { return; };
    assert!(sandbox.press(110100));
    assert_eq!(sandbox.shown(), ["play 110100 part 0"]);
    sandbox.stage(42, 0, 110100);
    sandbox.wait(20);
    // After skill 11, skill 28 is its version 30.
    assert!(sandbox.press(280100));
    assert_eq!(sandbox.shown(), ["end 110100 type 4", "play 280130 part 0"]);
    // Now the server's late packets for both.
    assert!(!sandbox.server_end(42, 110100, 4));
    assert!(sandbox.stage(43, 0, 280130).1.is_none());
    assert!(sandbox.shown().is_empty());
    // Alone it stays the normal one.
    sandbox.actor.reset(&mut sandbox.dispatch, false, true).unwrap();
    sandbox.shown();
    sandbox.press(280100);
    assert_eq!(sandbox.shown(), ["play 280100 part 0"]);
}

#[test]
fn a_skill_that_cannot_be_stopped_yet_holds_the_next_press_back() {
    let Some(mut sandbox) = Sandbox::new() else { return; };
    sandbox.press(10100);
    sandbox.shown();
    sandbox.stage(42, 0, 10100);
    assert!(!sandbox.press(10100), "The server doesn't get it");
    assert_eq!(sandbox.shown(), ["S_CANNOT_START_SKILL 10100"]);
    assert_eq!(sandbox.wait(454), ["end 10100 type 0"]);
    // The server hasn't ended it yet, but here it is over.
    assert!(sandbox.press(10100));
    assert_eq!(sandbox.shown(), ["play 10100 part 0"]);
}

#[test]
fn a_press_is_sent_again_until_the_server_answers() {
    let Some(mut sandbox) = Sandbox::new() else { return; };
    let reject = |sandbox: &mut Sandbox| {
        sandbox.packet("S_CANNOT_START_SKILL", 4, json!({"skill":{"type":0,"id":10100}}), false).1.is_some()
    };
    sandbox.press(10100);
    sandbox.shown();
    assert!(!reject(&mut sandbox), "It may still be taken");
    assert_eq!(sandbox.wait(60), ["C_START_SKILL 10100", "C_START_SKILL 10100"]);
    assert!(sandbox.stage(42, 0, 10100).1.is_none());
    assert!(!reject(&mut sandbox) && !reject(&mut sandbox) && !reject(&mut sandbox));
    assert_eq!(sandbox.shown(), [""; 0]);
    assert_eq!(sandbox.wait(394), ["end 10100 type 0"]);

    // Refused as often as it was sent.
    sandbox.press(10100);
    sandbox.wait(60);
    assert!(!reject(&mut sandbox) && !reject(&mut sandbox));
    assert!(sandbox.shown().is_empty());
    reject(&mut sandbox);
    assert_eq!(sandbox.shown(), ["end 10100 type 99"]);
}

#[test]
fn what_the_server_plays_on_its_own_is_always_shown() {
    let Some(mut sandbox) = Sandbox::new() else { return; };
    // Nothing was pressed.
    assert!(sandbox.stage(41, 0, 10100).1.is_some());
    assert!(sandbox.stage(41, 1, 10100).1.is_some());
    assert!(sandbox.server_end(41, 10100, 0));
    // Something else than what is played: a dash.
    sandbox.press(10100);
    sandbox.shown();
    assert!(sandbox.stage(43, 0, 160100).1.is_some());
    assert_eq!(sandbox.shown(), ["end 10100 type 6"]);
    // Going on out of it ends it here, and its end from the server comes too late.
    assert!(sandbox.press(10100));
    assert_eq!(sandbox.shown()[0], "end 160100 type 6");
    assert!(!sandbox.server_end(43, 160100, 6));
}

#[test]
fn a_skill_pressed_right_after_a_dash_is_shown_when_the_server_gets_to_it() {
    let Some(mut sandbox) = Sandbox::new() else { return; };
    // The dash is the server's to play. Its answer comes after the next press.
    assert!(sandbox.press(160100));
    sandbox.wait(20);
    assert!(sandbox.press(10100));
    assert_eq!(sandbox.shown(), ["play 10100 part 0"]);
    assert!(sandbox.stage(43, 0, 160100).1.is_some());
    assert_eq!(sandbox.shown(), ["end 10100 type 6"]);
    assert!(sandbox.server_end(43, 160100, 6));
    assert!(sandbox.stage(44, 0, 10100).1.is_some());
    assert!(sandbox.server_end(44, 10100, 0));
    assert!(sandbox.shown().is_empty());
}

#[test]
fn a_buff_of_the_last_skill_counts_for_the_next_before_the_server_gives_it() {
    let Some(mut sandbox) = Sandbox::new() else { return; };
    let actor = sandbox.actor.clone();
    let mut session = actor.session.lock().unwrap();
    let rule = json!({"104110":2000});
    actor.gain(&mut session.play, &rule, 1.0);
    assert!(actor.has(&session.play, 104110));
    actor.lose(&mut session.play, &json!([104110]));
    assert!(!actor.has(&session.play, 104110));
    actor.gain(&mut session.play, &rule, 1.0);
    drop(session);
    sandbox.press(280100);
    assert_eq!(sandbox.shown(), ["play 280130 part 0"]);
}

#[test]
fn being_hit_dying_and_loading_end_the_skill() {
    let Some(mut sandbox) = Sandbox::new() else { return; };
    sandbox.press(10100);
    sandbox.shown();
    sandbox.packet("S_CREATURE_LIFE", 3, json!({"gameId":111,"alive":false,"loc":{"x":1,"y":2,"z":3}}), false);
    assert_eq!(sandbox.shown(), ["end 10100 type 23"]);
    sandbox.packet("S_CREATURE_LIFE", 3, json!({"gameId":111,"alive":true,"loc":{"x":1,"y":2,"z":3}}), false);
    sandbox.press(10100);
    sandbox.shown();
    sandbox.packet("S_EACH_SKILL_RESULT", 14, json!({"target":111,"reaction":{"enable":true,"id":77,"skill":{"type":2,"id":1010102},"loc":{"x":1,"y":2,"z":3},"w":0}}), false);
    assert_eq!(sandbox.shown(), ["end 10100 type 9"]);
    assert!(sandbox.wait(1000).is_empty(), "Nothing is left over");
}

#[test]
fn cooldowns_count_as_they_are_shown_and_a_missing_answer_ends_the_skill() {
    let Some(mut sandbox) = Sandbox::new() else { return; };
    let data = json!({"skill":10100,"cooldown":100});
    let (_, packet) = sandbox.packet("S_START_COOLTIME_SKILL", 3, data, false);
    let packet = sandbox.dispatch.parse_packet("S_START_COOLTIME_SKILL", Some(3), &packet.unwrap()).unwrap();
    assert_eq!(integer(&packet, "cooldown"), Some(50));
    sandbox.wait(49);
    assert!(!sandbox.press(10100));
    assert_eq!(sandbox.shown(), ["S_CANNOT_START_SKILL 10100"]);
    sandbox.wait(1);
    assert!(sandbox.press(10100));
    sandbox.shown();
    assert_eq!(sandbox.wait(400).last().unwrap(), "end 10100 type 99");
    // Later the server's own animation is shown.
    assert!(sandbox.stage(50, 0, 10100).1.is_some());
}

#[test]
fn a_raised_base_attack_speed_plays_skills_as_fast_as_the_server() {
    // Recorded: attack speed, bonus, skill and the server's speed for it.
    for (job, speed, bonus, id, real) in [
        (1, 100, 87, 251000, 1.87),
        (1, 105, 39, 251000, 1.44),
        (1, 105, 73, 251000, 1.78),
        (1, 105, 82, 181100, 1.87),
        (3, 95, 86, 101100, 2.011),
        // A Priest: 105 at first, 110 now.
        (6, 110, 60, 423120, 1.619),
        (6, 110, 60, 430100, 1.619),
        (6, 110, 60, 401010, 1.619),
        (6, 110, 60, 111101, 1.619),
        (6, 110, 73, 423130, 1.743),
        (6, 110, 73, 401020, 1.743),
        (6, 110, 73, 271120, 1.743),
        (6, 110, 73, 161120, 1.743),
        (6, 110, 73, 111102, 1.743),
    ] {
        let Some(mut sandbox) = Sandbox::new() else { return; };
        let template = 10101 + job;
        let login = json!({"gameId":111,"templateId":template,"alive":true,"name":"Fixture"});
        sandbox.packet("S_LOGIN", 14, login, false);
        sandbox.packet("S_SPAWN_ME", 3, json!({"gameId":111,"alive":true}), false);
        sandbox.library.seed_guide_reference(
            json!({
                "gameId":111,"templateId":template,"job":job,"alive":true,
                "inven":{"weapon":true},"attackSpeed":speed,"attackSpeedBonus":bonus,"stamina":1000
            }),
            json!({"gameId":222}),
        );
        sandbox.dispatch.emitted_packets.clear();
        sandbox.packet("C_START_SKILL", 7, json!({"skill":id}), false);
        let shown = sandbox.received(STAGE.0, STAGE.1);
        let F::Float(shown) = shown["speed"] else { panic!() };
        assert!((f64::from(shown) - real).abs() < 0.01, "{speed}+{bonus} {id}: {shown} for {real}");
    }
}

#[test]
fn a_recording_shows_what_ngsp_played_and_what_the_server_sent() {
    let Some(mut sandbox) = Sandbox::new() else { return; };
    let folder = sandbox._directory.path().join("logs");
    let actor = sandbox.actor.clone();
    // Off by default: nothing is kept and no file is made.
    sandbox.start(false);
    let mut stage = toolbox_native::game_model::packet(&sandbox.received(STAGE.0, STAGE.1));
    assert!(actor.save_log("empty").contains("Nothing is recorded"));
    assert!(!folder.exists());
    actor.reset(&mut sandbox.dispatch, false, true).unwrap();
    sandbox.dispatch.emitted_packets.clear();

    assert!(actor.toggle_log(&mut sandbox.dispatch).unwrap());
    sandbox.start(false);
    sandbox.received(STAGE.0, STAGE.1);
    stage["id"] = json!(42);
    stage["speed"] = json!(3.0);
    sandbox.packet(STAGE.0, STAGE.1, Value::Object(stage), false);
    // Another player's skill is not written down.
    let other = json!({"gameId":999,"id":7,"skill":{"id":77777,"type":1},"speed":1.0});
    sandbox.packet(STAGE.0, STAGE.1, other, false);
    assert!(!actor.toggle_log(&mut sandbox.dispatch).unwrap());
    sandbox.packet("C_CANCEL_SKILL", 3, json!({"skill":55555,"type":1}), false);

    for bad in ["../outside", "con", "a:b"] {
        assert!(actor.save_log(bad).contains("simple file name"), "{bad}");
    }
    assert_eq!(actor.save_log(" my fight "), "Saved to modules/ngsp_100/logs/my fight.txt");
    let text = std::fs::read_to_string(folder.join("my fight.txt")).unwrap();
    println!("{text}");
    for part in [
        "character template:10101 class:0 attackSpeed:120 attackSpeedBonus:30",
        "[C_START_SKILL] R-> skill:10100",
        "played skill:10100 speed:",
        "[S_ACTION_STAGE] <-R skill:10100 stage:0 speed:3 ",
        "matched skill:10100",
    ] {
        assert!(text.contains(part), "{part}");
    }
    assert!(!text.contains("77777") && !text.contains("55555"));

    // A new recording starts empty.
    actor.toggle_log(&mut sandbox.dispatch).unwrap();
    actor.save_log("next");
    let next = std::fs::read_to_string(folder.join("next.txt")).unwrap();
    assert_eq!(next.lines().count(), 1, "{next}");
}

#[test]
fn healers_are_not_reminded_of_bravery() {
    let Some(mut sandbox) = Sandbox::new() else { return; };
    sandbox.actor.settings.change("notifications", json!(true), true).unwrap();
    let mut now = 10_000;
    let mut wait = |sandbox: &mut Sandbox, time: u64| {
        now += time;
        sandbox.time.store(now, Ordering::Relaxed);
        let mut runtime = sandbox.runtime.clone();
        runtime.advance(&mut sandbox.dispatch, now).unwrap();
    };
    // Chat messages are held back for a moment after the first login.
    wait(&mut sandbox, 0);
    wait(&mut sandbox, 2000);
    for (job, bravery) in [(0, true), (6, false), (7, false), (1, true)] {
        let template = 10101 + job;
        sandbox.packet(
            "S_LOGIN",
            14,
            json!({"gameId":111,"templateId":template,"alive":true,"name":"Fixture"}),
            false,
        );
        sandbox.packet("S_SPAWN_ME", 3, json!({"gameId":111,"alive":true}), false);
        sandbox.library.seed_guide_reference(
            json!({
                "gameId":111,"templateId":template,"job":job,"alive":true,"level":70,
                "inCombat":true,"inven":{"weapon":true}
            }),
            json!({"gameId":222}),
        );
        sandbox.actor.session.lock().unwrap().zone = Some(2100);
        sandbox.dispatch.emitted_packets.clear();
        wait(&mut sandbox, 12_000);
        let chat = sandbox.dispatch.opcode_for_name("S_PRIVATE_CHAT").unwrap();
        let told: Vec<_> = std::mem::take(&mut sandbox.dispatch.emitted_packets)
            .iter()
            .filter(|packet| packet.opcode == chat)
            .map(|packet| {
                let event = sandbox.dispatch.parse_packet("S_PRIVATE_CHAT", Some(1), &packet.data);
                event.unwrap()["message"].clone()
            })
            .collect();
        for (message, expected) in [
            ("[NGSP] Missing nostrum", true),
            ("[NGSP] Missing bravery/cane", bravery),
            ("[NGSP] Missing nocts", true),
        ] {
            assert_eq!(told.contains(&F::String(message.into())), expected, "{job}: {told:?}");
        }
    }
}

#[test]
fn settings_page_changes_apply_to_the_next_packet() {
    let Some(mut sandbox) = Sandbox::new() else { return; };
    // The same call the settings page makes while Toolbox runs.
    fn set(sandbox: &Sandbox, key: &str, value: Value) {
        sandbox.actor.settings.change(key, value, true).unwrap();
    }
    fn seen(sandbox: &mut Sandbox, name: &str, version: u32, data: Value, field: &str) -> F {
        let (_, output) = sandbox.packet(name, version, data, false);
        sandbox
            .dispatch
            .parse_packet(name, Some(version), &output.unwrap())
            .unwrap()[field]
            .clone()
    }
    fn cooldown(sandbox: &mut Sandbox) -> u64 {
        let data = json!({"skill":20100,"cooldown":100});
        let value = seen(sandbox, "S_START_COOLTIME_SKILL", 3, data, "cooldown");
        value.as_u64().or_else(|| toolbox_native::game_model::value(&value).as_u64()).unwrap()
    }
    fn turn(sandbox: &mut Sandbox) -> F {
        seen(sandbox, "S_CREATURE_ROTATE", 2, json!({"gameId":333,"w":0,"time":300}), "time")
    }
    fn projectile(sandbox: &mut Sandbox) -> bool {
        let data = json!({"gameId":222,"id":9,"skill":10100,"distance":1000,"speed":2000});
        seen(sandbox, "S_START_USER_PROJECTILE", 9, data, "speed") != F::Float(2000.0)
    }
    assert_eq!(cooldown(&mut sandbox), 50);
    set(&sandbox, "advancedCooldowns", json!(false));
    assert_eq!(cooldown(&mut sandbox), 100);
    set(&sandbox, "advancedCooldowns", json!(true));
    assert_eq!(cooldown(&mut sandbox), 50);

    assert_eq!(turn(&mut sandbox), F::UInt32(250));
    set(&sandbox, "advancedNpcsAttacks", json!(false));
    assert_eq!(turn(&mut sandbox), F::UInt32(300));

    assert!(projectile(&mut sandbox));
    set(&sandbox, "advancedProjectiles", json!(false));
    assert!(!projectile(&mut sandbox));

    // Your own skill ends after the chosen wait plus 210 ms for this ping.
    let end = sandbox.dispatch.opcode_for_name(END.0).unwrap();
    for (at, wait) in [(2000, 150), (4000, 200), (6000, 50)] {
        set(&sandbox, "serverTimeout", json!(wait));
        sandbox.time.store(at, Ordering::Relaxed);
        sandbox.start(false);
        sandbox.received(STAGE.0, STAGE.1);
        for (now, ended) in [(at + wait + 209, false), (at + wait + 210, true)] {
            sandbox.time.store(now, Ordering::Relaxed);
            let mut runtime = sandbox.runtime.clone();
            runtime.advance(&mut sandbox.dispatch, now).unwrap();
            let sent = std::mem::take(&mut sandbox.dispatch.emitted_packets);
            assert_eq!(sent.iter().any(|p| p.opcode == end), ended, "{wait} at {now}");
        }
    }

    // Reminders start from the next check after they are turned on.
    sandbox.library.seed_guide_reference(
        json!({
            "gameId":111,"templateId":10101,"job":0,"alive":true,"level":70,"inCombat":true,
            "inven":{"weapon":true},"attackSpeed":120,"attackSpeedBonus":30,"stamina":100
        }),
        json!({"gameId":222}),
    );
    sandbox.actor.session.lock().unwrap().zone = Some(2100);
    for (now, on) in [(20_000, false), (40_000, true), (60_000, false)] {
        set(&sandbox, "notifications", json!(on));
        sandbox.time.store(now, Ordering::Relaxed);
        let mut runtime = sandbox.runtime.clone();
        runtime.advance(&mut sandbox.dispatch, now).unwrap();
        let told = !std::mem::take(&mut sandbox.dispatch.emitted_packets).is_empty();
        assert_eq!(told, on, "{now}");
    }

    set(&sandbox, "enabled", json!(false));
    assert_eq!(cooldown(&mut sandbox), 100);
    sandbox.time.store(70_000, Ordering::Relaxed);
    sandbox.start(false);
    assert!(sandbox.dispatch.emitted_packets.is_empty());
}

/// Speeds that this server gave in recorded fights, but the original files say something else.
#[test]
fn skills_this_server_made_faster_are_played_that_fast() {
    let rules = Rules::load().unwrap();
    let speeds = |template: u32, id: u32, aspd: f64, buffs: &[u32], passives: &[u32], talent: Option<u32>| {
        let book = rules.for_template(template).unwrap().unwrap();
        let motion = timing::Effects {
            rules: &rules.effects,
            abnormalities: buffs,
            passives: &passives.iter().copied().collect(),
            talents: &talent.map(|id| (id, 15)).into_iter().collect(),
            polishing: &HashSet::new(),
        }
        .motion("C_START_SKILL", book.job, id / 10000, aspd, &rules.skill(&book, id).unwrap())
        .unwrap();
        (motion.speed, motion.animation_speed)
    };
    let near = |found: (f64, f64), speed: f64, animation: f64| {
        assert!((found.0 - speed).abs() < 0.001 && (found.1 - animation).abs() < 0.001, "{found:?} for {speed}/{animation}");
    };
    // Archer: Radiant Arrow with Combo Drive, and Rain of Arrows with Velocity, 1.65 times as fast with its glyph.
    let archer = 185.0 / 120.0;
    let (plain, fast) = (speeds(10106, 31100, archer, &[], &[], None), speeds(10106, 31100, archer, &[], &[], Some(860310)));
    near(fast, archer, plain.1 + 0.35 * 1.1);
    let slow = 175.0 / 120.0;
    near(speeds(10106, 51050, slow, &[], &[26077], Some(860540)), slow * 1.65, slow * 1.65);
    // Berserker: the charge talent, only with its buff.
    let berserker = 178.0 / 90.0;
    let charge = |buffs: &[u32], talent| speeds(10104, 31100, berserker, buffs, &[], talent);
    near(charge(&[400105], Some(840330)), berserker, charge(&[400105], None).1 + 0.3 * 1.1);
    assert_eq!(charge(&[], Some(840330)), charge(&[], None));
    // Gunner: this one goes by the attack speed.
    near(speeds(11010, 151101, 1.31, &[], &[], None), 1.31, 1.31);
    near(speeds(11010, 151101, 1.71, &[], &[], None), 1.71, 1.71);
    // Mystic: the chained version has the talent as well.
    for id in [230100, 230130] {
        near(speeds(10108, id, 1.0, &[], &[], Some(882330)), 1.25, 1.25);
    }
}

#[test]
fn movable_charging_stages_keep_the_players_current_location() {
    let Some(mut sandbox) = Sandbox::new() else { return; };
    let advance = |sandbox: &mut Sandbox, ms: u64| {
        for _ in 0..ms {
            let now = sandbox.time.fetch_add(1, Ordering::Relaxed) + 1;
            sandbox.runtime.clone().advance(&mut sandbox.dispatch, now).unwrap();
        }
        let chat = sandbox.dispatch.opcode_for_name("S_JOIN_PRIVATE_CHANNEL");
        sandbox.dispatch.emitted_packets.retain(|p| Some(p.opcode) != chat);
    };
    let assert_at = |packet: &Packet, x: f64, y: f64, z: f64, w: f64| {
        let F::Vec3(loc) = packet["loc"] else { panic!() };
        let F::Angle(angle) = packet["w"] else { panic!() };
        assert!((loc.x - x).abs() < 0.01 && (loc.y - y).abs() < 0.01 && (loc.z - z).abs() < 0.01, "{loc:?}");
        assert!((angle - w).abs() < 0.01, "{angle} vs {w}");
    };

    // Switch to Priest (job 6, template 10107) and cast Divine Charge (280200).
    let login = json!({"gameId":111,"templateId":10107,"alive":true,"name":"Priest"});
    sandbox.packet("S_LOGIN", 14, login, false);
    sandbox.packet("S_SPAWN_ME", 3, json!({"gameId":111,"alive":true}), false);
    sandbox.library.seed_guide_reference(
        json!({
            "gameId":111,"templateId":10107,"job":6,"alive":true,
            "inven":{"weapon":true},"attackSpeed":110,"attackSpeedBonus":60,"stamina":1000
        }),
        json!({"gameId":222}),
    );
    sandbox.dispatch.emitted_packets.clear();

    let start = json!({"skill":280200,"press":true,"loc":{"x":100.0,"y":200.0,"z":300.0},"w":1.14});
    assert!(sandbox.packet("C_PRESS_SKILL", 4, start, false).1.is_some());
    let stage0 = sandbox.received(STAGE.0, STAGE.1);
    assert_eq!(integer(&stage0, "stage"), Some(0));
    assert_at(&stage0, 100.0, 200.0, 300.0, 1.14);

    // Server confirms stage 0.
    let server0 = json!({
        "skill":280200,"gameId":111,"templateId":10107,"id":42,"stage":0,
        "loc":{"x":100.0,"y":200.0,"z":300.0},"dest":{"x":0.0,"y":0.0,"z":0.0},"w":1.14,
        "speed":1.619,"projectileSpeed":1.619,"effectScale":1.0,"animSeq":[]
    });
    assert!(sandbox.packet(STAGE.0, STAGE.1, server0, false).1.is_none());

    // Walk across stages 0 -> 1 -> 2 -> 3 (each stage is ceil(900 / (170 / 105)) = 556 ms).
    for (stage, x, y, w) in [
        (1u64, 10.0, 120.0, -1.96),
        (2, -140.0, -40.0, -1.95),
        (3, -260.0, -180.0, 0.50),
    ] {
        let moved = json!({"type":0,"loc":{"x":x,"y":y,"z":300.0},"dest":{"x":x,"y":y,"z":300.0},"w":w});
        assert!(sandbox.packet("C_PLAYER_LOCATION", 5, moved, false).1.is_some());
        advance(&mut sandbox, 556);
        let emitted = sandbox.received(STAGE.0, STAGE.1);
        assert_eq!(integer(&emitted, "stage"), Some(stage));
        assert_at(&emitted, x, y, 300.0, w);
        // The server gets to each stage, too. Without that NGSP ends the charge.
        let answer = json!({
            "skill":280200,"gameId":111,"templateId":10107,"id":42,"stage":stage,
            "loc":{"x":x,"y":y,"z":300.0},"dest":{"x":0.0,"y":0.0,"z":0.0},"w":w,
            "speed":1.619,"projectileSpeed":1.619,"effectScale":1.0,"animSeq":[]
        });
        assert!(sandbox.packet(STAGE.0, STAGE.1, answer, false).1.is_none());
    }

    // Walking further on the held final stage and jumping ends at the latest location.
    let jump = json!({"type":2,"loc":{"x":-320.0,"y":-240.0,"z":300.0},"dest":{"x":-320.0,"y":-240.0,"z":300.0},"w":0.25});
    assert!(sandbox.packet("C_PLAYER_LOCATION", 5, jump, false).1.is_some());
    let ended = sandbox.received(END.0, END.1);
    assert_eq!(ended["type"], F::Int32(33));
    assert_at(&ended, -320.0, -240.0, 300.0, 0.25);

    // Non-movable skill (280213 release) ignores stray C_PLAYER_LOCATION heading/loc updates.
    let release = json!({"skill":280213,"loc":{"x":-320.0,"y":-240.0,"z":300.0},"w":-0.03});
    assert!(sandbox.packet("C_START_SKILL", 7, release, false).1.is_some());
    let rel0 = sandbox.received(STAGE.0, STAGE.1);
    assert_at(&rel0, -320.0, -240.0, 300.0, -0.03);
    let server_rel = json!({
        "skill":280213,"gameId":111,"templateId":10107,"id":43,"stage":0,
        "loc":{"x":-320.0,"y":-240.0,"z":300.0},"dest":{"x":0.0,"y":0.0,"z":0.0},"w":-0.03,
        "speed":1.619,"projectileSpeed":1.619,"effectScale":1.0,"animSeq":[]
    });
    assert!(sandbox.packet(STAGE.0, STAGE.1, server_rel, false).1.is_none());
    let stray = json!({"type":7,"loc":{"x":-999.0,"y":-999.0,"z":300.0},"dest":{"x":-999.0,"y":-999.0,"z":300.0},"w":3.11});
    assert!(sandbox.packet("C_PLAYER_LOCATION", 5, stray, false).1.is_some());
    let cancel = json!({"skill":280213,"type":29});
    assert!(sandbox.packet("C_CANCEL_SKILL", 3, cancel, false).1.is_some());
    let rel_end = sandbox.received(END.0, END.1);
    assert_at(&rel_end, -320.0, -240.0, 300.0, -0.03);
}

#[test]
fn mixed_stage_movable_skill_tracks_position_only_on_movable_stages() {
    let Some(mut sandbox) = Sandbox::new() else { return; };
    let advance = |sandbox: &mut Sandbox, ms: u64| {
        for _ in 0..ms {
            let now = sandbox.time.fetch_add(1, Ordering::Relaxed) + 1;
            sandbox.runtime.clone().advance(&mut sandbox.dispatch, now).unwrap();
        }
        let chat = sandbox.dispatch.opcode_for_name("S_JOIN_PRIVATE_CHANNEL");
        sandbox.dispatch.emitted_packets.retain(|p| Some(p.opcode) != chat);
    };

    // Switch to Mystic (job 7, template 10108): skill 250100 has isStageMovable [true, false], length [1000, 1700].
    let login = json!({"gameId":111,"templateId":10108,"alive":true,"name":"Mystic"});
    sandbox.packet("S_LOGIN", 14, login, false);
    sandbox.packet("S_SPAWN_ME", 3, json!({"gameId":111,"alive":true}), false);
    sandbox.library.seed_guide_reference(
        json!({
            "gameId":111,"templateId":10108,"job":7,"alive":true,
            "inven":{"weapon":true},"attackSpeed":105,"attackSpeedBonus":0,"stamina":1000
        }),
        json!({"gameId":222}),
    );
    sandbox.dispatch.emitted_packets.clear();

    let cast = json!({"skill":250100,"loc":{"x":10.0,"y":20.0,"z":30.0},"w":0.5});
    assert!(sandbox.packet("C_START_SKILL", 7, cast, false).1.is_some());
    sandbox.received(STAGE.0, STAGE.1);
    let server0 = json!({
        "skill":250100,"gameId":111,"templateId":10108,"id":44,"stage":0,
        "loc":{"x":10.0,"y":20.0,"z":30.0},"dest":{"x":0.0,"y":0.0,"z":0.0},"w":0.5,
        "speed":1.0,"projectileSpeed":1.0,"effectScale":1.0,"animSeq":[]
    });
    assert!(sandbox.packet(STAGE.0, STAGE.1, server0, false).1.is_none());

    // Stage 0 is movable: walking updates where stage 1 begins.
    let walked = json!({"type":0,"loc":{"x":250.0,"y":140.0,"z":30.0},"dest":{"x":250.0,"y":140.0,"z":30.0},"w":1.2});
    assert!(sandbox.packet("C_PLAYER_LOCATION", 5, walked, false).1.is_some());
    advance(&mut sandbox, 1000);
    let stage1 = sandbox.received(STAGE.0, STAGE.1);
    assert_eq!(integer(&stage1, "stage"), Some(1));
    let F::Vec3(loc1) = stage1["loc"] else { panic!() };
    assert!((loc1.x - 250.0).abs() < 0.01 && (loc1.y - 140.0).abs() < 0.01, "{loc1:?}");

    // Stage 1 is not movable: a stray C_PLAYER_LOCATION must not change S_ACTION_END.
    let stray = json!({"type":7,"loc":{"x":999.0,"y":999.0,"z":30.0},"dest":{"x":999.0,"y":999.0,"z":30.0},"w":-2.0});
    assert!(sandbox.packet("C_PLAYER_LOCATION", 5, stray, false).1.is_some());
    advance(&mut sandbox, 1700);
    let ended = sandbox.received(END.0, END.1);
    let F::Vec3(loc_end) = ended["loc"] else { panic!() };
    let F::Angle(w_end) = ended["w"] else { panic!() };
    assert!((loc_end.x - 250.0).abs() < 0.01 && (loc_end.y - 140.0).abs() < 0.01, "{loc_end:?}");
    assert!((w_end - 1.2).abs() < 0.01, "{w_end}");
}

#[test]
fn priest_divine_charge_retries_stops_on_release_and_no_retry_rejects_immediately() {
    let Some(mut sandbox) = Sandbox::new() else { return; };
    let login = json!({"gameId":111,"templateId":10107,"alive":true,"name":"Priest"});
    sandbox.packet("S_LOGIN", 14, login, false);
    sandbox.packet("S_SPAWN_ME", 3, json!({"gameId":111,"alive":true}), false);
    sandbox.library.seed_guide_reference(
        json!({
            "gameId":111,"templateId":10107,"job":6,"alive":true,
            "inven":{"weapon":true},"attackSpeed":110,"attackSpeedBonus":95,"stamina":1000
        }),
        json!({"gameId":222}),
    );
    sandbox.dispatch.emitted_packets.clear();

    let press = |sandbox: &mut Sandbox, down: bool| {
        let data = json!({"skill":280200,"press":down,"loc":{"x":100.0,"y":200.0,"z":300.0},"w":0.25});
        sandbox.packet("C_PRESS_SKILL", 4, data, false).1.is_some()
    };
    let reject = |sandbox: &mut Sandbox, id: u32| {
        sandbox.packet("S_CANNOT_START_SKILL", 4, json!({"skill":{"type":1,"id":id}}), false).1.is_some()
    };

    // 1. Reproduces chargeghost.txt 20:00:00: initial 280200 press is rejected while the prior
    //    skill is finishing on the server, then the 25 ms retry succeeds and confirms the charge.
    assert!(press(&mut sandbox, true));
    assert_eq!(sandbox.shown(), ["play 280200 part 0"]);
    sandbox.wait(14);
    assert!(!reject(&mut sandbox, 280200));
    assert!(sandbox.shown().is_empty());
    assert_eq!(sandbox.wait(11), ["C_PRESS_SKILL 280200"]);
    let server0 = json!({
        "skill":280200,"gameId":111,"templateId":10107,"id":42,"stage":0,
        "loc":{"x":100.0,"y":200.0,"z":300.0},"dest":{"x":0.0,"y":0.0,"z":0.0},"w":0.25,
        "speed":1.952,"projectileSpeed":1.952,"effectScale":1.0,"animSeq":[]
    });
    assert!(sandbox.packet(STAGE.0, STAGE.1, server0, false).1.is_none());
    // Confirmed: no second retry fires at +50 ms, and no timeout fires later.
    assert!(sandbox.wait(300).is_empty());
    // Clean up cast before next scenario.
    sandbox.actor.reset(&mut sandbox.dispatch, false, true).unwrap();
    sandbox.shown();

    // 2. Safeguard: releasing (press:0) before the 25 ms retry fires cancels pending retries so
    //    no stale press:1 is ever sent after press:0.
    assert!(press(&mut sandbox, true));
    assert_eq!(sandbox.shown(), ["play 280200 part 0"]);
    assert!(sandbox.wait(15).is_empty());
    assert!(press(&mut sandbox, false));
    assert!(sandbox.wait(60).is_empty(), "No C_PRESS_SKILL retry may fire after press:0");
    // A rejection for that initial press now ends the unconfirmed cast immediately.
    assert!(!reject(&mut sandbox, 280200));
    assert_eq!(sandbox.shown(), ["end 280200 type 99"]);

    // 3. Granted release (280213) keeps noRetry: true and ends immediately on rejection rather
    //    than ghosting until NO ANSWER.
    let release = json!({"skill":280213,"loc":{"x":100.0,"y":200.0,"z":300.0},"w":0.25});
    assert!(sandbox.packet("C_START_SKILL", 7, release, false).1.is_some());
    assert_eq!(sandbox.shown(), ["play 280213 part 0"]);
    assert!(!reject(&mut sandbox, 280213));
    assert_eq!(sandbox.shown(), ["end 280213 type 99"]);
}
