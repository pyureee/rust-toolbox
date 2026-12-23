//! A mod's settings page in a small window over the game. Chat commands open it.
use crate::{desktop_ui::Launcher, settings::SettingsWindow};
use gpui::{
    div, prelude::*, px, rgb, size, svg, App, Bounds, Context, Entity, FocusHandle, FontWeight,
    MouseButton, Window, WindowBounds, WindowHandle, WindowOptions,
};
use std::{
    sync::{Arc, Mutex},
    time::Duration,
};
use toolbox_native::frontend::Controller;

/// Which page to show, and what it needs.
pub struct Ask {
    pub id: String,
    pub name: String,
    /// The game that asked, for Fps Utils.
    pub game: Option<u64>,
    pub look: Look,
    pub controller: Arc<Mutex<Controller>>,
    pub launcher: Entity<Launcher>,
}
/// The launcher draws the Dynamic Day page itself.
enum Page {
    Settings(Entity<SettingsWindow>),
    DynamicDay(Entity<Launcher>, #[allow(dead_code)] gpui::Subscription),
}

/// The launcher's colors, on a background the game can't be seen through.
#[derive(Clone, Copy)]
pub struct Look {
    pub back: u32,
    pub panel: gpui::Background,
    pub edge: gpui::Hsla,
    pub ink: u32,
    pub muted: u32,
    pub accent: u32,
}

pub struct GameMenu {
    id: String,
    page: Page,
    controller: Arc<Mutex<Controller>>,
    /// The game that asked. The menu closes with it.
    game: Option<u64>,
    /// The game's own window, which gets the keyboard back. The menu closes with it.
    behind: isize,
    look: Look,
    focus: FocusHandle,
    _refresh: gpui::Task<()>,
}
struct OpenMenu(WindowHandle<GameMenu>);
impl gpui::Global for OpenMenu {}
/// Where the menu was last closed, until Toolbox itself closes.
struct LastPlace(i32, i32);
impl gpui::Global for LastPlace {}

impl GameMenu {
    /// Opens the window, or brings the open one to the front with the page that was asked for.
    pub fn open(ask: Ask, cx: &mut App) -> anyhow::Result<()> {
        let behind = native::foreground();
        if let Some(open) = cx.try_global::<OpenMenu>().map(|open| open.0) {
            if open.update(cx, |_, _, _| ()).is_ok() {
                return open.update(cx, |view, window, cx| {
                    let shown = view.show(ask, behind, window, cx);
                    window.activate_window();
                    shown
                })?;
            }
        }
        let handle = Self::open_at(ask, behind, true, cx)?;
        cx.set_global(OpenMenu(handle));
        Ok(())
    }
    /// Changes to another mod's page. Keeps this one if what is being typed can't be saved.
    fn show(&mut self, ask: Ask, behind: isize, window: &mut Window, cx: &mut Context<Self>) -> anyhow::Result<()> {
        if self.id != ask.id {
            if !self.finish_edit(cx) {
                return Ok(());
            }
            self.page = Self::page(&ask, cx)?;
            self.id = ask.id.clone();
            window.set_window_title(&ask.name);
            self.focus.focus(window, cx);
        }
        if let (Page::Settings(page), Some(game)) = (&self.page, ask.game) {
            page.update(cx, |page, cx| page.use_fps_game(game, cx));
        }
        if behind != 0 {
            self.behind = behind;
        }
        self.game = ask.game;
        self.look = ask.look;
        cx.notify();
        Ok(())
    }
    fn page(ask: &Ask, cx: &mut Context<Self>) -> anyhow::Result<Page> {
        if ask.id == "dynamic-day" {
            ask.launcher.update(cx, |launcher, cx| launcher.follow_dynamic_day(cx));
            let changed = cx.observe(&ask.launcher, |_, _, cx| cx.notify());
            return Ok(Page::DynamicDay(ask.launcher.clone(), changed));
        }
        let page = SettingsWindow::embedded(ask.id.clone(), ask.name.clone(), ask.controller.clone(), cx)?;
        if let Some(game) = ask.game {
            page.update(cx, |page, cx| page.use_fps_game(game, cx));
        }
        Ok(Page::Settings(page))
    }
    pub(crate) fn open_at(
        ask: Ask,
        behind: isize,
        visible: bool,
        cx: &mut App,
    ) -> anyhow::Result<WindowHandle<Self>> {
        let mut made = Ok(());
        let view = cx.new(|cx: &mut Context<Self>| {
            let page = Self::page(&ask, cx).unwrap_or_else(|error| {
                made = Err(error);
                Page::DynamicDay(ask.launcher.clone(), cx.observe(&ask.launcher, |_, _, _| ()))
            });
            Self {
                id: ask.id.clone(),
                page,
                controller: ask.controller.clone(),
                game: ask.game,
                behind,
                look: ask.look,
                focus: cx.focus_handle(),
                _refresh: gpui::Task::ready(()),
            }
        });
        made?;
        let name = ask.name;
        let handle = cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                    None,
                    size(px(1000.), px(680.)),
                    cx,
                ))),
                titlebar: None,
                show: visible,
                focus: visible,
                window_min_size: Some(size(px(900.), px(480.))),
                ..Default::default()
            },
            move |window, cx| {
                window.set_window_title(&name);
                view.update(cx, |this, cx| {
                    this.focus.focus(window, cx);
                    this._refresh = cx.spawn_in(window, async move |view, cx| loop {
                        cx.background_executor().timer(Duration::from_millis(300)).await;
                        let updated = view.update_in(cx, |view, window, cx| view.refresh(window, cx));
                        if updated.is_err() {
                            break;
                        }
                    });
                });
                view
            },
        )?;
        if visible {
            let last = cx.try_global::<LastPlace>().map(|place| (place.0, place.1));
            let hwnd = handle.update(cx, |_, window, _| {
                window.activate_window();
                crate::launcher_window::handle(window)
            })?;
            // Outside the app's own update, because moving a window calls back into it.
            if let Ok(hwnd) = hwnd {
                cx.spawn(async move |_| native::place(hwnd, behind, last)).detach();
            }
        }
        Ok(handle)
    }
    #[cfg(all(feature = "ui-verify", feature = "shinra-preview"))]
    pub(crate) fn preview(&mut self, page: &str, cx: &mut Context<Self>) {
        if let (Page::Settings(view), "fps-utils") = (&self.page, self.id.as_str()) {
            view.update(cx, |view, cx| view.preview_fps(page, cx));
        }
    }
    fn refresh(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match &self.page {
            Page::Settings(page) => page.update(cx, |page, cx| page.refresh(cx)),
            Page::DynamicDay(launcher, _) => launcher.update(cx, |launcher, cx| launcher.follow_dynamic_day(cx)),
        }
        let running = match self.game {
            Some(game) => self.controller.lock().unwrap().fps_games().iter().any(|open| open.id == game),
            None => self.behind == 0 || native::exists(self.behind),
        };
        if !running {
            self.close(window, cx);
        }
    }
    fn finish_edit(&mut self, cx: &mut Context<Self>) -> bool {
        match &self.page {
            Page::Settings(page) => page.update(cx, |page, cx| {
                page.discard_action(cx);
                page.finish_edit(cx)
            }),
            Page::DynamicDay(..) => true,
        }
    }
    /// Saves what is being typed first, and stays open if that can't be saved.
    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.finish_edit(cx) {
            return;
        }
        if let Ok(hwnd) = crate::launcher_window::handle(window) {
            if let Some((x, y)) = native::origin(hwnd) {
                cx.set_global(LastPlace(x, y));
            }
            native::give_back(hwnd, self.behind);
        }
        window.remove_window();
    }
}

