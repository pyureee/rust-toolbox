use super::*;
use toolbox_native::frontend::PotionEdit;

const ADD_HINT: &str = "Add item number";

/// What an editable box on the page changes. Its text form is the key used for
/// focus, errors and the active editor, such as `pot.hp.6552.use_at`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Field {
    Add,
    Name,
    UseAt,
    SlayAt,
}
impl Field {
    fn key(self) -> &'static str {
        match self {
            Self::Add => "add",
            Self::Name => "name",
            Self::UseAt => "use_at",
            Self::SlayAt => "slay_at",
        }
    }
}

fn list(hp: bool) -> &'static str {
    if hp {
        "hp"
    } else {
        "mp"
    }
}
fn pot_key(hp: bool, id: u32, field: &str) -> String {
    format!("pot.{}.{id}.{field}", list(hp))
}
fn parse_key(key: &str) -> Option<(bool, u32, Field)> {
    let mut parts = key.strip_prefix("pot.")?.split('.');
    let hp = match parts.next()? {
        "hp" => true,
        "mp" => false,
        _ => return None,
    };
    let id = parts.next()?.parse().ok()?;
    let field = parts.next()?;
    [Field::Add, Field::Name, Field::UseAt, Field::SlayAt]
        .into_iter()
        .find(|f| f.key() == field)
        .map(|field| (hp, id, field))
}

pub(super) fn is_box(module: &str, key: &str) -> bool {
    module == "auto-pot" && parse_key(key).is_some()
}

pub(super) fn saved_label(key: &str) -> Option<&'static str> {
    Some(match key {
        "hp" => "HP Potions",
        "mp" => "MP Potions",
        "slaying" => "Slaying Mode",
        _ => return None,
    })
}

/// Check what was typed and turn it into the saved value.
pub(super) fn validate(key: &str, raw: &str) -> Result<Value, String> {
    let (_, _, field) = parse_key(key).ok_or("This potion is no longer available.")?;
    match field {
        Field::Add => raw
            .trim()
            .parse::<u32>()
            .ok()
            .filter(|id| *id != 0)
            .map(|id| serde_json::json!(id))
            .ok_or_else(|| "Type only the item number, like 6552.".into()),
        Field::Name if raw.trim().is_empty() => Err("Type a name.".into()),
        Field::Name => Ok(Value::String(raw.trim().into())),
        Field::UseAt | Field::SlayAt => raw
            .trim()
            .trim_end_matches('%')
            .trim_end()
            .parse::<u32>()
            .ok()
            .filter(|percent| (1..=100).contains(percent))
            .map(|percent| serde_json::json!(percent))
            .ok_or_else(|| "Type a number from 1 to 100.".into()),
    }
}

/// Potions in a steady order, so a row never jumps while it is being changed.
fn rows(potions: &Value, hp: bool) -> Vec<(u32, &Value)> {
    let mut rows: Vec<_> = potions[list(hp)]
        .as_object()
        .into_iter()
        .flatten()
        .filter_map(|(id, potion)| Some((id.parse().ok()?, potion)))
        .collect();
    rows.sort_by_key(|(id, _)| *id);
    rows
}

pub(super) fn focus_keys(potions: &Value) -> Vec<String> {
    let mut keys = Vec::new();
    for hp in [true, false] {
        keys.push(pot_key(hp, 0, "add"));
        for (id, _) in rows(potions, hp) {
            for field in ["name", "use_at", "slay_at"] {
                keys.push(pot_key(hp, id, field));
            }
        }
    }
    keys
}

impl SettingsWindow {
    #[cfg(feature = "ui-verify")]
    pub(crate) fn preview_pot_input(&mut self, text: &str, cx: &mut Context<Self>) {
        let key = pot_key(true, 0, "add");
        self.error = validate(&key, text).err().map(|message| (key.clone(), message));
        self.input.update(cx, |input, cx| input.set_text(text.into(), cx));
        self.editing = Some(key);
    }

    pub(super) fn load_potions(&mut self) {
        if self.id != "auto-pot" {
            return;
        }
        match self.controller.lock().unwrap().read_potions() {
            Ok(potions) => {
                self.potions = potions;
                self.potions_error = None;
            }
            Err(error) => self.potions_error = Some(format!("{error:#}")),
        }
    }

    fn pot_change(
        &mut self,
        key: &str,
        hp: bool,
        id: u32,
        edit: PotionEdit,
        cx: &mut Context<Self>,
    ) -> bool {
        let label = if hp { "HP Potions" } else { "MP Potions" };
        let Some(potions) = self.save(key, label, |c| c.edit_potion(hp, id, edit), cx) else {
            return false;
        };
        self.potions = potions;
        true
    }

