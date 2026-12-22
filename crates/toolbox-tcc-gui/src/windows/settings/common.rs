//! What the pages share: the rows every window has, buttons, and moving windows to the middle.
use crate::{hub::{self, Command, Hub}, theme, ui::*};
use gpui::{prelude::*, *};
use toolbox_tcc::{actions::UiAction, enums::ClickThruMode, settings::WindowBase, Action, Tcc, WindowId};

/// The two columns of a page.
pub struct Page { pub left: Vec<AnyElement>, pub right: Vec<AnyElement> }
#[derive(Default)]
pub struct Scrolling { pub left: ScrollHandle, pub right: ScrollHandle, pub monsters: ScrollHandle }

/// A header with its rows.
pub fn group(title: &'static str, rows: impl IntoIterator<Item = AnyElement>) -> AnyElement {
    div().id(title).col().flex_none().child(section(title)).children(rows).into_any_element()
}
macro_rules! rows { ($($row:expr),* $(,)?) => { vec![$($row.into_any_element()),*] } }
pub(super) use rows;

/// The rows a window's page can start with.
#[derive(Clone, Copy, PartialEq)]
pub enum Common { Enabled, Visible, ShowAlways, OffScreen, AutoDim, ClickThrough, Scale, MaxOpacity, DimOpacity, HideInGame }
use Common::*;
pub const USUAL: &[Common] = &[Enabled, Visible, ShowAlways, OffScreen, AutoDim, ClickThrough, Scale, MaxOpacity, DimOpacity];
pub const WITH_GAME_UI: &[Common] = &[Enabled, Visible, ShowAlways, OffScreen, AutoDim, ClickThrough, Scale, MaxOpacity, DimOpacity, HideInGame];

/// Change what every window has. A window that is switched on also shows (`WindowSettingsBase.Enabled`).
pub fn edit(t: &mut Tcc, id: WindowId, change: impl FnOnce(&mut WindowBase)) {
    t.edit_window(id, |window, _| {
        let was_on = window.enabled;
        change(window);
        if window.enabled && !was_on { window.visible = true; }
    });
    t.edit_settings(|_| {});
}
pub fn window_row(t: &Tcc, id: WindowId, row: Common) -> Line {
    let w = t.window(id).cloned().unwrap_or_default();
    let on = |name, value: bool, field: fn(&mut WindowBase) -> &mut bool| tick_row(name, value, move |on, t| edit(t, id, |w| *field(w) = on));
    let part = |name, value: f64, most: f64, field: fn(&mut WindowBase) -> &mut f64| value_row(name, value, 0. ..=most, move |value, t| edit(t, id, |w| *field(w) = value));
    let line = match row {
        Enabled => return on("Enabled", w.enabled, |w| &mut w.enabled).note(&[Word::P("Completely disables this window, turning off related packet processors if possible.\n\n"),
            Word::C(WARN, "Warning:"), Word::P(" Disabled windows will not track data in background.")]),
        Visible => on("Visible", w.visible, |w| &mut w.visible).note(&[Word::P("Hides this window without closing it.")]),
        ShowAlways => on("Show always", w.show_always, |w| &mut w.show_always)
            .note(&[Word::P("Keep this window visible regardless of loading screens and tabbing out of TERA. Auto dim will still apply.")]),
        OffScreen => on("Allow offscreen", w.allow_off_screen, |w| &mut w.allow_off_screen)
            .note(&[Word::P("Disable screen boundaries check for this window, allowing it to be pushed out of screen boundaries.")]),
        AutoDim => on("Auto dim", w.auto_dim, |w| &mut w.auto_dim)
            .note(&[Word::P("Choose if this window will have its opacity and clickthru settings automatically adjusted when not in combat.")]),
        ClickThrough => choice_row("Click through mode", w.click_thru_mode, ClickThruMode::ALL, ClickThruMode::label, move |mode, t| edit(t, id, |w| w.click_thru_mode = mode))
            .note(CLICK_THROUGH),
        Scale => part("Scale", w.scale, 3., |w| &mut w.scale),
        MaxOpacity => part("Max opacity", w.max_opacity, 1., |w| &mut w.max_opacity).note(&[Word::P("Max window visibility value.")]),
        DimOpacity => part("Dim opacity", w.dim_opacity, 1., |w| &mut w.dim_opacity).note(&[Word::P("Sets the window opacity to this when TCC is dimmed.")]),
        HideInGame => on("Hide ingame UI", w.hide_ingame_ui, |w| &mut w.hide_ingame_ui)
            .note(&[Word::P("Makes Toolbox disable ingame UI element when this window is enabled. Takes effect when the game starts the next time.")]),
    };
    line.enabled(w.enabled)
}
const CLICK_THROUGH: &[Word] = &[
    Word::P("Decides how to apply click thru on this window:\n\n"), Word::B(theme::WHITE, " - Never"), Word::P(": click thru is never applied\n\n"),
    Word::B(theme::WHITE, " - When dim"), Word::P(": click thru is applied when TCC is dim (out of combat)\n\n"),
    Word::B(theme::WHITE, " - When undim"), Word::P(": click thru is applied when TCC is not dim (during combat or when using skills/items)\n\n"),
    Word::B(theme::WHITE, " - Always"), Word::P(": click thru is always on\n\n"),
    Word::B(theme::WHITE, " - Game-driven"), Word::P(": click thru depends on ingame UI status;"), Word::C(theme::HP, " works while TCC's chat window is enabled"),
];
/// "General settings".
pub fn general(t: &Tcc, id: WindowId, rows: &[Common]) -> AnyElement {
    group("General settings", rows.iter().map(|row| window_row(t, id, *row).into_any_element()))
}

