//! Macro Maker's page in the launcher, and the dialog with the actions of one skill.
use super::{
    actions::{Editor, INPUTS},
    key_capture::ACTION_KEY,
    *,
};
use crate::slate::{self, Kind};
use gpui::{anchored, canvas, deferred, point, AnyElement, BoxShadow, Div, MouseButton, Stateful};

/// The switches of the first section, with their names in the card.
const REPEATER: [(&str, &str); 4] = [
    ("repeaterEnabled", "Repeater"),
    ("repeaterOnlyInCombat", "Only in combat"),
    ("toggleRepeaterKeyEnabled", "Use repeater toggle key"),
    ("repeaterStartSuspended", "Start suspended"),
];
/// The names of `INPUTS` in the dialog.
const LABELS: [&str; INPUTS.len()] =
    ["Triggered key", "Skill sub-ID", "Duration (ms)", "Interval (ms)", "Delay (ms)", "Buff ID(s)"];
const CLASS_BOX: &str = "macro.class";

pub(super) struct Page {
    search: Entity<TextField>,
    /// Which choice of the dialog has its list open.
    pub(super) menu: Option<&'static str>,
    dialog: FocusHandle,
    /// The open list, and the box it belongs to.
    list: FocusHandle,
    list_of: &'static str,
}
impl Page {
    pub(super) fn new(cx: &mut Context<SettingsWindow>) -> Self {
        let search = cx.new(|cx| {
            let mut field = TextField::new("Find a skill", cx);
            field.focus = field.focus.clone().tab_index(0).tab_stop(true);
            field
        });
        cx.subscribe(&search, |view, search, event, cx| match event {
            TextEvent::Changed(_) => {
                view.scroll.set_offset(point(px(0.), px(0.)));
                cx.notify();
            }
            TextEvent::Cancel => search.update(cx, |field, cx| field.set_text(String::new(), cx)),
            TextEvent::Submit => {}
        })
        .detach();
        Self { search, menu: None, dialog: cx.focus_handle(), list: cx.focus_handle(), list_of: CLASS_BOX }
    }
}

/// Whether a skill with this name is shown while `typed` is in the search field.
fn finds(name: &str, typed: &str) -> bool {
    name.to_lowercase().contains(&typed.trim().to_lowercase())
}
/// Moves the keyboard to the next or previous button, but not out of `within`.
fn step(within: &FocusHandle, back: bool, window: &mut Window, cx: &mut App) {
    // The buttons outside are passed over; there are never this many.
    for _ in 0..1000 {
        if back {
            window.focus_prev(cx);
        } else {
            window.focus_next(cx);
        }
        if within.contains_focused(window, cx) && !within.is_focused(window) {
            return;
        }
    }
}
fn knob(id: &str, on: bool, locked: bool) -> Stateful<Div> {
    let selector = id.to_owned();
    div()
        .debug_selector(move || selector)
        .id(SharedString::from(format!("value-{id}")))
        .flex_shrink_0()
        .rounded_full()
        .child(slate::switch(SharedString::from(format!("{id}-knob")), on))
        .when(locked, |b| b.opacity(0.45))
        .when(!locked, |b| b.cursor_pointer().tab_index(0).focus_visible(slate::ring))
}
fn section(icon: &'static str, title: &'static str) -> Div {
    div()
        .flex()
        .flex_shrink_0()
        .items_center()
        .gap(px(12.))
        .text_size(px(19.))
        .line_height(px(26.))
        .font_weight(FontWeight::SEMIBOLD)
        .child(slate::icon(icon, slate::rust(), 18.))
        .child(title)
}
fn rule() -> Div {
    div().h(px(1.)).w_full().flex_shrink_0().bg(slate::hairline())
}
/// A box of the dialog with its name above it.
fn labeled(label: &'static str, off: bool, field: impl IntoElement) -> Div {
    div()
        .flex_1()
        .min_w_0()
        .flex()
        .flex_col()
        .gap(px(8.))
        .when(off, |d| d.opacity(0.45))
        .child(div().text_size(px(13.)).line_height(px(18.)).font_weight(FontWeight::SEMIBOLD).child(label))
        .child(field)
}

impl SettingsWindow {
    /// Puts the keyboard in the search field, unless something else on the page needs it.
    pub(crate) fn focus_skill_search(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let focus = self.macros.search.read(cx).focus.clone();
        if !self.class_fields["macro.names"].is_object()
            || self.action_editor.is_some()
            || self.recording.is_some()
            || self.editing.is_some()
            || focus.is_focused(window)
        {
            return false;
        }
        self.picker_open = false;
        focus.focus(window, cx);
        cx.notify();
        true
    }
    #[cfg(feature = "ui-verify")]
    pub(crate) fn preview_action(&mut self, cx: &mut Context<Self>) {
        let names = self.class_fields["macro.names"].as_object().unwrap();
        let skill = names.keys().next().unwrap().clone();
        let action = self.class_fields[format!("macro.actions.{skill}")][0].clone();
        self.action_editor = Some(Editor::new(skill, 0, action, cx));
    }

