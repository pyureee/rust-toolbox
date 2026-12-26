//! "Slate", the look of the launcher: a light or warm-dark workspace beside a charcoal sidebar.
//! These are its colors and the controls every page shares. The windows over the game,
//! Shinra Meter and TCC keep their own looks.
use crate::text_field::TextField;
use gpui::{
    div, point, prelude::*, px, rgb, rgba, svg, AnyElement, App, BoxShadow, Div, ElementId, Entity,
    FontWeight, Hsla, MouseButton, SharedString, Stateful, StyleRefinement, Svg, Window,
};
use std::{
    cell::Cell,
    time::{Duration, Instant},
};

#[derive(Clone, Copy)]
pub struct Tokens {
    /// The main surface, and the panel beside My Mods.
    pub ivory: u32,
    pub parchment: u32,
    /// The left card of Macro Maker.
    pub panel: u32,
    pub panel_edge: u32,
    /// Cards that stand out from the page.
    pub raised: u32,
    pub raised_edge: u32,
    /// Circular icon wells on Get Mods and Settings.
    pub well: u32,
    pub input: u32,
    pub input_edge: u32,
    pub input_ink: u32,
    /// The track of segments, and the head and foot of tables.
    pub inset: u32,
    pub bar: u32,
    pub ink: u32,
    pub muted: u32,
    /// Longer text on parchment.
    pub copy: u32,
    pub primary: u32,
    pub primary_hover: u32,
    pub on_primary: u32,
    pub on_selected: u32,
    /// Edges of the top row, search boxes and outlined buttons.
    pub rule: u32,
    /// The selected row of My Mods, its icon and its text.
    pub peach: u32,
    pub peach_well: u32,
    pub peach_edge: u32,
    pub peach_ink: u32,
    /// The one accent: what is on, and links.
    pub rust: u32,
    pub off: u32,
    pub knob_off: u32,
    pub knob_on: u32,
    pub good: u32,
    pub installed: u32,
    /// The icon of a mod that can be installed.
    pub offer_well: u32,
    pub offer_ink: u32,
    pub log: u32,
    pub log_edge: u32,
    pub log_time: u32,
    pub log_rule: u32,
    pub warn_fill: u32,
    pub warn: u32,
    pub bad_fill: u32,
    pub bad: u32,
    pub key: u32,
    pub key_edge: u32,
    /// Behind a dialog.
    pub scrim: u32,
    hairline_alpha: f32,
    wash_alpha: f32,
}

const LIGHT: Tokens = Tokens {
    ivory: 0xeae8e2,
    parchment: 0xe2dfd7,
    panel: 0xe1ded6,
    panel_edge: 0xcdc9bf,
    raised: 0xefede7,
    raised_edge: 0xcfcbc2,
    well: 0xe5e2da,
    input: 0xf0eee8,
    input_edge: 0xc9c6bc,
    input_ink: 0x373531,
    inset: 0xdfddd6,
    bar: 0xe0ddd5,
    ink: 0x272623,
    muted: 0x605d56,
    copy: 0x565249,
    primary: 0x292825,
    primary_hover: 0x48443f,
    on_primary: 0xf8f6f1,
    on_selected: 0xf1efe8,
    rule: 0xccc9c0,
    peach: 0xe8d2c6,
    peach_well: 0xefdbd0,
    peach_edge: 0xd4a893,
    peach_ink: 0x92321d,
    rust: 0xaa3423,
    off: 0xaaa69d,
    knob_off: 0xf4f1ea,
    knob_on: 0xf5f2e9,
    good: 0x49684f,
    installed: 0x52634e,
    offer_well: 0xebd8cc,
    offer_ink: 0xa0361d,
    log: 0xedece6,
    log_edge: 0xcbc8c0,
    log_time: 0x716c61,
    log_rule: 0xdcd9d0,
    warn_fill: 0xefe5d1,
    warn: 0x805012,
    bad_fill: 0xeed9cf,
    bad: 0x972e1a,
    key: 0xf4f1eb,
    key_edge: 0xc8c4bb,
    scrim: 0x1d1b1766,
    hairline_alpha: 0.11,
    wash_alpha: 0.05,
};

