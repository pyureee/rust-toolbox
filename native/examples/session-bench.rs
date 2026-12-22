//! Offline speed and memory measurement of one full login session: every
//! default mod, real packet layouts, real encryption. No game, sockets or input.
//! Usage: session-bench <profile folder> [seconds per packet kind, default 0.05]
//! BENCH_WITHOUT=<mod id,...> leaves mods out; BENCH_QUERIES=1 lists the game-data questions.
#[allow(dead_code)]
#[path = "../tests/support/mod.rs"]
mod support;
use serde_json::{json, Value};
use std::{
    alloc::{GlobalAlloc, Layout, System},
    path::Path,
    sync::{
        atomic::{AtomicU64, AtomicUsize, Ordering},
        Arc, Mutex,
    },
    time::Instant,
};
use toolbox_core::{PaddingTable, ProtocolCatalog, ProxyConnection, Session};
use toolbox_native::{
    camera::CameraStore,
    client_data::ClientData,
    profile::Profile,
    query::Broker,
    session::{ClientServices, ModSession},
    transport::ConnectionHandler,
};
struct Counted;
static LIVE: AtomicUsize = AtomicUsize::new(0);
static CALLS: AtomicUsize = AtomicUsize::new(0);
unsafe impl GlobalAlloc for Counted {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        LIVE.fetch_add(l.size(), Ordering::Relaxed);
        CALLS.fetch_add(1, Ordering::Relaxed);
        unsafe { System.alloc(l) }
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        LIVE.fetch_sub(l.size(), Ordering::Relaxed);
        unsafe { System.dealloc(p, l) }
    }
    unsafe fn realloc(&self, p: *mut u8, l: Layout, n: usize) -> *mut u8 {
        LIVE.fetch_add(n, Ordering::Relaxed);
        LIVE.fetch_sub(l.size(), Ordering::Relaxed);
        CALLS.fetch_add(1, Ordering::Relaxed);
        unsafe { System.realloc(p, l, n) }
    }
}
#[global_allocator]
static ALLOCATOR: Counted = Counted;
fn mib() -> f64 {
    LIVE.load(Ordering::Relaxed) as f64 / 1048576.
}
fn step<T>(name: &str, run: impl FnOnce() -> T) -> T {
    let (live, calls, started) = (mib(), CALLS.load(Ordering::Relaxed), Instant::now());
    let result = run();
    println!(
        "{name:<38} {:>9.2} ms {:>9.2} MiB kept {:>9} allocations",
        started.elapsed().as_secs_f64() * 1000.,
        mib() - live,
        CALLS.load(Ordering::Relaxed) - calls
    );
    result
}
/// (name, version, data, how many per second in a busy fight)
fn packets() -> Vec<(&'static str, u32, Value, f64)> {
    let (me, boss, other) = (111, 900, 222);
    let loc = json!({"x":1000.5,"y":-2000.25,"z":300});
    vec![
        ("S_NPC_LOCATION", 3, json!({"gameId":boss,"loc":loc,"w":1,"speed":80,"dest":loc,"type":0}), 60.),
        ("S_USER_LOCATION", 5, json!({"gameId":other,"loc":loc,"w":1,"speed":120,"dest":loc,"type":0}), 60.),
        ("S_ACTION_STAGE", 9, json!({"gameId":other,"loc":loc,"w":1,"templateId":10102,"skill":{"id":67109164,"type":1},"stage":0,"speed":1.2,"projectileSpeed":1.2,"id":7001,"effectScale":1,"animSeq":[{"duration":500,"xyRate":1,"zRate":1,"distance":50}]}), 40.),
        ("S_ACTION_END", 5, json!({"gameId":other,"loc":loc,"w":1,"templateId":10102,"skill":{"id":67109164,"type":1},"type":0,"id":7001}), 40.),
        ("S_EACH_SKILL_RESULT", 14, json!({"source":other,"owner":0,"target":boss,"templateId":10102,"skill":{"id":67109164,"type":1},"stage":0,"targeting":0,"area":0,"id":7001,"time":1,"value":123456,"type":1,"noctEffect":0,"crit":true,"stackExplode":false,"superArmor":false,"superArmorId":0,"hitCylinderId":0,"reaction":{"enable":false}}), 150.),
        ("S_CREATURE_CHANGE_HP", 6, json!({"curHp":900000000,"maxHp":1000000000,"diff":-123456,"type":1,"target":boss,"source":other,"crit":1}), 60.),
        ("S_BOSS_GAGE_INFO", 3, json!({"id":boss,"huntingZoneId":3101,"templateId":1000,"target":other,"curHp":900000000,"maxHp":1000000000,"enrage":false}), 20.),
        ("S_ABNORMALITY_REFRESH", 2, json!({"target":boss,"id":9950010,"duration":10000,"unk":0,"stacks":1}), 60.),
        ("S_ABNORMALITY_BEGIN", 4, json!({"target":other,"source":other,"id":9950011,"duration":10000,"stacks":1}), 40.),
        ("S_ABNORMALITY_END", 1, json!({"target":other,"id":9950011}), 40.),
        ("S_PLAYER_CHANGE_MP", 1, json!({"currentMp":1000,"maxMp":2000,"diff":10,"type":0,"target":me,"source":me}), 20.),
        ("S_PARTY_MEMBER_CHANGE_HP", 4, json!({"serverId":1,"playerId":11,"currentHp":100000,"maxHp":200000}), 30.),
        ("S_PARTY_MEMBER_CHANGE_MP", 2, json!({"serverId":1,"playerId":11,"currentMp":1000,"maxMp":2000}), 30.),
        ("S_PARTY_MEMBER_ABNORMAL_REFRESH", 3, json!({"serverId":1,"playerId":11,"id":4000,"duration":1000,"stacks":1}), 30.),
        ("S_START_COOLTIME_SKILL", 3, json!({"skill":{"id":67109164,"type":1},"cooldown":500}), 5.),
        ("S_CREATURE_LIFE", 3, json!({"gameId":other,"loc":loc,"alive":true}), 2.),
        ("C_PLAYER_LOCATION", 5, json!({"loc":loc,"w":1,"lookDirection":1,"dest":loc,"type":0,"jumpDistance":0,"inShuttle":false,"time":12345}), 10.),
        ("C_NOTIFY_LOCATION_IN_ACTION", 4, json!({"skill":{"id":67109164,"type":1},"stage":0,"loc":loc,"w":1}), 10.),
        ("S_CHAT", 3, json!({"channel":4,"gameId":other,"name":"Somebody","message":"<FONT>hello world</FONT>"}), 2.),
        ("S_SPAWN_USER", 17, json!({"serverId":1,"playerId":12,"gameId":333,"loc":loc,"w":1,"relation":1,"templateId":10103,"name":"Newcomer","guildName":"Guild","alive":true,"visible":true}), 2.),
        ("S_DESPAWN_USER", 3, json!({"gameId":333,"type":1}), 2.),
        ("S_SPAWN_NPC", 11, json!({"gameId":901,"loc":loc,"w":1,"relation":10,"templateId":1000,"huntingZoneId":3101,"hpLevel":1}), 2.),
        ("S_DESPAWN_NPC", 3, json!({"gameId":901,"loc":loc,"type":1}), 2.),
    ]
}

