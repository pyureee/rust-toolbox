//! Hidden, rendered GPUI-only baseline. No profile, proxy, game or network.
use gpui::{
    div, prelude::*, px, rgb, size, App, Bounds, Context, Render, Window,
    WindowBackgroundAppearance, WindowBounds, WindowOptions,
};
use gpui_platform::application;
use std::{
    alloc::{GlobalAlloc, Layout, System},
    sync::atomic::{AtomicUsize, Ordering},
    time::Duration,
};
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
struct Floor;
impl Render for Floor {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .bg(rgb(0x101317))
            .text_color(rgb(0xffffff))
            .child("TERA Toolbox")
    }
}
fn main() {
    let output = std::env::args_os()
        .nth(1)
        .expect("Explicit output path required");
    application().run(move|cx:&mut App|{
        let handle=cx.open_window(WindowOptions{window_bounds:Some(WindowBounds::Windowed(Bounds::centered(None,size(px(1295.),px(708.)),cx))),titlebar:None,show:false,focus:false,window_background:WindowBackgroundAppearance::Transparent,..Default::default()},|_,cx|cx.new(|_|Floor)).unwrap();
        cx.spawn(async move|cx|{
            cx.background_executor().timer(Duration::from_millis(500)).await;
            let clear=cx.update_window(handle.into(),|_,window,cx|window.draw(cx)).unwrap();cx.update(|cx|clear.clear(cx));
            cx.background_executor().timer(Duration::from_millis(500)).await;
            let clear=cx.update_window(handle.into(),|_,window,cx|window.draw(cx)).unwrap();cx.update(|cx|clear.clear(cx));
            let (private,working,gpu)=cx.update_window(handle.into(),|_,window,_|{
                use windows_sys::Win32::System::{ProcessStatus::{GetProcessMemoryInfo,PROCESS_MEMORY_COUNTERS_EX},Threading::GetCurrentProcess};
                let mut counters:PROCESS_MEMORY_COUNTERS_EX=unsafe{std::mem::zeroed()};counters.cb=std::mem::size_of_val(&counters)as u32;
                let ok=unsafe{GetProcessMemoryInfo(GetCurrentProcess(),&mut counters as *mut _ as *mut _,counters.cb)};assert_ne!(ok,0);
                (counters.PrivateUsage,counters.WorkingSetSize,window.gpu_specs())
            }).unwrap();
            let live=LIVE.load(Ordering::Relaxed);let peak=PEAK.load(Ordering::Relaxed);
            let report=serde_json::json!({"kind":"offline_hidden_rendered_minimal_GPUI_floor","width":1295,"height":708,"private_bytes":private,"working_set_bytes":working,"rust_live_bytes":live,"rust_peak_bytes":peak,"gpu_specs":gpu,
                "limits":["Hidden window rendered twice with frame arenas cleared; not a visible-launcher or connected measurement.","Same local pinned GPUI checkout; this example has a smaller executable/dependency image.","GPU specs are read from the actual backend, not inferred from loaded DLL names."]});
            std::fs::write(output,serde_json::to_vec_pretty(&report).unwrap()).unwrap();
            cx.update(|cx|cx.quit());
        }).detach();
    });
}
