use super::*;
use crate::{
    engine::Engine,
    runtime::{Context, V},
    speech,
};
use serde_json::{json, Value};
use toolbox_native::{
    chat::Chat,
    client_data::ClientData,
    game::GameState,
    game_model::Model,
    library_state::Library,
    plugins::host,
    ports::Millis,
    query::Broker,
    runtime::{Runtime, Scope},
    settings::Settings,
};
use std::sync::{
    atomic::{AtomicU64, Ordering},
    Arc, Mutex,
};
use toolbox_core::{Dispatch, PaddingTable, ProtocolCatalog};
struct Fixture {
    engine: Arc<Engine>,
    library: Arc<Library>,
    dispatch: Dispatch,
    runtime: Runtime,
    time: Arc<AtomicU64>,
    _root: tempfile::TempDir,
}
impl Fixture {
    fn new(server: &str) -> Option<Self> {
        let root = tempfile::tempdir().unwrap();
        let time = Arc::new(AtomicU64::new(0));
        let source = toolbox_native::test_env::reference_dir()?;
        let catalog = Arc::new(ProtocolCatalog::load(&source.join("data"), "pc", 100).unwrap());
        let padding = Arc::new(PaddingTable::default());
        let mut dispatch = Dispatch::new(catalog, padding, 376012, 100, 2, "pc", false);
        let mut runtime = Runtime::default();
        let elapsed = time.clone();
        runtime.set_clock(Arc::new(move || elapsed.load(Ordering::Relaxed)));
        let owner = runtime.load("tera-guide", Scope::Network(1)).unwrap();
        let model_owner = runtime.load("tera-game-state", Scope::Network(1)).unwrap();
        let library_owner = runtime.load("library", Scope::Network(1)).unwrap();
        let requests = Arc::new(Mutex::new(vec![]));
        let saved = requests.clone();
        let broker = Broker::new(
            Arc::new(move |_, _, request| {
                saved.lock().unwrap().push(request);
                Ok(())
            }),
            Arc::new(|| 0),
        );
        let data = ClientData::start(1, 100, broker.clone()).unwrap();
        for (index, answer) in [
            json!([{"attributes":{"id":10104,"class":"berserker","race":"human","gender":"male"}}]),
            json!([]),
            json!([{"attributes":{"id":2105,"channelType":"dungeon"}}]),
            json!([]),
            json!([]),
            json!([]),
            json!([]),
        ]
        .into_iter()
        .enumerate()
        {
            let request: Value = requests.lock().unwrap()[index].clone();
            broker
                .receive(1, json!({"id":request["id"],"success":true,"data":answer}))
                .unwrap();
            data.poll().unwrap();
        }
        let wall = time.clone();
        let clock: Millis = Arc::new(move || 1700000000000 + wall.load(Ordering::Relaxed));
        let model = Model::install(
            data,
            &mut runtime,
            &model_owner,
            &mut dispatch,
            clock.clone(),
        )
        .unwrap();
        let library =
            Library::install(&mut runtime, &library_owner, &mut dispatch, clock.clone()).unwrap();
        let settings = Settings::load(&root.path().join("config.json"), "tera-guide").unwrap();
        settings.change("enabled", json!(true), false).unwrap();
        settings.change("language", json!("en"), false).unwrap();
        let command = Settings::load(&root.path().join("command.json"), "command").unwrap();
        command
            .change("login_message", json!(false), false)
            .unwrap();
        let chat = Chat::install(&mut runtime, &mut dispatch, command, "eme", "live").unwrap();
        let initial_rev = settings.revision();
        let engine = Arc::new(Engine {
            context: Mutex::new(Context::default()),
            runtime: host::runtime(&runtime),
            owner,
            settings,
            last_settings_rev: AtomicU64::new(initial_rev),
            pending_restore: Mutex::new(None),
            library: library.clone(),
            model: host::game_model(&model),
            game: Arc::new(GameState::default()),
            chat,
            clock,
            patch: 100,
            protocol: 376012,
            server_name: server.into(),
            speech: speech::Speech::new(false),
            names: Mutex::new(None),
        });
        engine
            .run(&mut dispatch, |ctx, host| {
                ctx.initialize(host)?;
                Ok(V::Undefined)
            })
            .unwrap();
        Some(Self {
            engine,
            library,
            dispatch,
            runtime,
            time,
            _root: root,
        })
    }
    fn load(&mut self, zone: &str) {
        self.engine
            .run(&mut self.dispatch, |ctx, host| {
                ctx.load_guide(host, zone.into(), false)?;
                Ok(V::Undefined)
            })
            .unwrap_or_else(|e| panic!("Guide {zone}: {e:#}"));
    }
    fn advance(&mut self, time: u64) {
        self.time.store(time, Ordering::Relaxed);
        self.runtime.advance(&mut self.dispatch, time).unwrap();
    }
    fn fire_packet(&mut self, name: &str, event: Value) {
        self.engine
            .run(&mut self.dispatch, |ctx, host| {
                let version = packet_version(name, host.patch);
                let parsed = toolbox_plugin::packet::event(host.dispatch, name, version, &event)?;
                let ev = ctx.fields(&parsed);
                let mut callbacks: Vec<_> = ctx
                    .core
                    .hooks
                    .iter()
                    .filter(|(_, hook)| {
                        hook.zone && hook.name == name && ctx.is_function(&hook.callback)
                    })
                    .map(|(id, hook)| (*id, hook.order, hook.base, hook.callback.clone()))
                    .collect();
                callbacks.sort_by(|a, b| a.1.total_cmp(&b.1).then(a.0.cmp(&b.0)));
                for (_, _, base, callback) in callbacks {
                    let args = if base {
                        vec![V::host("deps"), V::host("guide"), ev.clone()]
                    } else {
                        vec![ev.clone()]
                    };
                    if let Err(error) = ctx.call(host, callback, args, ctx.global) {
                        host.runtime
                            .record_error(format!("Guide {name}: {error:#}"));
                    }
                }
                Ok(V::Undefined)
            })
            .unwrap_or_else(|e| panic!("Guide packet {name}: {e:#}"));
    }
}
#[test]
fn all_pinned_guide_files_load_without_javascript_for_both_server_variants() {
    for server in ["Asura (ExitLag)", "Vanilla"] {
        let Some(mut fixture) = Fixture::new(server) else { return; };
        for (name, _, _) in compiled::MODULES
            .iter()
            .filter(|(name, _, _)| !name.starts_with("core/"))
        {
            fixture.load(name);
            assert!(fixture.engine.context.lock().unwrap().core.loaded, "{name}");
        }
        fixture.engine.clear(&mut fixture.dispatch).unwrap();
        assert!(
            fixture.runtime.errors().is_empty(),
            "{:?}",
            fixture.runtime.errors()
        );
    }
}
#[test]
fn native_text_shapes_timers_and_arena_cleanup_are_owned() {
    let Some(mut fixture) = Fixture::new("Asura") else { return; };
    fixture.load("2105");
    fixture.dispatch.emitted_packets.clear();
    fixture.engine.run(&mut fixture.dispatch,|ctx,host|{let entity=ctx.from_json(&json!({"gameId":9007199254740993u64,"huntingZoneId":2105,"templateId":1000,"loc":{"x":10,"y":20,"z":30,"w":0.5},"dest":{"x":20,"y":30,"z":30},"stage":0}));ctx.trigger_key(host,"s-2105-1000-106-0",entity)?;Ok(V::Undefined)}).unwrap();
    assert!(!fixture.dispatch.emitted_packets.is_empty());
    fixture.advance(100);
    assert!(
        fixture.dispatch.emitted_packets.len() > 10,
        "packets={} errors={:?}",
        fixture.dispatch.emitted_packets.len(),
        fixture.runtime.errors()
    );
    fixture.advance(3000);
    assert!(
        fixture.runtime.errors().is_empty(),
        "{:?}",
        fixture.runtime.errors()
    );
    fixture.engine.clear(&mut fixture.dispatch).unwrap();
    let ctx = fixture.engine.context.lock().unwrap();
    assert!(ctx.core.timers.is_empty());
    assert!(ctx.core.hooks.values().all(|hook| !hook.zone));
    assert!(ctx.modules.keys().all(|key| key.starts_with("core/")));
    assert!(
        ctx.arena_live() < 2000,
        "{} retained arena nodes",
        ctx.arena_live()
    );
}

