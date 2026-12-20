//! Offline cache A/B using the GUI's actual serde_json feature set. No game I/O.
use serde_json::{json, Value};
use std::{
    alloc::{GlobalAlloc, Layout, System},
    hint::black_box,
    sync::atomic::{AtomicUsize, Ordering},
    time::Instant,
};
#[allow(dead_code)]
#[path = "../../../native/experiments/compact_attributes_baseline.rs"]
mod baseline;
#[allow(unused_imports)]
mod memory_profile {
    pub use toolbox_native::memory_profile::*;
}
use toolbox_native::memory_profile as proposed;
struct Counter;
static LIVE: AtomicUsize = AtomicUsize::new(0);
unsafe impl GlobalAlloc for Counter {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let p = unsafe { System.alloc(layout) };
        if !p.is_null() {
            LIVE.fetch_add(layout.size(), Ordering::Relaxed);
        }
        p
    }
    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        let p = unsafe { System.alloc_zeroed(layout) };
        if !p.is_null() {
            LIVE.fetch_add(layout.size(), Ordering::Relaxed);
        }
        p
    }
    unsafe fn dealloc(&self, p: *mut u8, layout: Layout) {
        LIVE.fetch_sub(layout.size(), Ordering::Relaxed);
        unsafe { System.dealloc(p, layout) }
    }
    unsafe fn realloc(&self, p: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        let p = unsafe { System.realloc(p, layout, size) };
        if !p.is_null() {
            LIVE.fetch_add(size, Ordering::Relaxed);
            LIVE.fetch_sub(layout.size(), Ordering::Relaxed);
        }
        p
    }
}
#[global_allocator]
static ALLOCATOR: Counter = Counter;
fn sample(id: usize) -> serde_json::Map<String, Value> {
    let mut object=json!({"id":id,"combatItemType":"potion","rareGrade":3,
        "name":format!("Item {}",id%20000),"tooltip":format!("<FONT>Shared tooltip {}. Keep all localized text, flags, effects and values verbatim.</FONT>",id%5000)}).as_object().unwrap().clone();
    if id % 9 == 0 {
        object.insert(
            "effects".into(),
            json!([{"type":211,"value":"1.00","method":4}]),
        );
    }
    object
}
fn main() -> anyhow::Result<()> {
    let output = std::env::args_os()
        .nth(1)
        .expect("Explicit JSON output path required");
    let count = 50000;
    let before = LIVE.load(Ordering::Relaxed);
    let start = Instant::now();
    let mut old: Vec<_> = (0..count)
        .map(|id| baseline::Row::from(sample(id)))
        .collect();
    let old_time = start.elapsed().as_secs_f64() * 1000.;
    let old_bytes = LIVE.load(Ordering::Relaxed) - before;
    for row in old.iter_mut().take(100) {
        black_box(row.shared());
    }
    let old_accessed = LIVE.load(Ordering::Relaxed) - before;
    black_box(&old);
    drop(old);
    let before = LIVE.load(Ordering::Relaxed);
    let start = Instant::now();
    let pool = proposed::Pool::new();
    let mut new: Vec<_> = (0..count)
        .map(|id| proposed::Row::new(sample(id), &pool))
        .collect();
    pool.finish_loading();
    let new_time = start.elapsed().as_secs_f64() * 1000.;
    let new_bytes = LIVE.load(Ordering::Relaxed) - before;
    for (id, row) in new.iter_mut().take(100).enumerate() {
        assert_eq!(*row.shared().lock().unwrap(), sample(id));
    }
    let new_accessed = LIVE.load(Ordering::Relaxed) - before;
    black_box(&new);
    drop(new);
    drop(pool);
    let report = json!({"kind":"offline_synthetic_cache_requested_heap_AB_not_whole_process_RAM","records":count,"expanded_rows":100,
        "gui_serde_json_value_bytes":std::mem::size_of::<Value>(),"proposed_cell_bytes":proposed::Row::cell_bytes(),"proposed_field_entry_bytes":proposed::Row::entry_bytes(),
        "baseline_packed_bytes":old_bytes,"baseline_after_100_lookups_bytes":old_accessed,"baseline_build_ms":old_time,
        "proposed_packed_bytes":new_bytes,"proposed_after_100_lookups_bytes":new_accessed,"proposed_build_ms":new_time,
        "saved_bytes":old_accessed-new_accessed,"saved_percent":100.*(old_accessed-new_accessed)as f64/old_accessed as f64,
        "limits":["Synthetic distribution, not a dump of the user's game cache.","Uses the GUI dependency feature set; standalone native serde_json can have a different layout.","Includes requested heap sizes, not allocator retention or native/GPU allocations."]});
    std::fs::write(output, serde_json::to_vec_pretty(&report)?)?;
    println!("{}", serde_json::to_string_pretty(&report)?);
    Ok(())
}
