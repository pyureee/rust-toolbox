//! Opt-in developer instrumentation. Absent from ordinary/shipping builds.
//! Counts requested Rust allocation bytes, not native allocations or heap commit.
use std::{
    alloc::{GlobalAlloc, Layout, System},
    sync::atomic::{AtomicU64, Ordering},
};
static LIVE: AtomicU64 = AtomicU64::new(0);
static PEAK: AtomicU64 = AtomicU64::new(0);
static ALLOCATIONS: AtomicU64 = AtomicU64::new(0);
static CONTEXT: AtomicU64 = AtomicU64::new(0);
static SAMPLING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static GPU: std::sync::OnceLock<Option<gpui::GpuSpecs>> = std::sync::OnceLock::new();
static DISPLAY_SCALE: AtomicU64 = AtomicU64::new(0);
pub fn update_context(visible: bool, connected: bool) {
    CONTEXT.store(
        visible as u64 | ((connected as u64) << 1),
        Ordering::Relaxed,
    );
}
pub fn observe_gpu(window: &gpui::Window) {
    GPU.get_or_init(|| window.gpu_specs());
    DISPLAY_SCALE.store(f64::from(window.scale_factor()).to_bits(), Ordering::Relaxed);
}
fn output_directory() -> std::path::PathBuf {
    std::env::var_os("RUST_TOOLBOX_MEMORY_DIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| {
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../docs/memory-phase2-20261116")
        })
}
pub struct ImageOwner {
    image: std::sync::Weak<gpui::RenderImage>,
}
impl toolbox_native::memory_profile::Source for ImageOwner {
    fn memory_stats(&self) -> serde_json::Value {
        let image = self.image.upgrade();
        let bytes = image.as_ref().map_or(0, |image| {
            (0..image.frame_count())
                .map(|frame| image.as_bytes(frame).map_or(0, <[u8]>::len))
                .sum::<usize>()
        });
        serde_json::json!({"kind":"decoded_gui_image","asset":"launcher/toolbox-running.gif","alive":image.is_some(),"frames":image.as_ref().map_or(0,|image|image.frame_count()),"decoded_pixel_bytes":bytes,"gpu_and_wrapper_bytes_excluded":true})
    }
}
pub fn track_image(image: &std::sync::Arc<gpui::RenderImage>) -> std::sync::Arc<ImageOwner> {
    let owner = std::sync::Arc::new(ImageOwner {
        image: std::sync::Arc::downgrade(image),
    });
    toolbox_native::memory_profile::register(&owner);
    owner
}
fn add(bytes: usize) {
    let live = LIVE.fetch_add(bytes as u64, Ordering::Relaxed) + bytes as u64;
    PEAK.fetch_max(live, Ordering::Relaxed);
}
struct CountedSystem;
#[global_allocator]
static ALLOCATOR: CountedSystem = CountedSystem;
unsafe impl GlobalAlloc for CountedSystem {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let result = unsafe { System.alloc(layout) };
        if !result.is_null() {
            add(layout.size());
            ALLOCATIONS.fetch_add(1, Ordering::Relaxed);
        }
        result
    }
    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        let result = unsafe { System.alloc_zeroed(layout) };
        if !result.is_null() {
            add(layout.size());
            ALLOCATIONS.fetch_add(1, Ordering::Relaxed);
        }
        result
    }
    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        let result = unsafe { System.realloc(ptr, layout, new_size) };
        if !result.is_null() {
            if new_size >= layout.size() {
                add(new_size - layout.size());
            } else {
                LIVE.fetch_sub((layout.size() - new_size) as u64, Ordering::Relaxed);
            }
            ALLOCATIONS.fetch_add(1, Ordering::Relaxed);
        }
        result
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { System.dealloc(ptr, layout) };
        LIVE.fetch_sub(layout.size() as u64, Ordering::Relaxed);
    }
}
pub fn label(private_mib: f64) -> String {
    format!(
        "RAM: {private_mib:.1} MiB · Rust live: {:.1} MiB · peak: {:.1} MiB [profiling]",
        LIVE.load(Ordering::Relaxed) as f64 / 1048576.,
        PEAK.load(Ordering::Relaxed) as f64 / 1048576.
    )
}
pub fn capture(
    controller: &std::sync::Mutex<toolbox_native::frontend::Controller>,
) -> anyhow::Result<std::path::PathBuf> {
    // Sample the allocator first; collection/report construction has its own
    // temporary allocations and must not be mistaken for gameplay memory.
    let live = LIVE.load(Ordering::Relaxed);
    let peak = PEAK.load(Ordering::Relaxed);
    let calls = ALLOCATIONS.load(Ordering::Relaxed);
    let process = crate::tray::current_process_memory();
    let context = CONTEXT.load(Ordering::Relaxed);
    let launcher_logs = controller.lock().unwrap().log_memory_stats();
    let collections = toolbox_native::memory_profile::capture();
    let accounted: u64 = collections
        .iter()
        .map(|source| {
            source["estimated_heap"]["typical_spare_layout_bytes"]
                .as_u64()
                .unwrap_or(0)
                + source
                    .get("capacity_bytes")
                    .and_then(serde_json::Value::as_u64)
                    .unwrap_or(0)
                + source
                    .get("decoded_pixel_bytes")
                    .and_then(serde_json::Value::as_u64)
                    .unwrap_or(0)
                + if source["kind"] == "shinra" {
                    source["hit_reserved_bytes"].as_u64().unwrap_or(0)
                } else {
                    0
                }
        })
        .sum();
    let report = serde_json::json!({"kind":"manual_memory_profile","pid":std::process::id(),
        "rust_requested_live_bytes_before_capture":live,"rust_requested_peak_bytes_before_capture":peak,"allocation_calls":calls,
        "private_bytes":process.private_bytes,"working_set_bytes":process.working_set_bytes,
        "launcher_visible":(context & 1) != 0,"game_connected":(context & 2) != 0,
        "unattributed_private_minus_requested_live_bytes":process.private_bytes as i128-live as i128,
        "collections":collections,"launcher_logs":launcher_logs,"gpu_specs":GPU.get(),
        "launcher_display_scale":f64::from_bits(DISPLAY_SCALE.load(Ordering::Relaxed)),
        "estimated_accounted_rust_heap_bytes":accounted,"unattributed_rust_live_minus_estimates_bytes":live as i128-accounted as i128,
        "limits":["Requested Rust heap only; native allocation bytes and allocator overhead/retention are excluded.","The gap is unattributed, not a GPU-memory measurement.","This manually requested scan has temporary allocation and lock costs; capture while idle."]});
    let directory = output_directory();
    std::fs::create_dir_all(&directory)?;
    let time = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)?
        .as_millis();
    let path = directory.join(format!("collections-{}-{time}.json", std::process::id()));
    std::fs::write(&path, serde_json::to_vec_pretty(&report)?)?;
    Ok(path)
}
pub fn sample_idle() -> anyhow::Result<std::path::PathBuf> {
    anyhow::ensure!(
        !SAMPLING.swap(true, Ordering::AcqRel),
        "An idle sample is already running"
    );
    struct Guard;
    impl Drop for Guard {
        fn drop(&mut self) {
            SAMPLING.store(false, Ordering::Release);
        }
    }
    let _guard = Guard;
    let mut samples = Vec::with_capacity(60);
    let mut calls = ALLOCATIONS.load(Ordering::Relaxed);
    let mut last = std::time::Instant::now();
    let mut context = CONTEXT.load(Ordering::Relaxed);
    for _ in 0..60 {
        std::thread::sleep(std::time::Duration::from_secs(1));
        let now = std::time::Instant::now();
        let next = ALLOCATIONS.load(Ordering::Relaxed);
        let state = CONTEXT.load(Ordering::Relaxed);
        samples.push((
            now.duration_since(last).as_secs_f64(),
            next - calls,
            context,
            state,
        ));
        last = now;
        calls = next;
        context = state;
    }
    let data:Vec<_>=samples.into_iter().map(|(seconds,calls,before,after)|serde_json::json!({"seconds":seconds,"allocation_calls":calls,"calls_per_second":calls as f64/seconds,
        "launcher_visible":after&1!=0,"tcp_running":after&2!=0,"context_changed":before!=after})).collect();
    let directory = output_directory();
    std::fs::create_dir_all(&directory)?;
    let time = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)?
        .as_millis();
    let path = directory.join(format!("idle-sample-{}-{time}.json", std::process::id()));
    std::fs::write(
        &path,
        serde_json::to_vec_pretty(
            &serde_json::json!({"kind":"manual_60s_allocation_sample","pid":std::process::id(),"samples":data,
        "limits":["No collection scans during sampling; report allocation happens afterward.","Visibility is the launcher's hide flag, not DWM occlusion.","TCP running is not proof the character was idle; compare only user-controlled matching intervals."]}),
        )?,
    )?;
    Ok(path)
}
