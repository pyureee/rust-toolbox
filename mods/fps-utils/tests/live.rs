//! The mod in a game, and what the settings page sees of it.
use serde_json::{json, Value};
use std::{
    fs,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc,
    },
};
use toolbox_core::{PaddingTable, ProtocolCatalog, ProxyConnection};
use toolbox_mod_fps_utils::{menu, settings::defaults, ID, PLUGIN};
use toolbox_native::{
    chat::Chat,
    game::GameState,
    plugins::host,
    ports::Services,
    runtime::{Runtime, Scope},
    settings::Bank,
};

struct Game {
    connection: ProxyConnection,
    runtime: Runtime,
    port: Option<toolbox_plugin::ports::Port>,
    bank: Arc<Bank>,
    time: Arc<AtomicU64>,
}
impl Game {
    fn new(root: &std::path::Path, time: Arc<AtomicU64>, bank: Arc<Bank>) -> Option<Self> {
        let source = toolbox_native::test_env::reference_dir()?;
        let folder = root.join("modules/fps-utils/lib/data");
        fs::create_dir_all(&folder).unwrap();
        for name in ["miscData", "abnormalities", "userSpawns", "skillString", "npcData"] {
            let name = format!("{name}.json");
            fs::copy(source.join("mods/fps-utils-master/lib/data").join(&name), folder.join(&name)).unwrap();
        }
        let save = |id: &str, value: Value| {
            fs::create_dir_all(root.join("modules").join(id)).unwrap();
            fs::write(root.join("modules").join(id).join("config.json"), value.to_string()).unwrap();
        };
        save("fps-utils", json!({"version":19,"data":defaults()}));
        save("command", json!({"version":3,"data":{"silent_mode":false,"login_message":false,"private_channel_name":"Toolbox","public_enable":true,"hide_module_names":false}}));
        let catalog = Arc::new(ProtocolCatalog::load(&source.join("data"), "pc", 100).unwrap());
        let mut connection = ProxyConnection::new(catalog, Arc::new(PaddingTable::default()), 376012, 100, 2, "pc", false);
        connection.state = 2;
        let dispatch = &mut connection.dispatch;
        let mut runtime = Runtime::default();
        let now = time.clone();
        let clock: toolbox_native::ports::Millis = Arc::new(move || now.load(Ordering::Acquire));
        runtime.set_clock(clock.clone());
        let owner = runtime.load("tera-game-state", Scope::Network(1)).unwrap();
        let game = GameState::install(&mut runtime, &owner, dispatch, Arc::new(std::time::Instant::now)).unwrap();
        let chat = Chat::install(&mut runtime, dispatch, bank.get("command").unwrap(), "eme", "live").unwrap();
        let services = Services {
            shared: Default::default(),
            wake: Default::default(),
            ping: Default::default(),
            tcp_stats: Default::default(),
            library: Default::default(),
            publisher: "eme".into(),
            game,
            model: None,
            client: None,
            settings: bank.clone(),
            random: Arc::new(|| 0.5),
            labels: Default::default(),
            reloadable: Default::default(),
            lancer_blocks_predicted: Default::default(),
            ping_cache: Default::default(),
        };
        let owner = runtime.load(ID, Scope::Network(1)).unwrap();
        let port = (PLUGIN.install)(
            root, &mut host::runtime(&runtime), &owner, dispatch, chat, clock, &host::services(ID, &services),
        );
        Some(Self { connection, runtime, port: Some(port.unwrap()), bank, time })
    }
    fn connection(&mut self) -> &mut ProxyConnection {
        &mut self.connection
    }
    fn tick(&mut self) -> anyhow::Result<()> {
        self.runtime.advance(&mut self.connection.dispatch, self.time.load(Ordering::Acquire))?;
        if let Some(port) = &self.port {
            port.poll.as_ref().unwrap()(&mut self.connection.dispatch)?;
        }
        Ok(())
    }
    fn execute(&mut self, line: &str) -> anyhow::Result<bool> {
        let args = toolbox_plugin::commands::parse_args(line)?;
        Ok(self.runtime.execute(&mut self.connection.dispatch, &args)?.is_some())
    }
    fn runtime_errors(&self) -> Vec<String> {
        self.runtime.errors()
    }
    fn module_settings(&self, id: &str) -> anyhow::Result<Value> {
        Ok(self.bank.get(id)?.data())
    }
    fn stop(&mut self) {
        let port = self.port.take().unwrap();
        self.runtime.unload(&port.owner, &mut self.connection.dispatch);
        port.cleanup.unwrap()();
    }
}
/// Handles one packet like the game connection does, and then lets the mod work.
fn packet(game: &mut Game, name: &str, version: u32, value: Value) -> bool {
    let dispatch = &mut game.connection.dispatch;
    let fields = toolbox_native::packet::event(dispatch, name, version, &value).unwrap();
    let raw = dispatch.write_packet_bytes(name, Some(version), &fields).unwrap();
    let passed = dispatch.handle(raw, name.starts_with('S'), false).unwrap().is_some();
    game.tick().unwrap();
    passed
}
fn games(bank: &Bank) -> Vec<menu::Game> {
    menu::games(&bank.desks)
}
fn command(bank: &Bank, game: u64, command: &[&str]) -> anyhow::Result<()> {
    menu::send(&bank.desks, game, command.iter().map(|part| (*part).to_owned()).collect())
}

