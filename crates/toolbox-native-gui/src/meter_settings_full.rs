//! Original settings sections, backed by the native preference model.
use crate::meter_theme as theme;
use crate::{
    meter::color,
    text_field::{TextEvent, TextField},
};
use gpui::{
    canvas, div, prelude::*, px, relative, rgb, rgba, size, Bounds, Context, DispatchPhase, Entity,
    FocusHandle, HitboxBehavior, KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent,
    Window, WindowBackgroundAppearance, WindowBounds, WindowOptions,
};
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex},
};
use toolbox_native::{
    frontend::Controller,
    shinra::{presentation::Metric, ExportKind, Preferences},
};
fn icon(name: &str, pixels: f32, tint: u32) -> gpui::Svg {
    crate::meter::icon(&format!("settings-{name}"), pixels, tint)
}

enum Field {
    Toggle(&'static str, &'static str, bool),
    Number(&'static str, &'static str, f64, f64, f64, bool),
    Text(&'static str, &'static str),
    Disabled(&'static str, &'static str),
    Key(&'static str, &'static str),
    Action(&'static str, &'static str, bool),
}
pub struct MeterSettings {
    controller: Arc<Mutex<Controller>>,
    id: u64,
    draft: Preferences,
    page: usize,
    expanded_preset: Option<usize>,
    initial_size_applied: bool,
    dragging_slider: Option<(&'static str, f64, f64, f64)>,
    export_menu: bool,
    github_menu: bool,
    color_picker: Option<(&'static str, &'static str)>,
    metric_picker: Option<(&'static str, usize)>,
    metric_picker_at: Option<gpui::Point<gpui::Pixels>>,
    inputs: BTreeMap<String, Entity<TextField>>,
    /// What went wrong, or what worked. Only one of them is set, and it goes away by itself.
    status: Option<String>,
    done: Option<String>,
    fade: Option<gpui::Task<()>>,
    focus: FocusHandle,
    recording: Option<String>,
    token_shown: Option<usize>,
    scroll: gpui::ScrollHandle,
    /// The server that was just added, until its first box has the keyboard.
    new_server: Option<usize>,
}
const PAGES: [(&str, &str); 13] = [
    ("Home", "Svg.Home"),
    ("Detection", "Svg.Detection"),
    ("Meter window", "Svg.UI"),
    ("Row layout", "Svg.Layout"),
    ("Text to speech", "Svg.TTS"),
    ("Boss HP bar", "Svg.HPBar"),
    ("Realtime graph", "Svg.Graph"),
    ("Upload servers", "Svg.Servers"),
    ("Events", "Svg.Events"),
    ("Discord", "Svg.Discord"),
    ("Chat colors", "Svg.ChatColors"),
    ("Other", "Svg.Misc"),
    ("Hotkeys", "Svg.Hotkeys"),
];
/// Each page's title and the one line under it.
const PAGE_NOTES: [(&str, &str); 13] = [
    ("Home", "Quick actions for the meter and this fight."),
    ("Detection", "What the meter counts, and how it finds bosses."),
    ("Meter window", "How the meter window behaves and looks."),
    ("Row layout", "Pick the columns each role shows on the meter."),
    ("Text to speech", "How your spoken alerts sound."),
    ("Boss HP bar", "The boss health window shown during fights."),
    ("Realtime graph", "The damage graph under the meter rows."),
    ("Upload servers", "Fights are sent to every server that's on."),
    ("Events", "Chat lines, alerts and sounds during play."),
    ("Discord", "What your Discord profile shows while you play."),
    ("Chat colors", "Colors for each channel in the chat box."),
    ("Other", "Exports, refresh rate and window memory."),
    ("Hotkeys", "Keyboard shortcuts and stat pasting."),
];
const SIDEBAR_WIDTH: f32 = 190.;
const TITLE_HEIGHT: f32 = 40.;
const MESSAGE_TIME: std::time::Duration = std::time::Duration::from_secs(5);
/// The file's name, and under it the folder it is in.
fn saved_message(path: &std::path::Path) -> String {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let folder = path.parent().unwrap_or(path).to_string_lossy().replace('/', "\\");
    format!("Saved {name}\nIn {folder}")
}
/// One message for all the servers something was sent to.
fn upload_message(what: &str, results: Vec<Result<String, String>>) -> Result<String, String> {
    let failed = results.iter().any(Result::is_err);
    let lines: Vec<_> = results.into_iter().map(|result| result.unwrap_or_else(|error| error)).collect();
    if lines.is_empty() {
        return Err("No upload server is on\nTurn one on in Upload servers.".into());
    }
    let title = if failed { "upload failed" } else { "uploaded" };
    let text = format!("{what} {title}\n{}", lines.join("\n"));
    if failed { Err(text) } else { Ok(text) }
}
impl MeterSettings {
    pub fn open(
        controller: Arc<Mutex<Controller>>,
        id: u64,
        cx: &mut gpui::App,
    ) -> anyhow::Result<()> {
        Self::open_page(controller, id, 0, true, cx)?;
        Ok(())
    }

    pub(super) fn open_page(
        controller: Arc<Mutex<Controller>>, id: u64, page: usize, visible: bool, cx: &mut gpui::App,
    ) -> anyhow::Result<gpui::WindowHandle<Self>> {
        let draft = controller.lock().unwrap().meter_preferences()?;
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                    None,
                    size(px(800.), px(600.)),
                    cx,
                ))),
                show: visible,
                focus: visible,
                titlebar: None,
                is_resizable: false,
                window_background: WindowBackgroundAppearance::Opaque,
                ..Default::default()
            },
            move |window, cx| {
                window.set_window_title("Shinra Meter settings");
                cx.new(|cx: &mut Context<Self>| {
                    if visible { cx.on_release(|view, _| view.save()).detach(); }
                    Self {
                        controller,
                        id,
                        draft,
                        page,
                        expanded_preset: None,
                        initial_size_applied: false,
                        dragging_slider: None,
                        export_menu: false,
                        github_menu: false,
                        color_picker: None,
                        metric_picker: None,
                        metric_picker_at: None,
                        scroll: Default::default(),
                        new_server: None,
                        inputs: BTreeMap::new(),
                        status: None,
                        done: None,
                        fade: None,
                        focus: cx.focus_handle(),
                        recording: None,
                        token_shown: None,
                    }
                })
            },
        )
    }
    fn sync_window_positions(&mut self, current: &Preferences) {
        self.draft.appearance.x = current.appearance.x;
        self.draft.appearance.y = current.appearance.y;
        self.draft.advanced.boss_gauge.x = current.advanced.boss_gauge.x;
        self.draft.advanced.boss_gauge.y = current.advanced.boss_gauge.y;
        self.draft.advanced.debuffs.x = current.advanced.debuffs.x;
        self.draft.advanced.debuffs.y = current.advanced.debuffs.y;
        self.draft.advanced.history.x = current.advanced.history.x;
        self.draft.advanced.history.y = current.advanced.history.y;
        self.draft.advanced.popup_notification.x = current.advanced.popup_notification.x;
        self.draft.advanced.popup_notification.y = current.advanced.popup_notification.y;
    }
    fn save(&mut self) {
        let current = { self.controller.lock().unwrap().meter_preferences() };
        if let Ok(current) = current {
            self.sync_window_positions(&current);
        }
        let c = self.controller.lock().unwrap();
        if let Err(error) = c.set_meter_preferences(self.id, self.draft.clone()) {
            c.note("ERROR", format!("[Shinra] Saving preferences: {error:#}"));
        }
    }
    fn value(&self, path: &str) -> serde_json::Value {
        let value = serde_json::to_value(&self.draft).unwrap();
        value
            .pointer(&format!("/{}", path.replace('.', "/")))
            .cloned()
            .unwrap_or_default()
    }
    fn set(&mut self, path: &str, value: serde_json::Value, cx: &mut Context<Self>) {
        let mut draft = serde_json::to_value(&self.draft).unwrap();
        let Some(current) = draft.pointer_mut(&format!("/{}", path.replace('.', "/"))) else {
            return;
        };
        *current = value;
        match serde_json::from_value::<Preferences>(draft) {
            Err(error) => self.status = Some(error.to_string()),
            Ok(mut draft) => {
                if path == "appearance.main_opacity" {
                    draft.appearance.detail_opacity = draft.appearance.main_opacity;
                }
                if let Err(error) = draft.validate() {
                    self.status = Some(format!("{error:#}"));
                } else {
                    let current = self.controller.lock().unwrap().meter_preferences();
                    self.draft = draft;
                    if let Ok(current) = current {
                        self.sync_window_positions(&current);
                    }
                    self.status = self
                        .controller
                        .lock()
                        .unwrap()
                        .update_meter_preferences(self.id, self.draft.clone(), false)
                        .err()
                        .map(|error| format!("{error:#}"));
                }
            }
        }
        cx.notify();
    }
    fn number(&mut self, path: &str, step: f64, value: f64, cx: &mut Context<Self>) {
        let quantized = if step < 1.0 {
            (value * 100.0).round() / 100.0
        } else {
            value.round()
        };
        let original = self.value(path);
        let value = if original.is_u64() {
            serde_json::json!(quantized.max(0.) as u64)
        } else if original.is_i64() {
            serde_json::json!(quantized as i64)
        } else {
            serde_json::json!(quantized as f32)
        };
        self.set(path, value, cx);
    }
    fn fields(&self) -> Vec<Field> {
        use Field::*;
        match self.page {
            0 | 3 | 7 | 10 => Vec::new(),
            1 => vec![
                Disabled("Capture mode", "Toolbox"),
                Toggle("advanced.low_priority", "Low process priority", true),
                Toggle("combat.bosses_only", "Count only bosses", true),
                Toggle(
                    "detect_bosses_by_gauge",
                    "Detect bosses by HP bar",
                    true,
                ),
                Toggle("combat.party_only", "Count only party members", true),
                Toggle(
                    "advanced.ignore_packets_threshold",
                    "Ignore packet threshold",
                    true,
                ),
                Number(
                    "combat.idle_reset_seconds",
                    "Reset after idle (s, 0 = off)",
                    0.,
                    600.,
                    1.,
                    true,
                ),
                Text("language", "Data language"),
            ],
            2 => vec![
                Toggle("advanced.aggro_timer", "Start timer at first aggro", true),
                Toggle(
                    "combat.boss_must_be_hit_by_me",
                    "Only bosses I hit",
                    true,
                ),
                Toggle("click_through", "Click-through", true),
                Toggle(
                    "advanced.invisible_when_no_stats",
                    "Hide when there's no fight",
                    true,
                ),
                Toggle("advanced.always_visible", "Always show", true),
                Toggle("topmost", "Stay on top", true),
                Toggle("advanced.snap_to_borders", "Snap to screen edges", true),
                Toggle(
                    "advanced.self_on_top",
                    "Show me first",
                    true,
                ),
                Number(
                    "shown_players",
                    "Players shown",
                    1.,
                    30.,
                    1.,
                    true,
                ),
                Number(
                    "appearance.main_opacity",
                    "Meter opacity",
                    0.,
                    1.,
                    0.01,
                    true,
                ),
                Number(
                    "appearance.detail_opacity",
                    "Other windows opacity",
                    0.1,
                    1.,
                    0.01,
                    true,
                ),
                Number("scale", "Scale", 0.1, 5., 0.1, true),
            ],
            4 => vec![
                Toggle("advanced.tts_truncate", "Shorten long messages", true),
                Number(
                    "advanced.tts_max_size",
                    "Longest message (characters)",
                    10.,
                    200.,
                    1.,
                    true,
                ),
                Action("test-alert", "Test alert", self.draft.advanced.notifications),
            ],
            5 => vec![
                Toggle("advanced.boss_gauge.visible", "Show boss HP bar", true),
                Toggle(
                    "advanced.no_abnormals_in_hud",
                    "Hide debuff icons under the bar",
                    self.draft.advanced.boss_gauge.visible,
                ),
            ],
            6 => {
                let enabled = self.draft.advanced.graph.enabled;
                let is_cma = format!("{:?}", self.draft.advanced.graph.mode) == "CMA";
                vec![
                    Toggle("advanced.graph.enabled", "Show graph", true),
                    Action("graph-mode", "Graph mode", enabled),
                    Number(
                        "advanced.graph.displayed_interval",
                        "Time shown (s)",
                        0.,
                        600.,
                        1.,
                        enabled,
                    ),
                    Number(
                        "advanced.graph.cma_seconds",
                        "Averaging window (s)",
                        1.,
                        60.,
                        1.,
                        enabled && is_cma,
                    ),
                    Toggle("advanced.graph.animated", "Animate", enabled),
                ]
            }
            8 => {
                let enabled = self.draft.advanced.notifications;
                vec![
                    Toggle(
                        "advanced.notifications",
                        "Chat and notifications",
                        true,
                    ),
                    Toggle(
                        "advanced.auto_disable_chat_when_overloaded",
                        "Turn off under heavy load",
                        enabled,
                    ),
                    Toggle("advanced.mute_sound", "Mute sound", enabled),
                    Toggle(
                        "advanced.copy_inspect",
                        "Copy /inspect on party requests",
                        enabled,
                    ),
                    Toggle(
                        "advanced.disable_party_event",
                        "Hide party events",
                        enabled,
                    ),
                    Toggle(
                        "advanced.show_afk_events_ingame",
                        "Show AFK events in game",
                        enabled,
                    ),
                    Toggle(
                        "advanced.popup_click_through",
                        "Click through notifications",
                        enabled,
                    ),
                    Number(
                        "advanced.popup_transparency",
                        "Notification transparency",
                        0.,
                        1.,
                        0.01,
                        enabled,
                    ),
                    Action("events", "Edit alerts", enabled),
                    Action("test-alert", "Test alert", enabled),
                ]
            }
            9 => {
                let enabled = self.draft.advanced.rich_presence;
                vec![
                    Toggle(
                        "advanced.rich_presence",
                        "Discord Rich Presence",
                        true,
                    ),
                    Toggle("advanced.rich_location", "Show location", enabled),
                    Toggle("advanced.rich_character", "Show character", enabled),
                    Toggle("advanced.rich_status", "Show status", enabled),
                    Toggle("advanced.rich_party", "Show party", enabled),
                ]
            }
            11 => vec![
                Toggle("advanced.export_packet_logs", "Save packet logs", true),
                Toggle("advanced.export_excel", "Auto-export to Excel", true),
                Toggle("advanced.export_json", "Auto-export to JSON", true),
                Number(
                    "advanced.excel_cma_seconds",
                    "Excel averaging window (s)",
                    1.,
                    60.,
                    1.,
                    true,
                ),
                Number("updates_per_second", "Updates per second", 1., 60., 1., true),
                Toggle(
                    "appearance.remember_position",
                    "Remember window position",
                    true,
                ),
                Toggle("advanced.show_time_left", "Show time left", true),
                Text("advanced.export_directory", "Export folder"),
                Text("advanced.export_path_template", "Export file name"),
            ],
            _ => vec![
                Toggle(
                    "hotkeys.remove_alt_enter",
                    "Turn off TERA's Alt+Enter",
                    true,
                ),
                Toggle("advanced.format_paste", "Format pasted text", true),
                Toggle("advanced.no_paste", "Copy only, don't paste", true),
                Number(
                    "advanced.paste_delay_ms",
                    "Wait before pasting (ms)",
                    0.,
                    600.,
                    1.,
                    true,
                ),
                Key("hotkeys.topmost", "Stay on top"),
                Key("hotkeys.click_through", "Click-through"),
                Key("hotkeys.paste", "Paste stats to chat"),
                Key("hotkeys.excel_save", "Save to Excel"),
                Key("hotkeys.reset", "Reset all fights"),
                Key("hotkeys.reset_current", "Reset this fight"),
                Action("copy-add", "Add copy preset", true),
            ],
        }
    }
    fn text(
        &mut self,
        path: String,
        current: String,
        is_color: bool,
        cx: &mut Context<Self>,
    ) -> Entity<TextField> {
        if let Some(input) = self.inputs.get(&path) {
            return input.clone();
        }
        let input = cx.new(|cx| {
            let mut input = TextField::new("", cx);
            input.set_text(current, cx);
            input
        });
        let key = path.clone();
        cx.subscribe(&input, move |view, _, event, cx| {
            if let TextEvent::Changed(text) = event {
                if is_color {
                    let text = text.trim().trim_start_matches('#');
                    if let Ok(color) = u32::from_str_radix(text, 16) {
                        if matches!(text.len(), 6 | 8) {
                            view.set(
                                &key,
                                serde_json::json!(if text.len() == 6 {
                                    color | 0xff000000
                                } else {
                                    color
                                }),
                                cx,
                            );
                        }
                    }
                } else {
                    view.set(&key, serde_json::json!(text), cx);
                }
            }
        })
        .detach();
        self.inputs.insert(path, input.clone());
        input
    }
    fn numeric_text(
        &mut self,
        path: String,
        current: String,
        float: bool,
        cx: &mut Context<Self>,
    ) -> Entity<TextField> {
        if let Some(input) = self.inputs.get(&path) {
            return input.clone();
        }
        let input = cx.new(|cx| {
            let mut input = TextField::new("", cx);
            input.set_text(current, cx);
            input
        });
        let key = path.clone();
        cx.subscribe(&input, move |view, _, event, cx| {
            if let TextEvent::Changed(text) = event {
                let text = text.trim();
                if float {
                    if let Ok(value) = text.parse::<f64>() {
                        if value.is_finite() && value >= 0. {
                            view.set(&key, serde_json::json!(value), cx);
                        }
                    }
                } else if let Ok(value) = text.parse::<usize>() {
                    view.set(&key, serde_json::json!(value), cx);
                }
            }
        })
        .detach();
        self.inputs.insert(path, input.clone());
        input
    }
    fn apply_draft(&mut self, cx: &mut Context<Self>) {
        if let Err(error) = self.draft.validate() {
            self.status = Some(format!("{error:#}"));
        } else {
            let current = self.controller.lock().unwrap().meter_preferences();
            if let Ok(current) = current {
                self.sync_window_positions(&current);
            }
            self.status = self
                .controller
                .lock()
                .unwrap()
                .update_meter_preferences(self.id, self.draft.clone(), false)
                .err()
                .map(|error| format!("{error:#}"));
            // One that is on screen changes along, also without a game.
            crate::meter_notify::Popup::sync_preferences(&Arc::new(self.draft.clone()), cx);
        }
        cx.notify();
    }
    fn checkbox(&self, checked: bool, enabled: bool) -> impl IntoElement {
        theme::switch(checked, 1.).when(!enabled, |switch| switch.opacity(0.45))
    }
    fn slider(
        &self,
        path: &'static str,
        label: &'static str,
        value: f64,
        min: f64,
        max: f64,
        step: f64,
        enabled: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let weak = cx.weak_entity();
        let ratio = ((value - min) / (max - min)).clamp(0., 1.) as f32;
        let formatted = if path.ends_with("opacity") || path.ends_with("transparency") {
            format!("{:.0}%", value * 100.)
        } else {
            let plain = format!("{value:.2}")
                .trim_end_matches('0')
                .trim_end_matches('.')
                .to_owned();
            if path == "scale" {
                format!("{plain}×")
            } else {
                plain
            }
        };
        let tint = if enabled { theme::ACCENT } else { theme::FAINT };
        div()
            .w(relative(0.5))
            .pr(px(24.))
            .py(px(8.))
            .flex()
            .flex_col()
            .gap(px(10.))
            .when(!enabled, |element| element.opacity(0.45))
            .child(
                div()
                    .flex()
                    .justify_between()
                    .gap_2()
                    .text_size(px(13.))
                    .child(label)
                    .child(div().font_weight(gpui::FontWeight::SEMIBOLD).child(formatted)),
            )
            .child(
                div()
                    .debug_selector(|| path.to_owned())
                    .relative()
                    .w_full()
                    .h(px(16.))
                    .when(enabled, |track| track.cursor_pointer())
                    .child(
                        div()
                            .absolute()
                            .left_0()
                            .right_0()
                            .top(px(6.))
                            .h(px(4.))
                            .rounded(px(2.))
                            .bg(theme::alpha(0xffffff, 0.16)),
                    )
                    .child(
                        div()
                            .absolute()
                            .left_0()
                            .top(px(6.))
                            .w(relative(ratio))
                            .h(px(4.))
                            .rounded(px(2.))
                            .bg(rgb(tint)),
                    )
                    .child(
                        div()
                            .absolute()
                            .top_0()
                            .left(relative(ratio))
                            .ml(px(-8.))
                            .size(px(16.))
                            .rounded_full()
                            .bg(rgb(theme::INK))
                            .border_3()
                            .border_color(theme::alpha(tint, 0.45)),
                    )
                    .child(
                        canvas(
                            |bounds, window, _| window.insert_hitbox(bounds, HitboxBehavior::Normal),
                            move |bounds, hitbox, window, _| {
                                let width = f32::from(bounds.size.width).max(1.);
                                let view = weak.clone();
                                let hit = hitbox.clone();
                                window.on_mouse_event(
                                    move |event: &MouseDownEvent, phase, window, cx| {
                                        if enabled && phase == DispatchPhase::Bubble
                                            && event.button == MouseButton::Left
                                            && hit.is_hovered(window)
                                        {
                                            let fraction = (f32::from(
                                                event.position.x - bounds.left(),
                                            ) / width)
                                                .clamp(0., 1.)
                                                as f64;
                                            let v = ((min + fraction * (max - min)) / step).round()
                                                * step;
                                            let _ = view.update(cx, |view, cx| {
                                                view.dragging_slider = Some((path, min, max, step));
                                                view.number(path, step, v.clamp(min, max), cx);
                                            });
                                            cx.stop_propagation();
                                        }
                                    },
                                );
                                let view = weak.clone();
                                window.on_mouse_event(
                                    move |event: &MouseMoveEvent, phase, _, cx| {
                                        if enabled && phase == DispatchPhase::Bubble {
                                            let _ = view.update(cx, |view, cx| {
                                                if view
                                                    .dragging_slider
                                                    .is_some_and(|(p, ..)| p == path)
                                                {
                                                    if event.pressed_button
                                                        == Some(MouseButton::Left)
                                                    {
                                                        let fraction = (f32::from(
                                                            event.position.x - bounds.left(),
                                                        ) / width)
                                                            .clamp(0., 1.)
                                                            as f64;
                                                        let v =
                                                            ((min + fraction * (max - min)) / step)
                                                                .round()
                                                                * step;
                                                        view.number(
                                                            path,
                                                            step,
                                                            v.clamp(min, max),
                                                            cx,
                                                        );
                                                        cx.stop_propagation();
                                                    } else {
                                                        view.dragging_slider = None;
                                                        cx.notify();
                                                    }
                                                }
                                            });
                                        }
                                    },
                                );
                            },
                        )
                        .absolute()
                        .left_0()
                        .top_0()
                        .size_full(),
                    ),
            )
    }
    /// Shows and plays a sample alert, the same way a real one is.
    fn test_alert(&mut self, cx: &mut Context<Self>) {
        let alert = crate::meter_notify::test_alert();
        let sound = alert.sound.clone();
        let shown = crate::meter_notify::Popup::show(
            self.controller.clone(),
            self.id,
            &self.draft,
            vec![alert],
            cx,
        );
        if let Err(error) = shown {
            self.status = Some(format!("{error:#}"));
            return;
        }
        if self.draft.advanced.mute_sound {
            self.status = Some("Sound is off. Turn off Mute sound on the Events page to hear alerts.".into());
            return;
        }
        let Some(sound) = sound else { return };
        self.done = Some("Playing the test alert…".into());
        let resources = self.controller.lock().unwrap().meter_resources();
        let played = crate::meter_notify::play_in_background(
            sound,
            resources,
            self.draft.clone(),
            self.controller.clone(),
        );
        cx.spawn(async move |view, cx| {
            let result = match played.recv().await {
                Ok(Err(error)) => Err(format!("The sound could not play\n{error}")),
                _ => Ok("Test alert played\nHeard nothing? Check Rust Toolbox in the Windows volume mixer.".into()),
            };
            let _ = view.update(cx, |view, cx| view.tell(result, cx));
        })
        .detach();
    }
    /// Shows a message in place of the one before. The first line is its title.
    fn tell(&mut self, message: Result<String, String>, cx: &mut Context<Self>) {
        self.clear_message();
        match message {
            Ok(text) => self.done = Some(text),
            Err(text) => self.status = Some(text),
        }
        cx.notify();
    }
    fn clear_message(&mut self) {
        self.status = None;
        self.done = None;
        self.fade = None;
    }
    /// The message at the bottom of the window. It starts to count down when it is drawn.
    fn message(&mut self, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        let (text, good) = match (&self.status, &self.done) {
            (Some(text), _) => (text.clone(), false),
            (None, Some(text)) => (text.clone(), true),
            (None, None) => {
                self.fade = None;
                return None;
            }
        };
        if self.fade.is_none() {
            self.fade = Some(cx.spawn(async move |view, cx| {
                cx.background_executor().timer(MESSAGE_TIME).await;
                let _ = view.update(cx, |view, cx| {
                    view.clear_message();
                    cx.notify();
                });
            }));
        }
        let text = if ["Start the engine first", "Meter session is closed"].contains(&text.as_str()) {
            "Log in to the game first\nThis works while you are playing.".to_owned()
        } else {
            text
        };
        let (title, detail) = text.split_once('\n').unwrap_or((&text, ""));
        let tint = if good { theme::GOOD } else { theme::WARN };
        Some(
            div()
                .id("message")
                .debug_selector(|| "message".to_owned())
                .occlude()
                .absolute()
                .left(px(SIDEBAR_WIDTH + 28.))
                .right(px(28.))
                .bottom(px(44.))
                .pl(px(12.))
                .pr(px(6.))
                .py(px(9.))
                .rounded(px(10.))
                .bg(rgb(0x1d2228))
                .border_1()
                .border_color(theme::alpha(tint, 0.45))
                .shadow_lg()
                .flex()
                .items_center()
                .gap(px(11.))
                .child(
                    div()
                        .size(px(28.))
                        .flex_shrink_0()
                        .rounded(px(8.))
                        .bg(theme::alpha(tint, 0.16))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(theme::glyph(if good { "check" } else { "alert" }, 15., tint)),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(px(1.))
                        .child(div().font_weight(gpui::FontWeight::SEMIBOLD).child(title.to_owned()))
                        .when(!detail.is_empty(), |lines| {
                            lines.child(
                                div()
                                    .text_size(px(12.))
                                    .text_color(rgb(theme::MUTED))
                                    .child(detail.to_owned()),
                            )
                        }),
                )
                .child(
                    theme::icon_button("close-message", 1.)
                        .size(px(26.))
                        .child(theme::glyph("close", 13., theme::MUTED))
                        .on_click(cx.listener(|view, _, _, cx| {
                            view.clear_message();
                            cx.notify();
                        })),
                )
                .into_any_element(),
        )
    }
    /// Logging in again starts a new meter session; the buttons then belong to that one.
    fn follow_session(&mut self) {
        let meters = self.controller.lock().unwrap().meters();
        if !meters.iter().any(|view| view.id == self.id) {
            if let Some(view) = meters.first() {
                self.id = view.id;
            }
        }
    }
    fn action(&mut self, action: &str, cx: &mut Context<Self>) {
        self.follow_session();
        self.clear_message();
        match action {
            "test-alert" => self.test_alert(cx),
            "pause" | "reset" => {
                let c = self.controller.lock().unwrap();
                let paused = c
                    .meters()
                    .iter()
                    .find(|view| view.id == self.id)
                    .is_some_and(|view| view.paused);
                self.status = c
                    .meter_action(
                        self.id,
                        if action == "reset" {
                            "reset"
                        } else if paused {
                            "resume"
                        } else {
                            "pause"
                        },
                    )
                    .err()
                    .map(|e| format!("{e:#}"));
            }
            "excel" | "json" => {
                let task = self.controller.lock().unwrap().prepare_meter_export(
                    self.id,
                    if action == "excel" {
                        ExportKind::Excel
                    } else {
                        ExportKind::Json
                    },
                );
                match task {
                    Err(e) => self.status = Some(format!("{e:#}")),
                    Ok(task) => {
                        self.done = Some("Saving this fight…".into());
                        cx.spawn(async move |view, cx| {
                            let result = cx
                                .background_executor()
                                .spawn(async move { task.execute() })
                                .await;
                            let message = match result {
                                Ok(path) => Ok(saved_message(&path)),
                                Err(error) => Err(format!("Could not save this fight\n{error:#}")),
                            };
                            let _ = view.update(cx, |view, cx| view.tell(message, cx));
                        })
                        .detach();
                    }
                }
            }
            "history" => {
                self.status = crate::meter_history::History::open(self.controller.clone(), cx)
                    .err()
                    .map(|e| format!("{e:#}"))
            }
            "events" => {
                self.status = crate::meter_events_editor::Editor::open(self.controller.clone(), cx)
                    .err()
                    .map(|error| format!("{error:#}"))
            }
            "chat" => {
                self.status = crate::meter_chat::Chat::open(self.controller.clone(), self.id, cx)
                    .err()
                    .map(|error| format!("{error:#}"))
            }
            "upload" => {
                match self
                    .controller
                    .lock()
                    .unwrap()
                    .prepare_meter_uploads(self.id)
                {
                    Err(error) => self.status = Some(format!("{error:#}")),
                    Ok(tasks) => {
                        cx.spawn(async move |view, cx| {
                            let results = cx
                                .background_executor()
                                .spawn(async move {
                                    tasks
                                        .into_iter()
                                        .map(|task| {
                                            task.execute().map_err(|error| format!("{error:#}"))
                                        })
                                        .collect::<Vec<_>>()
                                })
                                .await;
                            let message = upload_message("Fight", results);
                            let _ = view.update(cx, |view, cx| view.tell(message, cx));
                        })
                        .detach();
                    }
                }
            }
            "upload-glyphs" => {
                match self
                    .controller
                    .lock()
                    .unwrap()
                    .prepare_meter_glyph_uploads(self.id)
                {
                    Err(error) => self.status = Some(format!("{error:#}")),
                    Ok(tasks) => {
                        cx.spawn(async move |view, cx| {
                            let results = cx
                                .background_executor()
                                .spawn(async move {
                                    tasks
                                        .into_iter()
                                        .map(|task| {
                                            let host = Self::server_host(&task.server.glyph_url);
                                            task.execute()
                                                .map(|_| format!("Sent to {host}"))
                                                .map_err(|error| format!("{host}: {error:#}"))
                                        })
                                        .collect::<Vec<_>>()
                                })
                                .await;
                            let message = upload_message("Glyph build", results);
                            let _ = view.update(cx, |view, cx| view.tell(message, cx));
                        })
                        .detach();
                    }
                }
            }
            "graph-mode" => {
                let mode = if format!("{:?}", self.draft.advanced.graph.mode) == "CMA" {
                    "DPS"
                } else {
                    "CMA"
                };
                self.set("advanced.graph.mode", serde_json::json!(mode), cx);
            }
            "discord" => cx.open_url("https://discord.gg/anUXQTp"),
            "github" => cx.open_url("https://github.com/neowutran/ShinraMeter"),
            "wiki" => cx.open_url("https://github.com/neowutran/ShinraMeter/wiki"),
            "patch" => cx.open_url("https://github.com/neowutran/ShinraMeter/wiki/Patch-note"),
            "issues" => cx.open_url("https://github.com/neowutran/ShinraMeter/issues"),
            "close" => crate::meter::MeterWindow::close(cx),
            "server-add" => {
                self.draft.advanced.servers.push(Default::default());
                self.new_server = Some(self.draft.advanced.servers.len() - 1);
                self.scroll.scroll_to_bottom();
                self.inputs.clear();
                self.apply_draft(cx);
            }
            "copy-add" => {
                self.draft.hotkeys.copies.push(Default::default());
                self.expanded_preset = Some(self.draft.hotkeys.copies.len() - 1);
                self.inputs.clear();
                self.apply_draft(cx);
            }
            _ => {}
        }
        cx.notify();
    }
    fn field(&mut self, field: Field, cx: &mut Context<Self>) -> gpui::AnyElement {
        let row = div()
            .w_full()
            .min_h(px(40.))
            .flex()
            .items_center()
            .gap_3()
            .text_size(px(13.));
        match field {
            Field::Toggle(path, label, enabled) => {
                let on = self.value(path).as_bool().unwrap_or(false);
                div()
                    .id(path)
                    .debug_selector(|| path.to_owned())
                    .w(relative(0.5))
                    .min_h(px(38.))
                    .pr(px(12.))
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .text_size(px(13.))
                    .when(!enabled, |element| element.opacity(0.45))
                    .when(enabled, |element| element.cursor_pointer())
                    .child(theme::switch(on, 1.))
                    .child(div().flex_1().min_w_0().child(label))
                    .on_click(cx.listener(move |view, _, _, cx| {
                        if enabled {
                            view.set(path, serde_json::json!(!on), cx);
                        }
                    }))
                    .into_any_element()
            }
            Field::Number(path, label, min, max, step, enabled) => {
                let value = self.value(path).as_f64().unwrap_or(min);
                self.slider(path, label, value, min, max, step, enabled, cx)
                    .into_any_element()
            }
            Field::Text(path, label) => {
                let value = self.value(path).as_str().unwrap_or("").to_owned();
                let input = self.text(path.into(), value, false, cx);
                row.child(div().flex_1().text_color(rgb(theme::MUTED)).child(label))
                    .child(theme::field_box(1.).w(px(300.)).child(div().flex_1().min_w_0().overflow_hidden().child(input)))
                    .into_any_element()
            }
            Field::Disabled(label, value) => row
                .child(div().flex_1().text_color(rgb(theme::MUTED)).child(label))
                .child(
                    div()
                        .w(px(300.))
                        .h(px(32.))
                        .px(px(10.))
                        .rounded(px(7.))
                        .border_1()
                        .border_color(theme::alpha(0xffffff, 0.08))
                        .flex()
                        .items_center()
                        .text_color(rgb(theme::FAINT))
                        .child(value),
                )
                .into_any_element(),
            Field::Key(path, label) => {
                let binding: toolbox_native::shinra::hotkeys::Hotkey =
                    serde_json::from_value(self.value(path)).unwrap_or_default();
                let active = self.recording.as_deref() == Some(path);
                let text = binding.label();
                let unset = text.is_empty() || text == "None";
                let mut keys = div()
                    .w(px(220.))
                    .h(px(32.))
                    .px(px(8.))
                    .rounded(px(7.))
                    .border_1()
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .text_size(px(12.5));
                keys = if active {
                    keys.border_color(rgb(theme::ACCENT))
                        .bg(theme::alpha(theme::ACCENT, 0.1))
                        .text_color(rgb(theme::ACCENT))
                        .child("Press a shortcut…")
                } else if unset {
                    keys.border_color(theme::alpha(0xffffff, 0.12))
                        .text_color(rgb(theme::FAINT))
                        .child("Not set")
                } else {
                    let mut keys = keys.border_color(theme::alpha(0xffffff, 0.12));
                    for (index, part) in text.split('+').map(str::trim).enumerate() {
                        if index > 0 {
                            keys = keys.child(div().text_color(rgb(theme::FAINT)).child("+"));
                        }
                        keys = keys.child(
                            div()
                                .h(px(22.))
                                .px(px(7.))
                                .rounded(px(5.))
                                .bg(theme::alpha(0xffffff, 0.1))
                                .flex()
                                .items_center()
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .child(part.to_owned()),
                        );
                    }
                    keys
                };
                row.id(path)
                    .child(div().flex_1().child(label))
                    .child(keys)
                    .child(
                        theme::segment(gpui::SharedString::from(format!("set-{path}")), false, 1.)
                            .debug_selector(|| format!("set-{path}"))
                            .w(px(70.))
                            .text_color(rgb(if active { theme::MUTED } else { theme::ACCENT }))
                            .child(if active {
                                "Cancel"
                            } else if unset {
                                "Set"
                            } else {
                                "Change"
                            })
                            .on_click(cx.listener(move |view, _, window, cx| {
                                cx.stop_propagation();
                                if view.recording.as_deref() == Some(path) {
                                    view.recording = None;
                                } else {
                                    view.recording = Some(path.into());
                                    window.focus(&view.focus, cx);
                                }
                                cx.notify();
                            })),
                    )
                    .child(
                        theme::segment(gpui::SharedString::from(format!("clear-{path}")), false, 1.)
                            .debug_selector(|| format!("clear-{path}"))
                            .w(px(56.))
                            .child("Clear")
                            .on_click(cx.listener(move |view, _, _, cx| {
                                cx.stop_propagation();
                                view.recording = None;
                                view.set(path, serde_json::json!({"key":"None","modifiers":0}), cx);
                            })),
                    )
                    .into_any_element()
            }
            Field::Action("graph-mode", label, enabled) => row
                .id("graph-mode")
                .when(!enabled, |element| element.opacity(0.45))
                .child(div().flex_1().child(label))
                .child(
                    theme::quiet_button("graph-mode-value", 1.)
                        .debug_selector(|| "graph-mode".to_owned())
                        .w(px(160.))
                        .justify_between()
                        .child(format!("{:?}", self.draft.advanced.graph.mode))
                        .child(theme::glyph("chevron-down", 14., theme::MUTED))
                        .on_click(cx.listener(move |view, _, _, cx| {
                            if enabled {
                                view.action("graph-mode", cx);
                            }
                        })),
                )
                .into_any_element(),
            Field::Action(action, label, enabled) => div()
                .mt(px(10.))
                .flex()
                .child(
                    theme::quiet_button(action, 1.)
                        .debug_selector(|| action.to_owned())
                        .when(!enabled, |element| element.opacity(0.45))
                        .when(action == "copy-add", |button| {
                            button.child(theme::glyph("plus", 14., theme::MUTED))
                        })
                        .child(label)
                        .on_click(cx.listener(move |view, _, _, cx| {
                            if enabled {
                                view.action(action, cx);
                            }
                        })),
                )
                .into_any_element(),
        }
    }
    fn color_swatch(
        &self,
        path: &'static str,
        label: &'static str,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        self.color_swatch_sized(path, label, None, cx)
    }
    fn color_swatch_sized(
        &self,
        path: &'static str,
        label: &'static str,
        _diameter: Option<f32>,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let value = self.value(path).as_u64().unwrap_or(0xff000000) as u32;
        let selected = self.color_picker.is_some_and(|(p, _)| p == path);
        div()
            .id(path)
            .debug_selector(|| path.to_owned())
            .flex_1()
            .min_w_0()
            .h(px(40.))
            .px(px(10.))
            .rounded(px(8.))
            .flex()
            .items_center()
            .gap(px(10.))
            .cursor_pointer()
            .text_size(px(13.))
            .bg(theme::alpha(0xffffff, if selected { 0.08 } else { 0.04 }))
            .border_1()
            .border_color(if selected {
                theme::alpha(theme::ACCENT, 0.8)
            } else {
                theme::alpha(0xffffff, 0.12)
            })
            .hover(|style| style.bg(theme::alpha(0xffffff, 0.08)))
            .child(
                div()
                    .size(px(22.))
                    .flex_shrink_0()
                    .rounded(px(6.))
                    .bg(color(value, 1.))
                    .border_1()
                    .border_color(theme::alpha(0xffffff, 0.3)),
            )
            .child(div().flex_1().min_w_0().truncate().child(label))
            .child(
                div()
                    .text_size(px(12.))
                    .text_color(rgb(theme::MUTED))
                    .child(format!("#{:06x}", value & 0xffffff)),
            )
            .on_click(cx.listener(move |view, _, _, cx| {
                view.metric_picker = None;
                view.color_picker = if selected { None } else { Some((path, label)) };
                cx.notify();
            }))
            .into_any_element()
    }
    fn color_editor(&mut self, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        let (path, label) = self.color_picker?;
        let current = self.value(path).as_u64().unwrap_or(0xff000000) as u32;
        let input = self.text(path.into(), format!("#{current:08X}"), true, cx);
        let presets: [u32; 10] = [
            0xffff0000, 0xffff4466, 0xff44b2fc, 0xff3be24b, 0xfff4a442, 0xff000000, 0xffffffff,
            0xffffa500, 0xff20b2aa, 0xff708090,
        ];
        let mut dots = div().flex().items_center().gap(px(6.));
        for preset in presets {
            dots = dots.child(
                div()
                    .id(gpui::SharedString::from(format!("preset:{path}:{preset:08x}")))
                    .debug_selector(|| format!("preset:{preset:08x}"))
                    .size(px(18.))
                    .rounded(px(5.))
                    .bg(color(preset, 1.))
                    .border_1()
                    .border_color(theme::alpha(0xffffff, 0.3))
                    .cursor_pointer()
                    .on_click(cx.listener(move |view, _, _, cx| {
                        view.inputs.remove(path);
                        view.set(path, serde_json::json!(preset), cx);
                    })),
            );
        }
        let title = if label.is_empty() { path } else { label };
        let defaults = Preferences::default().appearance;
        let reset = match path {
            "appearance.dps_color" => Some(defaults.dps_color),
            "appearance.tank_color" => Some(defaults.tank_color),
            "appearance.healer_color" => Some(defaults.healer_color),
            "appearance.background" => Some(defaults.background),
            "appearance.border" => Some(defaults.border),
            "appearance.self_color" => Some(defaults.self_color),
            _ => None,
        };
        Some(
            div()
                .mt_3()
                .p_3()
                .rounded(px(10.))
                .bg(theme::alpha(0xffffff, 0.04))
                .border_1()
                .border_color(theme::alpha(0xffffff, 0.12))
                .flex()
                .flex_col()
                .gap_2()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(div().text_size(px(12.5)).font_weight(gpui::FontWeight::SEMIBOLD).text_color(rgb(theme::MUTED)).child(format!("{title} color")))
                        .child(
                            theme::accent_button("close-color-picker", 1.)
                                .h(px(26.))
                                .child("Done")
                                .on_click(cx.listener(|view, _, _, cx| {
                                    view.color_picker = None;
                                    cx.notify();
                                })),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_3()
                        .child(dots)
                        .child(theme::field_box(1.).w(px(120.)).child(div().flex_1().min_w_0().overflow_hidden().child(input)))
                        .when_some(reset, |el, default| {
                            el.child(
                                theme::quiet_button("reset-preview-color", 1.)
                                    .h(px(30.))
                                    .child("Reset")
                                    .on_click(cx.listener(move |view, _, _, cx| {
                                        view.inputs.remove(path);
                                        view.set(path, serde_json::json!(default), cx);
                                    })),
                            )
                        }),
                )
                .into_any_element(),
        )
    }
    fn home_card(id: impl Into<gpui::ElementId>, glyph: &str, label: &str, detail: &str, tint: u32) -> gpui::Stateful<gpui::Div> {
        div()
            .id(id)
            .relative()
            .flex_1()
            .min_w_0()
            .h(px(120.))
            .p(px(14.))
            .rounded(px(10.))
            .bg(theme::alpha(0xffffff, 0.04))
            .border_1()
            .border_color(theme::alpha(0xffffff, 0.1))
            .flex()
            .flex_col()
            .gap(px(4.))
            .cursor_pointer()
            .hover(|style| style.bg(theme::alpha(0xffffff, 0.08)).border_color(theme::alpha(0xffffff, 0.18)))
            .child(div().mb(px(6.)).child(icon(glyph, 24., 0xff000000 | tint)))
            .child(
                div()
                    .text_size(px(13.5))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(rgb(if tint == theme::BAD { theme::BAD } else { theme::INK }))
                    .child(label.to_owned()),
            )
            .child(
                div()
                    .text_size(px(12.))
                    .line_height(px(16.))
                    .text_color(rgb(theme::FAINT))
                    .child(detail.to_owned()),
            )
    }
    fn home_tile(
        &self,
        action: &'static str,
        glyph: &str,
        label: &str,
        detail: &str,
        tint: u32,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        Self::home_card(gpui::SharedString::from(format!("home:{action}")), glyph, label, detail, tint)
            .debug_selector(|| action.to_owned())
            .on_click(cx.listener(move |view, _, window, cx| {
                view.action(action, cx);
                if action == "close" { window.remove_window(); }
            }))
            .into_any_element()
    }
    fn home_submenu_tile(
        &self,
        id: &'static str,
        glyph: &str,
        label: &'static str,
        detail: &'static str,
        open: bool,
        on_dots: impl Fn(&mut Self, &mut Context<Self>) + 'static,
        items: Vec<(&'static str, &'static str, &'static str)>,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let mut tile = Self::home_card(id, glyph, label, detail, theme::MUTED)
            .debug_selector(|| id.to_owned())
            .child(
                div()
                    .absolute()
                    .top(px(12.))
                    .right(px(10.))
                    .child(theme::glyph("chevron-down", 14., theme::FAINT)),
            )
            .on_hover(cx.listener(move |view, hovered, _, cx| {
                if *hovered != (if id == "home-export" { view.export_menu } else { view.github_menu }) { on_dots(view, cx); }
            }));
        if open {
            let mut menu = div()
                .absolute()
                .left(px(-1.))
                .right(px(-1.))
                .top(px(-1.))
                .bottom(px(-1.))
                .rounded(px(10.))
                .bg(rgb(0x1d2228))
                .border_1()
                .border_color(theme::alpha(theme::ACCENT, 0.5))
                .p(px(6.))
                .flex()
                .flex_col()
                .justify_center()
                .gap(px(2.));
            for (action, item_icon, item_label) in items {
                menu = menu.child(
                    div()
                        .id(gpui::SharedString::from(format!("sub:{action}")))
                        .debug_selector(|| action.to_owned())
                        .h(px(30.))
                        .px_2()
                        .flex()
                        .items_center()
                        .gap_2()
                        .rounded(px(6.))
                        .cursor_pointer()
                        .hover(|style| style.bg(theme::alpha(theme::ACCENT, 0.16)))
                        .child(icon(item_icon, 15., 0xff000000 | theme::MUTED))
                        .child(div().text_size(px(12.5)).child(item_label))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click(cx.listener(move |view, _, _, cx| {
                            view.export_menu = false;
                            view.github_menu = false;
                            view.action(action, cx);
                        })),
                );
            }
            tile = tile.child(menu);
        }
        tile.into_any_element()
    }
    fn render_home(&self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let paused = self
            .controller
            .lock()
            .unwrap()
            .meters()
            .iter()
            .find(|view| view.id == self.id)
            .is_some_and(|view| view.paused);
        let row = || div().flex().gap(px(10.));
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(
                row()
                    .child(self.home_tile("reset", "Svg.Reset", "Reset", "Clear this fight's numbers.", theme::MUTED, cx))
                    .child(self.home_tile(
                        "pause",
                        if paused { "Svg.Play" } else { "Svg.Pause" },
                        if paused { "Resume" } else { "Pause" },
                        if paused { "Start counting again." } else { "Stop counting until you resume." },
                        theme::ACCENT,
                        cx,
                    ))
                    .child(self.home_submenu_tile(
                        "home-export",
                        "Svg.Export",
                        "Export this fight",
                        "Upload it, or save Excel or JSON.",
                        self.export_menu,
                        |view, cx| {
                            view.github_menu = false;
                            view.export_menu = !view.export_menu;
                            cx.notify();
                        },
                        vec![
                            ("upload", "Svg.ExportSite", "Upload to site"),
                            ("excel", "Svg.ExportExcel", "Save to Excel"),
                            ("json", "Svg.Json", "Save as JSON"),
                        ],
                        cx,
                    )),
            )
            .child(
                row()
                    .child(self.home_tile(
                        "upload-glyphs",
                        "Svg.UploadGlyphs",
                        "Upload glyph build",
                        "Send your glyphs to the upload server.",
                        theme::MUTED,
                        cx,
                    ))
                    .child(self.home_tile(
                        "chat",
                        "Svg.ChatBox",
                        "Open chat box",
                        "Game chat in its own window.",
                        theme::MUTED,
                        cx,
                    ))
                    .child(self.home_tile(
                        "history",
                        "Svg.History",
                        "Export history",
                        "Past exports and uploads.",
                        theme::MUTED,
                        cx,
                    )),
            )
            .child(
                row()
                    .child(self.home_tile(
                        "discord",
                        "Svg.Discord",
                        "Discord",
                        "Shinra Meter community.",
                        theme::MUTED,
                        cx,
                    ))
                    .child(self.home_submenu_tile(
                        "home-github",
                        "Svg.GitHub",
                        "GitHub",
                        "Wiki, patch notes and issues.",
                        self.github_menu,
                        |view, cx| {
                            view.export_menu = false;
                            view.github_menu = !view.github_menu;
                            cx.notify();
                        },
                        vec![
                            ("wiki", "Svg.GitHub", "Wiki"),
                            ("patch", "Svg.GitHub", "Patch notes"),
                            ("issues", "Svg.GitHub", "Report an issue"),
                        ],
                        cx,
                    ))
                    .child(self.home_tile("close", "Svg.Power", "Close meter", "Saves settings and closes it.", theme::BAD, cx)),
            )
            .into_any_element()
    }
    fn mock_metric_text(metric: Metric, role: &str) -> (&'static str, Option<&'static str>, u32) {
        match (metric, role) {
            (Metric::Dps, "DPS") => ("27.4M/s", None, 0xffffffff),
            (Metric::Dps, "Tank") => ("26.1M/s", None, 0xffffffff),
            (Metric::Dps, _) => ("22.5M/s", None, 0xffffffff),
            (Metric::DamagePerc, "DPS") => ("4%", None, 0xffaaaaaa),
            (Metric::DamagePerc, "Tank") => ("40%", None, 0xffaaaaaa),
            (Metric::DamagePerc, _) => ("65%", None, 0xffaaaaaa),
            (Metric::CritRate, "DPS") => ("67%", None, 0xfff08080),
            (Metric::CritRate, "Tank") => ("86%", None, 0xfff08080),
            (Metric::CritRate, _) => ("63%", None, 0xfff08080),
            (Metric::Damage, "DPS") => ("1.03B", None, 0xffaaaaaa),
            (Metric::Damage, "Tank") => ("617M", None, 0xffaaaaaa),
            (Metric::Damage, _) => ("1.34B", None, 0xffaaaaaa),
            (Metric::Deaths, "DPS") => ("19", Some("Svg.Death"), 0xffffffff),
            (Metric::Deaths, "Tank") => ("12", Some("Svg.Death"), 0xffffffff),
            (Metric::Deaths, _) => ("10", Some("Svg.Death"), 0xffffffff),
            (Metric::HealCritRate, _) => ("42%", None, 0xff3cb371),
            (Metric::DamageFromCrits, _) => ("89%", None, 0xffffa500),
            (Metric::Floortime, "DPS") => ("01:18", Some("Svg.Death"), 0xffffffff),
            (Metric::Floortime, "Tank") => ("02:43", Some("Svg.Death"), 0xffffffff),
            (Metric::Floortime, _) => ("03:52", Some("Svg.Death"), 0xffffffff),
            (Metric::FloortimePerc, _) => ("12%", Some("Svg.Death"), 0xffffffff),
            (Metric::AggroPerc, _) => ("99%", Some("Svg.Aggro"), 0xffffffff),
            (Metric::EnduDebuffUptime, _) => ("98%", Some("Svg.Shield"), 0xffffffff),
            _ => ("", None, 0xff666666),
        }
    }
    fn layout_metric_width(metric: Metric) -> f32 {
        match metric {
            Metric::Dps => 92.,
            Metric::Floortime | Metric::FloortimePerc => 90.,
            Metric::AggroPerc | Metric::EnduDebuffUptime => 86.,
            Metric::Deaths => 76.,
            Metric::None => 28.,
            _ => 60.,
        }
    }

    fn render_layout(&mut self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let a = self.draft.appearance.clone();
        let rows = [
            ("DPS", "SvgClassWarrior", "Deep.Yes", a.dps_color, 1.0_f32, a.dps_metrics),
            ("Tank", "SvgClassLancer", "No.Broler", a.tank_color, 0.92_f32, a.tank_metrics),
            ("Healer", "SvgClassMystic", "Priest.Kek", a.healer_color, 0.68_f32, a.healer_metrics),
        ];
        let row_width = |metrics: &[Metric]| {
            112. + metrics.iter().copied().map(Self::layout_metric_width).sum::<f32>()
        };
        let group_width = rows.iter()
            .map(|(_, _, _, _, _, metrics)| row_width(metrics))
            .fold(0_f32, f32::max)
            .max(490.);
        let mut bars = div().w_full().flex().flex_col().gap(px(14.)).items_start();
        for (role, class_svg, name, tint, factor, metrics) in rows {
            let mut bar = div()
                .relative()
                .w(px(row_width(&metrics)))
                .h(px(32.))
                .rounded(px(8.))
                .overflow_hidden()
                .bg(color(a.background, 1.))
                .border_1()
                .border_color(color(a.border, 1.))
                .flex()
                .items_center()
                .child(
                    div()
                        .absolute()
                        .left_0()
                        .top_0()
                        .bottom_0()
                        .w(gpui::relative(factor))
                        .bg(gpui::linear_gradient(
                            90.,
                            gpui::linear_color_stop(color(tint, 0.26), 0.),
                            gpui::linear_color_stop(color(tint, 0.1), 1.),
                        ))
                        .child(
                            div()
                                .absolute()
                                .left_0()
                                .bottom_0()
                                .h(px(2.))
                                .w_full()
                                .bg(color(tint, 0.9)),
                        ),
                )
                .child(
                    div()
                        .w(px(25.))
                        .flex_shrink_0()
                        .flex()
                        .justify_center()
                        .child(icon(class_svg, 18., 0xffdddddd)),
                )
                .child(div().w(px(85.)).flex_shrink_0().pl(px(2.)).text_size(px(13.)).font_weight(gpui::FontWeight::SEMIBOLD).child(name));
            for (index, metric) in metrics.into_iter().enumerate() {
                let (sample, glyph, text_tint) = Self::mock_metric_text(metric, role);
                let active = self.metric_picker == Some((role, index));
                let mut value = div().flex().items_center().gap(px(3.)).whitespace_nowrap();
                if metric == Metric::Dps {
                    // Preview only: mirror the original DPS trend marker.
                    value = value.child(
                        div()
                            .text_size(px(9.))
                            .text_color(rgb(if role == "DPS" { 0x3cb371 } else { 0xfa6666 }))
                            .child(if role == "DPS" { "\u{25b2}" } else { "\u{25bc}" }),
                    );
                }
                if let Some(glyph_name) = glyph {
                    value = value
                        .h(px(24.))
                        .rounded_full()
                        .bg(rgba(0xffffff11))
                        .px(px(6.))
                        .child(icon(glyph_name, 12., 0x88ffffff));
                }
                value = value.child(
                    div().text_size(px(13.)).text_color(color(text_tint, 1.)).child(sample),
                );
                bar = bar.child(
                    div()
                        .id(gpui::SharedString::from(format!("layout:{role}:{index}")))
                        .debug_selector(move || format!("layout:{role}:{index}"))
                        .w(px(Self::layout_metric_width(metric)))
                        .h_full()
                        .flex_shrink_0()
                        .px(px(5.))
                        .flex()
                        .items_center()
                        .justify_between()
                        .cursor_pointer()
                        .when(active, |el| el.bg(theme::alpha(theme::ACCENT, 0.22)))
                        .when(!active, |el| el.hover(|el| el.bg(theme::alpha(0xffffff, 0.08))))
                        .child(value)
                        .child(
                            gpui::svg()
                                .path("launcher/chevron-down.svg")
                                .size(px(14.))
                                .text_color(rgba(0xffffffc9)),
                        )
                        .on_click(cx.listener(move |view, event: &gpui::ClickEvent, window, cx| {
                            view.metric_picker = if active { None } else { Some((role, index)) };
                            let click = event.position();
                            view.metric_picker_at = Some(gpui::point(click.x - px(20.), click.y + px(16.)));
                            view.color_picker = None;
                            window.focus(&view.focus, cx);
                            cx.notify();
                        })),
                );
            }
            bars = bars.child(bar);
        }
        let mut container = div()
            .w(px(group_width))
            .flex()
            .flex_col()
            .child(bars)
            .child(
                div()
                    .mt(px(10.))
                    .text_size(px(12.))
                    .text_color(rgb(theme::FAINT))
                    .child("Click a column to change what it shows for that role."),
            )
            .child(theme::group_label("Role colors", 1.).mt(px(22.)).mb(px(8.)));
        container = container.child(
            div()
                .w_full()
                .flex()
                .gap(px(10.))
                .child(self.color_swatch_sized("appearance.dps_color", "DPS", Some(22.), cx))
                .child(self.color_swatch_sized("appearance.tank_color", "Tank", Some(22.), cx))
                .child(self.color_swatch_sized("appearance.healer_color", "Healer", Some(22.), cx)),
        );
        if let (Some((role, index)), Some(at)) = (self.metric_picker, self.metric_picker_at) {
            let options = [
                (Metric::None, "None"),
                (Metric::Dps, "DPS"),
                (Metric::DamagePerc, "Damage %"),
                (Metric::CritRate, "Crit rate"),
                (Metric::HealCritRate, "Heal crit rate"),
                (Metric::Damage, "Damage"),
                (Metric::DamageFromCrits, "Damage from crits"),
                (Metric::Deaths, "Deaths"),
                (Metric::Floortime, "Floortime"),
                (Metric::FloortimePerc, "Floortime %"),
                (Metric::AggroPerc, "Aggro %"),
                (Metric::EnduDebuffUptime, "Endu uptime"),
            ];
            let mut picker = div()
                .id("layout-metric-menu")
                .w(px(170.))
                // Tall enough for every line: nothing shows that there is more below.
                .max_h(px(options.len() as f32 * 20. + 10.))
                .p_1()
                .rounded(px(8.))
                .bg(rgb(0x1d2228))
                .border_1()
                .border_color(theme::alpha(theme::ACCENT, 0.4))
                .shadow_md()
                .flex()
                .flex_col()
                .overflow_y_scroll()
                .on_mouse_down_out(cx.listener(|view, _, _, cx| {
                    view.metric_picker = None;
                    cx.notify();
                }));
            let current = match role {
                "DPS" => self.draft.appearance.dps_metrics[index],
                "Tank" => self.draft.appearance.tank_metrics[index],
                _ => self.draft.appearance.healer_metrics[index],
            };
            for (opt, label) in options {

                picker = picker.child(
                    div()
                        .id(gpui::SharedString::from(format!("pick:{label}")))
                        .debug_selector(move || format!("pick:{label}"))
                        .px_2()
                        .min_h(px(20.))
                        .flex()
                        .items_center()
                        .rounded_sm()
                        .text_size(px(12.))
                        .cursor_pointer()
                        .when(opt == current, |el| el.bg(theme::alpha(theme::ACCENT, 0.22)))
                        .when(opt != current, |el| el.hover(|el| el.bg(theme::alpha(0xffffff, 0.08))))
                        .child(label)
                        .on_click(cx.listener(move |view, _, _, cx| {
                            let target = match role {
                                "DPS" => &mut view.draft.appearance.dps_metrics,
                                "Tank" => &mut view.draft.appearance.tank_metrics,
                                _ => &mut view.draft.appearance.healer_metrics,
                            };
                            target[index] = opt;
                            view.metric_picker = None;
                            view.apply_draft(cx);
                        })),
                );
            }
            container = container.child(
                div().absolute().top_0().left_0().child(
                    gpui::deferred(gpui::anchored().position(at).snap_to_window().child(picker))
                        .with_priority(2),
                ),
            );
        }
        if let Some(editor) = self.color_editor(cx) {
            container = container.child(editor);
        }
        container.into_any_element()
    }
    fn server_host(upload_url: &str) -> String {
        upload_url
            .trim()
            .split("://")
            .nth(1)
            .unwrap_or(upload_url.trim())
            .split('/')
            .next()
            .filter(|host| !host.is_empty())
            .unwrap_or("Custom server")
            .to_owned()
    }
    fn render_servers(&mut self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let mut list = div().w_full().flex().flex_col().gap(px(12.));
        let label = |text: &'static str| {
            div()
                .text_size(px(12.))
                .text_color(rgb(theme::MUTED))
                .child(text)
        };
        for index in 0..self.draft.advanced.servers.len() {
            let server = self.draft.advanced.servers[index].clone();
            let enabled = server.enabled;
            let minimized = server.minimized;
            let host = Self::server_host(&server.upload_url);
            let link_url = if host == "Custom server" {
                String::new()
            } else {
                format!("https://{host}")
            };
            let field = |this: &mut Self, name: &str, value: String, cx: &mut Context<Self>| {
                this.text(format!("advanced.servers.{index}.{name}"), value, false, cx)
            };
            let username = field(self, "username", server.username.clone(), cx);
            let upload = field(self, "upload_url", server.upload_url.clone(), cx);
            let allowed = field(self, "allowed_area_url", server.allowed_area_url.clone(), cx);
            let glyph = field(self, "glyph_url", server.glyph_url.clone(), cx);
            let shown = self.token_shown == Some(index);
            let token_text: gpui::AnyElement = if shown {
                field(self, "token", server.token.clone(), cx).into_any_element()
            } else {
                div()
                    .text_color(rgb(theme::MUTED))
                    .child(if server.token.is_empty() {
                        "Not set".to_owned()
                    } else {
                        "•".repeat(server.token.chars().count().clamp(8, 24))
                    })
                    .into_any_element()
            };
            let token = theme::field_box(1.)
                .pr(px(3.))
                .gap(px(6.))
                .child(div().flex_1().min_w_0().overflow_hidden().child(token_text))
                .child(
                    theme::icon_button(("token-eye", index), 1.)
                        .size(px(26.))
                        .rounded(px(6.))
                        .child(theme::glyph(
                            if shown { "eye-off" } else { "eye" },
                            16.,
                            if shown { theme::ACCENT } else { theme::MUTED },
                        ))
                        .tooltip(crate::meter_tooltip::text(if shown {
                            "Hide token"
                        } else {
                            "Show token"
                        }))
                        .on_click(cx.listener(move |view, _, _, cx| {
                            view.token_shown = if shown { None } else { Some(index) };
                            cx.notify();
                        })),
                );
            let header = div()
                .h(px(48.))
                .px(px(14.))
                .flex()
                .items_center()
                .gap(px(10.))
                .when(!minimized, |header| header.border_b_1().border_color(theme::alpha(0xffffff, 0.08)))
                .child(icon("Svg.Servers", 16., 0xff000000 | theme::MUTED))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_size(px(13.5))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .child(host),
                )
                .when(!link_url.is_empty(), |element| {
                    element.child(
                        theme::icon_button(("server-link", index), 1.)
                            .child(icon("Svg.Link", 15., 0xff000000 | theme::MUTED))
                            .on_click(cx.listener(move |_, _, _, cx| {
                                cx.open_url(&link_url);
                            })),
                    )
                })
                .child(
                    div()
                        .id(("server-enabled", index))
                        .debug_selector(|| format!("server-enabled:{index}"))
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .cursor_pointer()
                        .text_size(px(12.5))
                        .text_color(rgb(if enabled { theme::INK } else { theme::FAINT }))
                        .child(if enabled { "On" } else { "Off" })
                        .child(self.checkbox(enabled, true))
                        .on_click(cx.listener(move |view, _, _, cx| {
                            view.set(
                                &format!("advanced.servers.{index}.enabled"),
                                serde_json::json!(!enabled),
                                cx,
                            )
                        })),
                )
                .child(
                    theme::icon_button(("server-minimize", index), 1.)
                        .debug_selector(|| format!("server-minimize:{index}"))
                        .child(theme::glyph(if minimized { "chevron-down" } else { "chevron-up" }, 16., theme::MUTED))
                        .tooltip(crate::meter_tooltip::text(if minimized { "Expand" } else { "Minimize" }))
                        .on_click(cx.listener(move |view, _, _, cx| {
                            view.token_shown = None;
                            view.set(
                                &format!("advanced.servers.{index}.minimized"),
                                serde_json::json!(!minimized),
                                cx,
                            )
                        })),
                );
            let column = || div().flex_1().min_w_0().flex().flex_col().gap(px(6.));
            let body = div()
                .p(px(14.))
                .flex()
                .flex_col()
                .gap(px(10.))
                .when(!enabled, |element| element.opacity(0.6))
                .child(column().child(label("User name")).child(theme::field_box(1.).child(div().flex_1().min_w_0().overflow_hidden().child(username))))
                .child(column().child(label("Auth token")).child(token))
                .child(column().child(label("Fight upload address")).child(theme::field_box(1.).child(div().flex_1().min_w_0().overflow_hidden().child(upload))))
                .child(column().child(label("Allowed areas address")).child(theme::field_box(1.).child(div().flex_1().min_w_0().overflow_hidden().child(allowed))))
                .child(column().child(label("Glyph upload address")).child(theme::field_box(1.).child(div().flex_1().min_w_0().overflow_hidden().child(glyph))))
                .child(
                    div().flex().justify_end().child(
                        theme::quiet_button(
                            gpui::SharedString::from(format!("remove-server:{index}")),
                            1.,
                        )
                        .debug_selector(|| format!("remove-server:{index}"))
                        .text_color(rgb(theme::BAD))
                        .child(theme::glyph("trash", 14., theme::BAD))
                        .child("Remove server")
                        .on_click(cx.listener(move |view, _, _, cx| {
                            view.draft.advanced.servers.remove(index);
                            view.token_shown = None;
                            view.inputs.clear();
                            view.apply_draft(cx);
                        })),
                    ),
                );
            list = list.child(
                div()
                    .rounded(px(10.))
                    .bg(theme::alpha(0xffffff, 0.03))
                    .border_1()
                    .border_color(theme::alpha(0xffffff, 0.1))
                    .flex()
                    .flex_col()
                    .child(header)
                    .when(!minimized, |card| card.child(body)),
            );
        }
        if self.draft.advanced.servers.is_empty() {
            list = list.child(
                div()
                    .text_color(rgb(theme::FAINT))
                    .child("No upload servers. Add one to send fights to a site."),
            );
        }
        list.into_any_element()
    }
    fn render_chat_colors(&mut self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let pairs = [
            (("advanced.chat_colors.say", "Say"), ("advanced.chat_colors.emotes", "Emotes")),
            (("advanced.chat_colors.general", "General"), ("advanced.chat_colors.trading", "Trading")),
            (("advanced.chat_colors.group", "Party"), ("advanced.chat_colors.raid", "Raid")),
            (("advanced.chat_colors.guild", "Guild"), ("advanced.chat_colors.whisper", "Whisper")),
            (("advanced.chat_colors.area", "Area"), ("advanced.chat_colors.private_channel", "Private channel")),
            (("advanced.chat_colors.alliance", "Alliance"), ("", "")),
        ];
        let mut grid = div().w_full().flex().flex_col().gap(px(10.));
        for ((p1, l1), (p2, l2)) in pairs {
            grid = grid.child(
                div()
                    .flex()
                    .gap(px(10.))
                    .child(self.color_swatch(p1, l1, cx))
                    .child(if p2.is_empty() {
                        div().flex_1().px(px(11.)).into_any_element()
                    } else {
                        self.color_swatch(p2, l2, cx)
                    }),
            );
        }
        if let Some(editor) = self.color_editor(cx) {
            grid = grid.child(editor);
        }
        grid.into_any_element()
    }
}
impl Render for MeterSettings {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.initial_size_applied {
            self.initial_size_applied = true;
            window.resize(size(px(800.), px(600.)));
        }
        let _ = crate::meter_window::apply_interactive(window);
        let mut sidebar = div()
            .id("settings-sidebar")
            .w(px(SIDEBAR_WIDTH))
            .flex_shrink_0()
            .h_full()
            .px(px(8.))
            .py(px(10.))
            .flex()
            .flex_col()
            .gap(px(1.))
            .bg(theme::alpha(0xffffff, 0.025))
            .border_r_1()
            .border_color(theme::alpha(0xffffff, 0.08));
        for (index, (label, glyph)) in PAGES.into_iter().enumerate() {
            let active = self.page == index;
            sidebar = sidebar.child(
                div()
                    .id(("settings-section", index))
                    .h(px(36.))
                    .flex_shrink_0()
                    .px(px(10.))
                    .rounded(px(8.))
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .cursor_pointer()
                    .text_size(px(13.))
                    .when(active, |element| {
                        element
                            .bg(theme::alpha(theme::ACCENT, 0.16))
                            .text_color(rgb(theme::INK))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                    })
                    .when(!active, |element| {
                        element
                            .text_color(rgb(theme::MUTED))
                            .hover(|style| style.bg(theme::alpha(0xffffff, 0.06)))
                    })
                    .child(icon(
                        glyph,
                        16.,
                        0xff000000 | if active { theme::ACCENT } else { theme::FAINT },
                    ))
                    .child(label)
                    .on_click(cx.listener(move |view, _, _, cx| {
                        view.page = index;
                        view.color_picker = None;
                        view.metric_picker = None;
                        view.export_menu = false;
                        view.github_menu = false;
                        view.clear_message();
                        cx.notify();
                    })),
            );
        }
        let mut page_body = div().w_full().flex().flex_col();
        match self.page {
            0 => {
                self.follow_session();
                page_body = page_body.child(self.render_home(cx))
            }
            3 => page_body = page_body.child(self.render_layout(cx)),
            7 => {
                page_body = page_body.child(self.render_servers(cx));
                let added = self.new_server.take().and_then(|index| {
                    self.inputs.get(&format!("advanced.servers.{index}.username"))
                });
                if let Some(input) = added {
                    input.read(cx).focus.clone().focus(window, cx);
                }
            }
            10 => page_body = page_body.child(self.render_chat_colors(cx)),
            _ => {
                let items: Vec<(Option<u8>, gpui::AnyElement)> = self
                    .fields()
                    .into_iter()
                    .map(|field| {
                        let kind = match field {
                            Field::Toggle(..) => Some(0),
                            Field::Number(..) => Some(1),
                            _ => None,
                        };
                        (kind, self.field(field, cx))
                    })
                    .collect();
                let mut wrap: Option<(u8, gpui::Div)> = None;
                let group = || div().w_full().flex().flex_wrap().mb(px(6.));
                for (kind, element) in items {
                    match kind {
                        Some(kind) => {
                            let container = match wrap.take() {
                                Some((current, container)) if current == kind => container,
                                Some((_, container)) => {
                                    page_body = page_body.child(container);
                                    group()
                                }
                                None => group(),
                            };
                            wrap = Some((kind, container.child(element)));
                        }
                        None => {
                            if let Some((_, container)) = wrap.take() {
                                page_body = page_body.child(container);
                            }
                            page_body = page_body.child(element);
                        }
                    }
                }
                if let Some((_, container)) = wrap.take() {
                    page_body = page_body.child(container);
                }
                if self.page == 2 {
                    page_body = page_body
                        .child(theme::group_label("Colors", 1.).mt(px(10.)).mb(px(8.)))
                        .child(
                            div()
                                .flex()
                                .gap(px(10.))
                                .child(self.color_swatch("appearance.background", "Background", cx))
                                .child(self.color_swatch("appearance.border", "Border", cx))
                                .child(self.color_swatch("appearance.self_color", "You", cx)),
                        );
                    if let Some(editor) = self.color_editor(cx) {
                        page_body = page_body.child(editor);
                    }
                }
            }
        }
        if self.page == 12 {
            for index in 0..self.draft.hotkeys.copies.len() {
                let preset = self.draft.hotkeys.copies[index].clone();
                let hk_path = format!("hotkeys.copies.{index}.hotkey");
                let recording = self.recording.as_deref() == Some(hk_path.as_str());
                let descending = preset.descending;
                page_body = page_body.child(
                    div()
                        .id(gpui::SharedString::from(hk_path.clone()))
                        .min_h(px(32.))
                        .flex()
                        .items_center()
                        .justify_between()
                        .cursor_pointer()
                        .child(div().id(("edit-preset", index)).cursor_pointer().flex().items_center().gap(px(8.))
                            .child(format!("Copy preset {}", index + 1))
                            .child(theme::glyph(if self.expanded_preset == Some(index) { "chevron-up" } else { "chevron-down" }, 14., theme::FAINT))
                            .on_click(cx.listener(move |view,_,_,cx| {
                                cx.stop_propagation();
                                view.expanded_preset=if view.expanded_preset==Some(index){None}else{Some(index)};
                                cx.notify();
                            })))
                        .child(if recording {
                            "Press a shortcut…".into()
                        } else {
                            preset.hotkey.label()
                        })
                        .on_click(cx.listener(move |view, _, window, cx| {
                            view.recording = Some(hk_path.clone());
                            window.focus(&view.focus, cx);
                            cx.notify();
                        })),
                );
                if self.expanded_preset != Some(index) { continue; }
                page_body = page_body.child(
                    div()
                        .mt_3()
                        .py_2()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(format!("Copy preset {}", index + 1))
                        .child(
                            div()
                                .id(gpui::SharedString::from(format!("copy-remove:{index}")))
                                .h(px(28.))
                                .px(px(10.))
                                .flex()
                                .items_center()
                                .rounded(px(7.))
                                .bg(theme::alpha(theme::BAD, 0.14))
                                .text_color(rgb(theme::BAD))
                                .cursor_pointer()
                                .child("Remove")
                                .on_click(cx.listener(move |view, _, _, cx| {
                                    view.draft.hotkeys.copies.remove(index);
                                    view.expanded_preset = None;
                                    view.inputs.clear();
                                    view.apply_draft(cx);
                                })),
                        ),
                );
                page_body = page_body.child(
                    div()
                        .id(("copy-desc", index))
                        .min_h(px(32.))
                        .flex()
                        .items_center()
                        .justify_between()
                        .cursor_pointer()
                        .child("Descending order")
                        .child(self.checkbox(descending, true))
                        .on_click(cx.listener(move |view, _, _, cx| {
                            view.set(
                                &format!("hotkeys.copies.{index}.descending"),
                                serde_json::json!(!descending),
                                cx,
                            )
                        })),
                );
                for (field, label, value) in [
                    ("header", "Header", preset.header),
                    ("content", "Content", preset.content),
                    ("low_dps_content", "Low DPS content", preset.low_dps_content),
                    ("footer", "Footer", preset.footer),
                    ("order_by", "Order by", preset.order_by),
                ] {
                    let input =
                        self.text(format!("hotkeys.copies.{index}.{field}"), value, false, cx);
                    page_body = page_body.child(
                        div()
                            .flex()
                            .items_center()
                            .gap_3()
                            .child(div().w(px(130.)).text_color(rgb(theme::MUTED)).child(label))
                            .child(theme::field_box(1.).flex_1().child(div().flex_1().min_w_0().overflow_hidden().child(input))),
                    );
                }
                for (field, label, value, float) in [
                    (
                        "low_dps_threshold",
                        "Low DPS %",
                        preset.low_dps_threshold.to_string(),
                        true,
                    ),
                    (
                        "limit_name_length",
                        "Name length",
                        preset.limit_name_length.to_string(),
                        false,
                    ),
                ] {
                    let input = self.numeric_text(
                        format!("hotkeys.copies.{index}.{field}"),
                        value,
                        float,
                        cx,
                    );
                    page_body = page_body.child(
                        div()
                            .flex()
                            .items_center()
                            .gap_3()
                            .child(div().w(px(130.)).text_color(rgb(theme::MUTED)).child(label))
                            .child(theme::field_box(1.).flex_1().child(div().flex_1().min_w_0().overflow_hidden().child(input))),
                    );
                }
            }
        }
        let message = self.message(cx);
        let (title, note) = PAGE_NOTES[self.page.min(PAGE_NOTES.len() - 1)];
        let header = div()
            .flex_shrink_0()
            .mb(px(14.))
            .flex()
            .items_start()
            .gap_3()
            .child(
                div()
                    .flex_1()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .child(
                        div()
                            .text_size(px(18.))
                            .line_height(px(24.))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .child(title),
                    )
                    .when(!note.is_empty(), |header| {
                        header.child(
                            div()
                                .text_size(px(12.5))
                                .text_color(rgb(theme::FAINT))
                                .child(note),
                        )
                    }),
            )
            .when(self.page == 7, |header| {
                header.child(
                    theme::accent_button("add-server-btn", 1.)
                        .debug_selector(|| "server-add".to_owned())
                        .child(theme::glyph("plus", 14., theme::ACCENT))
                        .child("Add server")
                        .on_click(cx.listener(|view, _, _, cx| view.action("server-add", cx))),
                )
            });
        let content_area = div()
            .id("settings-content")
            .track_scroll(&self.scroll)
            .flex_1()
            .min_w_0()
            .h_full()
            .overflow_y_scroll()
            .px(px(28.))
            .py(px(18.))
            .flex()
            .flex_col()
            .child(header)
            .child(page_body);
        div()
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(theme::SURFACE))
            .text_color(rgb(theme::INK))
            .font_family("Segoe UI")
            .text_size(px(13.))
            .track_focus(&self.focus)
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|view, _, _, cx| {
                    if view.dragging_slider.take().is_some() {
                        cx.notify();
                    }
                }),
            )
            .on_key_down(cx.listener(|view, event: &KeyDownEvent, _, cx| {
                if event.keystroke.key == "escape" && view.page == 3
                    && (view.metric_picker.is_some() || view.color_picker.is_some())
                {
                    view.metric_picker = None;
                    view.color_picker = None;
                    cx.notify();
                    cx.stop_propagation();
                    return;
                }
                if let Some(path) = view.recording.clone() {
                    let key = &event.keystroke.key;
                    if toolbox_native::shinra::hotkeys::key_code(key).is_some() {
                        let modifiers = u8::from(event.keystroke.modifiers.alt)
                            | u8::from(event.keystroke.modifiers.control) * 2
                            | u8::from(event.keystroke.modifiers.shift) * 4
                            | u8::from(event.keystroke.modifiers.platform) * 8;
                        view.set(
                            &path,
                            serde_json::json!({"key": if key == "escape" { "None" } else { key.as_str() }, "modifiers": modifiers}),
                            cx,
                        );
                        view.recording = None;
                        cx.stop_propagation();
                    }
                }
            }))
            .child(
                div()
                    .h(px(TITLE_HEIGHT))
                    .flex_shrink_0()
                    .pl(px(14.))
                    .pr(px(6.))
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .border_b_1()
                    .border_color(theme::alpha(0xffffff, 0.08))
                    .child(icon("Svg.Settings", 16., 0xff000000 | theme::ACCENT))
                    .child(
                        div()
                            .flex_1()
                            .text_size(px(13.))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .child("Shinra Meter settings"),
                    )
                    .child(
                        theme::close_button("close-settings", 1.)
                            .size(px(32.))
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .on_click(|_, window, _| window.remove_window()),
                    )
                    .on_mouse_down(MouseButton::Left, |_, window, _| {
                        let _ = crate::meter_window::start_drag(window);
                    }),
            )
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .overflow_hidden()
                    .child(sidebar)
                    .child(content_area),
            )
            .child(
                div()
                    .h(px(36.))
                    .flex_shrink_0()
                    .px(px(16.))
                    .flex()
                    .items_center()
                    .gap_2()
                    .border_t_1()
                    .border_color(theme::alpha(0xffffff, 0.08))
                    .text_size(px(12.))
                    .text_color(rgb(theme::MUTED))
                    .child(icon("Svg.Info", 14., 0xff000000 | theme::FAINT))
                    .child("Changes save when you close this window or the meter."),
            )
            .children(message)
    }
}