fn equivalent(actual: &Value, expected: &Value) -> bool {
    if actual == expected {
        return true;
    }
    if let (Some(a), Some(b)) = (actual.as_object(), expected.as_object()) {
        return a.len() == b.len()
            && b.iter()
                .all(|(key, value)| a.get(key).is_some_and(|actual| equivalent(actual, value)));
    }
    if let (Some(a), Some(b)) = (actual.as_array(), expected.as_array()) {
        return a.len() == b.len() && a.iter().zip(b).all(|(a, b)| equivalent(a, b));
    }
    if let (Some(a), Some(b)) = (actual.as_u64(), expected.as_str()) {
        if b.parse::<u64>().is_ok() {
            return a.to_string() == b;
        }
    }
    if let (Some(a), Some(b)) = (actual.as_str(), expected.as_u64()) {
        if a.parse::<u64>().is_ok() {
            return b.to_string() == a;
        }
    }
    if let (Some(a), Some(b)) = (actual.as_f64(), expected.as_f64()) {
        return (a - b).abs() <= 1e-6;
    }
    false
}
#[test]
fn every_original_guide_event_matches_native_packets_and_proxy_text() {
    check_original_reference("parity", 13683);
}
#[test]
fn custom_original_packet_hooks_keep_state_and_match_followup_guide_functions() {
    check_original_reference("custom-parity", 5820);
}
#[test]
fn updated_guides_3401_9043_and_9034_asura_mechanics_work() {
    // 1. 3401 Imperator's Sanctum combo tracker (flat/flatMap/every/while/Set)
    {
        let Some(mut fixture) = Fixture::new("Asura") else { return; };
        fixture.load("3401");
        let ent = json!({"gameId":9007199254740993u64,"huntingZoneId":3401,"templateId":3000,"loc":{"x":10,"y":20,"z":30,"w":0.5},"dest":{"x":20,"y":30,"z":30},"stage":0});
        fixture.engine.run(&mut fixture.dispatch, |ctx, host| {
            ctx.core.test_packets.clear();
            let e = ctx.from_json(&ent);
            ctx.trigger_key(host, "ns-3401-3000", e.clone())?;
            ctx.trigger_key(host, "s-3401-3000-129-0", e.clone())?;
            ctx.trigger_key(host, "s-3401-3000-108-0", e.clone())?;
            ctx.trigger_key(host, "s-3401-3000-128-0", e)?;
            Ok(V::Undefined)
        }).unwrap();
        let pkts = fixture.engine.context.lock().unwrap().core.test_packets.clone();
        assert!(
            pkts.iter().any(|p| p.to_string().contains("Left -&gt; Back")),
            "expected combo deduction 'Left -&gt; Back' in {:?}",
            pkts
        );
        assert!(fixture.runtime.errors().is_empty(), "{:?}", fixture.runtime.errors());
    }
    // 2. 9043 Wonderholme color puzzle (Map init, entries, sort, Set dedup, Number.isInteger, ?.)
    {
        let Some(mut fixture) = Fixture::new("Asura") else { return; };
        fixture.load("9043");
        let player = json!({"gameId":111u64,"playerId":1,"serverId":1,"job":3,"name":"Hero","alive":true,"inCombat":true,"zone":9043,"loc":{"x":10,"y":20,"z":30,"w":0.5},"pos":{"x":10,"y":20,"z":30,"w":0.5}});
        let ent = json!({"gameId":9007199254740993u64,"huntingZoneId":443,"templateId":44345,"loc":{"x":10,"y":20,"z":30,"w":0.5},"dest":{"x":20,"y":30,"z":30},"stage":0});
        fixture.library.seed_guide_reference(player, ent.clone());
        fixture.engine.run(&mut fixture.dispatch, |ctx, host| {
            ctx.core.test_packets.clear();
            let e = ctx.from_json(&ent);
            ctx.trigger_key(host, "ns-443-44345", e)?;
            // Fire 4 unique stacks: Green(1), Red(2), Blue(3), Yellow(4)
            let begin_hooks: Vec<_> = ctx.core.hooks.values()
                .filter(|h| h.zone && !h.base && h.name == "S_ABNORMALITY_BEGIN")
                .map(|h| h.callback.clone())
                .collect();
            assert!(!begin_hooks.is_empty());
            for (id, stacks) in [(44300014u32, 1), (44300012, 2), (44300015, 3), (44300013, 4)] {
                let ev = ctx.from_json(&json!({"target":111u64,"id":id,"stacks":stacks}));
                for cb in &begin_hooks {
                    ctx.call(host, cb.clone(), vec![ev.clone()], ctx.global)?;
                }
            }
            Ok(V::Undefined)
        }).unwrap();
        let pkts = fixture.engine.context.lock().unwrap().core.test_packets.clone();
        assert!(
            pkts.iter().any(|p| p.to_string().contains("Green -&gt; Red -&gt; Blue -&gt; Yellow")),
            "expected puzzle order 'Green -&gt; Red -&gt; Blue -&gt; Yellow' in {:?}",
            pkts
        );
        assert!(fixture.runtime.errors().is_empty(), "{:?}", fixture.runtime.errors());
    }
    // 3. 9034_asura ChatLink extends EventEmitter + C_REQUEST_NONDB_ITEM_INFO + process.nextTick + settings mutation
    {
        let Some(mut fixture) = Fixture::new("Asura") else { return; };
        fixture.load("9034");
        fixture.advance(500);
        let msgs = fixture.engine.context.lock().unwrap().core.test_messages.clone();
        assert!(
            msgs.iter().any(|m| m.contains("44150001") && m.contains("44150005")),
            "expected ChatLink buttons in {:?}",
            msgs
        );
        // Simulate clicking link 44150001 (Disable -> sets firstBossCageMechObjects = false)
        fixture.engine.run(&mut fixture.dispatch, |ctx, host| {
            ctx.core.test_messages.clear();
            let link_hooks: Vec<_> = ctx.core.hooks.values()
                .filter(|h| h.zone && !h.base && h.name == "C_REQUEST_NONDB_ITEM_INFO")
                .map(|h| h.callback.clone())
                .collect();
            assert_eq!(link_hooks.len(), 1);
            let ev = ctx.from_json(&json!({"item": 44150001u32}));
            let res = ctx.call(host, link_hooks[0].clone(), vec![ev], ctx.global)?;
            assert!(matches!(res, V::Bool(false)), "ChatLink hook should silence click");
            Ok(V::Undefined)
        }).unwrap();
        fixture.advance(501);
        let (setting_val, msgs_after) = {
            let ctx = fixture.engine.context.lock().unwrap();
            let dungeons = ctx.own(&ctx.core.settings, "dungeons");
            let row = ctx.own(&dungeons, "9034");
            (ctx.json(&ctx.own(&row, "firstBossCageMechObjects")), ctx.core.test_messages.clone())
        };
        assert_eq!(setting_val, json!(false));
        assert!(!msgs_after.is_empty());
        assert!(fixture.runtime.errors().is_empty(), "{:?}", fixture.runtime.errors());
    }
}
#[test]
fn voice_uses_the_speed_and_volume_chosen_in_game() {
    let Some(mut fixture) = Fixture::new("asura") else { return; };
    for (command, expected) in [("7", (7, 100)), ("10", (10, 100)), ("1", (1, 100))] {
        fixture.engine.run(&mut fixture.dispatch, |ctx, host| {
            ctx.execute_command(host, &[command.to_owned()])?;
            assert_eq!(speech::pace(&ctx.settings_json()["speech"]), expected, "guide {command}");
            Ok(V::Undefined)
        }).unwrap();
    }
    assert_eq!(speech::pace(&json!({"rate":2,"volume":25})), (2, 25));
    assert_eq!(speech::pace(&json!({"rate":0,"volume":0})), (1, 100));
    assert_eq!(speech::pace(&json!({"rate":99.0,"volume":250.0})), (10, 100));
}
#[test]
fn original_settings_help_debug_and_in_game_html_match(){check_original_reference("ui-parity",44);}
fn check_original_reference(folder: &str, minimum: usize) {
        let Some(base) = toolbox_native::test_env::docs_path("tera-guide-reference-20261118") else {
            return;
        };
        let directory = base.join(folder);
    let mut files: Vec<_> = std::fs::read_dir(directory)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect();
    files.sort();
    let mut events = 0;
    let mut packets = 0;
    for file in files {
        if file.extension().is_none_or(|ext| ext != "json") {
            continue;
        }
        let reference: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
        let zone = reference["id"].as_str().unwrap();
        let Some(mut fixture) = Fixture::new(reference["server"].as_str().unwrap()) else {
            return;
        };
        fixture.load(zone);
        for step in reference["steps"].as_array().unwrap() {
            fixture
                .library
                .seed_guide_reference(reference["player"].clone(), step["entity"].clone());
            fixture
                .engine
                .run(&mut fixture.dispatch, |ctx, host| {
                    ctx.core.test_packets.clear();
                    ctx.core.test_messages.clear();
                    let entity = ctx.from_json(&step["entity"]);
                    if step["kind"] == "command" {
                        let args=toolbox_plugin::commands::parse_args(step["key"].as_str().unwrap())?;
                        ctx.execute_command(host,&args[1..])?;
                    }else if step["kind"] == "hook" {
                        let event = ctx.from_json(&step["fields"]);
                        let mut callbacks: Vec<_> = ctx
                            .core
                            .hooks
                            .iter()
                            .filter(|(_, hook)| {
                                hook.zone
                                    && !hook.base
                                    && hook.name == step["key"].as_str().unwrap()
                                    && ctx.is_function(&hook.callback)
                            })
                            .map(|(id, hook)| (*id, hook.order, hook.callback.clone()))
                            .collect();
                        callbacks.sort_by(|a, b| a.1.total_cmp(&b.1).then(a.0.cmp(&b.0)));
                        let mut silenced = false;
                        for (_, _, callback) in callbacks {
                            match ctx.call(host, callback, vec![event.clone()], ctx.global) {
                                Ok(V::Bool(false)) => {
                                    silenced = true;
                                    break;
                                }
                                Ok(_) => {}
                                Err(error) => host
                                    .runtime
                                    .record_error(format!("Guide custom hook: {error:#}")),
                            }
                        }
                        assert_eq!(
                            silenced,
                            step["silenced"].as_bool().unwrap(),
                            "{zone} {} suppression",
                            step["key"]
                        );
                        for key in step["follow"].as_array().unwrap() {
                            ctx.trigger_key(host, key.as_str().unwrap(), entity.clone())?;
                        }
                    } else {
                        ctx.trigger_key(host, step["key"].as_str().unwrap(), entity)?;
                    }
                    Ok(V::Undefined)
                })
                .unwrap_or_else(|e| panic!("{zone} {}: {e:#}", step["key"]));
            let now = fixture.time.load(Ordering::Relaxed);
            fixture.advance(now + 1000);
            fixture.advance(now + 10000);
            let ctx = fixture.engine.context.lock().unwrap();
            let actual = json!(ctx.core.test_packets);
            assert!(
                equivalent(&actual, &step["packets"]),
                "{zone} {}: packets differ\nactual={}\nexpected={}",
                step["key"],
                serde_json::to_string(&actual).unwrap(),
                serde_json::to_string(&step["packets"]).unwrap()
            );
            assert_eq!(
                json!(ctx.core.test_messages),
                step["messages"],
                "{zone} {} proxy text",
                step["key"]
            );
            assert!(
                !fixture
                    .runtime
                    .errors()
                    .iter()
                    .any(|error| error.contains("Unsupported")),
                "{zone} {}: {:?}",
                step["key"],
                fixture.runtime.errors()
            );
            events += 1;
            packets += step["packets"].as_array().unwrap().len();
        }
    }
    assert!(events >= minimum);
    println!("Guide {folder} source parity: {events} events, {packets} generated packets");
}