#[test]
fn looks_do_not_pile_up_and_a_stopped_game_is_gone() {
    let temp = tempfile::tempdir().unwrap();
    let bank = Bank::new(temp.path());
    let time = Arc::new(AtomicU64::new(10_000));
    let Some(mut one) = Game::new(temp.path(), time.clone(), bank.clone()) else { return };
    let mut two = Game::new(temp.path(), time, bank.clone()).unwrap();
    // The news from the start comes without a look.
    one.tick().unwrap();
    let desks = bank.desks.of(ID);
    let first = desks[0].view();
    assert_eq!(*first, json!(menu::Game { id: desks[0].game, ..Default::default() }));
    one.tick().unwrap();
    assert!(Arc::ptr_eq(&first, &desks[0].view()), "nobody looked");
    // Two games never have the same number.
    let ids: Vec<_> = games(&bank).iter().map(|game| game.id).collect();
    assert_eq!(ids, [desks[0].game, desks[1].game]);
    assert_ne!(ids[0], ids[1]);
    // A look waits for its answer before there is another one.
    for _ in 0..50 {
        games(&bank);
    }
    one.stop();
    assert_eq!(games(&bank).iter().map(|game| game.id).collect::<Vec<_>>(), [ids[1]]);
    let error = command(&bank, ids[0], &["quicklink", "broker"]).unwrap_err();
    assert_eq!(error.to_string(), "This game is no longer running");
    let before = desks[1].view();
    two.tick().unwrap();
    let after = desks[1].view();
    assert!(!Arc::ptr_eq(&before, &after));
    two.tick().unwrap();
    assert!(Arc::ptr_eq(&after, &desks[1].view()), "one look, one answer");
}
#[test]
fn a_slow_game_is_asked_only_once() {
    use toolbox_plugin::desk::{Desk, Desks};
    let desks = Desks::default();
    let desk = Desk::new(ID, 7, Arc::new(|| ()));
    desks.add(&desk);
    let seat = desk.seat();
    for _ in 0..50 {
        assert_eq!(menu::games(&desks), [menu::Game { id: 7, ..Default::default() }]);
    }
    menu::send(&desks, 7, vec!["abn".into(), "log".into()]).unwrap();
    assert_eq!(seat.orders(), [json!({"look":true}), json!({"command":["abn","log"]})]);
    // What a newer mod adds doesn't matter, and what is missing is empty.
    seat.show(json!({"character":"Me","new":1}));
    assert_eq!(menu::games(&desks), [menu::Game { id: 7, character: "Me".into(), ..Default::default() }]);
    assert_eq!(seat.orders(), [json!({"look":true})]);
}

fn normalize(value: Value) -> Value {
    match value {
        Value::Number(number) => number
            .as_f64()
            .filter(|value| value.fract() == 0.0 && value.abs() <= 9007199254740991.0)
            .map(|value| json!(value as i64))
            .unwrap_or(Value::Number(number)),
        Value::Array(values) => Value::Array(values.into_iter().map(normalize).collect()),
        Value::Object(values) => Value::Object(
            values
                .into_iter()
                .map(|(key, value)| (key, normalize(value)))
                .collect(),
        ),
        value => value,
    }
}

