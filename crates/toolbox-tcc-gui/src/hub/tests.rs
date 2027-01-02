//! TCC's real windows in a program and on a desktop of their own, which nobody sees. The mouse is made up: if Windows
//! really moved a window here, it would take the mouse of whoever sits at the PC.
use super::{start, with, Hub, Link, USED};
use crate::{native::{self, Handle, Mouse}, windows};
use gpui::{point, px, AsyncApp, InputEvent, MouseButton, MouseDownEvent, QuitMode};
use std::{cell::RefCell, collections::BTreeMap, time::{Duration, Instant}};
use toolbox_tcc::{testing, Shared, WindowId};
use windows_sys::{w, Win32::{
    Foundation::*, Graphics::Gdi::{RedrawWindow, RDW_INVALIDATE},
    System::{StationsAndDesktops::{CloseDesktop, CreateDesktopW}, Threading::{CreateProcessW, GetExitCodeProcess, TerminateProcess, WaitForSingleObject, PROCESS_INFORMATION, STARTUPINFOW}},
    UI::WindowsAndMessaging::*,
}};

#[derive(Default)]
struct Drawn { times: BTreeMap<WindowId, u32>, handles: BTreeMap<WindowId, f32>, wait: Duration }
thread_local! { static DRAWN: RefCell<Drawn> = RefCell::default(); }
/// A window is being drawn, with its handle this visible: note it, and take as long as the test wants.
pub(crate) fn drawn(id: WindowId, handle: f32) {
    let wait = DRAWN.with_borrow_mut(|drawn| { *drawn.times.entry(id).or_default() += 1; drawn.handles.insert(id, handle); drawn.wait });
    let start = Instant::now();
    while start.elapsed() < wait { std::hint::spin_loop(); }
}
/// How visible the handle is that the player sees now.
fn handle(id: WindowId) -> f32 { DRAWN.with_borrow(|drawn| drawn.handles.get(&id).copied().unwrap_or(0.)) }

/// Run one of the ignored tests below in a program of its own on a desktop of its own.
fn alone(test: &str) {
    let wide = |text: &str| text.encode_utf16().chain([0]).collect::<Vec<_>>();
    let name = format!("tcc-test-{}-{test}", std::process::id());
    let mut line = wide(&format!("\"{}\" --exact hub::tests::{test} --ignored --nocapture --test-threads=1", std::env::current_exe().unwrap().display()));
    unsafe {
        let desktop = CreateDesktopW(wide(&name).as_ptr(), std::ptr::null(), std::ptr::null(), 0, GENERIC_ALL, std::ptr::null());
        assert!(!desktop.is_null(), "no desktop: {}", std::io::Error::last_os_error());
        let mut place = wide(&format!("WinSta0\\{name}"));
        let start = STARTUPINFOW { cb: size_of::<STARTUPINFOW>() as u32, lpDesktop: place.as_mut_ptr(), ..std::mem::zeroed() };
        let mut program: PROCESS_INFORMATION = std::mem::zeroed();
        let started = CreateProcessW(std::ptr::null(), line.as_mut_ptr(), std::ptr::null(), std::ptr::null(), 0, 0, std::ptr::null(), std::ptr::null(), &start, &mut program);
        assert!(started != 0, "no program: {}", std::io::Error::last_os_error());
        let mut code = 0;
        if WaitForSingleObject(program.hProcess, 90_000) != WAIT_OBJECT_0 { TerminateProcess(program.hProcess, 99); WaitForSingleObject(program.hProcess, 5000); }
        GetExitCodeProcess(program.hProcess, &mut code);
        CloseHandle(program.hThread);
        CloseHandle(program.hProcess);
        CloseDesktop(desktop);
        assert_eq!(code, 0, "{test} failed; see above (99: it took too long)");
    }
}
/// Everything a fight shows.
const FIGHT: [WindowId; 6] = [WindowId::Cooldowns, WindowId::Character, WindowId::Boss, WindowId::Buffs, WindowId::Group, WindowId::Class];
/// Start TCC with a character in a fight, and let `then` look at it once the windows are there.
fn fight(then: impl AsyncFnOnce(&mut AsyncApp, Link) + 'static) {
    native::pretend(Mouse { at: (-5000, -5000), shown: true, ..Default::default() });
    gpui_platform::application().with_assets(crate::assets::TccAssets).with_quit_mode(QuitMode::Explicit).run(move |cx| {
        let link = Link::new(Shared::new(testing::tcc()), |_| {});
        start(link.clone(), cx);
        cx.spawn(async move |cx| {
            link.set_game(native::own_pid());
            cx.update(|cx| with(cx, |t| {
                for id in FIGHT { windows::scene(id, t, "default"); t.edit_window(id, |w, _| (w.enabled, w.visible) = (true, true)); }
                for id in [WindowId::FloatingButton, WindowId::NotificationArea, WindowId::Flight] { t.edit_window(id, |w, _| w.enabled = false); }
                (t.game.logged, t.game.loading_screen, t.visibility.force_focused, t.visibility.force_undim) = (true, false, true, true);
                t.touch_all();
            }));
            until(cx, "the windows are there", |cx| cx.update(|cx| FIGHT.iter().all(|id| super::is_open(cx, *id)))).await;
            wait(cx, 500).await;
            then(cx, link).await;
            // Not by leaving the app's loop: a window that is still being moved would keep it.
            std::process::exit(0);
        }).detach();
    });
}
async fn wait(cx: &AsyncApp, ms: u64) { cx.background_executor().timer(Duration::from_millis(ms)).await }
/// Wait until something is true, but not forever. A panic in here would only end the task.
async fn until(cx: &mut AsyncApp, what: &str, mut done: impl FnMut(&mut AsyncApp) -> bool) {
    let start = Instant::now();
    while !done(cx) {
        if start.elapsed() > Duration::from_secs(15) { eprintln!("Waited in vain until {what}."); std::process::exit(1); }
        wait(cx, 20).await;
    }
}
fn window(cx: &AsyncApp, id: WindowId) -> Handle { cx.update(|cx| cx.global::<Hub>().windows[&id].native) }

