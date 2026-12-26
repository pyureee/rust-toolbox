use super::*;

/// How a number is written in the mod's own settings.
#[derive(Clone, Copy)]
enum Saved {
    AsShown,
    /// NGSP only reads whole numbers.
    Whole,
    /// As a multiplier: 100% is saved as 1.
    Percent,
    /// Shown in seconds, but saved in thousandths like the original mod.
    Thousandths,
}

/// One number on a settings page.
pub(super) struct Dial {
    pub(super) key: &'static str,
    pub(super) label: &'static str,
    min: f64,
    max: f64,
    step: f64,
    saved: Saved,
    /// Shown after the number.
    unit: &'static str,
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
    saved: Saved::AsShown,
    unit: "",
    hint: "Try 100 – 150",
    presets: &[("Default", 170.), ("Far", 300.), ("Very Far", 500.)],
};
const FOV: Dial = Dial {
    key: "fovValue",
    label: "Field of View",
    min: 30.,
    max: 120.,
    step: 1.,
    saved: Saved::AsShown,
    unit: "",
    hint: "Try 80 – 110",
    presets: &[("Default", 71.), ("Wide", 90.), ("Very Wide", 110.)],
};
const POWER: Dial = Dial {
    key: "shakePower",
    label: "Shake Strength",
    min: 0.,
    max: 10_000.,
    step: 25.,
    saved: Saved::Percent,
    unit: "%",
    hint: "Try 25 – 100",
    presets: &[],
};
const SPEED: Dial = Dial {
    key: "shakeSpeed",
    label: "Shake Speed",
    min: 0.,
    max: 10_000.,
    step: 25.,
    saved: Saved::Percent,
    unit: "%",
    hint: "Try 50 – 100",
    presets: &[],
};
pub(super) const PET_FEED: Dial = Dial {
    key: "feedWhenBelow",
    label: "Feed When Stamina Drops To",
    min: 1.,
    max: 99.,
    step: 5.,
    saved: Saved::AsShown,
    unit: "%",
    hint: "Try 10 – 50",
    presets: &[("Low", 10.), ("Half", 50.), ("Almost Full", 90.)],
};
pub(super) const BROKER_EVERY: Dial = Dial {
    key: "intervalSeconds",
    label: "Time Between Checks",
    min: 10.,
    max: 3600.,
    step: 10.,
    saved: Saved::AsShown,
    unit: "s",
    hint: "Try 60 – 300",
    presets: &[("30 Seconds", 30.), ("1 Minute", 60.), ("5 Minutes", 300.)],
};
pub(super) const SERVER_WAIT: Dial = Dial {
    key: "serverTimeout",
    label: "How Long to Wait for the Server",
    min: 50.,
    max: 2000.,
    step: 50.,
    saved: Saved::Whole,
    unit: " ms",
    hint: "Try 100 – 300",
    presets: &[("Default", 150.), ("Longer", 300.)],
};
pub(super) const NOSTRUM_EVERY: Dial = Dial {
    key: "interval",
    label: "Time Between Checks",
    min: 0.5,
    max: 5.,
    step: 0.5,
    saved: Saved::Thousandths,
    unit: "s",
    hint: "Try 1 – 3",
    presets: &[("Default", 1.), ("3 Seconds", 3.)],
};
pub(super) const EDGE_SIZE: Dial = Dial {
    key: "scale",
    label: "Size",
    min: 20.,
    max: 400.,
    step: 5.,
    saved: Saved::Percent,
    unit: "%",
    hint: "Try 50 – 150",
    presets: &[("Small", 50.), ("Default", 75.), ("Big", 100.)],
};
pub(super) const LANCES_DISTANCE: Dial = Dial {
    key: "distance",
    label: "Ice Lances Distance",
    min: 1.,
    max: 99_999.,
    step: 50.,
    saved: Saved::Whole,
    unit: "",
    hint: "Try 500 – 1500",
    presets: &[("Close", 500.), ("Default", 1000.), ("Far", 1500.)],
};
pub(super) const AACOIN_THRESHOLD: Dial = Dial {
    key: "threshold",
    label: "Use Coin When Below",
    min: 1.,
    max: 2400.,
    step: 100.,
    saved: Saved::Whole,
    unit: "",
    hint: "Try 400 – 1200",
    presets: &[("Low", 400.), ("Default", 500.), ("Medium", 1000.), ("High", 1600.)],
};
/// Every number and the mod it belongs to.
const DIALS: [(&str, &Dial); 11] = [
    ("aacoin", &AACOIN_THRESHOLD),
    ("warrior-edge-ui", &EDGE_SIZE),
    ("auto-ice-lances", &LANCES_DISTANCE),
    ("camera-control", &DISTANCE),
    ("camera-control", &FOV),
    ("camera-control", &POWER),
    ("camera-control", &SPEED),
    ("auto-pet", &PET_FEED),
    ("broker-watcher", &BROKER_EVERY),
    ("ngsp_100", &SERVER_WAIT),
    ("true-everful-nostrum", &NOSTRUM_EVERY),
];
fn dials(module: &str) -> impl Iterator<Item = &'static Dial> + '_ {
    DIALS.into_iter().filter(move |(id, _)| *id == module).map(|(_, dial)| dial)
}
pub(super) fn dial(module: &str, key: &str) -> Option<&'static Dial> {
    dials(module).find(|dial| dial.key == key)
}

