//! "Slate", the look of the launcher: a light, warm workspace beside a charcoal sidebar.
//! These are its colors and the controls every page shares. The windows over the game,
//! Shinra Meter and TCC keep their own looks.
use crate::text_field::TextField;
use gpui::{
    div, point, prelude::*, px, rgb, rgba, svg, AnyElement, App, BoxShadow, Div, ElementId, Entity,
    FontWeight, Hsla, MouseButton, SharedString, Stateful, StyleRefinement, Svg, Window,
};
use std::time::{Duration, Instant};

/// The main surface, and the panel beside My Mods.
pub const IVORY: u32 = 0xeae8e2;
pub const PARCHMENT: u32 = 0xe2dfd7;
/// The left card of Macro Maker.
pub const PANEL: u32 = 0xe1ded6;
pub const PANEL_EDGE: u32 = 0xcdc9bf;
/// Cards that stand out from the page.
pub const RAISED: u32 = 0xefede7;
pub const RAISED_EDGE: u32 = 0xcfcbc2;
pub const INPUT: u32 = 0xf0eee8;
pub const INPUT_EDGE: u32 = 0xc9c6bc;
/// The track of segments, and the head and foot of tables.
pub const INSET: u32 = 0xdfddd6;
pub const BAR: u32 = 0xe0ddd5;
pub const INK: u32 = 0x272623;
pub const MUTED: u32 = 0x605d56;
/// Longer text on parchment.
pub const COPY: u32 = 0x565249;
pub const PRIMARY: u32 = 0x292825;
pub const PRIMARY_HOVER: u32 = 0x48443f;
pub const ON_PRIMARY: u32 = 0xf8f6f1;
pub const ON_SELECTED: u32 = 0xf1efe8;
/// Edges of the top row, search boxes and outlined buttons.
pub const RULE: u32 = 0xccc9c0;
/// The selected row of My Mods, its icon and its text.
pub const PEACH: u32 = 0xe8d2c6;
pub const PEACH_WELL: u32 = 0xefdbd0;
pub const PEACH_EDGE: u32 = 0xd4a893;
pub const PEACH_INK: u32 = 0x92321d;
/// The one accent: what is on, and links.
pub const RUST: u32 = 0xaa3423;
pub const OFF: u32 = 0xaaa69d;
pub const KNOB_OFF: u32 = 0xf4f1ea;
pub const KNOB_ON: u32 = 0xf5f2e9;
pub const GOOD: u32 = 0x49684f;
pub const INSTALLED: u32 = 0x52634e;
/// The icon of a mod that can be installed.
pub const OFFER_WELL: u32 = 0xebd8cc;
pub const OFFER_INK: u32 = 0xa0361d;
pub const LOG: u32 = 0xedece6;
pub const LOG_EDGE: u32 = 0xcbc8c0;
pub const LOG_TIME: u32 = 0x716c61;
pub const LOG_RULE: u32 = 0xdcd9d0;
pub const WARN_FILL: u32 = 0xefe5d1;
pub const WARN: u32 = 0x805012;
pub const BAD_FILL: u32 = 0xeed9cf;
pub const BAD: u32 = 0x972e1a;
pub const KEY: u32 = 0xf4f1eb;
pub const KEY_EDGE: u32 = 0xc8c4bb;
pub const LAUNCH: u32 = 0xd04928;
/// Behind a dialog.
pub const SCRIM: u32 = 0x1d1b1766;

pub const MONO: &str = "Consolas";

pub fn alpha(color: u32, alpha: f32) -> Hsla {
    rgba(color << 8 | (alpha.clamp(0., 1.) * 255.).round() as u32).into()
}
/// The thin line between rows.
pub fn hairline() -> Hsla {
    alpha(INK, 0.11)
}
/// What the mouse is over.
pub fn wash() -> Hsla {
    alpha(INK, 0.05)
}

pub fn icon(name: &str, color: u32, size: f32) -> Svg {
    svg().path(format!("slate/{name}.svg")).size(px(size)).text_color(rgb(color)).flex_shrink_0()
}

