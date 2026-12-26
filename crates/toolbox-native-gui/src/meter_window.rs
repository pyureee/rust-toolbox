//! GPUI's pinned start_window_move is a Windows no-op. Hand the actual window
//! to the native move loop, posting rather than synchronously entering it from
//! a GPUI callback (which would re-enter the borrowed application).
use toolbox_tcc_gui::native::Handle;

pub fn start_drag(window: &gpui::Window) -> anyhow::Result<()> {
    #[cfg(windows)]
    {
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        use windows_sys::Win32::{Foundation::POINT, UI::WindowsAndMessaging::GetCursorPos};
        let raw = HasWindowHandle::window_handle(window)
            .map_err(|error| anyhow::anyhow!("Reading meter window handle: {error:?}"))?
            .as_raw();
        let RawWindowHandle::Win32(handle) = raw else {
            anyhow::bail!("Missing Windows meter handle");
        };
        let mut point = POINT { x: 0, y: 0 };
        if unsafe { GetCursorPos(&mut point) } == 0 {
            return Err(std::io::Error::last_os_error().into());
        }
        native_drag::post(handle.hwnd.get() as _, point.x, point.y)
    }
    #[cfg(not(windows))]
    {
        window.start_window_move();
        Ok(())
    }
}
pub struct ShortcutReady(pub bool);
impl gpui::Global for ShortcutReady {}
pub fn foreground_pid() -> u32 {
    #[cfg(windows)]
    unsafe {
        let mut pid = 0;
        windows_sys::Win32::UI::WindowsAndMessaging::GetWindowThreadProcessId(
            windows_sys::Win32::UI::WindowsAndMessaging::GetForegroundWindow(),
            &mut pid,
        );
        pid
    }
    #[cfg(not(windows))]
    {
        0
    }
}
#[cfg(windows)]
#[derive(Clone, Copy, PartialEq, Eq)]
enum WindowMode {
    Overlay { click: bool, capturable: bool },
    Interactive,
}
#[cfg(windows)]
fn applied_cache() -> &'static std::sync::Mutex<std::collections::HashMap<isize, WindowMode>> {
    static CACHE: std::sync::OnceLock<
        std::sync::Mutex<std::collections::HashMap<isize, WindowMode>>,
    > = std::sync::OnceLock::new();
    CACHE.get_or_init(Default::default)
}