    pub(super) fn macro_page(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        for key in [CLASS_BOX, ACTION_KEY, "trigger", "kind", "condition"] {
            self.focus.entry(key.into()).or_insert_with(|| cx.focus_handle());
        }
        // What had the keyboard is gone now.
        if !self.picker_open && self.macros.menu.is_none() && self.macros.list.contains_focused(window, cx) {
            self.focus[self.macros.list_of].focus(window, cx);
        }
        if self.action_editor.is_some() && self.recording.is_none() && self.recording_focus.is_focused(window) {
            self.macros.dialog.focus(window, cx);
        }
        let size = window.viewport_size();
        let narrow = size.width < px(1030.);
        // Everything in the card stays in view in a low window.
        let low = if self.class_fields["macro.idle"] == true { px(80.) } else { px(0.) };
        let row = if size.height >= px(770.) + low {
            49.
        } else if size.height >= px(690.) {
            41.
        } else {
            35.
        };
        div()
            .id("native-settings")
            .size_full()
            .flex()
            .gap(px(if narrow { 20. } else { 30. }))
            .font_family("Segoe UI")
            .text_color(rgb(slate::ink()))
            .on_key_down(cx.listener(|view, event: &KeyDownEvent, _, cx| {
                if event.keystroke.key == "escape" && view.picker_open {
                    view.close_menus(cx);
                    cx.stop_propagation();
                }
            }))
            .child(self.repeater_card(if narrow { 270. } else { 335. }, row, cx))
            .child(self.skill_list(narrow, window, cx))
            .children(self.action_editor.as_ref().map(|editor| self.action_dialog(editor, window, cx)))
            .into_any_element()
    }