#[derive(Clone, Copy)]
enum Change {
    Step(f64),
    Set(f64),
}

impl Dial {
    fn shown(&self, data: &Value) -> f64 {
        let value = data[self.key].as_f64().unwrap_or(0.);
        let value = match self.saved {
            Saved::Percent => value * 100.,
            Saved::Thousandths => value / 1000.,
            Saved::AsShown | Saved::Whole => value,
        };
        // Two decimals are plenty, and hide floating point leftovers.
        (value * 100.).round() / 100.
    }
    fn to_save(&self, shown: f64) -> Value {
        let value = match self.saved {
            Saved::Percent => shown / 100.,
            Saved::Thousandths => (shown * 1000.).round(),
            Saved::AsShown | Saved::Whole => shown,
        };
        if value.fract() == 0. {
            serde_json::json!(value as i64)
        } else {
            serde_json::json!(value)
        }
    }
    pub(super) fn parse(&self, raw: &str) -> Result<Value, String> {
        let help = || {
            format!(
                "Type a number from {} to {}.",
                self.min, self.max
            )
        };
        let text = raw.trim();
        let unit = self.unit.trim();
        let text = if unit.is_empty() { text } else { text.trim_end_matches(unit).trim_end() };
        let mut value: f64 = text.parse().map_err(|_| help())?;
        if matches!(self.saved, Saved::Whole) {
            value = value.round();
        }
        if (self.min..=self.max).contains(&value) {
            Ok(self.to_save(value))
        } else {
            Err(help())
        }
    }
}

/// The switches on the Camera Control page.
pub(super) fn saved_label(key: &str) -> Option<&'static str> {
    match key {
        "distanceEnabled" => Some(DISTANCE.label),
        "fovEnabled" => Some(FOV.label),
        "shakeEnabled" => Some("Screen Shake"),
        _ => None,
    }
}

impl SettingsWindow {
    #[cfg(feature = "ui-verify")]
    pub(crate) fn preview_camera_input(&mut self, text: &str, cx: &mut Context<Self>) {
        let dial = dials(&self.id).next().unwrap();
        self.editing = Some(dial.key.into());
        self.input.update(cx, |input, cx| {
            input.set_placeholder(dial.hint);
            input.set_text(text.into(), cx);
        });
        self.error = dial.parse(text).err().map(|message| (dial.key.into(), message));
    }

