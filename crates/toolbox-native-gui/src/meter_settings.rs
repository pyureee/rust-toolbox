//! Native settings editor. Additional original settings pages remain on the parity ledger.
use gpui::{
    div, prelude::*, px, rgb, size, Bounds, Context, TitlebarOptions, Window, WindowBounds,
    WindowOptions,
};
use std::sync::{Arc, Mutex};
use toolbox_native::{
    frontend::Controller,
    shinra::{presentation::Metric, Preferences},
};
pub struct MeterSettings {
    controller: Arc<Mutex<Controller>>,
    id: u64,
    draft: Preferences,
    error: Option<String>,
    page: usize,
}
const METRICS: &[Metric] = &[
    Metric::None,
    Metric::Dps,
    Metric::DamagePerc,
    Metric::CritRate,
    Metric::HealCritRate,
    Metric::Damage,
    Metric::DamageFromCrits,
    Metric::Deaths,
    Metric::Floortime,
    Metric::FloortimePerc,
    Metric::AggroPerc,
    Metric::EnduDebuffUptime,
];
impl MeterSettings {
    pub fn open(
        controller: Arc<Mutex<Controller>>,
        id: u64,
        cx: &mut gpui::App,
    ) -> anyhow::Result<()> {
        let draft = {
            let c = controller.lock().unwrap();
            c.meter_view(id)
                .map(|v| v.preferences.to_owned_preferences())
                .unwrap_or(c.meter_preferences()?)
        };
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                    None,
                    size(px(800.), px(600.)),
                    cx,
                ))),
                titlebar: Some(TitlebarOptions {
                    title: Some("Shinra Meter settings".into()),
                    ..Default::default()
                }),
                ..Default::default()
            },
            move |_, cx| {
                cx.new(|cx: &mut Context<Self>| {
                    cx.on_release(|view, _| {
                        let controller = view.controller.lock().unwrap();
                        let mut draft = view.draft.clone();
                        if let Ok(current) = controller.meter_preferences() {
                            draft.appearance.x = current.appearance.x;
                            draft.appearance.y = current.appearance.y;
                        }
                        if let Err(error) = controller.set_meter_preferences(view.id, draft) {
                            controller.note(
                                "ERROR",
                                format!("[Shinra] Saving meter settings: {error:#}"),
                            );
                        }
                    })
                    .detach();
                    Self {
                        controller,
                        id,
                        draft,
                        error: None,
                        page: 0,
                    }
                })
            },
        )?;
        Ok(())
    }
    fn edit(&mut self, action: &str, cx: &mut Context<Self>) {
        match action {
            "graph" => self.draft.advanced.graph.enabled = !self.draft.advanced.graph.enabled,
            "graph-mode" => {
                self.draft.advanced.graph.mode = if self.draft.advanced.graph.mode
                    == toolbox_native::shinra::preferences::GraphMode::CMA
                {
                    toolbox_native::shinra::preferences::GraphMode::DPS
                } else {
                    toolbox_native::shinra::preferences::GraphMode::CMA
                }
            }
            "cma-" => {
                self.draft.advanced.graph.cma_seconds = self
                    .draft
                    .advanced
                    .graph
                    .cma_seconds
                    .saturating_sub(1)
                    .max(1)
            }
            "cma+" => {
                self.draft.advanced.graph.cma_seconds =
                    (self.draft.advanced.graph.cma_seconds + 1).min(60)
            }
            "interval-" => {
                self.draft.advanced.graph.displayed_interval = self
                    .draft
                    .advanced
                    .graph
                    .displayed_interval
                    .saturating_sub(10)
            }
            "interval+" => {
                self.draft.advanced.graph.displayed_interval =
                    (self.draft.advanced.graph.displayed_interval + 10).min(600)
            }
            "topmost" => self.draft.topmost = !self.draft.topmost,
            "position" => {
                self.draft.appearance.remember_position = !self.draft.appearance.remember_position
            }
            "names" => self.draft.appearance.hide_names = !self.draft.appearance.hide_names,
            "general" => self.draft.appearance.hide_general = !self.draft.appearance.hide_general,
            "party" => self.draft.combat.party_only = !self.draft.combat.party_only,
            "bosses" => self.draft.combat.bosses_only = !self.draft.combat.bosses_only,
            "selfboss" => {
                self.draft.combat.boss_must_be_hit_by_me = !self.draft.combat.boss_must_be_hit_by_me
            }
            "scale-" => self.draft.scale = (self.draft.scale - 0.1).max(0.3),
            "scale+" => self.draft.scale = (self.draft.scale + 0.1).min(3.),
            "opacity-" => {
                self.draft.appearance.main_opacity =
                    (self.draft.appearance.main_opacity - 0.05).max(0.)
            }
            "opacity+" => {
                self.draft.appearance.main_opacity =
                    (self.draft.appearance.main_opacity + 0.05).min(1.)
            }
            "detail-" => {
                self.draft.appearance.detail_opacity =
                    (self.draft.appearance.detail_opacity - 0.05).max(0.)
            }
            "detail+" => {
                self.draft.appearance.detail_opacity =
                    (self.draft.appearance.detail_opacity + 0.05).min(1.)
            }
            "players-" => self.draft.shown_players = self.draft.shown_players.saturating_sub(1),
            "players+" => self.draft.shown_players = (self.draft.shown_players + 1).min(30),
            "rate-" => {
                self.draft.updates_per_second =
                    self.draft.updates_per_second.saturating_sub(1).max(1)
            }
            "rate+" => self.draft.updates_per_second = (self.draft.updates_per_second + 1).min(60),
            "save" => {
                let c = self.controller.lock().unwrap();
                // Preserve geometry changed by dragging while this editor was open.
                let current = c
                    .meter_view(self.id)
                    .map(|v| v.preferences.to_owned_preferences())
                    .or_else(|| c.meter_preferences().ok());
                if let Some(current) = current {
                    self.draft.appearance.x = current.appearance.x;
                    self.draft.appearance.y = current.appearance.y;
                }
                self.error = match c.set_meter_preferences(self.id, self.draft.clone()) {
                    Ok(()) => Some("Saved".into()),
                    Err(e) => Some(format!("{e:#}")),
                };
            }
            _ => {}
        }
        if action != "save" {
            self.error = self
                .controller
                .lock()
                .unwrap()
                .update_meter_preferences(self.id, self.draft.clone(), false)
                .err()
                .map(|e| format!("{e:#}"));
        }
        cx.notify();
    }
    fn button(
        &self,
        action: impl Into<String>,
        label: impl Into<String>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let action = action.into();
        div()
            .id(gpui::SharedString::from(action.clone()))
            .px_3()
            .py_1()
            .rounded_md()
            .bg(rgb(0x2e3942))
            .cursor_pointer()
            .hover(|s| s.bg(rgb(0x445560)))
            .child(label.into())
            .on_click(cx.listener(move |view, _, _, cx| view.edit(&action, cx)))
    }
    fn toggle(
        &self,
        action: &str,
        label: &str,
        on: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        div()
            .flex()
            .items_center()
            .justify_between()
            .child(label.to_owned())
            .child(self.button(action, if on { "On" } else { "Off" }, cx))
    }
    fn number(
        &self,
        name: &str,
        label: &str,
        value: String,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        div()
            .flex()
            .items_center()
            .justify_between()
            .child(label.to_owned())
            .child(
                div()
                    .flex()
                    .gap_2()
                    .items_center()
                    .child(self.button(format!("{name}-"), "−", cx))
                    .child(div().w(px(62.)).text_center().child(value))
                    .child(self.button(format!("{name}+"), "+", cx)),
            )
    }
}
impl Render for MeterSettings {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = &self.draft;
        let mut body = div()
            .id("meter-settings")
            .size_full()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap_3()
            .p_4()
            .bg(rgb(0x15191e))
            .text_color(rgb(0xeeeeee))
            .text_sm()
            .child(div().text_lg().child("Layout"))
            .child(self.number("scale", "Scale", format!("{:.1}×", p.scale), cx))
            .child(self.number(
                "opacity",
                "Main window opacity",
                format!("{:.0}%", p.appearance.main_opacity * 100.),
                cx,
            ))
            .child(self.number(
                "detail",
                "Detail window opacity",
                format!("{:.0}%", p.appearance.detail_opacity * 100.),
                cx,
            ))
            .child(self.number(
                "players",
                "Displayed players",
                p.shown_players.to_string(),
                cx,
            ))
            .child(self.number(
                "rate",
                "Updates per second",
                p.updates_per_second.to_string(),
                cx,
            ))
            .child(self.toggle("topmost", "Always on top", p.topmost, cx))
            .child(self.toggle(
                "position",
                "Remember window position",
                p.appearance.remember_position,
                cx,
            ))
            .child(self.toggle("names", "Hide player names", p.appearance.hide_names, cx))
            .child(self.toggle(
                "general",
                "Hide general statistics",
                p.appearance.hide_general,
                cx,
            ))
            .child(div().mt_3().text_lg().child("Combat"))
            .child(self.toggle("party", "Party only", p.combat.party_only, cx))
            .child(self.toggle("bosses", "Bosses only", p.combat.bosses_only, cx))
            .child(self.toggle(
                "selfboss",
                "Only bosses hit by me",
                p.combat.boss_must_be_hit_by_me,
                cx,
            ))
            .child(div().mt_3().text_lg().child("Player row metrics"));
        for (role, metrics) in [
            ("DPS", p.appearance.dps_metrics),
            ("Tank", p.appearance.tank_metrics),
            ("Healer", p.appearance.healer_metrics),
        ] {
            let mut row = div()
                .flex()
                .gap_1()
                .items_center()
                .child(div().w(px(45.)).child(role));
            for (index, metric) in metrics.iter().enumerate() {
                row = row.child(
                    div()
                        .id(gpui::SharedString::from(format!("{role}-{index}")))
                        .px_2()
                        .py_1()
                        .rounded_md()
                        .bg(rgb(0x2e3942))
                        .cursor_pointer()
                        .text_xs()
                        .child(format!("{metric:?}"))
                        .on_click(cx.listener(move |view, _, _, cx| {
                            let metrics = match role {
                                "DPS" => &mut view.draft.appearance.dps_metrics,
                                "Tank" => &mut view.draft.appearance.tank_metrics,
                                _ => &mut view.draft.appearance.healer_metrics,
                            };
                            let at = METRICS
                                .iter()
                                .position(|metric| *metric == metrics[index])
                                .unwrap_or(0);
                            metrics[index] = METRICS[(at + 1) % METRICS.len()];
                            view.error = view
                                .controller
                                .lock()
                                .unwrap()
                                .update_meter_preferences(view.id, view.draft.clone(), false)
                                .err()
                                .map(|error| format!("{error:#}"));
                            cx.notify();
                        })),
                );
            }
            body = body.child(row);
        }
        body = body.child(
            div()
                .mt_3()
                .flex()
                .justify_end()
                .child(self.button("save", "Save", cx)),
        );
        if let Some(error) = &self.error {
            body = body.child(div().text_color(rgb(0xf0bc80)).child(error.clone()));
        }
        if self.page == 1 {
            body = div()
                .id("meter-graph-settings")
                .size_full()
                .overflow_y_scroll()
                .p_4()
                .flex()
                .flex_col()
                .gap_3()
                .bg(rgb(0x212127))
                .text_color(rgb(0xffffff))
                .text_sm()
                .child(self.toggle(
                    "graph",
                    "Enable realtime graph",
                    p.advanced.graph.enabled,
                    cx,
                ))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child("Realtime graph mode")
                        .child(self.button(
                            "graph-mode",
                            format!("{:?}", p.advanced.graph.mode),
                            cx,
                        )),
                )
                .child(self.number(
                    "interval",
                    "Displayed interval (0 = all)",
                    p.advanced.graph.displayed_interval.to_string(),
                    cx,
                ))
                .child(self.number(
                    "cma",
                    "Moving average seconds",
                    p.advanced.graph.cma_seconds.to_string(),
                    cx,
                ));
        }
        let mut tabs = div()
            .h(px(40.))
            .flex()
            .items_center()
            .gap_2()
            .px_3()
            .bg(rgb(0x2d3438));
        for (index, label) in ["General and layout", "Graph"].into_iter().enumerate() {
            tabs = tabs.child(
                div()
                    .id(("settings-page", index))
                    .px_3()
                    .py_1()
                    .cursor_pointer()
                    .text_color(rgb(0xffffff))
                    .when(self.page == index, |element| element.bg(rgb(0x4c555f)))
                    .child(label)
                    .on_click(cx.listener(move |view, _, _, cx| {
                        view.page = index;
                        cx.notify();
                    })),
            );
        }
        div()
            .size_full()
            .flex()
            .flex_col()
            .font_family("Segoe UI")
            .child(tabs)
            .child(body)
            .child(
                div()
                    .h(px(28.))
                    .bg(rgb(0x212127))
                    .text_color(rgb(0xaaaaaa))
                    .text_xs()
                    .flex()
                    .justify_center()
                    .items_center()
                    .child("Settings are saved when closing this window and when closing meter"),
            )
    }
}