    /// The switches for all classes, the class, and what belongs to it.
    fn repeater_card(&self, width: f32, row: f32, cx: &mut Context<Self>) -> AnyElement {
        let space = if row > 45. { 22. } else { 16. };
        let gap = if row > 45. { 10. } else { 4. };
        let line = |key: &str, label: &'static str, locked: bool, control: AnyElement, cx: &mut Context<Self>| {
            div()
                .flex_shrink_0()
                .child(
                    div()
                        .min_h(px(row))
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(10.))
                        .text_size(px(14.))
                        .line_height(px(19.))
                        .font_weight(FontWeight::MEDIUM)
                        .child(div().min_w_0().when(locked, |d| d.opacity(0.6)).child(label))
                        .child(control),
                )
                .children(self.macro_note(&[key], cx))
        };
        let mut card = div()
            .id("macro-card")
            .debug_selector(|| "macro-card".into())
            .w(px(width))
            .h_full()
            .flex_shrink_0()
            .flex()
            .flex_col()
            .gap(px(gap))
            .px(px(if width > 300. { 22. } else { 18. }))
            .py(px(space))
            .rounded(px(18.))
            .border_1()
            .border_color(rgb(slate::panel_edge()))
            .bg(rgb(slate::panel()))
            .overflow_y_scroll()
            .on_scroll(cx.listener(|view, _, _, cx| {
                if view.picker_open {
                    view.close_menus(cx);
                }
            }));
        let switches = |keys: &[(&'static str, &'static str)], cx: &mut Context<Self>| {
            let mut rows = div().flex().flex_col().flex_shrink_0();
            for &(key, label) in keys {
                // Older settings may not have all of them.
                if let Some(on) = self.data[key].as_bool() {
                    let locked = !matches!(key, "enabled" | "repeaterEnabled") && mode_locked(&self.data, key);
                    let control = self.macro_switch(key, on, locked, cx);
                    rows = rows.child(line(key, label, locked, control, cx));
                }
            }
            rows
        };
        card = card
            .child(switches(&[("enabled", "Enabled")], cx))
            .child(rule())
            .child(section("repeat", "Repeater").mt(px(gap)))
            .child(switches(&REPEATER, cx))
            .child(rule())
            .child(section("sliders", "Repeater Config").mt(px(gap)));
        if self.classes.is_empty() {
            card = card.child(div().text_size(px(14.)).child("No class macros installed."));
        } else {
            card = card.child(self.class_box(width - if width > 300. { 46. } else { 38. }, row, cx));
        }
        if self.class_fields["macro.names"].is_object() {
            let on = self.class_fields["macro.enabled"] == true;
            let locked = self.data["toggleRepeaterKeyEnabled"] == false;
            let idle = self.class_fields["macro.idle"] == true;
            let control = self.macro_switch("macro.enabled", on, false, cx);
            card = card.child(
                div()
                    .flex()
                    .flex_col()
                    .flex_shrink_0()
                    .child(line("macro.enabled", "Enable class macros", false, control, cx))
                    .when(idle, |rows| {
                        rows.child(slate::notice("alert", "This class has saved macros, but they won't run until Enable class macros is on. Held-key repeat works without it.").px(px(12.)))
                    })
                    .child(line("macro.toggle", "Repeater toggle key", locked, self.keycap("macro.toggle", !locked, cx), cx)),
            );
        }
        // Settings that this page doesn't know.
        let known = |key: &str| matches!(key, "enabled" | "ahkPath") || REPEATER.iter().any(|(name, _)| *name == key);
        for (key, value) in self.data.as_object().into_iter().flatten().filter(|(key, _)| !known(key)) {
            card = card.child(div().flex_shrink_0().child(self.row(key, value, 0, false, None, cx)));
        }
        card.into_any_element()
    }

    fn skill_list(&self, narrow: bool, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let column = div().flex_1().min_w_0().h_full().flex().flex_col();
        let head = div()
            .flex()
            .flex_shrink_0()
            .items_center()
            .justify_between()
            .gap(px(12.))
            .min_h(px(37.))
            .mb(px(14.))
            .child(div().whitespace_nowrap().text_size(px(20.)).font_weight(FontWeight::SEMIBOLD).child("Skill bindings"));
        let Some(names) = self.class_fields["macro.names"].as_object() else {
            let text = if self.classes.is_empty() { "No class macros installed." } else { "Select your class to see its skills." };
            return column.child(head).child(rule()).child(slate::nothing(text, None)).into_any_element();
        };
        let typed = self.macros.search.read(cx).text.clone();
        let shown: Vec<_> = names
            .iter()
            .map(|(id, name)| (id.as_str(), name.as_str().unwrap_or(id)))
            .filter(|(_, name)| finds(name, &typed))
            .collect();
        // The switches stay in one column beside keys of any length, if there is room.
        let longest = names.keys().map(|id| self.key_name(&format!("macro.key.{id}")).chars().count()).max();
        let key_width = if narrow { 56. } else { (longest.unwrap_or(0) as f32 * 8.3 + 24.).max(56.) };
        let mut list = div()
            .id("mod-settings-scroll")
            .track_scroll(&self.scroll)
            .flex_1()
            .min_w_0()
            .min_h_0()
            .overflow_y_scroll()
            .flex()
            .flex_col();
        if shown.is_empty() {
            let clear = slate::button("clear-skill-search", Kind::Outline, true).child("Clear search").on_click(
                cx.listener(|view, _, _, cx| view.macros.search.update(cx, |field, cx| field.set_text(String::new(), cx))),
            );
            list = list.child(slate::nothing("No skill has this name.", Some(clear.into_any_element())));
        }
        for (id, name) in shown {
            list = list.child(self.skill_row(id, name, key_width, narrow, cx));
        }
        column
            .child(head.child(slate::search(&self.macros.search, true, window, cx).w(px(218.)).h(px(37.))))
            .child(rule())
            .child(self.scrollable_macros(list, cx))
            .child(
                div()
                    .flex()
                    .flex_shrink_0()
                    .items_center()
                    .gap(px(10.))
                    .pt(px(12.))
                    .text_size(px(13.))
                    .line_height(px(18.))
                    .text_color(rgb(slate::muted()))
                    .child(slate::icon("keyboard", slate::muted(), 18.))
                    .child(div().min_w_0().child(self.about())),
            )
            .into_any_element()
    }

    fn skill_row(&self, id: &str, name: &str, key_width: f32, narrow: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let repeat = format!("macro.repeat.{id}");
        let key = format!("macro.key.{id}");
        let active = format!("macro.active.{id}");
        // A skill without a key turns on once its key is picked.
        let on = self.class_fields[&repeat] == true || self.recording_field() == Some(key.as_str());
        let selector = format!("skill-{id}");
        div()
            .debug_selector(move || selector)
            .flex_shrink_0()
            .min_h(px(56.))
            .py(px(5.))
            .flex()
            .flex_col()
            .justify_center()
            .border_b_1()
            .border_color(slate::hairline())
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(if narrow { 12. } else { 22. }))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(px(15.))
                            .line_height(px(20.))
                            .font_weight(FontWeight::MEDIUM)
                            .child(name.to_owned()),
                    )
                    .child(self.action_button(id, cx))
                    .child(self.macro_switch(&repeat, on, false, cx))
                    .child(div().min_w(px(key_width)).flex_shrink_0().flex().justify_end().child(self.keycap(&key, on, cx))),
            )
            .children(self.macro_note(&[&repeat, &key, &active], cx))
    }

    /// Opens the dialog of a skill.
    fn action_button(&self, skill: &str, cx: &mut Context<Self>) -> impl IntoElement {
        let id = skill.to_owned();
        let field = format!("macro.actions.{skill}");
        let configured = self.class_fields[format!("macro.active.{skill}")] == true
            && self.class_fields[&field].as_array().is_some_and(|rows| !rows.is_empty());
        let selector = field.clone();
        div()
            .debug_selector(move || selector)
            .id(SharedString::from(field.clone()))
            .size(px(34.))
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_center()
            .rounded_full()
            .cursor_pointer()
            .track_focus(&self.focus[&field].clone().tab_index(0).tab_stop(true))
            .focus_visible(slate::ring)
            .hover(|s| s.bg(slate::wash()))
            .tooltip(crate::meter_tooltip::text("Macro Settings"))
            .child(slate::icon("sliders", if configured { slate::rust() } else { slate::muted() }, 18.))
            .on_click(cx.listener(move |view, _, window, cx| {
                if view.finish_edit(cx) {
                    view.discard_action(cx);
                    let row = view.class_fields[&field][0].clone();
                    view.action_editor = Some(Editor::new(id.clone(), 0, row, cx));
                    view.restore_focus = None;
                    view.macros.dialog.focus(window, cx);
                    cx.notify();
                }
            }))
    }

    fn macro_switch(&self, key: &str, on: bool, locked: bool, cx: &mut Context<Self>) -> AnyElement {
        let press = key.to_owned();
        knob(key, on, locked)
            .when(!locked, |b| {
                b.track_focus(&self.focus[key].clone().tab_index(0).tab_stop(true))
                    .on_click(cx.listener(move |view, _, window, cx| view.activate(&press, window, cx)))
            })
            .into_any_element()
    }

    fn key_name(&self, key: &str) -> String {
        match &self.class_fields[key] {
            Value::String(name) if !name.is_empty() => preview(key, &self.class_fields[key]),
            _ => "—".into(),
        }
    }
    /// A key that can be pressed to pick another. One that isn't used is dim, and can't be pressed.
    fn keycap(&self, key: &str, on: bool, cx: &mut Context<Self>) -> AnyElement {
        if self.recording_field() == Some(key) {
            return self.recording_control(cx).into_any_element();
        }
        let press = key.to_owned();
        let selector = press.clone();
        div()
            .debug_selector(move || selector)
            .id(SharedString::from(format!("value-{key}")))
            .h(px(31.))
            .min_w(px(56.))
            .px(px(11.))
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(8.))
            .border_1()
            .border_b_2()
            .border_color(rgb(slate::key_edge()))
            .bg(rgb(slate::key()))
            .font_family(slate::MONO)
            .text_size(px(15.))
            .font_weight(FontWeight::SEMIBOLD)
            .whitespace_nowrap()
            .child(self.key_name(key))
            .when(!on, |b| b.opacity(0.52))
            .when(on, |b| {
                b.track_focus(&self.focus[key].clone().tab_index(0).tab_stop(true))
                    .cursor_pointer()
                    .focus_visible(slate::ring)
                    .hover(|s| s.border_color(rgb(slate::muted())))
                    .on_click(cx.listener(move |view, _, window, cx| view.activate(&press, window, cx)))
            })
            .into_any_element()
    }

    /// Why one of these was not saved, or how to finish picking its key.
    fn macro_note(&self, keys: &[&str], cx: &mut Context<Self>) -> Option<AnyElement> {
        if let Some((_, message)) = self.error.as_ref().filter(|(key, _)| keys.contains(&key.as_str())) {
            return Some(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .pb(px(4.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(px(13.))
                            .line_height(px(18.))
                            .text_color(rgb(slate::bad()))
                            .child(format!("Not saved: {message}")),
                    )
                    .child(
                        slate::button(SharedString::from(format!("discard-{}", keys[0])), Kind::Outline, true)
                            .h(px(30.))
                            .px(px(12.))
                            .text_size(px(13.))
                            .child("Discard edit")
                            .on_click(cx.listener(|view, _, _, cx| view.discard(cx))),
                    )
                    .into_any_element(),
            );
        }
        self.recording_field()
            .is_some_and(|key| keys.contains(&key))
            .then(|| div().flex().justify_end().py(px(3.)).child(self.recording_hint()).into_any_element())
    }

    fn close_menus(&mut self, cx: &mut Context<Self>) {
        self.picker_open = false;
        self.macros.menu = None;
        cx.notify();
    }
    /// Gives the keyboard to the list that was just opened.
    fn enter_menu(&mut self, of: &'static str, window: &mut Window, cx: &mut Context<Self>) {
        self.macros.list_of = of;
        self.macros.list.focus(window, cx);
        cx.notify();
    }
    /// A box that opens a list below it.
    fn menu_box(&self, name: &'static str, open: bool, locked: bool, height: f32, cx: &mut Context<Self>) -> Stateful<Div> {
        let entity = cx.entity();
        slate::input()
            .debug_selector(move || name.into())
            .id(name)
            .relative()
            .w_full()
            .h(px(height))
            .gap(px(8.))
            .when(open, |b| {
                b.border_color(rgb(slate::rust())).child(
                    canvas(
                        move |bounds, _, cx| entity.update(cx, |view, _| view.picker_bounds = bounds),
                        |_, _, _, _| {},
                    )
                    .absolute()
                    .inset_0(),
                )
            })
            .when(!locked, |b| {
                b.track_focus(&self.focus[name].clone().tab_index(0).tab_stop(true))
                    .cursor_pointer()
                    .focus_visible(slate::ring)
            })
    }
    fn menu_list(
        &self,
        id: &'static str,
        (top, width): (f32, f32),
        items: Vec<(String, String, bool)>,
        pick: impl Fn(&mut Self, usize, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let pick = std::rc::Rc::new(pick);
        let mut list = div()
            .id(id)
            .debug_selector(move || id.into())
            .occlude()
            .track_focus(&self.macros.list)
            .w(px(width))
            .max_h(px(420.))
            .overflow_y_scroll()
            .p(px(5.))
            .flex()
            .flex_col()
            .rounded(px(12.))
            .border_1()
            .border_color(rgb(slate::input_edge()))
            .bg(rgb(slate::input_bg()))
            .shadow_lg()
            .text_size(px(14.))
            .text_color(rgb(slate::ink()))
            .on_mouse_down_out(cx.listener(|view, event: &gpui::MouseDownEvent, _, cx| {
                // The box itself closes the list when it is let go.
                if !view.picker_bounds.contains(&event.position) {
                    view.close_menus(cx);
                }
            }))
            .on_key_down(cx.listener(|view, event: &KeyDownEvent, window, cx| {
                let key = event.keystroke.key.as_str();
                match key {
                    "escape" => view.close_menus(cx),
                    "tab" | "up" | "down" => {
                        let back = key == "up" || event.keystroke.modifiers.shift;
                        step(&view.macros.list, back, window, cx);
                    }
                    _ => return,
                }
                cx.stop_propagation();
            }));
        for (index, (id, label, picked)) in items.into_iter().enumerate() {
            let pick = pick.clone();
            let selector = id.clone();
            list = list.child(
                div()
                    .debug_selector(move || selector)
                    .id(SharedString::from(id))
                    .h(px(31.))
                    .px(px(10.))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_between()
                    .rounded(px(8.))
                    .cursor_pointer()
                    .tab_index(0)
                    .focus_visible(|s| s.bg(slate::alpha(slate::ink(), 0.1)))
                    .hover(|s| s.bg(slate::wash()))
                    .child(label)
                    .when(picked, |item| {
                        item.font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(slate::rust()))
                            .child(slate::icon("check", slate::rust(), 15.))
                    })
                    .on_click(cx.listener(move |view, _, _, cx| pick(view, index, cx))),
            );
        }
        if let Some((_, message)) = self.error.as_ref().filter(|(key, _)| key == "class") {
            list = list.child(div().p(px(8.)).text_size(px(13.)).text_color(rgb(slate::bad())).child(message.clone()));
        }
        let popup = anchored().snap_to_window_with_margin(px(8.)).child(list);
        div().absolute().top(px(top)).left_0().child(deferred(popup).with_priority(2))
    }

    fn class_box(&self, width: f32, row: f32, cx: &mut Context<Self>) -> impl IntoElement {
        let open = self.picker_open;
        let height = row.max(41.);
        let button = self
            .menu_box(CLASS_BOX, open, false, height, cx)
            .px(px(13.))
            .gap(px(13.))
            .child(slate::caption("CLASS"))
            .child(div().w(px(1.)).h(px(23.)).bg(rgb(slate::input_edge())))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(px(16.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(slate::ink()))
                    .child(self.selected_class.clone().unwrap_or_else(|| "Select class".into())),
            )
            .child(slate::icon(if open { "chevron-up" } else { "chevron-down" }, slate::ink(), 16.))
            .on_click(cx.listener(|view, _, window, cx| {
                view.toggle_class_picker(cx);
                if view.picker_open {
                    view.enter_menu(CLASS_BOX, window, cx);
                }
            }));
        div().relative().flex_shrink_0().child(button).when(open, |d| {
            let items = self
                .classes
                .iter()
                .map(|class| (format!("choose-{class}"), class.clone(), self.selected_class.as_ref() == Some(class)))
                .collect();
            let pick = |view: &mut Self, index: usize, cx: &mut Context<Self>| {
                let class = view.classes[index].clone();
                if view.choose_class(&class, cx) {
                    view.scroll.set_offset(point(px(0.), px(0.)));
                }
            };
            d.child(self.menu_list("macro-class-menu", (height + 4., width), items, pick, cx))
        })
    }

    /// A choice of the dialog.
    fn action_choice(
        &self,
        label: &'static str,
        group: &'static str,
        options: &'static [&'static str],
        selected: usize,
        change: fn(&mut Editor, usize),
        locked: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let open = !locked && self.macros.menu == Some(group);
        let button = self
            .menu_box(group, open, locked, 37., cx)
            .child(div().flex_1().min_w_0().truncate().child(options[selected]))
            .child(slate::icon(if open { "chevron-up" } else { "chevron-down" }, slate::ink(), 15.))
            .when(!locked, |b| {
                b.on_click(cx.listener(move |view, _, window, cx| {
                    if view.macros.menu == Some(group) {
                        view.close_menus(cx);
                    } else {
                        view.macros.menu = Some(group);
                        view.enter_menu(group, window, cx);
                    }
                }))
            });
        let field = div().relative().child(button).when(open, |d| {
            let items = options
                .iter()
                .enumerate()
                .map(|(index, label)| (format!("action-{group}-{index}"), (*label).to_owned(), index == selected))
                .collect();
            let pick = move |view: &mut Self, index: usize, cx: &mut Context<Self>| {
                view.close_menus(cx);
                view.change_action(|editor| change(editor, index), cx);
            };
            d.child(self.menu_list("macro-action-menu", (41., 178.), items, pick, cx))
        });
        labeled(label, false, field)
    }

    fn action_input(&self, e: &Editor, index: usize, locked: bool, window: &Window, cx: &mut Context<Self>) -> Div {
        let off = (index == 1 && e.press)
            || (!e.repeat && matches!(index, 2 | 3))
            || (index == 5 && e.condition.is_none());
        let input = &e.inputs[index];
        let text = &input.read(cx).text;
        let focus = input.read(cx).focus.clone();
        let field = if off {
            slate::input().child("—").into_any_element()
        } else if index == 0 {
            if !locked && self.recording_action() {
                div().h(px(37.)).flex().flex_col().justify_center().child(self.recording_control(cx)).into_any_element()
            } else {
                let empty = text.is_empty();
                let label = if empty { "Click to set key".to_owned() } else { preview("macro.toggle", &Value::String(text.clone())) };
                let input = input.clone();
                slate::input()
                    .debug_selector(|| "macro-action-key".into())
                    .id("macro-action-key")
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .when(empty, |d| d.text_color(rgb(slate::muted())))
                            .when(!empty, |d| d.font_family(slate::MONO).font_weight(FontWeight::SEMIBOLD))
                            .child(label),
                    )
                    .when(!locked, |b| {
                        b.track_focus(&self.focus[ACTION_KEY].clone().tab_index(0).tab_stop(true))
                            .cursor_pointer()
                            .focus_visible(slate::ring)
                            .hover(|s| s.border_color(rgb(slate::muted())))
                            .on_click(cx.listener(move |view, _, window, cx| {
                                if view.finish_edit(cx) {
                                    if let Some(editor) = &mut view.action_editor {
                                        editor.saved = false;
                                    }
                                    view.record_action(input.clone(), window, cx);
                                }
                            }))
                    })
                    .into_any_element()
            }
        } else if locked {
            let text = if text.is_empty() { INPUTS[index].2.to_owned() } else { text.clone() };
            slate::input().child(div().min_w_0().truncate().child(text)).into_any_element()
        } else {
            slate::input()
                .debug_selector(move || INPUTS[index].0.into())
                .cursor_text()
                .when(focus.is_focused(window), |b| b.border_color(rgb(slate::rust())))
                .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                    focus.focus(window, cx);
                    window.prevent_default();
                })
                .child(input.clone())
                .into_any_element()
        };
        labeled(LABELS[index], off, field)
    }

    /// The actions of one skill, over the whole window.
    fn action_dialog(&self, editor: &Editor, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let size = window.viewport_size();
        let active = format!("macro.active.{}", editor.skill);
        let locked = self.class_fields[&active] == false;
        let recording = self.recording_action();
        let changed = editor.payload(cx) != editor.initial;
        let class = self.selected_class.as_deref().unwrap_or_default();
        let skill = self.class_fields["macro.names"][&editor.skill].as_str().unwrap_or(&editor.skill);

        let head = div()
            .flex()
            .flex_shrink_0()
            .items_start()
            .gap(px(12.))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(div().text_size(px(24.)).line_height(px(32.)).font_weight(FontWeight::BOLD).child("Macro Settings"))
                    .child(
                        div()
                            .truncate()
                            .text_size(px(14.))
                            .line_height(px(22.))
                            .text_color(rgb(slate::muted()))
                            .child(format!("{class} · {skill}")),
                    ),
            )
            .child(
                div()
                    .h(px(34.))
                    .flex()
                    .flex_shrink_0()
                    .items_center()
                    .gap(px(10.))
                    .text_size(px(14.))
                    .font_weight(FontWeight::MEDIUM)
                    .child("Macro")
                    .child(self.macro_switch(&active, !locked, false, cx)),
            )
            .child(
                slate::icon_button("action-close", "close", 18., slate::wash())
                    .tooltip(crate::meter_tooltip::text("Close"))
                    .on_click(cx.listener(|view, _, _, cx| view.cancel_action(cx))),
            );

        let line = || div().flex().flex_shrink_0().gap(px(16.));
        let mut form = div().flex().flex_col().flex_shrink_0().gap(px(20.)).when(locked, |d| d.opacity(0.45));
        let actions = self.class_fields[format!("macro.actions.{}", editor.skill)].as_array();
        if let Some(rows) = actions.filter(|rows| rows.len() > 1) {
            let mut tabs = div().flex().flex_wrap().p(px(3.)).gap(px(2.)).rounded(px(20.)).bg(rgb(slate::inset()));
            for (index, action) in rows.iter().enumerate() {
                let row = action.clone();
                let tab = slate::segment(SharedString::from(format!("rule-{index}")), action == &editor.original)
                    .child(format!("Action {}", index + 1));
                tabs = tabs.child(tab.when(!locked, |tab| {
                    tab.on_click(cx.listener(move |view, _, _, cx| {
                        if let Some(old) = &view.action_editor {
                            view.action_editor = Some(Editor::new(old.skill.clone(), 0, row.clone(), cx));
                            cx.notify();
                        }
                    }))
                }));
            }
            form = form.child(div().flex().child(tabs));
        }
        let trigger = self.action_choice(
            "Trigger",
            "trigger",
            &["On press", "On cast"],
            usize::from(!editor.press),
            |e, index| e.press = index == 0,
            locked,
            cx,
        );
        let kind = self.action_choice(
            "Action",
            "kind",
            &["Key repeat", "Key tap"],
            usize::from(!editor.repeat),
            |e, index| e.repeat = index == 0,
            locked,
            cx,
        );
        let condition = self.action_choice(
            "Buff condition",
            "condition",
            &["None", "Enable if active", "Disable if active"],
            editor.condition.map_or(0, |index| index + 1),
            |e, index| e.condition = index.checked_sub(1),
            locked,
            cx,
        );
        // Only a repeating action can be stopped by the next cast.
        let no_stop = locked || !editor.repeat;
        form = form
            .child(line().child(trigger).child(kind).child(self.action_input(editor, 0, locked, window, cx)))
            .child(
                line()
                    .child(self.action_input(editor, 1, locked, window, cx))
                    .child(self.action_input(editor, 2, locked, window, cx))
                    .child(self.action_input(editor, 3, locked, window, cx)),
            )
            .child(
                line()
                    .child(self.action_input(editor, 4, locked, window, cx))
                    .child(condition)
                    .child(self.action_input(editor, 5, locked, window, cx)),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(16.))
                    .text_size(px(14.))
                    .font_weight(FontWeight::MEDIUM)
                    .child(
                        div()
                            .min_w_0()
                            .when(!editor.repeat, |d| d.opacity(0.45))
                            .child("Stop keyrepeat after casting a skill"),
                    )
                    .child(knob("action-stop", editor.stop, no_stop).when(!no_stop, |b| {
                        b.on_click(cx.listener(|view, _, _, cx| view.change_action(|e| e.stop = !e.stop, cx)))
                    })),
            );

        let discard = locked && changed;
        let foot = div()
            .flex()
            .flex_shrink_0()
            .items_center()
            .gap(px(10.))
            .pt(px(20.))
            .border_t_1()
            .border_color(slate::hairline())
            .child(div().flex_1().min_w_0().flex().map(|left| {
                if recording {
                    left.child(self.recording_hint())
                } else if editor.original.is_null() {
                    left
                } else {
                    let label = if editor.confirm_remove { "Confirm Remove" } else { "Remove" };
                    left.child(
                        slate::button("action-remove", Kind::Danger, !locked)
                            .child(label)
                            .when(!locked, |b| b.on_click(cx.listener(|view, _, _, cx| view.save_action(true, cx)))),
                    )
                }
            }))
            .when(editor.is_saved(cx), |d| {
                d.child(
                    div()
                        .flex()
                        .flex_shrink_0()
                        .items_center()
                        .gap(px(6.))
                        .text_size(px(14.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(slate::good()))
                        .child(slate::icon("check", slate::good(), 15.))
                        .child("Saved"),
                )
            })
            .child(
                slate::button(if discard { "disabled-action-cancel" } else { "action-cancel" }, Kind::Outline, true)
                    .child(if discard { "Discard unsaved edits" } else { "Cancel" })
                    .on_click(cx.listener(|view, _, _, cx| view.cancel_action(cx))),
            )
            .child(
                slate::button("action-save", Kind::Primary, !locked)
                    .child(slate::icon("check", slate::on_primary(), 17.))
                    .child("Save Macro")
                    .when(!locked, |b| b.on_click(cx.listener(|view, _, _, cx| view.save_action(false, cx)))),
            );

        let card = div()
            .debug_selector(|| "macro-dialog".into())
            .occlude()
            .w(px(600.).min(size.width - px(32.)))
            .max_h(size.height - px(32.))
            .p(px(28.))
            .flex()
            .flex_col()
            .gap(px(20.))
            .rounded(px(20.))
            .bg(rgb(slate::ivory()))
            .shadow(vec![BoxShadow {
                color: rgba(0x15131250).into(),
                offset: point(px(0.), px(24.)),
                blur_radius: px(90.),
                spread_radius: px(0.),
                inset: false,
            }])
            .child(head)
            .child(
                div()
                    .id("macro-dialog-body")
                    .min_h_0()
                    // Room for the ring around what the keyboard is on.
                    .mx(px(-4.))
                    .px(px(4.))
                    .overflow_y_scroll()
                    .flex()
                    .flex_col()
                    .child(form),
            )
            .when_some(editor.error.clone(), |d, message| {
                d.child(
                    div()
                        .flex_shrink_0()
                        .text_size(px(13.))
                        .line_height(px(18.))
                        .text_color(rgb(slate::bad()))
                        .child(message),
                )
            })
            .children(self.macro_note(&[&active], cx).map(|note| div().flex_shrink_0().child(note)))
            .child(foot);
        // The first press outside only ends a recording or closes a list. What was typed stays.
        let closes = !recording && self.macros.menu.is_none() && !changed;
        let scrim = div()
            .id("macro-scrim")
            .track_focus(&self.macros.dialog)
            .occlude()
            .w(size.width)
            .h(size.height)
            .rounded(px(if window.is_maximized() { 0. } else { 14. }))
            .bg(rgba(slate::scrim()))
            .flex()
            .items_center()
            .justify_center()
            .on_key_down(cx.listener(|view, event: &KeyDownEvent, window, cx| {
                match event.keystroke.key.as_str() {
                    "escape" => view.cancel_action(cx),
                    "tab" => step(&view.macros.dialog, event.keystroke.modifiers.shift, window, cx),
                    _ => return,
                }
                cx.stop_propagation();
            }))
            .when(closes, |d| {
                d.on_mouse_down(MouseButton::Left, cx.listener(|view, _, window, cx| {
                    view.cancel_action(cx);
                    window.prevent_default();
                }))
            })
            .child(card);
        deferred(anchored().position(point(px(0.), px(0.))).child(scrim)).with_priority(1)
    }
}

