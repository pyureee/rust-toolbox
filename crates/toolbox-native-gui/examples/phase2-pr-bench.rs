//! PR freeze A/B. Real transform fixture plus explicitly synthetic scale-up.
use serde_json::{json, Value};
use std::{
    alloc::{GlobalAlloc, Layout, System},
    hash::{Hash, Hasher},
    hint::black_box,
    sync::atomic::{AtomicUsize, Ordering},
    time::Instant,
};
use toolbox_native::prediction::data::Records;
static LIVE: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);
static CALLS: AtomicUsize = AtomicUsize::new(0);
fn add(n: usize) {
    let live = LIVE.fetch_add(n, Ordering::Relaxed) + n;
    PEAK.fetch_max(live, Ordering::Relaxed);
    CALLS.fetch_add(1, Ordering::Relaxed);
}
struct Counter;
#[global_allocator]
static ALLOCATOR: Counter = Counter;
unsafe impl GlobalAlloc for Counter {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        let p = unsafe { System.alloc(l) };
        if !p.is_null() {
            add(l.size());
        }
        p
    }
    unsafe fn alloc_zeroed(&self, l: Layout) -> *mut u8 {
        let p = unsafe { System.alloc_zeroed(l) };
        if !p.is_null() {
            add(l.size());
        }
        p
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        LIVE.fetch_sub(l.size(), Ordering::Relaxed);
        unsafe { System.dealloc(p, l) }
    }
    unsafe fn realloc(&self, p: *mut u8, l: Layout, n: usize) -> *mut u8 {
        let p = unsafe { System.realloc(p, l, n) };
        if !p.is_null() {
            if n >= l.size() {
                add(n - l.size());
            } else {
                LIVE.fetch_sub(l.size() - n, Ordering::Relaxed);
                CALLS.fetch_add(1, Ordering::Relaxed);
            }
        }
        p
    }
}
fn digest(value: Value) -> (u64, usize) {
    let bytes = serde_json::to_vec(&value).unwrap();
    let mut hash = std::collections::hash_map::DefaultHasher::new();
    bytes.hash(&mut hash);
    (hash.finish(), bytes.len())
}
fn reads_shared(records: &Records) -> Value {
    let keys: Vec<_> = (0..8).map(|id| id.to_string()).collect();
    for key in &keys {
        black_box(records.get_shared("abnormality", key));
    }
    let calls = CALLS.load(Ordering::Relaxed);
    let start = Instant::now();
    let count = 2000;
    for i in 0..count {
        black_box(records.get_shared("abnormality", &keys[i % keys.len()]));
    }
    json!({"iterations":count,"mean_us":start.elapsed().as_secs_f64()*1_000_000./count as f64,"mean_allocation_calls":(CALLS.load(Ordering::Relaxed)-calls)as f64/count as f64})
}
fn reads(records: &Records) -> Value {
    let keys: Vec<_> = (0..8).map(|id| id.to_string()).collect();
    for key in &keys {
        black_box(records.get("abnormality", key));
    }
    let calls = CALLS.load(Ordering::Relaxed);
    let start = Instant::now();
    let count = 2000;
    for i in 0..count {
        black_box(records.get("abnormality", &keys[i % keys.len()]));
    }
    json!({"iterations":count,"mean_us":start.elapsed().as_secs_f64()*1_000_000./count as f64,"mean_allocation_calls":(CALLS.load(Ordering::Relaxed)-calls)as f64/count as f64})
}
fn main() -> anyhow::Result<()> {
    let output = std::env::args_os()
        .nth(1)
        .expect("Explicit output path required");
    if std::env::args().nth(2).as_deref() == Some("items") {
        return items(output);
    }
    let docs = std::env::var_os("RUST_TOOLBOX_DOCS")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs"));
    let reference: Value = serde_json::from_str(&std::fs::read_to_string(
        docs.join("native-prediction-data-reference.json"),
    )?)?;
    let mut value = reference["initial"].clone();
    let template = value["abnormality"]
        .as_object()
        .unwrap()
        .values()
        .next()
        .unwrap()
        .clone();
    let count = 15814;
    let mut rows = serde_json::Map::new();
    for id in 0..count {
        let mut value = template.clone();
        value["id"] = json!(id);
        rows.insert(id.to_string(), value);
    }
    value["abnormality"] = Value::Object(rows);
    if std::env::args().nth(2).as_deref() == Some("stream") {
        let bytes = serde_json::to_vec(&value)?;
        drop(value);
        let mut experiments = Vec::new();
        for direct in [false, true] {
            let baseline = LIVE.load(Ordering::Relaxed);
            PEAK.store(baseline, Ordering::Relaxed);
            let start = Instant::now();
            let packed = if direct {
                toolbox_native::memory_profile::StreamPrototype::parse(&bytes)?
            } else {
                toolbox_native::memory_profile::StreamPrototype::parse_via_value(&bytes)?
            };
            let elapsed = start.elapsed().as_secs_f64() * 1000.;
            let held = LIVE.load(Ordering::Relaxed) - baseline;
            let peak = PEAK.load(Ordering::Relaxed) - baseline;
            assert_eq!(serde_json::to_vec(&packed.snapshot())?, bytes);
            drop(packed);
            experiments.push(json!({"mode":if direct{"direct_seed_prototype"}else{"value_then_pack"},"requested_live_bytes":held,"requested_peak_delta_bytes":peak,"parse_and_freeze_ms":elapsed,"byte_identical":true}));
        }
        let report = json!({"kind":"offline_streaming_prototype_not_live_broker_integration","rows":count,"raw_bytes":bytes.len(),"experiments":experiments,
            "limits":["The live interface/broker still use the original generation-owned Value path.","No claim of reduced actual connected loading peak until streaming routing is integrated and tested."]});
        std::fs::write(output, serde_json::to_vec_pretty(&report)?)?;
        println!("{}", serde_json::to_string_pretty(&report)?);
        return Ok(());
    }
    let records = Records::from_profile_fixture(value);
    let checksum = digest(records.snapshot());
    let old_reads = reads(&records);
    let before = LIVE.load(Ordering::Relaxed);
    PEAK.store(LIVE.load(Ordering::Relaxed), Ordering::Relaxed);
    let start = Instant::now();
    records.freeze()?;
    let freeze_ms = start.elapsed().as_secs_f64() * 1000.;
    let after = LIVE.load(Ordering::Relaxed);
    let freeze_peak = PEAK.load(Ordering::Relaxed);
    assert_eq!(
        digest(records.snapshot()),
        checksum,
        "Freeze changed serialized fields/order/numbers"
    );
    let new_reads = reads(&records);
    let shared_reads = reads_shared(&records);
    let report = json!({"kind":"synthetic_PR_scale_from_real_ingestion_fixture_not_connected_data","rows":count,"serde_json_value_bytes":std::mem::size_of::<Value>(),
        "live_before_bytes":before,"live_after_bytes":after,"live_saved_bytes":before as i64-after as i64,"freeze_peak_bytes":freeze_peak,"freeze_ms":freeze_ms,
        "old_hot_reads":old_reads,"new_hot_reads":new_reads,"shared_hot_reads":shared_reads,"serialized_digest_unchanged":true,
        "limits":["Scaled fixture repeats source row contents; not a claim of measured connected saving.","Byte-identical per-key checks also run on the unscaled source ingestion fixture."]});
    std::fs::write(output, serde_json::to_vec_pretty(&report)?)?;
    println!("{}", serde_json::to_string_pretty(&report)?);
    Ok(())
}