impl Render for GameMenu {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Ok(hwnd) = crate::launcher_window::handle(window) {
            native::keep_on_top(hwnd);
        }
        let look = self.look;
        let page = match &self.page {
            Page::Settings(page) => {
                page.update(cx, |page, cx| page.set_appearance(look.ink, look.muted, look.accent, cx));
                page.clone().into_any_element()
            }
            Page::DynamicDay(launcher, _) => launcher.update(cx, |launcher, cx| launcher.dynamic_day_menu(cx)),
        };
        let title = div()
            .h(px(38.))
            .flex_shrink_0()
            .pl(px(16.))
            .pr(px(8.))
            .flex()
            .items_center()
            .on_mouse_down(MouseButton::Left, |_, window, _| {
                let _ = crate::launcher_window::start_drag(window);
            })
            .child(
                div()
                    .flex_1()
                    .text_size(px(13.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(look.muted))
                    .child("TERA Toolbox"),
            )
            .child(
                div()
                    .id("close-game-menu")
                    .size(px(28.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(7.))
                    .cursor_pointer()
                    .hover(|button| button.bg(rgb(0xc4434b)))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(|view, _, window, cx| view.close(window, cx)))
                    .child(svg().path("launcher/close.svg").size(px(14.)).text_color(rgb(look.ink))),
            );
        div()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|view, event: &gpui::KeyDownEvent, window, cx| {
                // While a box is being typed in, Esc only leaves that box.
                let editing = matches!(&view.page, Page::Settings(page) if page.read(cx).is_editing());
                match event.keystroke.key.as_str() {
                    "escape" if !editing => view.close(window, cx),
                    "tab" if matches!(view.page, Page::DynamicDay(..)) => {
                        if event.keystroke.modifiers.shift {
                            window.focus_prev(cx);
                        } else {
                            window.focus_next(cx);
                        }
                    }
                    _ => {}
                }
            }))
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(look.back))
            .border_1()
            .border_color(look.edge)
            .font_family("Segoe UI")
            .text_color(rgb(look.ink))
            .child(title)
            .child(
                div().flex_1().min_h_0().px(px(8.)).pb(px(8.)).child(
                    div()
                        .size_full()
                        .rounded(px(12.))
                        .border_1()
                        .border_color(look.edge)
                        .bg(look.panel)
                        .overflow_hidden()
                        .child(page),
                ),
            )
    }
}