#[cfg(feature = "ui-verify")]
pub(super) fn exercise_settings(
    handle: gpui::WindowHandle<MeterSettings>, cx: &mut gpui::AsyncApp,
) -> anyhow::Result<()> {
    use gpui::{point, Modifiers, MouseUpEvent, PlatformInput};
    fn click(handle: gpui::WindowHandle<MeterSettings>, x:f32,y:f32,cx:&mut gpui::AsyncApp)->anyhow::Result<()> {
        cx.update_window(handle.into(), |_, window, cx| {
            let _=window.draw(cx);
            let position=point(px(x),px(y));
            window.simulate_mouse_move(position,cx);
            let _=window.draw(cx);
            window.dispatch_event(PlatformInput::MouseDown(MouseDownEvent{position,button:MouseButton::Left,modifiers:Modifiers::default(),click_count:1,first_mouse:false}),cx);
            window.dispatch_event(PlatformInput::MouseUp(MouseUpEvent{position,button:MouseButton::Left,modifiers:Modifiers::default(),click_count:1}),cx);
        })?;
        Ok(())
    }
    for page in 0..PAGES.len() {
        click(handle,100.,TITLE_HEIGHT+10.+37.*page as f32+18.,cx)?;
        let selected=handle.update(cx,|view,_,_|view.page)?;
        anyhow::ensure!(selected==page,"Navigation selected {selected} instead of {page}");
    }
    handle.update(cx,|view,_,cx| -> anyhow::Result<()> {
        for page in 0..PAGES.len() {
            view.page=page;
            for field in view.fields() {
                match field {
                    Field::Toggle(path,_,true)=>{
                        let old=view.value(path);
                        let current=old.as_bool().ok_or_else(||anyhow::anyhow!("Missing checkbox binding {path}"))?;
                        view.set(path,serde_json::json!(!current),cx);
                        anyhow::ensure!(view.value(path)==!current,"Checkbox {path} failed");
                        view.set(path,old,cx);
                    }
                    Field::Number(path,_,min,max,step,true)=>{
                        let old=view.value(path);
                        let n=old.as_f64().ok_or_else(||anyhow::anyhow!("Missing slider binding {path}"))?;
                        let next=if n+step<=max {n+step}else{(n-step).max(min)};
                        view.number(path,step,next,cx);
                        anyhow::ensure!((view.value(path).as_f64().unwrap()-next).abs()<0.011,"Slider {path} failed");
                        view.set(path,old,cx);
                    }
                    _=>{}
                }
            }
        }
        let servers=view.draft.advanced.servers.len();view.action("server-add",cx);
        anyhow::ensure!(view.draft.advanced.servers.len()==servers+1,"Add server failed");
        view.draft.advanced.servers.pop();
        let copies=view.draft.hotkeys.copies.len();view.action("copy-add",cx);
        anyhow::ensure!(view.draft.hotkeys.copies.len()==copies+1 && view.expanded_preset==Some(copies),"Add preset failed");
        view.draft.hotkeys.copies.pop();view.expanded_preset=None;view.page=0;cx.notify();
        Ok(())
    })??;
    if let Ok(text) = std::env::var("SHINRA_VERIFY_MESSAGE") {
        let message = match text.strip_prefix('!') {
            Some(text) => Err(text.replace("\\n", "\n")),
            None => Ok(text.replace("\\n", "\n")),
        };
        handle.update(cx, |view, _, cx| view.tell(message, cx))?;
    }
    if std::env::var_os("SHINRA_VERIFY_MENU").is_some() {
        handle.update(cx, |view, _, cx| {
            view.page = 3;
            view.metric_picker = Some(("Healer", 2));
            view.metric_picker_at = Some(point(px(480.), px(215.)));
            cx.notify();
        })?;
    }
    if std::env::var_os("SHINRA_VERIFY_LAYOUT").is_some() {
        let original = handle.update(cx, |view, _, cx| {
            view.page = 3;
            view.color_picker = None;
            view.metric_picker = None;
            let original = view.draft.appearance.clone();
            view.draft.appearance.dps_metrics[0] = Metric::Dps;
            view.draft.appearance.dps_color = 0xffba7b55;
            cx.notify();
            original
        })?;
        click(handle, 370., 134., cx)?;
        anyhow::ensure!(handle.update(cx, |view, _, _| view.metric_picker)? == Some(("DPS", 0)), "Preview slot did not open the DPS metric menu");
        click(handle, 740., 300., cx)?;
        anyhow::ensure!(handle.update(cx, |view, _, _| view.metric_picker.is_none())?, "Clicking outside did not dismiss the metric menu");
        click(handle, 370., 134., cx)?;
        click(handle, 382., 163., cx)?;
        anyhow::ensure!(handle.update(cx, |view, _, _| view.metric_picker.is_none() && view.draft.appearance.dps_metrics[0] == Metric::None)?, "Picking None did not update and close the anchored menu");
        click(handle, 300., 340., cx)?;
        anyhow::ensure!(handle.update(cx, |view, _, _| view.color_picker)? == Some(("appearance.dps_color", "DPS")), "DPS swatch did not open its own color editor");
        click(handle, 666., 434., cx)?;
        anyhow::ensure!(handle.update(cx, |view, _, _| view.draft.appearance.dps_color == Preferences::default().appearance.dps_color)?, "Reset did not restore the default role color");
        handle.update(cx, |view, _, cx| {
            view.draft.appearance = original;
            view.color_picker = None;
            view.metric_picker = None;
            view.apply_draft(cx);
        })?;
        // Dragging across a text field selects its text, even past the field's edge,
        // and double-clicking selects one word.
        handle.update(cx, |view, _, cx| {
            view.page = 7;
            cx.notify();
        })?;
        fn press(
            handle: gpui::WindowHandle<MeterSettings>,
            from: (f32, f32),
            to: (f32, f32),
            clicks: usize,
            cx: &mut gpui::AsyncApp,
        ) -> anyhow::Result<()> {
            use gpui::{MouseMoveEvent, MouseUpEvent, PlatformInput};
            cx.update_window(handle.into(), |_, window, cx| {
                let _ = window.draw(cx);
                let start = point(px(from.0), px(from.1));
                let end = point(px(to.0), px(to.1));
                window.simulate_mouse_move(start, cx);
                let _ = window.draw(cx);
                window.dispatch_event(PlatformInput::MouseDown(MouseDownEvent { position: start, button: MouseButton::Left, modifiers: Modifiers::default(), click_count: clicks, first_mouse: false }), cx);
                window.dispatch_event(PlatformInput::MouseMove(MouseMoveEvent { position: end, pressed_button: Some(MouseButton::Left), modifiers: Modifiers::default() }), cx);
                window.dispatch_event(PlatformInput::MouseUp(MouseUpEvent { position: end, button: MouseButton::Left, modifiers: Modifiers::default(), click_count: clicks }), cx);
                let _ = window.draw(cx);
            })?;
            Ok(())
        }
        let selected = |cx: &mut gpui::AsyncApp| {
            handle.update(cx, |view, _, cx| {
                view.inputs.get("advanced.servers.0.upload_url").map(|input| {
                    let input = input.read(cx);
                    (input.selected_text().to_owned(), input.text.clone())
                })
            })
        };
        press(handle, (236., 355.), (790., 355.), 1, cx)?;
        let (picked, text) = selected(cx)?.ok_or_else(|| anyhow::anyhow!("Upload address field missing"))?;
        anyhow::ensure!(!text.is_empty() && picked == text, "Dragging across the upload address selected {picked:?} of {text:?}");
        press(handle, (258., 355.), (258., 355.), 2, cx)?;
        let (picked, _) = selected(cx)?.ok_or_else(|| anyhow::anyhow!("Upload address field missing"))?;
        anyhow::ensure!(picked == "https", "Double-clicking the upload address selected {picked:?}");
        handle.update(cx, |view, _, cx| {
            view.page = 0;
            cx.notify();
        })?;
    }
    Ok(())
}
#[cfg(all(test, feature = "ui-verify"))]
mod tests {
    use super::*;
    use std::{fs, path::Path};