    pub(super) fn camera_commit(&mut self, dial: &Dial, raw: &str, cx: &mut Context<Self>) -> bool {
        // Leaving the box empty keeps the current number.
        if raw.trim().is_empty() {
            return true;
        }
        match dial.parse(raw) {
            Ok(value) => self.persist(dial.key, value, cx),
            Err(message) => self.refuse(dial.key, message, cx),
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
        self.persist(dial.key, dial.to_save(next), cx);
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
        div()
            .debug_selector(|| id.clone())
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
            .border_color(p.choice_edge(selected))
            .bg(p.choice(selected))
            .text_sm()
            .when(p.slate, |button| cards::chip(button, selected, p))
            .when(p.slate && part < 2, |button| button.px(px(0.)))
            .child(label)
            .when(!locked, |button| {
                button
                    .tab_index(0)
                    .cursor_pointer()
                    .hover(move |s| s.bg(p.hover(selected, 0x24)).border_color(p.pick(tint(p.accent, 0xa8), p.choice_edge(selected))))
                    .focus_visible(move |s| p.focus(s))
                    .on_click(cx.listener(move |view, event, _, cx| {
                        if !cards::is_key(event) {
                            view.camera_change(dial, change, cx);
                        }
                    }))
                    // Holding the key keeps stepping.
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

    fn camera_dial(&self, dial: &'static Dial, locked: bool, cx: &mut Context<Self>) -> gpui::Div {
        div()
            .flex()
            .items_center()
            .gap(px(6.))
            .child(self.camera_button(dial, 0, "−", Change::Step(-dial.step), locked, cx))
            .child(
                div()
                    .min_w(px(64.))
                    .flex_shrink_0()
                    .text_center()
                    .text_size(px(16.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(format!("{}{}", dial.shown(&self.data), dial.unit)),
            )
            .child(self.camera_button(dial, 1, "+", Change::Step(dial.step), locked, cx))
            .child(div().pl(px(6.)).text_sm().text_color(rgb(self.colors.muted)).child("or type"))
            .child(self.pot_box(dial.key.into(), String::new(), dial.hint, 120., locked, cx))
    }

    /// Numbers with their quick picks. Two or more also get their names.
    pub(super) fn camera_controls(
        &self,
        dials: &[&'static Dial],
        locked: bool,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let mut controls = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_x(px(22.))
            .gap_y(px(6.))
            .when(locked, |row| row.opacity(0.4));
        for &dial in dials {
            controls = controls.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .when(dials.len() > 1, |row| row.child(div().text_sm().child(dial.label)))
                    .child(self.camera_dial(dial, locked, cx)),
            );
            if !dial.presets.is_empty() {
                let mut presets = div().flex().items_center().gap(px(6.));
                for (index, &(label, value)) in dial.presets.iter().enumerate() {
                    let change = Change::Set(value);
                    presets = presets.child(self.camera_button(dial, index + 2, label, change, locked, cx));
                }
                controls = controls.child(presets);
            }
        }
        controls
    }

    fn camera_card(
        &self,
        switch: &'static str,
        title: &'static str,
        tips: [&'static str; 2],
        dials: &[&'static Dial],
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let on = self.data[switch] == true;
        let mut keys = std::iter::once(switch).chain(dials.iter().map(|dial| dial.key));
        self.pot_card(on)
            .child(self.switch_row(switch, title, tips[usize::from(!on)], on, cx))
            .child(self.camera_controls(dials, !on, cx))
            .children(keys.find_map(|key| self.pot_note(key, cx)))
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
        let typed = |key, raw| dial("camera-control", key).unwrap().parse(raw);
        assert_eq!(typed("fovValue", " 90 "), Ok(json!(90)));
        assert_eq!(typed("distanceValue", "1000"), Ok(json!(1000)));
        assert_eq!(typed("shakePower", "25%"), Ok(json!(0.25)));
        assert_eq!(typed("shakeSpeed", "100"), Ok(json!(1)));
        for (key, raw) in [
            ("fovValue", "29"),
            ("fovValue", "121"),
            ("fovValue", "wide"),
            ("fovValue", "NaN"),
            ("distanceValue", "1001"),
            ("shakePower", "-1"),
        ] {
            assert!(typed(key, raw).is_err(), "{key} {raw}");
        }
        let data = json!({"shakePower":0.07,"fovValue":71.5});
        assert_eq!(POWER.shown(&data), 7.);
        assert_eq!(FOV.shown(&data), 71.5);
        for (_, dial) in DIALS {
            for (_, value) in dial.presets {
                assert!((dial.min..=dial.max).contains(value));
            }
        }
        assert!(dial("camera-control", "fovValue").is_some());
        assert!(dial("other", "fovValue").is_none());
    }
}