#[path = "message_tests.rs"]
mod message_tests;
/// The page's list is a copy of the names in the guides.
#[test]
fn the_page_has_the_name_of_every_guide() {
    // Names like "9034_asura" are parts of another guide, not places.
    let guides = compiled::MODULES.iter().filter(|(id, ..)| id.bytes().all(|b| b.is_ascii_digit()));
    let names: serde_json::Map<_, _> = guides.map(|&(id, _, title)| (id.to_owned(), json!(title))).collect();
    let file = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/dungeons.json");
    if std::env::var_os("WRITE_DUNGEONS").is_some() {
        std::fs::write(&file, serde_json::to_vec_pretty(&names).unwrap()).unwrap();
    }
    let saved: serde_json::Map<String, Value> = serde_json::from_slice(&std::fs::read(file).unwrap()).unwrap();
    assert!(saved.iter().eq(names.iter()), "Run this test with WRITE_DUNGEONS=1");
}
/// The app hands the party over through the kit, and the guides find members in it.
#[test]
fn guides_know_who_is_in_the_party() {
    let Some(mut fixture) = Fixture::new("Asura") else { return; };
    let hero = json!({"gameId":111,"playerId":1,"serverId":1,"name":"Hero"});
    fixture.library.seed_guide_reference(hero, json!({"gameId":5}));
    let version = fixture.dispatch.get_compiled_definition("S_PARTY_MEMBER_LIST", None).unwrap().0;
    let list = json!({"leader":{"serverId":1,"playerId":1},"members":[
        {"gameId":111,"playerId":1,"serverId":1,"name":"Hero"},{"gameId":222,"playerId":2,"serverId":1,"name":"Healer"}]});
    toolbox_native::packet::send(&mut fixture.dispatch, "S_PARTY_MEMBER_LIST", version, list).unwrap();
    let raw = fixture.dispatch.emitted_packets.last().unwrap().data.clone();
    fixture.dispatch.handle(raw, true, false).unwrap();
    fixture.engine.run(&mut fixture.dispatch, |ctx, host| {
        let mut ask = |name: &str, id: i128| ctx.host_call(host, name, vec![V::Big(id)], ctx.global);
        assert!(ask("party.has", 222)?.truthy() && !ask("party.has", 111)?.truthy() && !ask("party.has", 5)?.truthy());
        let member = ask("party.get", 222)?;
        assert_eq!(ctx.own(&member, "name").string(), "Healer");
        assert!(ctx.host_call(host, "party.get", vec![V::Big(5)], ctx.global)?.undefined());
        Ok(V::Undefined)
    }).unwrap();
}
