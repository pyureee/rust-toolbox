//! Offline operating-cost benchmark for unchanged launcher history snapshots.
use std::{alloc::{GlobalAlloc, Layout, System}, hint::black_box, sync::atomic::{AtomicUsize, Ordering::Relaxed}, time::Instant};
use toolbox_native::{frontend::Controller, profile::init_demo};
struct Alloc;
static LIVE: AtomicUsize = AtomicUsize::new(0);
static CALLS: AtomicUsize = AtomicUsize::new(0);
unsafe impl GlobalAlloc for Alloc {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let p = unsafe { System.alloc(layout) };
        if !p.is_null() { LIVE.fetch_add(layout.size(), Relaxed); CALLS.fetch_add(1, Relaxed); }
        p
    }
    unsafe fn dealloc(&self, p: *mut u8, layout: Layout) {
        LIVE.fetch_sub(layout.size(), Relaxed);
        unsafe { System.dealloc(p, layout) };
    }
}
#[global_allocator] static ALLOC: Alloc = Alloc;
fn main() -> anyhow::Result<()> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path().join("profile"); init_demo(&root)?;
    let c = Controller::open(&root)?;
    for i in 0..1000 {
        c.note("INFO", format!("[demo] Log entry {i:04}, {}", "sample diagnostics; ".repeat(16)));
    }
    let warmed = c.snapshot();
    assert_eq!(warmed.logs.len(), 1000);
    assert!(warmed.engine.is_none());
    let mut elapsed = Vec::with_capacity(7);
    let mut retained = Vec::with_capacity(32);
    let before = LIVE.load(Relaxed);
    for _ in 0..retained.capacity() {
        retained.push(c.snapshot());
    }
    let retained_bytes = LIVE.load(Relaxed) - before;
    black_box(&retained);
    drop(retained);
    let calls = CALLS.load(Relaxed);
    for _ in 0..7 {
        let t = Instant::now();
        for _ in 0..1200 { black_box(c.snapshot()); }
        elapsed.push(t.elapsed().as_secs_f64()*1000.0/1200.0);
    }
    elapsed.sort_by(f64::total_cmp);
    let calls = CALLS.load(Relaxed) - calls;
    println!("{}", serde_json::json!({"rows":1000,"retained_views":32,"additional_retained_bytes":retained_bytes,"median_ms_per_snapshot":elapsed[3],"mean_allocations_per_snapshot":calls as f64/8400.0}));
    Ok(())
}

