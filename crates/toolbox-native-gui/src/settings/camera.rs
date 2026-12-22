use super::*;

/// One number on the Camera Control page. Shake is saved as a multiplier and
/// shown as a percentage, where 100% is how the game normally shakes.
struct Dial {
    key: &'static str,
    label: &'static str,
    min: f64,
    max: f64,
    step: f64,
    percent: bool,
    /// Shown in the empty box: a range most people will be happy with.
    hint: &'static str,
    presets: &'static [(&'static str, f64)],
}

const DISTANCE: Dial = Dial {
    key: "distanceValue",
    label: "Camera Distance",
    min: 10.,
    max: 1000.,
    step: 10.,
    percent: false,
    hint: "Try 100 – 150",
    presets: &[("Default", 170.), ("Far", 300.), ("Very Far", 500.)],
};
const FOV: Dial = Dial {
    key: "fovValue",
    label: "Field of View",
    min: 30.,
    max: 120.,
    step: 1.,
    percent: false,
    hint: "Try 80 – 110",
    presets: &[("Default", 71.), ("Wide", 90.), ("Very Wide", 110.)],
};
const POWER: Dial = Dial {
    key: "shakePower",
    label: "Shake Strength",
    min: 0.,
    max: 10_000.,
    step: 25.,
    percent: true,
    hint: "Try 25 – 100",
    presets: &[],
};
const SPEED: Dial = Dial {
    key: "shakeSpeed",
    label: "Shake Speed",
    min: 0.,
    max: 10_000.,
    step: 25.,
    percent: true,
    hint: "Try 50 – 100",
    presets: &[],
};
const DIALS: [&Dial; 4] = [&DISTANCE, &FOV, &POWER, &SPEED];

#[derive(Clone, Copy)]
enum Change {
    Step(f64),
    Set(f64),
}

impl Dial {
    fn shown(&self, data: &Value) -> f64 {
        let value = data[self.key].as_f64().unwrap_or(0.);
        // Two decimals are plenty, and hide floating point leftovers.
        (if self.percent { value * 100. } else { value } * 100.).round() / 100.
    }
    fn saved(&self, shown: f64) -> Value {
        let value = if self.percent { shown / 100. } else { shown };
        if value.fract() == 0. {
            serde_json::json!(value as i64)
        } else {
            serde_json::json!(value)
        }
    }
    fn parse(&self, raw: &str) -> Result<Value, String> {
        let help = || {
            format!(
                "Type a number from {} to {}.",
                self.min, self.max
            )
        };
        let text = raw.trim();
        let text = if self.percent { text.trim_end_matches('%').trim_end() } else { text };
        let value: f64 = text.parse().map_err(|_| help())?;
        if (self.min..=self.max).contains(&value) {
            Ok(self.saved(value))
        } else {
            Err(help())
        }
    }
}

fn dial(key: &str) -> Option<&'static Dial> {
    DIALS.into_iter().find(|dial| dial.key == key)
}

pub(super) fn is_dial(module: &str, key: &str) -> bool {
    module == "camera-control" && dial(key).is_some()
}

pub(super) fn validate(key: &str, raw: &str) -> Result<Value, String> {
    dial(key)
        .ok_or_else(|| "This setting is no longer available.".to_owned())?
        .parse(raw)
}

pub(super) fn saved_label(key: &str) -> Option<&'static str> {
    match key {
        "distanceEnabled" => Some(DISTANCE.label),
        "fovEnabled" => Some(FOV.label),
        "shakeEnabled" => Some("Screen Shake"),
        _ => dial(key).map(|dial| dial.label),
    }
}

/// Every button on the page, so each keeps its keyboard focus between frames.
pub(super) fn focus_keys() -> Vec<String> {
    DIALS
        .into_iter()
        .flat_map(|dial| {
            (0..2 + dial.presets.len()).map(|part| format!("camera.{}.{part}", dial.key))
        })
        .collect()
}

impl SettingsWindow {
    #[cfg(feature = "ui-verify")]
    pub(crate) fn preview_camera_input(&mut self, text: &str, cx: &mut Context<Self>) {
        self.editing = Some(DISTANCE.key.into());
        self.input.update(cx, |input, cx| {
            input.set_placeholder(DISTANCE.hint);
            input.set_text(text.into(), cx);
        });
        self.error = validate(DISTANCE.key, text)
            .err()
            .map(|message| (DISTANCE.key.into(), message));
    }

    pub(super) fn camera_commit(&mut self, key: &str, raw: &str, cx: &mut Context<Self>) -> bool {
        // Leaving the box empty keeps the current number.
        if raw.trim().is_empty() {
            return true;
        }
        match validate(key, raw) {
            Ok(value) => self.persist(key, value, cx),
            Err(message) => {
                self.error = Some((key.into(), message));
                cx.notify();
                false
            }
        }
    }