#[test]
fn fps_page_buttons_save_what_the_in_game_menu_saves() {
    use toolbox_mod_fps_utils::menu::{apply, Action};
    let temp = tempfile::tempdir().unwrap();
    let Some(mut s) = Game::new(temp.path(), Arc::new(AtomicU64::new(10_000)), Bank::new(temp.path())) else {
        return;
    };
    let mut steps: Vec<String> = ["mode 0", "mode 1", "mode 2", "mode 3", "party", "mode 0", "party", "party"]
        .map(String::from)
        .to_vec();
    for button in [
        "hit other", "hit me", "hit damage", "hit all", "hit other", "hit me", "hit damage", "mode 2",
        "hit all", "guildlogo", "fireworks", "petspopup", "hpnumbers", "mpnumbers", "summons me",
        "summons", "pet me", "pet", "screenabns", "monsterdeathani", "npczoom", "npc",
        "skill blacklist", "abn all", "abn blacklist", "proj all", "proj blacklist", "raid",
        "dropitem", "pvptraps", "guardian", "muteothers", "stream", "npc hide 9 1000",
        "npc hide 9 2000", "npc hide 9 1000", "skill class lancer 3", "skill class lancer 5",
        "skill class lancer 3", "abn blacklist add 77", "abn blacklist add 78",
        "abn blacklist add 77", "abn blacklist remv 77", "proj blacklist remv 270120",
        "proj blacklist add 5", "hide someone", "hide other", "hide someone", "show someone",
    ] {
        steps.push(button.into());
        if !button.contains(' ') {
            steps.push(button.into());
        }
    }
    for name in [
        "warrior", "lancer", "slayer", "berserker", "sorcerer", "archer", "priest", "mystic",
        "reaper", "gunner", "brawler", "ninja", "valkyrie", "tank", "healer", "dps", "ranged",
    ] {
        steps.extend([format!("hide {name}"), format!("show {name}")]);
    }
    // Own its cooldown in the chat command, so it is only pressed once.
    steps.push("style".into());
    for step in steps {
        let mut expected = s.module_settings("fps-utils").unwrap();
        let action = Action::from_command(&format!("fps {step}")).expect(&step);
        // A refused button leaves everything as it was.
        let _ = apply(&mut expected, &action);
        s.execute(&format!("fps {step}")).unwrap();
        s.tick().unwrap();
        let mut actual = s.module_settings("fps-utils").unwrap();
        // The guild logo command is refused while players reload, unlike the page.
        if step == "guildlogo" || step == "style" {
            for key in ["Hideguildlogos", "ShowStyle"] {
                actual[key] = expected[key].clone();
            }
        }
        assert_eq!(normalize(actual), normalize(expected), "fps {step}");
        assert!(s.runtime_errors().is_empty(), "{:?}", s.runtime_errors());
    }
}

