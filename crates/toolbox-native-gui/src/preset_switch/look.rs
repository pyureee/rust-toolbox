//! Colors, icons and buttons, as in the original's `style.css` and `common.js`.
use crate::overlay::Pictures;
use gpui::{prelude::*, *};
use serde_json::Value;
use std::{fmt::Write, time::Duration};
use toolbox_native::preset_switch::{
    options::{number, on, word},
    svg, Preset,
};

#[derive(Clone, Copy)]
pub struct Theme {
    pub bg: u32,
    pub bg2: u32,
    pub bg3: u32,
    pub line: u32,
    pub text: u32,
    pub muted: u32,
    pub accent: u32,
    pub gold: u32,
    pub bar: (u32, u32),
    pub tile: u32,
    pub ok: u32,
    pub bad: u32,
    pub warn: u32,
}
/// Name, the color of its dot, and its own name.
pub const THEMES: [(&str, u32, &str); 5] = [
    ("tera", 0x4fb3ff, "TERA"),
    ("graphite", 0x7aa7ff, "Графит"),
    ("crimson", 0xff6b81, "Багровая"),
    ("emerald", 0x4fd6a0, "Изумруд"),
    ("light", 0xeef2f7, "Светлая"),
];
impl Theme {
    pub fn of(data: &Value) -> Self {
        let make = |[bg, bg2, bg3, line, text, muted, accent, gold, bar1, bar2, tile]: [u32; 11]| Self {
            bg, bg2, bg3, line, text, muted, accent, gold, bar: (bar1, bar2), tile, ok: 0x5fd38d, bad: 0xff7a6b, warn: 0xf0b35a,
        };
        match word(data, "gui.theme") {
            "graphite" => make([0x141518, 0x1c1e22, 0x26292f, 0x353941, 0xe4e6ea, 0x8d939e, 0x7aa7ff, 0xe6c069, 0x202227, 0x18191d, 0x26292f]),
            "crimson" => make([0x170d10, 0x221318, 0x2f1a21, 0x4a2632, 0xf0dfe3, 0xa8858f, 0xff6b81, 0xf0b35a, 0x2a161c, 0x1d0f13, 0x2f1a21]),
            "emerald" => make([0x0b1613, 0x11211c, 0x182e27, 0x244a3e, 0xdbf0e8, 0x7fa496, 0x4fd6a0, 0xe0c45a, 0x13261f, 0x0e1c17, 0x182e27]),
            "light" => Self {
                ok: 0x1f9d55,
                bad: 0xd64535,
                warn: 0xb77400,
                ..make([0xeef2f7, 0xffffff, 0xe3e9f2, 0xc9d3e0, 0x1d2a3a, 0x66758a, 0x2b7de0, 0xb9861c, 0xffffff, 0xe8edf4, 0xe3e9f2])
            },
            _ => make([0x0d1726, 0x13213a, 0x1a2d4d, 0x26406a, 0xdce6f5, 0x8397b8, 0x4fb3ff, 0xe0b44c, 0x182b4a, 0x111f36, 0x1a2d4d]),
        }
    }
}
/// A length of the original's page. The window's zoom changes it.
pub fn u(length: f32) -> Rems {
    rems(length / 16.)
}
pub fn see_through(color: u32, alpha: f32) -> Rgba {
    Rgba { a: alpha, ..rgb(color) }
}
/// `#rrggbb`, or nothing for an empty text.
pub fn color(text: &str) -> Option<u32> {
    u32::from_str_radix(text.strip_prefix('#').filter(|digits| digits.len() == 6)?, 16).ok()
}
pub fn zoom(data: &Value) -> f32 {
    (number(data, "gui.zoom") / 100.).clamp(0.5, 3.)
}