pub fn apply(
    window: &gpui::Window,
    preferences: &toolbox_native::shinra::Preferences,
    click_allowed: bool,
) -> anyhow::Result<()> {
    apply_overlay(window, preferences.click_through && click_allowed)?;
    register(window, preferences.topmost);
    Ok(())
}
/// Like `apply`, but keeps `WS_EX_TOOLWINDOW` off and uses a hidden owner window so
/// OBS Window Capture can list and record the meter while Windows still hides it from
/// the taskbar and Alt+Tab.
pub fn apply_capturable(
    window: &gpui::Window,
    preferences: &toolbox_native::shinra::Preferences,
    click_allowed: bool,
) -> anyhow::Result<()> {
    apply_overlay_mode(window, preferences.click_through && click_allowed, true)?;
    register(window, preferences.topmost);
    Ok(())
}
/// The windows that come and go with the game, and whether another window covers them now.
fn overlays() -> &'static std::sync::Mutex<std::collections::HashMap<isize, bool>> {
    static OVERLAYS: std::sync::OnceLock<std::sync::Mutex<std::collections::HashMap<isize, bool>>> = std::sync::OnceLock::new();
    OVERLAYS.get_or_init(Default::default)
}
/// With "Stay on top" off a window of the meter is still over the game, but hidden while
/// another window is in use. A new one doesn't show up over that window first.
pub fn register(window: &gpui::Window, stay_on_top: bool) {
    let Some(Handle(window)) = toolbox_tcc_gui::native::handle(window) else { return };
    overlays().lock().unwrap().entry(window).or_insert_with(|| {
        let mut covered = false;
        // The checks draw windows that are never shown.
        if Handle(window).is_visible() {
            follow(window, &mut covered, stay_on_top, None);
        }
        covered
    });
}
/// The window that is in use.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Front {
    /// None, for a moment while switching.
    Nothing,
    Itself,
    Game,
    /// The meter's settings and the like.
    OwnPopup,
    Other { same_monitor: bool },
}
/// The meter while it has nothing to show.
#[derive(Clone, Copy, Debug)]
struct Idle {
    hovered: bool,
    hidden: bool,
}
/// Whether another window covers an overlay.
fn is_covered(stay_on_top: bool, front: Front, now: bool) -> bool {
    match front {
        _ if stay_on_top => false,
        Front::Itself | Front::Game | Front::OwnPopup => false,
        Front::Other { same_monitor: true } => true,
        // The game can still be seen, or still be covered.
        Front::Nothing | Front::Other { same_monitor: false } => now,
    }
}
/// Whether an overlay should be hidden.
fn is_hidden(covered: bool, front: Front, idle: Option<Idle>) -> bool {
    match (idle, front) {
        _ if covered => true,
        (None, _) | (_, Front::Itself) => false,
        (Some(idle), Front::Nothing) => idle.hidden,
        // The mouse can't be on a window that is hidden.
        (Some(idle), _) => idle.hidden || !idle.hovered,
    }
}
fn follow(window: isize, covered: &mut bool, stay_on_top: bool, idle_hovered: Option<bool>) {
    use windows_sys::Win32::{Graphics::Gdi::*, System::Threading::GetCurrentProcessId, UI::WindowsAndMessaging::*};
    let front = unsafe {
        let front = GetForegroundWindow();
        let mut pid = 0;
        GetWindowThreadProcessId(front, &mut pid);
        let mut class = [0u16; 64];
        let length = GetClassNameW(front, class.as_mut_ptr(), class.len() as i32).max(0) as usize;
        let monitor = |window| MonitorFromWindow(window, MONITOR_DEFAULTTONEAREST);
        match () {
            _ if front.is_null() => Front::Nothing,
            _ if front as isize == window => Front::Itself,
            _ if String::from_utf16_lossy(&class[..length]) == "LaunchUnrealUWindowsClient" => Front::Game,
            _ if pid == GetCurrentProcessId() && GetWindowLongPtrW(front, GWL_EXSTYLE) & WS_EX_TOPMOST as isize != 0 => Front::OwnPopup,
            _ => Front::Other { same_monitor: monitor(front) == monitor(window as _) },
        }
    };
    let hidden = !Handle(window).is_visible();
    *covered = is_covered(stay_on_top, front, *covered);
    let wanted = is_hidden(*covered, front, idle_hovered.map(|hovered| Idle { hovered, hidden }));
    if wanted != hidden {
        Handle(window).show(!wanted, false);
    }
}
/// Hides the meter's windows while another window on their monitor is in use, unless they stay on top.
/// `idle` is the meter if it has nothing to show, and whether the mouse is on it: it hides either way.
pub fn follow_game(stay_on_top: bool, idle: Option<(&gpui::Window, bool)>) {
    use windows_sys::Win32::{System::Threading::GetCurrentProcessId, UI::WindowsAndMessaging::GetWindowThreadProcessId};
    let idle = idle.and_then(|(window, hovered)| Some((toolbox_tcc_gui::native::handle(window)?.0, hovered)));
    overlays().lock().unwrap().retain(|&window, covered| {
        let mut owner = 0;
        unsafe { GetWindowThreadProcessId(window as _, &mut owner) };
        if owner != unsafe { GetCurrentProcessId() } {
            return false;
        }
        follow(window, covered, stay_on_top, idle.filter(|idle| idle.0 == window).map(|idle| idle.1));
        true
    });
}
/// Shows an overlay that may be hidden, and makes it the window in use.
pub fn bring_up(window: &gpui::Window) {
    if let Some(handle) = toolbox_tcc_gui::native::handle(window) {
        handle.show(true, false);
    }
    window.activate_window();
}
#[cfg(test)]
mod follow_tests {
    use super::*;
    const NEAR: Front = Front::Other { same_monitor: true };
    const FAR: Front = Front::Other { same_monitor: false };