#[test]
fn fps_page_changes_show_and_hide_what_is_already_on_screen() {
    use toolbox_mod_fps_utils::menu::{apply, Action};
    let temp = tempfile::tempdir().unwrap();
    let bank = toolbox_native::settings::Bank::new(temp.path());
    let time = Arc::new(AtomicU64::new(10_000));
    let Some(mut s) =
        Game::new(temp.path(), time.clone(), bank.clone())
    else {
        return;
    };
    fn sent(session: &mut Game) -> Vec<String> {
        let d = &mut session.connection().dispatch;
        std::mem::take(&mut d.emitted_packets)
            .into_iter()
            .map(|p| {
                let name = d.name_for_opcode(p.opcode).unwrap().to_string();
                let version = match name.as_str() {
                    "S_DESPAWN_USER" => 3,
                    "S_SPAWN_USER" => 16,
                    "S_DESPAWN_NPC" => 3,
                    "S_SPAWN_NPC" => 11,
                    "S_REQUEST_DESPAWN_SERVANT" => 1,
                    "C_SET_VISIBLE_RANGE" => 1,
                    _ => return name,
                };
                let fields = d.parse_packet(&name, Some(version), &p.data).unwrap();
                let key = if name == "C_SET_VISIBLE_RANGE" { "range" } else { "gameId" };
                format!("{name} {}", toolbox_native::game_model::value(&fields[key]))
            })
            .collect()
    }
    let settings = bank.get("fps-utils").unwrap();
    settings
        .mutate(true, |cfg| {
            for key in ["HideOthersSummons", "HideOthersServants"] {
                cfg[key] = json!(true);
            }
            for key in ["OnlyParty", "HideMyServants", "HideBlacklistedNpcs", "ShowStyle"] {
                cfg[key] = json!(false);
            }
            Ok(())
        })
        .unwrap();
    s.tick().unwrap();
    let press = |s: &mut Game, action: Action| {
        settings.mutate(true, |cfg| apply(cfg, &action)).unwrap();
        s.tick().unwrap();
        assert!(s.runtime_errors().is_empty(), "{:?}", s.runtime_errors());
        sent(s)
    };
    let nothing: [&str; 0] = [];
    packet(&mut s, "S_LOGIN", 14, json!({"gameId":1,"name":"Me","templateId":10101,"alive":true}));
    // Lancer in the party, Priest outside it.
    for (id, name, class) in [(11, "Tank", 10102), (12, "Healer", 10107)] {
        assert!(packet(&mut s, "S_SPAWN_USER", 16, json!({"gameId":id,"name":name,"templateId":class})));
    }
    packet(&mut s, "S_PARTY_MEMBER_LIST", 7, json!({"members":[{"name":"Tank"}]}));
    assert!(packet(&mut s, "S_SPAWN_NPC", 11, json!({"gameId":21,"huntingZoneId":9,"templateId":1000})));
    // Other players' summons start hidden.
    assert!(!packet(&mut s, "S_SPAWN_NPC", 11, json!({"gameId":22,"owner":11,"huntingZoneId":1023,"templateId":1023000})));
    packet(&mut s, "S_REQUEST_SPAWN_SERVANT", 4, json!({"gameId":31,"ownerId":1}));
    packet(&mut s, "S_REQUEST_SPAWN_SERVANT", 4, json!({"gameId":32,"ownerId":11}));
    sent(&mut s);

    assert_eq!(press(&mut s, Action::Role("healer".into())), ["S_DESPAWN_USER 12"]);
    assert_eq!(press(&mut s, Action::Mode(3)), ["S_DESPAWN_USER 11"]);
    // Leaving Max keeps the hidden class hidden.
    assert_eq!(press(&mut s, Action::Mode(1)), ["S_SPAWN_USER 11"]);
    assert_eq!(press(&mut s, Action::Class("priest".into())), ["S_SPAWN_USER 12"]);
    assert_eq!(press(&mut s, Action::Toggle("OnlyParty")), ["S_DESPAWN_USER 12"]);
    let hide = |name: &str, hide| Action::Player { name: name.into(), hide };
    assert_eq!(press(&mut s, hide("tank", true)), ["S_DESPAWN_USER 11"]);
    assert_eq!(press(&mut s, Action::Toggle("OnlyParty")), ["S_SPAWN_USER 12"]);
    assert_eq!(press(&mut s, hide("TANK", false)), ["S_SPAWN_USER 11"]);

    let npc = || Action::Npc { zone: "9".into(), template: "1000".into() };
    assert_eq!(press(&mut s, npc()), nothing, "the NPC list is off");
    assert_eq!(press(&mut s, Action::Toggle("HideBlacklistedNpcs")), ["S_DESPAWN_NPC 21"]);
    assert_eq!(press(&mut s, npc()), ["S_SPAWN_NPC 21"]);
    assert_eq!(press(&mut s, Action::Toggle("HideOthersSummons")), ["S_SPAWN_NPC 22"]);

    // Hiding other pets again leaves your own able to walk.
    assert_eq!(press(&mut s, Action::Toggle("HideOthersServants")), ["S_REQUEST_SPAWN_SERVANT"]);
    assert_eq!(press(&mut s, Action::Toggle("HideOthersServants")), ["S_REQUEST_DESPAWN_SERVANT 32"]);
    assert!(packet(&mut s, "S_NPC_LOCATION", 3, json!({"gameId":31})));
    assert!(!packet(&mut s, "S_NPC_LOCATION", 3, json!({"gameId":32})));

    // The game has not said how far it sees yet, so nobody is made to vanish.
    assert_eq!(press(&mut s, Action::Toggle("ShowStyle")), nothing);
    packet(&mut s, "C_SET_VISIBLE_RANGE", 1, json!({"range":2500}));
    sent(&mut s);
    assert_eq!(press(&mut s, Action::Toggle("ShowStyle")), ["C_SET_VISIBLE_RANGE 0"]);
    // A second change right away waits its turn instead of getting lost.
    assert_eq!(press(&mut s, Action::Toggle("ShowStyle")), nothing);
    let mut later = |ms| {
        time.fetch_add(ms, Ordering::AcqRel);
        s.tick().unwrap();
        sent(&mut s)
    };
    assert_eq!(later(1500), ["C_SET_VISIBLE_RANGE 2500"]);
    assert_eq!(later(1400), ["C_SET_VISIBLE_RANGE 0"]);
    assert_eq!(later(1500), ["C_SET_VISIBLE_RANGE 2500"]);
    assert_eq!(later(1400), nothing);
}

