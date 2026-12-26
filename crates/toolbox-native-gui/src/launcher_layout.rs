// The launcher's window: the sidebar with the gear and Start, the top row with the pages
// and the window's buttons, and the page that is open. The pages are in launcher_mods.rs,
// launcher_store.rs, launcher_log.rs, launcher_settings.rs and launcher_dynamic_day.rs,
// and their look is in slate.rs.
use crate::slate::{self, Kind};
use gpui::{
    canvas, linear_color_stop, linear_gradient, relative, svg, AnyElement, FontWeight, MouseButton,
    Pixels, Point,
};

/// The colors of a page that is shown both in the launcher and in the window over the game.
#[derive(Clone, Copy)]
struct Palette {
    ink: u32,
    muted: u32,
    /// Secondary text such as hints.
    faint: u32,
    accent: u32,
    on_accent: u32,
    bad: u32,
    soft_edge: gpui::Hsla,
    well: gpui::Background,
    slate: bool,
}
impl Palette {
    fn slate() -> Self {
        Self {
            ink: slate::ink(),
            muted: slate::muted(),
            faint: slate::muted(),
            accent: slate::rust(),
            on_accent: slate::knob_on(),
            bad: slate::bad(),
            soft_edge: rgb(slate::rule()).into(),
            well: rgb(slate::raised()).into(),
            slate: true,
        }
    }
    /// The window over the game is tinted in the color picked in Settings.
    fn over_game(color: &str) -> Self {
        let tint = tint_of(color);
        let bright = is_bright(tint);
        let pick = |light: u32, dark: u32| if bright { light } else { dark };
        let channel = |shift: u32| (tint >> shift & 255).saturating_sub(14) << shift;
        let deep = channel(16) | channel(8) | channel(0);
        Self {
            ink: pick(0x233243, 0xf4f6f9),
            muted: pick(0x405369, 0xced5df),
            faint: pick(0x55667a, 0x9aa4b1),
            accent: pick(0xb34f21, 0xf4a479),
            on_accent: pick(0xffffff, 0x2b180d),
            bad: pick(0xa93646, 0xff9eaa),
            soft_edge: if bright { tint_alpha(0x233243, 0.16) } else { tint_alpha(0xeef5ff, 0.14) },
            well: linear_gradient(
                135.,
                linear_color_stop(tint_alpha(tint, 0.375), 0.),
                linear_color_stop(tint_alpha(deep, 0.59375), 1.),
            ),
            slate: false,
        }
    }
}
fn tint_of(color: &str) -> u32 {
    u32::from_str_radix(color.trim_start_matches('#'), 16).unwrap_or(0)
}
fn is_bright(tint: u32) -> bool {
    let part = |shift: u32, weight: f32| (tint >> shift & 255) as f32 * weight;
    part(16, 0.2126) + part(8, 0.7152) + part(0, 0.0722) > 155.
}
fn tint_alpha(color: u32, alpha: f32) -> gpui::Hsla {
    slate::alpha(color, alpha)
}

/// Where everything goes in a window of some size.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Frame {
    sidebar: f32,
    gear: f32,
    /// The space beside the top row and My Mods, and beside the other pages.
    edge: f32,
    side: f32,
    /// The width of a page without the space beside it.
    page: f32,
    /// The details of a mod lie over the list, because there is no room beside it.
    sheet: bool,
    /// Little width: names get shorter and rows wrap.
    compact: bool,
    /// Little height: less space around the gear and the buttons.
    short: bool,
}
impl Frame {
    const INSPECTOR: f32 = 326.;
    fn new(width: f32, height: f32) -> Self {
        let sidebar = (212. + (width - 900.) * 52. / 300.).clamp(212., 264.).round();
        let content = width - sidebar;
        let compact = content < 800.;
        let short = height < 680.;
        let side = if compact { 18. } else { 32. };
        // The name above and the status and buttons below need the rest.
        let art = height - if short { 330. } else { 372. };
        Self {
            sidebar,
            gear: (sidebar - 62.).min(art).max(120.),
            edge: if compact { 18. } else { 26. },
            side,
            page: content - 2. * side,
            sheet: content - Self::INSPECTOR < 620.,
            compact,
            short,
        }
    }
}

