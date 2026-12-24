//! Offline measurement only. No game hooks, sockets, or Windows input.
use serde_json::{json, Value};
use std::{
    alloc::{GlobalAlloc, Layout, System},
    hint::black_box,
    path::Path,
    sync::{
        atomic::{AtomicU32, AtomicUsize, Ordering},
        Arc, Mutex,
    },
    time::{Duration, Instant},
};
use toolbox_native::input::{Binding, Gesture};
#[allow(dead_code)]
#[path = "../src/compact_attributes.rs"]
mod compact_attributes;
#[path = "../../crates/toolbox-input/src/repeat.rs"]
mod repeat;
#[path = "../src/snapshot_value.rs"]
mod snapshot_value;
use compact_attributes::{Pool,Row};
#[cfg(feature="memory-profile")]
mod memory_profile {pub use toolbox_native::memory_profile::*;}
use snapshot_value::SnapshotValue;
struct Counted;
static LIVE: AtomicUsize = AtomicUsize::new(0);
static CALLS: AtomicUsize = AtomicUsize::new(0);
unsafe impl GlobalAlloc for Counted {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let result = unsafe { System.alloc(layout) };
        if !result.is_null() {
            LIVE.fetch_add(layout.size(), Ordering::Relaxed);
            CALLS.fetch_add(1, Ordering::Relaxed);
        }
        result
    }
    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        let result = unsafe { System.alloc_zeroed(layout) };
        if !result.is_null() {
            LIVE.fetch_add(layout.size(), Ordering::Relaxed);
            CALLS.fetch_add(1, Ordering::Relaxed);
        }
        result
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        LIVE.fetch_sub(layout.size(), Ordering::Relaxed);
        unsafe { System.dealloc(ptr, layout) };
    }
    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        let result = unsafe { System.realloc(ptr, layout, size) };
        if !result.is_null() {
            LIVE.fetch_add(size, Ordering::Relaxed);
            LIVE.fetch_sub(layout.size(), Ordering::Relaxed);
            CALLS.fetch_add(1, Ordering::Relaxed);
        }
        result
    }
}
#[global_allocator]
static ALLOCATOR: Counted = Counted;
fn timed(mut run: impl FnMut(), count: usize) -> Value {
    let calls = CALLS.load(Ordering::Relaxed);
    let started = Instant::now();
    for _ in 0..count {
        run();
    }
    json!({"iterations":count,"elapsed_ms":started.elapsed().as_secs_f64()*1000.,"allocation_calls":CALLS.load(Ordering::Relaxed)-calls})
}
fn sample(id: usize) -> serde_json::Map<String, Value> {
    json!({"id":id,"combatItemType":"potion","rareGrade":3,"name":format!("Benchmark item {id}"),"tooltip":"Kept verbatim, including all data fields and module mutations."}).as_object().unwrap().clone()
}
fn memory() -> Value {
    let count = 50_000;
    let baseline = LIVE.load(Ordering::Relaxed);
    let before: Vec<_> = (0..count)
        .map(|i| Arc::new(Mutex::new(sample(i))))
        .collect();
    let old_bytes = LIVE.load(Ordering::Relaxed) - baseline;
    black_box(&before);
    drop(before);
    let baseline = LIVE.load(Ordering::Relaxed);
    let pool=Pool::new();
    let mut after: Vec<Row> = (0..count).map(|i| Row::new(sample(i),&pool)).collect();
    pool.finish_loading();
    let packed_bytes = LIVE.load(Ordering::Relaxed) - baseline;
    for row in after.iter_mut().take(100) {
        black_box(row.shared());
    }
    let active_bytes = LIVE.load(Ordering::Relaxed) - baseline;
    black_box(&after);
    drop(after);
    json!({"kind":"synthetic_item_cache_requested_heap_bytes_not_process_RAM","records":count,"expanded_records":100,
        "before_bytes":old_bytes,"packed_bytes":packed_bytes,"after_100_lookups_bytes":active_bytes,
        "saved_percent":100.*(old_bytes-active_bytes) as f64/old_bytes as f64})
}
fn copies() -> Value {
    let player = SnapshotValue::from(
        json!({"aspd":2.611111111111111,"job":3,"inven":{"items":(0..200).map(|i|json!({"id":i,"slot":i,"amount":100,"metadata":{"name":"sample"}})).collect::<Vec<_>>()}}),
    );
    let action = SnapshotValue::from(
        json!({"lastStage":{"skill":{"id":360100},"loc":{"x":1,"y":2,"z":3}},"speed":{"real":2.611111111111111},"effects":{"dist":1}}),
    );
    let cached:Vec<_>=(0..8).map(|i|(format!("PACKET_{i}"),SnapshotValue::from(json!({"skill":{"id":360100},"targets":(0..8).collect::<Vec<_>>(),"moving":true})))).collect();
    let before = timed(
        || {
            let last: serde_json::Map<_, _> = cached
                .iter()
                .map(|(key, value)| (key.clone(), value.owned()))
                .collect();
            black_box((player.owned(), action.owned(), last));
        },
        10_000,
    );
    let after = timed(
        || {
            let last: std::collections::BTreeMap<_, _> = cached
                .iter()
                .map(|(key, value)| (key.clone(), value.shared()))
                .collect();
            black_box((player.shared(), action.shared(), last));
        },
        10_000,
    );
    json!({"kind":"synthetic_cast_snapshot_capture_only_not_full_cast_latency","before":before,"after":after})
}
#[cfg(feature = "shinra-preview")]
fn reset_memory() -> Value {
    use toolbox_meter::{combat::{Hit,Meter,DamageKind},aggregate::Selection};
    let mut meter=Meter::default();
    meter.hits.resize(100_000,Hit { time:0,source:1,target:2,source_player:None,target_player:None,amount:1,skill:360100,
        kind:DamageKind::Damage,critical:false,periodic:false,direction:0,pet:None });
    let before=meter.hits.capacity()*std::mem::size_of::<Hit>();
    meter.reset();
    let after=meter.hits.capacity()*std::mem::size_of::<Hit>();
    black_box(meter.summary(Selection::default()));
    json!({"kind":"actual_meter_hit_buffer_capacity_bytes_at_reset","before_bytes":before,"after_bytes":after,"hits_after_reset":meter.hits.len()})
}
#[cfg(not(feature = "shinra-preview"))]
fn reset_memory() -> Value { Value::Null }
fn compare(root: &Path, original: &Path) -> anyhow::Result<Value> {
    let new: Value = serde_json::from_slice(&std::fs::read(
        root.join("modules/macro-maker/macros/Berserker.json"),
    )?)?;
    let old = toolbox_native::const_data::object(&std::fs::read_to_string(
        original.join("mods/macro-maker-master/macros/Berserker.js"),
    )?)?;
    let mut different = vec![];
    fn diff(path: String, a: &Value, b: &Value, out: &mut Vec<Value>) {
        if a == b {
            return;
        }
        if let (Some(a), Some(b)) = (a.as_object(), b.as_object()) {
            let keys: std::collections::BTreeSet<_> = a.keys().chain(b.keys()).collect();
            for key in keys {
                diff(
                    format!("{path}/{key}"),
                    a.get(key).unwrap_or(&Value::Null),
                    b.get(key).unwrap_or(&Value::Null),
                    out,
                );
            }
        } else {
            out.push(json!({"path":path,"original":a,"rust":b}));
        }
    }
    diff(String::new(), &old, &new, &mut different);
    let compiled = toolbox_native::macro_maker::definition::Definition::compile(new.clone())?;
    let old_compiled = toolbox_native::macro_maker::definition::Definition::compile(old.clone())?;
    Ok(
        json!({"differences":different,"rust_skill36_resolved_key":compiled.key_for(&new["skills"]["36"]["onCast"][0])?.map(|b|b.name),
        "original_skill36_resolved_key":old_compiled.key_for(&old["skills"]["36"]["onCast"][0])?.map(|b|b.name)}),
    )
}
fn schedule() -> anyhow::Result<Value> {
    let (sender, receiver) = crossbeam_channel::bounded(2048);
    let worker = repeat::Worker::new(Arc::new(move |_, _| {
        sender.send(Instant::now())?;
        Ok(true)
    }))?;
    let last = Arc::new(AtomicU32::new(36));
    worker.start(repeat::RepeatRequest {
        binding: Binding::parse("1")?,
        duration: Duration::from_millis(500),
        interval: Duration::from_millis(1),
        stop_on_cast: Some((36, last.clone())),
        keep_alive: None,
        pause: None,
        on_error: Arc::new(|error| eprintln!("{error}")),
    })?;
    let first = receiver.recv_timeout(Duration::from_secs(2))?;
    // Simulate the packet thread doing 50ms of unrelated work; no Runtime tick.
    std::thread::sleep(Duration::from_millis(50));
    let mut times = vec![first];
    times.extend(receiver.try_iter());
    last.store(37, Ordering::Release);
    worker.close();
    let mut gaps: Vec<_> = times
        .windows(2)
        .map(|v| (v[1] - v[0]).as_secs_f64() * 1000.)
        .collect();
    gaps.sort_by(f64::total_cmp);
    Ok(
        json!({"kind":"isolated_native_worker_recorder_no_SendInput","packet_thread_stall_ms":50,"taps_during_stall":times.len(),
        "median_interval_ms":gaps.get(gaps.len()/2),"p95_interval_ms":gaps.get(gaps.len()*95/100)}),
    )
}
fn main() -> anyhow::Result<()> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    anyhow::ensure!(
        args.len() == 3,
        "Usage: performance-audit <release root> <original installed root> <output.json>"
    );
    let presets = compare(Path::new(&args[0]), Path::new(&args[1]))?;
    let output = json!({"preset_comparison":presets,"snapshot_copies":copies(),"client_cache":memory(),"repeat_scheduling":schedule()?,
        "meter_reset":reset_memory(),"build":{"debug_assertions":cfg!(debug_assertions),"instrumented_allocator":true},
        "limitations":["Synthetic offline allocation and timing harness; not live gameplay.","No claim of a measured whole-process RAM reduction until the new build is restarted and compared in the same scene.","Windows scheduling does not guarantee an exact 1ms repeat."]});
    std::fs::write(&args[2], serde_json::to_vec_pretty(&output)?)?;
    println!("{}", serde_json::to_string_pretty(&output)?);
    Ok(())
}