pub fn action(id: &'static str, enabled: bool, change: impl Fn(&mut Tcc) + 'static) -> Stateful<Div> {
    action_button(id, id, "", theme::DEFENSIVE_STANCE, enabled).on_click(act(change))
}
/// A button that opens another window.
pub fn open(text: &'static str, id: WindowId) -> Stateful<Div> { action(text, true, move |t| t.act(Action::Ui(UiAction::Show(id)))) }
/// "Move window to center screen".
pub fn to_center(text: &'static str, enabled: bool, windows: impl Fn(&Tcc) -> Vec<WindowId> + 'static) -> Stateful<Div> {
    action_button(text, text, "", theme::DEFENSIVE_STANCE, enabled).on_click(move |_, _, cx| {
        let windows = hub::with(cx, |t| windows(t));
        for id in windows { center(id, cx); }
    })
}
pub fn center_one(id: WindowId, enabled: bool) -> AnyElement { to_center("Move window to center screen", enabled, move |_| vec![id]).into_any_element() }
/// Every window that has a place of its own.
pub fn all_windows(t: &Tcc) -> Vec<WindowId> {
    WindowId::WIDGETS.iter().copied().chain((0..t.settings.chat_windows_settings.len()).map(WindowId::Chat)).collect()
}
fn center(id: WindowId, cx: &mut App) {
    if let Some(command) = cx.global::<Hub>().windows.get(&id).map(|window| window.command.clone()) { return command(Command::Center, cx); }
    // Without a game the window isn't there: only its saved place can move.
    let screen = hub::screen(cx);
    hub::with(cx, |t| t.edit_window(id, |window, class| {
        let middle = |size: f64, screen: i32| if size > 0. { ((1. - size * window.scale / screen.max(1) as f64) / 2.).max(0.) } else { 0.4 };
        let (x, y) = (middle(window.w, screen.w), middle(window.h, screen.h));
        let place = &mut window.place_mut(class).position;
        (place.x, place.y) = (x, y);
    }));
}

/// A state for pictures: `name` is the number of the page.
pub fn scene(t: &mut Tcc, name: &str) {
    use toolbox_tcc::{db::{edit, Monster}, enums::Species};
    t.act(Action::Ui(UiAction::SettingsPage(name.parse().unwrap_or(0))));
    edit(t, |db| for (at, name) in ["Training Dummy", "Basilisk", "Lord Meldita the Unusually Long-Named", "Kaia's Guard"].into_iter().enumerate() {
        let monster = Monster { zone: 1, template: at as u32, name: name.into(), is_boss: at % 2 == 1, is_hidden: true, max_hp: 0, species: Species::Unknown };
        db.monsters.insert((1, at as u32), monster);
    });
    let s = &mut t.settings;
    (s.webhook_enabled_guild_bam, s.background_notifications) = (true, true);
    s.webhook_url_guild_bam = "https://example.com/webhook".into();
    s.lfg_hotkey = s.dashboard_hotkey;
    s.lfg_window_settings.enabled = true;
}