/// The pages in the top row, in order.
const NAV: [(Tab, &str, &str, &str); 4] = [
    (Tab::Mods, "nav-mods", "My Mods", "boxes"),
    (Tab::Store, "nav-store", "Get Mods", "download"),
    (Tab::Logs, "nav-log", "Log", "terminal-box"),
    (Tab::Settings, "nav-settings", "Settings", "settings"),
];

fn app_download(version: &str, transfer: Transfer) -> String {
    // All of it is here: it is checked and unpacked.
    let word = if transfer.total > 0 && transfer.percent().is_none() { "Preparing" } else { "Downloading" };
    format!("{word} version {version}")
}
/// What is downloaded, how much, how fast, and a bar below. `short` leaves out how much.
fn download_line(title: String, transfer: Transfer, short: bool) -> gpui::Div {
    let detail = |text: String| div().flex_shrink_0().text_color(rgb(slate::muted())).child(text);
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
                .text_size(px(13.))
                .line_height(px(18.))
                .child(div().flex_1().min_w_0().truncate().font_weight(FontWeight::SEMIBOLD).child(title))
                .when(transfer.percent().is_some(), |d| {
                    d.when(!short, |d| d.child(detail(store::amount(transfer))))
                        // As wide without a speed, so that nothing jumps.
                        .child(detail(transfer.speed.map(store::speed).unwrap_or_default()).min_w(px(66.)).flex().justify_end())
                }),
        )
        .child(slate::bar(transfer.part(), 5.))
}
/// The color of a ping on the sidebar.
fn ping_ink(sample: Option<u64>, bright: bool) -> Option<u32> {
    let pick = |light, dark| if bright { light } else { dark };
    sample.map(|ms| match ms {
        0..=99 => pick(0x127549, 0x6cdda6),
        100..=199 => pick(0x745903, 0xf6cf67),
        _ => pick(0xa93646, 0xff8289),
    })
}

impl Launcher {
    /// The color picked in Settings.
    fn tint(&self) -> u32 {
        tint_of(&self.state.theme_color)
    }
    /// The launcher's colors for the menu that opens over the game.
    pub(crate) fn game_menu_look(theme_color: &str) -> crate::game_menu::Look {
        let p = Palette::over_game(theme_color);
        let tint = tint_of(theme_color);
        crate::game_menu::Look {
            // Black themes get a dark gray.
            back: if tint & 0xf0f0f0 == 0 { 0x14161a } else { tint },
            panel: p.well,
            edge: p.soft_edge,
            ink: p.ink,
            muted: p.muted,
            accent: p.accent,
        }
    }
    fn toggle_maximize(&mut self, window: &Window) {
        if let Err(error) = crate::launcher_window::toggle_maximize(window) {
            self.controller.lock().unwrap().note("ERR", format!("[launcher] {error:#}"));
        }
    }
    /// A press on an empty part of the top row or the sidebar moves the window.
    fn press_frame(&mut self, event: &gpui::MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if event.click_count == 2 {
            self.toggle_maximize(window);
        } else if let Err(error) = crate::launcher_window::start_drag(window) {
            self.controller.lock().unwrap().note("ERR", format!("[launcher] {error:#}"));
        }
        cx.stop_propagation();
    }

    /// A press on a button of the frame leaves the keyboard with the launcher, so that Space or
    /// Enter afterwards doesn't press it again. What was being typed is saved.
    fn press_button(&mut self, _: &gpui::MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.focus.focus(window, cx);
        window.prevent_default();
        cx.stop_propagation();
    }

