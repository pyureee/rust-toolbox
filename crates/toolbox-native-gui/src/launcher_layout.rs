// Native launcher shell (Direction B "launch deck", 2026-12-19): a thin title
// bar, a header with the large gear (it spins while running and holds its
// frame when stopped), status, ping, RAM, Shinra Meter and Start/Stop, then one
// row with the page tabs and that page's actions, and a flat glass body. The
// theme tint, transparency and gear logo are unchanged; rust orange is the
// single control accent.
use gpui::{
    AnyElement, FontWeight, MouseButton, Pixels, Point, canvas, img, linear_color_stop, linear_gradient,
    relative, svg,
};

#[derive(Clone, Copy)]
struct Palette {
    tint: u32,
    transparency: u8,
    bright: bool,
}
impl Palette {
    fn new(color: &str, transparency: u8) -> Self {
        let tint = u32::from_str_radix(color.trim_start_matches('#'), 16).unwrap_or(0);
        let brightness = (tint >> 16 & 255) as f32 * 0.2126
            + (tint >> 8 & 255) as f32 * 0.7152
            + (tint & 255) as f32 * 0.0722;
        Self {
            tint,
            transparency,
            bright: brightness > 155.,
        }
    }
    fn ink(self) -> u32 {
        if self.bright { 0x233243 } else { 0xf4f6f9 }
    }
    fn muted(self) -> u32 {
        if self.bright { 0x405369 } else { 0xced5df }
    }
    /// Secondary text such as versions, authors and hints.
    fn faint(self) -> u32 {
        if self.bright { 0x55667a } else { 0x9aa4b1 }
    }
    /// The one accent for controls: the launcher's rust orange.
    fn accent(self) -> u32 {
        if self.bright { 0xb34f21 } else { 0xf4a479 }
    }
    fn accent_hover(self) -> u32 {
        if self.bright { 0x9d411b } else { 0xffb78e }
    }
    fn accent_active(self) -> u32 {
        if self.bright { 0x853614 } else { 0xdf8858 }
    }
    fn on_accent(self) -> u32 {
        if self.bright { 0xffffff } else { 0x2b180d }
    }
    fn good(self) -> u32 {
        if self.bright { 0x127549 } else { 0x6cdda6 }
    }
    fn warn(self) -> u32 {
        if self.bright { 0x745903 } else { 0xefcb91 }
    }
    fn bad(self) -> u32 {
        if self.bright { 0xa93646 } else { 0xff9eaa }
    }
    fn edge(self) -> gpui::Hsla {
        tint_alpha(0xffffff, if self.bright { 0.50 } else { 0.24 })
    }
    fn soft_edge(self) -> gpui::Hsla {
        tint_alpha(
            if self.bright { 0x233243 } else { 0xeef5ff },
            if self.bright { 0.16 } else { 0.14 },
        )
    }
    fn alpha(self) -> f32 {
        1. - f32::from(self.transparency) / 100.
    }
    fn scale(self) -> f32 {
        self.alpha() / 0.64
    }
    // A paint highlight should not turn a selected black tint into gray.
    // Fade it back in across near-black colors rather than switching at #000000.
    fn sheen(self, alpha: f32) -> gpui::Hsla {
        let peak = ((self.tint >> 16) & 255)
            .max((self.tint >> 8) & 255)
            .max(self.tint & 255);
        tint_alpha(0xffffff, alpha * (peak as f32 / 48.).min(1.))
    }
    fn well(self) -> gpui::Background {
        let dark = ((self.tint >> 16 & 255).saturating_sub(14) << 16)
            | ((self.tint >> 8 & 255).saturating_sub(14) << 8)
            | (self.tint & 255).saturating_sub(14);
        linear_gradient(
            135.,
            linear_color_stop(tint_alpha(self.tint, 0.24 * self.scale()), 0.),
            linear_color_stop(tint_alpha(dark, 0.38 * self.scale()), 1.),
        )
        .into()
    }
}
fn tint_alpha(color: u32, alpha: f32) -> gpui::Hsla {
    rgba(color << 8 | (alpha.clamp(0., 1.) * 255.).round() as u32).into()
}
fn app_download(version: &str, transfer: Transfer) -> String {
    // All of it is here: it is checked and unpacked.
    let word = if transfer.total > 0 && transfer.percent().is_none() { "Preparing" } else { "Downloading" };
    format!("{word} version {version}")
}
fn icon(name: &'static str, color: u32, size: f32) -> gpui::Svg {
    svg()
        .path(format!("launcher/{name}.svg"))
        .size(px(size))
        .text_color(rgb(color))
        .flex_shrink_0()
}
#[cfg(feature = "memory-profile")]
fn quiet_button(
    id: impl Into<gpui::ElementId>,
    text: impl Into<SharedString>,
    p: Palette,
) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .cursor_pointer()
        .px(px(10.))
        .py(px(6.))
        .rounded(px(10.))
        .border_1()
        .border_color(p.soft_edge())
        .text_size(px(12.))
        .text_color(rgb(p.muted()))
        .hover(move |s| s.bg(tint_alpha(p.accent(), 0.13)).text_color(rgb(p.ink())))
        .child(text.into())
}
fn settings_rust(p: Palette) -> u32 {
    p.accent()
}

fn settings_action_frame(id: impl Into<gpui::ElementId>, p: Palette) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .focusable()
        .cursor_pointer()
        .flex_shrink_0()
        .h(px(36.))
        .px(px(12.))
        .flex()
        .items_center()
        .justify_center()
        .gap(px(7.))
        .rounded(px(8.))
        .border_1()
        .text_size(px(13.))
        .line_height(px(18.))
        .font_weight(FontWeight::SEMIBOLD)
        .focus_visible(move |s| s.border_color(rgb(p.ink())))
}

fn settings_action(id: impl Into<gpui::ElementId>, p: Palette) -> gpui::Stateful<gpui::Div> {
    let rust = settings_rust(p);
    settings_action_frame(id, p)
        .border_color(p.soft_edge())
        .bg(tint_alpha(p.ink(), 0.075))
        .text_color(rgb(p.ink()))
        .hover(move |s| s.bg(tint_alpha(rust, 0.17)).border_color(tint_alpha(rust, 0.65)))
        .active(move |s| s.bg(tint_alpha(rust, 0.26)))
}

fn bar(part: f32, height: f32, p: Palette) -> gpui::Div {
    div()
        .w_full()
        .h(px(height))
        .rounded_full()
        .bg(p.soft_edge())
        .child(div().h_full().w(relative(part)).rounded_full().bg(rgb(p.accent())))
}
/// What is downloaded, how much, how fast, and a bar below. `short` leaves out how much.
fn download_line(title: String, transfer: Transfer, short: bool, p: Palette) -> gpui::Div {
    let detail = |text: String| div().flex_shrink_0().text_color(rgb(p.muted())).child(text);
    div()
        .min_w_0()
        .flex()
        .flex_col()
        .justify_center()
        .gap(px(5.))
        .child(
            div()
                .w_full()
                .flex()
                .items_center()
                .gap(px(10.))
                .text_size(px(12.5))
                .line_height(px(18.))
                .child(div().flex_1().min_w_0().truncate().font_weight(FontWeight::SEMIBOLD).text_color(rgb(p.ink())).child(title))
                .when(transfer.percent().is_some(), |d| {
                    d.when(!short, |d| d.child(detail(store::amount(transfer))))
                        // As wide without a speed, so that nothing jumps.
                        .child(detail(transfer.speed.map(store::speed).unwrap_or_default()).min_w(px(66.)).flex().justify_end())
                }),
        )
        .child(bar(transfer.part(), 5., p))
}

/// A filled accent button for the one main action of a card.
fn primary_action(id: impl Into<gpui::ElementId>, p: Palette) -> gpui::Stateful<gpui::Div> {
    settings_action_frame(id, p)
        .px(px(16.))
        .bg(rgb(p.accent()))
        .border_color(tint_alpha(p.on_accent(), 0.10))
        .text_color(rgb(p.on_accent()))
        .hover(move |s| s.bg(rgb(p.accent_hover())))
        .active(move |s| s.bg(rgb(p.accent_active())))
}

fn icon_button(id: impl Into<gpui::ElementId>, name: &'static str, p: Palette) -> gpui::Stateful<gpui::Div> {
    icon_button_with_hover(id, name, p, tint_alpha(p.ink(), 0.08))
}

// GPUI allows one hover style per element, so a different hover is a parameter.
fn icon_button_with_hover(
    id: impl Into<gpui::ElementId>,
    name: &'static str,
    p: Palette,
    hover: gpui::Hsla,
) -> gpui::Stateful<gpui::Div> {
    let id = id.into();
    div()
        .debug_selector(|| id.to_string())
        .id(id.clone())
        .size(px(32.))
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(8.))
        .cursor_pointer()
        .hover(move |s| s.bg(hover))
        .child(icon(name, p.muted(), 16.))
}

/// The visual part of an on/off switch. Callers always pair it with On/Off text.
fn switch_track(p: Palette, on: bool, large: bool) -> gpui::Div {
    let (width, height, knob) = if large { (44., 24., 18.) } else { (36., 20., 14.) };
    div()
        .w(px(width))
        .h(px(height))
        .flex_shrink_0()
        .px(px((height - knob) / 2.))
        .flex()
        .items_center()
        .rounded_full()
        .when(on, |track| track.justify_end())
        .bg(if on { tint_alpha(p.accent(), 1.) } else { tint_alpha(p.muted(), 0.35) })
        .child(
            div()
                .size(px(knob))
                .rounded_full()
                .bg(rgb(if on { p.on_accent() } else { p.ink() })),
        )
}

/// Why something can't be changed while Toolbox runs.
fn running_note(text: &'static str, p: Palette) -> gpui::Div {
    div()
        .flex_shrink_0()
        .flex()
        .items_center()
        .gap(px(10.))
        .px(px(12.))
        .py(px(9.))
        .rounded(px(10.))
        .border_1()
        .border_color(tint_alpha(p.accent(), 0.4))
        .bg(tint_alpha(p.accent(), 0.1))
        .text_size(px(12.5))
        .child(icon("lock", p.accent(), 15.))
        .child(text)
}

fn segments(p: Palette) -> gpui::Div {
    div()
        .flex()
        .flex_shrink_0()
        .p(px(3.))
        .gap(px(2.))
        .rounded(px(10.))
        .border_1()
        .border_color(p.soft_edge())
        .bg(p.well())
}

fn segment(id: impl Into<gpui::ElementId>, selected: bool, ink: u32, p: Palette) -> gpui::Stateful<gpui::Div> {
    let id = id.into();
    div()
        .debug_selector(|| id.to_string())
        .id(id.clone())
        .h(px(30.))
        .px(px(12.))
        .flex()
        .items_center()
        .justify_center()
        .gap(px(6.))
        .rounded(px(7.))
        .cursor_pointer()
        .text_size(px(12.5))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(rgb(if selected { p.ink() } else { ink }))
        .when(selected, |d| d.bg(tint_alpha(p.accent(), 0.2)))
        .when(!selected, |d| d.hover(move |s| s.bg(tint_alpha(p.ink(), 0.06))))
}

fn field_label(label: &'static str, p: Palette) -> gpui::Div {
    div()
        .flex()
        .flex_col()
        .gap(px(6.))
        .text_size(px(12.))
        .text_color(rgb(p.muted()))
        .child(label)
}

fn input_box(p: Palette) -> gpui::Div {
    div()
        .h(px(36.))
        .px(px(10.))
        .flex()
        .items_center()
        .rounded(px(8.))
        .border_1()
        .border_color(p.edge())
        .bg(p.well())
        .text_size(px(13.5))
        .text_color(rgb(p.ink()))
}

fn search_box(p: Palette) -> gpui::Div {
    div()
        .flex_1()
        .min_w(px(220.))
        .h(px(38.))
        .px(px(12.))
        .flex()
        .items_center()
        .gap(px(10.))
        .rounded(px(10.))
        .border_1()
        .border_color(p.soft_edge())
        .bg(p.well())
        .text_size(px(13.5))
        .child(icon("search", p.faint(), 17.))
}

fn status_pill(label: &'static str, fill: u32, ink: u32, dot: u32) -> gpui::Stateful<gpui::Div> {
    div()
        .id("toolbox-status")
        .h(px(32.))
        .px(px(12.))
        .flex_shrink_0()
        .flex()
        .items_center()
        .gap(px(8.))
        .rounded_full()
        .bg(rgb(fill))
        .text_color(rgb(ink))
        .text_size(px(12.5))
        .font_weight(FontWeight::SEMIBOLD)
        .child(div().size(px(8.)).rounded_full().bg(rgb(dot)))
        .child(label)
}

