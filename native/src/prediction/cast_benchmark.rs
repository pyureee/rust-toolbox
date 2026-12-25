//! Explicit offline performance probe. No native input, sockets, or game process.
use super::{
    app::{ClassPolicies, Graph},
    test_support::Rig,
};
use serde_json::{json, Value};
use std::{
    alloc::{GlobalAlloc, Layout, System},
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Arc,
    },
    time::Instant,
};
static TRACK: AtomicBool = AtomicBool::new(false);
static ALLOCS: AtomicU64 = AtomicU64::new(0);
struct Counter;
unsafe impl GlobalAlloc for Counter {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        if TRACK.load(Ordering::Relaxed) {
            ALLOCS.fetch_add(1, Ordering::Relaxed);
        }
        unsafe { System.alloc(layout) }
    }
    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        if TRACK.load(Ordering::Relaxed) {
            ALLOCS.fetch_add(1, Ordering::Relaxed);
        }
        unsafe { System.alloc_zeroed(layout) }
    }
    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        if TRACK.load(Ordering::Relaxed) {
            ALLOCS.fetch_add(1, Ordering::Relaxed);
        }
        unsafe { System.realloc(ptr, layout, size) }
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { System.dealloc(ptr, layout) }
    }
}
#[global_allocator]
static ALLOCATOR: Counter = Counter;
struct NoInput;
impl crate::input::Factory for NoInput {
    fn open(
        &self,
        _: u32,
        _: crate::transport::WakeSlot,
    ) -> anyhow::Result<Arc<dyn crate::input::Session>> {
        panic!("The cast benchmark must never open hardware input")
    }
}
#[test]
#[ignore = "Manual offline performance probe; run alone with --test-threads=1"]
fn berserker_cast_path() {
    let output =
        std::env::var_os("RUST_TOOLBOX_BENCH_OUTPUT").expect("Explicit output path required");
    let rampage = std::env::var_os("RUST_TOOLBOX_BENCH_RAMPAGE").is_some();
    let Some(report) = run(rampage, 5, true) else { return; };
    std::fs::write(output, serde_json::to_vec_pretty(&report).unwrap()).unwrap();
    eprintln!(
        "casts={} mean_us={} median_us={} allocations={}",
        report["casts"], report["mean_us"], report["median_us"], report["mean_allocation_calls"]
    );
}
#[test]
fn requested_finisher_remains_immediate_before_the_last_rampage_server_confirmation() {
    let Some(report) = run(true, 1, false) else { return; };
    assert_eq!(report["casts"], 12);
}
fn run(rampage: bool, rounds: usize, measure: bool) -> Option<Value> {
    let reference = crate::test_env::docs_json("native-prediction-full-reference.json")?;
    let scenario = reference["scenarios"]
        .as_array()
        .unwrap()
        .iter()
        .find(|v| v["job"] == 3)
        .unwrap();
    let source = crate::test_env::reference_path("mods/ping-remover-legacy")?;
    let config: Value =
        serde_json::from_slice(&std::fs::read(source.join("config.json")).unwrap()).unwrap();
    let skill_config: Value =
        serde_json::from_slice(&std::fs::read(source.join("skills.json")).unwrap()).unwrap();
    let table = super::skills::table::parse(
        &std::fs::read(
            source
                .join("skills")
                .join(scenario["file"].as_str().unwrap()),
        )
        .unwrap(),
    )
    .unwrap();
    let mut results = vec![];
    for _ in 0..rounds {
        let policies = Arc::new(ClassPolicies::default());
        let mut rig = Rig::with_policies(3, Some(policies.contracts(false)))?;
        rig.host.kernel.settings.mutate(|settings| {
            *settings = config.clone();
            settings["lancer_entry_precast"]["keyboard"] = json!({"enabled":false});
            settings["debug"] = json!(false);
        });
        *rig.records.lock().unwrap() = json!({"abnormality":scenario["records"]});
        if let Ok(mode)=std::env::var("RUST_TOOLBOX_BENCH_RECORDS_MODE"){rig.use_records_backend(mode=="frozen");}
        let graph = Graph::install(
            &rig.root(),
            rig.host.clone(),
            &mut rig.dispatch,
            policies,
            super::keyboard::Parameters {
                factory: Arc::new(NoInput),
                pid: 0,
                wake: Default::default(),
            },
        )
        .unwrap();
        rig.host
            .kernel
            .tables
            .replace(table.clone(), skill_config["berserker"].clone())
            .unwrap();
        rig.host
            .runtime
            .clone()
            .emit(&mut rig.dispatch, "prediction.skills.loaded", &Value::Null);
        rig.dispatch.emitted_packets.clear();
        if rampage {
            for case in scenario["cases"].as_array().unwrap().iter().filter(|case| {
                ["S_ITEMLIST", "S_SKILL_LIST"]
                    .iter()
                    .any(|name| case["name"] == *name)
            }) {
                let hex = case["input"].as_str().unwrap();
                let bytes = (0..hex.len())
                    .step_by(2)
                    .map(|at| u8::from_str_radix(&hex[at..at + 2], 16).unwrap())
                    .collect();
                rig.dispatch.handle(bytes, true, false).unwrap();
            }
            rig.packet(
                "S_PLAYER_STAT_UPDATE",
                json!({"attackSpeed":95,"attackSpeedBonus":140,"stamina":5000,"mp":5000}),
                false,
            );
            rig.packet("S_ACTION_STAGE",json!({"gameId":111,"id":7,"skill":350130,"stage":0,"speed":2.6111112,"loc":{"x":1,"y":2,"z":3},"w":1}),true);
            for index in 0..12 {
                rig.advance(600 + index * 253);
                let version = rig
                    .host
                    .kernel
                    .library
                    .packet
                    .get("C_START_SKILL", None)
                    .unwrap();
                let event = crate::packet::event(
                    &mut rig.dispatch,
                    "C_START_SKILL",
                    version,
                    &json!({"skill":360100,"loc":{"x":1,"y":2,"z":3},"w":1}),
                )
                .unwrap();
                let bytes = rig
                    .dispatch
                    .write_packet_bytes("C_START_SKILL", Some(version), &event)
                    .unwrap();
                ALLOCS.store(0, Ordering::Relaxed);
                TRACK.store(measure, Ordering::Relaxed);
                let start = Instant::now();
                let result = rig.dispatch.handle(bytes, false, false);
                let elapsed = start.elapsed();
                TRACK.store(false, Ordering::Relaxed);
                let allocs = ALLOCS.load(Ordering::Relaxed);
                result.unwrap();
                results.push(json!({"skill":360100,"microseconds":elapsed.as_secs_f64()*1_000_000.,"allocations":allocs}));
                let action = rig.host.kernel.core.action_info();
                assert_eq!(
                    super::host::id(&action["lastStage"]["skill"]) / 10000,
                    36,
                    "Rampage did not predict: {action}"
                );
                let predicted_at = super::host::number(&action["lastStage"]["_time"]);
                assert_eq!(
                    predicted_at,
                    rig.host.now() as f64,
                    "Legal Rampage was deferred"
                );
                if index != 11 {
                    rig.advance(780 + index * 253);
                    rig.packet("S_ACTION_STAGE", action["lastStage"].clone(), false);
                }
                rig.dispatch.emitted_packets.clear();
            }
            let last_rampage = rig.host.kernel.core.action_info()["lastStage"].clone();
            rig.advance(600 + 11 * 253 + 176);
            rig.packet(
                "C_START_SKILL",
                json!({"skill":370100,"loc":{"x":1,"y":2,"z":3},"w":1}),
                false,
            );
            let finisher = rig.host.kernel.core.action_info();
            assert_eq!(
                super::host::id(&finisher["lastStage"]["skill"]) / 10000,
                37,
                "Requested finisher was not predicted"
            );
            assert_eq!(
                super::host::number(&finisher["lastStage"]["_time"]),
                rig.host.now() as f64,
                "Finisher was artificially deferred"
            );
            rig.advance(600 + 11 * 253 + 180);
            rig.packet("S_ACTION_STAGE", last_rampage, false);
            assert_eq!(
                super::host::id(&rig.host.kernel.core.action_info()["lastStage"]["skill"]) / 10000,
                37,
                "Late Rampage confirmation replaced the finisher"
            );
            graph.close(&mut rig.dispatch).unwrap();
            continue;
        }
        for case in scenario["cases"].as_array().unwrap() {
            let now = 1700000001000 + case["time"].as_u64().unwrap();
            rig.time.store(now, Ordering::Release);
            if let Some(input) = case["input"].as_str() {
                let bytes: Vec<_> = (0..input.len())
                    .step_by(2)
                    .map(|at| u8::from_str_radix(&input[at..at + 2], 16).unwrap())
                    .collect();
                let cast = case["name"] == "C_START_SKILL";
                let skill = cast.then(|| {
                    let parsed = rig
                        .dispatch
                        .parse_packet("C_START_SKILL", None, &bytes)
                        .unwrap();
                    super::host::id(&crate::game_model::value(&parsed["skill"]))
                });
                ALLOCS.store(0, Ordering::Relaxed);
                TRACK.store(cast && measure, Ordering::Relaxed);
                let start = Instant::now();
                let result = rig.dispatch.handle(
                    bytes,
                    case["name"].as_str().unwrap().starts_with('S'),
                    false,
                );
                let elapsed = start.elapsed();
                TRACK.store(false, Ordering::Relaxed);
                let allocs = ALLOCS.load(Ordering::Relaxed);
                result.unwrap();
                if cast {
                    results.push(json!({"skill":skill,"microseconds":elapsed.as_secs_f64()*1_000_000.,"allocations":allocs}));
                }
            }
            for _ in 0..4096 {
                rig.host
                    .runtime
                    .clone()
                    .advance(&mut rig.dispatch, now)
                    .unwrap();
                if rig
                    .host
                    .runtime
                    .wait_duration(std::time::Duration::from_secs(1))
                    != std::time::Duration::ZERO
                {
                    break;
                }
            }
            rig.dispatch.emitted_packets.clear();
            assert!(
                rig.dispatch.hook_errors.is_empty(),
                "{:?}",
                rig.dispatch.hook_errors
            );
            assert!(rig.host.runtime.errors().is_empty());
        }
        graph.close(&mut rig.dispatch).unwrap();
    }
    let times: Vec<_> = results
        .iter()
        .map(|v| v["microseconds"].as_f64().unwrap())
        .collect();
    let allocations: Vec<_> = results
        .iter()
        .map(|v| v["allocations"].as_u64().unwrap())
        .collect();
    let mut sorted = times.clone();
    sorted.sort_by(f64::total_cmp);
    let report = json!({"kind":if rampage {"full_Berserker_graph_synthetic_Rampage_burst_not_live_latency"} else {"full_Berserker_graph_fixture_packet_processing_not_live_request_latency"},"debug_assertions":cfg!(debug_assertions),"live_debug":false,
        "casts":results.len(),"mean_us":times.iter().sum::<f64>()/times.len() as f64,"median_us":sorted[sorted.len()/2],"p95_us":sorted[sorted.len()*95/100],
        "mean_allocation_calls":allocations.iter().sum::<u64>() as f64/allocations.len() as f64,"samples":results});
    Some(report)
}
/// What every class does in the same made-up fight, written packet by packet so that two builds
/// can be compared, and what each kind of packet costs.
#[test]
#[ignore = "Manual offline performance probe; run alone with --test-threads=1"]
fn every_class_in_a_fight() {
    use std::io::Write;
    let output =
        std::env::var_os("RUST_TOOLBOX_BENCH_OUTPUT").expect("Explicit output path required");
    let Some(source) = crate::test_env::reference_path("mods/ping-remover-legacy") else { return; };
    let read = |name: &str| std::fs::read(source.join(name)).unwrap();
    let config: Value = serde_json::from_slice(&read("config.json")).unwrap();
    let skill_config: Value = serde_json::from_slice(&read("skills.json")).unwrap();
    let mut out = std::io::BufWriter::new(std::fs::File::create(output).unwrap());
    for (job, class) in [
        "Warrior", "Lancer", "Slayer", "Berserker", "Sorcerer", "Archer", "Priest", "Mystic",
        "Reaper", "Gunner", "Brawler", "Ninja", "Valkyrie",
    ]
    .into_iter()
    .enumerate()
    {
        let table =
            super::skills::table::parse(&read(&format!("skills/female/elin/{class}.json"))).unwrap();
        let skills: Vec<u32> = table.as_object().unwrap().keys().filter_map(|id| id.parse().ok()).collect();
        let mut buffs = vec![];
        for skill in table.as_object().unwrap().values() {
            for list in [&skill["abnormalityApply"], &skill["abnormalityRedirect"], &skill["abnormalityConsume"]["stage"], &skill["abnormalityConsume"]["end"]] {
                buffs.extend(list.as_array().into_iter().flatten().filter_map(|item| item["id"].as_u64()));
            }
        }
        buffs.push(999);
        let records: serde_json::Map<_, _> = buffs.iter().map(|id| {
            let effect = json!([{"type":([24, 5, 239, 334, 36, 261][*id as usize % 6]),"method":2 + id % 2,"value":1.2}]);
            (id.to_string(), json!({"id":id,"time":5000,"bySkillCategory":[],"AbnormalityEffect":effect}))
        }).collect();
        let policies = Arc::new(ClassPolicies::default());
        let Some(mut rig) = Rig::with_policies(job as u32, Some(policies.contracts(false))) else { return; };
        rig.host.kernel.settings.mutate(|settings| {
            *settings = config.clone();
            settings["lancer_entry_precast"]["keyboard"] = json!({"enabled":false});
            settings["debug"] = json!(false);
        });
        *rig.records.lock().unwrap() = json!({"abnormality":records});
        let keys = super::keyboard::Parameters { factory: Arc::new(NoInput), pid: 0, wake: Default::default() };
        let graph = Graph::install(&rig.root(), rig.host.clone(), &mut rig.dispatch, policies, keys).unwrap();
        rig.host.kernel.tables.replace(table, skill_config[&class.to_lowercase()].clone()).unwrap();
        rig.host.runtime.clone().emit(&mut rig.dispatch, "prediction.skills.loaded", &Value::Null);
        rig.packet("S_ITEMLIST", json!({"gameId":111,"container":14,"items":[{"id":200,"dbid":2001,"slot":1,"amount":1}]}), false);
        rig.packet("S_PLAYER_STAT_UPDATE", json!({"hp":100,"maxHp":100,"mp":5000,"maxMp":5000,"stamina":5000,"attackSpeed":100,"attackSpeedBonus":25}), false);
        let learned: Vec<_> = skills.iter().filter(|id| *id % 100 == 0).map(|id| json!({"id":id,"active":true})).collect();
        rig.packet("S_SKILL_LIST", json!({"skills":learned}), false);
        let mut seed = job as u64 + 1;
        let mut random = move |below: usize| {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (seed >> 33) as usize % below
        };
        let mut costs = std::collections::BTreeMap::<String, Vec<(f64, u64)>>::new();
        let (mut now, mut skill, mut action) = (0u64, skills[0], 50000);
        for step in 0..4000 {
            let loc = json!({"x":random(300),"y":random(300),"z":3});
            let (mut who, mut gid) = ("own", 111);
            if random(3) == 0 {
                (who, gid) = ("others", 222);
            }
            let stage = json!({"gameId":gid,"loc":loc,"w":1.5,"templateId":10101 + job,"skill":skill,"stage":0,"speed":1.25,"projectileSpeed":1.25,"id":action,"effectScale":1,"animSeq":[{"duration":500,"xyRate":1,"zRate":1,"distance":50}]});
            let (name, event) = match random(16) {
                0..=3 => {
                    who = "own";
                    let base = random(4) != 0;
                    let picked = skills[random(skills.len())];
                    skill = if base { picked - picked % 100 } else { picked };
                    ("C_START_SKILL", json!({"skill":skill,"w":1.5,"loc":loc,"dest":loc,"moving":random(2) == 0,"continue":random(8) == 0}))
                }
                4..=5 => {
                    who = "own";
                    ("C_PRESS_SKILL", json!({"skill":skill,"press":random(2) == 0,"loc":loc,"w":1.5}))
                }
                6..=7 => ("S_ACTION_STAGE", stage),
                8 => ("S_ACTION_END", json!({"gameId":gid,"loc":loc,"w":1.5,"templateId":10101 + job,"skill":skill,"type":([0, 4, 9, 39][random(4)]),"id":action})),
                9 => {
                    let hit = random(6) == 0;
                    let reaction = json!({"enable":hit,"push":false,"loc":loc,"w":1.5,"skill":{"id":1,"type":2},"stage":0,"id":action,"animSeq":[{"duration":300}]});
                    ("S_EACH_SKILL_RESULT", json!({"source":if hit { 900 } else { gid },"target":if hit { 111 } else { 900 },"templateId":10101 + job,"skill":skill,"id":action,"value":5,"type":1,"reaction":reaction}))
                }
                10 => ("S_ABNORMALITY_BEGIN", json!({"target":gid,"source":gid,"id":buffs[random(buffs.len())],"duration":3000,"stacks":1})),
                11 => ("S_ABNORMALITY_REFRESH", json!({"target":gid,"id":buffs[random(buffs.len())],"duration":3000,"stacks":2})),
                12 => ("S_ABNORMALITY_END", json!({"target":gid,"id":buffs[random(buffs.len())]})),
                13 => {
                    who = "own";
                    ("S_START_COOLTIME_SKILL", json!({"skill":skill,"cooldown":random(9000)}))
                }
                14 => {
                    who = "own";
                    if random(2) == 0 {
                        ("S_CANNOT_START_SKILL", json!({"skill":skill}))
                    } else {
                        ("C_CANCEL_SKILL", json!({"skill":skill,"type":([2, 6][random(2)])}))
                    }
                }
                _ => {
                    who = "own";
                    ("C_NOTIFY_LOCATION_IN_ACTION", json!({"skill":skill,"stage":0,"loc":loc,"w":1.5}))
                }
            };
            action += u32::from(random(3) == 0);
            let version = rig.host.kernel.library.packet.get(name, None).unwrap();
            let fields = crate::packet::event(&mut rig.dispatch, name, version, &event).unwrap();
            let bytes = rig.dispatch.write_packet_bytes(name, Some(version), &fields).unwrap();
            ALLOCS.store(0, Ordering::Relaxed);
            TRACK.store(true, Ordering::Relaxed);
            let start = Instant::now();
            let kept = rig.dispatch.handle(bytes, name.starts_with('S'), false).unwrap();
            let elapsed = start.elapsed().as_secs_f64() * 1e6;
            TRACK.store(false, Ordering::Relaxed);
            costs.entry(format!("{name} {who}")).or_default().push((elapsed, ALLOCS.load(Ordering::Relaxed)));
            writeln!(out, "{class} {step} {now} {name} {event} -> {kept:02x?}").unwrap();
            for wait in 0..=[5, 30, 120, 400][random(4)] {
                now += u64::from(wait > 0);
                rig.time.store(1700000001000 + now, Ordering::Release);
                rig.host.runtime.clone().advance(&mut rig.dispatch, 1700000001000 + now).unwrap();
                for packet in std::mem::take(&mut rig.dispatch.emitted_packets) {
                    writeln!(out, "  {now} {} {} {:02x?}", packet.outgoing, packet.fake, packet.data).unwrap();
                }
            }
            if step % 50 == 0 {
                writeln!(out, "  {}", rig.host.kernel.core.action_info()).unwrap();
            }
        }
        writeln!(out, "{class} errors {:?} {:?}", rig.dispatch.hook_errors, rig.host.runtime.errors()).unwrap();
        for (name, mut costs) in costs {
            costs.sort_by(|a, b| a.0.total_cmp(&b.0));
            let allocs = costs.iter().map(|cost| cost.1).sum::<u64>() as f64 / costs.len() as f64;
            eprintln!("{class:<10} {name:<34} {:>6.2} us typical {allocs:>7.1} allocations", costs[costs.len() / 2].0);
        }
        graph.close(&mut rig.dispatch).unwrap();
    }
}