    /// The name, the gear, what Toolbox does now, and Start.
    fn sidebar(&self, f: Frame, round: f32, cx: &mut Context<Self>) -> AnyElement {
        let tint = self.tint();
        let bright = is_bright(tint);
        let transparency = self.preview_transparency.unwrap_or(self.state.transparency);
        let (ink, muted, line) = if bright {
            (0x272623, 0x4a4741, slate::alpha(0x272623, 0.4))
        } else {
            (0xfaf7ed, 0xc7c3b9, rgb(0x69655e).into())
        };
        let pad = if f.sidebar < 240. { 18. } else { 24. };
        let end = if f.short { 24. } else { 34. };
        let mono = || div().font_family(slate::MONO).text_size(px(13.)).line_height(px(18.)).text_color(rgb(muted));

        let running = self.gear_running();
        let waits = running && !self.tera_connected();
        let installs = !running && self.store.then_start;
        let status = match (running, waits) {
            _ if installs => "Installing mods",
            (false, _) => "Stopped",
            (true, true) => "Waiting for TERA",
            (true, false) => "Connected to TERA",
        };
        let status = div()
            .id("toolbox-status")
            .flex()
            .items_center()
            .gap(px(10.))
            .whitespace_nowrap()
            .text_size(px(if status.len() < 16 && f.sidebar > 240. { 24. } else { 20. }))
            .line_height(px(32.))
            .font_weight(FontWeight::SEMIBOLD)
            .child(div().size(px(9.)).flex_shrink_0().rounded_full().bg(rgb(match (running, bright) {
                (true, false) => 0xf37b41,
                (true, true) => 0xb5431c,
                (false, false) => 0xc0baae,
                (false, true) => 0x6b675f,
            })))
            .child(status);

        let ping = self.badge_ping_ms();
        let small = |id: &'static str, name: &'static str, color: u32, text: String| {
            div()
                .id(id)
                .flex_shrink_0()
                .flex()
                .items_center()
                .gap(px(8.))
                .text_size(px(14.))
                .line_height(px(20.))
                .text_color(rgb(color))
                .child(slate::icon(name, color, 17.))
                .child(text)
        };
        let figures = div()
            .flex()
            .items_center()
            .gap(px(if f.sidebar < 240. { 12. } else { 20. }))
            .child(
                small(
                    "live-ping",
                    "signal",
                    ping_ink(ping, bright).unwrap_or(muted),
                    ping.map_or_else(|| "No ping".to_owned(), |ms| format!("{ms} ms")),
                )
                .tooltip(crate::meter_tooltip::text("Ping to the game server while TERA is connected.")),
            )
            .child(
                small("launcher-memory", "memory", muted, memory_label(self.memory_mib))
                    .tooltip(crate::meter_tooltip::text("RAM: memory used by Rust Toolbox")),
            );

        let big = |id: &'static str| {
            div()
                .id(id)
                .w_full()
                .h(px(48.))
                .flex_shrink_0()
                .flex()
                .items_center()
                .justify_center()
                .gap(px(10.))
                .rounded_full()
                .font_weight(FontWeight::SEMIBOLD)
                .whitespace_nowrap()
                .on_mouse_down(MouseButton::Left, cx.listener(Self::press_button))
                .when(self.busy, |d| d.opacity(0.55).cursor_default())
                .when(!self.busy, |d| d.cursor_pointer())
                // Also while it is starting: the next press on the keyboard is Stop.
                .tab_index(0)
                .focus_visible(slate::ring)
        };
        let start = big("btn-start-stop")
            .debug_selector(|| "start-stop".into())
            .bg(rgb(slate::LAUNCH))
            .text_color(rgb(0xfaf7ed))
            .text_size(px(16.))
            .when(!self.busy, |d| d.hover(|s| s.bg(rgb(0xdc5633))).active(|s| s.bg(rgb(0xb93e20))))
            .when(!self.busy && !installs, |d| {
                d.child(if running { slate::icon("stop", 0xfaf7ed, 16.) } else { slate::icon("play", 0xfaf7ed, 19.) })
            })
            .child(if self.busy {
                "Working…"
            } else if installs {
                "Installing…"
            } else if running {
                "Stop"
            } else {
                "Start"
            })
            .on_click(cx.listener(|view, _, _, cx| view.toggle_engine(cx)));
        #[cfg(feature = "shinra-preview")]
        let shinra = self.shinra_enabled().then(|| {
            let open = cx.try_global::<crate::meter_presence::MeterRunning>().is_some_and(|meter| meter.0);
            big("btn-start-shinra")
                .debug_selector(|| "start-shinra".into())
                .border_1()
                .border_color(line)
                .text_size(px(14.))
                .when(!self.busy, |d| d.hover(move |s| s.bg(slate::alpha(ink, 0.08))))
                .child(slate::icon("chart", ink, 18.))
                .child(if open { "Show Shinra Meter" } else { "Start Shinra Meter" })
                .on_click(cx.listener(|view, _, _, cx| view.show_shinra(cx)))
        });
        #[cfg(not(feature = "shinra-preview"))]
        let shinra = None::<gpui::Div>;
        let _ = line;

