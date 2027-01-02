//! Opens every window for real, next to a pretend game, and checks that it shows up where it belongs.
//! It works on a screen other than the main one and never takes the keyboard or the mouse.
use crate::{assets, hub, native::{self, Handle, Rect}, windows};
use gpui::*;
use std::{path::{Path, PathBuf}, time::Duration};
use toolbox_core::codec::FieldValue as V;
use toolbox_tcc::{floating, testing, visibility, Event, Shared, WindowId};
use windows_sys::Win32::{Foundation::*, Graphics::Gdi::*, System::LibraryLoader::GetModuleHandleW, UI::WindowsAndMessaging::*};

#[link(name = "user32")]
extern "system" { fn PrintWindow(window: HWND, target: HDC, flags: u32) -> i32; }

/// A small window that looks like the game's to TCC.
fn pretend_game(at: (i32, i32)) {
    let wide = |text: &str| text.encode_utf16().chain([0]).collect::<Vec<_>>();
    let class = wide("LaunchUnrealUWindowsClient");
    unsafe {
        let program = GetModuleHandleW(std::ptr::null());
        let mut kind: WNDCLASSW = std::mem::zeroed();
        (kind.lpfnWndProc, kind.hInstance, kind.lpszClassName) = (Some(DefWindowProcW as unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT), program, class.as_ptr());
        RegisterClassW(&kind);
        CreateWindowExW(WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW, class.as_ptr(), wide("Pretend game").as_ptr(), WS_POPUP | WS_VISIBLE, at.0, at.1, 40, 40,
            std::ptr::null_mut(), std::ptr::null_mut(), program, std::ptr::null());
    }
}
/// What the window really has on the screen: the share of pixels that are not empty. Kept as a picture too.
fn drawn(window: Handle, file: &Path) -> f64 {
    let Some(rect) = window.rect() else { return 0. };
    let (w, h) = (rect.w.max(1), rect.h.max(1));
    let mut pixels = vec![0u8; (w * h * 4) as usize];
    unsafe {
        let screen = GetDC(std::ptr::null_mut());
        let (memory, bitmap) = (CreateCompatibleDC(screen), CreateCompatibleBitmap(screen, w, h));
        let old = SelectObject(memory, bitmap);
        PrintWindow(window.0 as HWND, memory, 3);
        SelectObject(memory, old);
        let mut info: BITMAPINFO = std::mem::zeroed();
        info.bmiHeader = BITMAPINFOHEADER { biSize: 40, biWidth: w, biHeight: h, biPlanes: 1, biBitCount: 32, ..std::mem::zeroed() };
        GetDIBits(memory, bitmap, 0, h as u32, pixels.as_mut_ptr().cast(), &mut info, DIB_RGB_COLORS);
        DeleteObject(bitmap);
        DeleteDC(memory);
        ReleaseDC(std::ptr::null_mut(), screen);
    }
    let mut bytes = b"BM".to_vec();
    for number in [54 + pixels.len() as u32, 0, 54, 40, w as u32, h as u32, 1 | 32 << 16, 0, pixels.len() as u32, 0, 0, 0, 0] { bytes.extend(number.to_le_bytes()); }
    bytes.extend(&pixels);
    let _ = std::fs::write(file, bytes);
    pixels.chunks(4).filter(|pixel| pixel[..3].iter().any(|part| *part > 8)).count() as f64 / (w * h) as f64
}
const DIALOGS: [WindowId; 21] = { use WindowId as W; [W::Dashboard, W::Settings, W::Lfg, W::SkillConfig, W::SelfAbnormalConfig, W::GroupAbnormalConfig, W::SystemMessagesConfig,
    W::LfgFilterConfig, W::LootFilterConfig, W::DungeonEdit, W::NewDungeon, W::LaurelSelection, W::MergedInventory, W::PlayerMenu, W::MessageBox, W::Welcome,
    W::Splash, W::Fubh, W::FriendMessage, W::Moongourd, W::ChatSettings(0)] };