mod native {
    use windows_sys::Win32::{
        Foundation::{HWND, POINT, RECT},
        Graphics::Gdi::{
            GetMonitorInfoW, MonitorFromPoint, MonitorFromWindow, MONITORINFO,
            MONITOR_DEFAULTTONEAREST, MONITOR_DEFAULTTONULL,
        },
        System::Threading::GetCurrentProcessId,
        UI::WindowsAndMessaging::*,
    };
    /// The window in front, unless it is one of ours.
    pub fn foreground() -> isize {
        unsafe {
            let hwnd = GetForegroundWindow();
            let mut process = 0;
            GetWindowThreadProcessId(hwnd, &mut process);
            if process == GetCurrentProcessId() { 0 } else { hwnd as isize }
        }
    }
    fn rect(hwnd: isize) -> Option<RECT> {
        let mut rect: RECT = unsafe { std::mem::zeroed() };
        (unsafe { GetWindowRect(hwnd as HWND, &mut rect) } != 0).then_some(rect)
    }
    pub fn origin(hwnd: isize) -> Option<(i32, i32)> {
        rect(hwnd).map(|rect| (rect.left, rect.top))
    }
    /// Puts the menu where it was last closed, or in the middle of the game.
    pub fn place(hwnd: isize, behind: isize, last: Option<(i32, i32)>) {
        let Some(own) = rect(hwnd) else { return };
        let on_screen = |&(x, y): &(i32, i32)| unsafe {
            // The title bar must be in reach.
            let point = POINT { x: x + (own.right - own.left) / 2, y: y + 10 };
            !MonitorFromPoint(point, MONITOR_DEFAULTTONULL).is_null()
        };
        let (x, y) = match last.filter(on_screen) {
            Some(place) => place,
            None => {
                let Some(game) = (behind != 0).then(|| rect(behind)).flatten() else { return };
                let mut info: MONITORINFO = unsafe { std::mem::zeroed() };
                info.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
                unsafe {
                    let monitor = MonitorFromWindow(behind as HWND, MONITOR_DEFAULTTONEAREST);
                    if GetMonitorInfoW(monitor, &mut info) == 0 {
                        return;
                    }
                }
                middle(game, own, info.rcWork)
            }
        };
        unsafe {
            SetWindowPos(hwnd as HWND, HWND_TOPMOST, x, y, 0, 0, SWP_NOSIZE | SWP_NOACTIVATE);
        }
    }
    /// The middle of the game, moved as needed to stay on its screen.
    pub(super) fn middle(game: RECT, own: RECT, screen: RECT) -> (i32, i32) {
        let along = |from: i32, to: i32, length: i32, low: i32, high: i32| {
            (from + (to - from - length) / 2).min(high - length).max(low)
        };
        (
            along(game.left, game.right, own.right - own.left, screen.left, screen.right),
            along(game.top, game.bottom, own.bottom - own.top, screen.top, screen.bottom),
        )
    }
    pub fn exists(hwnd: isize) -> bool {
        unsafe { IsWindow(hwnd as HWND) != 0 }
    }
    pub fn keep_on_top(hwnd: isize) {
        unsafe {
            if GetWindowLongPtrW(hwnd as HWND, GWL_EXSTYLE) & WS_EX_TOPMOST as isize == 0 {
                let flags = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE;
                SetWindowPos(hwnd as HWND, HWND_TOPMOST, 0, 0, 0, 0, flags);
            }
        }
    }
    /// Returns the keyboard to the game, if the menu still has it.
    pub fn give_back(hwnd: isize, behind: isize) {
        unsafe {
            if behind != 0 && GetForegroundWindow() as isize == hwnd && exists(behind) {
                SetForegroundWindow(behind as HWND);
            }
        }
    }
}