    fn camera_change(&mut self, dial: &Dial, change: Change, cx: &mut Context<Self>) {
        // Save a number still being typed first, then step from that.
        if !self.finish_edit(cx) {
            return;
        }
        let next = match change {
            Change::Step(by) => (dial.shown(&self.data) + by).clamp(dial.min, dial.max),
            Change::Set(value) => value,
        };
        self.persist(dial.key, dial.saved(next), cx);
    }

    fn camera_edit(&mut self, dial: &Dial, window: &mut Window, cx: &mut Context<Self>) {
        if !self.finish_edit(cx) {
            return;
        }
        self.editing = Some(dial.key.into());
        self.input.update(cx, |input, cx| {
            input.set_placeholder(dial.hint);
            input.set_text(String::new(), cx);
        });
        self.input.read(cx).focus.clone().focus(window, cx);
        cx.notify();
    }

    fn camera_button(
        &self,
        dial: &'static Dial,
        part: usize,
        label: &'static str,
        change: Change,
        locked: bool,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let p = self.colors;
        let id = format!("camera.{}.{part}", dial.key);
        let selected = matches!(change, Change::Set(value) if value == dial.shown(&self.data));
        let focus = self.focus.get(&id).cloned();
        div()
            .id(SharedString::from(id))
            .h(px(32.))
            .min_w(px(34.))
            .px(px(11.))
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(8.))
            .border_1()
            .border_color(if selected { tint(p.accent, 0xa8) } else { p.edge() })
            .bg(if selected { tint(p.accent, 0x30) } else { tint(p.ink, 0x06) })
            .text_sm()
            .child(label)
            .when(!locked, |button| {
                button
                    .when_some(focus, |button, focus| {
                        button.track_focus(&focus.tab_index(0).tab_stop(true))
                    })
                    .cursor_pointer()
                    .hover(move |s| s.bg(tint(p.accent, 0x24)).border_color(tint(p.accent, 0xa8)))
                    .focus_visible(move |s| s.border_color(rgb(p.accent)))
                    .on_click(cx.listener(move |view, _, _, cx| {
                        view.camera_change(dial, change, cx);
                    }))
                    .on_key_down(cx.listener(move |view, event: &KeyDownEvent, _, cx| {
                        if !event.keystroke.modifiers.control
                            && matches!(event.keystroke.key.as_str(), "space" | "enter")
                        {
                            view.camera_change(dial, change, cx);
                            cx.stop_propagation();
                        }
                    }))
            })
            .into_any_element()
    }

    fn camera_dial(
        &self,
        dial: &'static Dial,
        locked: bool,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let p = self.colors;
        let editing = self.editing.as_deref() == Some(dial.key);
        let invalid = self.error.as_ref().is_some_and(|(key, _)| key == dial.key);
        let value = dial.shown(&self.data);
        let manual = if editing {
            div()
                .w(px(120.))
                .flex_shrink_0()
                .px_2()
                .py_1()
                .rounded(px(8.))
                .border_1()
                .border_color(rgb(if invalid { p.error() } else { p.accent }))
                .bg(tint(p.ink, 0x08))
                .child(self.input.clone())
                .into_any_element()
        } else {
            let focus = self.focus.get(dial.key).cloned();
            div()
                .id(SharedString::from(format!("value-{}", dial.key)))
                .w(px(120.))
                .h(px(32.))
                .flex_shrink_0()
                .flex()
                .items_center()
                .px_2()
                .rounded(px(8.))
                .border_1()
                .border_color(p.edge())
                .bg(tint(p.ink, 0x06))
                .text_sm()
                .text_color(tint(p.muted, 0xa0))
                .child(dial.hint)
                .when(!locked, |button| {
                    button
                        .when_some(focus, |button, focus| {
                            button.track_focus(&focus.tab_index(0).tab_stop(true))
                        })
                        .cursor_text()
                        .hover(move |s| s.border_color(tint(p.accent, 0xa8)))
                        .focus_visible(move |s| s.border_color(rgb(p.accent)))
                        .on_click(cx.listener(move |view, _, window, cx| {
                            view.camera_edit(dial, window, cx);
                        }))
                        .on_key_down(cx.listener(move |view, event: &KeyDownEvent, window, cx| {
                            if !event.is_held
                                && matches!(event.keystroke.key.as_str(), "space" | "enter")
                            {
                                view.camera_edit(dial, window, cx);
                                cx.stop_propagation();
                            }
                        }))
                })
                .into_any_element()
        };
        div()
            .flex()
            .items_center()
            .gap(px(6.))
            .child(self.camera_button(dial, 0, "−", Change::Step(-dial.step), locked, cx))
            .child(
                div()
                    .w(px(64.))
                    .flex_shrink_0()
                    .text_center()
                    .text_size(px(16.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(if dial.percent { format!("{value}%") } else { value.to_string() }),
            )
            .child(self.camera_button(dial, 1, "+", Change::Step(dial.step), locked, cx))
            .child(div().pl(px(6.)).text_sm().text_color(rgb(p.muted)).child("or type"))
            .child(manual)
    }

    fn camera_card(
        &self,
        switch: &'static str,
        title: &'static str,
        tips: [&'static str; 2],
        dials: &[&'static Dial],
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let p = self.colors;
        let on = self.data[switch] == true;
        let mut controls = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_x(px(22.))
            .gap_y(px(6.))
            .when(!on, |row| row.opacity(0.4));
        for &dial in dials {
            controls = controls.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .when(dials.len() > 1, |row| {
                        row.child(div().text_sm().child(dial.label))
                    })
                    .child(self.camera_dial(dial, !on, cx)),
            );
            if !dial.presets.is_empty() {
                let mut presets = div().flex().items_center().gap(px(6.));
                for (index, &(label, value)) in dial.presets.iter().enumerate() {
                    presets = presets.child(self.camera_button(
                        dial,
                        index + 2,
                        label,
                        Change::Set(value),
                        !on,
                        cx,
                    ));
                }
                controls = controls.child(presets);
            }
        }
        let error = self
            .error
            .as_ref()
            .filter(|(key, _)| key == switch || dials.iter().any(|dial| dial.key == key))
            .map(|(_, message)| message.clone());
        let editing = dials
            .iter()
            .any(|dial| self.editing.as_deref() == Some(dial.key));
        div()
            .flex()
            .flex_col()
            .flex_shrink_0()
            .gap(px(7.))
            .px(px(16.))
            .py(px(8.))
            .rounded(px(11.))
            .border_1()
            .border_color(if on { tint(p.accent, 0x86) } else { p.edge() })
            .bg(if on { tint(p.accent, 0x14) } else { tint(p.ink, 0x08) })
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_4()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(2.))
                            .min_w_0()
                            .flex_1()
                            .child(
                                div()
                                    .text_size(px(15.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(title),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(rgb(p.muted))
                                    .child(tips[usize::from(!on)]),
                            ),
                    )
                    .when(self.focus.contains_key(switch), |row| {
                        row.child(self.control(switch, &Value::Bool(on), 0, false, cx))
                    }),
            )
            .child(controls)
            .when(editing && error.is_none(), |card| {
                card.child(
                    div()
                        .text_xs()
                        .text_color(rgb(p.muted))
                        .child("Press Enter to save, or Esc to cancel."),
                )
            })
            .when_some(error, |card, message| {
                card.child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .child(
                            div()
                                .text_xs()
                                .text_color(rgb(p.error()))
                                .child(format!("Not saved: {message}")),
                        )
                        .child(
                            div()
                                .id(SharedString::from(format!("discard-{switch}")))
                                .text_xs()
                                .px_2()
                                .py_1()
                                .rounded(px(5.))
                                .border_1()
                                .border_color(p.edge())
                                .cursor_pointer()
                                .child("Cancel")
                                .on_click(cx.listener(|view, _, _, cx| view.discard(cx))),
                        ),
                )
            })
            .into_any_element()
    }

    pub(super) fn camera_section(&self, cx: &mut Context<Self>) -> Vec<gpui::AnyElement> {
        vec![
            self.camera_card(
                "distanceEnabled",
                "Camera Distance",
                [
                    "How far the camera can be from your character. A higher number is further away.",
                    "Off. If you just turned this off, TERA's normal distance returns after you restart the game.",
                ],
                &[&DISTANCE],
                cx,
            ),
            self.camera_card(
                "fovEnabled",
                "Field of View (FOV)",
                [
                    "How much you can see around you. A higher number shows more, but things look smaller.",
                    "Off. If you just turned this off, TERA's normal view returns after you restart the game.",
                ],
                &[&FOV],
                cx,
            ),
            self.camera_card(
                "shakeEnabled",
                "Screen Shake",
                [
                    "The screen shakes during big hits. 100% is normal, a lower number is gentler.",
                    "Off. The screen stays steady during big hits.",
                ],
                &[&POWER, &SPEED],
                cx,
            ),
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn numbers_are_checked_and_shake_is_shown_as_a_percentage() {
        assert_eq!(validate("fovValue", " 90 "), Ok(json!(90)));
        assert_eq!(validate("distanceValue", "1000"), Ok(json!(1000)));
        assert_eq!(validate("shakePower", "25%"), Ok(json!(0.25)));
        assert_eq!(validate("shakeSpeed", "100"), Ok(json!(1)));
        for (key, raw) in [
            ("fovValue", "29"),
            ("fovValue", "121"),
            ("fovValue", "wide"),
            ("fovValue", "NaN"),
            ("distanceValue", "1001"),
            ("shakePower", "-1"),
        ] {
            assert!(validate(key, raw).is_err(), "{key} {raw}");
        }
        let data = json!({"shakePower":0.07,"fovValue":71.5});
        assert_eq!(POWER.shown(&data), 7.);
        assert_eq!(FOV.shown(&data), 71.5);
        for dial in DIALS {
            for (_, value) in dial.presets {
                assert!((dial.min..=dial.max).contains(value));
            }
        }
        assert!(is_dial("camera-control", "fovValue"));
        assert!(!is_dial("other", "fovValue"));
    }
}