        let shadow = |color: gpui::Hsla, down: f32, blur: f32| gpui::BoxShadow {
            color,
            offset: gpui::point(px(0.), px(down)),
            blur_radius: px(blur),
            spread_radius: px(0.),
            inset: false,
        };
        let circle = f.gear * 0.72;
        let art = div()
            .relative()
            .w_full()
            .flex_1()
            .min_h_0()
            .overflow_hidden()
            .flex()
            .items_center()
            .justify_center()
            .child(
                div().absolute().inset_0().flex().items_center().justify_center().child(
                    svg()
                        .path("slate/ripples.svg")
                        .w(px(264.))
                        .h(px(365.))
                        .flex_shrink_0()
                        .text_color(if bright { slate::alpha(0x272623, 0.07) } else { slate::alpha(0xefe5cc, 0.078) }),
                ),
            )
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(div().size(px(circle)).rounded_full().shadow(vec![shadow(slate::alpha(0x18100a, 0.42), 7., 7.)])),
            )
            .child(div().relative().size(px(f.gear)).flex_shrink_0().child(self.gear.clone()));

        div()
            .id("launcher-sidebar")
            .relative()
            .w(px(f.sidebar))
            .h_full()
            .flex_shrink_0()
            .overflow_hidden()
            .rounded_l(px(round))
            .bg(slate::alpha(tint, 1. - f32::from(transparency) / 100.))
            .text_color(rgb(ink))
            .flex()
            .flex_col()
            .on_mouse_down(MouseButton::Left, cx.listener(Self::press_frame))
            // A warm light behind the gear.
            .when(!bright, |d| {
                d.child(
                    div().absolute().top(relative(0.41)).mt(px(-75.)).left_0().right_0().flex().justify_center().child(
                        div().size(px(150.)).rounded_full().shadow(vec![shadow(
                            slate::alpha(0xeea981, 0.45 * (1. - f32::from(transparency) / 130.)),
                            0.,
                            80.,
                        )]),
                    ),
                )
            })
            .child(
                div()
                    .relative()
                    .flex_shrink_0()
                    .px(px(pad))
                    .pt(px(end))
                    .flex()
                    .flex_col()
                    .gap(px(5.))
                    .child(
                        div()
                            .whitespace_nowrap()
                            .text_size(px(if f.sidebar < 240. { 25. } else { 28. }))
                            .line_height(px(38.))
                            .font_weight(FontWeight::BOLD)
                            .child("Rust Toolbox"),
                    )
                    .child(mono().child(format!("v{}", env!("CARGO_PKG_VERSION"))))
                    .when(crate::elevation::is_admin(), |d| {
                        d.child(
                            mono().flex().items_center().gap(px(6.)).child(slate::icon("shield", muted, 13.)).child("Administrator"),
                        )
                    }),
            )
            .child(art)
            .child(
                div()
                    .relative()
                    .flex_shrink_0()
                    .px(px(pad))
                    .pb(px(end))
                    .flex()
                    .flex_col()
                    .child(status)
                    .child(div().mt(px(if f.short { 8. } else { 10. })).mb(px(if f.short { 14. } else { 26. })).child(figures))
                    .children(self.mod_download().filter(|_| installs).map(|(title, transfer)| {
                        div()
                            .mb(px(14.))
                            .flex()
                            .flex_col()
                            .gap(px(6.))
                            .child(div().truncate().text_size(px(13.)).text_color(rgb(muted)).child(title))
                            .child(
                                div().w_full().h(px(4.)).rounded_full().bg(slate::alpha(ink, 0.2)).child(
                                    div().h_full().w(relative(transfer.part())).rounded_full().bg(rgb(slate::LAUNCH)),
                                ),
                            )
                    }))
                    .child(start)
                    .children(shinra.map(|button| button.mt(px(12.)))),
            )
            .into_any_element()
    }

    /// Opens a page from the top row.
    fn go_to(&mut self, tab: Tab, cx: &mut Context<Self>) {
        if self.tab == Tab::ModSettings && !self.finish_mod_settings_edit(cx) {
            return;
        }
        if tab == Tab::Mods {
            self.open_mods_tab(cx);
            return;
        }
        self.remember_mods_scroll();
        self.tab = tab;
        self.mods_bell.ring();
        self.show_logger = false;
        cx.notify();
    }
    /// The pages, the settings page that is open, and the window's own buttons.
    fn top_row(&self, f: Frame, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let editor = self.mod_settings_tab.as_ref();
        // With a settings page open there is less room, so the icons go first.
        let icons = f.page > if editor.is_some() { 800. } else { 560. };
        let pill = |id: &'static str, selected: bool| {
            div()
                .debug_selector(|| id.to_owned())
                .id(id)
                .h(px(42.))
                .px(px(if f.compact { 11. } else { 14. }))
                .flex_shrink_0()
                .flex()
                .items_center()
                .gap(px(10.))
                .rounded_full()
                .whitespace_nowrap()
                .cursor_pointer()
                .tab_index(0)
                .focus_visible(slate::ring)
                .text_color(rgb(if selected { slate::on_selected() } else { slate::muted() }))
                .when(selected, |d| d.bg(rgb(slate::ink())))
                .when(!selected, |d| d.hover(|s| s.bg(slate::wash())))
                .on_mouse_down(MouseButton::Left, cx.listener(Self::press_button))
        };
        let mut nav = div().flex().items_center().min_w_0().gap(px(if f.compact { 1. } else { 5. }));
        for (tab, id, label, name) in NAV {
            let selected = self.tab == tab && !self.show_logger;
            let color = if selected { slate::on_selected() } else { slate::muted() };
            nav = nav.child(
                pill(id, selected)
                    .when(icons, |d| d.child(slate::icon(name, color, 18.)))
                    .child(label)
                    .on_click(cx.listener(move |view, _, _, cx| view.go_to(tab, cx))),
            );
        }
        if let Some(page) = editor {
            let selected = self.tab == Tab::ModSettings && !self.show_logger;
            let saving = page.id == "dynamic-day" && self.day_busy;
            let color = if selected { slate::on_selected() } else { slate::muted() };
            nav = nav
                .child(div().w(px(1.)).h(px(30.)).mx(px(if f.compact { 3. } else { 5. })).flex_shrink_0().bg(slate::hairline()))
                .child(
                    pill("active-mod-settings", selected)
                        .flex_shrink(1.)
                        .min_w(px(70.))
                        .pr(px(6.))
                        .when(icons, |d| d.child(slate::icon("sliders", color, 18.)))
                        .child(div().min_w_0().truncate().child(page.title.clone()))
                        .tooltip(crate::meter_tooltip::text(page.title.clone()))
                        .child(
                            div()
                                .debug_selector(|| "close-mod-settings".into())
                                .id("close-mod-settings")
                                .size(px(28.))
                                .flex_shrink_0()
                                .flex()
                                .items_center()
                                .justify_center()
                                .rounded_full()
                                .child(slate::icon("close", color, 14.))
                                .when(saving, |button| button.opacity(0.45).cursor_default())
                                .when(!saving, |button| {
                                    button.hover(move |s| s.bg(slate::alpha(color, 0.16))).on_click(cx.listener(
                                        |view, _, window, cx| {
                                            // The pill below would open the page again.
                                            cx.stop_propagation();
                                            view.close_mod_settings(cx);
                                            if view.mod_settings_tab.is_none() {
                                                view.focus.focus(window, cx);
                                            }
                                        },
                                    ))
                                }),
                        )
                        .on_click(cx.listener(|view, _, _, cx| {
                            view.remember_mods_scroll();
                            view.tab = Tab::ModSettings;
                            view.show_logger = false;
                            cx.notify();
                        })),
                );
        }
        let control = |id: &'static str, name: &str, size: f32, hover: gpui::Hsla| {
            slate::icon_button(id, name, size, hover)
                .on_mouse_down(MouseButton::Left, cx.listener(Self::press_button))
        };
        let maximized = window.is_maximized();
        let dark = self.state.dark_mode;
        let controls = div()
            .flex()
            .flex_shrink_0()
            .items_center()
            .gap(px(if f.compact { 0. } else { 6. }))
            .child(
                control("toggle-dark-mode", if dark { "sun" } else { "moon" }, 16., slate::wash())
                    .on_click(cx.listener(|view, _, _, cx| view.toggle_dark_mode(cx)))
                    .tooltip(crate::meter_tooltip::text(if dark {
                        "Switch to light mode"
                    } else {
                        "Switch to dark mode"
                    })),
            )
            .child(div().w(px(1.)).h(px(18.)).flex_shrink_0().bg(slate::hairline()))
            .child(
                control("minimize-launcher", "minus", 16., slate::wash())
                    .on_click(|_, window, _| window.minimize_window())
                    .tooltip(crate::meter_tooltip::text("Minimize")),
            )
            .child(
                control("maximize-launcher", if maximized { "restore" } else { "square" }, 13., slate::wash())
                    .on_click(cx.listener(|view, _, window, _| view.toggle_maximize(window)))
                    .tooltip(crate::meter_tooltip::text(if maximized { "Restore" } else { "Maximize" })),
            )
            .child(
                control("close-launcher", "close", 17., slate::alpha(slate::rust(), 0.18))
                    .on_click(cx.listener(|view, _, _, cx| view.request_close(cx)))
                    .tooltip(crate::meter_tooltip::text("Close")),
            );
        div()
            .id("launcher-titlebar")
            .h(px(74.))
            .w_full()
            .flex_shrink_0()
            .pl(px(f.edge))
            .pr(px(if f.compact { 8. } else { 18. }))
            .flex()
            .items_center()
            .justify_between()
            .gap(px(12.))
            .border_b_1()
            .border_color(rgb(slate::rule()))
            .text_size(px(14.))
            .font_weight(FontWeight::SEMIBOLD)
            .child(nav)
            .child(controls)
            .on_mouse_down(MouseButton::Left, cx.listener(Self::press_frame))
            .into_any_element()
    }

    /// A new version of the app, above the page that is open.
    fn update_notice(&self, f: Frame, cx: &mut Context<Self>) -> Option<gpui::Div> {
        if !self.update_banner || self.state.auto_updates_off || self.tab == Tab::Settings {
            return None;
        }
        let card = div()
            .mx(px(f.side))
            .mt(px(14.))
            .px(px(18.))
            .py(px(12.))
            .flex()
            .items_center()
            .flex_shrink_0()
            .gap(px(14.))
            .rounded(px(17.))
            .border_1()
            .border_color(rgb(slate::peach_edge()))
            .bg(rgb(slate::peach_well()))
            .text_size(px(14.))
            .line_height(px(20.));
        let (latest, page, notes, download) = match &self.update_status {
            UpdateStatus::Available { latest, page, notes, download } => (latest, page, notes, download),
            UpdateStatus::Downloading { latest, transfer } => {
                // As tall as with a button, which it has before and after.
                return Some(card.child(download_line(app_download(latest, *transfer), *transfer, false).flex_1().h(px(41.))));
            }
            UpdateStatus::Ready { version } => {
                let can_restart = self.state.engine.is_none() && self.update_install.is_some();
                return Some(
                    card.child(div().flex_1().min_w_0().child(if can_restart {
                        format!("Version {version} is ready. Restart now or install it the next time you open Rust Toolbox.")
                    } else {
                        format!("Version {version} is ready. It installs the next time you open Rust Toolbox.")
                    }))
                    .when(can_restart, |card| {
                        card.child(
                            slate::button("notice-restart-to-update", Kind::Primary, true)
                                .child(slate::icon("refresh", slate::on_primary(), 17.))
                                .child("Restart now")
                                .on_click(cx.listener(|view, _, _, cx| view.restart_to_update(cx))),
                        )
                    }),
                );
            }
            UpdateStatus::Failed(error) => {
                return Some(
                    card.child(div().flex_1().min_w_0().text_color(rgb(slate::bad())).child(error.clone())).child(
                        slate::button("retry-update-check", Kind::Outline, true)
                            .child("Check again")
                            .on_click(cx.listener(|view, _, _, cx| view.check_for_updates(false, cx))),
                    ),
                )
            }
            _ => return None,
        };
        let link = page.clone();
        let can_download = download.is_some();
        let url = page.clone();
        Some(
            card.child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .flex_wrap()
                            .gap(px(14.))
                            .child(
                                div()
                                    .font_weight(FontWeight::BOLD)
                                    .text_size(px(16.))
                                    .child(format!("Rust Toolbox {latest} is available")),
                            )
                            .child(
                                div()
                                    .id("release-notes")
                                    .cursor_pointer()
                                    .tab_index(0)
                                    .focus_visible(slate::ring)
                                    .text_size(px(13.))
                                    .text_color(rgb(slate::rust()))
                                    .underline()
                                    .child("Full release notes")
                                    .on_click(move |_, _, cx| cx.open_url(&link)),
                            ),
                    )
                    .child(div().text_size(px(13.)).text_color(rgb(slate::copy())).child(notes.clone())),
            )
            .child(slate::button("update-later", Kind::Plain, true).child("Later").on_click(cx.listener(
                |view, _, _, cx| {
                    if matches!(view.update_status, UpdateStatus::Available { .. }) {
                        view.update_banner = false;
                        cx.notify();
                    }
                },
            )))
            .child(
                slate::button("download-update", Kind::Primary, true)
                    .child(slate::icon("download", slate::on_primary(), 17.))
                    .child(if can_download { "Download update" } else { "Open release page" })
                    .on_click(cx.listener(move |view, _, _, cx| {
                        if can_download {
                            view.download_update(cx);
                        } else {
                            cx.open_url(&url);
                        }
                    })),
            ),
        )
    }

    /// The settings of one mod, below its name.
    fn mod_settings_page(&self, f: Frame, page: &ModSettingsTab, cx: &mut Context<Self>) -> AnyElement {
        let saving = page.id == "dynamic-day" && self.day_busy;
        let (title, tools, body) = match &page.editor {
            None => (page.title.clone(), Vec::new(), self.dynamic_day_page(Palette::slate(), cx)),
            Some(editor) => {
                let (title, tools) = editor.update(cx, |editor, cx| {
                    editor.set_slate(cx);
                    (editor.title(), editor.heading_tools(cx))
                });
                (title, tools, div().size_full().min_h_0().child(editor.clone()).into_any_element())
            }
        };
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(
                slate::heading(title, None).children(tools).child(
                    slate::button("back-to-mods", Kind::Outline, !saving)
                        .child(slate::icon("arrow-left", slate::ink(), 17.))
                        .child(if f.compact { "Back" } else { "Back to My Mods" })
                        .when(!saving, |button| {
                            button.on_click(cx.listener(|view, _, window, cx| {
                                view.close_mod_settings(cx);
                                if view.mod_settings_tab.is_none() {
                                    view.focus.focus(window, cx);
                                }
                            }))
                        }),
                ),
            )
            .child(div().flex_1().min_h_0().child(body))
            .into_any_element()
    }
    fn packet_logger_page(&self, cx: &mut Context<Self>) -> AnyElement {
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(
                slate::heading("Packet Logger", None).child(
                    slate::button("back-from-logger", Kind::Outline, true)
                        .child(slate::icon("arrow-left", slate::ink(), 17.))
                        .child("Back")
                        .on_click(cx.listener(|view, _, _, cx| {
                            view.show_logger = false;
                            cx.notify();
                        })),
                ),
            )
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .p(px(14.))
                    .rounded(px(17.))
                    .border_1()
                    .border_color(rgb(slate::log_edge()))
                    .bg(rgb(slate::log()))
                    .overflow_hidden()
                    .child(self.logger.clone()),
            )
            .into_any_element()
    }
}