/// The icon of a mod. A mod without one of its own gets a box.
pub fn mod_icon(id: &str) -> &'static str {
    match id {
        "aacoin" => "coins",
        "achievement-tracker" => "trophy",
        "afker" => "moon",
        "anti-bodyblock" | "friendlist-fix" | "yarm" => "users",
        "anywhere" => "pin",
        "auto-banker" => "landmark",
        "auto-boss-cards" => "layers",
        "auto-cutscene" => "skip",
        "auto-ice-lances" => "snowflake",
        "auto-loot" | "generic-box-opener-item-user" => "package-open",
        "auto-negotiate" | "tera-swear-words" | "justspamf" => "messages",
        "auto-pet" => "paw",
        "auto-pot" | "true-everful-nostrum" => "flask",
        "auto-vanguard" => "flag",
        "auto-wine" => "wine",
        "backstabs-manager" => "crosshair",
        "battle-notify" => "bell",
        "broker-watcher" => "candles",
        "bugfix" => "wrench",
        "camera-control" => "camera",
        "card-fusion" => "combine",
        "command" => "terminal",
        "dynamic-day" => "sun",
        "emulator-swapper" | "lotus-cycle" => "repeat",
        "external-interface" | "tcc" => "window",
        "fps-utils" => "gauge",
        "instant-everything" | "ngsp_100" | "sorc-arcane-pulse-charge" => "zap",
        "library" | "tera-guide" => "book",
        "macro-maker" => "keyboard",
        "ninja-skill-effects" => "shuriken",
        "no-more-delayed-buffs" | "sorc-fusion-counter" => "clock",
        "no-more-motes" | "salt-remover" => "ban",
        "packet-logger" | "packet-logger-legacy" => "terminal-box",
        "party-deaths-notifier" => "skull",
        "ping-remover-legacy" => "activity",
        "pinger.js" => "signal",
        "preset-switch" => "sliders",
        "priest-colors" => "palette",
        "resistance-tracker" => "shield",
        "shinra-meter-asura" => "chart",
        "tera-game-state" => "info",
        "translate-chat" | "translate-chat-ai" => "languages",
        "warrior-edge-ui" | "warrior-scythe-counter" => "swords",
        _ => "package",
    }
}

