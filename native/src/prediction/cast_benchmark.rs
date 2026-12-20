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