#[test]
fn every_window_gets_its_turn_while_drawing_is_slow() { alone("slow_drawing"); }
#[test]
#[ignore = "started by the test above"]
fn slow_drawing() {
    fight(async |cx, link| {
        // GPUI wants every window drawn after each picture of the screen; here the screen may be off.
        let all: Vec<_> = FIGHT.iter().map(|id| window(cx, *id).0).collect();
        std::thread::spawn(move || loop {
            std::thread::sleep(Duration::from_millis(7));
            for window in &all { unsafe { RedrawWindow(*window as HWND, std::ptr::null(), std::ptr::null_mut(), RDW_INVALIDATE); } }
        });
        std::thread::spawn(move || loop { link.tcc().lock().touch_all(); link.wake(); std::thread::sleep(Duration::from_millis(5)); });
        DRAWN.with_borrow_mut(|drawn| drawn.wait = Duration::from_millis(15));
        wait(cx, 500).await;
        DRAWN.with_borrow_mut(|drawn| drawn.times.clear());
        wait(cx, 3000).await;
        let times = DRAWN.with_borrow(|drawn| drawn.times.clone());
        println!("drawn in 3 s: {times:?}");
        if FIGHT.iter().any(|id| times.get(id).is_none_or(|times| *times < 3)) { std::process::exit(1); }
    });
}

/// A place on the content of a window, as the window and as the desktop count it.
fn spot(cx: &AsyncApp, id: WindowId) -> ((i32, i32), (i32, i32)) {
    let rect = window(cx, id).rect().unwrap();
    ((20, rect.h / 2), (rect.x + 20, rect.y + rect.h / 2))
}
fn mouse(at: (i32, i32), shown: bool) { native::change_pretended(|mouse| (mouse.at, mouse.shown) = (at, shown)); }
/// What Windows sends when the mouse moves over a window.
fn moved(window: Handle, (x, y): (i32, i32)) { unsafe { PostMessageW(window.0 as HWND, WM_MOUSEMOVE, 0, (y << 16 | x) as LPARAM); } }
/// Move the mouse over a window and wait for its handle.
async fn hover(cx: &mut AsyncApp, id: WindowId) {
    let ((x, y), at) = spot(cx, id);
    mouse(at, true);
    until(cx, "the window takes the mouse", |cx| native::window_at(at.0, at.1) == window(cx, id)).await;
    for by in [1, 0] { moved(window(cx, id), (x + by, y)); }
    until(cx, "the handle is there", |_| handle(id) > 0.9).await;
}
async fn gone(cx: &mut AsyncApp, id: WindowId, why: &str) {
    until(cx, &format!("the handle is gone ({why})"), |_| handle(id) < 0.01).await;
    println!("gone: {why}");
}