    #[test]
    fn overlays_hide_only_behind_another_window_on_their_monitor() {
        for (stay_on_top, front, now, hidden) in [
            (true, NEAR, true, false),
            (true, Front::Nothing, true, false),
            (false, Front::Game, true, false),
            (false, NEAR, false, true),
            // The settings, or the breakdown for the other windows. An alert is never in front.
            (false, Front::OwnPopup, true, false),
            // One of them is in use itself.
            (false, Front::Itself, false, false),
            (false, Front::Itself, true, false),
            // Another monitor changes nothing, and neither does the moment between two windows.
            (false, FAR, false, false),
            (false, FAR, true, true),
            (false, Front::Nothing, false, false),
            (false, Front::Nothing, true, true),
        ] {
            let covered = is_covered(stay_on_top, front, now);
            assert_eq!(is_hidden(covered, front, None), hidden, "{stay_on_top} {front:?} {now}");
        }
    }
    #[test]
    fn the_meter_hides_with_nothing_to_show_whatever_is_in_front() {
        for stay_on_top in [true, false] {
            for (front, hovered, now, hidden) in [
                (Front::Game, false, false, true),
                (Front::OwnPopup, false, false, true),
                (NEAR, false, false, true),
                (FAR, false, false, true),
                (Front::Nothing, false, false, false),
                (Front::Nothing, false, true, true),
                // The mouse keeps it there, but doesn't bring it back.
                (Front::Game, true, false, false),
                (Front::Game, true, true, true),
                (FAR, true, false, false),
                // The Toolbox's button makes it the window in use.
                (Front::Itself, false, true, false),
                (Front::Itself, false, false, false),
            ] {
                let covered = is_covered(stay_on_top, front, false);
                let idle = Some(Idle { hovered, hidden: now });
                assert_eq!(is_hidden(covered, front, idle), hidden, "{stay_on_top} {front:?} {hovered} {now}");
            }
        }
    }
    #[test]
    fn the_meter_comes_back_when_a_fight_starts_unless_it_is_covered() {
        let idle = Some(Idle { hovered: false, hidden: true });
        for (stay_on_top, before, front, hidden) in [
            (true, Front::Game, Front::Game, false),
            (true, NEAR, NEAR, false),
            (false, Front::Game, Front::Game, false),
            (false, Front::Game, FAR, false),
            (false, Front::Game, NEAR, true),
            (false, NEAR, FAR, true),
        ] {
            let covered = is_covered(stay_on_top, before, false);
            assert!(is_hidden(covered, before, idle));
            let covered = is_covered(stay_on_top, front, covered);
            assert_eq!(is_hidden(covered, front, None), hidden, "{stay_on_top} {before:?} {front:?}");
        }
    }
}
/// Keeps an overlay over the game, and lets clicks fall through it if `click` is set.
pub fn apply_overlay(window: &gpui::Window, click: bool) -> anyhow::Result<()> {
    apply_overlay_mode(window, click, false)
}
#[cfg(windows)]
fn hidden_owner() -> anyhow::Result<windows_sys::Win32::Foundation::HWND> {
    use std::cell::Cell;
    use windows_sys::Win32::UI::WindowsAndMessaging::*;
    thread_local! {
        static OWNER: Cell<isize> = const { Cell::new(0) };
    }
    OWNER.with(|slot| {
        let existing = slot.get() as windows_sys::Win32::Foundation::HWND;
        if !existing.is_null() && unsafe { IsWindow(existing) } != 0 {
            return Ok(existing);
        }
        let class: Vec<u16> = "STATIC".encode_utf16().chain(Some(0)).collect();
        let owner = unsafe {
            CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                class.as_ptr(),
                std::ptr::null(),
                WS_POPUP,
                0,
                0,
                0,
                0,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null(),
            )
        };
        if owner.is_null() {
            return Err(std::io::Error::last_os_error().into());
        }
        slot.set(owner as isize);
        Ok(owner)
    })
}
#[cfg(windows)]
unsafe fn apply_overlay_hwnd(
    hwnd: windows_sys::Win32::Foundation::HWND,
    click: bool,
    capturable: bool,
) -> anyhow::Result<()> {
    use windows_sys::Win32::{
        System::Threading::GetCurrentProcessId, UI::WindowsAndMessaging::*,
    };
    let mut pid = 0;
    GetWindowThreadProcessId(hwnd, &mut pid);
    anyhow::ensure!(
        pid == GetCurrentProcessId(),
        "Meter window ownership changed"
    );
    let old = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
    let old_owner = GetWindow(hwnd, GW_OWNER);
    let target_owner = if capturable {
        Some(hidden_owner()?)
    } else {
        None
    };
    let mut style = old | WS_EX_NOACTIVATE as isize;
    if click {
        style |= (WS_EX_LAYERED | WS_EX_TRANSPARENT) as isize;
    } else {
        style &= !((WS_EX_LAYERED | WS_EX_TRANSPARENT) as isize);
    }
    if capturable {
        style &= !((WS_EX_TOOLWINDOW | WS_EX_APPWINDOW) as isize);
    } else {
        style = (style | WS_EX_TOOLWINDOW as isize) & !(WS_EX_APPWINDOW as isize);
    }
    let owner_changed = target_owner.is_some_and(|owner| old_owner != owner);
    let shell_changed = owner_changed
        || ((old ^ style) & ((WS_EX_TOOLWINDOW | WS_EX_APPWINDOW) as isize)) != 0;
    let was_visible = shell_changed && IsWindowVisible(hwnd) != 0;
    if was_visible {
        ShowWindow(hwnd, SW_HIDE);
    }
    if let Some(owner) = target_owner.filter(|_| owner_changed) {
        SetWindowLongPtrW(hwnd, GWLP_HWNDPARENT, owner as isize);
    }
    if style != old {
        SetWindowLongPtrW(hwnd, GWL_EXSTYLE, style);
        if click && SetLayeredWindowAttributes(hwnd, 0, 255, LWA_ALPHA) == 0 {
            SetWindowLongPtrW(hwnd, GWL_EXSTYLE, old);
            if owner_changed {
                SetWindowLongPtrW(hwnd, GWLP_HWNDPARENT, old_owner as isize);
            }
            if was_visible {
                ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            }
            return Err(std::io::Error::last_os_error().into());
        }
    }
    suppress_dwm_frame(hwnd);
    if old & WS_EX_TOPMOST as isize == 0 || shell_changed {
        SetWindowPos(
            hwnd,
            HWND_TOPMOST,
            0,
            0,
            0,
            0,
            SWP_NOMOVE
                | SWP_NOSIZE
                | SWP_NOACTIVATE
                | if shell_changed { SWP_FRAMECHANGED } else { 0 },
        );
    }
    if was_visible {
        ShowWindow(hwnd, SW_SHOWNOACTIVATE);
    }
    Ok(())
}
fn apply_overlay_mode(window: &gpui::Window, click: bool, capturable: bool) -> anyhow::Result<()> {
    #[cfg(windows)]
    unsafe {
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        let RawWindowHandle::Win32(handle) = HasWindowHandle::window_handle(window)
            .map_err(|error| anyhow::anyhow!("{error:?}"))?
            .as_raw()
        else {
            anyhow::bail!("Missing Windows handle")
        };
        let hwnd = handle.hwnd.get() as _;
        let hwnd_key = handle.hwnd.get();
        let desired_state = WindowMode::Overlay { click, capturable };
        if applied_cache().lock().unwrap().get(&hwnd_key) == Some(&desired_state) {
            return Ok(());
        }
        apply_overlay_hwnd(hwnd, click, capturable)?;
        let mut cache = applied_cache().lock().unwrap();
        if cache.len() > 32 {
            cache.clear();
        }
        cache.insert(hwnd_key, desired_state);
    }
    #[cfg(not(windows))]
    let _ = (window, click, capturable);
    Ok(())
}
pub fn apply_interactive(window: &gpui::Window) -> anyhow::Result<()> {
    #[cfg(windows)]
    unsafe {
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        use windows_sys::Win32::{
            System::Threading::GetCurrentProcessId, UI::WindowsAndMessaging::*,
        };
        let RawWindowHandle::Win32(handle) = HasWindowHandle::window_handle(window)
            .map_err(|error| anyhow::anyhow!("{error:?}"))?
            .as_raw()
        else {
            anyhow::bail!("Missing Windows handle")
        };
        let hwnd = handle.hwnd.get() as _;
        let hwnd_key = handle.hwnd.get();
        let desired_state = WindowMode::Interactive;
        if applied_cache().lock().unwrap().get(&hwnd_key) == Some(&desired_state) {
            return Ok(());
        }
        let mut pid = 0;
        GetWindowThreadProcessId(hwnd, &mut pid);
        anyhow::ensure!(
            pid == GetCurrentProcessId(),
            "Meter window ownership changed"
        );
        let old = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
        let style = old & !((WS_EX_NOACTIVATE | WS_EX_TRANSPARENT) as isize);
        if style != old {
            SetWindowLongPtrW(hwnd, GWL_EXSTYLE, style);
        }
        suppress_dwm_frame(hwnd);
        if old & WS_EX_TOPMOST as isize == 0 {
            SetWindowPos(
                hwnd,
                HWND_TOPMOST,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            );
        }
        let mut cache = applied_cache().lock().unwrap();
        if cache.len() > 32 {
            cache.clear();
        }
        cache.insert(hwnd_key, desired_state);
    }
    #[cfg(not(windows))]
    let _ = window;
    Ok(())
}
#[cfg(windows)]
#[link(name = "dwmapi")]
extern "system" {
    fn DwmSetWindowAttribute(
        hwnd: windows_sys::Win32::Foundation::HWND,
        dwattribute: u32,
        pvattribute: *const core::ffi::c_void,
        cbattribute: u32,
    ) -> i32;
}
#[cfg(windows)]
const DWMWA_NCRENDERING_POLICY: u32 = 2;
#[cfg(windows)]
const DWMNCRP_DISABLED: u32 = 1;
#[cfg(windows)]
const DWMWA_BORDER_COLOR: u32 = 34;
#[cfg(windows)]
const DWMWA_COLOR_NONE: u32 = 0xFFFF_FFFE;
/// The meter windows paint their own themed, rounded frames. GPUI's hidden
/// titlebar extends the client area over the frame's top edge, and Windows 11
/// still draws that 1 px edge over the first client row: a dark line with
/// light, square bits at both top corners of the meter card. Turning off DWM's
/// non-client drawing removes it. An on-screen probe showed that only that top
/// row changes; window size, client area and every other pixel stay the same.
#[cfg(windows)]
unsafe fn suppress_dwm_frame(hwnd: windows_sys::Win32::Foundation::HWND) {
    let _ = DwmSetWindowAttribute(
        hwnd,
        DWMWA_NCRENDERING_POLICY,
        (&DWMNCRP_DISABLED as *const u32).cast(),
        std::mem::size_of::<u32>() as u32,
    );
    let _ = DwmSetWindowAttribute(
        hwnd,
        DWMWA_BORDER_COLOR,
        (&DWMWA_COLOR_NONE as *const u32).cast(),
        std::mem::size_of::<u32>() as u32,
    );
}
/// The monitor a window with this saved place belongs to. A new window has to name it:
/// Windows would otherwise open the window on the main monitor and drop the saved place.
pub fn display_for(bounds: gpui::Bounds<gpui::Pixels>, cx: &gpui::App) -> Option<gpui::DisplayId> {
    let displays = cx.displays();
    [bounds.center(), bounds.origin]
        .iter()
        .find_map(|point| displays.iter().find(|display| display.bounds().contains(point)))
        .map(|display| display.id())
}
pub fn is_point_on_monitor(x: i32, y: i32) -> bool {
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::{
            Foundation::POINT,
            Graphics::Gdi::{MonitorFromPoint, MONITOR_DEFAULTTONULL},
        };
        !MonitorFromPoint(POINT { x, y }, MONITOR_DEFAULTTONULL).is_null()
    }
    #[cfg(not(windows))]
    {
        let _ = (x, y);
        false
    }
}
pub fn is_cursor_inside(window: &gpui::Window) -> bool {
    #[cfg(windows)]
    unsafe {
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        use windows_sys::Win32::{
            Foundation::{POINT, RECT},
            UI::WindowsAndMessaging::{GetCursorPos, GetWindowRect},
        };
        let Ok(raw) = HasWindowHandle::window_handle(window) else {
            return false;
        };
        let RawWindowHandle::Win32(handle) = raw.as_raw() else {
            return false;
        };
        let hwnd = handle.hwnd.get() as _;
        let mut rect = RECT {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        };
        let mut cursor = POINT { x: 0, y: 0 };
        if GetWindowRect(hwnd, &mut rect) == 0 || GetCursorPos(&mut cursor) == 0 {
            return false;
        }
        cursor.x >= rect.left
            && cursor.x < rect.right
            && cursor.y >= rect.top
            && cursor.y < rect.bottom
    }
    #[cfg(not(windows))]
    {
        let _ = window;
        false
    }
}
pub fn paste(pid: u32, text: &str, delay: u64) -> anyhow::Result<()> {
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::UI::WindowsAndMessaging::*;
        let hwnd = GetForegroundWindow();
        let mut foreground = 0;
        GetWindowThreadProcessId(hwnd, &mut foreground);
        anyhow::ensure!(pid != 0 && foreground == pid, "Focus TERA before pasting");
        for code in text.encode_utf16() {
            if code == 92 {
                std::thread::sleep(std::time::Duration::from_millis(delay));
                for _ in 0..2 {
                    anyhow::ensure!(
                        PostMessageW(hwnd, WM_KEYDOWN, 13, 0) != 0,
                        "Sending chat newline failed"
                    );
                    PostMessageW(hwnd, WM_KEYUP, 13, 0);
                    std::thread::sleep(std::time::Duration::from_millis(50));
                }
                std::thread::sleep(std::time::Duration::from_millis(delay));
            } else {
                anyhow::ensure!(
                    PostMessageW(hwnd, WM_CHAR, code as usize, 0) != 0,
                    "Sending chat text failed"
                );
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
        }
    }
    Ok(())
}