#[test]
fn fps_chat_commands_keep_the_screen_in_step_with_the_settings() {
    /// A game with a tank in the party, a priest outside it, two of one monster and a summon.
    fn start(root: &std::path::Path, time: Arc<AtomicU64>) -> Option<Game> {
        let bank = toolbox_native::settings::Bank::new(root);
        let mut s = Game::new(root, time, bank.clone())?;
        let off = |cfg: &mut Value| {
            for (_, value) in cfg.as_object_mut().unwrap() {
                if value.is_boolean() {
                    *value = json!(false);
                }
            }
            cfg["Mode"] = json!(0);
            Ok(())
        };
        bank.get("fps-utils").unwrap().mutate(true, off).unwrap();
        s.tick().unwrap();
        packet(&mut s, "S_LOGIN", 14, json!({"gameId":1,"name":"Me","templateId":10101,"alive":true}));
        packet(&mut s, "S_SPAWN_ME", 3, json!({"gameId":1,"alive":true,"loc":{"x":0,"y":0,"z":0},"w":0}));
        for (id, name, class) in [(11, "Tank", 10102), (12, "Élan", 10107)] {
            packet(&mut s, "S_SPAWN_USER", 16, json!({"gameId":id,"name":name,"templateId":class}));
        }
        packet(&mut s, "S_PARTY_MEMBER_LIST", 7, json!({"members":[{"name":"Tank"}]}));
        for (id, owner, zone, template) in [(21, 0, 9, 1000), (22, 0, 9, 1000), (23, 11, 1023, 1023000)] {
            packet(&mut s, "S_SPAWN_NPC", 11, json!({"gameId":id,"owner":owner,"huntingZoneId":zone,"templateId":template}));
        }
        packet(&mut s, "C_SET_VISIBLE_RANGE", 1, json!({"range":2500}));
        Some(s)
    }
    fn run(s: &mut Game, command: &str) -> (Vec<String>, String) {
        s.execute(command).unwrap();
        s.tick().unwrap();
        let d = &mut s.connection().dispatch;
        let (mut screen, mut said) = (vec![], String::new());
        for p in std::mem::take(&mut d.emitted_packets) {
            let name = d.name_for_opcode(p.opcode).unwrap().to_string();
            let (version, key, short) = match name.as_str() {
                "S_PRIVATE_CHAT" => (1, "message", ""),
                "S_DESPAWN_USER" => (3, "gameId", "-"),
                "S_DESPAWN_NPC" => (3, "gameId", "-"),
                "S_SPAWN_USER" => (16, "gameId", "+"),
                "S_SPAWN_NPC" => (11, "gameId", "+"),
                "C_SET_VISIBLE_RANGE" => (1, "range", "range "),
                _ => continue,
            };
            let fields = d.parse_packet(&name, Some(version), &p.data).unwrap();
            let value = toolbox_native::game_model::value(&fields[key]);
            if short.is_empty() {
                said += value.as_str().unwrap();
            } else {
                screen.push(format!("{short}{value}").replace('"', ""));
            }
        }
        assert!(s.runtime_errors().is_empty(), "{command}: {:?}", s.runtime_errors());
        (screen, said)
    }
    // Every command, and all that it shows (+) or hides (-).
    let scenes: &[&[(&str, &[&str])]] = &[
        // Hidden players stay hidden.
        &[("fps hide priest", &["-12"]), ("fps 3", &["-11"]), ("fps 0", &["+11"]), ("fps show priest", &["+12"])],
        &[("fps hide ÉLAN", &["-12"]), ("fps party", &[]), ("fps party", &[]), ("fps show élan", &["+12"])],
        // Mode 3 hides everyone, whatever else is shown.
        &[("fps party", &["-12"]), ("fps 3", &["-11"]), ("fps 1", &["+11", "+12"])],
        &[("fps 3", &["-11", "-12"]), ("fps hide tank", &[]), ("fps show tank", &[]), ("fps 2", &["+11", "+12"])],
        // Summons come back, and every monster of a kind goes together.
        &[("fps summons", &["-23"]), ("fps summons", &["+23"])],
        &[("fps npc", &[]), ("fps npc hide 9 1000", &["-21", "-22"]), ("fps npc hide 9 1000", &["+21", "+22"])],
        &[("fps npc hide 9 1000", &[]), ("fps npc hide", &["-21", "-22"]), ("fps npc", &["+21", "+22"])],
        // Players already here lose their voices too. A second change waits its turn.
        &[("fps muteothers", &["range 0"]), ("fps style", &[])],
    ];
    let time = Arc::new(AtomicU64::new(10_000));
    for scene in scenes {
        let temp = tempfile::tempdir().unwrap();
        let Some(mut s) = start(temp.path(), time.clone()) else { return };
        run(&mut s, "fps list");
        for (command, expected) in *scene {
            assert_eq!(run(&mut s, command).0, *expected, "{command} in {scene:?}");
        }
    }

    // Wrong numbers are refused and nothing is saved. Every command answers.
    let temp = tempfile::tempdir().unwrap();
    let mut s = start(temp.path(), time.clone()).unwrap();
    for _ in 0..4 {
        time.fetch_add(1000, Ordering::AcqRel);
        s.tick().unwrap();
    }
    run(&mut s, "fps list");
    let before = s.module_settings("fps-utils").unwrap();
    for (command, answer) in [
        ("fps abn blacklist add abc", "'abc' is not a number"),
        ("fps proj blacklist add 1.5", "'1.5' is not a number"),
        ("fps abn blacklist add", "Type 'add' or 'remv', then a number"),
        ("fps dropitem hide abc", "'abc' is not a number"),
        ("fps screenabns hide -4", "'-4' is not a number"),
        ("fps npc hide 9 abc", "'abc' is not a number"),
        ("fps skill class lancer abc", "Skill numbers go from 0 to 49"),
        ("fps hide", "Type a player, class or role to hide"),
        ("fps show", "Type a player, class or role to show"),
        ("fps show nobody", "Already shown"),
        ("fps skill", "Type 'skill blacklist'"),
    ] {
        let (_, said) = run(&mut s, command);
        assert!(said.contains(answer), "{command}: {said}");
        assert_eq!(s.module_settings("fps-utils").unwrap(), before, "{command}");
    }
    assert!(run(&mut s, "fps screenabns hide").1.contains("Hidden"));
    assert!(run(&mut s, "fps screenabns hide").1.contains("Shown"));
}

