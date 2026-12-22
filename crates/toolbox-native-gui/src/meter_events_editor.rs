use crate::meter_theme as theme;
use crate::text_field::{TextEvent, TextField};
use gpui::{
    div, prelude::*, px, rgb, size, Bounds, Context, Entity, Window,
    WindowBackgroundAppearance, WindowBounds, WindowOptions,
};
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex},
};
use toolbox_native::{
    frontend::Controller,
    shinra::{
        events::{Notify, Rule, Rules, Sound, Target, Trigger},
        presentation, Preferences,
    },
};
pub struct Editor {
    controller: Arc<Mutex<Controller>>,
    class: u8,
    rules: Rules,
    preferences: Preferences,
    selected: usize,
    inputs: BTreeMap<String, Entity<TextField>>,
    status: Option<String>,
}
impl Editor {
    pub fn open(controller: Arc<Mutex<Controller>>, cx: &mut gpui::App) -> anyhow::Result<()> {
        let (rules, preferences) = {
            let c = controller.lock().unwrap();
            (c.meter_rules(0)?, c.meter_preferences()?)
        };
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                    None,
                    size(px(1000.), px(700.)),
                    cx,
                ))),
                titlebar: None,
                window_background: WindowBackgroundAppearance::Transparent,
                ..Default::default()
            },
            move |window, cx| {
                window.set_window_title("Shinra Meter — event editor");
                cx.new(|_| Self {
                    controller,
                    class: 0,
                    rules,
                    preferences,
                    selected: 0,
                    inputs: BTreeMap::new(),
                    status: None,
                })
            },
        )?;
        Ok(())
    }
    fn save(&mut self) {
        self.status = Some(
            match self
                .controller
                .lock()
                .unwrap()
                .set_meter_rules(self.class, &self.rules)
            {
                Ok(()) => "Saved".into(),
                Err(error) => format!("Save failed: {error:#}"),
            },
        );
    }
    fn update(&mut self, path: &str, text: &str, cx: &mut Context<Self>) {
        let Some(rule) = self.rules.rules.get(self.selected) else {
            return;
        };
        let mut value = serde_json::to_value(rule).unwrap();
        let Some(current) = value.pointer_mut(&format!("/{path}")) else {
            return;
        };
        *current = if current.is_number() || current.is_boolean() {
            match serde_json::from_str(text) {
                Ok(value) => value,
                Err(_) => return,
            }
        } else {
            serde_json::json!(text)
        };
        match serde_json::from_value::<Rule>(value) {
            Ok(rule) => {
                self.rules.rules[self.selected] = rule;
                self.status = None;
            }
            Err(error) => self.status = Some(error.to_string()),
        }
        cx.notify();
    }
    fn input(&mut self, path: String, text: String, cx: &mut Context<Self>) -> Entity<TextField> {
        if let Some(input) = self.inputs.get(&path) {
            return input.clone();
        }
        let input = cx.new(|cx| {
            let mut input = TextField::new("", cx);
            input.set_text(text, cx);
            input
        });
        let key = path.clone();
        cx.subscribe(&input, move |view, _, event, cx| {
            if let TextEvent::Changed(text) = event {
                view.update(&key, text, cx)
            }
        })
        .detach();
        self.inputs.insert(path, input.clone());
        input
    }
    fn fields(
        &mut self,
        value: &serde_json::Value,
        path: &str,
        depth: usize,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let mut body = div().flex().flex_col().gap(px(2.));
        match value {
            serde_json::Value::Object(values) => {
                for (key, value) in values {
                    let next = if path.is_empty() {
                        key.clone()
                    } else {
                        format!("{path}/{key}")
                    };
                    if key == "trigger" || key == "target" {
                        let current = value.as_str().unwrap_or_default().to_owned();
                        let options: &[(&str, &str)] = if key == "trigger" {
                            &[
                                ("Added", "Applied"),
                                ("Removed", "Removed"),
                                ("MissingDuringFight", "Missing in fight"),
                                ("Ending", "Ending soon"),
                                ("Cooldown", "Cooldown"),
                                ("Afk", "AFK"),
                            ]
                        } else {
                            &[
                                ("SelfPlayer", "Me"),
                                ("Party", "Party"),
                                ("PartySelfExcluded", "Party, not me"),
                                ("Boss", "Boss"),
                                ("MyBoss", "My boss"),
                            ]
                        };
                        let mut choice = theme::segments(1.);
                        for (variant, label) in options.iter().copied() {
                            let path = next.clone();
                            choice = choice.child(
                                theme::segment(
                                    gpui::SharedString::from(format!("{next}={variant}")),
                                    current == variant,
                                    1.,
                                )
                                .child(label)
                                .on_click(cx.listener(move |view, _, _, cx| {
                                    view.inputs.remove(&path);
                                    view.update(&path, variant, cx)
                                })),
                            );
                        }
                        body = body.child(
                            div()
                                .min_h(px(38.))
                                .flex()
                                .items_center()
                                .gap_3()
                                .child(field_label(if key == "trigger" { "When" } else { "Watch" }))
                                .child(choice),
                        );
                        continue;
                    }
                    if key == "out_of_combat"
                        && self.rules.rules.get(self.selected).is_some_and(|rule| rule.trigger.is_timed())
                    {
                        // Timed alerts only run in combat, so the switch would do nothing.
                        continue;
                    }
                    if key == "sound" {
                        if let Some(kind) = value.as_object().and_then(|kind| kind.keys().next()) {
                            body = body.child(section(&format!(
                                "Sound · {}",
                                match kind.as_str() {
                                    "Speech" => "Text to speech",
                                    other => other,
                                }
                            )));
                        }
                    } else if value.is_object()
                        && key != "ids"
                        && !matches!(key.as_str(), "Speech" | "Music" | "Beeps")
                    {
                        body = body.child(section(&pretty(key)));
                    }
                    if key == "ids" {
                        let text = value
                            .as_object()
                            .map(|values| {
                                values
                                    .iter()
                                    .map(|(id, stack)| format!("{id}:{stack}"))
                                    .collect::<Vec<_>>()
                                    .join(", ")
                            })
                            .unwrap_or_default();
                        let input = self.inputs.get("@ids").cloned().unwrap_or_else(|| {
                            let input = cx.new(|cx| {
                                let mut input = TextField::new("id:minimum stack, …", cx);
                                input.set_text(text, cx);
                                input
                            });
                            cx.subscribe(&input, |view, _, event, cx| {
                                if let TextEvent::Changed(text) = event {
                                    let mut ids = BTreeMap::new();
                                    for pair in
                                        text.split(',').filter(|part| !part.trim().is_empty())
                                    {
                                        let mut pair = pair.trim().split(':');
                                        let Some(id) =
                                            pair.next().and_then(|text| text.trim().parse().ok())
                                        else {
                                            return;
                                        };
                                        let stack =
                                            pair.next().unwrap_or("0").trim().parse().unwrap_or(0);
                                        ids.insert(id, stack);
                                    }
                                    if let Some(rule) = view.rules.rules.get_mut(view.selected) {
                                        rule.ids = ids;
                                        cx.notify();
                                    }
                                }
                            })
                            .detach();
                            self.inputs.insert("@ids".into(), input.clone());
                            input
                        });
                        body = body.child(
                            div()
                                .min_h(px(34.))
                                .flex()
                                .items_center()
                                .gap_3()
                                .child(field_label("Abnormality IDs / stacks"))
                                .child(theme::field_box(1.).flex_1().child(div().flex_1().min_w_0().overflow_hidden().child(input))),
                        );
                    } else if key == "types" {
                        let text = value
                            .as_array()
                            .map(|values| {
                                values
                                    .iter()
                                    .filter_map(|item| item.as_str())
                                    .collect::<Vec<_>>()
                                    .join(", ")
                            })
                            .unwrap_or_default();
                        let input = self.inputs.get("@types").cloned().unwrap_or_else(|| {
                            let input = cx.new(|cx| {
                                let mut input = TextField::new("CrystalBind, CCrystalBind, …", cx);
                                input.set_text(text, cx);
                                input
                            });
                            cx.subscribe(&input, |view, _, event, cx| {
                                if let TextEvent::Changed(text) = event {
                                    if let Some(rule) = view.rules.rules.get_mut(view.selected) {
                                        rule.types = text
                                            .split(',')
                                            .map(|part| part.trim())
                                            .filter(|part| !part.is_empty())
                                            .map(str::to_owned)
                                            .collect();
                                        cx.notify();
                                    }
                                }
                            })
                            .detach();
                            self.inputs.insert("@types".into(), input.clone());
                            input
                        });
                        body = body.child(
                            div()
                                .min_h(px(34.))
                                .flex()
                                .items_center()
                                .gap_3()
                                .child(field_label("Abnormality types"))
                                .child(theme::field_box(1.).flex_1().child(div().flex_1().min_w_0().overflow_hidden().child(input))),
                        );
                    } else if key == "ignore_classes" {
                        let text = value
                            .as_array()
                            .map(|values| {
                                values
                                    .iter()
                                    .filter_map(|item| item.as_str())
                                    .collect::<Vec<_>>()
                                    .join(", ")
                            })
                            .unwrap_or_default();
                        let input = self
                            .inputs
                            .get("@ignore_classes")
                            .cloned()
                            .unwrap_or_else(|| {
                                let input = cx.new(|cx| {
                                    let mut input = TextField::new("Priest, Mystic, …", cx);
                                    input.set_text(text, cx);
                                    input
                                });
                                cx.subscribe(&input, |view, _, event, cx| {
                                    if let TextEvent::Changed(text) = event {
                                        if let Some(rule) = view.rules.rules.get_mut(view.selected)
                                        {
                                            rule.ignore_classes = text
                                                .split(',')
                                                .map(|part| part.trim())
                                                .filter(|part| !part.is_empty())
                                                .map(str::to_owned)
                                                .collect();
                                            cx.notify();
                                        }
                                    }
                                })
                                .detach();
                                self.inputs.insert("@ignore_classes".into(), input.clone());
                                input
                            });
                        body = body.child(
                            div()
                                .min_h(px(34.))
                                .flex()
                                .items_center()
                                .gap_3()
                                .child(field_label("Ignore classes"))
                                .child(theme::field_box(1.).flex_1().child(div().flex_1().min_w_0().overflow_hidden().child(input))),
                        );
                    } else if key == "blacklist" {
                        let text = value
                            .as_array()
                            .map(|values| {
                                values
                                    .iter()
                                    .filter_map(|item| {
                                        let pair = item.as_array()?;
                                        Some(format!(
                                            "{}:{}",
                                            pair.first()?.as_u64()?,
                                            pair.get(1)?.as_i64()?
                                        ))
                                    })
                                    .collect::<Vec<_>>()
                                    .join(", ")
                            })
                            .unwrap_or_default();
                        let input = self.inputs.get("@blacklist").cloned().unwrap_or_else(|| {
                            let input = cx.new(|cx| {
                                let mut input = TextField::new("area:boss (-1 for all), …", cx);
                                input.set_text(text, cx);
                                input
                            });
                            cx.subscribe(&input, |view, _, event, cx| {
                                if let TextEvent::Changed(text) = event {
                                    let mut pairs = Vec::new();
                                    for item in
                                        text.split(',').filter(|part| !part.trim().is_empty())
                                    {
                                        let mut parts = item.trim().split(':');
                                        let Some(area) =
                                            parts.next().and_then(|s| s.trim().parse().ok())
                                        else {
                                            return;
                                        };
                                        let boss =
                                            parts.next().unwrap_or("-1").trim().parse().unwrap_or(-1);
                                        pairs.push((area, boss));
                                    }
                                    if let Some(rule) = view.rules.rules.get_mut(view.selected) {
                                        rule.blacklist = pairs;
                                        cx.notify();
                                    }
                                }
                            })
                            .detach();
                            self.inputs.insert("@blacklist".into(), input.clone());
                            input
                        });
                        body = body.child(
                            div()
                                .min_h(px(34.))
                                .flex()
                                .items_center()
                                .gap_3()
                                .child(field_label("Area:boss blacklist"))
                                .child(theme::field_box(1.).flex_1().child(div().flex_1().min_w_0().overflow_hidden().child(input))),
                        );
                    } else {
                        body = body.child(self.fields(value, &next, depth + 1, cx));
                    }
                }
            }
            serde_json::Value::Array(values) => {
                let notifications = path == "actions";
                if notifications || values.iter().any(|item| item.is_object()) {
                    body = body.child(section(if notifications { "Notifications" } else { "Items" }));
                    if values.is_empty() {
                        body = body.child(
                            div()
                                .text_size(px(12.5))
                                .text_color(rgb(theme::FAINT))
                                .child("No notification yet. Use Add notification below."),
                        );
                    }
                } else {
                    body = body.child(field_label(pretty(path)).mt_2());
                }
                for (index, value) in values.iter().enumerate() {
                    if notifications && values.len() > 1 {
                        body = body.child(
                            div()
                                .mt_2()
                                .text_size(px(12.5))
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .child(format!("Notification {}", index + 1)),
                        );
                    }
                    body =
                        body.child(self.fields(value, &format!("{path}/{index}"), depth + 1, cx));
                }
            }
            serde_json::Value::Bool(value) => {
                let path = path.to_owned();
                let next = (!value).to_string();
                body = body.child(
                    div()
                        .id(gpui::SharedString::from(path.clone()))
                        .min_h(px(34.))
                        .flex()
                        .items_center()
                        .gap_3()
                        .cursor_pointer()
                        .child(field_label(pretty(&path)))
                        .child(theme::switch(*value, 1.))
                        .on_click(cx.listener(move |view, _, _, cx| view.update(&path, &next, cx))),
                );
            }
            serde_json::Value::Null => {
                body = body.child(
                    div()
                        .min_h(px(34.))
                        .flex()
                        .items_center()
                        .gap_3()
                        .child(field_label(pretty(path)))
                        .child(
                            div()
                                .text_size(px(12.5))
                                .text_color(rgb(theme::FAINT))
                                .child(if path.ends_with("sound") {
                                    "None · pick one below"
                                } else {
                                    "None"
                                }),
                        ),
                )
            }
            _ => {
                let text = value
                    .as_str()
                    .map(str::to_owned)
                    .unwrap_or_else(|| value.to_string());
                let input = self.input(path.to_owned(), text, cx);
                body = body.child(
                    div()
                        .min_h(px(34.))
                        .flex()
                        .items_center()
                        .gap_3()
                        .child(field_label(pretty(path)))
                        .child(theme::field_box(1.).flex_1().child(div().flex_1().min_w_0().overflow_hidden().child(input))),
                );
            }
        }
        body
    }
}
fn trigger_label(trigger: &Trigger) -> &'static str {
    match trigger {
        Trigger::Added => "Applied",
        Trigger::Removed => "Removed",
        Trigger::MissingDuringFight => "Missing in fight",
        Trigger::Ending => "Ending soon",
        Trigger::Cooldown => "Cooldown",
        Trigger::Afk => "AFK",
    }
}
fn target_label(target: &Target) -> &'static str {
    match target {
        Target::SelfPlayer => "me",
        Target::Party => "party",
        Target::PartySelfExcluded => "party, not me",
        Target::Boss => "boss",
        Target::MyBoss => "my boss",
    }
}
impl Render for Editor {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let _ = crate::meter_window::apply_interactive(window, true);
        let mut classes = div().flex().flex_wrap().gap(px(4.));
        for class in 0..=13 {
            classes = classes.child(
                theme::segment(("event-class", class as usize), self.class == class, 1.)
                    .h(px(26.))
                    .px(px(9.))
                    .child(presentation::class_name(class))
                    .on_click(cx.listener(move |view, _, _, cx| {
                        view.save();
                        match view.controller.lock().unwrap().meter_rules(class) {
                            Ok(rules) => {
                                view.rules = rules;
                                view.class = class;
                                view.selected = 0;
                                view.inputs.clear();
                            }
                            Err(error) => view.status = Some(format!("{error:#}")),
                        }
                        cx.notify();
                    })),
            );
        }
        let mut list = div()
            .id("event-list")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .p(px(6.))
            .flex()
            .flex_col()
            .gap(px(2.));
        if self.rules.rules.is_empty() {
            list = list.child(
                div()
                    .p_3()
                    .text_size(px(12.5))
                    .text_color(rgb(theme::FAINT))
                    .child("No rules for this class yet."),
            );
        }
        for (index, rule) in self.rules.rules.iter().enumerate() {
            let selected = self.selected == index;
            let ids = rule
                .ids
                .keys()
                .map(|id| id.to_string())
                .collect::<Vec<_>>()
                .join(", ");
            list = list.child(
                div()
                    .id(("event-rule", index))
                    .px(px(10.))
                    .py(px(7.))
                    .rounded(px(8.))
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .cursor_pointer()
                    .when(selected, |row| row.bg(theme::alpha(theme::ACCENT, 0.16)))
                    .when(!selected, |row| {
                        row.hover(|style| style.bg(theme::alpha(0xffffff, 0.05)))
                    })
                    .child(
                        div()
                            .size(px(8.))
                            .flex_shrink_0()
                            .rounded_full()
                            .bg(if rule.active {
                                theme::alpha(theme::GOOD, 1.)
                            } else {
                                theme::alpha(0xffffff, 0.22)
                            }),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .truncate()
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(rgb(if rule.active {
                                        theme::INK
                                    } else {
                                        theme::MUTED
                                    }))
                                    .child(format!(
                                        "{} · {}",
                                        trigger_label(&rule.trigger),
                                        target_label(&rule.target)
                                    )),
                            )
                            .child(
                                div()
                                    .truncate()
                                    .text_size(px(12.))
                                    .text_color(rgb(theme::FAINT))
                                    .child(if ids.is_empty() {
                                        "No abnormality IDs".to_owned()
                                    } else {
                                        format!("IDs {ids}")
                                    }),
                            ),
                    )
                    .on_click(cx.listener(move |view, _, _, cx| {
                        view.selected = index;
                        view.inputs.clear();
                        cx.notify();
                    })),
            );
        }
        let mut editor = div()
            .id("event-fields")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .px(px(18.))
            .py(px(12.));
        if let Some(rule) = self.rules.rules.get(self.selected) {
            let value = serde_json::to_value(rule).unwrap();
            editor = editor.child(self.fields(&value, "", 0, cx));
        } else {
            editor = editor.child(
                div()
                    .text_color(rgb(theme::FAINT))
                    .child("Pick a rule on the left, or add one."),
            );
        }
        let sound = self
            .rules
            .rules
            .get(self.selected)
            .and_then(|rule| rule.actions.last())
            .and_then(|action| action.sound.as_ref())
            .map(|sound| match sound {
                Sound::Speech { .. } => "speech",
                Sound::Music { .. } => "music",
                Sound::Beeps(_) => "beeps",
            });
        let has_notification = self
            .rules
            .rules
            .get(self.selected)
            .is_some_and(|rule| !rule.actions.is_empty());
        let mut sounds = theme::segments(1.);
        for (name, label) in [("speech", "Text to speech"), ("music", "Music"), ("beeps", "Beeps")] {
            sounds = sounds.child(
                theme::segment(name, sound == Some(name), 1.)
                    .when(!has_notification, |segment| segment.opacity(0.45))
                    .child(label)
                    .on_click(cx.listener(move |view, _, _, cx| view.act(name, cx))),
            );
        }
        let actions = div()
            .h(px(56.))
            .flex_shrink_0()
            .px(px(18.))
            .flex()
            .items_center()
            .gap(px(8.))
            .border_t_1()
            .border_color(theme::alpha(0xffffff, 0.08))
            .child(
                theme::quiet_button("notify", 1.)
                    .child(theme::glyph("plus", 14., theme::MUTED))
                    .child("Add notification")
                    .on_click(cx.listener(|view, _, _, cx| view.act("notify", cx))),
            )
            .child(
                theme::quiet_button("remove-notify", 1.)
                    .when(!has_notification, |button| button.opacity(0.45))
                    .child("Remove notification")
                    .on_click(cx.listener(|view, _, _, cx| view.act("remove-notify", cx))),
            )
            .child(div().ml(px(8.)).text_size(px(12.5)).text_color(rgb(theme::FAINT)).child("Sound"))
            .child(sounds)
            .child(div().flex_1())
            .when_some(self.status.clone(), |bar, status| {
                bar.child(
                    div()
                        .max_w(px(220.))
                        .truncate()
                        .text_size(px(12.5))
                        .text_color(rgb(if status == "Saved" { theme::GOOD } else { theme::WARN }))
                        .child(status),
                )
            })
            .child(
                theme::primary_button("save", 1.)
                    .child("Save")
                    .on_click(cx.listener(|view, _, _, cx| view.act("save", cx))),
            );
        let a = &self.preferences.appearance;
        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(crate::meter::color(a.background, a.main_opacity))
            .text_color(rgb(theme::INK))
            .font_family("Segoe UI")
            .text_size(px(13.))
            .border_1()
            .border_color(theme::alpha(0xffffff, 0.1))
            .child(theme::title_bar("close-events", "Event rules", 1.))
            .child(
                div()
                    .flex_shrink_0()
                    .px(px(14.))
                    .py(px(10.))
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .border_b_1()
                    .border_color(theme::alpha(0xffffff, 0.08))
                    .child(theme::group_label("Class", 1.))
                    .child(classes),
            )
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .child(
                        div()
                            .w(px(270.))
                            .flex_shrink_0()
                            .flex()
                            .flex_col()
                            .border_r_1()
                            .border_color(theme::alpha(0xffffff, 0.08))
                            .child(
                                div()
                                    .h(px(44.))
                                    .flex_shrink_0()
                                    .pl(px(14.))
                                    .pr(px(8.))
                                    .flex()
                                    .items_center()
                                    .child(
                                        div()
                                            .flex_1()
                                            .font_weight(gpui::FontWeight::SEMIBOLD)
                                            .child(format!("Rules · {}", self.rules.rules.len())),
                                    )
                                    .child(
                                        theme::accent_button("add", 1.)
                                            .child(theme::glyph("plus", 13., theme::ACCENT))
                                            .child("Add")
                                            .on_click(cx.listener(|view, _, _, cx| view.act("add", cx))),
                                    ),
                            )
                            .child(list)
                            .child(
                                div()
                                    .h(px(56.))
                                    .flex_shrink_0()
                                    .px(px(14.))
                                    .flex()
                                    .items_center()
                                    .border_t_1()
                                    .border_color(theme::alpha(0xffffff, 0.08))
                                    .child(
                                        theme::quiet_button("remove", 1.)
                                            .text_color(rgb(theme::BAD))
                                            .child(theme::glyph("trash", 14., theme::BAD))
                                            .child("Remove rule")
                                            .on_click(cx.listener(|view, _, _, cx| view.act("remove", cx))),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .child(editor)
                            .child(actions),
                    ),
            )
    }
}
impl Editor {
    fn act(&mut self, name: &str, cx: &mut Context<Self>) {
        let view = self;
        match name {
            "save" => view.save(),
            "remove" => {
                if view.selected < view.rules.rules.len() {
                    view.rules.rules.remove(view.selected);
                }
                view.selected = 0;
            }
            "add" => {
                view.rules.rules.push(Rule {
                    active: true,
                    ingame: true,
                    priority: 5,
                    out_of_combat: false,
                    ignore_classes: vec![],
                    blacklist: vec![],
                    ids: BTreeMap::new(),
                    types: vec![],
                    target: Target::SelfPlayer,
                    trigger: Trigger::Added,
                    remaining: 0,
                    rewarn: 5,
                    skill: 0,
                    only_reset: true,
                    actions: vec![],
                });
                view.selected = view.rules.rules.len() - 1;
            }
            "notify" => {
                if let Some(rule) = view.rules.rules.get_mut(view.selected) {
                    rule.actions.push(Notify {
                        title: "{abnormality_name}".into(),
                        body: "{player_name}".into(),
                        duration: 3000,
                        sound: None,
                        icon: String::new(),
                        priority: 5,
                    });
                }
            }
            "remove-notify" => {
                if let Some(rule) = view.rules.rules.get_mut(view.selected) {
                    rule.actions.pop();
                }
            }
            _ => {
                if let Some(action) = view
                    .rules
                    .rules
                    .get_mut(view.selected)
                    .and_then(|rule| rule.actions.last_mut())
                {
                    action.sound = Some(match name {
                        "speech" => Sound::Speech {
                            text: "{abnormality_name}".into(),
                            gender: "Female".into(),
                            age: "Adult".into(),
                            culture: "en-US".into(),
                            position: 0,
                            volume: 30,
                            rate: 0,
                        },
                        "music" => Sound::Music {
                            file: String::new(),
                            volume: 100,
                            duration: 3000,
                        },
                        _ => Sound::Beeps(vec![(440, 150)]),
                    });
                }
            }
        }
        view.inputs.clear();
        cx.notify();
    }
}
/// A field name from the rule file, written for people ("out_of_combat" → "Out of combat").
fn pretty(path: &str) -> String {
    let parts: Vec<&str> = path.split('/').collect();
    let last = parts.last().copied().unwrap_or(path);
    let back = |n: usize| parts.len().checked_sub(n + 1).map(|i| parts[i]);
    if let Ok(index) = last.parse::<usize>() {
        if back(1) == Some("Beeps") {
            return format!("Beep {}", index + 1);
        }
        if back(2) == Some("Beeps") {
            return if index == 0 { "Pitch (Hz)".into() } else { "Length (ms)".into() };
        }
    }
    let words = match last {
        "ingame" => "Show in game".to_owned(),
        "rewarn" => "Warn again after (s)".to_owned(),
        "remaining" => "Seconds left to trigger".to_owned(),
        "only_reset" => "Only after a reset".to_owned(),
        "duration" => "Shown for (ms)".to_owned(),
        _ => last.replace('_', " "),
    };
    let mut chars = words.chars();
    chars
        .next()
        .map(|first| first.to_uppercase().collect::<String>() + chars.as_str())
        .unwrap_or_default()
}
fn field_label(text: impl Into<gpui::SharedString>) -> gpui::Div {
    div()
        .w(px(190.))
        .flex_shrink_0()
        .text_size(px(12.5))
        .text_color(rgb(theme::MUTED))
        .child(text.into())
}
fn section(text: &str) -> gpui::Div {
    div()
        .mt(px(14.))
        .mb(px(2.))
        .pb(px(6.))
        .border_b_1()
        .border_color(theme::alpha(0xffffff, 0.08))
        .text_size(px(12.))
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .text_color(rgb(theme::FAINT))
        .child(text.to_owned())
}