/// What a round drawing on the buttons of the windows looks like: the shapes of a 24 by 24 picture.
pub mod glyph {
    pub const SHIELD: &str = "shield";
    pub const BAR: &str = r#"<rect x="3" y="8" width="5" height="8" rx="1.5"/><rect x="9.5" y="8" width="5" height="8" rx="1.5"/><rect x="16" y="8" width="5" height="8" rx="1.5"/>"#;
    pub const PIN: &str = r#"<path d="M15 3l6 6-3 1-4 4 1 5-2 2-4-4-5 5-1-1 5-5-4-4 2-2 5 1 4-4z"/>"#;
    pub const MINIMIZE: &str = r#"<path d="M5 18h14"/>"#;
    pub const CLOSE: &str = r#"<path d="M6 6l12 12M18 6L6 18"/>"#;
    pub const PRESETS: &str = r#"<path d="M12 3l9 5-9 5-9-5 9-5z"/><path d="M3 13l9 5 9-5"/>"#;
    pub const LOOK: &str = r#"<path d="M12 3a9 9 0 1 0 0 18c1 0 1.6-.7 1.6-1.6 0-1-.9-1.4-.9-2.4 0-.9.7-1.5 1.6-1.5H17a4 4 0 0 0 4-4C21 7 17 3 12 3z"/><circle cx="7.5" cy="11" r="1"/><circle cx="10" cy="7" r="1"/><circle cx="15" cy="7.5" r="1"/>"#;
    pub const WINDOW: &str = r#"<rect x="3" y="4.5" width="18" height="15" rx="2"/><path d="M3 9h18"/>"#;
    pub const SWITCH: &str = r#"<path d="M4 8h14l-3.5-3.5M20 16H6l3.5 3.5"/>"#;
    pub const NOTIFY: &str = r#"<path d="M6 16v-5a6 6 0 0 1 12 0v5l2 2H4z"/><path d="M10 20.5a2 2 0 0 0 4 0"/>"#;
    pub const DATA: &str = r#"<ellipse cx="12" cy="6" rx="8" ry="3"/><path d="M4 6v12c0 1.7 3.6 3 8 3s8-1.3 8-3V6M4 12c0 1.7 3.6 3 8 3s8-1.3 8-3"/>"#;
    pub const BACK: &str = r#"<path d="M19 12H5M11 6l-6 6 6 6"/>"#;
    pub const PENCIL: &str = r#"<path d="M4 20h4L19 9l-4-4L4 16v4z"/><path d="M13.5 6.5l4 4"/>"#;
    pub const COPY: &str = r#"<rect x="8" y="8" width="12" height="12" rx="2"/><path d="M16 8V6a2 2 0 0 0-2-2H6a2 2 0 0 0-2 2v8a2 2 0 0 0 2 2h2"/>"#;
    pub const EXPORT: &str = r#"<path d="M12 4v11M7 10l5 5 5-5M5 20h14"/>"#;
    pub const GEAR: &str = r#"<circle cx="12" cy="12" r="3"/><path d="M12 2v3M12 19v3M2 12h3M19 12h3M4.9 4.9l2.1 2.1M17 17l2.1 2.1M4.9 19.1L7 17M17 7l2.1-2.1"/>"#;
    pub const LOCKED: &str = r#"<rect x="5" y="11" width="14" height="10" rx="2"/><path d="M8 11V7a4 4 0 0 1 8 0v4"/>"#;
    pub const UNLOCKED: &str = r#"<rect x="5" y="11" width="14" height="10" rx="2"/><path d="M8 11V7a4 4 0 0 1 8 0"/>"#;
}

/// A shadow all around, `spread` being how far it reaches.
#[derive(Clone, Copy, Debug)]
pub struct Glow {
    pub color: u32,
    pub spread: f32,
    pub alpha: f32,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Shadow {
    None,
    /// For an icon on a tile, and for one right over the game.
    Light,
    Strong,
}
/// A round-cornered button with an icon.
#[derive(Clone, Debug)]
pub struct Tile {
    pub size: f32,
    pub radius: f32,
    /// Color and alpha, in the middle and at the edge.
    pub back: Option<[(u32, f32); 2]>,
    pub border: Option<u32>,
    pub border_width: f32,
    pub glow: Option<Glow>,
    pub icon_size: f32,
    pub icon_glow: Option<Glow>,
    pub shadow: Shadow,
}
impl Tile {
    /// Room for the glow.
    const AROUND: f32 = 24.;