#[cfg(all(test, feature = "ui-verify"))]
mod tests {
    use super::{super::page_test::Page, *};
    use serde_json::json;

    fn open() -> anyhow::Result<Page> {
        let mut page = Page::open_with("macro-maker", "config.json", 780., |file| {
            std::fs::write(
                file,
                r#"{"enabled":true,"repeaterEnabled":true,"repeaterOnlyInCombat":false,"toggleRepeaterKeyEnabled":true,"repeaterStartSuspended":false}"#,
            )?;
            let macros = file.with_file_name("macros");
            std::fs::create_dir(&macros)?;
            let lancer = json!({"enabled": true, "toggleRepeaterKey": "f1", "skills": {
                "1": {"enabled": true, "repeater": true, "key": "q",
                      "onPress": [{"action": "keyRepeat", "key": "f2", "duration": 500, "interval": 20}]},
                "2": {"enabled": false, "repeater": false, "key": "3"}
            }});
            std::fs::write(macros.join("Lancer.json"), lancer.to_string())?;
            std::fs::write(macros.join("Priest.json"), r#"{"enabled":true,"toggleRepeaterKey":"f2","skills":{}}"#)?;
            Ok(())
        })?;
        page.change(|view, cx| {
            view.set_slate(cx);
            view.preview_class(false);
        });
        Ok(page)
    }
    fn look<T>(page: &mut Page, read: impl FnOnce(&SettingsWindow, &App) -> T) -> T {
        let mut seen = None;
        page.change(|view, cx| seen = Some(read(view, cx)));
        seen.unwrap()
    }
    fn field(page: &mut Page, key: &str) -> Value {
        look(page, |view, _| view.class_fields[key].clone())
    }

    #[test]
    fn skills_are_found_by_name() {
        assert!(finds("Stand Fast", "") && finds("Stand Fast", " FAST ") && finds("Stand Fast", "d f"));
        assert!(!finds("Stand Fast", "slow"));
    }
    #[test]
    fn typing_in_the_search_hides_other_skills() -> anyhow::Result<()> {
        let mut page = open()?;
        assert!(page.shows("skill-1") && page.shows("skill-2"));
        page.click("search-box");
        page.type_text("stand f");
        assert!(!page.shows("skill-1") && page.shows("skill-2"));
        page.type_text("zzz");
        assert!(!page.shows("skill-2"));
        page.click("clear-skill-search");
        assert!(page.shows("skill-1") && page.shows("skill-2"));
        page.click("search-box");
        page.type_text("stand f");
        page.press_key("escape");
        assert!(page.shows("skill-1"));
        page.close()
    }
    #[test]
    fn slash_goes_to_the_search_unless_the_keyboard_is_needed() -> anyhow::Result<()> {
        let mut page = open()?;
        let slash = |page: &mut Page| page.change_in(|view, window, cx| view.focus_skill_search(window, cx));
        assert!(slash(&mut page));
        // A second one is typed.
        assert!(!slash(&mut page));
        page.click("macro.key.1");
        assert!(!slash(&mut page));
        page.press_key("escape");
        page.click("macro.actions.1");
        assert!(!slash(&mut page));
        page.close()
    }
    #[test]
    fn a_dim_key_cannot_be_pressed() -> anyhow::Result<()> {
        let mut page = open()?;
        // It still shows its key.
        assert_eq!(look(&mut page, |view, _| view.key_name("macro.key.2")), "3");
        page.click("macro.key.2");
        assert!(!look(&mut page, |view, _| view.recording.is_some()));
        page.click("macro.repeat.2");
        assert_eq!(field(&mut page, "macro.repeat.2"), true);
        page.click("macro.key.2");
        assert_eq!(look(&mut page, |view, _| view.recording_field().map(str::to_owned)).as_deref(), Some("macro.key.2"));
        page.press_key("escape");
        // A skill without a key asks for one first, and Esc leaves it off.
        page.click("macro.repeat.3");
        assert_eq!(look(&mut page, |view, _| view.recording_field().map(str::to_owned)).as_deref(), Some("macro.key.3"));
        page.press_key("escape");
        assert_eq!(field(&mut page, "macro.repeat.3"), false);
        // The toggle key is locked with its mode.
        page.click("toggleRepeaterKeyEnabled");
        page.click("macro.toggle");
        assert!(!look(&mut page, |view, _| view.recording.is_some()));
        page.close()
    }
    #[test]
    fn tab_and_slash_can_be_recorded() -> anyhow::Result<()> {
        let mut page = open()?;
        for (key, saved) in [("tab", "tab"), ("/", "/")] {
            page.click("macro.key.1");
            page.press_key(key);
            assert_eq!(field(&mut page, "macro.key.1"), if key == "tab" { "q" } else { "tab" });
            page.press_key("enter");
            assert_eq!(field(&mut page, "macro.key.1"), saved);
            // Letting go of Enter doesn't start again.
            assert!(!look(&mut page, |view, _| view.recording.is_some()));
        }
        assert_eq!(look(&mut page, |view, cx| view.macros.search.read(cx).text.clone()), "");
        page.close()
    }
    #[test]
    fn every_switch_of_the_card_saves() -> anyhow::Result<()> {
        let mut page = open()?;
        for key in ["enabled", "toggleRepeaterKeyEnabled", "repeaterEnabled"] {
            page.click_saves(key, key, json!(false));
        }
        // The modes are locked while the repeater is off.
        page.click_saves_nothing("repeaterOnlyInCombat");
        page.click_saves_nothing("repeaterStartSuspended");
        page.click_saves("repeaterEnabled", "repeaterEnabled", json!(true));
        page.click_saves("repeaterOnlyInCombat", "repeaterOnlyInCombat", json!(true));
        page.click_saves_nothing("toggleRepeaterKeyEnabled");
        page.click("macro.enabled");
        assert_eq!(field(&mut page, "macro.enabled"), false);
        page.click("macro.class");
        page.click("choose-Priest");
        assert_eq!(look(&mut page, |view, _| view.selected_class.clone()).as_deref(), Some("Priest"));
        assert!(!page.shows("macro-class-menu"));
        page.close()
    }
    #[test]
    fn the_dialog_keeps_the_keyboard_and_what_was_typed() -> anyhow::Result<()> {
        let mut page = open()?;
        let draft = |page: &mut Page| look(page, |view, cx| view.action_editor.as_ref().map(|e| e.payload(cx)));
        page.click("macro.actions.1");
        assert!(page.shows("macro-dialog"));
        // Tab goes around in the dialog, both ways.
        for key in ["tab", "shift-tab"] {
            for _ in 0..20 {
                page.press_key(key);
                let dialog = look(&mut page, |view, _| view.macros.dialog.clone());
                assert!(page.has_focus(&dialog), "{key}");
            }
        }
        // Esc ends the recording first.
        page.click("macro-action-key");
        page.press_key("tab");
        page.press_key("escape");
        assert_eq!(draft(&mut page).unwrap()["key"], "f2");
        page.click("macro-action-key");
        page.press_key("tab");
        page.press_key("enter");
        assert_eq!(draft(&mut page).unwrap()["key"], "tab");
        page.click("condition");
        page.click("action-condition-2");
        page.click("abnormalityId");
        page.type_text("100, 200");
        let now = draft(&mut page).unwrap();
        assert_eq!((&now["condition"], &now["abnormalityId"]), (&json!("disableIfAbnormality"), &json!("100, 200")));
        // A press beside the dialog doesn't lose this.
        page.click_at(5., 5.);
        assert_eq!(draft(&mut page), Some(now));
        page.click("action-save");
        assert_eq!(page.error(), None);
        assert!(look(&mut page, |view, cx| view.action_editor.as_ref().unwrap().is_saved(cx)));
        assert_eq!(field(&mut page, "macro.actions.1")[0]["action"]["key"], "tab");
        page.click("action-stop");
        page.click("kind");
        page.press_key("escape");
        assert!(page.shows("macro-dialog"));
        page.click("action-cancel");
        assert!(!page.shows("macro-dialog"));
        // Nothing was changed, so a press beside the dialog closes it.
        page.click("macro.actions.1");
        page.click_at(5., 5.);
        assert!(!page.shows("macro-dialog"));
        // Off: only the switch, Cancel and X work.
        page.click("macro.actions.1");
        page.click("macro.active.1");
        assert_eq!(field(&mut page, "macro.active.1"), false);
        page.click("action-remove");
        page.click("trigger");
        assert!(!page.shows("macro-action-menu"));
        page.click("macro.active.1");
        page.click("action-remove");
        assert!(page.shows("macro-dialog"));
        page.click("action-remove");
        assert!(!page.shows("macro-dialog"));
        assert_eq!(field(&mut page, "macro.actions.1"), json!([]));
        page.close()
    }
}
