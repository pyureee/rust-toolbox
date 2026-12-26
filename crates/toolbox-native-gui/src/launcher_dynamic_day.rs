/// The switch beside "With weather".
fn day_track(p: Palette, on: bool) -> AnyElement {
    if p.slate {
        return slate::switch("day-weather-knob", on).into_any_element();
    }
    div()
        .w(px(36.))
        .h(px(20.))
        .flex_shrink_0()
        .px(px(3.))
        .flex()
        .items_center()
        .rounded_full()
        .when(on, |track| track.justify_end())
        .bg(if on { rgb(p.accent).into() } else { tint_alpha(p.muted, 0.35) })
        .child(div().size(px(14.)).rounded_full().bg(rgb(if on { p.on_accent } else { p.ink })))
        .into_any_element()
}
fn day_caption(p: Palette, text: &'static str) -> gpui::Div {
    if p.slate {
        return slate::caption(text);
    }
    div().text_size(px(11.)).text_color(rgb(p.muted)).child(text)
}
impl Launcher {
    fn reload_dynamic_day(&mut self, cx: &mut Context<Self>) {
        let result = self.controller.lock().unwrap().read_dynamic_day();
        self.day_data = result.ok();
        self.mod_filter_cache = None;
        self.day_error = None;
        cx.notify();
    }
    /// Picks up what was changed elsewhere, such as in chat.
    pub(crate) fn follow_dynamic_day(&mut self, cx: &mut Context<Self>) {
        if self.day_busy {
            return;
        }
        let day = self.controller.lock().unwrap().read_dynamic_day().ok();
        if day != self.day_data {
            self.day_data = day;
            self.mod_filter_cache = None;
            cx.notify();
        }
    }
    /// The Dynamic Day page for the window over the game.
    pub(crate) fn dynamic_day_menu(&self, cx: &mut Context<Self>) -> AnyElement {
        let page = self.dynamic_day_page(Palette::over_game(&self.state.theme_color), cx);
        // The launcher's text size, which the page is made for.
        div().size_full().text_size(px(13.)).child(page).into_any_element()
    }
    fn run_day_action(
        &mut self,
        action: impl FnOnce(&mut Controller) -> anyhow::Result<serde_json::Value> + Send + 'static,
        cx: &mut Context<Self>,
    ) {
        if self.day_busy {
            return;
        }
        self.day_busy = true;
        self.day_error = None;
        let controller = self.controller.clone();
        cx.spawn(async move |view, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { action(&mut controller.lock().unwrap()) })
                .await;
            let _ = view.update(cx, |view, cx| {
                view.day_busy = false;
                match result {
                    Ok(data) => {
                        view.day_data = Some(data);
                        view.mod_filter_cache = None;
                    }
                    Err(error) => view.day_error = Some(format!("{error:#}")),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
    fn change_day(&mut self, changes: serde_json::Value, cx: &mut Context<Self>) {
        self.run_day_action(
            move |controller| {
                controller.update_dynamic_day(changes.as_object().cloned().unwrap_or_default())
            },
            cx,
        );
    }
    fn day_control(
        &self,
        id: &'static str,
        index: usize,
        selected: bool,
        usable: bool,
        p: Palette,
        action: impl Fn(&mut Self, &mut Context<Self>) + Clone + 'static,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let keyboard_action = action.clone();
        let clear = gpui::transparent_black();
        let (edge, fill, hover, press) = match (p.slate, selected) {
            (true, true) => (rgb(slate::peach_edge()).into(), rgb(slate::peach()).into(), rgb(slate::peach_well()).into(), rgb(slate::peach_well()).into()),
            (true, false) => (p.soft_edge, clear, slate::wash(), slate::hairline()),
            (_, true) => (tint_alpha(p.accent, 0.72), tint_alpha(p.accent, 0.13), tint_alpha(p.accent, 0.19), tint_alpha(p.accent, 0.25)),
            _ => (p.soft_edge, tint_alpha(p.ink, 0.035), tint_alpha(p.accent, 0.075), tint_alpha(p.accent, 0.25)),
        };
        div()
            .debug_selector(|| id.to_owned())
            .id(id)
            .rounded(px(if p.slate { 14. } else { 9. }))
            .border_1()
            .border_color(edge)
            .bg(fill)
            .when(usable, |el| {
                el.cursor_pointer()
                    .track_focus(
                        &self.day_focus[index]
                            .clone()
                            .tab_index(index as isize)
                            .tab_stop(
                                !(1..=2).contains(&index)
                                    || selected
                                    || (index == 1
                                        && self
                                            .day_data
                                            .as_ref()
                                            .is_some_and(|day| day["randomActive"] == true)),
                            ),
                    )
                    .hover(move |s| s.bg(hover))
                    .active(move |s| s.bg(press))
                    .focus_visible(move |s| if p.slate { slate::ring(s) } else { s.border_color(rgb(p.ink)) })
                    .on_click(cx.listener(move |view, event, window, cx| {
                        // Keys are taken below, on the way down.
                        if !matches!(event, gpui::ClickEvent::Keyboard(_)) {
                            view.day_focus[index].focus(window, cx);
                            action(view, cx);
                        }
                    }))
                    .on_key_down(cx.listener(move |view, event: &KeyDownEvent, _, cx| {
                        if !event.is_held
                            && !event.keystroke.modifiers.control
                            && matches!(event.keystroke.key.as_str(), "space" | "enter")
                        {
                            keyboard_action(view, cx);
                            cx.stop_propagation();
                        }
                    }))
            })
    }

    fn reroll_day(&mut self, cx: &mut Context<Self>) {
        self.run_day_action(
            |controller| {
                controller.reroll_dynamic_day()?;
                controller.read_dynamic_day()
            },
            cx,
        );
    }

    fn dynamic_day_page(&self, p: Palette, cx: &mut Context<Self>) -> AnyElement {
        use serde_json::json;
        const MODES: [(&str, &str, &str); 2] = [
            ("day-local", "local", "Dynamic"),
            ("day-static", "static", "Static"),
        ];
        const PRESETS: [(&str, &str, bool); 8] = [
            ("night", "Night", false),
            ("morning", "Morning", false),
            ("day", "Day", false),
            ("evening", "Evening", false),
            ("night-weather", "Night", true),
            ("morning-weather", "Morning", true),
            ("day-weather", "Day", true),
            ("evening-weather", "Evening", true),
        ];
        let Some(data) = &self.day_data else {
            return div().when(!p.slate, |d| d.p(px(22.))).child("Dynamic Day is not available in this profile. Install its folder from My Mods.").into_any_element();
        };
        let mode = data["timeType"].as_str().unwrap_or("local");
        let effect = data["enabled"] == true;
        let weather = data["useWeather"] == true;
        let preset = data["staticTime"].as_str().unwrap_or("night");
        let connected = self
            .state
            .engine
            .as_ref()
            .is_some_and(|e| e.running_connections > 0);
        let roll_ready = connected && effect && !self.day_busy;
        let dot = |selected: bool| {
            div()
                .size(px(17.))
                .flex()
                .items_center()
                .justify_center()
                .flex_none()
                .rounded(px(9.))
                .border_1()
                .border_color(if selected {
                    rgb(p.accent).into()
                } else {
                    tint_alpha(p.muted, 0.67)
                })
                .when(selected, |e| {
                    e.child(div().size(px(7.)).rounded(px(4.)).bg(rgb(p.accent)))
                })
        };
        let toggle = if p.slate {
            slate::switch_button("day-effect", effect, false)
                .track_focus(&self.day_focus[0].clone().tab_index(0).tab_stop(true))
                .on_click(cx.listener(move |view, _, window, cx| {
                    view.day_focus[0].focus(window, cx);
                    view.change_day(json!({"enabled": !effect}), cx);
                }))
        } else {
            self
                .day_control(
                    "day-effect",
                    0,
                    false,
                    true,
                    p,
                    move |view, cx| {
                        view.change_day(json!({"enabled": !effect}), cx);
                    },
                    cx,
                )
                .flex()
                .items_center()
                .gap(px(9.))
                .px(px(10.))
                .h(px(36.))
                .flex_none()
                .child(
                    div()
                        .w(px(36.))
                        .h(px(20.))
                        .rounded(px(10.))
                        .p(px(2.5))
                        .flex()
                        .items_center()
                        .justify_between()
                        .border_1()
                        .border_color(tint_alpha(p.muted, 0.48))
                        .bg(if effect {
                            rgb(p.accent).into()
                        } else {
                            tint_alpha(p.muted, 0.17)
                        })
                        .when(effect, |t| t.child(div().size(px(1.))))
                        .child(
                            div()
                                .size(px(13.))
                                .rounded(px(7.))
                                .bg(rgb(if effect {
                                    0x132131
                                } else {
                                    p.ink
                                })),
                        ),
                )
                .child(
                    div()
                        .w(px(22.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(if effect { "On" } else { "Off" }),
                )
        };
        // Notes are a little bigger in the launcher.
        let note = |over_game: f32| px(if p.slate { 13. } else { over_game });
        let mut cards = div().flex().flex_col().gap(px(if p.slate { 10. } else { 7. }));
        for (position, (id, value, label)) in MODES.into_iter().enumerate() {
            let selected = data["randomActive"] != true && mode == value;
            let show_weather = selected && value == "local";
            let card = self
                .day_control(
                    id,
                    position + 1,
                    selected,
                    true,
                    p,
                    move |view, cx| {
                        if !selected {
                            view.change_day(json!({"timeType": value}), cx);
                        }
                    },
                    cx,
                )
                .on_key_down(cx.listener(move |view, event: &KeyDownEvent, window, cx| {
                    let next = match event.keystroke.key.as_str() {
                        "left" | "up" => (position + 1) % MODES.len(),
                        "right" | "down" => (position + 1) % MODES.len(),
                        _ => return,
                    };
                    if !view.day_busy && !event.keystroke.modifiers.control {
                        view.day_focus[next + 1].focus(window, cx);
                        view.change_day(json!({"timeType": MODES[next].1}), cx);
                        cx.stop_propagation();
                    }
                }))
                .w_full()
                .min_h(px(if p.slate { 62. } else { 48. }))
                .px(px(if p.slate { 18. } else { 14. }))
                .py(px(7.))
                .flex()
                .items_center()
                .justify_between()
                .gap(px(12.))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(12.))
                        .child(dot(selected))
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .child(
                                    div()
                                        .text_size(px(if p.slate { 16. } else { 14.5 }))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .child(label),
                                )
                                .child(
                                    div()
                                        .text_size(note(11.5))
                                        .text_color(rgb(p.muted))
                                        .child(if value == "local" {
                                            "Follows your local clock."
                                        } else {
                                            "Keeps one chosen time of day."
                                        }),
                                ),
                        ),
                )
                .when(show_weather, |card| {
                    card.child(
                        self.day_control(
                            "day-use-weather",
                            3,
                            weather,
                            true,
                            p,
                            move |view, cx| {
                                view.change_day(json!({"useWeather": !weather}), cx);
                            },
                            cx,
                        )
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .h(px(32.))
                        .px(px(10.))
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .flex_none()
                        .child(
                            div()
                                .text_size(note(12.))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(rgb(if weather { p.ink } else { p.muted }))
                                .child("With weather"),
                        )
                        .child(day_track(p, weather)),
                    )
                });
            cards = cards.child(card);
            if selected && value == "static" {
                let mut grid = div()
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .px(px(6.))
                    .pt(px(2.))
                    .pb(px(2.))
                    .child(day_caption(p, "STATIC PRESETS"));
                for (row_index, choices) in PRESETS.chunks_exact(4).enumerate() {
                    let mut row = div().w_full().flex().gap(px(10.));
                    for (column, &(value, title, weather)) in choices.iter().enumerate() {
                        let active = preset == value;
                        row = row.child(
                            self.day_control(
                                value,
                                4 + row_index * 4 + column,
                                active,
                                true,
                                p,
                                move |view, cx| {
                                    if !active {
                                        view.change_day(json!({"staticTime": value}), cx);
                                    }
                                },
                                cx,
                            )
                            .flex_1()
                            .min_w_0()
                            .min_h(px(46.))
                            .px(px(10.))
                            .py(px(5.))
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .child(dot(active))
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .child(div().text_size(px(13.5)).font_weight(FontWeight::SEMIBOLD).child(title))
                                    .child(
                                        div()
                                            .text_size(note(11.))
                                            .text_color(rgb(p.muted))
                                            .child(if weather { "With weather" } else { "Clear" }),
                                    ),
                            ),
                        );
                    }
                    grid = grid.child(row);
                }
                cards = cards.child(grid);
            }
        }
        let random_hint = if !effect {
            Some("Turn Dynamic Day on to roll a random preset.")
        } else if !connected {
            Some("Join TERA to roll a random preset.")
        } else {
            None
        };
        cards = cards.child(
            div()
                .pt(px(2.))
                .flex()
                .items_center()
                .gap(px(12.))
                .child(
                    self.day_control("day-random", 12, false, roll_ready, p, Self::reroll_day, cx)
                        .when(!roll_ready, |button| button.opacity(0.55))
                        .h(px(42.))
                        .px(px(15.))
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .flex_none()
                        .child(
                            div()
                                .text_size(px(15.))
                                .text_color(rgb(if roll_ready { p.accent } else { p.muted }))
                                .child(if p.slate {
                                    slate::icon("refresh", slate::ink(), 16.).into_any_element()
                                } else {
                                    "\u{21bb}".into_any_element()
                                }),
                        )
                        .child(
                            div()
                                .text_size(px(13.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .child("Random"),
                        )
                        .when(p.slate, |button| button.h(px(38.)).rounded_full()),
                )
                .when_some(random_hint, |row, hint| {
                    row.child(
                        div()
                            .text_size(note(12.))
                            .text_color(rgb(p.faint))
                            .child(hint),
                    )
                }),
        );
        div()
            .id("dynamic-day-page")
            .tab_group()
            .size_full()
            .overflow_y_scroll()
            .when(!p.slate, |page| page.p(px(16.)))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(if p.slate { 12. } else { 9. }))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(14.))
                            .child(if p.slate {
                                // The name is above the page already.
                                day_caption(p, "LIGHTING MODE").flex_1()
                            } else {
                                div().flex_1().flex().flex_col().gap(px(2.)).child(
                                    div()
                                        .text_size(px(22.))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .child("Dynamic Day"),
                                )
                            })
                            .child(toggle),
                    )
                    .when_some(self.day_error.clone(), |d, error| {
                        d.child(div().text_color(rgb(p.bad)).child(error))
                    })
                    .when(!p.slate, |page| page.child(day_caption(p, "LIGHTING MODE")))
                    .child(cards),
            )
            .into_any_element()
    }
}
