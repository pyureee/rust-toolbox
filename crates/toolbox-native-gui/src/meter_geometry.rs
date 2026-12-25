//! One atomic move/resize outside render, on a monitor chosen only at startup
//! or after a user move. All coordinates here are physical desktop pixels.
use crate::overlay_geometry::{Anchor, Rect};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use windows_sys::Win32::{
    Foundation::{HWND, RECT},
    Graphics::Gdi::{GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST},
    UI::WindowsAndMessaging::*,
};
#[derive(Default)]
pub struct Geometry {
    anchor: Option<Anchor>,
    monitor: isize,
    moving: bool,
    queued: Option<Rect>,
    save_user_position: bool,
}
pub struct Update {
    pub user_moved: bool,
    pub changed: bool,
    pub moving: bool,
}
fn handle(window: &gpui::Window) -> Option<HWND> {
    let RawWindowHandle::Win32(raw) = HasWindowHandle::window_handle(window).ok()?.as_raw() else {
        return None;
    };
    Some(raw.hwnd.get() as _)
}
pub fn is_moving(window: &gpui::Window) -> bool {
    let Some(hwnd) = handle(window) else {
        return false;
    };
    let mut info: GUITHREADINFO = unsafe { std::mem::zeroed() };
    info.cbSize = std::mem::size_of::<GUITHREADINFO>() as u32;
    unsafe {
        let thread = GetWindowThreadProcessId(hwnd, std::ptr::null_mut());
        thread != 0 && GetGUIThreadInfo(thread, &mut info) != 0 && info.hwndMoveSize == hwnd
    }
}
fn read_rect(rect: RECT) -> Rect {
    Rect {
        x: rect.left,
        y: rect.top,
        width: rect.right - rect.left,
        height: rect.bottom - rect.top,
    }
}
fn queue_rect(hwnd: HWND, rect: Rect, executor: &gpui::ForegroundExecutor) {
    let hwnd = hwnd as isize;
    // Windows sends WM_SIZE synchronously. Queue this outside the borrowed GPUI
    // view/app so its resize callback can update the viewport before painting.
    executor
        .spawn(async move { set_rect(hwnd as HWND, rect) })
        .detach();
}
fn set_rect(hwnd: HWND, rect: Rect) {
    unsafe {
        let mut process = 0;
        GetWindowThreadProcessId(hwnd, &mut process);
        if IsWindow(hwnd) != 0
            && process == windows_sys::Win32::System::Threading::GetCurrentProcessId()
        {
            SetWindowPos(
                hwnd,
                std::ptr::null_mut(),
                rect.x,
                rect.y,
                rect.width,
                rect.height,
                SWP_NOACTIVATE | SWP_NOZORDER | SWP_NOOWNERZORDER,
            );
        }
    }
}
/// Changes the size of a window over the game. GPUI's own resize also activates the window, which
/// can take the game out of the foreground in the middle of a fight.
pub fn resize(window: &gpui::Window, size: gpui::Size<gpui::Pixels>, executor: &gpui::ForegroundExecutor) {
    let Some(hwnd) = handle(window) else {
        return;
    };
    let hwnd = hwnd as isize;
    let pixels = |value: gpui::Pixels| (f32::from(value) * window.scale_factor()).round() as i32;
    let (width, height) = (pixels(size.width), pixels(size.height));
    executor
        .spawn(async move { set_size(hwnd as HWND, width, height) })
        .detach();
}
fn set_size(hwnd: HWND, width: i32, height: i32) {
    let (mut outer, mut client): (RECT, RECT) = unsafe { std::mem::zeroed() };
    if unsafe { GetWindowRect(hwnd, &mut outer) == 0 || GetClientRect(hwnd, &mut client) == 0 } {
        return;
    }
    let mut rect = read_rect(outer);
    rect.width += width - (client.right - client.left);
    rect.height += height - (client.bottom - client.top);
    set_rect(hwnd, rect);
}
/// Puts a new window exactly at its saved place. GPUI leaves room for a title bar that
/// these windows do not have, so they open a few pixels off and would creep on every save.
pub fn settle(
    window: &gpui::Window,
    wanted: gpui::Point<gpui::Pixels>,
    executor: &gpui::ForegroundExecutor,
) {
    let Some(hwnd) = handle(window) else {
        return;
    };
    let off = wanted - window.bounds().origin;
    let pixels = |value: gpui::Pixels| (f32::from(value) * window.scale_factor()).round() as i32;
    let (x, y) = (pixels(off.x), pixels(off.y));
    // A larger difference means that Windows chose another place on purpose.
    if (x, y) == (0, 0) || x.abs() > 64 || y.abs() > 64 {
        return;
    }
    let mut outer: RECT = unsafe { std::mem::zeroed() };
    if unsafe { GetWindowRect(hwnd, &mut outer) } == 0 {
        return;
    }
    let mut rect = read_rect(outer);
    rect.x += x;
    rect.y += y;
    queue_rect(hwnd, rect, executor);
}
impl Geometry {
    #[cfg(feature = "ui-verify")]
    pub fn review_at_edge(
        &mut self,
        window: &gpui::Window,
        desired: (f32, f32),
        executor: &gpui::ForegroundExecutor,
    ) -> anyhow::Result<()> {
        let hwnd = handle(window).ok_or_else(|| anyhow::anyhow!("Missing review window"))?;
        unsafe {
            let monitor = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
            let mut info: MONITORINFO = std::mem::zeroed();
            info.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
            anyhow::ensure!(
                GetMonitorInfoW(monitor, &mut info) != 0,
                "Missing review monitor"
            );
            let w = (desired.0 * window.scale_factor()).round() as i32;
            let h = (desired.1 * window.scale_factor()).round() as i32;
            queue_rect(
                hwnd,
                Rect {
                    x: info.rcWork.right - w - 8,
                    y: info.rcWork.bottom - h - 8,
                    width: w,
                    height: h,
                },
                executor,
            );
        }
        *self = Self::default();
        Ok(())
    }
    #[cfg(feature = "ui-verify")]
    pub fn review_bounds(&self, window: &gpui::Window) -> anyhow::Result<(Rect, Rect)> {
        let hwnd = handle(window).ok_or_else(|| anyhow::anyhow!("Missing review window"))?;
        let mut rect: RECT = unsafe { std::mem::zeroed() };
        anyhow::ensure!(
            unsafe { GetWindowRect(hwnd, &mut rect) } != 0,
            "Reading review bounds failed"
        );
        let mut client: RECT = unsafe { std::mem::zeroed() };
        anyhow::ensure!(
            unsafe { GetClientRect(hwnd, &mut client) } != 0,
            "Reading review client bounds failed"
        );
        let viewport = window.viewport_size();
        let dpi = window.scale_factor();
        anyhow::ensure!(
            (f32::from(viewport.width) * dpi - (client.right - client.left) as f32).abs() < 1.1
                && (f32::from(viewport.height) * dpi - (client.bottom - client.top) as f32).abs()
                    < 1.1,
            "Native window and GPUI viewport are out of sync"
        );
        Ok((
            read_rect(rect),
            self.anchor
                .ok_or_else(|| anyhow::anyhow!("Unplaced overlay"))?
                .work,
        ))
    }
    pub fn note_move(&mut self) {
        self.moving = true;
    }
    pub fn tick(
        &mut self,
        window: &gpui::Window,
        desired: (f32, f32),
        snap: bool,
        scale: f32,
        executor: &gpui::ForegroundExecutor,
    ) -> Update {
        let mut update = Update {
            user_moved: false,
            changed: false,
            moving: false,
        };
        let Some(hwnd) = handle(window) else {
            return update;
        };
        if is_moving(window) {
            self.moving = true;
            update.moving = true;
            return update;
        }
        if desired.0 <= 0. || desired.1 <= 0. {
            return update;
        }
        unsafe {
            let mut outer: RECT = std::mem::zeroed();
            let mut client: RECT = std::mem::zeroed();
            if GetWindowRect(hwnd, &mut outer) == 0 || GetClientRect(hwnd, &mut client) == 0 {
                return update;
            }
            let actual = read_rect(outer);
            let user_moved = self.moving;
            if user_moved {
                self.save_user_position = true;
            }
            if self.anchor.is_none() || user_moved {
                self.monitor = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) as isize;
            }
            let mut info: MONITORINFO = std::mem::zeroed();
            info.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
            if GetMonitorInfoW(self.monitor as _, &mut info) == 0 {
                self.monitor = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) as isize;
                if GetMonitorInfoW(self.monitor as _, &mut info) == 0 {
                    return update;
                }
                self.anchor = None;
            }
            let work = read_rect(info.rcWork);
            let dpi = window.scale_factor();
            if self.anchor.is_none() || user_moved {
                self.anchor = Some(Anchor::new(
                    actual,
                    work,
                    if snap {
                        (40. * scale.max(0.5) * dpi).round() as i32
                    } else {
                        0
                    },
                ));
            }
            let anchor = self.anchor.as_mut().unwrap();
            anchor.work = work;
            let margin_x = actual.width - (client.right - client.left);
            let margin_y = actual.height - (client.bottom - client.top);
            let target = anchor.fit(
                (desired.0 * dpi).round() as i32 + margin_x,
                (desired.1 * dpi).round() as i32 + margin_y,
            );
            if target != actual {
                if self.queued != Some(target) {
                    queue_rect(hwnd, target, executor);
                    self.queued = Some(target);
                    update.changed = true;
                }
            } else {
                self.queued = None;
                update.user_moved = std::mem::take(&mut self.save_user_position);
            }
            self.moving = false;
        }
        update
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::GetActiveWindow;

    #[test]
    fn a_window_over_the_game_changes_its_size_without_becoming_active() {
        // Never shown, and off the screen.
        let class: Vec<u16> = "STATIC".encode_utf16().chain(Some(0)).collect();
        let none = std::ptr::null_mut();
        let style = WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST;
        let hwnd = unsafe {
            CreateWindowExW(style, class.as_ptr(), std::ptr::null(), WS_POPUP, -32000, -32000, 260, 60, none, none, none, std::ptr::null())
        };
        assert!(!hwnd.is_null(), "{}", std::io::Error::last_os_error());
        set_size(hwnd, 400, 90);
        let mut outer: RECT = unsafe { std::mem::zeroed() };
        unsafe { GetWindowRect(hwnd, &mut outer) };
        let active = unsafe { GetActiveWindow() };
        unsafe { DestroyWindow(hwnd) };
        assert_eq!((outer.left, outer.top, outer.right - outer.left, outer.bottom - outer.top), (-32000, -32000, 400, 90));
        assert_ne!(active, hwnd, "It took the focus");
    }
    #[test]
    fn the_windows_of_a_fight_do_not_use_the_resize_that_activates() {
        for (name, source) in [
            ("meter", include_str!("meter.rs")),
            ("boss", include_str!("meter_boss.rs")),
            ("breakdown", include_str!("meter_details.rs")),
            ("debuffs", include_str!("meter_encounter.rs")),
            ("alerts", include_str!("meter_notify.rs")),
        ] {
            assert!(!source.contains("window.resize("), "{name}");
            assert!(source.contains("focus: false"), "{name}");
        }
    }
}