#[cfg(windows)]
mod native_drag {
    use windows_sys::Win32::{
        Foundation::HWND,
        System::Threading::{GetCurrentProcessId, GetCurrentThreadId},
        UI::{
            Input::KeyboardAndMouse::{GetCapture, ReleaseCapture},
            WindowsAndMessaging::*,
        },
    };

    pub(super) fn post(hwnd: HWND, x: i32, y: i32) -> anyhow::Result<()> {
        let mut process = 0;
        let thread = unsafe { GetWindowThreadProcessId(hwnd, &mut process) };
        anyhow::ensure!(
            !hwnd.is_null()
                && thread != 0
                && process == unsafe { GetCurrentProcessId() }
                && thread == unsafe { GetCurrentThreadId() },
            "Meter drag target is not owned by this UI thread"
        );
        // GPUI captures the mouse for a client-area press. Release only this
        // exact window's capture; never disturb another window or the game.
        if unsafe { GetCapture() } == hwnd && unsafe { ReleaseCapture() } == 0 {
            return Err(std::io::Error::last_os_error().into());
        }
        let position =
            ((x as i16 as u16 as u32) | ((y as i16 as u16 as u32) << 16)) as i32 as isize;
        // Do not replay WM_NCLBUTTONDOWN through the meter's GPUI mouse handler.
        if unsafe {
            PostMessageW(
                hwnd,
                WM_SYSCOMMAND,
                (SC_MOVE | HTCAPTION as u32) as usize,
                position,
            )
        } == 0
        {
            return Err(std::io::Error::last_os_error().into());
        }
        Ok(())
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        #[test]
        fn native_move_is_queued_for_the_owned_window_with_signed_screen_coordinates() {
            // Hidden, non-activating test window. Do not move the cursor or
            // dispatch the message into a real system move loop during play.
            let class: Vec<u16> = "STATIC".encode_utf16().chain(Some(0)).collect();
            let hwnd = unsafe {
                CreateWindowExW(
                    WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                    class.as_ptr(),
                    std::ptr::null(),
                    WS_POPUP,
                    -32000,
                    -32000,
                    32,
                    32,
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    std::ptr::null(),
                )
            };
            assert!(!hwnd.is_null(), "{}", std::io::Error::last_os_error());
            struct Guard(HWND);
            impl Drop for Guard {
                fn drop(&mut self) {
                    unsafe {
                        DestroyWindow(self.0);
                    }
                }
            }
            let _guard = Guard(hwnd);
            post(hwnd, -1900, -240).unwrap();
            let mut message: MSG = unsafe { std::mem::zeroed() };
            assert_ne!(
                unsafe {
                    PeekMessageW(&mut message, hwnd, WM_SYSCOMMAND, WM_SYSCOMMAND, PM_REMOVE)
                },
                0
            );
            assert_eq!(message.hwnd, hwnd);
            assert_eq!(message.message, WM_SYSCOMMAND);
            assert_eq!(message.wParam, (SC_MOVE | HTCAPTION as u32) as usize);
            assert_eq!(message.lParam as i16, -1900);
            assert_eq!((message.lParam >> 16) as i16, -240);
        }
        #[test]
        fn a_missing_target_cannot_start_a_move_loop() {
            assert!(post(std::ptr::null_mut(), 0, 0).is_err());
        }
    }
}