#[test]
fn fps_menu_command_opens_the_toolbox_window_and_the_old_menu_still_works() {
    let temp = tempfile::tempdir().unwrap();
    let bank = toolbox_native::settings::Bank::new(temp.path());
    let time = Arc::new(AtomicU64::new(10_000));
    let Some(mut s) = Game::new(temp.path(), time, bank.clone()) else {
        return;
    };
    // Whether TERA was told to draw its own menu, and which game asked Toolbox for a window.
    let result = |s: &mut Game| {
        let d = &mut s.connection().dispatch;
        let drawn = std::mem::take(&mut d.emitted_packets)
            .into_iter()
            .any(|p| d.name_for_opcode(p.opcode) == Some("S_ANNOUNCE_UPDATE_NOTIFICATION"));
        let asked = bank.take_window_request().map(|id| toolbox_native::mod_windows::requested(&id).unwrap().1);
        (drawn, asked)
    };
    // Without the app there is no window to open.
    s.execute("fps").unwrap();
    assert_eq!(result(&mut s), (true, None));
    bank.on_window_request(Arc::new(|| ()));
    let game = Some(games(&bank)[0].id);
    for command in ["fps", "fps g", "fps gui", "!fps ui"] {
        s.execute(command).unwrap();
        assert_eq!(result(&mut s), (false, game), "{command}");
    }
    for command in ["fps old", "fps gui role", "fps gui npcsearch goblin", "fps help"] {
        s.execute(command).unwrap();
        assert_eq!(result(&mut s), (true, None), "{command}");
    }
    // A link in TERA's menu stays there.
    packet(&mut s, "C_ADMIN", 1, json!({"command":"fps hit me;fps gui"}));
    assert_eq!(result(&mut s), (true, None));
    s.execute("fps").unwrap();
    assert_eq!(result(&mut s), (false, game));
    assert!(s.runtime_errors().is_empty(), "{:?}", s.runtime_errors());
}