    pub(super) fn pot_commit(&mut self, key: &str, raw: &str, cx: &mut Context<Self>) -> bool {
        // Leaving a box empty keeps what was there.
        if raw.trim().is_empty() {
            return true;
        }
        let value = match validate(key, raw) {
            Ok(value) => value,
            Err(message) => return self.refuse(key, message, cx),
        };
        let Some((hp, id, field)) = parse_key(key) else {
            return false;
        };
        if field == Field::Add {
            let id = value.as_u64().unwrap_or(0) as u32;
            self.pot_change(key, hp, id, PotionEdit::Add, cx)
        } else if self.potions[list(hp)][id.to_string()][field.key()] == value {
            true
        } else {
            self.pot_change(key, hp, id, PotionEdit::Set(field.key(), value), cx)
        }
    }

    fn pot_edit(
        &mut self,
        key: &str,
        text: String,
        hint: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.finish_edit(cx) {
            return;
        }
        self.editing = Some(key.into());
        self.input.update(cx, |input, cx| {
            input.set_placeholder(hint);
            input.secret = translate_ai::is_secret(key);
            // A saved key is only shown in part, so it is typed anew.
            input.set_text(if input.secret { String::new() } else { text }, cx);
        });
        self.input.read(cx).focus.clone().focus(window, cx);
        cx.notify();
    }