fn items(output: std::ffi::OsString) -> anyhow::Result<()> {
    const COUNT: u64 = 124_504;
    let source: Vec<_> = (0..COUNT)
        .map(|id| json!({"name":"Item","attributes":{"id":id,"combatItemType":1,"rareGrade":3}}))
        .collect();
    let bytes = serde_json::to_vec(&source)?;
    drop(source);
    let mut experiments = Vec::new();
    for stream in [false, true] {
        let baseline = LIVE.load(Ordering::Relaxed);
        PEAK.store(baseline, Ordering::Relaxed);
        let start = Instant::now();
        let mut items = toolbox_native::memory_profile::ItemFixture::parse(&bytes, stream)?;
        let elapsed = start.elapsed();
        let live = LIVE.load(Ordering::Relaxed) - baseline;
        let peak = PEAK.load(Ordering::Relaxed) - baseline;
        for id in (0..COUNT).step_by(127) {
            assert_eq!(items.get(id), Some(json!({"id":id,"combatItemType":1,"rareGrade":3})));
        }
        drop(items);
        experiments.push(json!({
            "stream":stream,"requested_live_bytes":live,"requested_peak_delta_bytes":peak,
            "parse_ms":elapsed.as_secs_f64()*1000.
        }));
    }
    let report = json!({
        "kind":"synthetic_item_loading_comparison","rows":COUNT,"raw_bytes":bytes.len(),
        "experiments":experiments,
        "limits":"Requested allocator bytes above the input baseline. The fixture has no live game or renderer."
    });
    std::fs::write(output, serde_json::to_vec_pretty(&report)?)?;
    println!("{report}");
    Ok(())
}