fn ping_ink(p: Palette, sample: Option<u64>) -> u32 {
    match (sample, p.bright) {
        (None, _) => p.muted(),
        (Some(0..=99), false) => 0x6cdda6,
        (Some(100..=199), false) => 0xf6cf67,
        (Some(_), false) => 0xff8289,
        (Some(0..=99), true) => 0x127549,
        (Some(100..=199), true) => 0x745903,
        (Some(_), true) => 0xa93646,
    }
}
fn ping_badge(p: Palette, sample: Option<u64>) -> gpui::Stateful<gpui::Div> {
    let ink = ping_ink(p, sample);
    let mut bars = div().flex().items_end().gap(px(2.)).h(px(12.));
    for (index, height) in [4., 7., 10., 12.].into_iter().enumerate() {
        let alpha = if sample.is_none() && index == 3 { 0.35 } else { 1. };
        bars = bars.child(div().w(px(2.)).h(px(height)).rounded(px(1.)).bg(tint_alpha(ink, alpha)));
    }
    div()
        .id("live-ping")
        .h(px(32.))
        .px(px(11.))
        .flex_shrink_0()
        .flex()
        .items_center()
        .gap(px(7.))
        .rounded_full()
        .border_1()
        .border_color(p.soft_edge())
        .text_color(rgb(ink))
        .text_size(px(12.5))
        .font_weight(FontWeight::SEMIBOLD)
        .child(bars)
        .child(sample.map_or_else(|| "No ping".to_owned(), |v| format!("{v} ms")))
        .tooltip(crate::meter_tooltip::text("Ping to the game server while TERA is connected."))
}
/// A labeled figure in the header: a small caption above its pill.
fn hero_stat(label: &'static str, value: impl IntoElement, p: Palette) -> gpui::Div {
    div()
        .flex_shrink_0()
        .flex()
        .flex_col()
        .items_start()
        .gap(px(8.))
        .child(
            div()
                .text_size(px(10.5))
                .font_weight(FontWeight::BOLD)
                .text_color(rgb(p.faint()))
                .child(label),
        )
        .child(value)
}
fn tag_chip(tag: &'static str, p: Palette) -> gpui::Div {
    let (fill, ink) = match tag {
        "Preview" => (tint_alpha(p.accent(), 0.16), p.accent()),
        "Check config" | "Port pending" => (tint_alpha(p.warn(), 0.14), p.warn()),
        _ => (tint_alpha(p.muted(), 0.13), p.muted()),
    };
    div()
        .flex_shrink_0()
        .h(px(19.))
        .px(px(7.))
        .flex()
        .items_center()
        .rounded_full()
        .bg(fill)
        .text_size(px(10.5))
        .font_weight(FontWeight::BOLD)
        .text_color(rgb(ink))
        .child(tag)
}
/// Opens a folder directly in Explorer (inside the folder, rather than selecting it in its parent).
fn open_directory(path: &std::path::Path) {
    #[cfg(windows)]
    {
        let _ = std::process::Command::new("explorer.exe").arg(path).spawn();
    }
    #[cfg(not(windows))]
    {
        let _ = path;
    }
}
/// One full-width section of Settings: name and description on the left,
/// its controls on the right.
fn settings_band(
    title: &'static str,
    detail: Option<SharedString>,
    extra: Option<AnyElement>,
    controls: gpui::Div,
    last: bool,
    p: Palette,
) -> gpui::Div {
    div()
        .w_full()
        .flex()
        .items_start()
        .gap(px(40.))
        .px(px(24.))
        .py(px(14.))
        .when(!last, |d| d.border_b_1().border_color(tint_alpha(p.ink(), 0.07)))
        .child(
            div()
                .w(px(300.))
                .flex_shrink_0()
                .flex()
                .flex_col()
                .gap(px(3.))
                .child(div().text_size(px(15.5)).font_weight(FontWeight::SEMIBOLD).child(title))
                .when_some(detail, |d, detail| {
                    d.child(div().text_size(px(12.5)).text_color(rgb(p.faint())).child(detail))
                })
                .when_some(extra, |d, extra| d.child(div().pt(px(11.)).flex().child(extra))),
        )
        .child(controls.flex_1().min_w_0().flex().flex_col().gap(px(10.)))
}
fn log_row_text(entry: &toolbox_native::frontend::UiLog) -> String {
    let mut text = String::with_capacity(entry.level.len() + entry.message.len() + 3);
    text.push('[');
    text.push_str(&entry.level);
    text.push_str("] ");
    if entry.message.contains(['\r', '\n']) {
        text.extend(entry.message.chars().map(|ch| if matches!(ch, '\r' | '\n') { ' ' } else { ch }));
    } else {
        text.push_str(&entry.message);
    }
    text
}
fn log_prefixes(text: &str) -> impl Iterator<Item = (std::ops::Range<usize>, bool)> + '_ {
    let mut start = 0;
    std::iter::from_fn(move || {
        let rest = text.get(start..)?;
        let inside = rest.strip_prefix('[')?;
        let close = inside.find(']')?;
        let bracket = &inside[..close];
        // Treat only consecutive leading labels as prefixes, not brackets in prose.
        let end = start + close + 2;
        let range = start..end;
        start = end + text[end..].len() - text[end..].trim_start().len();
        let bytes = bracket.as_bytes();
        let timestamp = bytes.windows(5).any(|w| {
            w[0].is_ascii_digit() && w[1].is_ascii_digit() && w[2] == b':'
                && w[3].is_ascii_digit() && w[4].is_ascii_digit()
        });
        Some((range, timestamp))
    })
}
fn styled_log_ranges(
    text: &str,
    selected: Option<std::ops::Range<usize>>,
    muted: u32,
) -> Vec<(std::ops::Range<usize>, gpui::HighlightStyle)> {
    let prefixes: Vec<_> = log_prefixes(text).collect();
    let mut boundaries = vec![0, text.len()];
    boundaries.extend(prefixes.iter().flat_map(|(r, _)| [r.start, r.end]));
    if let Some(r) = &selected {
        boundaries.extend([r.start, r.end]);
    }
    boundaries.sort_unstable();
    boundaries.dedup();
    boundaries.windows(2).filter_map(|pair| {
        let range = pair[0]..pair[1];
        let prefix = prefixes.iter().find(|(r, _)| r.contains(&range.start));
        let highlighted = selected.as_ref().is_some_and(|r| r.contains(&range.start));
        (prefix.is_some() || highlighted).then(|| {
            let style = gpui::HighlightStyle {
                font_weight: prefix.map(|_| FontWeight::BOLD),
                color: if highlighted { Some(rgb(0x122338).into()) } else if prefix.is_some_and(|(_, timestamp)| *timestamp) { Some(rgb(muted).into()) } else { None },
                background_color: highlighted.then(|| rgb(0x9ecbff).into()),
                ..Default::default()
            };
            (range, style)
        })
    }).collect()
}
fn log_pointer(layout: &gpui::TextLayout, mut position: Point<Pixels>) -> Point<Pixels> {
    if let Some(origin) = layout.position_for_index(0) {
        position.y = origin.y + px(1.);
    }
    position
}
fn log_boundary(text: &str, index: usize) -> usize {
    let mut index = index.min(text.len());
    while !text.is_char_boundary(index) {
        index -= 1;
    }
    index
}
impl Launcher {
    fn search_logs(&mut self, reset: bool) {
        self.log_matches.clear();
        if !self.log_query.is_empty() {
            let needle = self.log_query.to_lowercase();
            let level = self.log_level;
            let mut scratch = crate::log_search::SearchScratch::default();
            for (row, entry) in self.state.logs.iter().enumerate() {
                if !level.shows(&entry.level) {
                    continue;
                }
                let message = log_row_text(entry);
                scratch.matches(&message, &needle, |range| self.log_matches.push((row, range)));
            }
        }
        if self.log_matches.capacity() > self.log_matches.len().saturating_mul(4).max(4096) {
            self.log_matches.shrink_to(1024);
        }
        if self.log_matches.is_empty() {
            self.current_match = None;
        } else {
            self.current_match = Some(if reset {
                0
            } else {
                self.current_match
                    .unwrap_or(0)
                    .min(self.log_matches.len() - 1)
            });
            if reset {
                self.follow_logs = false;
                let position = self.log_position(self.log_matches[0].0);
                self.log_scroll
                    .scroll_to_item(position, gpui::ScrollStrategy::Center);
            }
        }
    }
    fn next_log_match(&mut self, direction: isize) {
        if self.log_matches.is_empty() {
            return;
        }
        let count = self.log_matches.len();
        let next = (self.current_match.unwrap_or(0) as isize + direction).rem_euclid(count as isize)
            as usize;
        self.current_match = Some(next);
        self.follow_logs = false;
        let position = self.log_position(self.log_matches[next].0);
        self.log_scroll
            .scroll_to_item(position, gpui::ScrollStrategy::Center);
    }
    fn hide_log_search(&mut self) {
        self.search_visible = false;
        // A broad search can accumulate millions of ranges. Do not retain that
        // high-water allocation after the search is cleared.
        self.log_matches = Vec::new();
        self.current_match = None;
        self.follow_logs = true;
        let shown = self.visible_log_len(&self.state.logs);
        if shown > 0 {
            self.log_scroll
                .scroll_to_item(shown - 1, gpui::ScrollStrategy::Bottom);
        }
    }
    /// Ends a search and empties the always-visible search field.
    fn clear_log_search(&mut self, cx: &mut Context<Self>) {
        self.hide_log_search();
        if !self.log_query.is_empty() || !self.log_search.read(cx).text.is_empty() {
            self.log_query.clear();
            self.log_search
                .update(cx, |field, cx| field.set_text(String::new(), cx));
        }
    }
    /// Rows shown for the current level filter.
    fn visible_log_len(&self, logs: &[Arc<toolbox_native::frontend::UiLog>]) -> usize {
        if self.log_level == LogLevel::All {
            logs.len()
        } else {
            logs.iter().filter(|entry| self.log_level.shows(&entry.level)).count()
        }
    }
    /// Position in the filtered list of the log row `row`.
    fn log_position(&self, row: usize) -> usize {
        if self.log_level == LogLevel::All {
            row
        } else {
            self.state.logs[..row.min(self.state.logs.len())]
                .iter()
                .filter(|entry| self.log_level.shows(&entry.level))
                .count()
        }
    }
    fn toggle_mod(&mut self, id: &str) {
        self.expanded_mod = if self.expanded_mod.as_deref() == Some(id) {
            None
        } else {
            Some(id.to_owned())
        };
    }
    fn palette(&self) -> Palette {
        Palette::new(
            &self.state.theme_color,
            self.preview_transparency.unwrap_or(self.state.transparency),
        )
    }
    /// The launcher's colors for the menu that opens over the game.
    pub(crate) fn game_menu_look(theme_color: &str) -> crate::game_menu::Look {
        let p = Palette::new(theme_color, 0);
        // Black themes get the dark gray they have in the launcher.
        let back = if p.tint & 0xf0f0f0 == 0 { 0x14161a } else { p.tint };
        crate::game_menu::Look {
            back,
            panel: p.well(),
            edge: p.soft_edge(),
            ink: p.ink(),
            muted: p.muted(),
            accent: p.accent(),
        }
    }
    fn sync_colors(&mut self, cx: &mut Context<Self>) {
        let tint = self.palette().tint;
        for (input, value) in self.colors.iter().zip([
            format!("#{tint:06X}"),
            (tint >> 16 & 255).to_string(),
            (tint >> 8 & 255).to_string(),
            (tint & 255).to_string(),
        ]) {
            if input.read(cx).text != value {
                input.update(cx, |input, cx| input.set_text(value, cx));
            }
        }
        cx.notify();
    }
    fn appearance(&mut self, color: String, transparency: u8, cx: &mut Context<Self>) {
        let result = self
            .controller
            .lock()
            .unwrap()
            .set_appearance(&color, transparency);
        match result {
            Ok(()) => {
                let state = self.controller.lock().unwrap().snapshot();
                self.adopt_state(state);
                self.appearance_error = None;
                self.sync_colors(cx);
            }
            Err(error) => self.appearance_error = Some(format!("{error:#}")),
        }
        cx.notify();
    }
    fn apply_color_input(&mut self, index: usize, cx: &mut Context<Self>) {
        let value = self.colors[index].read(cx).text.trim().to_owned();
        let result = if index == 0 {
            let hex = value.trim_start_matches('#');
            if hex.len() == 6 && hex.bytes().all(|c| c.is_ascii_hexdigit()) {
                Ok(format!("#{}", hex.to_uppercase()))
            } else {
                Err("Enter a six-digit HEX color.")
            }
        } else if let Ok(channel) = value.parse::<u8>() {
            let shift = (3 - index) * 8;
            let tint = (self.palette().tint & !(255 << shift)) | (u32::from(channel) << shift);
            Ok(format!("#{tint:06X}"))
        } else {
            Err("RGB values must be 0 to 255.")
        };
        match result {
            Ok(color) if color != self.state.theme_color => {
                self.appearance(color, self.state.transparency, cx)
            }
            Ok(_) => {
                self.appearance_error = None;
                cx.notify();
            }
            Err(error) => {
                self.appearance_error = Some(error.into());
                self.sync_colors(cx);
            }
        }
    }
    fn pick_color(&mut self, window: &Window, cx: &mut Context<Self>) {
        if self.color_picker_open {
            return;
        }
        let owner = match crate::launcher_window::handle(window) {
            Ok(owner) => owner,
            Err(error) => {
                self.appearance_error = Some(format!("{error:#}"));
                cx.notify();
                return;
            }
        };
        self.color_picker_open = true;
        let tint = self.palette().tint;
        cx.spawn(async move |view, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { crate::launcher_window::choose_color(owner, tint) })
                .await;
            let _ = view.update(cx, |view, cx| {
                view.color_picker_open = false;
                match result {
                    Ok(Some(color)) => {
                        view.appearance(format!("#{color:06X}"), view.state.transparency, cx)
                    }
                    Ok(None) => {}
                    Err(error) => view.appearance_error = Some(format!("{error:#}")),
                }
                cx.notify();
            });
        })
        .detach();
    }
    fn move_slider(&mut self, position: Point<Pixels>, cx: &mut Context<Self>) {
        if let Some(bounds) = self.slider_bounds {
            let value = (f32::from(position.x - bounds.left()) / f32::from(bounds.size.width)
                * 100.)
                .round()
                .clamp(0., 100.) as u8;
            self.preview_transparency = Some(value);
            cx.notify();
        }
    }
    fn finish_slider(&mut self, cx: &mut Context<Self>) {
        self.slider_dragging = false;
        if let Some(value) = self.preview_transparency.take() {
            self.appearance(self.state.theme_color.clone(), value, cx);
        }
    }
    fn titlebar(&self, p: Palette, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let maximized = window.is_maximized();
        let controls = div()
            .flex()
            .items_center()
            .gap(px(2.))
            .child(
                icon_button("open-discord", "discord", p)
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(|_, _, cx| cx.open_url("https://discord.gg/CZMYNhXwwS"))
                    .tooltip(crate::meter_tooltip::text("Open the Discord server")),
            )
            .child(
                icon_button("minimize-launcher", "minimize", p)
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(|_, window, _| window.minimize_window()),
            )
            .child(
                icon_button(
                    "maximize-launcher",
                    if maximized { "restore" } else { "maximize" },
                    p,
                )
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(cx.listener(|view, _, window, _| {
                    if let Err(error) = crate::launcher_window::toggle_maximize(window) {
                        view.controller
                            .lock()
                            .unwrap()
                            .note("ERR", format!("[launcher] {error:#}"));
                    }
                })),
            )
            .child(
                icon_button_with_hover("close-launcher", "close", p, tint_alpha(0xe45560, 0.22))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(|view, _, _, cx| view.request_close(cx))),
            );
        div()
            .id("launcher-titlebar")
            .h(px(36.))
            .flex_shrink_0()
            .w_full()
            .pl(px(14.))
            .pr(px(6.))
            .flex()
            .items_center()
            .justify_between()
            .text_size(px(11.))
            .text_color(rgb(p.faint()))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(9.))
                    // The animated gear lives in the header; the title keeps the plain logo.
                    .child(img("launcher/toolbox.png").size(px(18.)).flex_shrink_0())
                    .child(
                        div()
                            .text_size(px(13.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(p.ink()))
                            .child("Rust Toolbox"),
                    )
                    .child(format!("v{}", env!("CARGO_PKG_VERSION")))
                    .when(crate::elevation::is_admin(), |d| {
                        d.child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(4.))
                                .child(icon("shield", p.faint(), 12.))
                                .child("Administrator"),
                        )
                    }),
            )
            .child(controls)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|view, event: &gpui::MouseDownEvent, window, cx| {
                    if event.click_count == 2 {
                        if let Err(error) = crate::launcher_window::toggle_maximize(window) {
                            view.controller
                                .lock()
                                .unwrap()
                                .note("ERR", format!("[launcher] {error:#}"));
                        }
                    } else if let Err(error) = crate::launcher_window::start_drag(window) {
                        view.controller
                            .lock()
                            .unwrap()
                            .note("ERR", format!("[launcher] {error:#}"));
                    }
                    cx.stop_propagation();
                }),
            )
            .into_any_element()
    }
    /// The launch deck: the large gear, status, ping and RAM, then Shinra
    /// Meter and Start/Stop.
    fn hero(&self, p: Palette, compact: bool, cx: &mut Context<Self>) -> AnyElement {
        let active = self.gear_running();
        let connected = self.tera_connected();
        let status = match (active, connected) {
            (false, _) => status_pill("Stopped", 0x30353e, 0xe3e8ee, 0x9aa4b1),
            (true, true) => status_pill(
                if compact { "Connected" } else { "Connected to TERA" },
                0x263831,
                0xc6f4d9,
                0x6cdda6,
            ),
            (true, false) => status_pill(
                if compact { "Waiting" } else { "Waiting for TERA" },
                0x393127,
                0xffe0aa,
                0xf6cf67,
            ),
        }
        .h(px(34.))
        .px(px(13.))
        .text_size(px(13.));
        let memory_label = memory_label(self.memory_mib);
        let memory = div()
            .id("launcher-memory")
            .h(px(34.))
            .px(px(13.))
            .flex_shrink_0()
            .flex()
            .items_center()
            .rounded_full()
            .border_1()
            .border_color(p.edge())
            .bg(tint_alpha(p.ink(), 0.06))
            .text_size(px(13.))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(rgb(p.ink()))
            .child(memory_label)
            .tooltip(crate::meter_tooltip::text("Memory used by Rust Toolbox"));
        let gap = if compact { 20. } else { 28. };
        let hero = div()
            .relative()
            .h(px(132.))
            .flex_shrink_0()
            .w_full()
            .pl(px(22.))
            .pr(px(26.))
            .flex()
            .items_center()
            .gap(px(gap))
            .overflow_hidden()
            .border_t_1()
            .border_b_1()
            .border_color(tint_alpha(0xffffff, 0.09))
            .bg(if p.bright { tint_alpha(0x233243, 0.05) } else { tint_alpha(0x000000, 0.2) })
            // A warm wash from the left and a glow behind the gear.
            .child(
                div().absolute().inset_0().bg(linear_gradient(
                    90.,
                    linear_color_stop(tint_alpha(p.accent(), 0.05), 0.),
                    linear_color_stop(tint_alpha(p.accent(), 0.), 0.6),
                )),
            )
            .child(
                div()
                    .absolute()
                    .left(px(14.))
                    .top(px(36.))
                    .w(px(130.))
                    .h(px(58.))
                    .rounded_full()
                    .shadow(vec![gpui::BoxShadow {
                        color: tint_alpha(p.accent(), if p.bright { 0.14 } else { 0.3 }),
                        offset: gpui::point(px(0.), px(0.)),
                        blur_radius: px(70.),
                        spread_radius: px(18.),
                        inset: false,
                    }]),
            )
            .child(div().size(px(104.)).flex_shrink_0().child(self.gear.clone()))
            .child(hero_stat("STATUS", status, p).min_w(px(if compact { 112. } else { 160. })))
            .child(hero_stat("PING", ping_badge(p, self.badge_ping_ms()).h(px(34.)), p).min_w(px(104.)))
            .child(hero_stat("RAM", memory, p))
            .child(div().flex_1());
        #[cfg(feature = "shinra-preview")]
        let hero = hero.when(self.shinra_enabled(), |hero| {
            let open = cx
                .try_global::<crate::meter_presence::MeterRunning>()
                .is_some_and(|meter| meter.0);
            hero.child(
                settings_action("btn-start-shinra", p)
                    .h(px(44.))
                    .px(px(16.))
                    .rounded(px(10.))
                    .text_size(px(13.5))
                    .child(icon(if open { "meter" } else { "play" }, p.accent(), 16.))
                    .child(match (compact, open) {
                        (true, _) => "Shinra",
                        (false, true) => "Show Shinra Meter",
                        (false, false) => "Start Shinra Meter",
                    })
                    .when(self.busy, |button| button.opacity(0.55).cursor_default())
                    .on_click(cx.listener(|view, _, _, cx| view.show_shinra(cx))),
            )
        });
        // "Ignite": Start is filled with the deck's orange and glows like the
        // gear; Stop gets the same fill, glow and top highlight in red.
        let (fill, hover, pressed, ink) = if active {
            (0xec747d, 0xf3878f, 0xd85f6a, 0x331018)
        } else {
            (p.accent(), p.accent_hover(), p.accent_active(), p.on_accent())
        };
        let glow = move |alpha: f32| {
            vec![
                gpui::BoxShadow {
                    color: tint_alpha(fill, alpha),
                    offset: gpui::point(px(0.), px(8.)),
                    blur_radius: px(24.),
                    spread_radius: px(2.),
                    inset: false,
                },
                gpui::BoxShadow {
                    color: tint_alpha(0xffffff, 0.38),
                    offset: gpui::point(px(0.), px(1.)),
                    blur_radius: px(0.),
                    spread_radius: px(0.),
                    inset: true,
                },
            ]
        };
        let waits = !active && self.store.then_start;
        hero.child(
            div()
                .id("btn-start-stop")
                .debug_selector(|| "start-stop".into())
                .w(px(if compact { 128. } else { 150. }))
                .h(px(48.))
                .flex_shrink_0()
                .rounded(px(12.))
                .bg(rgb(fill))
                .shadow(glow(0.5))
                .text_color(rgb(ink))
                .text_size(px(16.))
                .font_weight(FontWeight::SEMIBOLD)
                .flex()
                .items_center()
                .justify_center()
                .gap(px(9.))
                .when(self.busy, |d| d.opacity(0.55).cursor_default())
                .when(!self.busy, |d| {
                    d.cursor_pointer()
                        .hover(move |s| s.bg(rgb(hover)).shadow(glow(0.7)))
                        .active(move |s| s.bg(rgb(pressed)).shadow(glow(0.3)))
                })
                .when(!waits, |d| d.child(icon(if active { "stop" } else { "play" }, ink, 17.)))
                .child(if self.busy {
                    "Working…"
                } else if waits {
                    "Installing…"
                } else if active {
                    "Stop"
                } else {
                    "Start"
                })
                .on_click(cx.listener(|view, _, _, cx| view.toggle_engine(cx))),
        )
        .into_any_element()
    }
    /// Pages on the left; the open page's own actions on the right.
    fn tab_row(&self, p: Palette, compact: bool, cx: &mut Context<Self>) -> AnyElement {
        let nav = |label: &'static str, icon_name: &'static str, tab: Tab, cx: &mut Context<Self>| {
            let selected = self.tab == tab && !self.show_logger;
            div()
                .id(label)
                .relative()
                .h_full()
                .px(px(12.))
                .flex_shrink_0()
                .flex()
                .items_center()
                .gap(px(8.))
                .cursor_pointer()
                .text_size(px(14.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(if selected { p.ink() } else { p.muted() }))
                .hover(move |s| s.text_color(rgb(p.ink())))
                .when(!compact, |d| {
                    d.child(icon(icon_name, if selected { p.accent() } else { p.muted() }, 17.))
                })
                .child(label)
                .when(selected, |d| {
                    d.child(
                        div()
                            .absolute()
                            .left(px(10.))
                            .right(px(10.))
                            .bottom_0()
                            .h(px(2.))
                            .rounded_full()
                            .bg(rgb(p.accent())),
                    )
                })
                .on_click(cx.listener(move |view, _, _, cx| {
                    if view.tab == Tab::ModSettings && !view.finish_mod_settings_edit(cx) {
                        return;
                    }
                    if tab == Tab::Mods {
                        view.open_mods_tab(cx);
                        return;
                    }
                    view.remember_mods_scroll();
                    view.tab = tab;
                    view.mods_bell.ring();
                    view.show_logger = false;
                    cx.notify();
                }))
        };
        let actions: Option<AnyElement> = match (self.show_logger, self.tab) {
            (false, Tab::Logs) => Some(self.log_actions(p, cx)),
            (false, Tab::Mods) => Some(self.mods_actions(p, cx)),
            (false, Tab::Store) => Some(self.store_actions(p, compact)),
            _ => None,
        };
        div()
            .h(px(52.))
            .flex_shrink_0()
            .w_full()
            .px(px(26.))
            .flex()
            .items_center()
            .gap(px(6.))
            .border_b_1()
            .border_color(tint_alpha(0xffffff, 0.09))
            .child(nav("Log", "log", Tab::Logs, cx))
            .child(nav("My Mods", "mods", Tab::Mods, cx))
            .child(nav("Get Mods", "download", Tab::Store, cx))
            .child(nav("Settings", "settings", Tab::Settings, cx))
            .when_some(self.mod_settings_tab.as_ref(), |d, page| {
                let selected = self.tab == Tab::ModSettings && !self.show_logger;
                let saving = page.id == "dynamic-day" && self.day_busy;
                d.child(
                    div()
                        .ml(px(6.))
                        .h(px(34.))
                        .min_w_0()
                        .max_w(px(if compact { 180. } else { 260. }))
                        .pr(px(4.))
                        .flex()
                        .items_center()
                        .rounded(px(9.))
                        .border_1()
                        .border_color(if selected { tint_alpha(p.accent(), 0.65) } else { p.soft_edge() })
                        .bg(tint_alpha(p.accent(), if selected { 0.13 } else { 0.035 }))
                        .child(
                            div().id("active-mod-settings").min_w_0().h_full()
                                .flex().items_center().gap(px(8.)).pl(px(10.)).pr(px(9.)).cursor_pointer()
                                .text_size(px(13.)).font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(if selected { p.ink() } else { p.muted() }))
                                .child(icon("tune", if selected { p.accent() } else { p.muted() }, 14.))
                                .child(div().truncate().child(page.title.clone()))
                                .on_click(cx.listener(|view, _, _, cx| {
                                    view.remember_mods_scroll();
                                    view.tab = Tab::ModSettings;
                                    view.show_logger = false;
                                    cx.notify();
                                })),
                        )
                        .child(
                            div()
                                .id("close-mod-settings")
                                .ml_auto()
                                .size(px(26.))
                                .flex_shrink_0()
                                .flex()
                                .items_center()
                                .justify_center()
                                .rounded(px(6.))
                                .bg(tint_alpha(0xe45560, 0.095))
                                .child(icon("close", if p.bright { 0xa52235 } else { 0xff646e }, 15.))
                                .when(saving, |button| button.opacity(0.45).cursor_default())
                                .when(!saving, |button| button.cursor_pointer().hover(|s| s.bg(tint_alpha(0xe45560, 0.26))))
                                .when(!saving, |button| button.on_click(cx.listener(|view, _, window, cx| {
                                    view.close_mod_settings(cx);
                                    if view.mod_settings_tab.is_none() {
                                        view.focus.focus(window, cx);
                                    }
                                }))),
                        ),
                )
            })
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .justify_end()
                    .gap(px(8.))
                    .children(actions),
            )
            .into_any_element()
    }
    fn log_actions(&self, p: Palette, cx: &mut Context<Self>) -> AnyElement {
        let actions = div()
            .flex()
            .items_center()
            .gap(px(8.))
            .child(
                settings_action("copy-log", p)
                    .child(icon("copy", p.muted(), 15.))
                    .child("Copy")
                    .tooltip(crate::meter_tooltip::text("Copy the lines shown (Ctrl+C copies a selection)"))
                    .on_click(cx.listener(|view, _, _, cx| view.copy_logs(false, cx))),
            )
            .child(
                settings_action("clear-logs", p)
                    .child(icon("trash", p.muted(), 15.))
                    .child("Clear")
                    .on_click(cx.listener(|view, _, _, cx| {
                        view.controller.lock().unwrap().clear_logs();
                        let state = view.controller.lock().unwrap().snapshot();
                        view.adopt_state(state);
                        view.clear_log_selection();
                        view.clear_log_search(cx);
                        cx.notify();
                    })),
            );
        #[cfg(feature = "memory-profile")]
        let actions = div()
            .flex()
            .items_center()
            .gap(px(8.))
            .child(
                quiet_button("capture-memory-profile", "Capture memory", p).on_click(
                    cx.listener(|view, _, _, _| {
                        let result = crate::memory_profile::capture(&view.controller);
                        match result {
                            Ok(path) => view.controller.lock().unwrap().note(
                                "INFO",
                                format!("[memory profile] Saved {}", path.display()),
                            ),
                            Err(error) => view
                                .controller
                                .lock()
                                .unwrap()
                                .note("ERR", format!("[memory profile] {error:#}")),
                        }
                    }),
                ),
            )
            .child(
                quiet_button("sample-idle-allocations", "Sample allocations (60s)", p)
                    .on_click(cx.listener(|view, _, _, _| {
                        let controller = std::sync::Arc::downgrade(&view.controller);
                        std::thread::spawn(move || {
                            let result = crate::memory_profile::sample_idle();
                            if let Some(controller) = controller.upgrade() {
                                match result {
                                    Ok(path) => controller.lock().unwrap().note(
                                        "INFO",
                                        format!(
                                            "[memory profile] Idle sample saved {}",
                                            path.display()
                                        ),
                                    ),
                                    Err(error) => controller.lock().unwrap().note(
                                        "ERR",
                                        format!("[memory profile] {error:#}"),
                                    ),
                                }
                            }
                        });
                    })),
            )
            .child(actions);
        actions.into_any_element()
    }
    fn mods_actions(&self, p: Palette, cx: &mut Context<Self>) -> AnyElement {
        let total = self.state.modules.len();
        let shown = self
            .mod_filter_cache
            .as_ref()
            .map_or_else(|| self.filtered().len(), |(_, _, rows)| rows.len());
        let root = self.state.profile.join("modules");
        let fallback = self.state.profile.clone();
        div()
            .flex_1()
            .min_w_0()
            .flex()
            .items_center()
            .justify_end()
            .gap(px(8.))
            .child(
                search_box(p)
                    .h(px(36.))
                    .min_w(px(150.))
                    .max_w(px(300.))
                    .child(div().flex_1().min_w_0().child(self.filter.clone()))
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_size(px(12.))
                            .text_color(rgb(p.faint()))
                            .child(format!("{shown} of {total}")),
                    ),
            )
            .child(
                settings_action("open-mods-folder", p)
                    .child(icon("folder", p.muted(), 15.))
                    .child("Open folder")
                    .on_click(move |_, _, _| {
                        open_directory(if root.is_dir() { &root } else { &fallback });
                    }),
            )
            .when(self.state.last_change.is_some(), |d| {
                d.child(settings_action("undo-mod", p).child("Undo removal").on_click(
                    cx.listener(|view, _, _, cx| view.perform(Controller::undo_remove, cx)),
                ))
            })
            .into_any_element()
    }
    fn selected_log_range(&self) -> Option<((usize, usize), (usize, usize))> {
        let a = self.log_anchor?;
        let b = self.log_cursor?;
        (a != b).then_some((a.min(b), a.max(b)))
    }
    fn clear_log_selection(&mut self) {
        self.log_anchor = None;
        self.log_cursor = None;
        self.log_dragging = false;
    }
    fn reconcile_log_selection(&mut self, next: &Arc<[Arc<toolbox_native::frontend::UiLog>]>) {
        if Arc::ptr_eq(&self.state.logs, next) {
            return;
        }
        if let Some((row, _)) = self.log_anchor {
            let end = row.max(self.log_cursor.map_or(row, |point| point.0)) + 1;
            // If the bounded buffer rolls over or is cleared, never copy unrelated lines.
            if self.state.logs.get(..end) != next.get(..end) {
                self.clear_log_selection();
            }
        }
    }
    fn log_copy_text(&self, selection_only: bool) -> String {
        let selection = if selection_only {
            self.selected_log_range()
        } else {
            None
        };
        self.state
            .logs
            .iter()
            .enumerate()
            .filter(|(_, entry)| self.log_level.shows(&entry.level))
            .filter_map(|(ix, entry)| {
                if selection.is_some_and(|((first, _), (last, _))| ix < first || ix > last) {
                    return None;
                }
                let text = log_row_text(entry);
                Some(match selection {
                    Some(((first, start), (last, end))) => {
                        let a = if ix == first {
                            log_boundary(&text, start)
                        } else {
                            0
                        };
                        let b = if ix == last {
                            log_boundary(&text, end)
                        } else {
                            text.len()
                        };
                        text[a..b].to_owned()
                    }
                    None => format!("[{}] {}", entry.level, entry.message),
                })
            })
            .collect::<Vec<_>>()
            .join("\n")
    }
    fn copy_logs(&self, selection_only: bool, cx: &mut Context<Self>) {
        cx.write_to_clipboard(gpui::ClipboardItem::new_string(
            self.log_copy_text(selection_only),
        ));
    }
    fn log_page(&self, p: Palette, cx: &mut Context<Self>) -> AnyElement {
        let logs = self.state.logs.clone();
        let total = logs.len();
        let rows: Option<Arc<[usize]>> = self
            .log_rows_cache
            .as_ref()
            .filter(|(cached, level, _)| Arc::ptr_eq(cached, &logs) && *level == self.log_level)
            .map(|(_, _, rows)| rows.clone())
            .unwrap_or_else(|| {
                (self.log_level != LogLevel::All).then(|| {
                    logs.iter()
                        .enumerate()
                        .filter(|(_, entry)| self.log_level.shows(&entry.level))
                        .map(|(row, _)| row)
                        .collect()
                })
            });
        let count = rows.as_ref().map_or(total, |rows| rows.len());
        let mouse_selection = self.selected_log_range();
        let selected = self
            .current_match
            .and_then(|ix| self.log_matches.get(ix))
            .cloned();
        let list: AnyElement = if count == 0 {
            div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .text_color(rgb(p.muted()))
                .child(match self.log_level {
                    LogLevel::All => "No log lines yet. Press Start to begin.",
                    LogLevel::Info => "No info lines.",
                    LogLevel::Warn => "No warnings.",
                    LogLevel::Error => "No errors.",
                })
                .into_any_element()
        } else {
            uniform_list(
                "engine-log-list",
                count,
                cx.processor(move |_, range: std::ops::Range<usize>, _, cx| {
                    range
                        .filter_map(|ix| {
                            let row = rows.as_ref().map_or(ix, |rows| rows[ix]);
                            logs.get(row).map(|entry| {
                                let color = match entry.level.as_str() {
                                    "ERR" | "ERROR" => p.bad(),
                                    "WARN" => p.warn(),
                                    _ => p.ink(),
                                };
                                let text = log_row_text(entry);
                                let drag_range = mouse_selection
                                    .filter(|((first, _), (last, _))| *first <= row && row <= *last)
                                    .map(|((first, start), (last, end))| {
                                        let start = if row == first {
                                            log_boundary(&text, start)
                                        } else {
                                            0
                                        };
                                        let end = if row == last {
                                            log_boundary(&text, end)
                                        } else {
                                            text.len()
                                        };
                                        start..end
                                    });
                                let highlight = drag_range
                                    .or_else(|| {
                                        selected
                                            .as_ref()
                                            .filter(|(match_row, _)| *match_row == row)
                                            .map(|(_, range)| range.clone())
                                    })
                                    .map(|range| log_boundary(&text, range.start)..log_boundary(&text, range.end))
                                    .filter(|range| !range.is_empty());
                                let styles = styled_log_ranges(&text, highlight, p.muted());
                                let text = gpui::SharedString::from(text);
                                let pointer_text = text.clone();
                                let label = gpui::StyledText::new(text).with_highlights(styles);
                                let hit = label.layout().clone();
                                let drag_hit = hit.clone();
                                let drag_text = pointer_text.clone();
                                div()
                                    .id(("log-row", row))
                                    .h(px(21.))
                                    .w_full()
                                    .px(px(8.))
                                    .text_size(px(12.5))
                                    .font_family("Monaspace Neon")
                                    .whitespace_nowrap()
                                    .text_color(rgb(color))
                                    .cursor_text()
                                    .when(ix % 2 == 1, |d| d.bg(tint_alpha(p.ink(), 0.035)))
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(
                                            move |view,
                                                  event: &gpui::MouseDownEvent,
                                                  window,
                                                  cx| {
                                                view.focus.focus(window, cx);
                                                let index = log_boundary(
                                                    &pointer_text,
                                                    hit.index_for_position(log_pointer(
                                                        &hit,
                                                        event.position,
                                                    ))
                                                    .unwrap_or_else(|edge| edge),
                                                );
                                                view.log_anchor = Some((row, index));
                                                view.log_cursor = Some((row, index));
                                                view.log_dragging = true;
                                                view.follow_logs = false;
                                                cx.notify();
                                            },
                                        ),
                                    )
                                    .on_mouse_move(cx.listener(
                                        move |view, event: &gpui::MouseMoveEvent, _, cx| {
                                            if view.log_dragging && event.dragging() {
                                                let index = log_boundary(
                                                    &drag_text,
                                                    drag_hit
                                                        .index_for_position(log_pointer(
                                                            &drag_hit,
                                                            event.position,
                                                        ))
                                                        .unwrap_or_else(|edge| edge),
                                                );
                                                if view.log_cursor != Some((row, index)) {
                                                    view.log_cursor = Some((row, index));
                                                    cx.notify();
                                                }
                                            }
                                        },
                                    ))
                                    .child(label)
                            })
                        })
                        .collect::<Vec<_>>()
                }),
            )
            .track_scroll(&self.log_scroll)
            .with_horizontal_sizing_behavior(gpui::ListHorizontalSizingBehavior::Unconstrained)
            .size_full()
            .on_scroll(cx.listener(|view, event: &gpui::ScrollEvent, _, cx| {
                let following = {
                    let scroll = view.log_scroll.0.borrow();
                    let handle = &scroll.base_handle;
                    let delta = event.delta.pixel_delta(px(21.)).y;
                    delta < px(0.) && (handle.offset().y.abs() + px(42.) >= handle.max_offset().y.abs())
                };
                if view.follow_logs != following {
                    view.follow_logs = following;
                    cx.notify();
                }
            }))
            .into_any_element()
        };
        // Copy and Clear sit in the tab row and the RAM figure in the header,
        // so the log gets the whole page.
        div()
            .relative()
            .size_full()
            .min_h_0()
            .py(px(10.))
            .px(px(6.))
            .rounded(px(12.))
            .border_1()
            .border_color(p.soft_edge())
            .bg(p.well())
            .overflow_hidden()
            .child(list)
            .into_any_element()
    }
    fn store_actions(&self, p: Palette, compact: bool) -> AnyElement {
        search_box(p)
            .h(px(36.))
            .min_w(px(150.))
            .max_w(px(300.))
            .child(div().flex_1().min_w_0().child(self.filter.clone()))
            .when(!compact, |d| {
                d.child(
                    div()
                        .flex_shrink_0()
                        .text_size(px(12.))
                        .text_color(rgb(p.faint()))
                        .child(format!("{} of {}", self.offers_shown().len(), self.state.offers.len())),
                )
            })
            .into_any_element()
    }
    /// Picks which Get Mods entries are listed, also for the next time the app starts.
    fn show_offers(&mut self, filter: StoreFilter, cx: &mut Context<Self>) {
        self.store_filter = filter;
        let mut controller = self.controller.lock().unwrap();
        if let Err(error) = controller.set_store_filter(filter) {
            controller.note("WARN", format!("[launcher] Could not save the Get Mods filter: {error:#}"));
        }
        cx.notify();
    }
    /// Every mod but the core ones, each with a button that adds it. Installed ones are dimmed.
    fn store_page(&self, p: Palette, narrow: bool, cx: &mut Context<Self>) -> AnyElement {
        let running = self.state.engine.is_some();
        let shown = self.offers_shown();
        let body: AnyElement = if shown.is_empty() {
            div()
                .p(px(32.))
                .flex()
                .flex_col()
                .items_center()
                .gap(px(12.))
                .text_color(rgb(p.muted()))
                .child("No mods match.")
                .child(
                    settings_action("clear-store-search", p)
                        .child("Show all mods")
                        .on_click(cx.listener(|view, _, _, cx| {
                            view.filter_text.clear();
                            view.filter
                                .update(cx, |input, cx| input.set_text(String::new(), cx));
                            view.show_offers(StoreFilter::All, cx);
                        })),
                )
                .into_any_element()
        } else {
            let mut grid = div().w_full().flex().flex_col().gap(px(8.)).p(px(10.));
            for pair in shown.chunks(2) {
                let key = pair.iter().map(|&at| self.state.offers[at].id.as_str()).collect::<Vec<_>>().join("\n");
                let (view, pair) = (cx.entity(), pair.to_vec());
                grid = grid.child(self.mod_rows.row(Some(format!("get\n{key}").into()), move |cx| {
                    view.update(cx, |view, cx| {
                        let mut line = div().w_full().flex().items_start().gap(px(8.));
                        for col in 0..2 {
                            let card = pair.get(col).and_then(|&at| view.state.offers.get(at));
                            line = line.child(
                                div().flex_1().min_w_0().children(card.map(|offer| view.offer_card(offer, p, running, cx))),
                            );
                        }
                        line.into_any_element()
                    })
                }));
            }
            grid.into_any_element()
        };
        // The files of a pack that several mods share are downloaded once.
        let mut packs: Vec<u64> = self.state.offers.iter().map(|offer| offer.download).filter(|size| *size > 0).collect();
        packs.sort_unstable();
        packs.dedup();
        let total: u64 = packs.iter().sum();
        let all = if total == 0 { "Install All".to_owned() } else { format!("Install All ({})", store::megabytes(total)) };
        let complete = self.state.offers.iter().all(|offer| offer.installed);
        let top = match self.mod_download() {
            Some((title, transfer)) => download_line(title, transfer, narrow, p),
            None => div().min_w_0().truncate().text_size(px(13.)).text_color(rgb(p.muted())).child(if complete {
                "You have every mod."
            } else {
                "Pick the mods you want. They are switched on right away."
            }),
        };
        let filter_segments = segments(p)
            .child(
                segment("store-filter-all", self.store_filter == StoreFilter::All, p.muted(), p)
                    .child("All")
                    .on_click(cx.listener(|view, _, _, cx| view.show_offers(StoreFilter::All, cx))),
            )
            .child(
                segment("store-filter-installed", self.store_filter == StoreFilter::Installed, p.muted(), p)
                    .child("Installed")
                    .on_click(cx.listener(|view, _, _, cx| view.show_offers(StoreFilter::Installed, cx))),
            )
            .child(
                segment("store-filter-not-installed", self.store_filter == StoreFilter::NotInstalled, p.muted(), p)
                    .child("Not Installed")
                    .on_click(cx.listener(|view, _, _, cx| view.show_offers(StoreFilter::NotInstalled, cx))),
            );
        div()
            .size_full()
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(
                div()
                    .flex_shrink_0()
                    .w_full()
                    .h(px(38.))
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .child(filter_segments)
                    .child(top.flex_1())
                    .when(!complete, |d| {
                        d.child(
                            settings_action("get-all-mods", p)
                                .debug_selector(|| "get-all-mods".into())
                                .child(all)
                                .when(running, |d| d.opacity(0.4).cursor_default())
                                .on_click(cx.listener(|view, _, _, cx| view.get_mods(view.not_installed(), cx))),
                        )
                    }),
            )
            .when(running, |d| d.child(running_note("Stop Toolbox to add mods.", p)))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .flex()
                    .flex_col()
                    .rounded(px(12.))
                    .border_1()
                    .border_color(p.soft_edge())
                    .bg(tint_alpha(p.ink(), 0.022))
                    .overflow_hidden()
                    .child(div().id("get-mods-scroll").flex_1().min_h_0().overflow_y_scroll().child(body)),
            )
            .into_any_element()
    }
    /// Checks mods for updates, or gets the ones that were found. App updates are in Settings.
    fn mod_updates_button(&self, p: Palette, narrow: bool, running: bool, cx: &mut Context<Self>) -> gpui::Div {
        use store::Check;
        let count = self.state.mod_updates.len();
        let busy = self.store.check == Check::Checking || self.store.busy();
        let text = match &self.store.check {
            _ if self.store.busy() => "Installing...".to_owned(),
            Check::Checking => "Checking...".to_owned(),
            _ if count > 0 => format!("Update Mods ({count})"),
            _ => "Check for Mod Updates".to_owned(),
        };
        let download = self.mod_download();
        let (answer, ink) = match &self.store.check {
            _ if download.is_some() => (None, p.muted()),
            _ if count > 0 && running => (Some("Stop Toolbox to update mods.".to_owned()), p.muted()),
            Check::UpToDate if count == 0 => (Some("Your mods are up to date.".to_owned()), p.muted()),
            Check::Failed(error) if count == 0 => (Some(format!("Couldn't check: {error}")), p.bad()),
            _ => (None, p.muted()),
        };
        let off = busy || running && count > 0;
        div()
            .min_w_0()
            .flex()
            .items_center()
            .gap(px(10.))
            .children(answer.map(|answer| div().min_w_0().truncate().text_size(px(12.5)).text_color(rgb(ink)).child(answer)))
            .children(download.map(|(title, transfer)| {
                download_line(title, transfer, narrow, p).w(px(if narrow { 230. } else { 320. }))
            }))
            .child(
                settings_action("mod-updates", p)
                    // The same for every text, so that the buttons stay where they are.
                    .min_w(px(176.))
                    .debug_selector(|| "mod-updates".into())
                    .when(count > 0, |d| d.border_color(tint_alpha(p.accent(), 0.5)).bg(tint_alpha(p.accent(), 0.14)))
                    .when(off, |d| d.opacity(0.4).cursor_default())
                    .child(text)
                    .on_click(cx.listener(move |view, _, _, cx| {
                        if off {
                            return;
                        }
                        let ids: Vec<String> = view.state.mod_updates.keys().cloned().collect();
                        if ids.is_empty() {
                            view.check_mods(true, cx);
                        }
                        view.get_mods(ids, cx);
                    })),
            )
    }
    /// The button that adds a mod or gets its files, or how far that is.
    fn get_button(&self, id: &str, label: &str, download: u64, running: bool, p: Palette, cx: &mut Context<Self>) -> AnyElement {
        use store::{megabytes, Progress};
        let progress = self.store.of(id);
        let text = match &progress {
            Progress::Waiting => "Waiting".to_owned(),
            Progress::Downloading(transfer) => {
                transfer.percent().map_or_else(|| "Installing...".to_owned(), |percent| format!("{percent}%"))
            }
            Progress::Failed(_) => "Try Again".to_owned(),
            Progress::Idle if download > 0 => format!("{label} ({})", megabytes(download)),
            Progress::Idle => label.to_owned(),
        };
        let working = matches!(progress, Progress::Waiting | Progress::Downloading(_));
        let name = format!("get-{id}");
        let id = id.to_owned();
        settings_action(SharedString::from(name.clone()), p)
            .debug_selector(move || name)
            .h(px(30.))
            .px(px(11.))
            .text_size(px(12.5))
            .when(!working, |d| d.border_color(tint_alpha(p.accent(), 0.5)).bg(tint_alpha(p.accent(), 0.14)))
            .child(text)
            .when(running || working, |d| d.cursor_default())
            .when(running, |d| d.opacity(0.4))
            .on_click(cx.listener(move |view, _, _, cx| view.get_mods(vec![id.clone()], cx)))
            .into_any_element()
    }
    fn offer_card(&self, offer: &toolbox_native::mod_store::Offer, p: Palette, running: bool, cx: &mut Context<Self>) -> AnyElement {
        use store::Progress;
        let progress = self.store.of(&offer.id);
        // An installed one can be getting an update.
        let installed = offer.installed && !matches!(progress, Progress::Waiting | Progress::Downloading(_));
        let (about, ink) = match &progress {
            Progress::Failed(error) if !installed => (error.clone(), p.bad()),
            _ if installed => (offer.about.clone(), p.faint()),
            _ => (offer.about.clone(), p.muted()),
        };
        let button = if installed {
            let name = format!("installed-{}", offer.id);
            div()
                .debug_selector(move || name)
                .flex_shrink_0()
                .h(px(28.))
                .px(px(9.))
                .flex()
                .items_center()
                .gap(px(5.))
                .rounded(px(7.))
                .border_1()
                .border_color(tint_alpha(p.good(), if p.bright { 0.34 } else { 0.28 }))
                .bg(tint_alpha(p.good(), if p.bright { 0.13 } else { 0.10 }))
                .text_size(px(12.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(p.good()))
                .child(icon("check", p.good(), 13.))
                .child("Installed")
                .into_any_element()
        } else {
            self.get_button(&offer.id, "Install", offer.download, running, p, cx)
        };
        div()
            .relative()
            .w_full()
            // Room for two lines of text, so that the cards line up.
            .h(px(88.))
            .px(px(14.))
            .py(px(10.))
            .flex()
            .gap(px(12.))
            .rounded(px(10.))
            .border_1()
            .border_color(if installed {
                tint_alpha(p.ink(), if p.bright { 0.07 } else { 0.055 })
            } else {
                tint_alpha(p.accent(), if p.bright { 0.52 } else { 0.45 })
            })
            .bg(if installed {
                tint_alpha(p.ink(), if p.bright { 0.015 } else { 0.01 })
            } else {
                tint_alpha(p.ink(), if p.bright { 0.08 } else { 0.065 })
            })
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .when(installed, |d| d.opacity(0.68))
                    .child(
                        div()
                            .truncate()
                            .text_size(px(13.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(if installed { p.faint() } else { p.ink() }))
                            .child(offer.name.clone()),
                    )
                    .child(
                        div()
                            .text_size(px(12.))
                            .line_height(px(16.))
                            .line_clamp(3)
                            .text_color(rgb(ink))
                            .child(about),
                    ),
            )
            .child(button)
            .when_some(if let Progress::Downloading(transfer) = progress { Some(transfer) } else { None }, |d, transfer| {
                d.child(div().absolute().left(px(10.)).right(px(10.)).bottom_0().child(bar(transfer.part(), 4., p)))
            })
            .into_any_element()
    }
    /// Picks which mods are listed, also for the next time the app starts.
    fn show_mods(&mut self, filter: ModFilter, cx: &mut Context<Self>) {
        self.mod_filter = filter;
        let mut controller = self.controller.lock().unwrap();
        if let Err(error) = controller.set_mod_filter(filter) {
            controller.note("WARN", format!("[launcher] Could not save the My Mods filter: {error:#}"));
        }
        cx.notify();
    }
    fn mods_page(&self, p: Palette, narrow: bool, cx: &mut Context<Self>) -> AnyElement {
        let modules: Vec<usize> = self.mod_filter_cache.as_ref().map_or_else(
            || {
                let all = &self.state.modules;
                self.filtered().into_iter().filter_map(|shown| all.iter().position(|module| std::ptr::eq(module, shown))).collect()
            },
            |(_, _, rows)| rows.clone(),
        );
        let running = self.state.engine.is_some();
        let disabled = self.busy || running;
        let body: AnyElement = if modules.is_empty() {
            div()
                .p(px(32.))
                .flex()
                .flex_col()
                .items_center()
                .gap(px(12.))
                .text_color(rgb(p.muted()))
                .child("No mods match.")
                .child(
                    settings_action("clear-mod-search", p)
                        .child("Show all mods")
                        .on_click(cx.listener(|view, _, _, cx| {
                            view.filter_text.clear();
                            view.filter
                                .update(cx, |input, cx| input.set_text(String::new(), cx));
                            view.show_mods(ModFilter::All, cx);
                        })),
                )
                .into_any_element()
        } else {
            let mut grid = div().w_full().flex().flex_col().gap(px(8.)).p(px(10.));
            for pair in modules.chunks(2) {
                // A closed card is always the same height.
                let closed = pair.iter().all(|&ix| {
                    let id = &self.state.modules[ix].id;
                    self.expanded_mod.as_ref() != Some(id) && (id != "dynamic-day" || self.day_error.is_none())
                });
                let key = closed.then(|| {
                    pair.iter().map(|&ix| self.state.modules[ix].id.as_str()).collect::<Vec<_>>().join("\n").into()
                });
                let (view, pair) = (cx.entity(), pair.to_vec());
                grid = grid.child(self.mod_rows.row(key, move |cx| {
                    view.update(cx, |view, cx| view.mod_line(&pair, p, disabled, cx).into_any_element())
                }));
            }
            grid.into_any_element()
        };
        let filter_bar = div()
            .flex_shrink_0()
            .w_full()
            .flex()
            .items_center()
            .child(
                segments(p)
                    .child(
                        segment("mod-filter-all", self.mod_filter == ModFilter::All, p.muted(), p)
                            .child("All")
                            .on_click(cx.listener(|view, _, _, cx| view.show_mods(ModFilter::All, cx))),
                    )
                    .child(
                        segment("mod-filter-enabled", self.mod_filter == ModFilter::Enabled, p.muted(), p)
                            .child("Enabled")
                            .on_click(cx.listener(|view, _, _, cx| view.show_mods(ModFilter::Enabled, cx))),
                    )
                    .child(
                        segment("mod-filter-disabled", self.mod_filter == ModFilter::Disabled, p.muted(), p)
                            .child("Disabled")
                            .on_click(cx.listener(|view, _, _, cx| view.show_mods(ModFilter::Disabled, cx))),
                    ),
            )
            .child(div().flex_1())
            .child(self.mod_updates_button(p, narrow, running, cx))
            .when(self.state.offers.iter().any(|offer| !offer.installed), |d| {
                d.child(
                    settings_action("open-get-mods", p)
                        .ml(px(8.))
                        .debug_selector(|| "open-get-mods".into())
                        .child(icon("plus", p.muted(), 15.))
                        .child("Get More Mods")
                        .on_click(cx.listener(|view, _, _, cx| {
                            view.tab = Tab::Store;
                            cx.notify();
                        })),
                )
            });
        div()
            .size_full()
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(filter_bar)
            .when_some(self.mod_settings_error.clone(), |d, message| {
                d.child(div().text_size(px(12.)).text_color(rgb(p.bad())).child(message))
            })
            .when(running, |d| {
                d.child(running_note(
                    "Stop Toolbox to remove mods or change locked switches. Other switches apply live. Use Reload for disk edits.",
                    p,
                ))
            })
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .flex()
                    .flex_col()
                    .rounded(px(12.))
                    .border_1()
                    .border_color(p.soft_edge())
                    .bg(tint_alpha(p.ink(), 0.022))
                    .overflow_hidden()
                    .child(
                        div()
                            .id("installed-mods-scroll")
                            .track_scroll(&self.mods_scroll)
                            .flex_1()
                            .min_h_0()
                            .overflow_y_scroll()
                            .child(body),
                    ),
            )
            .into_any_element()
    }
    fn mod_line(&self, pair: &[usize], p: Palette, disabled: bool, cx: &mut Context<Self>) -> gpui::Div {
        let mut line = div().w_full().flex().items_start().gap(px(8.));
        for col in 0..2 {
            let mut cell = div().flex_1().min_w_0();
            if let Some(module) = pair.get(col).and_then(|&ix| self.state.modules.get(ix)) {
                cell = cell.child(self.mod_row(module, p, disabled, cx));
            }
            line = line.child(cell);
        }
        line
    }
    /// One card in the 2-column My Mods grid; "more" opens its actions below it.
    fn mod_row(
        &self,
        module: &Module,
        p: Palette,
        disabled: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let detail = self.state.details.get(&module.id);
        let id = module.id.clone();
        let name = detail
            .map(|d| d.name.clone())
            .unwrap_or_else(|| id.clone());
        let expanded = self.expanded_mod.as_ref() == Some(&id);
        let core = toolbox_native::profile::is_core(&id);
        let supported = module.implementation == "native-fixture"
            || (cfg!(feature = "shinra-preview") && id == "shinra-meter-asura");
        let day = id == "dynamic-day";
        let has_settings =
            Self::mod_settings_enabled(&id) && detail.is_some_and(|d| d.settings);
        let live_switch = toolbox_native::frontend::saved_features::live_switch(&id)
            && module.enabled && self.mod_loaded(module);
        let locked = if day {
            // This switch edits the live effect, not the profile module.
            self.busy || self.day_busy || self.day_data.is_none() || !self.mod_loaded(module)
        } else {
            self.busy || (disabled && !live_switch) || core || !supported
        };
        let tag = if core {
            Some("Core")
        } else if !supported {
            Some("Port pending")
        } else if id == "shinra-meter-asura" {
            Some("Preview")
        } else {
            None
        };
        let flag = self.saved_features.get(id.as_str());
        let active = self.mod_active(module);
        // Without its files a mod can't work. Turning it on gets them first.
        let missing = self.state.incomplete.get(&id).copied();
        let gets_files = missing.is_some() && !active;
        let locked = if gets_files { self.busy || disabled || !supported } else { locked };
        let progress = self.store.of(&id);
        let info = div()
            .id(SharedString::from(format!("expand-{id}")))
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .items_center()
            .gap(px(8.))
            .cursor_pointer()
            .when(!active, |d| d.opacity(0.62))
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_size(px(13.5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(name),
            )
            .when_some(tag, |d, tag| d.child(tag_chip(tag, p)))
            .when(flag == Some(&saved_features::Flag::Unknown), |d| {
                d.child(tag_chip("Check config", p))
            })
            .on_click(cx.listener({
                let id = id.clone();
                move |view, _, _, cx| {
                    view.toggle_mod(&id);
                    cx.notify();
                }
            }));
        let state: AnyElement = {
            let toggle_id = id.clone();
            div()
                .id(SharedString::from(format!("toggle-{id}")))
                .h(px(30.))
                .px(px(6.))
                .flex_shrink_0()
                .flex()
                .items_center()
                .gap(px(7.))
                .rounded(px(8.))
                .child(
                    div()
                        .w(px(22.))
                        .flex()
                        .justify_end()
                        .text_size(px(11.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(if active { p.accent() } else { p.faint() }))
                        .child(if active { "On" } else { "Off" }),
                )
                .child(switch_track(p, active, false))
                .when(locked, |d| d.opacity(0.45).cursor_default())
                .when(!locked, |d| d.cursor_pointer().hover(move |s| s.bg(tint_alpha(p.ink(), 0.06))))
                .on_click(cx.listener(move |view, _, _, cx| {
                    if locked {
                        // Show why the switch is locked instead of doing nothing.
                        view.expanded_mod = Some(toggle_id.clone());
                        cx.notify();
                        return;
                    }
                    if gets_files {
                        view.get_and_turn_on(&toggle_id, cx);
                        return;
                    }
                    if day {
                        view.change_day(serde_json::json!({"enabled": !active}), cx);
                        return;
                    }
                    let id = toggle_id.clone();
                    view.perform(move |controller| controller.set_module_enabled(&id, !active), cx);
                }))
                .into_any_element()
        };
        let actions = div()
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_end()
            .gap(px(4.))
            .when_some(missing.filter(|_| active || progress != store::Progress::Idle), |d, size| {
                d.child(self.get_button(&id, "Install", size, self.state.engine.is_some(), p, cx))
            })
            .when_some(self.state.mod_updates.get(&id).filter(|_| missing.is_none()), |d, update| {
                let label = format!("Update to {}", update.version);
                d.child(self.get_button(&id, &label, 0, self.state.engine.is_some(), p, cx))
            })
            .when(has_settings, |d| {
                let settings_id = id.clone();
                d.child(
                    div()
                        .id(SharedString::from(format!("settings-{id}")))
                        .h(px(30.))
                        .px(px(9.))
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .gap(px(5.))
                        .rounded(px(7.))
                        .border_1()
                        .border_color(p.soft_edge())
                        .bg(tint_alpha(p.ink(), 0.055))
                        .text_size(px(12.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(p.ink()))
                        .child("Settings")
                        .child(icon("tune", p.muted(), 14.))
                        .cursor_pointer()
                        .hover(move |s| {
                            s.bg(tint_alpha(p.accent(), 0.17))
                                .border_color(tint_alpha(p.accent(), 0.65))
                        })
                        .on_click(cx.listener(move |view, _, _, cx| {
                            view.mod_settings(&settings_id, cx)
                        })),
                )
            })
            .child(state);
        let mut row = div()
            .id(SharedString::from(format!("mod-{id}")))
            .w_full()
            .flex_shrink_0()
            .rounded(px(10.))
            .border_1()
            .border_color(if expanded {
                tint_alpha(p.accent(), 0.4)
            } else if active {
                tint_alpha(p.ink(), 0.12)
            } else {
                tint_alpha(p.ink(), 0.07)
            })
            .bg(if expanded {
                tint_alpha(p.ink(), 0.045)
            } else {
                tint_alpha(p.ink(), 0.02)
            })
            .child(
                div()
                    .h(px(42.))
                    .pl(px(14.))
                    .pr(px(12.))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(info)
                    .child(actions),
            );
        if day {
            if let Some(error) = &self.day_error {
                row = row.child(
                    div().px(px(14.)).pb(px(8.)).text_size(px(12.))
                        .text_color(rgb(p.bad())).child(error.clone()),
                );
            }
        }
        if expanded {
            let this_settings_open = self
                .mod_settings_tab
                .as_ref()
                .is_some_and(|tab| tab.id == id);
            let reason = if core {
                Some("Core module: always on.")
            } else if gets_files {
                Some("Its files aren't here yet. Turning it on downloads them first.")
            } else if missing.is_some() {
                Some("This mod needs its files first. Press Install.")
            } else if !supported {
                Some("Native port pending: this mod can't run yet.")
            } else if day {
                if self.day_data.is_none() {
                    Some("Dynamic Day settings are unavailable.")
                } else {
                    Some("The switch changes the effect live. Use Settings for time and weather.")
                }
            } else {
                None
            };
            let remove_id = id.clone();
            let remove_locked = disabled || core || this_settings_open || (day && self.day_busy);
            let mut buttons = div().flex().items_center().flex_wrap().gap(px(8.)).child(
                settings_action_frame(SharedString::from(format!("remove-{id}")), p)
                    .border_color(tint_alpha(p.bad(), 0.28))
                    .text_color(rgb(p.bad()))
                    .bg(tint_alpha(p.bad(), 0.08))
                    .hover(move |button| button.bg(tint_alpha(p.bad(), 0.16)))
                    .active(move |button| button.bg(tint_alpha(p.bad(), 0.24)))
                    .child(icon("trash", p.bad(), 15.))
                    .child("Remove")
                    .when(remove_locked, |d| d.opacity(0.4).cursor_default())
                    .on_click(cx.listener(move |view, _, _, cx| {
                        if remove_locked {
                            return;
                        }
                        view.remove_mod(remove_id.clone(), cx);
                    })),
            );
            let can_reload = disabled
                && self
                    .controller
                    .lock()
                    .is_ok_and(|c| c.can_reload_module(&id));
            if can_reload {
                let reload_id = id.clone();
                buttons = buttons.child(
                    settings_action(SharedString::from(format!("reload-{id}")), p)
                        .child("Reload")
                        .on_click(cx.listener(move |view, _, _, cx| {
                            let id = reload_id.clone();
                            view.perform(move |controller| controller.reload_module(&id), cx);
                        })),
                );
            }
            if id == "packet-logger" || id == "packet-logger-legacy" {
                buttons = buttons.child(
                    settings_action("open-packet-logger", p).child("Open Packet Logger").on_click(
                        cx.listener(|view, _, _, cx| {
                            view.show_logger = true;
                            cx.notify();
                        }),
                    ),
                );
            }
            #[cfg(feature = "shinra-preview")]
            if id == "shinra-meter-asura" {
                buttons = buttons.child(
                    settings_action("open-native-shinra", p).child("Open Shinra Meter").on_click(
                        cx.listener(|view, _, _, cx| view.show_shinra(cx)),
                    ),
                );
            }
            row = row.child(
                div()
                    .px(px(14.))
                    .pb(px(10.))
                    .flex()
                    .flex_col()
                    .gap(px(9.))
                    .text_size(px(12.))
                    .text_color(rgb(p.muted()))
                    .child(div().h(px(1.)).bg(tint_alpha(p.ink(), 0.07)))
                    .when_some(reason, |d, reason| d.child(reason))
                    .when_some(
                        self.saved_features
                            .get(id.as_str())
                            .filter(|flag| !live_switch || **flag == saved_features::Flag::Unknown)
                            .and_then(|flag| saved_features::explanation(flag, self.mod_loaded(module))),
                        |d, text| d.child(text),
                    )
                    .when(disabled && !day && !live_switch, |d| d.child("Stop Toolbox to turn this mod on/off or remove it. Settings edit live."))
                    .child(buttons),
            );
        }
        row.into_any_element()
    }
    fn fast_connect_band(&self, p: Palette, cx: &mut Context<Self>) -> gpui::Div {
        let enabled = self.fast_connect.enabled;
        let automatic = self.fast_connect.target_rtt_ms == 0;
        let toggle = div()
            .id("fast-connect-toggle")
            .flex_shrink_0()
            .flex()
            .items_center()
            .gap(px(8.))
            .cursor_pointer()
            .text_size(px(12.5))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(rgb(if enabled { p.accent() } else { p.faint() }))
            .child(div().w(px(24.)).flex().justify_end().child(if enabled { "On" } else { "Off" }))
            .child(switch_track(p, enabled, true))
            .on_click(cx.listener(move |view, _, _, cx| view.save_fast_connect(Some(!enabled), None, cx)));
        let mode = segments(p)
            .flex_1()
            .min_w_0()
            .child(
                segment("fast-connect-auto", automatic, p.muted(), p)
                    .flex_1()
                    .child("Lowest ping (auto)")
                    .on_click(cx.listener(|view, _, _, cx| view.save_fast_connect(None, Some(0), cx))),
            )
            .child(
                segment("fast-connect-target", !automatic, p.muted(), p)
                    .flex_1()
                    .child("Target ping")
                    .on_click(cx.listener(|view, _, window, cx| {
                        if view.fast_connect_text.read(cx).text.trim().is_empty() {
                            // A target needs a number first: put the cursor there.
                            view.fast_connect_text.read(cx).focus.clone().focus(window, cx);
                            cx.notify();
                        } else {
                            view.save_fast_connect_target(cx);
                        }
                    })),
            );
        let target = div()
            .flex()
            .items_center()
            .gap(px(10.))
            .child(
                div()
                    .w(px(86.))
                    .flex_shrink_0()
                    .text_size(px(13.))
                    .text_color(rgb(p.muted()))
                    .child("Target ping"),
            )
            .child(
                input_box(p)
                    .flex_1()
                    .min_w_0()
                    .gap(px(6.))
                    .when(!automatic, |d| d.border_color(tint_alpha(p.accent(), 0.5)))
                    .child(div().flex_1().min_w_0().child(self.fast_connect_text.clone()))
                    .child(div().text_color(rgb(p.faint())).child("ms")),
            )
            .child(
                primary_action("fast-connect-save", p)
                    .child(icon("save", p.on_accent(), 16.))
                    .child("Save")
                    .on_click(cx.listener(|view, _, _, cx| view.save_fast_connect_target(cx))),
            );
        let current = match self.fast_connect.target_rtt_ms {
            0 => "lowest ping (auto)".to_owned(),
            ms => format!("target {ms} ms"),
        };
        let controls = div()
            .child(div().flex().items_center().gap(px(14.)).child(toggle).child(mode))
            .child(target)
            .child(
                div()
                    .text_size(px(12.))
                    .text_color(rgb(p.faint()))
                    .child(format!(
                        "Current mode: {current}{}",
                        if enabled { "" } else { " · Fast Connect is off" }
                    )),
            )
            .when_some(self.fast_connect_message.as_ref(), |d, (error, message)| {
                d.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .text_size(px(12.))
                        .text_color(rgb(if *error { p.bad() } else { p.good() }))
                        .when(!*error, |d| d.child(icon("check", p.good(), 14.)))
                        .child(message.clone()),
                )
            });
        settings_band(
            "Fast Connect",
            Some("Tries several connections when you log in and keeps a fast one. If none meets the target, it keeps the best it found.".into()),
            None,
            controls,
            false,
            p,
        )
    }

    fn update_notice(&self, p: Palette, cx: &mut Context<Self>) -> Option<gpui::Div> {
        if !self.update_banner || self.state.auto_updates_off || self.tab == Tab::Settings {
            return None;
        }
        let card = div().mx(px(26.)).mt(px(12.)).px(px(16.)).py(px(12.))
            .flex().items_center().flex_shrink_0().gap(px(14.))
            .rounded(px(12.)).border_1().border_color(tint_alpha(p.accent(), 0.46))
            .bg(tint_alpha(p.accent(), 0.10));
        let (latest, page, notes, download) = match &self.update_status {
            UpdateStatus::Available { latest, page, notes, download } => (latest, page, notes, download),
            UpdateStatus::Downloading { latest, transfer } =>
                // As tall as with a button, which it has before and after.
                return Some(card.child(download_line(app_download(latest, *transfer), *transfer, false, p).flex_1().h(px(36.)))),
            UpdateStatus::Ready { version } if self.tab != Tab::Settings => {
                let can_restart = self.state.engine.is_none() && self.update_install.is_some();
                return Some(
                    card.child(
                        div().flex_1().min_w_0().child(if can_restart {
                            format!("Version {version} is ready. Restart now or install it the next time you open Rust Toolbox.")
                        } else {
                            format!("Version {version} is ready. It installs the next time you open Rust Toolbox.")
                        }),
                    )
                    .when(can_restart, |card| {
                        card.child(
                            primary_action("notice-restart-to-update", p)
                                .child(icon("refresh", p.on_accent(), 15.))
                                .child("Restart now")
                                .on_click(cx.listener(|view, _, _, cx| view.restart_to_update(cx))),
                        )
                    }),
                );
            }
            UpdateStatus::Failed(error) if self.tab != Tab::Settings =>
                return Some(card.child(div().flex_1().min_w_0().text_color(rgb(p.bad())).child(error.clone()))
                    .child(settings_action("retry-update-check", p).child("Check again")
                        .on_click(cx.listener(|view, _, _, cx| view.check_for_updates(false, cx))))),
            _ => return None,
        };
        let link = page.clone();
        let can_download = download.is_some();
        Some(card.child(div().flex_1().min_w_0().flex().flex_col().gap(px(5.))
            .child(div().flex().items_center().gap(px(14.))
                .child(div().font_weight(FontWeight::BOLD).text_size(px(15.))
                    .child(format!("Rust Toolbox {latest} is available")))
                .child(div().id("release-notes").cursor_pointer().text_size(px(12.))
                    .text_color(rgb(p.ink())).underline().child("Full release notes")
                    .on_click(move |_, _, cx| cx.open_url(&link))))
            .child(div().text_size(px(13.)).text_color(rgb(p.ink())).child(notes.clone())))
            .child(settings_action("update-later", p).child("Later")
                .on_click(cx.listener(|view, _, _, cx| {
                    if matches!(view.update_status, UpdateStatus::Available { .. }) {
                        view.update_banner = false;
                        cx.notify();
                    }
                })))
            .child(primary_action("download-update", p)
                .child(icon("download", p.on_accent(), 15.))
                .child(if can_download { "Download update" } else { "Open release page" })
                .when(can_download, |b| b.on_click(cx.listener(|view, _, _, cx| view.download_update(cx))))
                .when(!can_download, |b| {
                    let url = page.clone();
                    b.on_click(move |_, _, cx| cx.open_url(&url))
                })))
    }

    fn settings_page(&self, p: Palette, cx: &mut Context<Self>) -> AnyElement {
        let swatch = div()
            .id("theme-color-picker")
            .w(px(64.))
            .h(px(36.))
            .p(px(4.))
            .rounded(px(8.))
            .border_1()
            .border_color(p.edge())
            .bg(p.well())
            .cursor_pointer()
            .child(
                div()
                    .size_full()
                    .rounded(px(5.))
                    .border_1()
                    .border_color(tint_alpha(0xffffff, 0.18))
                    .bg(rgb(p.tint)),
            )
            .on_click(cx.listener(|view, _, window, cx| view.pick_color(window, cx)));
        let mut fields = div()
            .flex()
            .items_end()
            .gap(px(10.))
            .child(field_label("Color", p).flex_shrink_0().child(swatch));
        for (index, label) in ["HEX", "R", "G", "B"].into_iter().enumerate() {
            fields = fields.child(
                field_label(label, p)
                    .when(index == 0, |d| d.flex_1().min_w(px(90.)))
                    .when(index > 0, |d| d.w(px(58.)).flex_shrink_0())
                    .child(input_box(p).child(self.colors[index].clone())),
            );
        }
        let entity = cx.entity();
        let value = self.preview_transparency.unwrap_or(self.state.transparency);
        let slider = div()
            .id("transparency-slider")
            .w_full()
            .h(px(24.))
            .flex()
            .items_center()
            .relative()
            .cursor_pointer()
            .track_focus(&self.slider_focus)
            .child(
                canvas(
                    move |bounds, _, cx| {
                        entity.update(cx, |view, _| view.slider_bounds = Some(bounds));
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .size_full(),
            )
            .child(
                bar(f32::from(value) / 100., 6., p),
            )
            .child(
                div()
                    .absolute()
                    .left(relative(f32::from(value) / 100.))
                    .ml(px(-8.))
                    .size(px(16.))
                    .rounded_full()
                    .border_2()
                    .border_color(rgb(p.ink()))
                    .bg(rgb(p.accent())),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|view, event: &gpui::MouseDownEvent, window, cx| {
                    view.slider_focus.focus(window, cx);
                    view.slider_dragging = true;
                    view.move_slider(event.position, cx);
                    cx.stop_propagation();
                }),
            )
            .on_key_down(cx.listener(|view, event: &KeyDownEvent, _, cx| {
                let delta = match event.keystroke.key.as_str() {
                    "left" | "down" => -1,
                    "right" | "up" => 1,
                    _ => return,
                };
                let value = (i16::from(view.state.transparency) + delta).clamp(0, 100) as u8;
                view.appearance(view.state.theme_color.clone(), value, cx);
                cx.stop_propagation();
            }));
        let appearance = settings_band(
            "Appearance",
            Some("Window tint and glass. Changes show at once.".into()),
            Some(
                settings_action("reset-appearance", p)
                    .child("Reset to default")
                    .on_click(cx.listener(|view, _, _, cx| {
                        view.appearance("#2C3037".into(), 36, cx);
                    }))
                    .into_any_element(),
            ),
            div()
                .child(fields)
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .text_size(px(13.))
                                .text_color(rgb(p.muted()))
                                .child("Transparency")
                                .child(
                                    div()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(p.accent()))
                                        .child(format!("{value}%")),
                                ),
                        )
                        .child(slider)
                        .child(
                            div()
                                .flex()
                                .justify_between()
                                .text_size(px(11.5))
                                .text_color(rgb(p.faint()))
                                .child("Solid")
                                .child("Transparent"),
                        ),
                )
                .when_some(self.appearance_error.clone(), |d, error| {
                    d.child(div().text_size(px(12.)).text_color(rgb(p.bad())).child(error))
                }),
            false,
            p,
        );
        let clean = self.state.clean_start;
        let log = settings_band(
            "Log",
            None,
            None,
            div().child(
                div()
                    .id("clean-start")
                    .flex()
                    .items_center()
                    .gap(px(16.))
                    .cursor_pointer()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(2.))
                            .child(div().text_size(px(13.5)).child("Clear the log every time you press Start"))
                            .child(
                                div()
                                    .text_size(px(12.5))
                                    .text_color(rgb(p.faint()))
                                    .child("Each session starts with an empty log."),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .text_size(px(12.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(if clean { p.accent() } else { p.faint() }))
                            .child(div().w(px(24.)).flex().justify_end().child(if clean { "On" } else { "Off" }))
                            .child(switch_track(p, clean, true)),
                    )
                    .on_click(cx.listener(|view, _, _, cx| {
                        let enabled = !view.state.clean_start;
                        let result = view.controller.lock().unwrap().set_clean_start(enabled);
                        match result {
                            Ok(()) => view.state.clean_start = enabled,
                            Err(error) => view.appearance_error = Some(format!("{error:#}")),
                        }
                        cx.notify();
                    })),
            ),
            false,
            p,
        );
        let profile = self.state.profile.clone();
        let busy = self.update_status.busy() || matches!(self.update_status, UpdateStatus::Ready { .. });
        let status = |color: u32, glyph: Option<&'static str>, text: String| {
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .items_center()
                .gap(px(6.))
                .text_size(px(12.5))
                .text_color(rgb(color))
                .when_some(glyph, |d, glyph| d.child(icon(glyph, color, 14.)))
                .child(div().min_w_0().child(text))
        };
        let running = self.state.engine.is_some();
        let update_status = match &self.update_status {
            UpdateStatus::Idle => None,
            UpdateStatus::Checking => {
                Some(status(p.faint(), None, "Checking GitHub for a newer version…".into()))
            }
            UpdateStatus::NotConfigured => Some(status(
                p.faint(),
                None,
                "Update checks aren't set up in this build yet.".into(),
            )),
            UpdateStatus::UpToDate => {
                Some(status(p.good(), Some("check"), "You have the latest version.".into()))
            }
            UpdateStatus::Available { latest, notes, page, .. } => {
                let url = page.clone();
                Some(status(p.ink(), None, format!("v{latest} available · {notes}"))
                    .child(div().id("about-release-notes").flex_shrink_0().underline()
                        .cursor_pointer().child("Full release notes")
                        .on_click(move |_, _, cx| cx.open_url(&url))))
            }
            UpdateStatus::Downloading { latest, transfer } => {
                Some(download_line(app_download(latest, *transfer), *transfer, false, p))
            }
            UpdateStatus::Ready { version } => Some(status(
                p.good(), Some("check"),
                if running {
                    format!("v{version} is ready. Stop Toolbox to install and restart.")
                } else {
                    format!("v{version} is ready to install.")
                },
            )),
            UpdateStatus::Failed(error) => Some(status(
                p.bad(), Some("alert"), format!("{}.", error.trim_end_matches('.')),
            )),
        };
        let action = match &self.update_status {
            UpdateStatus::Available { download: Some(_), .. } => Some(
                primary_action("about-download", p)
                    .child(icon("download", p.on_accent(), 15.))
                    .child("Download Update")
                    .on_click(cx.listener(|view, _, _, cx| {
                        view.update_banner = false;
                        view.download_update(cx);
                    })),
            ),
            UpdateStatus::Available { page, .. } => {
                let url = page.clone();
                Some(primary_action("about-open-release", p).child("Open release page")
                    .on_click(move |_, _, cx| cx.open_url(&url)))
            }
            UpdateStatus::Downloading { transfer, .. } => Some(
                primary_action("about-progress", p)
                    .child(transfer.percent().map_or_else(|| "Downloading...".to_owned(), |percent| format!("Downloading {percent}%")))
                    .opacity(0.65).cursor_default(),
            ),
            UpdateStatus::Ready { .. } => {
                let can_restart = !running && self.update_install.is_some();
                Some(primary_action("restart-to-update", p)
                    .child(icon("refresh", p.on_accent(), 15.))
                    .child("Install and Restart")
                    .when(!can_restart, |b| b.opacity(0.55).cursor_default())
                    .when(can_restart, |b| b.on_click(cx.listener(|view, _, _, cx| {
                        view.restart_to_update(cx)
                    }))))
            }
            _ => None,
        };
        let off = self.state.auto_updates_off;
        let updates = div()
            .flex().flex_wrap().items_center().gap(px(10.))
            .child(
                settings_action("check-for-updates", p)
                    .child(icon("refresh", p.muted(), 15.))
                    .child(if self.update_status == UpdateStatus::Checking {
                        "Checking…"
                    } else {
                        "Check for updates"
                    })
                    .when(busy, |d| d.opacity(0.6).cursor_default())
                    .when(!busy, |d| d.on_click(cx.listener(|view, _, _, cx| {
                        view.check_for_updates(true, cx)
                    }))),
            )
            .children(action)
            .child(
                div().id("turn-off-auto-updates").ml_auto().flex_shrink_0()
                    .flex().items_center().gap(px(9.)).h(px(34.))
                    .text_size(px(13.)).text_color(rgb(p.ink())).cursor_pointer()
                    .child("Turn Off Auto Updates")
                    .child(switch_track(p, off, true))
                    .on_click(cx.listener(|view, _, _, cx| view.toggle_auto_updates(cx))),
            );
        let about = settings_band(
            "About",
            None,
            None,
            div().child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(2.))
                            .text_size(px(12.5))
                            .text_color(rgb(p.faint()))
                            .child(format!(
                                "Rust Toolbox v{}{}",
                                env!("CARGO_PKG_VERSION"),
                                if crate::elevation::is_admin() { " · running as administrator" } else { "" },
                            ))
                            .child(div().truncate().child(profile.display().to_string())),
                    )
                    .child(
                        settings_action("show-toolbox-folder", p)
                            .child(icon("folder", p.muted(), 15.))
                            .child("Show Toolbox folder")
                            .on_click(move |_, _, cx| cx.reveal_path(&profile)),
                    ),
            )
            .child(updates)
            .children(update_status),
            true,
            p,
        );
        let minimize_on_close = self.state.minimize_on_close;
        let window_band = settings_band(
            "Window",
            None,
            None,
            div().child(
                div()
                    .id("minimize-on-close")
                    .debug_selector(|| "minimize-on-close".into())
                    .flex()
                    .items_center()
                    .gap(px(16.))
                    .cursor_pointer()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(2.))
                            .child(div().text_size(px(13.5)).child("Minimize to tray on close"))
                            .child(
                                div()
                                    .text_size(px(12.5))
                                    .text_color(rgb(p.faint()))
                                    .child("Closing the window hides it to the system tray instead of exiting. Quit from the tray icon or Ctrl+Q."),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .text_size(px(12.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(if minimize_on_close { p.accent() } else { p.faint() }))
                            .child(div().w(px(24.)).flex().justify_end().child(if minimize_on_close { "On" } else { "Off" }))
                            .child(switch_track(p, minimize_on_close, true)),
                    )
                    .on_click(cx.listener(|view, _, _, cx| {
                        let enabled = !view.state.minimize_on_close;
                        let result = view.controller.lock().unwrap().set_minimize_on_close(enabled);
                        match result {
                            Ok(()) => view.state.minimize_on_close = enabled,
                            Err(error) => view.appearance_error = Some(format!("{error:#}")),
                        }
                        cx.notify();
                    })),
            ),
            false,
            p,
        );
        div()
            .id("settings-scroll")
            .size_full()
            .overflow_y_scroll()
            // One panel of full-width bands: each setting's name on the left, its controls on the right.
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .rounded(px(12.))
                    .border_1()
                    .border_color(p.soft_edge())
                    .bg(tint_alpha(p.ink(), 0.022))
                    .child(appearance)
                    .child(self.fast_connect_band(p, cx))
                    .child(log)
                    .child(window_band)
                    .child(about),
            )
            .into_any_element()
    }
}
include!("launcher_dynamic_day.rs");
impl Render for Launcher {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        #[cfg(feature = "memory-profile")]
        crate::memory_profile::observe_gpu(window);
        if !self.color_blur_registered {
            self.color_blur_registered = true;
            for (index, field) in self.colors.iter().enumerate() {
                cx.on_blur(&field.read(cx).focus.clone(), window, move |view, _, cx| {
                    view.apply_color_input(index, cx)
                })
                .detach();
            }
        }
        if !self.first_frame {
            self.first_frame = true;
            self.controller.lock().unwrap().note(
                "INFO",
                format!(
                    "[launcher] First GPUI window frame rendered in {:.2} ms",
                    self.started.elapsed().as_secs_f64() * 1000.
                ),
            );
            let state = self.controller.lock().unwrap().snapshot();
            self.adopt_state(state);
        }
        self.refresh_view_caches();
        let p = self.palette();
        // Shorter labels keep the header and the tab row on one line in narrow windows.
        let compact = window.viewport_size().width < px(1180.);
        let narrow = window.viewport_size().width < px(960.);
        self.gear.update(cx, |gear, cx| {
            gear.set_running(self.gear_running() && !self.hidden, cx)
        });
        let well = |inner: AnyElement| {
            div()
                .size_full()
                .min_h_0()
                .rounded(px(12.))
                .border_1()
                .border_color(p.soft_edge())
                .bg(p.well())
                .overflow_hidden()
                .child(inner)
                .into_any_element()
        };
        let content = if self.show_logger {
            div()
                .size_full()
                .flex()
                .flex_col()
                .gap(px(10.))
                .child(
                    div()
                        .flex_shrink_0()
                        .text_size(px(15.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child("Packet Logger"),
                )
                .child(
                    div()
                        .flex_1()
                        .min_h_0()
                        .child(well(div().size_full().p_3().child(self.logger.clone()).into_any_element())),
                )
                .into_any_element()
        } else {
            match self.tab {
                Tab::Logs => self.log_page(p, cx),
                Tab::Mods => self.mods_page(p, narrow, cx),
                Tab::Store => self.store_page(p, narrow, cx),
                Tab::Settings => self.settings_page(p, cx),
                Tab::ModSettings => match self.mod_settings_tab.as_ref() {
                    Some(page) if page.id == "dynamic-day" => well(self.dynamic_day_page(p, cx)),
                    Some(page) => {
                        if let Some(editor) = &page.editor {
                            editor.update(cx, |editor, cx| {
                                editor.set_appearance(p.ink(), p.muted(), p.accent(), cx);
                            });
                        }
                        well(
                            div()
                                .size_full()
                                .min_h_0()
                                .children(page.editor.clone())
                                .into_any_element(),
                        )
                    }
                    None => self.mods_page(p, narrow, cx),
                },
            }
        };
        let maximized = window.is_maximized();
        let sheen = p.sheen(((if p.bright { 0.36 } else { 0.14 }) * p.scale()).min(0.36));
        let body = div()
            .relative()
            .flex_1()
            .min_h_0()
            .w_full()
            .flex()
            .flex_col()
            .rounded_b(px(if maximized { 0. } else { 17. }))
            .bg(tint_alpha(p.tint, 0.22 * p.scale()))
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .rounded_b(px(if maximized { 0. } else { 17. }))
                    .bg(linear_gradient(
                        135.,
                        linear_color_stop(sheen, 0.),
                        linear_color_stop(tint_alpha(0xffffff, 0.), 1.),
                    )),
            )
            .child(self.hero(p, compact, cx))
            .child(self.tab_row(p, compact, cx))
            .children(self.update_notice(p, cx))
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .pt(px(16.))
                    .px(px(26.))
                    .pb(px(20.))
                    .flex()
                    .flex_col()
                    .child(content),
            );
        div()
            .id("toolbox-root")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key))
            .capture_key_down(cx.listener(|view, event: &KeyDownEvent, window, cx| {
                if view.search_visible
                    && event.keystroke.key == "enter"
                    && event.keystroke.modifiers.shift
                    && view.log_search.read(cx).focus.is_focused(window)
                {
                    view.next_log_match(-1);
                    cx.stop_propagation();
                    cx.notify();
                }
            }))
            .size_full()
            .rounded(px(if maximized { 0. } else { 18. }))
            .overflow_hidden()
            .border_1()
            .border_color(tint_alpha(0xffffff, 0.20))
            .bg(tint_alpha(p.tint, p.alpha()))
            .font_family("Segoe UI")
            .text_size(px(13.))
            .text_color(rgb(p.ink()))
            .flex()
            .flex_col()
            .child(self.titlebar(p, window, cx))
            .child(body)
            .on_mouse_move(cx.listener(|view, event: &gpui::MouseMoveEvent, _, cx| {
                if view.slider_dragging && event.dragging() {
                    view.move_slider(event.position, cx);
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|view, _, _, cx| {
                    view.log_dragging = false;
                    view.finish_slider(cx);
                }),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|view, _, _, cx| {
                    view.log_dragging = false;
                    view.finish_slider(cx);
                }),
            )
    }
}

#[cfg(test)]
mod ping_and_log_tests {
    use super::*;

    #[test]
    fn log_style_keeps_brackets_and_ignores_brackets_in_prose() {
        let text = "[INFO] [06:00:02] [pinger] 測定 [not a prefix]";
        let labels: Vec<_> = log_prefixes(text)
            .map(|(range, time)| (&text[range], time))
            .collect();
        assert_eq!(labels, [("[INFO]", false), ("[06:00:02]", true), ("[pinger]", false)]);
    }

    #[test]
    fn log_highlight_can_split_a_bold_prefix_without_overlapping_runs() {
        let text = "[INFO] [pinger] 測定";
        let styles = styled_log_ranges(text, Some(2..5), 0x999999);
        assert!(styles.windows(2).all(|runs| runs[0].0.end <= runs[1].0.start));
        assert_eq!(styles[1].0, 2..5);
        assert_eq!(styles[1].1.font_weight, Some(FontWeight::BOLD));
        assert!(styles[1].1.background_color.is_some());
    }
}
