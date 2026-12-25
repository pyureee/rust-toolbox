use super::*;
use serde_json::json;

const CONDITIONS: [&str; 2] = ["enableIfAbnormality", "disableIfAbnormality"];
pub(super) const INPUTS: [(&str, &str, &str); 6] = [
    ("key", "Triggered Key on Action", "e.g. F2"),
    ("skillSubId", "Skill Sub-ID", "(optional)"),
    ("duration", "Duration of Key Repeats (ms)", "500"),
    ("interval", "Interval of Key Repeats (ms)", "20"),
    ("delay", "Delay before Action Starts (ms)", "0"),
    ("abnormalityId", "Buff ID", "Enter ID"),
];

pub(super) struct Editor {
    pub skill: String,
    pub(super) list_item: usize,
    pub(super) original: Value,
    pub(super) initial: Value,
    pub(super) press: bool,
    pub(super) repeat: bool,
    pub(super) stop: bool,
    pub(super) condition: Option<usize>,
    pub(super) inputs: [Entity<TextField>; INPUTS.len()],
    pub(super) error: Option<String>,
    pub(super) confirm_remove: bool,
    pub(super) saved: bool,
}

fn input_text(value: &Value, name: &str) -> String {
    match value {
        Value::Null => match name {
            "duration" => "500".into(),
            "interval" => "20".into(),
            "delay" => "0".into(),
            _ => String::new(),
        },
        Value::Array(ids) => ids
            .iter()
            .map(|id| input_text(id, name))
            .collect::<Vec<_>>()
            .join(", "),
        Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

impl Editor {
    pub(super) fn new(
        skill: String,
        list_item: usize,
        original: Value,
        cx: &mut Context<SettingsWindow>,
    ) -> Self {
        let action = &original["action"];
        let condition = CONDITIONS.iter().position(|key| !action[*key].is_null());
        let inputs = INPUTS.map(|(name, _, placeholder)| {
            let name = if name == "abnormalityId" {
                condition.map(|i| CONDITIONS[i]).unwrap_or(name)
            } else {
                name
            };
            let text = input_text(&action[name], name);
            let input = cx.new(|cx| {
                let mut field = TextField::new(placeholder, cx);
                field.set_text(text, cx);
                field.focus = field.focus.clone().tab_index(0).tab_stop(true);
                field
            });
            cx.subscribe(&input, |view, _, event, cx| match event {
                TextEvent::Submit => view.save_action(false, cx),
                TextEvent::Cancel => view.cancel_action(cx),
                TextEvent::Changed(_) => {
                    if let Some(editor) = &mut view.action_editor {
                        editor.error = None;
                        editor.confirm_remove = false;
                        editor.saved = false;
                    }
                    cx.notify();
                }
            })
            .detach();
            input
        });
        let mut editor = Self {
            skill,
            list_item,
            press: original["trigger"] == "onPress",
            repeat: action["action"]
                .as_str()
                .is_some_and(|s| s.eq_ignore_ascii_case("keyRepeat")),
            stop: action["stopOnNextCast"] == true,
            condition,
            original,
            initial: Value::Null,
            inputs,
            error: None,
            confirm_remove: false,
            saved: false,
        };
        editor.initial = editor.payload(cx);
        editor
    }

    pub(super) fn payload(&self, cx: &App) -> Value {
        let mut data = json!({
            "original": self.original,
            "trigger": if self.press { "onPress" } else { "onCast" },
            "action": if self.repeat { "keyRepeat" } else { "keyTap" },
            "stopOnNextCast": self.stop,
            "condition": self.condition.map(|idx| CONDITIONS[idx]).unwrap_or(""),
        });
        for ((name, _, _), field) in INPUTS.iter().zip(&self.inputs) {
            data[*name] = json!(field.read(cx).text.trim());
        }
        if self.condition.is_none() {
            data["abnormalityId"] = json!("");
        }
        data
    }

    pub(super) fn is_saved(&self, cx: &App) -> bool {
        self.saved && self.payload(cx) == self.initial
    }
}

impl SettingsWindow {
    pub(crate) fn discard_action(&mut self, cx: &mut Context<Self>) {
        if self.action_editor.is_some() {
            self.cancel_action(cx);
        }
    }

    fn close_editor(&mut self) {
        let Some(editor) = self.action_editor.take() else { return };
        self.macros.menu = None;
        if self.colors.slate {
            self.restore_focus = Some(format!("macro.actions.{}", editor.skill));
        }
    }

    /// Changes one of the choices of the open action.
    pub(super) fn change_action(&mut self, change: impl FnOnce(&mut Editor), cx: &mut Context<Self>) {
        if let Some(editor) = &mut self.action_editor {
            change(editor);
            editor.confirm_remove = false;
            editor.error = None;
            editor.saved = false;
            cx.notify();
        }
    }

    pub(super) fn cancel_action(&mut self, cx: &mut Context<Self>) {
        if self.recording_action() {
            self.cancel_recording(cx);
        }
        self.close_editor();
        if self
            .error
            .as_ref()
            .is_some_and(|(key, _)| key.starts_with("macro.actions."))
        {
            self.error = None;
        }
        cx.notify();
    }

    pub(super) fn save_action(&mut self, remove: bool, cx: &mut Context<Self>) {
        if !self.finish_edit(cx) {
            return;
        }
        let Some(editor) = self.action_editor.as_mut() else {
            return;
        };
        if self.class_fields[format!("macro.active.{}", editor.skill)] == false {
            return;
        }
        if remove && !editor.confirm_remove {
            editor.confirm_remove = true;
            cx.notify();
            return;
        }
        let key = format!("macro.actions.{}", editor.skill);
        let mut value = editor.payload(cx);
        value["remove"] = json!(remove);
        if self.persist(&key, value, cx) {
            if remove {
                self.close_editor();
            } else if let Some(editor) = &mut self.action_editor {
                let dest = if editor.press { "onPress" } else { "onCast" };
                let same_slot = (editor.original["trigger"].as_str() == Some(dest))
                    .then(|| editor.original["index"].as_u64())
                    .flatten();
                if let Some(rows) = self.class_fields[&key].as_array() {
                    let saved_row = same_slot
                        .and_then(|idx| {
                            rows.iter()
                                .find(|r| r["trigger"] == dest && r["index"].as_u64() == Some(idx))
                        })
                        .or_else(|| rows.iter().rfind(|r| r["trigger"] == dest));
                    if let Some(row) = saved_row {
                        editor.original = row.clone();
                    }
                }
                editor.initial = editor.payload(cx);
                editor.error = None;
                editor.confirm_remove = false;
                editor.saved = true;
            }
        } else if let Some(editor) = &mut self.action_editor {
            editor.error = self.error.as_ref().map(|(_, msg)| msg.clone());
            editor.saved = false;
        }
        cx.notify();
    }

    pub(super) fn macro_button(
        &self,
        skill: &str,
        list_item: usize,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let p = self.colors;
        let id = skill.to_owned();
        let field = format!("macro.actions.{skill}");
        let open = self
            .action_editor
            .as_ref()
            .is_some_and(|editor| editor.skill == skill);
        let configured = self.class_fields[format!("macro.active.{skill}")] == true
            && self.class_fields[&field]
                .as_array()
                .is_some_and(|rows| !rows.is_empty());
        div()
            .id(SharedString::from(field.clone()))
            .flex()
            .items_center()
            .justify_center()
            .flex_shrink_0()
            .h(px(34.))
            .w(px(108.))
            .px_2()
            .rounded(px(8.))
            .border_1()
            .text_xs()
            .font_weight(FontWeight::MEDIUM)
            .border_color(if open || configured {
                tint(p.accent, 0x90)
            } else {
                p.edge()
            })
            .text_color(rgb(if open || configured { p.accent } else { p.ink }))
            .bg(tint(
                p.accent,
                if open {
                    0x35
                } else if configured {
                    0x19
                } else {
                    0x06
                },
            ))
            .hover(move |d| d.bg(tint(p.accent, 0x26)))
            .cursor_pointer()
            .child("Macro Settings")
            .on_click(cx.listener(move |view, _, _, cx| {
                if !view.finish_edit(cx) {
                    return;
                }
                if open {
                    view.cancel_action(cx);
                } else {
                    view.discard_action(cx);
                    let row = view.class_fields[&field][0].clone();
                    view.action_editor = Some(Editor::new(id.clone(), list_item, row, cx));
                    view.scroll.scroll_to_top_of_item(list_item);
                    cx.notify();
                }
            }))
    }

    fn choice(
        &self,
        group: &'static str,
        labels: [&'static str; 2],
        selection: Option<usize>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let p = self.colors;
        let mut buttons = div()
            .flex()
            .flex_1()
            .min_w_0()
            .gap(px(3.))
            .rounded(px(7.))
            .bg(tint(p.ink, 0x0c))
            .p(px(2.));
        for (idx, label) in labels.into_iter().enumerate() {
            let selected = selection == Some(idx);
            buttons = buttons.child(
                div()
                    .id(SharedString::from(format!("action-{group}-{idx}")))
                    .flex_1()
                    .flex()
                    .justify_center()
                    .items_center()
                    .h(px(22.))
                    .rounded(px(6.))
                    .text_xs()
                    .border_1()
                    .border_color(tint(p.accent, if selected { 0x92 } else { 0 }))
                    .bg(tint(p.accent, if selected { 0x29 } else { 0 }))
                    .text_color(rgb(if selected { p.accent } else { p.muted }))
                    .cursor_pointer()
                    .hover(move |d| d.bg(tint(p.accent, 0x20)))
                    .when(group == "condition", |b| {
                        b.gap_1().child(
                            div()
                                .size(px(9.))
                                .rounded_full()
                                .border_1()
                                .border_color(if selected {
                                    rgb(p.accent).into()
                                } else {
                                    p.edge()
                                })
                                .when(selected, |dot| dot.bg(rgb(p.accent))),
                        )
                    })
                    .child(label)
                    .on_click(cx.listener(move |view, _, _, cx| {
                        let change = |e: &mut Editor| match group {
                            "trigger" => e.press = idx == 0,
                            "kind" => e.repeat = idx == 0,
                            "condition" => {
                                e.condition = (e.condition != Some(idx)).then_some(idx)
                            }
                            _ => e.stop = idx == 0,
                        };
                        view.change_action(change, cx);
                    })),
            );
        }
        buttons
    }

    fn macro_input(&self, e: &Editor, idx: usize, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.colors;
        let disabled = (idx == 1 && e.press)
            || (!e.repeat && matches!(idx, 2 | 3))
            || (idx == 5 && e.condition.is_none());
        let off = self.class_fields[format!("macro.active.{}", e.skill)] == false;
        let mut field = div()
            .min_w_0()
            .when(idx != 5, |d| d.w_full())
            .when(idx == 5, |d| d.flex_1())
            .rounded(px(6.))
            .border_1()
            .border_color(p.edge())
            .bg(tint(p.ink, 0x09))
            .px_2()
            .py(px(1.))
            .text_sm();
        if disabled {
            field = field.child(div().h(px(22.)).child("—"));
        } else if off {
            let text = &e.inputs[idx].read(cx).text;
            field = field.child(div().truncate().h(px(22.)).child(if text.is_empty() {
                INPUTS[idx].2.to_owned()
            } else {
                text.clone()
            }));
        } else if idx == 0 {
            if self.recording_action() {
                field = field.child(self.recording_control(cx));
            } else {
                let input = e.inputs[0].clone();
                let key = &input.read(cx).text;
                let label = if key.is_empty() {
                    "Click to set key".to_owned()
                } else {
                    preview("macro.toggle", &json!(key))
                };
                field = field.child(div().id("macro-action-key")
                    .h(px(24.)).w_full().truncate().cursor_pointer()
                    .text_color(rgb(p.accent)).child(label)
                    .on_click(cx.listener(move |view, _, window, cx| {
                        if view.finish_edit(cx) {
                            if let Some(editor) = &mut view.action_editor {
                                editor.saved = false;
                            }
                            view.record_action(input.clone(), window, cx);
                        }
                    })));
            }
        } else {
            field = field.child(e.inputs[idx].clone());
        }
        div()
            .flex_1()
            .min_w_0()
            .flex()
            // Long labels wrap; keep the fields of one row aligned at the bottom.
            .when(idx != 5, |d| d.flex_col().justify_between().gap(px(1.)))
            .when(idx == 5, |d| d.items_center().gap_2())
            .when(disabled, |d| d.opacity(0.38))
            .child(self.field_label(INPUTS[idx].1))
            .child(field)
    }

    fn field_label(&self, text: &'static str) -> impl IntoElement {
        div()
            .flex_shrink_0()
            .text_xs()
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(rgb(self.colors.ink))
            .child(text)
    }

    fn labeled_choice(
        &self,
        label: &'static str,
        choice: impl IntoElement,
    ) -> impl IntoElement {
        div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(1.))
            .child(self.field_label(label))
            .child(div().flex().child(choice))
    }

    pub(super) fn action_panel(
        &self,
        editor: &Editor,
        index: usize,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let p = self.colors;
        let active = format!("macro.active.{}", editor.skill);
        let off = self.class_fields[&active] == false;
        let header = div()
            .flex()
            .items_center()
            .pt_1()
            .border_t_1()
            .border_color(p.line())
            .child(self.control(&active, &self.class_fields[&active], index, false, cx));
        let mut panel = div().relative().flex().flex_col().gap(px(4.));
        let actions = &self.class_fields[format!("macro.actions.{}", editor.skill)];
        if let Some(rows) = actions.as_array().filter(|rows| rows.len() > 1) {
            let mut tabs = div().flex().flex_wrap().gap_1();
            for (idx, action) in rows.iter().enumerate() {
                let selected = action == &editor.original;
                let row = action.clone();
                tabs = tabs.child(
                    div()
                        .id(SharedString::from(format!("rule-{idx}")))
                        .px_2()
                        .py_1()
                        .rounded(px(5.))
                        .cursor_pointer()
                        .text_xs()
                        .bg(tint(p.accent, if selected { 0x38 } else { 0x0e }))
                        .child(format!("Action {}", idx + 1))
                        .on_click(cx.listener(move |view, _, _, cx| {
                            if let Some(old) = &view.action_editor {
                                view.action_editor = Some(Editor::new(
                                    old.skill.clone(),
                                    old.list_item,
                                    row.clone(),
                                    cx,
                                ));
                                cx.notify();
                            }
                        })),
                );
            }
            panel = panel.child(tabs);
        }
        let mut footer = div().flex().items_center().gap_2().justify_end();
        if !editor.original.is_null() {
            footer = footer.child(
                div()
                    .id("action-remove")
                    .text_xs()
                    .cursor_pointer()
                    .text_color(rgb(p.error()))
                    .child(if editor.confirm_remove {
                        "Confirm Remove"
                    } else {
                        "Remove"
                    })
                    .on_click(cx.listener(|view, _, _, cx| view.save_action(true, cx))),
            );
        }
        footer = footer
            .child(div().flex_1())
            .when(editor.is_saved(cx), |d| {
                d.child(
                    div()
                        .text_xs()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(p.accent))
                        .child("Saved"),
                )
            })
            .child(
                div()
                    .id("action-cancel")
                    .text_xs()
                    .px_2()
                    .py_1()
                    .cursor_pointer()
                    .child("Cancel")
                    .on_click(cx.listener(|view, _, _, cx| view.cancel_action(cx))),
            )
            .child(
                div()
                    .id("action-save")
                    .text_xs()
                    .px_3()
                    .py_1()
                    .cursor_pointer()
                    .rounded(px(6.))
                    .border_1()
                    .border_color(tint(p.accent, 0x90))
                    .bg(tint(p.accent, 0x22))
                    .text_color(rgb(p.accent))
                    .hover(move |d| d.bg(tint(p.accent, 0x38)))
                    .child("Save Macro")
                    .on_click(cx.listener(|view, _, _, cx| view.save_action(false, cx))),
            );
        let panel = panel
            .child(
                div()
                    .flex()
                    .gap_2()
                    .child(self.labeled_choice(
                        "Run Macro:",
                        self.choice(
                            "trigger",
                            ["onPress", "onCast"],
                            Some(usize::from(!editor.press)),
                            cx,
                        ),
                    ))
                    .child(self.labeled_choice(
                        "Action",
                        self.choice(
                            "kind",
                            ["keyRepeat", "keyTap"],
                            Some(usize::from(!editor.repeat)),
                            cx,
                        ),
                    )),
            )
            .child(
                div()
                    .flex()
                    .gap_2()
                    .child(self.macro_input(editor, 0, cx))
                    .child(self.macro_input(editor, 1, cx)),
            )
            .child(
                div()
                    .flex()
                    .gap_2()
                    .child(self.macro_input(editor, 2, cx))
                    .child(self.macro_input(editor, 3, cx))
                    .child(self.macro_input(editor, 4, cx)),
            )
            .child(div().flex().child(self.choice(
                "condition",
                ["Enable if Buff Active", "Disable if Buff Active"],
                editor.condition,
                cx,
            )))
            .child(div().flex().child(self.macro_input(editor, 5, cx)))
            .child(
                // Only a repeating action can be stopped by the next cast.
                div()
                    .relative()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(self.field_label("Stop keyRepeat after casting a skill")),
                    )
                    .child(self.choice("stop", ["On", "Off"], Some(usize::from(!editor.stop)), cx))
                    .when(!editor.repeat, |d| {
                        d.opacity(0.38).child(div().absolute().inset_0().occlude())
                    }),
            )
            .when(off, |d| {
                d.opacity(0.38).child(div().absolute().inset_0().occlude())
            });
        div()
            .flex()
            .flex_col()
            .gap(px(4.))
            .child(header)
            .child(panel)
            .when_some(editor.error.clone(), |d, msg| {
                d.child(div().text_xs().text_color(rgb(p.error())).child(msg))
            })
            .when(!off && self.recording_action(), |d| d.child(self.recording_hint()))
            .when(!off && !self.recording_action(), |d| d.child(footer))
            .when(off && editor.payload(cx) != editor.initial, |d| {
                d.child(
                    div()
                        .id("disabled-action-cancel")
                        .text_xs()
                        .cursor_pointer()
                        .child("Discard unsaved edits")
                        .on_click(cx.listener(|view, _, _, cx| view.cancel_action(cx))),
                )
            })
    }
}