#[test]
fn a_handle_goes_with_the_mouse() { alone("handles"); }
#[test]
#[ignore = "started by the test above"]
fn handles() {
    fight(async |cx, _| {
        let id = WindowId::Cooldowns;
        let (inside, at) = spot(cx, id);
        hover(cx, id).await;
        mouse(at, false);
        gone(cx, id, "the game hides the mouse").await;

        hover(cx, id).await;
        mouse(at, false);
        wait(cx, 200).await;
        moved(window(cx, id), (inside.0 + 2, inside.1));
        gone(cx, id, "a movement from before it was hidden came late").await;

        hover(cx, id).await;
        cx.update(|cx| cx.global_mut::<Hub>().keep_order += 1);
        let rect = window(cx, id).rect().unwrap();
        let cover = unsafe { CreateWindowExW(WS_EX_TOPMOST | WS_EX_NOACTIVATE, w!("Button"), w!(""), WS_POPUP | WS_VISIBLE, rect.x, rect.y, rect.w, rect.h, std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null()) };
        assert!(!cover.is_null());
        gone(cx, id, "another window came up in between").await;
        unsafe { DestroyWindow(cover); }

        hover(cx, id).await;
        cx.update(|cx| { let hub = cx.global_mut::<Hub>(); hub.mouse_moved = hub.mouse_moved.checked_sub(USED).unwrap(); });
        gone(cx, id, "nobody moves the mouse").await;
    });
}

/// Take a window by its boundary. Only GPUI hears of it: Windows would use the real mouse.
async fn grab(cx: &mut AsyncApp, id: WindowId) {
    let ((x, y), at) = spot(cx, id);
    native::change_pretended(|mouse| (mouse.at, mouse.shown, mouse.down) = (at, true, true));
    cx.update(|cx| with(cx, toolbox_tcc::visibility::toggle_boundaries));
    until(cx, "the boundary is there", |_| handle(id) > 0.9).await;
    cx.update(|cx| {
        let window = cx.global::<Hub>().windows[&id].handle;
        window.update(cx, |_, window, cx| {
            let position = point(px(x as f32 / window.scale_factor()), px(y as f32 / window.scale_factor()));
            window.dispatch_event(MouseDownEvent { button: MouseButton::Left, position, click_count: 1, ..Default::default() }.to_platform_input(), cx);
        }).unwrap();
        with(cx, toolbox_tcc::visibility::toggle_boundaries);
    });
    until(cx, "the window is being moved", |cx| window(cx, id).is_moving()).await;
    wait(cx, 200).await;
}

#[test]
fn a_drag_ends_with_the_button() { alone("drag"); }
#[test]
#[ignore = "started by the test above"]
fn drag() {
    fight(async |cx, _| {
        let id = WindowId::Cooldowns;
        grab(cx, id).await;
        wait(cx, 1500).await;
        if handle(id) < 0.9 { eprintln!("The button is still down."); std::process::exit(1); }
        native::change_pretended(|mouse| (mouse.shown, mouse.down) = (false, false));
        until(cx, "the window is let go", |cx| !window(cx, id).is_moving()).await;
        gone(cx, id, "nobody told Windows that the button is up").await;

        grab(cx, id).await;
        native::change_pretended(|mouse| (mouse.shown, mouse.moves) = (false, None));
        gone(cx, id, "the button is down again, but for the game").await;

        grab(cx, id).await;
        cx.update(|cx| with(cx, toolbox_tcc::visibility::toggle_hide_all));
        until(cx, "the window is hidden", |cx| !window(cx, id).is_visible()).await;
        native::change_pretended(|mouse| (mouse.shown, mouse.down, mouse.moves) = (false, false, None));
        wait(cx, 500).await;
        cx.update(|cx| with(cx, toolbox_tcc::visibility::toggle_hide_all));
        until(cx, "a window that was let go while hidden comes back", |cx| window(cx, id).is_visible()).await;
        gone(cx, id, "it was let go while hidden").await;
    });
}