/// A ring around what the keyboard is on, with a gap to it.
pub fn ring(style: StyleRefinement) -> StyleRefinement {
    let line = |color: u32, spread: f32| BoxShadow {
        color: rgb(color).into(),
        offset: point(px(0.), px(0.)),
        blur_radius: px(0.),
        spread_radius: px(spread),
        inset: false,
    };
    style.shadow(vec![line(INK, 4.), line(IVORY, 2.)])
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// The main action: dark.
    Primary,
    Outline,
    /// Only text and an icon.
    Plain,
    /// Takes something away.
    Danger,
}
/// A button. One that is off is dim and shows no hover; its handler must still check.
pub fn button(id: impl Into<ElementId>, kind: Kind, on: bool) -> Stateful<Div> {
    let id = id.into();
    let (ink, hover) = match kind {
        Kind::Primary => (ON_PRIMARY, rgb(PRIMARY_HOVER).into()),
        Kind::Danger => (RUST, alpha(RUST, 0.09)),
        _ => (INK, wash()),
    };
    div()
        .debug_selector(|| id.to_string())
        .id(id)
        .flex_shrink_0()
        .h(px(if kind == Kind::Primary { 41. } else { 38. }))
        .px(px(if kind == Kind::Primary { 19. } else { 15. }))
        .flex()
        .items_center()
        .justify_center()
        .gap(px(10.))
        .rounded_full()
        .whitespace_nowrap()
        .text_size(px(14.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(rgb(ink))
        .when(kind == Kind::Primary, |b| b.bg(rgb(PRIMARY)))
        .when(matches!(kind, Kind::Outline | Kind::Danger), |b| b.border_1().border_color(rgb(RULE)))
        .when(!on, |b| b.opacity(0.4).cursor_default())
        .when(on, |b| b.cursor_pointer().tab_index(0).focus_visible(ring).hover(move |s| s.bg(hover)))
}
/// A round button that is only an icon. Give it a tooltip.
pub fn icon_button(id: impl Into<ElementId>, name: &str, size: f32, hover: Hsla) -> Stateful<Div> {
    let id = id.into();
    div()
        .debug_selector(|| id.to_string())
        .id(id)
        .size(px(34.))
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .rounded_full()
        .cursor_pointer()
        .tab_index(0)
        .focus_visible(ring)
        .hover(move |s| s.bg(hover))
        .child(icon(name, MUTED, size))
}

/// The track and knob of a switch. The knob slides when `on` changes.
#[derive(IntoElement)]
pub struct Switch {
    id: ElementId,
    on: bool,
}
pub fn switch(id: impl Into<ElementId>, on: bool) -> Switch {
    Switch { id: id.into(), on }
}
impl RenderOnce for Switch {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        const TIME: Duration = Duration::from_millis(150);
        let on = self.on;
        let state = window.use_keyed_state(self.id, cx, |_, _| (on, None::<Instant>));
        let since = state.update(cx, |state, _| {
            if state.0 != on {
                *state = (on, Some(Instant::now()));
            }
            state.1.map(|at| at.elapsed()).filter(|time| *time < TIME)
        });
        let moved = since.map_or(1., |time| time.as_secs_f32() / TIME.as_secs_f32());
        if since.is_some() {
            window.request_animation_frame();
        }
        let eased = 1. - (1. - moved) * (1. - moved);
        let at = if on { eased } else { 1. - eased };
        div()
            .w(px(38.))
            .h(px(22.))
            .flex_shrink_0()
            .p(px(3.))
            .rounded_full()
            .bg(rgb(if on { RUST } else { OFF }))
            .child(div().ml(px(16. * at)).size(px(16.)).rounded_full().bg(rgb(if on { KNOB_ON } else { KNOB_OFF })))
    }
}
/// A switch with On or Off next to it, all of which can be pressed.
pub fn switch_button(id: impl Into<SharedString>, on: bool, locked: bool) -> Stateful<Div> {
    let id: SharedString = id.into();
    let selector = id.to_string();
    div()
        .debug_selector(move || selector)
        .id(id.clone())
        .h(px(38.))
        .min_w(px(77.))
        .px(px(6.))
        .mx(px(-6.))
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_end()
        .gap(px(10.))
        .rounded_full()
        .text_size(px(14.))
        .font_weight(FontWeight::MEDIUM)
        .text_color(rgb(if on { RUST } else { MUTED }))
        .child(if on { "On" } else { "Off" })
        .child(switch(SharedString::from(format!("{id}-knob")), on))
        .when(locked, |b| b.opacity(0.45).cursor_default())
        .when(!locked, |b| b.cursor_pointer().tab_index(0).focus_visible(ring))
}

/// The box around a search field. Pressing anywhere in it starts typing.
pub fn search(field: &Entity<TextField>, slash: bool, window: &Window, cx: &App) -> Stateful<Div> {
    let focus = field.read(cx).focus.clone();
    let typing = focus.is_focused(window);
    let empty = field.read(cx).text.is_empty();
    div()
        .id("search-box")
        .debug_selector(|| "search-box".into())
        .h(px(40.))
        .px(px(18.))
        .min_w_0()
        .flex()
        .items_center()
        .gap(px(12.))
        .rounded_full()
        .border_1()
        .border_color(rgb(if typing { RUST } else { RULE }))
        .text_size(px(15.))
        .line_height(px(22.))
        .cursor_text()
        .on_mouse_down(MouseButton::Left, move |_, window, cx| {
            if !focus.is_focused(window) {
                focus.focus(window, cx);
            }
            // The page behind the box would take the keyboard back.
            window.prevent_default();
        })
        .child(icon("search", MUTED, 18.))
        .child(div().flex_1().min_w_0().child(field.clone()))
        .when(slash && !typing && empty, |d| {
            d.child(
                div()
                    .flex_shrink_0()
                    .px(px(7.))
                    .rounded(px(4.))
                    .border_1()
                    .border_color(hairline())
                    .font_family(MONO)
                    .text_size(px(13.))
                    .line_height(px(17.))
                    .text_color(rgb(MUTED))
                    .child("/"),
            )
        })
}

/// The track that holds `segment`s, of which one is picked.
pub fn segments() -> Div {
    div().flex().flex_shrink_0().p(px(3.)).gap(px(1.)).rounded_full().bg(rgb(INSET))
}
pub fn segment(id: impl Into<ElementId>, selected: bool) -> Stateful<Div> {
    let id = id.into();
    div()
        .debug_selector(|| id.to_string())
        .id(id)
        .h(px(34.))
        .px(px(14.))
        .flex()
        .items_center()
        .justify_center()
        .gap(px(8.))
        .rounded_full()
        .whitespace_nowrap()
        .cursor_pointer()
        .text_size(px(14.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(rgb(if selected { ON_SELECTED } else { MUTED }))
        .tab_index(0)
        .focus_visible(ring)
        .when(selected, |d| d.bg(rgb(INK)))
        .when(!selected, |d| d.hover(|s| s.bg(wash())))
}

/// The first row of a page: its name, and how much of it is shown. Add the page's buttons.
pub fn heading(title: impl Into<SharedString>, count: Option<String>) -> Div {
    div()
        .h(px(93.))
        .flex_shrink_0()
        .flex()
        .items_center()
        .gap(px(14.))
        .child(
            div()
                .min_w_0()
                .truncate()
                .text_size(px(34.))
                .line_height(px(42.))
                .font_weight(FontWeight::BOLD)
                .child(title.into()),
        )
        .children(count.map(|count| {
            div().flex_shrink_0().text_size(px(13.)).font_weight(FontWeight::MEDIUM).text_color(rgb(MUTED)).child(count)
        }))
        .child(div().flex_1())
}
/// Small capitals above a group.
pub fn caption(text: impl Into<SharedString>) -> Div {
    div()
        .font_family(MONO)
        .text_size(px(12.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(rgb(MUTED))
        .child(text.into())
}
/// A line that tells why something is not possible now.
pub fn notice(name: &'static str, text: impl Into<SharedString>) -> Div {
    div()
        .flex_shrink_0()
        .flex()
        .items_center()
        .gap(px(10.))
        .px(px(16.))
        .py(px(9.))
        .rounded(px(13.))
        .bg(rgb(WARN_FILL))
        .text_size(px(13.))
        .line_height(px(19.))
        .text_color(rgb(WARN))
        .child(icon(name, WARN, 16.))
        .child(div().min_w_0().child(text.into()))
}
/// How far something is, as a bar.
pub fn bar(part: f32, height: f32) -> Div {
    div()
        .w_full()
        .h(px(height))
        .rounded_full()
        .bg(alpha(INK, 0.13))
        .child(div().h_full().w(gpui::relative(part.clamp(0., 1.))).rounded_full().bg(rgb(RUST)))
}
/// A box for a number or a word.
pub fn input() -> Div {
    div()
        .h(px(37.))
        .px(px(9.))
        .flex()
        .items_center()
        .rounded(px(9.))
        .border_1()
        .border_color(rgb(INPUT_EDGE))
        .bg(rgb(INPUT))
        .text_size(px(14.))
        .text_color(rgb(0x373531))
}
/// The empty state of a list, with a way out of it.
pub fn nothing(text: impl Into<SharedString>, way_out: Option<AnyElement>) -> Div {
    div()
        .p(px(40.))
        .flex()
        .flex_col()
        .items_center()
        .gap(px(16.))
        .text_size(px(15.))
        .text_color(rgb(MUTED))
        .child(text.into())
        .children(way_out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_mod_has_an_icon_that_exists() {
        let assets = crate::launcher_assets::LauncherAssets::new(std::path::Path::new("."));
        let mods = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../release/modules");
        for entry in std::fs::read_dir(mods).unwrap() {
            let id = entry.unwrap().file_name().into_string().unwrap();
            let path = format!("slate/{}.svg", mod_icon(&id));
            assert!(gpui::AssetSource::load(&assets, &path).unwrap().is_some(), "{id}: {path}");
        }
    }
}
