//! Offline exact requested-allocation deltas for file-backed owners. No network.
use serde_json::json;
use std::{
    alloc::{GlobalAlloc, Layout, System},
    sync::atomic::{AtomicUsize, Ordering},
    time::Instant,
};
use toolbox_native::memory_profile::OfflineOwner;
static LIVE: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);
fn add(n: usize) {
    let live = LIVE.fetch_add(n, Ordering::Relaxed) + n;
    PEAK.fetch_max(live, Ordering::Relaxed);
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
            }
        }
        p
    }
}
fn main() -> anyhow::Result<()> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    anyhow::ensure!(
        args.len() == 3,
        "Usage: phase2-owner-bench <profile> <region> <output.json>"
    );
    let profile = std::path::Path::new(&args[0]);
    let region = args[1].to_str().unwrap();
    let mut result = Vec::new();
    for kind in [
        "protocol",
        "padding",
        "shinra_catalog",
        "pr_skill_tables",
        "pr_ingestion_fixture",
    ] {
        let before = LIVE.load(Ordering::Relaxed);
        PEAK.store(before, Ordering::Relaxed);
        let start = Instant::now();
        let owner = OfflineOwner::load(kind, profile, region)?;
        let elapsed = start.elapsed().as_secs_f64() * 1000.;
        let held = LIVE.load(Ordering::Relaxed);
        let peak = PEAK.load(Ordering::Relaxed);
        let counts = owner.counts();
        let interning_bound = owner.catalog_key_area_saving_upper_bound();
        drop(owner);
        let after_drop = LIVE.load(Ordering::Relaxed);
        result.push(json!({"owner":kind,"requested_bytes_freed_on_drop":held.saturating_sub(after_drop),
            "constructor_live_delta_bytes":held.saturating_sub(before),"constructor_peak_delta_bytes":peak.saturating_sub(before),
            "initialization_residual_bytes":after_drop.saturating_sub(before),"load_ms":elapsed,"counts":counts,"catalog_key_area_saving_upper_bound_bytes":interning_bound}));
    }
    let output = json!({"kind":"offline_file_backed_owner_measurement","serde_json_value_bytes":std::mem::size_of::<serde_json::Value>(),
        "profile":profile,"region":region,"owners":result,
        "limits":["Actual file-backed allocation/drop measurements, not live connected owner attribution.","PR ingestion fixture is small source test data, not the user's entire datacenter.","No proxy, game process, HTTP request, or hardware input is used."]});
    std::fs::write(&args[2], serde_json::to_vec_pretty(&output)?)?;
    println!("{}", serde_json::to_string_pretty(&output)?);
    Ok(())
}