#[cfg(all(test, feature = "ui-verify"))]
mod tests {
    use super::{native::middle, *};
    use toolbox_native::mod_windows::COMMANDS;
    use windows_sys::Win32::Foundation::RECT;

    /// Opens the window without a game, runs `act`, and returns whether the window is still open.
    fn after(
        name: &str,
        id: &str,
        game: Option<u64>,
        act: impl FnOnce(&mut gpui::VisualTestContext, WindowHandle<GameMenu>, &Entity<Launcher>),
    ) -> bool {
        let root = std::env::temp_dir().join(format!("toolbox-game-menu-{name}-{}", std::process::id()));
        let release = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../release");
        std::fs::create_dir(&root).unwrap();
        for file in ["profile.json", "camera-control.json", "module-catalog.json", "desktop-ui.json"] {
            std::fs::copy(release.join("defaults").join(file), root.join(file)).unwrap();
        }
        for (_, id) in COMMANDS {
            let folder = root.join("modules").join(id);
            std::fs::create_dir_all(&folder).unwrap();
            for file in ["config.json", "settings.json"] {
                let packaged = release.join("modules").join(id).join(file);
                if packaged.exists() {
                    std::fs::copy(packaged, folder.join(file)).unwrap();
                }
            }
        }
        let controller = Controller::open(&root).unwrap();
        let app = gpui::TestAppContext::single();
        let launcher = app.update(|cx| cx.new(|cx| Launcher::new(controller, true, cx)));
        let menu = app
            .update(|cx| {
                let ask = launcher.update(cx, |launcher, cx| launcher.game_menu(id, game, cx));
                GameMenu::open_at(ask, 0, false, cx)
            })
            .unwrap();
        let mut view = gpui::VisualTestContext::from_window(menu.into(), &app);
        view.run_until_parked();
        act(&mut view, menu, &launcher);
        view.run_until_parked();
        let open = !app.windows().is_empty();
        drop(view);
        drop(launcher);
        drop(app);
        std::fs::remove_dir_all(root).unwrap();
        open
    }
    #[test]
    fn escape_and_a_closed_game_close_the_menu() {
        let fps = "fps-utils";
        assert!(after("open", fps, None, |view, _, _| view.executor().advance_clock(Duration::from_secs(5))));
        assert!(!after("escape", fps, None, |view, _, _| view.simulate_keystrokes("escape")));
        assert!(!after("day-escape", "dynamic-day", None, |view, _, _| view.simulate_keystrokes("escape")));
        assert!(!after("gone", fps, Some(7), |view, _, _| view.executor().advance_clock(Duration::from_secs(1))));
        assert!(!after("window-gone", "camera-control", None, |view, menu, _| {
            menu.update(view, |menu, _, _| menu.behind = 1).unwrap();
            view.executor().advance_clock(Duration::from_secs(1));
        }));
    }
    #[test]
    fn every_command_shows_its_own_page_in_the_same_window() {
        assert!(after("pages", "fps-utils", None, |view, menu, launcher| {
            for (command, id) in COMMANDS {
                let ask = launcher.update(view, |launcher, cx| launcher.game_menu(id, None, cx));
                menu.update(view, |menu, window, cx| menu.show(ask, 0, window, cx)).unwrap().unwrap();
                view.run_until_parked();
                let (shown, day) = menu
                    .update(view, |menu, _, _| (menu.id.clone(), matches!(menu.page, Page::DynamicDay(..))))
                    .unwrap();
                assert_eq!((shown.as_str(), day), (id, id == "dynamic-day"), "{command}");
            }
        }));
    }
    #[test]
    fn dynamic_day_can_be_changed_in_the_window() {
        after("day", "dynamic-day", None, |view, _, launcher| {
            let on = |view: &mut gpui::VisualTestContext| {
                launcher.update(view, |launcher, _| {
                    launcher.controller().lock().unwrap().read_dynamic_day().unwrap()["enabled"] == true
                })
            };
            let before = on(view);
            view.simulate_keystrokes("tab space");
            view.run_until_parked();
            assert_ne!(on(view), before);
        });
    }

    fn rect(left: i32, top: i32, right: i32, bottom: i32) -> RECT {
        RECT { left, top, right, bottom }
    }
    #[test]
    fn the_menu_opens_in_the_middle_of_the_game_and_stays_on_its_screen() {
        let own = rect(0, 0, 1000, 680);
        let second = rect(1920, 0, 3840, 1080);
        assert_eq!(middle(second, own, second), (2380, 200));
        // A small game window in a corner.
        assert_eq!(middle(rect(1920, 0, 2520, 400), own, second), (1920, 0));
        assert_eq!(middle(rect(3440, 800, 3840, 1080), own, second), (2840, 400));
    }
}