include!("launcher_mods.rs");
include!("launcher_store.rs");
include!("launcher_log.rs");
include!("launcher_settings.rs");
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
        if self.focus_lost.is_none() {
            self.focus_lost = Some(cx.on_focus_lost(window, |view, window, cx| view.focus.focus(window, cx)));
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
        slate::set_dark(self.state.dark_mode);
        self.refresh_view_caches();
        let size = window.viewport_size();
        let f = Frame::new(f32::from(size.width), f32::from(size.height));
        self.gear.update(cx, |gear, cx| {
            gear.set_running(self.gear_running() && !self.hidden, cx)
        });
        let editor = self.mod_settings_tab.as_ref().filter(|_| self.tab == Tab::ModSettings);
        // My Mods reaches the edge of the window, because of the panel beside its list.
        let mut to_the_edge = false;
        let content = if self.show_logger {
            self.packet_logger_page(cx)
        } else {
            match (self.tab, editor) {
                (Tab::Logs, _) => self.log_page(f, window, cx),
                (Tab::Store, _) => self.store_page(f, window, cx),
                (Tab::Settings, _) => self.settings_page(f, window, cx),
                (Tab::ModSettings, Some(page)) => self.mod_settings_page(f, page, cx),
                (Tab::Mods | Tab::ModSettings, _) => {
                    to_the_edge = true;
                    self.mods_page(f, window, cx)
                }
            }
        };
        let round = if window.is_maximized() { 0. } else { 14. };
        let workspace = div()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .flex_col()
            .rounded_r(px(round))
            .bg(rgb(slate::ivory()))
            .child(self.top_row(f, window, cx))
            .children(self.update_notice(f, cx))
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .tab_group()
                    .when(!to_the_edge, |d| d.px(px(f.side)).pb(px(25.)))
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
            .rounded(px(round))
            .overflow_hidden()
            .font_family("Segoe UI")
            .text_size(px(14.))
            .text_color(rgb(slate::ink()))
            .flex()
            .child(self.sidebar(f, round, cx))
            .child(workspace)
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
mod frame_tests {
    use super::*;

    #[test]
    fn every_window_size_leaves_room_for_the_page() {
        let full = Frame::new(1280., 780.);
        assert_eq!((full.sidebar, full.gear, full.edge, full.side), (264., 202., 26., 32.));
        assert_eq!((full.page, full.sheet, full.compact), (952., false, false));
        // The window opens at this size, and can be made as small as the second one.
        assert!(!Frame::new(1295., 708.).sheet);
        let least = Frame::new(900., 600.);
        assert_eq!((least.sidebar, least.side), (212., 18.));
        assert!(least.sheet && least.compact && least.gear >= 144.);
        for width in 900..2600 {
            for height in [600., 708., 1400.] {
                let f = Frame::new(width as f32, height);
                assert!(f.page > 640. && f.gear <= f.sidebar - 60., "{width}: {f:?}");
                // Beside the panel the list keeps its width; otherwise the panel lies over it.
                assert!(f.sheet || width as f32 - f.sidebar - Frame::INSPECTOR >= 620.);
            }
        }
    }
    #[test]
    fn the_window_over_the_game_keeps_its_look() {
        let look = Launcher::game_menu_look("#000000");
        assert_eq!((look.back, look.ink, look.muted, look.accent), (0x14161a, 0xf4f6f9, 0xced5df, 0xf4a479));
        let bright = Launcher::game_menu_look("#f0f0f0");
        assert_eq!((bright.back, bright.ink, bright.accent), (0xf0f0f0, 0x233243, 0xb34f21));
    }
}