const DARK: Tokens = Tokens {
    ivory: 0x1b1a18,
    parchment: 0x22201d,
    panel: 0x211f1c,
    panel_edge: 0x37342f,
    raised: 0x252320,
    raised_edge: 0x3a3731,
    well: 0x2f2c28,
    input: 0x181715,
    input_edge: 0x423e38,
    input_ink: 0xedeae3,
    inset: 0x292723,
    bar: 0x2b2925,
    ink: 0xedeae3,
    muted: 0xa6a197,
    copy: 0xc2bdb3,
    primary: 0xeae6de,
    primary_hover: 0xd5d0c7,
    on_primary: 0x1c1b19,
    on_selected: 0x1c1b19,
    rule: 0x38352f,
    peach: 0x3b261e,
    peach_well: 0x452b22,
    peach_edge: 0x7c4a38,
    peach_ink: 0xf2a58c,
    rust: 0xe06d53,
    off: 0x524e47,
    knob_off: 0xcbc6bd,
    knob_on: 0xfff8f2,
    good: 0x7db387,
    installed: 0x89ba92,
    offer_well: 0x3c2720,
    offer_ink: 0xf0977a,
    log: 0x161513,
    log_edge: 0x34312c,
    log_time: 0x969086,
    log_rule: 0x282622,
    warn_fill: 0x352b18,
    warn: 0xe8be6b,
    bad_fill: 0x3b211c,
    bad: 0xf08c7a,
    key: 0x2c2a26,
    key_edge: 0x48443d,
    scrim: 0x0a090899,
    hairline_alpha: 0.12,
    wash_alpha: 0.08,
};

thread_local! {
    static DARK_MODE: Cell<bool> = const { Cell::new(false) };
}

pub fn set_dark(dark: bool) {
    DARK_MODE.with(|flag| flag.set(dark));
}
#[inline]
pub fn is_dark() -> bool {
    DARK_MODE.with(Cell::get)
}
#[inline]
pub fn tokens() -> &'static Tokens {
    if is_dark() { &DARK } else { &LIGHT }
}

pub const LAUNCH: u32 = 0xd04928;
pub const MONO: &str = "Consolas";

#[inline]
pub fn ivory() -> u32 { tokens().ivory }
#[inline]
pub fn parchment() -> u32 { tokens().parchment }
#[inline]
pub fn panel() -> u32 { tokens().panel }
#[inline]
pub fn panel_edge() -> u32 { tokens().panel_edge }
#[inline]
pub fn raised() -> u32 { tokens().raised }
#[inline]
pub fn raised_edge() -> u32 { tokens().raised_edge }
#[inline]
pub fn well() -> u32 { tokens().well }
#[inline]
pub fn input_bg() -> u32 { tokens().input }
#[inline]
pub fn input_edge() -> u32 { tokens().input_edge }
#[inline]
pub fn inset() -> u32 { tokens().inset }
#[inline]
pub fn bar_bg() -> u32 { tokens().bar }
#[inline]
pub fn ink() -> u32 { tokens().ink }
#[inline]
pub fn muted() -> u32 { tokens().muted }
#[inline]
pub fn copy() -> u32 { tokens().copy }
#[inline]
pub fn primary() -> u32 { tokens().primary }
#[inline]
pub fn primary_hover() -> u32 { tokens().primary_hover }
#[inline]
pub fn on_primary() -> u32 { tokens().on_primary }
#[inline]
pub fn on_selected() -> u32 { tokens().on_selected }
#[inline]
pub fn rule() -> u32 { tokens().rule }
#[inline]
pub fn peach() -> u32 { tokens().peach }
#[inline]
pub fn peach_well() -> u32 { tokens().peach_well }
#[inline]
pub fn peach_edge() -> u32 { tokens().peach_edge }
#[inline]
pub fn peach_ink() -> u32 { tokens().peach_ink }
#[inline]
pub fn rust() -> u32 { tokens().rust }
#[inline]
pub fn off() -> u32 { tokens().off }
#[inline]
pub fn knob_on() -> u32 { tokens().knob_on }
#[inline]
pub fn good() -> u32 { tokens().good }
#[inline]
pub fn installed() -> u32 { tokens().installed }
#[inline]
pub fn offer_well() -> u32 { tokens().offer_well }
#[inline]
pub fn offer_ink() -> u32 { tokens().offer_ink }
#[inline]
pub fn log() -> u32 { tokens().log }
#[inline]
pub fn log_edge() -> u32 { tokens().log_edge }
#[inline]
pub fn log_time() -> u32 { tokens().log_time }
#[inline]
pub fn log_rule() -> u32 { tokens().log_rule }
#[inline]
pub fn warn_fill() -> u32 { tokens().warn_fill }
#[inline]
pub fn warn() -> u32 { tokens().warn }
#[inline]
pub fn bad_fill() -> u32 { tokens().bad_fill }
#[inline]
pub fn bad() -> u32 { tokens().bad }
#[inline]
pub fn key() -> u32 { tokens().key }
#[inline]
pub fn key_edge() -> u32 { tokens().key_edge }
#[inline]
pub fn scrim() -> u32 { tokens().scrim }