#[cfg(all(test, feature = "ui-verify"))]
#[test]
fn record_macro_keys_and_confirm_draft_before_saving() -> anyhow::Result<()> {
    use std::fs;
    let root = std::env::temp_dir().join(format!("toolbox-bindings-{}", std::process::id()));
    fs::create_dir(&root)?;
    let defaults = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../release/defaults");
    for file in ["profile.json", "camera-control.json", "module-catalog.json", "desktop-ui.json"] {
        fs::copy(defaults.join(file), root.join(file))?;
    }
    let dir = root.join("modules/macro-maker");
    fs::create_dir_all(dir.join("macros"))?;
    fs::write(dir.join("config.json"), r#"{"enabled":true,"repeaterEnabled":true,"toggleRepeaterKeyEnabled":true}"#)?;
    let file = dir.join("macros/Lancer.json");
    fs::write(&file, r#"{"enabled":true,"toggleRepeaterKey":"f1","skills":{}}"#)?;
    let read = || serde_json::from_slice::<Value>(&fs::read(&file).unwrap()).unwrap();
    let controller = Arc::new(Mutex::new(Controller::open(&root)?));
    let mut app = gpui::TestAppContext::single();
    let handle = app.update(|cx| cx.open_window(gpui::WindowOptions::default(), |_, cx| {
        SettingsWindow::embedded("macro-maker".into(), "Macro Maker".into(), controller, cx).unwrap()
    }))?;
    let keys = |app: &mut gpui::TestAppContext, sequence: &str| {
        app.update_window(handle.into(), |_, window, cx| { let _ = window.draw(cx); }).unwrap();
        app.simulate_keystrokes(handle.into(), sequence);
    };
    handle.update(&mut app, |view, window, cx| {
        view.preview_class(false);
        view.scroll.set_offset(gpui::point(px(0.), px(0.)));
        view.activate("macro.toggle", window, cx);
    })?;
    keys(&mut app, "ctrl-s escape");
    assert_eq!(read()["toggleRepeaterKey"], "f1");
    handle.update(&mut app, |view, window, cx| {
        assert!(view.recording.is_none());
        view.activate("macro.toggle", window, cx);
    })?;
    keys(&mut app, "f9 ctrl-f2");
    assert_eq!(read()["toggleRepeaterKey"], "f1");
    keys(&mut app, "enter");
    assert_eq!(read()["toggleRepeaterKey"], "ctrl+f2");
    handle.update(&mut app, |view, window, cx| view.activate("macro.repeat.1", window, cx))?;
    keys(&mut app, "shift-q enter");
    assert_eq!(read()["skills"]["1"]["key"], "shift+q");
    assert_eq!(read()["skills"]["1"]["repeater"], true);
    handle.update(&mut app, |view, window, cx| {
        let editor = Editor::new("1".into(), 0, Value::Null, cx);
        editor.inputs[4].update(cx, |field, cx| field.set_text("123".into(), cx));
        let input = editor.inputs[0].clone();
        view.action_editor = Some(editor);
        view.record_action(input, window, cx);
    })?;
    keys(&mut app, "f7 escape");
    handle.update(&mut app, |view, window, cx| {
        let editor = view.action_editor.as_ref().unwrap();
        assert_eq!(editor.payload(cx)["key"], "");
        assert_eq!(editor.payload(cx)["delay"], "123");
        view.record_action(editor.inputs[0].clone(), window, cx);
    })?;
    keys(&mut app, "alt-f3 enter");
    assert!(read()["skills"]["1"]["onCast"].is_null());
    handle.update(&mut app, |view, _, cx| {
        assert_eq!(view.action_editor.as_ref().unwrap().payload(cx)["key"], "alt+f3");
        view.save_action(false, cx);
        assert!(view.error.is_none(), "{:?}", view.error);
        // Save Macro keeps the editor open and updates its baseline for subsequent edits.
        let editor = view.action_editor.as_ref().expect("Editor stays open after Save Macro");
        assert!(editor.is_saved(cx));
        assert!(!editor.original.is_null());
        editor.inputs[4].update(cx, |field, cx| field.set_text("250".into(), cx));
        assert!(!view.action_editor.as_ref().unwrap().is_saved(cx));
        view.save_action(false, cx);
        assert!(view.error.is_none(), "{:?}", view.error);
        assert!(view.action_editor.as_ref().is_some_and(|e| e.is_saved(cx)));
        // Clicking outside (discard_action) still closes it.
        view.discard_action(cx);
        assert!(view.action_editor.is_none());
    })?;
    let actions = read()["skills"]["1"]["onCast"].as_array().unwrap().clone();
    assert_eq!(actions.len(), 1, "Second save must update in place, not duplicate");
    assert_eq!(actions[0]["key"], "alt+f3");
    assert_eq!(actions[0]["delay"], 250);
    drop(app);
    fs::remove_dir_all(root)?;
    Ok(())
}

#[cfg(all(test, feature = "ui-verify"))]
#[test]
fn macro_maker_auto_loads_logged_in_class_profile() -> anyhow::Result<()> {
    use std::fs;
    let root = std::env::temp_dir().join(format!("toolbox-macro-class-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    toolbox_native::profile::init_demo(&root)?;
    let defaults = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../release/defaults");
    for file in ["camera-control.json", "module-catalog.json", "desktop-ui.json"] {
        fs::copy(defaults.join(file), root.join(file))?;
    }
    let mut profile = toolbox_native::profile::Profile::load(&root)?;
    let mut macro_mod = toolbox_native::profile::Profile::load(&defaults)?
        .modules
        .into_iter()
        .find(|module| module.id == "macro-maker")
        .expect("macro-maker in defaults profile");
    macro_mod.enabled = false;
    macro_mod.dependencies.clear();
    profile.modules.push(macro_mod);
    toolbox_native::desktop::write_json(&root.join("profile.json"), &profile)?;
    let dir = root.join("modules/macro-maker");
    fs::create_dir_all(dir.join("macros"))?;
    fs::write(dir.join("config.json"), r#"{"enabled":true,"repeaterEnabled":true,"toggleRepeaterKeyEnabled":true}"#)?;
    fs::write(dir.join("macros/Priest.json"), r#"{"enabled":true,"toggleRepeaterKey":"f1","skills":{}}"#)?;
    fs::write(dir.join("macros/Lancer.json"), r#"{"enabled":true,"toggleRepeaterKey":"f2","skills":{}}"#)?;
    let controller = Arc::new(Mutex::new(Controller::open(&root)?));
    controller.lock().unwrap().start()?;
    let shared = controller.lock().unwrap().engine_shared().expect("Running engine shared state");
    // Job 6 = Priest.
    shared.set_logged_in_job(1, 6);

    let mut app = gpui::TestAppContext::single();
    let handle = app.update(|cx| cx.open_window(gpui::WindowOptions::default(), |_, cx| {
        SettingsWindow::embedded("macro-maker".into(), "Macro Maker".into(), controller.clone(), cx).unwrap()
    }))?;
    handle.update(&mut app, |view, _, cx| {
        assert_eq!(view.selected_class.as_deref(), Some("Priest"));
        assert_eq!(view.class_fields["macro.toggle"], "f1");
        // Manual pick while still on the same logged-in character is respected on refresh.
        view.selected_class = Some("Lancer".into());
        view.class_fields = view.controller.lock().unwrap().macro_fields("Lancer").unwrap();
        view.refresh(cx);
        assert_eq!(view.selected_class.as_deref(), Some("Lancer"));
    })?;
    // Switching character to Lancer (1) and back to Priest (6) auto-loads the new class.
    shared.set_logged_in_job(1, 1);
    handle.update(&mut app, |view, _, cx| {
        view.refresh(cx);
        assert_eq!(view.selected_class.as_deref(), Some("Lancer"));
    })?;
    shared.set_logged_in_job(1, 6);
    handle.update(&mut app, |view, _, cx| {
        view.refresh(cx);
        assert_eq!(view.selected_class.as_deref(), Some("Priest"));
        assert_eq!(view.class_fields["macro.toggle"], "f1");
    })?;
    let _ = controller.lock().unwrap().stop();
    drop(app);
    fs::remove_dir_all(root)?;
    Ok(())
}