pub fn check(folder: PathBuf, icons: Option<PathBuf>, at: (i32, i32)) {
    std::fs::create_dir_all(&folder).unwrap();
    assets::set_icon_folder(icons);
    native::pretend(native::Mouse { at, shown: true, ..Default::default() });
    gpui_platform::application().with_assets(assets::TccAssets).run(move |cx| {
        pretend_game(at);
        // As in the toolbox, whose own window is always there: closing TCC's windows does not end the app.
        cx.open_window(WindowOptions { show: false, focus: false, ..Default::default() }, |_, cx| cx.new(|_| EmptyView)).unwrap();
        let screen = native::screen_at(at.0, at.1);
        let link = hub::Link::new(Shared::new(testing::tcc()), |_| {});
        hub::start(link.clone(), cx);
        cx.spawn(async move |cx| {
            let bad = std::cell::Cell::new(0);
            let wait = async |ms: u64| cx.background_executor().timer(Duration::from_millis(ms)).await;
            // Windows fade and load pictures: each gets some time to become what it should be.
            let look = |id: WindowId, wanted: bool, when: &str, started: std::time::Instant, last: bool| cx.update(|cx| {
                let entry = cx.global::<hub::Hub>().windows.get(&id).map(|entry| entry.native);
                let (shown, rect) = entry.map_or((false, Rect::default()), |window| (window.is_visible(), window.rect().unwrap_or_default()));
                let inside = rect.x >= screen.x && rect.y >= screen.y && rect.x + rect.w <= screen.x + screen.w && rect.y + rect.h <= screen.y + screen.h;
                let part = if shown { drawn(entry.unwrap(), &folder.join(format!("{id:?}-{when}.bmp").replace(['(', ')'], ""))) } else { 0. };
                let fine = shown == wanted && (!wanted || part > 0.001 && (inside || id == WindowId::FloatingButton));
                if !fine && !last { return false; }
                if !fine { bad.set(bad.get() + 1); }
                println!("{} {when:<14} {:<24} shown={shown:<5} at {},{} {}x{} drawn={:.1}% after {} ms", if fine { "ok " } else { "BAD" }, format!("{id:?}"),
                    rect.x - screen.x, rect.y - screen.y, rect.w, rect.h, part * 100., started.elapsed().as_millis());
                true
            });
            let report = async |id: WindowId, wanted: bool, when: &str| {
                let started = std::time::Instant::now();
                while !look(id, wanted, when, started, started.elapsed() > Duration::from_millis(2500)) { wait(40).await; }
            };
            let change = |change: &mut dyn FnMut(&mut toolbox_tcc::Tcc)| cx.update(|cx| hub::with(cx, |t| change(t)));
            let log_in = |class: u32| change(&mut |t| {
                let now = hub::clock();
                for packet in [testing::packet("S_LOGIN", now, [("playerId", V::UInt32(1)), ("serverId", V::UInt32(500)), ("name", V::String("Tester".into())),
                        ("templateId", V::UInt32(class)), ("gameId", V::UInt64(7)), ("level", V::Int32(70)), ("alive", V::Bool(true))]),
                    testing::packet("S_SPAWN_ME", now, [("alive", V::Bool(true))])] { t.packet(&packet); }
                t.game.loading_screen = false;
                t.touch_all();
            });
            let widgets: Vec<_> = WindowId::WIDGETS.iter().copied().chain([WindowId::Chat(0)]).collect();
            change(&mut |t| {
                t.visibility.force_focused = true;
                for id in &widgets { t.edit_window(*id, |w, _| (w.enabled, w.visible) = (true, true)); }
            });
            link.set_game(native::own_pid());
            wait(1200).await;
            for id in [WindowId::Character, WindowId::Buffs, WindowId::FloatingButton] { report(id, false, "lobby").await; }
            log_in(10101);
            wait(800).await;
            for id in [WindowId::Character, WindowId::FloatingButton] { report(id, true, "login").await; }
            // Everything at once, as in a busy fight.
            change(&mut |t| { for id in &widgets { windows::scene(*id, t, "default"); } (t.game.logged, t.game.loading_screen, t.visibility.force_undim) = (true, false, true); t.touch_all(); });
            wait(700).await;
            for id in &widgets { if *id != WindowId::CivilUnrest || in_civil_unrest(cx) { report(*id, true, "world").await; } }
            // Out and in again, with places changed in between.
            change(&mut |t| { t.packet(&testing::packet("S_RETURN_TO_LOBBY", hub::clock(), [])); t.edit_window(WindowId::Buffs, |w, class| { let place = &mut w.place_mut(class).position; (place.x, place.y) = (0.3, 0.3); }); });
            wait(500).await;
            for id in [WindowId::Character, WindowId::Buffs, WindowId::FloatingButton] { report(id, false, "lobby again").await; }
            log_in(10105);
            wait(500).await;
            change(&mut |t| { for id in &widgets { windows::scene(*id, t, "default"); } (t.game.logged, t.game.loading_screen) = (true, false); t.touch_all(); });
            wait(700).await;
            // Without loot its window closed itself in the lobby.
            for id in &widgets { if *id != WindowId::CivilUnrest || in_civil_unrest(cx) { report(*id, *id != WindowId::LootDistribution, "second login").await; } }
            // Fading in and out many times: nothing may stay behind.
            for round in 0..8 {
                change(&mut |t| visibility::set_force_focused(t, false));
                wait(150 + round * 30).await;
                for id in [WindowId::Character, WindowId::Buffs, WindowId::Class, WindowId::Chat(0)] { report(id, false, "game behind").await; }
                change(&mut |t| visibility::set_force_focused(t, true));
                wait(150).await;
                for id in [WindowId::Character, WindowId::Buffs, WindowId::Class, WindowId::Chat(0)] { report(id, true, "game in front").await; }
            }
            // The ways to the dashboard.
            change(&mut |t| floating::open_dashboard(t));
            wait(500).await;
            report(WindowId::Dashboard, true, "button").await;
            for wanted in [false, true, false] {
                change(&mut |t| { let key = t.settings.dashboard_hotkey; t.event(Event::HotKey(key)); });
                wait(500).await;
                report(WindowId::Dashboard, wanted, if wanted { "shortcut" } else { "shortcut off" }).await;
            }
            // Every other window, twice: the second time it already exists.
            for id in DIALOGS {
                for when in ["first", "second"] {
                    change(&mut |t| windows::scene(id, t, "default"));
                    cx.update(|cx| hub::show(id, cx));
                    wait(350).await;
                    report(id, true, when).await;
                    cx.update(|cx| hub::hide(id, cx));
                    // The start picture closes itself a moment after it came; let that pass.
                    wait(if id == WindowId::Splash { 800 } else { 220 }).await;
                    report(id, false, "closed").await;
                }
            }
            // The toolbox is stopped while everything is open: all of it goes, also with the game still there.
            log_in(10101);
            // The chat's settings took the focus for themselves and gave it back.
            change(&mut |t| visibility::set_force_focused(t, true));
            cx.update(|cx| { hub::show(WindowId::Dashboard, cx); hub::show(WindowId::Settings, cx); });
            wait(350).await;
            for id in [WindowId::Dashboard, WindowId::Settings, WindowId::Character] { report(id, true, "before stop").await; }
            cx.update(|cx| hub::rest(cx, true));
            change(&mut |t| t.touch_all());
            wait(600).await;
            for id in widgets.iter().copied().chain(DIALOGS) { report(id, false, "stopped").await; }
            // The settings still open from My Mods.
            cx.update(|cx| hub::show(WindowId::Settings, cx));
            report(WindowId::Settings, true, "stopped, own").await;
            report(WindowId::Character, false, "stopped").await;
            cx.update(|cx| hub::rest(cx, false));
            change(&mut |t| visibility::set_force_focused(t, true));
            for id in [WindowId::Character, WindowId::Chat(0), WindowId::FloatingButton] { report(id, true, "started again").await; }
            println!("{} problems", bad.get());
            std::process::exit(i32::from(bad.get() > 0));
        }).detach();
    });
}
fn in_civil_unrest(cx: &AsyncApp) -> bool { cx.update(|cx| hub::lock(&hub::shared(cx)).game.civil_unrest_zone()) }