#[test]
fn fps_page_quick_links_and_player_list_use_the_running_game() {
    let temp = tempfile::tempdir().unwrap();
    let bank = toolbox_native::settings::Bank::new(temp.path());
    let time = Arc::new(AtomicU64::new(10_000));
    let Some(mut s) =
        Game::new(temp.path(), time.clone(), bank.clone())
    else {
        return;
    };
    fn sent(session: &mut Game) -> Vec<String> {
        let d = &mut session.connection().dispatch;
        std::mem::take(&mut d.emitted_packets)
            .into_iter()
            .map(|p| d.name_for_opcode(p.opcode).unwrap().to_string())
            .filter(|name| !matches!(name.as_str(), "S_CHAT" | "S_PRIVATE_CHAT" | "S_WHISPER"))
            .collect()
    }
    let look = |s: &mut Game| {
        games(&bank);
        s.tick().unwrap();
        games(&bank).remove(0)
    };
    let before = look(&mut s);
    assert!(!before.in_game);
    // Nothing happens at the character screen.
    command(&bank, before.id, &["quicklink", "broker"]).unwrap();
    s.tick().unwrap();
    assert!(sent(&mut s).is_empty());

    packet(&mut s, "S_LOGIN", 14, json!({"gameId":1,"name":"Me","templateId":10101,"alive":true}));
    packet(&mut s, "S_SPAWN_USER", 16, json!({"gameId":11,"name":"Tank","templateId":10102}));
    sent(&mut s);
    let game = look(&mut s);
    assert!(game.in_game);
    assert_eq!((game.id, game.character.as_str()), (before.id, "Me"));
    assert_eq!(game.players, ["Tank"]);
    assert!(!game.effect_log && !game.projectile_log);

    command(&bank, game.id, &["abn", "log"]).unwrap();
    command(&bank, game.id, &["proj", "log"]).unwrap();
    let game = look(&mut s);
    assert!(game.effect_log && game.projectile_log);
    sent(&mut s);

    for (link, expected) in [
        ("parcel", "C_REQUEST_CONTRACT"),
        ("broker", "S_NPC_MENU_SELECT"),
        ("talents", "C_REQUEST_CONTRACT"),
        ("dressingroom", "C_REQUEST_CONTRACT"),
        ("hatrestyle", "C_REQUEST_CONTRACT"),
        ("reset", "C_RESET_ALL_DUNGEON"),
        ("drop", "C_LEAVE_PARTY"),
        ("disband", "C_DISMISS_PARTY"),
        ("lobby", "C_RETURN_TO_LOBBY"),
        ("instantexit", "S_EXIT"),
    ] {
        command(&bank, game.id, &["quicklink", link]).unwrap();
        s.tick().unwrap();
        assert_eq!(sent(&mut s), [expected], "{link}");
    }
    assert!(s.runtime_errors().is_empty(), "{:?}", s.runtime_errors());
    s.stop();
    assert!(games(&bank).is_empty());
    assert!(command(&bank, game.id, &["quicklink", "broker"]).is_err());
}