    fn svg(&self, icon: &str) -> String {
        let (s, a) = (self.size, Self::AROUND);
        let all = s + 2. * a;
        let mut svg = format!(r#"<svg xmlns="http://www.w3.org/2000/svg" width="{all}" height="{all}" viewBox="-{a} -{a} {all} {all}">"#);
        let r = self.radius.min(s / 2.);
        if let Some(glow) = self.glow {
            // Like a box shadow it ends at the tile, which can be see-through.
            let _ = write!(
                svg,
                r##"<filter id="ps-g" x="-1" y="-1" width="3" height="3" color-interpolation-filters="sRGB"><feGaussianBlur stdDeviation="{}"/></filter><mask id="ps-m" maskUnits="userSpaceOnUse" x="-{a}" y="-{a}" width="{all}" height="{all}"><rect x="-{a}" y="-{a}" width="{all}" height="{all}" fill="#fff"/><rect width="{s}" height="{s}" rx="{r}" fill="#000"/></mask><g mask="url(#ps-m)"><rect width="{s}" height="{s}" rx="{r}" fill="#{:06x}" fill-opacity="{}" filter="url(#ps-g)"/></g>"##,
                glow.spread / 2., glow.color, glow.alpha
            );
        }
        if let Some([(inner, inner_alpha), (outer, outer_alpha)]) = self.back {
            let _ = write!(
                svg,
                r##"<radialGradient id="ps-b" cx=".5" cy=".35" r=".82"><stop offset="0" stop-color="#{inner:06x}" stop-opacity="{inner_alpha}"/><stop offset="1" stop-color="#{outer:06x}" stop-opacity="{outer_alpha}"/></radialGradient><rect width="{s}" height="{s}" rx="{r}" fill="url(#ps-b)"/>"##
            );
        }
        if let Some(color) = self.border {
            let w = self.border_width;
            let _ = write!(
                svg,
                r##"<rect x="{0}" y="{0}" width="{1}" height="{1}" rx="{2}" fill="none" stroke="#{color:06x}" stroke-width="{w}"/>"##,
                w / 2., s - w, (r - w / 2.).max(0.)
            );
        }
        let mut shadows = String::new();
        if let Some(glow) = self.icon_glow {
            let _ = write!(shadows, r##"<feDropShadow dx="0" dy="0" stdDeviation="{}" flood-color="#{:06x}" flood-opacity="{}"/>"##, glow.spread, glow.color, glow.alpha);
        }
        shadows.push_str(match self.shadow {
            Shadow::None => "",
            Shadow::Light => r#"<feDropShadow dx="0" dy="1" stdDeviation="1.5" flood-opacity=".7"/>"#,
            Shadow::Strong => r#"<feDropShadow dx="0" dy="1" stdDeviation="2" flood-opacity=".85"/><feDropShadow dx="0" dy="0" stdDeviation="1" flood-opacity=".6"/>"#,
        });
        let filter = !shadows.is_empty();
        if filter {
            let _ = write!(svg, r#"<filter id="ps-i" filterUnits="userSpaceOnUse" x="-{a}" y="-{a}" width="{all}" height="{all}" color-interpolation-filters="sRGB">{shadows}</filter><g filter="url(#ps-i)">"#);
        }
        let (at, size) = ((s - self.icon_size) / 2., self.icon_size);
        svg.push_str(&icon.replacen("<svg ", &format!(r#"<svg x="{at}" y="{at}" width="{size}" height="{size}" "#), 1));
        if filter {
            svg.push_str("</g>");
        }
        svg + "</svg>"
    }
    /// The tile, drawn past its edges where it glows. `pressed` makes it a bit smaller.
    pub fn draw(&self, icon: &Icon, pressed: bool, pictures: &mut Pictures, window: &Window, cx: &App) -> Div {
        let scale = f32::from(window.rem_size()) / 16. * window.scale_factor();
        let picture = pictures.get(format!("{self:?}{}", icon.key), scale, || self.svg(&icon.svg()), cx);
        let shrink = if pressed { 0.94 } else { 1. };
        let all = (self.size + 2. * Self::AROUND) * shrink;
        let out = (self.size - all) / 2.;
        div()
            .relative()
            .flex_none()
            .size(u(self.size))
            .children(picture.map(|picture| img(picture).absolute().left(u(out)).top(u(out)).size(u(all))))
    }
}
/// A preset's icon in one color.
pub struct Icon<'a> {
    id: &'a str,
    custom: &'a Value,
    color: String,
    key: String,
}
impl<'a> Icon<'a> {
    pub fn new(id: &'a str, data: &'a Value, color: impl Into<String>) -> Self {
        let (custom, color) = (&data["customIcons"], color.into());
        // An uploaded icon never changes, except for whether it takes the color.
        let key = format!("{id} {color} {}", custom[id]["tint"]);
        Self { id, custom, color, key }
    }
    fn svg(&self) -> String {
        svg::picture(self.id, self.custom, &self.color)
    }
    /// Just the icon.
    pub fn draw(&self, size: f32, pictures: &mut Pictures, window: &Window, cx: &App) -> Div {
        let scale = f32::from(window.rem_size()) / 16. * window.scale_factor();
        let sized = || self.svg().replacen("<svg ", &format!(r#"<svg width="{size}" height="{size}" "#), 1);
        let picture = pictures.get(format!("{size} {}", self.key), scale, sized, cx);
        div().flex_none().size(u(size)).children(picture.map(|picture| img(picture).size_full()))
    }
}
/// One of the drawings in `glyph`.
pub fn draw_glyph(shapes: &'static str, color: u32, size: f32, pictures: &mut Pictures, window: &Window, cx: &App) -> Div {
    let color = format!("#{color:06x}");
    if shapes == glyph::SHIELD {
        return Icon::new(shapes, &Value::Null, color).draw(size, pictures, window, cx);
    }
    let scale = f32::from(window.rem_size()) / 16. * window.scale_factor();
    let picture = pictures.get(format!("{size} {color} {shapes}"), scale, || {
        format!(r#"<svg xmlns="http://www.w3.org/2000/svg" width="{size}" height="{size}" viewBox="0 0 24 24" fill="none" stroke="{color}" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round">{shapes}</svg>"#)
    }, cx);
    div().flex_none().size(u(size)).children(picture.map(|picture| img(picture).size_full()))
}
/// The color of a preset's icon if the look doesn't say otherwise.
pub fn icon_color(preset: &Preset) -> &str {
    if preset.color.is_empty() { svg::default_color(&preset.icon) } else { &preset.color }
}

/// How the mouse and the game change a button.
#[derive(Clone, Copy, Default)]
pub struct State {
    pub hovered: bool,
    pub pressed: bool,
    pub blocked: bool,
    pub busy: bool,
    /// Right over the game, without the bar's background.
    pub see_through: bool,
}
/// How every button on the bar looks, as set on the page "Button look".
pub fn tile(data: &Value, theme: &Theme, active: bool, hovered: bool) -> Tile {
    let own = |key: &str| color(word(data, key));
    let width = |key: &str| number(data, key).max(1.);
    let (plain_back, size) = (on(data, "gui.buttonBg"), number(data, "gui.iconSize").max(8.));
    let (back, border) = if active {
        (on(data, "gui.activeButtonBg"), on(data, "gui.activeButtonBorder"))
    } else {
        (plain_back, on(data, "gui.buttonBorder"))
    };
    let (back_color, opacity, border_color, border_width) = if active {
        (own("gui.activeBgColor"), number(data, "gui.activeBgOpacity"), own("gui.activeBorderColor").unwrap_or(theme.gold), width("gui.activeBorderWidth"))
    } else {
        let line = own("gui.borderColor").unwrap_or(theme.line);
        (own("gui.buttonBgColor"), number(data, "gui.buttonBgOpacity"), if hovered { theme.accent } else { line }, width("gui.borderWidth"))
    };
    let (back_color, alpha) = (back_color.unwrap_or(theme.tile), (opacity / 100.).clamp(0., 1.));
    let bare = !back && !border;
    let shines = if active {
        on(data, "gui.activeGlow")
    } else {
        match word(data, "gui.normalGlow") {
            "off" => false,
            "always" => true,
            _ => hovered,
        }
    };
    let glow_color = if active { own("gui.activeGlowColor").unwrap_or(theme.gold) } else { own("gui.glowColor").unwrap_or(theme.accent) };
    let glow = |on: bool, [normal, chosen]: [(f32, f32); 2]| {
        let (spread, alpha) = if active { chosen } else { normal };
        (shines && on).then_some(Glow { color: glow_color, spread, alpha })
    };
    let padding = number(data, "gui.iconPadding");
    let inside = size - 2. * border_width;
    let icon_size = if padding >= 0. {
        inside - 2. * padding
    } else {
        inside * if plain_back { 0.62 } else { 0.84 }
    };
    Tile {
        size,
        radius: number(data, "gui.radius"),
        back: back.then_some([(back_color, alpha), (back_color, alpha * 0.75)]),
        border: border.then_some(border_color),
        border_width,
        glow: glow(!bare, [(11., 0.7), (9., 0.6)]),
        icon_size: icon_size.max(1.),
        icon_glow: glow(bare, [(5., 0.9), (6., 0.95)]),
        shadow: match (on(data, "gui.iconShadow"), plain_back) {
            (false, _) => Shadow::None,
            (true, true) => Shadow::Light,
            (true, false) => Shadow::Strong,
        },
    }
}
/// Fades something to `low` and back, once a second.
pub fn pulse(id: impl Into<ElementId>, from: f32, content: Div) -> AnyElement {
    let beat = Animation::new(Duration::from_secs(1)).repeat();
    content
        .with_animation(id, beat, move |content, part| {
            let there = 1. - (part * 2. - 1.).abs();
            content.opacity(from + (0.45 - from) * there)
        })
        .into_any_element()
}
/// Text with a dark shadow, to read it over the game.
pub fn shaded(text: SharedString) -> Div {
    let copy = |x: f32, y: f32, alpha: f32| {
        div().absolute().left(u(x)).top(u(y)).w_full().truncate().text_color(see_through(0, alpha)).child(text.clone())
    };
    div()
        .relative()
        .child(copy(-1., 0., 0.45))
        .child(copy(1., 0., 0.45))
        .child(copy(0., -1., 0.35))
        .child(copy(0., 2., 0.45))
        .child(copy(0., 1., 0.9))
        .child(div().relative().truncate().child(text))
}
/// A button of the bar with its label.
pub fn bar_button(preset: &Preset, data: &Value, state: State, pictures: &mut Pictures, window: &Window, cx: &App) -> Div {
    let theme = Theme::of(data);
    let tile = tile(data, &theme, preset.active, state.hovered);
    let own = word(data, if preset.active { "gui.activeIconColor" } else { "gui.iconColor" });
    let icon = Icon::new(&preset.icon, data, if own.is_empty() { icon_color(preset) } else { own });
    let picture = tile.draw(&icon, state.pressed, pictures, window, cx);
    let opacity = if preset.unsaved {
        0.45
    } else if state.blocked {
        0.5
    } else {
        1.
    };
    let picture = if state.busy {
        pulse(SharedString::from(format!("busy {}", preset.name)), opacity, picture)
    } else {
        picture.opacity(opacity).into_any_element()
    };
    let label = on(data, "gui.labels").then(|| {
        let ink = if preset.active {
            color(word(data, "gui.activeBorderColor")).unwrap_or(theme.gold)
        } else if state.see_through {
            0xe8eef8
        } else {
            theme.muted
        };
        let name = SharedString::from(preset.name.clone());
        let text = if state.see_through || !on(data, "gui.buttonBg") { shaded(name) } else { div().truncate().child(name) };
        text.text_size(u(11.)).max_w(u(tile.size + 16.)).text_color(rgb(ink))
    });
    div().flex().flex_col().items_center().gap(u(3.)).child(picture).children(label)
}
/// The bar's buttons side by side or below each other.
pub fn row_of_buttons(data: &Value) -> Div {
    let row = div().flex().gap(u(8.)).items_start();
    if word(data, "gui.layout") == "column" { row.flex_col().items_center() } else { row }
}