    struct Page {
        window: gpui::WindowHandle<MeterSettings>,
        view: gpui::VisualTestContext,
        controller: Arc<Mutex<Controller>>,
        app: gpui::TestAppContext,
    }
    impl Page {
        fn go(&mut self, page: usize) {
            let show = |view: &mut MeterSettings, _: &mut Window, cx: &mut Context<MeterSettings>| {
                view.page = page;
                view.status = None;
                cx.notify();
            };
            self.window.update(&mut self.view.cx, show).unwrap();
        }
        fn at(&mut self, key: &str) -> Bounds<gpui::Pixels> {
            self.view.update(|window, cx| {
                let _ = window.draw(cx);
            });
            let key: &'static str = Box::leak(key.to_owned().into_boxed_str());
            self.view.debug_bounds(key).unwrap_or_else(|| panic!("{key} is not on the page"))
        }
        fn click(&mut self, key: &str) {
            let place = self.at(key).center();
            self.view.simulate_click(place, gpui::Modifiers::default());
            self.view.run_until_parked();
        }
        /// The setting the rest of the app uses now.
        fn used(&self, path: &str) -> serde_json::Value {
            let settings = self.controller.lock().unwrap().meter_preferences().unwrap();
            let settings = serde_json::to_value(settings).unwrap();
            settings.pointer(&format!("/{}", path.replace('.', "/"))).unwrap().clone()
        }
        fn status(&mut self) -> String {
            self.window.update(&mut self.view.cx, |view, _, _| view.status.clone()).unwrap().unwrap_or_default()
        }
        fn windows(&self) -> usize {
            self.app.windows().len()
        }
    }