pub fn alpha(color: u32, alpha: f32) -> Hsla {
    rgba(color << 8 | (alpha.clamp(0., 1.) * 255.).round() as u32).into()
}
/// The thin line between rows.
pub fn hairline() -> Hsla {
    let t = tokens();
    alpha(t.ink, t.hairline_alpha)
}
/// What the mouse is over.
pub fn wash() -> Hsla {
    let t = tokens();
    alpha(t.ink, t.wash_alpha)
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
    let t = tokens();
    let line = |color: u32, spread: f32| BoxShadow {
        color: rgb(color).into(),
        offset: point(px(0.), px(0.)),
        blur_radius: px(0.),
        spread_radius: px(spread),
        inset: false,
    };
    style.shadow(vec![line(t.ink, 4.), line(t.ivory, 2.)])
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// The main action.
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
    let t = tokens();
    let (ink, hover) = match kind {
        Kind::Primary => (t.on_primary, rgb(t.primary_hover).into()),
        Kind::Danger => (t.rust, alpha(t.rust, 0.12)),
        _ => (t.ink, wash()),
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
        .when(kind == Kind::Primary, |b| b.bg(rgb(t.primary)))
        .when(matches!(kind, Kind::Outline | Kind::Danger), |b| b.border_1().border_color(rgb(t.rule)))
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
        .child(icon(name, muted(), size))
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
        let t = tokens();
        div()
            .w(px(38.))
            .h(px(22.))
            .flex_shrink_0()
            .p(px(3.))
            .rounded_full()
            .bg(rgb(if on { t.rust } else { t.off }))
            .child(div().ml(px(16. * at)).size(px(16.)).rounded_full().bg(rgb(if on { t.knob_on } else { t.knob_off })))
    }
}
/// A switch with On or Off next to it, all of which can be pressed.
pub fn switch_button(id: impl Into<SharedString>, on: bool, locked: bool) -> Stateful<Div> {
    let id: SharedString = id.into();
    let selector = id.to_string();
    let t = tokens();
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
        .text_color(rgb(if on { t.rust } else { t.muted }))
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
    let t = tokens();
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
        .border_color(rgb(if typing { t.rust } else { t.rule }))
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
        .child(icon("search", t.muted, 18.))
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
                    .text_color(rgb(t.muted))
                    .child("/"),
            )
        })
}

/// The track that holds `segment`s, of which one is picked.
pub fn segments() -> Div {
    div().flex().flex_shrink_0().p(px(3.)).gap(px(1.)).rounded_full().bg(rgb(inset()))
}
pub fn segment(id: impl Into<ElementId>, selected: bool) -> Stateful<Div> {
    let id = id.into();
    let t = tokens();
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
        .text_color(rgb(if selected { t.on_selected } else { t.muted }))
        .tab_index(0)
        .focus_visible(ring)
        .when(selected, |d| d.bg(rgb(t.ink)))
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
            div().flex_shrink_0().text_size(px(13.)).font_weight(FontWeight::MEDIUM).text_color(rgb(muted())).child(count)
        }))
        .child(div().flex_1())
}
/// Small capitals above a group.
pub fn caption(text: impl Into<SharedString>) -> Div {
    div()
        .font_family(MONO)
        .text_size(px(12.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(rgb(muted()))
        .child(text.into())
}
/// A line that tells why something is not possible now.
pub fn notice(name: &'static str, text: impl Into<SharedString>) -> Div {
    let t = tokens();
    div()
        .flex_shrink_0()
        .flex()
        .items_center()
        .gap(px(10.))
        .px(px(16.))
        .py(px(9.))
        .rounded(px(13.))
        .bg(rgb(t.warn_fill))
        .text_size(px(13.))
        .line_height(px(19.))
        .text_color(rgb(t.warn))
        .child(icon(name, t.warn, 16.))
        .child(div().min_w_0().child(text.into()))
}
/// How far something is, as a bar.
pub fn bar(part: f32, height: f32) -> Div {
    let t = tokens();
    div()
        .w_full()
        .h(px(height))
        .rounded_full()
        .bg(alpha(t.ink, 0.13))
        .child(div().h_full().w(gpui::relative(part.clamp(0., 1.))).rounded_full().bg(rgb(t.rust)))
}
/// A box for a number or a word.
pub fn input() -> Div {
    let t = tokens();
    div()
        .h(px(37.))
        .px(px(9.))
        .flex()
        .items_center()
        .rounded(px(9.))
        .border_1()
        .border_color(rgb(t.input_edge))
        .bg(rgb(t.input))
        .text_size(px(14.))
        .text_color(rgb(t.input_ink))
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
        .text_color(rgb(muted()))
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

    #[test]
    fn dark_mode_switches_slate_palette_and_keeps_contrast() {
        set_dark(false);
        assert!(!is_dark());
        assert_eq!(ivory(), LIGHT.ivory);
        assert_eq!(ink(), LIGHT.ink);
        set_dark(true);
        assert!(is_dark());
        assert_eq!(ivory(), DARK.ivory);
        assert_eq!(ink(), DARK.ink);
        assert_ne!(ivory(), LIGHT.ivory);
        assert_ne!(ink(), LIGHT.ink);
        set_dark(false);
    }
}
