//! Preset Switch's windows: the bar over the game and the window to set everything up.
mod bar;
mod editor;
mod look;
mod manager;
mod pages;

#[cfg(all(test, feature = "ui-verify"))]
mod tests;

use crate::overlay;
use bar::Bar;
use gpui::{prelude::*, *};
use manager::Manager;
use std::sync::Arc;
use toolbox_native::preset_switch::{Screen, Windows};

/// The windows of one connection to the game.
pub struct Presets {
    pub screen: Arc<Screen>,
    bar: Option<WindowHandle<Bar>>,
    manager: Option<WindowHandle<Manager>>,
    /// What was asked for last time.
    seen: Windows,
    /// Real windows, not only for tests and pictures.
    over_game: bool,
    _look: Task<()>,
}
impl Presets {
    pub fn new(screen: Arc<Screen>, over_game: bool, cx: &mut App) -> Entity<Self> {
        cx.new(|cx| {
            let look = cx.spawn(async move |this: WeakEntity<Self>, cx| loop {
                cx.background_executor().timer(overlay::LOOK_EVERY).await;
                if this.update(cx, |this, cx| this.look(cx)).is_err() {
                    break;
                }
            });
            Self { screen, bar: None, manager: None, seen: Windows::default(), over_game, _look: look }
        })
    }
    /// Opens, changes and closes the windows to match what the mod wants.
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        let wanted = self.screen.windows();
        let seen = std::mem::replace(&mut self.seen, wanted.clone());
        if !wanted.bar || wanted.new_bar != seen.new_bar {
            self.close_bar(cx);
        }
        if wanted.bar && self.bar.is_none() {
            self.bar = report(Bar::open(self.screen.clone(), self.over_game, cx), "bar");
        } else if let Some(bar) = self.bar {
            let _ = bar.update(cx, |bar, _, cx| bar.refresh(cx));
        }
        if !wanted.manager {
            self.close_manager(cx);
        } else if self.manager.is_none() {
            self.manager = report(Manager::open(self.screen.clone(), self.over_game, cx), "window");
        } else if let Some(manager) = self.manager {
            let raise = wanted.raise_manager != seen.raise_manager;
            let _ = manager.update(cx, |manager, window, cx| {
                manager.refresh(window, cx);
                if raise {
                    window.activate_window();
                }
            });
        }
        if wanted.edit.0 != seen.edit.0 {
            self.on_manager(cx, |manager, window, cx| manager.edit(&wanted.edit.1, window, cx));
        }
        if wanted.center != seen.center {
            self.on_manager(cx, |manager, window, cx| manager.center(window.scale_factor(), cx));
            if let Some(bar) = self.bar {
                let _ = bar.update(cx, |bar, _, cx| bar.center(cx));
            }
        }
        if wanted.test_bar != seen.test_bar {
            if let Some(bar) = self.bar {
                let _ = bar.update(cx, |bar, window, _| bar.test(window));
            }
        }
    }
    fn on_manager(&self, cx: &mut App, change: impl FnOnce(&mut Manager, &mut Window, &mut Context<Manager>)) {
        if let Some(manager) = self.manager {
            let _ = manager.update(cx, change);
        }
    }
    /// Looks which window is in front.
    fn look(&mut self, cx: &mut Context<Self>) {
        if !self.over_game {
            return;
        }
        let mut own = false;
        if let Some(manager) = self.manager {
            let _ = manager.update(cx, |manager, window, _| {
                own |= window.is_window_active();
                manager.tell_if_seen();
            });
        }
        if let Some(bar) = self.bar {
            let front = self.screen.game == 0 || overlay::native::foreground_pid() == self.screen.game;
            let _ = bar.update(cx, |bar, window, cx| bar.game_in_front(front || own || window.is_window_active(), cx));
        }
    }
    fn close_bar(&mut self, cx: &mut App) {
        if let Some(bar) = self.bar.take() {
            overlay::tip::close(cx);
            let _ = bar.update(cx, |_, window, _| window.remove_window());
        }
    }
    fn close_manager(&mut self, cx: &mut App) {
        if let Some(manager) = self.manager.take() {
            let _ = manager.update(cx, |manager, window, _| manager.close(window));
        }
        self.screen.manager_seen(false);
    }
    pub fn close(&mut self, cx: &mut App) {
        self.close_bar(cx);
        self.close_manager(cx);
    }
    #[cfg(all(feature = "ui-verify", feature = "shinra-preview"))]
    pub fn windows(&self) -> (Option<AnyWindowHandle>, Option<AnyWindowHandle>) {
        (self.bar.map(Into::into), self.manager.map(Into::into))
    }
    /// Shows a page or an editor, for pictures.
    #[cfg(all(feature = "ui-verify", feature = "shinra-preview"))]
    pub fn preview(&self, page: &str, scroll: f32, cx: &mut App) {
        self.on_manager(cx, |manager, window, cx| manager.preview(page, scroll, window, cx));
    }
}
fn report<T>(made: anyhow::Result<T>, what: &str) -> Option<T> {
    made.inspect_err(|error| eprintln!("Preset Switch {what}: {error:#}")).ok()
}