    /// A box that shows a value and becomes a text input when clicked.
    pub(super) fn pot_box(
        &self,
        key: String,
        text: String,
        hint: &'static str,
        width: f32,
        locked: bool,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let p = self.colors;
        let invalid = self.error.as_ref().is_some_and(|(k, _)| *k == key);
        let frame = div()
            .w(px(width))
            .flex_shrink_0()
            .px_2()
            .rounded(px(p.pick(8., 9.)))
            .border_1();
        if self.editing.as_deref() == Some(key.as_str()) {
            return frame
                .py_1()
                .border_color(rgb(if invalid { p.error() } else { p.accent }))
                .bg(p.field(0x08))
                .when(p.slate, |b| b.h(px(36.)).px(px(10.)).py(px(0.)).flex().items_center().text_sm())
                .child(div().when(p.slate, |b| b.flex_1().min_w_0()).child(self.input.clone()))
                .into_any_element();
        }
        let focus = self.focus.get(&key).cloned();
        let empty = text.is_empty();
        let (at, shown) = (key.clone(), text.clone());
        frame
            .debug_selector(|| key.clone())
            .id(SharedString::from(key))
            .h(px(32.))
            .flex()
            .items_center()
            .border_color(p.field_edge())
            .bg(p.field(0x06))
            .text_sm()
            .when(empty, |b| b.text_color(p.pick(tint(p.muted, 0xa0), rgb(p.muted).into())))
            .when(!empty, |b| b.font_weight(p.pick(FontWeight::SEMIBOLD, FontWeight::MEDIUM)))
            .when(p.slate, |b| b.h(px(36.)).px(px(10.)))
            .child(div().min_w_0().truncate().child(if empty {
                hint.to_string()
            } else {
                shown
            }))
            .when(!locked, |b| {
                let b = b
                    .cursor_text()
                    .hover(move |s| s.border_color(p.pick(tint(p.accent, 0xa8), rgb(p.muted).into())))
                    .focus_visible(move |s| p.focus(s))
                    .when_some(focus, |b, focus| b.track_focus(&focus.tab_index(0).tab_stop(true)));
                let edit = move |view: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
                    view.pot_edit(&at, text.clone(), hint, window, cx);
                };
                cards::on_press(b, edit, cx)
            })
            .into_any_element()
    }

    /// The error or typing hint for any box whose key starts with `prefix`.
    pub(super) fn pot_note(&self, prefix: &str, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        let p = self.colors;
        if let Some((_, message)) = self.error.as_ref().filter(|(key, _)| key.starts_with(prefix)) {
            return Some(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        div()
                            .min_w_0()
                            .small(p)
                            .text_color(rgb(p.error()))
                            .child(format!("Not saved: {message}")),
                    )
                    .child(
                        div()
                            .id(SharedString::from(format!("discard-{prefix}")))
                            .flex_shrink_0()
                            .small(p)
                            .px_2()
                            .py_1()
                            .rounded(px(5.))
                            .border_1()
                            .border_color(p.edge())
                            .cursor_pointer()
                            .when(p.slate, |button| button.px(px(12.)).rounded_full())
                            .child("Cancel")
                            .on_click(cx.listener(|view, _, _, cx| view.discard(cx))),
                    )
                    .into_any_element(),
            );
        }
        self.editing.as_ref().filter(|key| key.starts_with(prefix)).map(|_| {
            div()
                .small(p)
                .text_color(rgb(p.muted))
                .child("Press Enter to save, or Esc to cancel.")
                .into_any_element()
        })
    }

    pub(super) fn pot_card(&self, on: bool) -> gpui::Div {
        let p = self.colors;
        div()
            .flex()
            .flex_col()
            .flex_shrink_0()
            .gap(px(7.))
            .px(px(16.))
            .py(px(8.))
            .rounded(px(p.pick(11., 14.)))
            .border_1()
            .border_color(p.card_edge(on, 0x86))
            .bg(p.card(on, if on { 0x14 } else { 0x08 }))
            .when(p.slate, |card| card.px(px(18.)).py(px(12.)))
    }

    pub(super) fn pot_text(&self, title: &'static str, tip: &'static str) -> gpui::Div {
        div()
            .flex()
            .flex_col()
            .gap(px(2.))
            .min_w_0()
            .flex_1()
            .child(div().text_size(px(15.)).font_weight(FontWeight::SEMIBOLD).child(title))
            .child(div().small(self.colors).text_color(rgb(self.colors.muted)).child(tip))
    }

    fn pot_row(&self, hp: bool, id: u32, potion: &Value, cx: &mut Context<Self>) -> gpui::AnyElement {
        let p = self.colors;
        let level = if hp && self.data["slaying"] == true { "slay_at" } else { "use_at" };
        let percent = toolbox_native::js_number::number(&potion[level]);
        let text = |text: String| div().text_sm().text_color(rgb(p.muted)).child(text);
        let key = pot_key(hp, id, "remove");
        let at = key.clone();
        let remove = self
            .push_button(
                key,
                "Remove".into(),
                false,
                false,
                move |view, cx| {
                    view.pot_change(&at, hp, id, PotionEdit::Remove, cx);
                },
                cx,
            )
            .bg(gpui::transparent_black());
        div()
            .flex()
            .flex_col()
            .gap(px(5.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(9.))
                    .child(self.pot_box(
                        pot_key(hp, id, "name"),
                        potion["name"].as_str().unwrap_or("No name").to_owned(),
                        ADD_HINT,
                        260.,
                        false,
                        cx,
                    ))
                    .child(text(format!("Drink at {} %", list(hp).to_uppercase())))
                    .child(self.pot_box(
                        pot_key(hp, id, level),
                        if percent.is_finite() { percent } else { 0. }.to_string(),
                        ADD_HINT,
                        56.,
                        false,
                        cx,
                    ))
                    .child(text(format!("Item {id}")).flex_1().text_right())
                    .child(remove),
            )
            .children(self.pot_note(&format!("pot.{}.{id}.", list(hp)), cx))
            .into_any_element()
    }

    fn pot_list(&self, hp: bool, cx: &mut Context<Self>) -> gpui::AnyElement {
        let mut card = self
            .pot_card(self.data[list(hp)] == true)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .child(if hp {
                        self.pot_text("HP Potions", "Drinks when your health gets low.")
                    } else {
                        self.pot_text("MP Potions", "Drinks when your mana gets low.")
                    })
                    .child(self.pot_box(pot_key(hp, 0, "add"), String::new(), ADD_HINT, 140., false, cx))
                    .children(self.switch(list(hp), self.data[list(hp)] == true, false, cx)),
            )
            .children(self.pot_note(&format!("pot.{}.0.", list(hp)), cx));
        for (id, potion) in rows(&self.potions, hp) {
            card = card.child(self.pot_row(hp, id, potion, cx));
        }
        card.into_any_element()
    }

    pub(super) fn pot_section(&self, cx: &mut Context<Self>) -> Vec<gpui::AnyElement> {
        if let Some(error) = &self.potions_error {
            return vec![self
                .pot_card(false)
                .text_sm()
                .text_color(rgb(self.colors.error()))
                .child(format!("Your potion list could not be read: {error}"))
                .into_any_element()];
        }
        let hp = self.data["hp"] == true;
        let slaying = hp && self.data["slaying"] == true;
        vec![
            self.pot_list(true, cx),
            self.pot_list(false, cx),
            self.pot_card(slaying)
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(10.))
                        .child(self.pot_text(
                            "Slaying Mode",
                            "For low health builds. HP potions use a separate, lower number. Needs HP Potions on.",
                        ))
                        .children(self.switch("slaying", slaying, !hp, cx)),
                )
                .into_any_element(),
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn typed_potion_values_are_checked() {
        let key = pot_key(true, 6552, "use_at");
        assert_eq!(parse_key(&key), Some((true, 6552, Field::UseAt)));
        assert!(is_box("auto-pot", &key) && !is_box("other", &key));
        assert!(!is_box("auto-pot", "pot.hp.6552.remove"));
        assert_eq!(validate(&key, " 80% "), Ok(json!(80)));
        assert_eq!(validate("pot.mp.0.add", "6562"), Ok(json!(6562)));
        assert_eq!(validate("pot.hp.1.name", " Big Pot "), Ok(json!("Big Pot")));
        for (key, raw) in [
            ("pot.hp.1.use_at", "0"),
            ("pot.hp.1.slay_at", "101"),
            ("pot.hp.0.add", "Potion"),
            ("pot.hp.0.add", "0"),
            ("pot.hp.1.name", "  "),
        ] {
            assert!(validate(key, raw).is_err(), "{key} {raw}");
        }
    }
}