    #[test]
    fn every_button_on_the_meter_settings_pages_does_its_job() {
        let root = std::env::temp_dir().join(format!("toolbox-meter-settings-{}", std::process::id()));
        let release = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../release");
        let module = root.join("modules/shinra-meter-asura");
        fs::create_dir_all(module.join("resources/config/events")).unwrap();
        for file in ["profile.json", "camera-control.json", "module-catalog.json", "desktop-ui.json"] {
            fs::copy(release.join("defaults").join(file), root.join(file)).unwrap();
        }
        let shipped = release.join("modules/shinra-meter-asura");
        fs::copy(shipped.join("config.json"), module.join("config.json")).unwrap();
        let rules = "resources/config/events/events-common.xml";
        fs::copy(shipped.join(rules), module.join(rules)).unwrap();
        let controller = Arc::new(Mutex::new(Controller::open(&root).unwrap()));
        let app = gpui::TestAppContext::single();
        let window = app.update(|cx| MeterSettings::open_page(controller.clone(), 0, 0, true, cx)).unwrap();
        let view = gpui::VisualTestContext::from_window(window.into(), &app);
        view.simulate_resize(size(px(800.), px(1500.)));
        let mut page = Page { window, view, controller, app };

        // Switches and sliders that only work with another one on.
        for (at, key) in [(5, "advanced.boss_gauge.visible"), (6, "advanced.graph.enabled")] {
            page.go(at);
            if page.used(key) == false {
                page.click(key);
            }
        }
        let mode = page.used("advanced.graph.mode");
        page.click("graph-mode");
        assert_ne!(page.used("advanced.graph.mode"), mode);
        if page.used("advanced.graph.mode") != "CMA" {
            page.click("graph-mode");
        }
        // The last line of each role's menu can be seen and picked.
        page.go(3);
        for (role, saved) in [
            ("DPS", "dps_metrics"),
            ("Tank", "tank_metrics"),
            ("Healer", "healer_metrics"),
        ] {
            page.click(&format!("layout:{role}:0"));
            page.click("pick:Endu uptime");
            assert_eq!(page.used(&format!("appearance.{saved}.0")), "EnduDebuffUptime", "{role}");
        }
        let (mut switches, mut sliders, mut keys) = (0, 0, 0);
        for at in 0..PAGES.len() {
            page.go(at);
            let fields = page.window.update(&mut page.view.cx, |view, _, _| view.fields()).unwrap();
            for field in fields {
                match field {
                    Field::Toggle(path, _, enabled) => {
                        assert!(enabled, "{path}");
                        let before = page.used(path).as_bool().unwrap();
                        page.click(path);
                        assert_eq!(page.used(path), !before, "{path}");
                        page.click(path);
                        assert_eq!(page.used(path), before, "{path}");
                        switches += 1;
                    }
                    Field::Number(path, _, min, max, step, enabled) => {
                        assert!(enabled, "{path}");
                        let before = page.used(path);
                        page.click(path);
                        let after = page.used(path).as_f64().unwrap();
                        assert!((after - (min + max) / 2.).abs() <= step + 0.001, "{path}: {after}");
                        page.window.update(&mut page.view.cx, |view, _, cx| view.set(path, before, cx)).unwrap();
                        sliders += 1;
                    }
                    Field::Key(path, _) => {
                        page.click(&format!("set-{path}"));
                        page.view.simulate_keystrokes("ctrl-f9");
                        let set = page.used(path);
                        assert_eq!((&set["key"], &set["modifiers"]), (&"f9".into(), &2.into()), "{path}");
                        page.click(&format!("clear-{path}"));
                        assert_eq!(page.used(path)["key"], "None", "{path}");
                        keys += 1;
                    }
                    _ => {}
                }
            }
            assert_eq!(page.status(), "", "page {at}");
        }
        println!("clicked {switches} switches, {sliders} sliders, {keys} shortcuts");

        // Colors.
        for (at, colors) in [
            (2, vec!["appearance.background", "appearance.border", "appearance.self_color"]),
            (3, vec!["appearance.dps_color", "appearance.tank_color", "appearance.healer_color"]),
            (10, ["say", "emotes", "general", "trading", "group", "raid", "guild", "whisper", "area", "private_channel", "alliance"]
                .iter().map(|name| &*Box::leak(format!("advanced.chat_colors.{name}").into_boxed_str())).collect()),
        ] {
            page.go(at);
            for path in colors {
                page.click(path);
                page.click("preset:ff20b2aa");
                assert_eq!(page.used(path), 0xff20b2aa_u32, "{path}");
                page.click(path);
            }
        }

        // Upload servers and copy presets.
        page.go(7);
        let servers = page.used("advanced.servers").as_array().unwrap().len();
        let on = page.used("advanced.servers.0.enabled").as_bool().unwrap();
        page.click("server-enabled:0");
        assert_eq!(page.used("advanced.servers.0.enabled"), !on);
        page.click("server-add");
        assert_eq!(page.used("advanced.servers").as_array().unwrap().len(), servers + 1);
        // The new one is in view, with the keyboard in its first box.
        page.view.simulate_input("me");
        page.view.run_until_parked();
        assert_eq!(page.used(&format!("advanced.servers.{servers}.username")), "me");
        page.view.simulate_resize(size(px(800.), px(600.)));
        for _ in 0..3 {
            page.click("server-minimize:0");
            page.click("server-minimize:0");
            page.window.update(&mut page.view.cx, |view, _, cx| view.action("server-add", cx)).unwrap();
            page.view.run_until_parked();
            let last = page.used("advanced.servers").as_array().unwrap().len() - 1;
            let (top, bottom) = (page.at(&format!("server-minimize:{last}")), page.at(&format!("remove-server:{last}")));
            assert!(top.top() > px(40.) && bottom.bottom() < px(600.), "{top:?} {bottom:?}");
            page.click(&format!("remove-server:{last}"));
            page.window.update(&mut page.view.cx, |view, _, _| view.scroll.set_offset(Default::default())).unwrap();
        }
        page.view.simulate_resize(size(px(800.), px(1500.)));
        // Minimizing one hides its boxes and moves the next one up. It is remembered.
        let below = page.at(&format!("server-minimize:{servers}")).top();
        page.click("server-minimize:0");
        assert_eq!(page.used("advanced.servers.0.minimized"), true);
        assert!(page.at(&format!("server-minimize:{servers}")).top() < below - px(200.));
        page.click("server-minimize:0");
        assert_eq!(page.at(&format!("server-minimize:{servers}")).top(), below);
        page.click(&format!("remove-server:{servers}"));
        assert_eq!(page.used("advanced.servers").as_array().unwrap().len(), servers);
        page.go(12);
        let presets = page.used("hotkeys.copies").as_array().unwrap().len();
        page.click("copy-add");
        assert_eq!(page.used("hotkeys.copies").as_array().unwrap().len(), presets + 1);

        // Without a game these say what is missing instead of doing nothing.
        for (menu, action) in [
            ("", "reset"), ("", "pause"), ("", "upload-glyphs"),
            ("home-export", "upload"), ("home-export", "excel"), ("home-export", "json"),
        ] {
            page.go(0);
            if !menu.is_empty() {
                let place = page.at(menu).center();
                page.view.simulate_mouse_move(gpui::point(px(5.), px(5.)), None, gpui::Modifiers::default());
                page.view.simulate_mouse_move(place, None, gpui::Modifiers::default());
            }
            page.click(action);
            assert!(page.status().contains("Start the engine first"), "{action}: {}", page.status());
        }
        page.go(0);
        page.click("discord");
        assert_eq!(page.app.opened_url().as_deref(), Some("https://discord.gg/anUXQTp"));
        for (action, address) in [("wiki", "/wiki"), ("patch", "/wiki/Patch-note"), ("issues", "/issues")] {
            page.view.simulate_mouse_move(gpui::point(px(5.), px(5.)), None, gpui::Modifiers::default());
            let place = page.at("home-github").center();
            page.view.simulate_mouse_move(place, None, gpui::Modifiers::default());
            page.click(action);
            assert!(page.app.opened_url().unwrap().ends_with(address), "{action}");
        }

        // Messages go away after 5 seconds, on another page, and with their own button.
        let wait = |page: &mut Page, seconds| {
            page.at("home-github");
            page.view.executor().advance_clock(std::time::Duration::from_secs(seconds));
            page.view.run_until_parked();
        };
        page.go(0);
        page.click("reset");
        wait(&mut page, 4);
        assert!(!page.status().is_empty());
        wait(&mut page, 2);
        assert_eq!(page.status(), "");
        page.click("reset");
        assert!(!page.status().is_empty());
        page.at("message");
        page.view.simulate_click(gpui::point(px(100.), px(TITLE_HEIGHT + 10. + 37. + 18.)), gpui::Modifiers::default());
        assert_eq!(page.status(), "");
        assert_eq!(
            saved_message(Path::new("C:\\Me\\Documents/ShinraMeter/Boss 1.7z")),
            "Saved Boss 1.7z\nIn C:\\Me\\Documents\\ShinraMeter"
        );
        assert_eq!(upload_message("Fight", vec![Ok("https://a".into())]), Ok("Fight uploaded\nhttps://a".into()));
        assert!(upload_message("Fight", vec![Ok("a".into()), Err("b".into())]).is_err());

        // The windows behind the other buttons. Sound is muted, so this stays silent.
        page.go(8);
        page.click("advanced.mute_sound");
        for (at, action) in [(8, "test-alert"), (8, "events"), (0, "history"), (0, "chat")] {
            let before = page.windows();
            page.go(at);
            page.click(action);
            assert_eq!(page.windows(), before + 1, "{action}: {}", page.status());
            if action == "test-alert" {
                assert!(page.status().starts_with("Sound is off"), "{}", page.status());
            }
        }

        // Closing the window keeps the changes for the next start.
        page.go(0);
        page.click("close");
        let saved: serde_json::Value = serde_json::from_slice(&fs::read(module.join("config.json")).unwrap()).unwrap();
        assert_eq!(saved["advanced"]["mute_sound"], true);
        assert_eq!(saved["appearance"]["dps_color"], 0xff20b2aa_u32);
        assert_eq!(saved["hotkeys"]["copies"].as_array().unwrap().len(), presets + 1);
        drop(page);
        let _ = fs::remove_dir_all(root);
    }
}
