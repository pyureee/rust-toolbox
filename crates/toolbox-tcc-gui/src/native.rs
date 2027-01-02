//! The few things GPUI has no call for: window styles, exact places, the mouse and the game's window.
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use windows_sys::Win32::{
    Foundation::{HWND, LPARAM, POINT, RECT}, Graphics::{Dwm::*, Gdi::*},
    System::Threading::{GetCurrentProcessId, GetCurrentThreadId},
    UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
};

/// A window of this program, by its Windows number.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Handle(pub isize);
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Rect { pub x: i32, pub y: i32, pub w: i32, pub h: i32 }
impl Rect {
    pub fn contains(self, x: i32, y: i32) -> bool { x >= self.x && y >= self.y && x < self.x + self.w && y < self.y + self.h }
    fn from(rect: RECT) -> Self { Self { x: rect.left, y: rect.top, w: rect.right - rect.left, h: rect.bottom - rect.top } }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Style {
    pub topmost: bool,
    /// Never takes the keyboard away from the game.
    pub no_focus: bool,
    /// The mouse goes to whatever is behind.
    pub click_through: bool,
}

pub fn handle(window: &gpui::Window) -> Option<Handle> {
    match HasWindowHandle::window_handle(window).ok()?.as_raw() { RawWindowHandle::Win32(raw) => Some(Handle(raw.hwnd.get())), _ => None }
}
impl Handle {
    fn raw(self) -> HWND { self.0 as HWND }
    fn is_ours(self) -> bool {
        let mut process = 0;
        unsafe { IsWindow(self.raw()) != 0 && GetWindowThreadProcessId(self.raw(), &mut process) != 0 && process == GetCurrentProcessId() }
    }
    /// Where the window's content is on the desktop. Windows keeps an unseen border around it.
    pub fn rect(self) -> Option<Rect> {
        let (mut rect, mut corner) = (RECT { left: 0, top: 0, right: 0, bottom: 0 }, POINT { x: 0, y: 0 });
        (unsafe { GetClientRect(self.raw(), &mut rect) != 0 && ClientToScreen(self.raw(), &mut corner) != 0 })
            .then(|| Rect { x: corner.x, y: corner.y, w: rect.right, h: rect.bottom })
    }
    /// The same with the border.
    fn outside(self) -> Option<Rect> {
        let mut rect = RECT { left: 0, top: 0, right: 0, bottom: 0 };
        (unsafe { GetWindowRect(self.raw(), &mut rect) } != 0).then(|| Rect::from(rect))
    }
    pub fn is_visible(self) -> bool { unsafe { IsWindowVisible(self.raw()) != 0 } }
    pub fn style(self, style: Style) {
        if !self.is_ours() { return; }
        unsafe {
            let old = GetWindowLongPtrW(self.raw(), GWL_EXSTYLE);
            let through = (WS_EX_LAYERED | WS_EX_TRANSPARENT) as isize;
            let mut new = (old | WS_EX_TOOLWINDOW as isize) & !(WS_EX_APPWINDOW as isize);
            new = if style.no_focus { new | WS_EX_NOACTIVATE as isize } else { new & !(WS_EX_NOACTIVATE as isize) };
            new = if style.click_through { new | through } else { new & !through };
            if new != old {
                SetWindowLongPtrW(self.raw(), GWL_EXSTYLE, new);
                if style.click_through { SetLayeredWindowAttributes(self.raw(), 0, 255, LWA_ALPHA); }
            }
            if (old & WS_EX_TOPMOST as isize != 0) != style.topmost { self.raise(style.topmost); }
        }
    }
    /// Windows 11 draws a line over the first row of a borderless window; these windows draw their own edges.
    pub fn no_system_frame(self) {
        let (policy, color) = (DWMNCRP_DISABLED, 0xFFFF_FFFE_u32);
        unsafe {
            DwmSetWindowAttribute(self.raw(), DWMWA_NCRENDERING_POLICY as u32, (&policy as *const i32).cast(), 4);
            DwmSetWindowAttribute(self.raw(), DWMWA_BORDER_COLOR as u32, (&color as *const u32).cast(), 4);
        }
    }
    pub fn raise(self, topmost: bool) {
        let after = if topmost { HWND_TOPMOST } else { HWND_NOTOPMOST };
        unsafe { SetWindowPos(self.raw(), after, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER); }
    }
    pub fn show(self, visible: bool, activate: bool) {
        if !self.is_ours() { return; }
        let activate = activate && pretended().is_none();
        let command = match (visible, activate) { (false, _) => SW_HIDE, (true, false) => SW_SHOWNOACTIVATE, (true, true) => SW_SHOW };
        unsafe {
            ShowWindowAsync(self.raw(), command);
            if visible && activate { SetForegroundWindow(self.raw()); }
        }
    }
    /// Place the window's content, once GPUI is done with the current event: moving it inside one would re-enter GPUI.
    pub fn place(self, rect: Rect, cx: &gpui::App) {
        cx.foreground_executor().spawn(async move {
            if !self.is_ours() { return; }
            let (Some(outer), Some(inner)) = (self.outside(), self.rect()) else { return };
            let (x, y, w, h) = (rect.x - (inner.x - outer.x), rect.y - (inner.y - outer.y), rect.w + outer.w - inner.w, rect.h + outer.h - inner.h);
            unsafe { SetWindowPos(self.raw(), std::ptr::null_mut(), x, y, w, h, SWP_NOACTIVATE | SWP_NOZORDER | SWP_NOOWNERZORDER); }
        }).detach();
    }
    /// Let Windows move the window with the mouse, starting from the current press.
    pub fn start_drag(self) {
        if change_pretended(|mouse| mouse.moves = Some(self)) { return; }
        unsafe {
            if !self.is_ours() || GetWindowThreadProcessId(self.raw(), std::ptr::null_mut()) != GetCurrentThreadId() { return; }
            let (x, y) = cursor();
            if GetCapture() == self.raw() { ReleaseCapture(); }
            let place = (x as i16 as u16 as u32 | (y as i16 as u16 as u32) << 16) as i32 as LPARAM;
            PostMessageW(self.raw(), WM_SYSCOMMAND, (SC_MOVE | HTCAPTION) as usize, place);
        }
    }
    pub fn is_moving(self) -> bool {
        if let Some(mouse) = pretended() { return mouse.moves == Some(self); }
        let mut info: GUITHREADINFO = unsafe { std::mem::zeroed() };
        info.cbSize = std::mem::size_of::<GUITHREADINFO>() as u32;
        unsafe {
            let thread = GetWindowThreadProcessId(self.raw(), std::ptr::null_mut());
            thread != 0 && GetGUIThreadInfo(thread, &mut info) != 0 && info.hwndMoveSize == self.raw()
        }
    }
    /// Let go of the window where it is now. Windows waits for the button's message, and that one can get lost,
    /// e.g. when the game takes the mouse. Cancelling instead would throw the window back.
    pub fn stop_drag(self) { if !change_pretended(|mouse| mouse.moves = None) && self.is_ours() { unsafe { PostMessageW(self.raw(), WM_LBUTTONUP, 0, 0); } } }
    /// Draw now if something changed. Asking Windows for it is not enough: it lets a click-through window wait
    /// for all below it. Never inside an update: GPUI draws in here.
    pub fn draw(self) { if self.is_ours() { unsafe { SendMessageW(self.raw(), WM_PAINT, 0, 0); } } }
}
/// The window that gets the mouse at this place, whoever it belongs to; one that lets the mouse through doesn't count.
/// Never inside an update: Windows asks GPUI's windows about the place in here.
pub fn window_at(x: i32, y: i32) -> Handle { Handle(unsafe { WindowFromPoint(POINT { x, y }) } as isize) }
/// A made-up mouse, for checks with real windows: they leave the player's own mouse and keyboard alone then.
#[derive(Clone, Copy, Debug, Default)]
pub struct Mouse {
    pub at: (i32, i32), pub shown: bool, pub down: bool,
    /// The window that is being moved with it.
    pub moves: Option<Handle>,
}
#[cfg(any(test, feature = "render"))]
mod pretending {
    use super::Mouse;
    static MOUSE: std::sync::Mutex<Option<Mouse>> = std::sync::Mutex::new(None);
    pub fn pretend(mouse: Mouse) { *MOUSE.lock().unwrap() = Some(mouse); }
    pub fn pretended() -> Option<Mouse> { *MOUSE.lock().unwrap() }
    pub fn change_pretended(change: impl FnOnce(&mut Mouse)) -> bool { MOUSE.lock().unwrap().as_mut().map(change).is_some() }
}
#[cfg(not(any(test, feature = "render")))]
mod pretending {
    use super::Mouse;
    pub fn pretended() -> Option<Mouse> { None }
    pub fn change_pretended(_: impl FnOnce(&mut Mouse)) -> bool { false }
}
pub use pretending::*;
/// Where the mouse is on the desktop.
pub fn cursor() -> (i32, i32) {
    if let Some(mouse) = pretended() { return mouse.at; }
    let mut point = POINT { x: 0, y: 0 };
    unsafe { GetCursorPos(&mut point); }
    (point.x, point.y)
}
/// Whether there is a mouse pointer. The game hides it while the mouse turns the camera.
pub fn cursor_shown() -> bool {
    if let Some(mouse) = pretended() { return mouse.shown; }
    let mut info: CURSORINFO = unsafe { std::mem::zeroed() };
    info.cbSize = std::mem::size_of::<CURSORINFO>() as u32;
    unsafe { GetCursorInfo(&mut info) == 0 || info.flags != 0 }
}
/// Whether the button that presses things is down: the right one for people who swapped them in Windows.
pub fn left_button_down() -> bool {
    if let Some(mouse) = pretended() { return mouse.down; }
    unsafe { GetAsyncKeyState(if GetSystemMetrics(SM_SWAPBUTTON) != 0 { VK_RBUTTON } else { VK_LBUTTON } as i32) < 0 }
}
/// The screen (without leaving room for the taskbar) that shows most of this place.
pub fn screen_at(x: i32, y: i32) -> Rect { unsafe { monitor(MonitorFromPoint(POINT { x, y }, MONITOR_DEFAULTTONEAREST)) } }
/// Whether a point is on any screen.
pub fn on_screen(x: i32, y: i32) -> bool { unsafe { !MonitorFromPoint(POINT { x, y }, MONITOR_DEFAULTTONULL).is_null() } }
unsafe fn monitor(monitor: HMONITOR) -> Rect {
    let mut info: MONITORINFO = std::mem::zeroed();
    info.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
    if GetMonitorInfoW(monitor, &mut info) != 0 { Rect::from(info.rcMonitor) } else { Rect { x: 0, y: 0, w: 1920, h: 1080 } }
}
/// The game's window of this process, if it is open.
pub fn game_window(pid: u32) -> Option<Handle> {
    struct Search { pid: u32, found: isize }
    unsafe extern "system" fn check(window: HWND, search: LPARAM) -> i32 {
        let search = &mut *(search as *mut Search);
        let mut pid = 0;
        GetWindowThreadProcessId(window, &mut pid);
        if pid != search.pid || IsWindowVisible(window) == 0 { return 1; }
        let mut class = [0u16; 64];
        let length = GetClassNameW(window, class.as_mut_ptr(), class.len() as i32).max(0) as usize;
        if String::from_utf16_lossy(&class[..length]) != "LaunchUnrealUWindowsClient" { return 1; }
        search.found = window as isize;
        0
    }
    if pid == 0 { return None; }
    let mut search = Search { pid, found: 0 };
    unsafe { EnumWindows(Some(check), &mut search as *mut Search as LPARAM); }
    (search.found != 0).then_some(Handle(search.found))
}
/// The screen the game is on (the main one while it isn't running).
pub fn game_screen(pid: u32) -> Rect {
    match game_window(pid) {
        Some(window) => unsafe { monitor(MonitorFromWindow(window.raw(), MONITOR_DEFAULTTONEAREST)) },
        None => unsafe { monitor(MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY)) },
    }
}
pub fn foreground_pid() -> u32 {
    let mut pid = 0;
    unsafe { GetWindowThreadProcessId(GetForegroundWindow(), &mut pid); }
    pid
}
pub fn own_pid() -> u32 { unsafe { GetCurrentProcessId() } }
pub fn focus(window: Handle) { if pretended().is_none() { unsafe { SetForegroundWindow(window.raw()); } } }