#[cfg(all(test, windows))]
mod frame_tests {
    use windows_sys::Win32::{Foundation::HWND, UI::WindowsAndMessaging::*};
    #[link(name = "dwmapi")]
    extern "system" {
        fn DwmGetWindowAttribute(
            hwnd: HWND,
            dwattribute: u32,
            pvattribute: *mut core::ffi::c_void,
            cbattribute: u32,
        ) -> i32;
    }
    const DWMWA_NCRENDERING_ENABLED: u32 = 1;
    fn windows_draws_frame(hwnd: HWND) -> bool {
        let mut enabled: i32 = -1;
        let result = unsafe {
            DwmGetWindowAttribute(
                hwnd,
                DWMWA_NCRENDERING_ENABLED,
                (&mut enabled as *mut i32).cast(),
                std::mem::size_of::<i32>() as u32,
            )
        };
        assert_eq!(result, 0, "Reading the DWM frame state failed: {result:#x}");
        enabled != 0
    }
    #[test]
    fn meter_windows_get_no_windows_frame_edge_over_the_card() {
        // Hidden, off-screen, non-activating window with a caption, like the
        // meter's GPUI windows (their titlebar is hidden, the caption is not).
        let class: Vec<u16> = "STATIC".encode_utf16().chain(Some(0)).collect();
        let hwnd = unsafe {
            CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                class.as_ptr(),
                std::ptr::null(),
                WS_CAPTION,
                -32000,
                -32000,
                64,
                64,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null(),
            )
        };
        assert!(!hwnd.is_null(), "{}", std::io::Error::last_os_error());
        struct Guard(HWND);
        impl Drop for Guard {
            fn drop(&mut self) {
                unsafe {
                    DestroyWindow(self.0);
                }
            }
        }
        let _guard = Guard(hwnd);
        assert!(
            windows_draws_frame(hwnd),
            "Windows draws a frame for a captioned window by default"
        );
        unsafe { super::suppress_dwm_frame(hwnd) };
        assert!(
            !windows_draws_frame(hwnd),
            "The Windows frame edge would cover the meter card's top row"
        );
    }
    #[test]
    fn capturable_overlay_uses_hidden_owner_without_toolwindow_while_other_overlays_stay_toolwindows()
    {
        let class: Vec<u16> = "STATIC".encode_utf16().chain(Some(0)).collect();
        let make = || unsafe {
            let hwnd = CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
                class.as_ptr(),
                std::ptr::null(),
                WS_POPUP,
                -32000,
                -32000,
                64,
                64,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null(),
            );
            assert!(!hwnd.is_null(), "{}", std::io::Error::last_os_error());
            hwnd
        };
        struct Guard(HWND);
        impl Drop for Guard {
            fn drop(&mut self) {
                unsafe {
                    DestroyWindow(self.0);
                }
            }
        }
        let meter = Guard(make());
        let boss = Guard(make());

        unsafe { super::apply_overlay_hwnd(meter.0, false, true) }.unwrap();
        let style = unsafe { GetWindowLongPtrW(meter.0, GWL_EXSTYLE) };
        assert_eq!(style & WS_EX_TOOLWINDOW as isize, 0);
        assert_eq!(style & WS_EX_APPWINDOW as isize, 0);
        assert_ne!(style & WS_EX_NOACTIVATE as isize, 0);
        assert_ne!(style & WS_EX_TOPMOST as isize, 0);
        assert_eq!(style & WS_EX_TRANSPARENT as isize, 0);
        let owner = unsafe { GetWindow(meter.0, GW_OWNER) };
        assert!(!owner.is_null());
        assert_eq!(unsafe { IsWindowVisible(owner) }, 0);
        assert_ne!(
            unsafe { GetWindowLongPtrW(owner, GWL_EXSTYLE) } & WS_EX_TOOLWINDOW as isize,
            0
        );

        // Toggling click-through preserves hidden ownership and keeps WS_EX_TOOLWINDOW off.
        unsafe { super::apply_overlay_hwnd(meter.0, true, true) }.unwrap();
        let click_style = unsafe { GetWindowLongPtrW(meter.0, GWL_EXSTYLE) };
        assert_eq!(click_style & WS_EX_TOOLWINDOW as isize, 0);
        assert_ne!(click_style & WS_EX_TRANSPARENT as isize, 0);
        assert_ne!(click_style & WS_EX_LAYERED as isize, 0);
        assert_eq!(unsafe { GetWindow(meter.0, GW_OWNER) }, owner);

        // Non-capturable overlays (e.g. Boss HP) remain WS_EX_TOOLWINDOW with no hidden owner.
        unsafe { super::apply_overlay_hwnd(boss.0, false, false) }.unwrap();
        let boss_style = unsafe { GetWindowLongPtrW(boss.0, GWL_EXSTYLE) };
        assert_ne!(boss_style & WS_EX_TOOLWINDOW as isize, 0);
        assert_eq!(boss_style & WS_EX_APPWINDOW as isize, 0);
        assert!(unsafe { GetWindow(boss.0, GW_OWNER) }.is_null());
    }
}
