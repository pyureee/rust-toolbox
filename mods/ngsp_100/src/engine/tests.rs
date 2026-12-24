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

#[test]
fn authoritative_stage_is_paired_and_its_end_reason_and_position_are_preserved() {
    let Some(mut sandbox) = Sandbox::new() else { return; };
    sandbox.start(true);
    assert!(sandbox.dispatch.emitted_packets.is_empty());
    sandbox.start(false);
    let predicted = sandbox.received(STAGE.0, STAGE.1);
    assert_eq!(integer(&predicted, "id"), Some(u64::from(FIRST_LOCAL_ID)));
    assert_eq!(integer(&predicted, "stage"), Some(0));
    assert_eq!(predicted["speed"], F::Float(1.25));

    assert!(sandbox.stage(42, 0, 10100).1.is_none());
    let (_, next_stage) = sandbox.stage(42, 1, 10100);
    let forwarded = sandbox
        .dispatch
        .parse_packet(STAGE.0, Some(STAGE.1), &next_stage.unwrap())
        .unwrap();
    assert_eq!(integer(&forwarded, "id"), Some(u64::from(FIRST_LOCAL_ID)));
    assert_eq!(integer(&forwarded, "stage"), Some(1));
    sandbox.start(false);
    assert!(sandbox.dispatch.emitted_packets.is_empty());

    let end = json!({"id":42,"gameId":111,"templateId":10101,"type":29,"skill":10100,
        "loc":{"x":550,"y":650,"z":750},"w":0});
    let (_, bytes) = sandbox.packet(END.0, END.1, end, false);
    let forwarded = sandbox
        .dispatch
        .parse_packet(END.0, Some(END.1), &bytes.unwrap())
        .unwrap();
    assert_eq!(integer(&forwarded, "id"), Some(u64::from(FIRST_LOCAL_ID)));
    assert_eq!(integer(&forwarded, "type"), Some(29));
    assert_eq!(forwarded["loc"], F::Vec3(Vec3::new(550.0, 650.0, 750.0)));
    assert!(sandbox.actor.session.lock().unwrap().pending.is_none());
}

#[test]
fn mismatched_and_rejected_predictions_end_locally_and_their_server_packets_pass() {
    let Some(mut sandbox) = Sandbox::new() else { return; };
    sandbox.start(false);
    sandbox.received(STAGE.0, STAGE.1);
    let (packet, output) = sandbox.packet(
        "S_CANNOT_START_SKILL",
        4,
        json!({
            "skill":{"type":0,"id":10100}
        }),
        false,
    );
    assert_eq!(output, Some(packet));
    assert_eq!(integer(&sandbox.received(END.0, END.1), "type"), Some(6));
    sandbox.start(false);
    sandbox.received(STAGE.0, STAGE.1);
    let (packet, output) = sandbox.stage(43, 0, 10101);
    assert_eq!(output, Some(packet));
    assert_eq!(integer(&sandbox.received(END.0, END.1), "type"), Some(6));
}

#[test]
fn cooldown_display_and_timeout_keep_the_server_cooldown_as_the_prediction_gate() {
    let Some(mut sandbox) = Sandbox::new() else { return; };
    let (_, packet) = sandbox.packet(
        "S_START_COOLTIME_SKILL",
        3,
        json!({"skill":10100,"cooldown":100}),
        false,
    );
    let packet = sandbox
        .dispatch
        .parse_packet("S_START_COOLTIME_SKILL", Some(3), &packet.unwrap())
        .unwrap();
    assert_eq!(integer(&packet, "cooldown"), Some(50));
    sandbox.time.store(1060, Ordering::Relaxed);
    sandbox.start(false);
    assert!(sandbox.dispatch.emitted_packets.is_empty());
    sandbox.time.store(1100, Ordering::Relaxed);
    sandbox.start(false);
    sandbox.received(STAGE.0, STAGE.1);
    sandbox.time.store(1500, Ordering::Relaxed);
    sandbox
        .runtime
        .clone()
        .advance(&mut sandbox.dispatch, 1500)
        .unwrap();
    assert_eq!(integer(&sandbox.received(END.0, END.1), "type"), Some(6));
    let (packet, output) = sandbox.stage(50, 0, 10100);
    assert_eq!(output, Some(packet));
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
        // The server says "stay here" with the player's own position, or with zeros.
        let here = json!({"x":-130740,"y":-113612,"z":248});
        for (dest, matches) in [
            (here.clone(), true),
            (json!({"x":0,"y":0,"z":0}), true),
            (json!({"x":-130700,"y":-113612,"z":248}), false),
        ] {
            sandbox.packet("C_START_SKILL", 7, json!({"skill":id,"loc":here}), false);
            let shown = sandbox.received(STAGE.0, STAGE.1);
            assert_eq!(shown["dest"], shown["loc"]);
            // The server's own animation arrives and changes nothing on the screen.
            let mut stage = toolbox_native::game_model::packet(&shown);
            stage["id"] = json!(42);
            stage["speed"] = json!(real);
            stage["dest"] = dest.clone();
            let (_, forwarded) = sandbox.packet(STAGE.0, STAGE.1, Value::Object(stage), false);
            assert_eq!(forwarded.is_none(), matches, "{speed}+{bonus} {id} {dest}");
            let restarted = !std::mem::take(&mut sandbox.dispatch.emitted_packets).is_empty();
            assert_eq!(restarted, !matches, "{speed}+{bonus} {id} {dest}");
            sandbox.actor.reset(false, true);
        }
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
    sandbox.actor.reset(false, true);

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
        "RESTARTED skill:10100 speed shown:",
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

    // Your own skill ends after the chosen wait plus 170 ms for this ping.
    let end = sandbox.dispatch.opcode_for_name(END.0).unwrap();
    for (at, wait) in [(2000, 150), (4000, 600), (6000, 50)] {
        set(&sandbox, "serverTimeout", json!(wait));
        sandbox.time.store(at, Ordering::Relaxed);
        sandbox.start(false);
        sandbox.received(STAGE.0, STAGE.1);
        for (now, ended) in [(at + wait + 169, false), (at + wait + 170, true)] {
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
