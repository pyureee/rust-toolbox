//! When the game windows are shown and when they fade (`VisibilityManager`, `FocusManager`).
use crate::{Event, Module, Tcc};

#[derive(Clone, Debug, Default)]
pub struct State {
    /// The game (or TCC) is the window in front.
    pub foreground: bool,
    /// Count as in front although another window is, e.g. while TCC's own settings of a chat window are open.
    pub force_focused: bool,
    /// Show everything even without the game, while a window's place is being picked.
    pub force_visible: bool,
    pub force_undim: bool,
    /// "Hide all" shortcut.
    pub hide_all: bool,
    pub show_boundaries: bool,
    bright_until: i64,
    was_dim: bool,
}
pub const MODULE: Module = Module { on_event, on_tick, ..Module::new("visibility") };
const BRIGHT_AFTER_SKILL_MS: i64 = 3000;

pub fn dim(t: &Tcc) -> bool { t.now >= t.visibility.bright_until && !t.game.encounter && !t.visibility.force_undim }
pub fn visible(t: &Tcc) -> bool {
    !t.visibility.hide_all && (t.game.logged && !t.game.loading_screen && is_foreground(t) || t.visibility.force_visible)
}
/// `FocusManager.IsForeground`: whether the player is looking at the game.
pub fn is_foreground(t: &Tcc) -> bool { t.visibility.foreground || t.visibility.force_focused }
/// Whether the mouse is in use by the game's own windows, for the "Game-driven" click-through.
pub fn game_ui_on(t: &Tcc) -> bool { t.game.in_game_ui_on }

fn on_event(t: &mut Tcc, event: &Event) {
    match event {
        Event::SkillStarted => { t.visibility.bright_until = t.now + BRIGHT_AFTER_SKILL_MS; refresh(t); }
        Event::Encounter(_) => refresh(t),
        Event::LoggedIn | Event::LoggedOut | Event::LoadingScreen(_) | Event::InGameUi(_) => t.touch_all(),
        _ => {}
    }
}
fn on_tick(t: &mut Tcc) { refresh(t); }
fn refresh(t: &mut Tcc) {
    let dim = dim(t);
    if std::mem::replace(&mut t.visibility.was_dim, dim) != dim { t.touch_all(); }
}
pub fn set_foreground(t: &mut Tcc, foreground: bool) { focus(t, |v| v.foreground = foreground); }
pub fn set_force_focused(t: &mut Tcc, on: bool) { focus(t, |v| v.force_focused = on); }
fn focus(t: &mut Tcc, change: impl FnOnce(&mut State)) {
    let before = is_foreground(t);
    change(&mut t.visibility);
    let now = is_foreground(t);
    if before == now { return; }
    t.touch_all();
    t.event(Event::Foreground(now));
}
pub fn set_force_visible(t: &mut Tcc, on: bool) { if std::mem::replace(&mut t.visibility.force_visible, on) != on { t.touch_all(); } }
pub fn set_force_undim(t: &mut Tcc, on: bool) { t.visibility.force_undim = on; refresh(t); }
/// `TccWidget.OnHideAllToggled` and `OnShowAllHandlesToggled`, for the shortcuts.
pub fn toggle_hide_all(t: &mut Tcc) { t.visibility.hide_all = !t.visibility.hide_all; t.touch_all(); }
pub fn toggle_boundaries(t: &mut Tcc) { t.visibility.show_boundaries = !t.visibility.show_boundaries; t.touch_all(); }

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing;

    #[test]
    fn windows_show_only_in_the_world_and_in_front() {
        let mut t = testing::tcc();
        (t.game.logged, t.game.loading_screen) = (true, false);
        assert!(!visible(&t));
        set_foreground(&mut t, true);
        assert!(visible(&t));
        t.game.loading_screen = true;
        assert!(!visible(&t));
        set_force_visible(&mut t, true);
        assert!(visible(&t));
        toggle_hide_all(&mut t);
        assert!(!visible(&t));
        toggle_hide_all(&mut t);
        set_force_visible(&mut t, false);
        t.game.loading_screen = false;
        set_foreground(&mut t, false);
        assert!(!visible(&t));
        set_force_focused(&mut t, true);
        assert!(visible(&t));
    }
    #[test]
    fn a_skill_lights_the_windows_up_for_three_seconds() {
        let mut t = testing::tcc();
        let start = t.now;
        t.tick(start);
        t.take_dirty();
        assert!(dim(&t));
        t.event(Event::SkillStarted);
        assert!(!dim(&t) && t.take_dirty().is_none(), "all windows must be redrawn");
        t.tick(start + 2000);
        t.event(Event::SkillStarted);
        t.tick(start + 4900);
        assert!(!dim(&t) && !t.is_dirty());
        t.tick(start + 5000);
        assert!(dim(&t) && t.take_dirty().is_none());
        t.game.encounter = true;
        t.event(Event::Encounter(true));
        assert!(!dim(&t));
    }
}