/// Answers a game-data question with as many rows as the live game has.
fn answer(request: &Value) -> String {
    let query = request["query"].as_str().unwrap_or("");
    let argument = &request["arguments"][0];
    let rows = |count: u32, row: &dyn Fn(u32) -> String| {
        let mut out = String::from("[");
        for id in 0..count {
            if id > 0 { out.push(','); }
            out.push_str(&row(id));
        }
        out.push(']');
        out
    };
    let abnormal = |id: u32| {
        let id = if id < 14000 { id + 1000 } else { id * 100 };
        format!(r#"{{"name":"Abnormal","attributes":{{"id":{id},"bySkillCategory":"{}","infinity":false,"time":"{}","isBuff":true,"kind":{id},"level":1,"notCareDeath":false,"priority":1,"property":2,"isHideOnRefresh":false}},"children":[{{"name":"AbnormalityEffect","attributes":{{"method":2,"tickInterval":1,"type":{},"value":1.{}}}}}]}}"#, id % 7, id * 10, id % 230, id % 90)
    };
    match query {
        "/UserData/" => {
            let mut users = Vec::new();
            for (race, (name, gender)) in [("human","male"),("human","female"),("highelf","male"),("highelf","female"),("aman","male"),("aman","female"),("castanic","male"),("castanic","female"),("popori","male"),("popori","female"),("baraka","male")].iter().enumerate() {
                for (job, class) in ["warrior","lancer","slayer","berserker","sorcerer","archer","priest","elementalist","soulless","engineer","fighter","assassin","glaiver"].iter().enumerate() {
                    users.push(json!({"name":"Template","attributes":{"id":10101 + race * 100 + job,"class":class,"race":name,"gender":gender}}));
                }
            }
            json!([{"name":"UserData","attributes":{},"children":users}]).to_string()
        }
        "/UserData/Template/" => json!([{"attributes":{"id":10101,"class":"warrior","race":"human","gender":"male"}}]).to_string(),
        "/ContinentData/Continent/" => json!([{"attributes":{"id":13,"channelType":"dungeon"}}]).to_string(),
        "/WorldData/SkillConfig/" => json!([{"name":"SkillConfig","attributes":{},"children":[]}]).to_string(),
        "/ItemData/Item/" => rows(60_000, &|id| format!(r#"{{"name":"Item","attributes":{{"id":{id},"combatItemType":"EQUIP_WEAPON","rareGrade":{}}}}}"#, id % 5)),
        "/StrSheet_Item/String/" => rows(60_000, &|id| format!(r#"{{"name":"String","attributes":{{"id":{id},"string":"Item number {id}","toolTip":"A longer description of item {id}, with what it does."}}}}"#)),
        "/StrSheet_Abnormality/String/" => rows(15_814, &|id| format!(r#"{{"name":"String","attributes":{{"id":{},"name":"Effect {id}","tooltip":"What effect {id} does to you."}}}}"#, id + 1000)),
        "/Abnormality/Abnormal/" => rows(15_814, &abnormal),
        "/Abnormality/Abnormal@id>=?" => rows(1_814, &|id| abnormal(id + 14_000)),
        "/Abnormality/Abnormal@id<?" => rows(14_000, &abnormal),
        "/NpcData@huntingZoneId>=?" | "/NpcData@huntingZoneId<?" => rows(400, &|zone| {
            let zone = if query.contains(">=") { zone + 780 } else { zone + 1 };
            format!(r#"{{"name":"NpcData","attributes":{{"huntingZoneId":{zone}}},"children":{}}}"#, rows(30, &|id| format!(r#"{{"name":"Template","attributes":{{"id":{},"scale":1,"resourceSize":100,"size":"large","isObjectNpc":false,"villager":false,"isServant":false,"cannotPassThrough":false}}}}"#, 1000 + id)))
        }),
        "/SkillHotKeyData/HotKey@class=?" => json!([{"name":"HotKey","attributes":{"class":argument},"children":[]}]).to_string(),
        _ => "[]".into(),
    }
}
fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let root = Path::new(args.first().expect("profile folder"));
    let seconds: f64 = args.get(1).map_or(0.05, |v| v.parse().unwrap());
    let started = Instant::now();
    let mut profile = step("profile", || Profile::load(root))?;
    if let Ok(only) = std::env::var("BENCH_WITHOUT") {
        for id in only.split(',') {
            for module in profile.modules.iter_mut().filter(|m| m.id == id) { module.enabled = false; }
        }
    }
    let protocol = profile.protocol_version;
    let catalog = step("protocol files", || {
        ProtocolCatalog::load_for_protocol(&root.join("data"), &profile.platform, profile.major_patch_version, Some(&protocol.to_string()))
    })?;
    let padding = step("padding table", || PaddingTable::load_from_file(&root.join("data/padding.json")))?;
    let (catalog, padding) = (Arc::new(catalog), Arc::new(padding));
    let mut connection = step("connection", || {
        ProxyConnection::new(catalog.clone(), padding.clone(), protocol, profile.major_patch_version, profile.minor_patch_version, &profile.platform, profile.check_integrity)
    });
    let mut client = Session::new(protocol, profile.major_patch_version);
    client.client_keys = [[0x11; 128], [0x22; 128]];
    client.server_keys = [[0x33; 128], [0x44; 128]];
    connection.on_server_data(&[1, 0, 0, 0])?;
    for slot in 0..2 {
        connection.on_client_data(&client.client_keys[slot])?;
        connection.on_server_data(&client.server_keys[slot])?;
    }
    connection.clear_and_trim_outputs();
    client.init();
    let requests = Arc::new(Mutex::new(Vec::<Value>::new()));
    let sent = requests.clone();
    let holder: Arc<Mutex<Option<std::sync::Weak<Broker>>>> = Arc::new(Mutex::new(None));
    let weak = holder.clone();
    let broker = Broker::new(
        Arc::new(move |client, _, payload| {
            if payload["query"].as_str().is_some_and(|q| q.starts_with("/SkillData/")) {
                if let Some(broker) = weak.lock().unwrap().as_ref().and_then(std::sync::Weak::upgrade) {
                    broker.receive(client, json!({"id":payload["id"],"success":true,"data":[]}))?;
                }
            } else {
                sent.lock().unwrap().push(payload);
            }
            Ok(())
        }),
        Arc::new(|| 0),
    );
    *holder.lock().unwrap() = Some(Arc::downgrade(&broker));
    let data = ClientData::start(1, profile.major_patch_version, broker.clone())?;
    let game = data.clone();
    let talk = broker.clone();
    let camera = CameraStore::load(&root.join(&profile.camera_settings))?;
    let bank = toolbox_native::settings::Bank::new(root);
    let clock = Arc::new(AtomicU64::new(0));
    let (elapsed, wall) = (clock.clone(), clock.clone());
    let recorder = Arc::new(support::InputRecorder::default());
    let services = ClientServices {
        logger: None, game_pid: 0, input: Some(recorder.clone()),
        translation: Some(Arc::new(support::TranslationFactory)),
        external: Some(toolbox_native::external::Connection {
            hub: toolbox_native::external::Hub::bind("127.0.0.1:0".parse()?, "127.0.0.1:0".parse()?)?,
            language: "GER".into(), server: json!({"id":1}),
        }),
        client_id: 1, server_id: json!(1), server_name: "Offline".into(), language: "ger".into(),
        queries: broker, data: Some(data), settings: bank, random: Arc::new(|| 0.5),
    };
    let mut session = step("login: load every mod", || {
        ModSession::with_clock_services(root, &profile, connection, camera, Arc::new(|_| Ok(())), "eme", "live",
            Arc::new(move || elapsed.load(Ordering::Acquire)),
            Arc::new(move || 1700000000000 + wall.load(Ordering::Acquire)), services)
    })?;
    println!("until ready to play                    {:>9.2} ms, {:.1} MiB in use", started.elapsed().as_secs_f64() * 1000., mib());
    let send = |session: &mut ModSession, name: &str, version: u32, data: &Value| -> anyhow::Result<Vec<u8>> {
        let dispatch = &mut session.connection().dispatch;
        let fields = toolbox_native::packet::event(dispatch, name, version, data)?;
        dispatch.write_packet_bytes(name, Some(version), &fields)
    };
    let opening = [
        ("S_LOGIN_ACCOUNT_INFO", 3, json!({"antiCheatChecksumSeed":12345})),
        ("S_LOGIN", 14, json!({"gameId":111,"playerId":10,"serverId":1,"templateId":10101,"name":"Offline","alive":true,"level":70})),
        ("S_LOAD_TOPO", 3, json!({"zone":13})),
        ("S_SPAWN_ME", 3, json!({"alive":true,"loc":{"x":0,"y":0,"z":0},"w":0})),
        ("S_SPAWN_USER", 17, json!({"serverId":1,"playerId":11,"gameId":222,"relation":1,"templateId":10102,"name":"Friend","alive":true,"visible":true})),
        ("S_SPAWN_NPC", 11, json!({"gameId":900,"relation":10,"templateId":1000,"huntingZoneId":3101,"hpLevel":5})),
    ];
    let mut asked = std::collections::BTreeMap::<String, usize>::new();
    let (mut texts, mut parse) = (0usize, 0.);
    step("game data (items, effects, monsters)", || -> anyhow::Result<()> {
        let mut idle = 0;
        while idle < 20 {
            let waiting: Vec<Value> = std::mem::take(&mut *requests.lock().unwrap());
            idle = if waiting.is_empty() { idle + 1 } else { 0 };
            for request in waiting {
                *asked.entry(request["query"].as_str().unwrap_or("").to_owned()).or_default() += 1;
                let text = format!(r#"{{"id":{},"success":true,"data":{}}}"#, request["id"], answer(&request));
                texts += text.len();
                let raw = serde_json::value::RawValue::from_string(text)?;
                let one = Instant::now();
                talk.receive_raw(1, &raw)?;
                parse += one.elapsed().as_secs_f64() * 1000.;
            }
            game.poll()?;
            clock.fetch_add(5, Ordering::Release);
            session.before_packet()?;
            session.tick()?;
            session.connection().dispatch.drain_emitted_packets();
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        Ok(())
    })?;
    println!("  {} questions, {:.1} MiB of answers read in {parse:.1} ms", asked.values().sum::<usize>(), texts as f64 / 1048576.);
    step("enter the world", || -> anyhow::Result<()> {
        for (name, version, data) in &opening {
            let raw = send(&mut session, name, *version, data)?;
            session.connection().dispatch.handle(raw, true, false)?;
            session.connection().flush_emitted_packets()?;
        }
        Ok(())
    })?;
    std::thread::sleep(std::time::Duration::from_millis(300)); // background loading
    for _ in 0..4 { clock.fetch_add(50, Ordering::Release); session.tick()?; session.connection().dispatch.drain_emitted_packets(); }
    println!("{:.1} MiB in use after entering", mib());
    if std::env::var_os("BENCH_QUERIES").is_some() {
        for (query, count) in &asked { println!("asked {count}x {query}"); }
    }
    let mut each = Vec::new();
    let mut kinds = Vec::new();
    for (name, version, data, rate) in packets() {
        match send(&mut session, name, version, &data) {
            Ok(raw) => kinds.push((name, raw, rate)),
            Err(error) => println!("skipped {name}.{version}: {error:#}"),
        }
    }
    for (name, raw, rate) in &kinds {
        let incoming = name.starts_with("S_");
        let mut times = Vec::new();
        let (begin, calls) = (Instant::now(), CALLS.load(Ordering::Relaxed));
        let mut count = 0usize;
        while count < 64 || (begin.elapsed().as_secs_f64() < seconds && count < 200_000) {
            clock.fetch_add(1, Ordering::Release);
            let raw = raw.clone();
            let one = Instant::now();
            session.before_packet()?;
            let result = session.connection().dispatch.handle(raw, incoming, false)?;
            std::hint::black_box(&result);
            session.connection().flush_emitted_packets()?;
            session.tick()?;
            session.connection().clear_and_trim_outputs();
            std::hint::black_box(session.wait_duration());
            times.push(one.elapsed().as_nanos() as u64);
            count += 1;
        }
        let calls = (CALLS.load(Ordering::Relaxed) - calls) as f64 / count as f64 - 1.;
        times.sort_unstable();
        let (median, p99) = (times[times.len() / 2] as f64 / 1000., times[times.len() * 99 / 100] as f64 / 1000.);
        println!("{name:<34} {:>5} bytes {median:>8.2} us typical {p99:>8.2} us worst 1% {calls:>7.1} allocations", raw.len());
        each.push((median, *rate));
    }
    let busy: f64 = each.iter().map(|(us, rate)| us * rate).sum();
    let count: f64 = each.iter().map(|(_, rate)| rate).sum();
    println!("busy fight: {count:.0} packets/s, {:.2} us each on average, {:.3}% of one core", busy / count, busy / 10_000.);
    let n = 100_000;
    let begin = Instant::now();
    for _ in 0..n { session.before_packet()?; }
    println!("mod check before each packet           {:>9.0} ns", begin.elapsed().as_nanos() as f64 / n as f64);
    let begin = Instant::now();
    for _ in 0..n { clock.fetch_add(1, Ordering::Release); session.tick()?; }
    println!("idle tick                              {:>9.0} ns", begin.elapsed().as_nanos() as f64 / n as f64);
    let mut keys = vec![0u8; 1 << 20];
    let begin = Instant::now();
    for _ in 0..64 { client.apply_to_server(&mut keys); }
    println!("encryption                             {:>9.2} ns/byte", begin.elapsed().as_nanos() as f64 / (64. * 1048576.));
    for error in session.runtime_errors().iter().chain(&session.connection().dispatch.hook_errors).take(12) {
        println!("ERROR {error}");
    }
    step("logout", || drop(session));
    println!("{:.1} MiB in use after logout", mib());
    Ok(())
}
