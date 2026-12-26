use super::*;

pub(super) const INTERFACE_KEYS: [&str; 2] = ["Chi Bar", "Skill Borders"];
pub(super) const SKILL_KEYS: [&str; 21] = [
    "Attunement",
    "Boomerang Shuriken",
    "Burning Heart",
    "Chakra Thrust",
    "Circle of Steel",
    "Combo Attack",
    "Decoy Jutsu",
    "Double Cut",
    "Fire Avalanche",
    "Focus",
    "Hit Effect",
    "Impact Bomb",
    "Inner Harmony",
    "Jagged Path",
    "Leaves on the Wind",
    "Noctenium",
    "One Thousand Cuts",
    "Quick Attack",
    "Retaliate",
    "Shadow Jump",
    "Skyfall",
];

const SKILL_PREFIX: &str = "ninja.skill.";
const APPLY_ALL_KEY: &str = "ninja.apply_all";

pub(super) fn validate_edit(key: &str, raw: &str) -> Result<(), String> {
    if key == APPLY_ALL_KEY {
        parse_hex(raw)
            .map(|_| ())
            .ok_or_else(|| "Enter a 6-digit hex color such as #FF4400.".into())
    } else {
        normalize_color_input(raw).map(|_| ())
    }
}

pub(super) fn is_ninja_key(key: &str) -> bool {
    key == APPLY_ALL_KEY || key.starts_with(SKILL_PREFIX)
}

fn parse_hex(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    let hex = trimmed.strip_prefix('#').unwrap_or(trimmed);
    if hex.len() == 6 && hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        Some(format!("#{}", hex.to_ascii_uppercase()))
    } else {
        None
    }
}

fn parse_u32(hex: &str) -> Option<u32> {
    let hex = hex.strip_prefix('#')?;
    (hex.len() == 6).then(|| u32::from_str_radix(hex, 16).ok()).flatten()
}

/// Validates input for a skill/interface color: `"default"` (or empty) resets,
/// and 6-digit hex (with or without `#`) normalizes to `#RRGGBB`.
pub(super) fn normalize_color_input(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("default") {
        return Ok("default".into());
    }
    parse_hex(trimmed).ok_or_else(|| "Enter #RRGGBB or default.".into())
}

enum ColorState {
    /// No key in `config.json` (for interface parts: follows Inner Harmony; for skills: game default).
    Unset,
    /// Explicitly `"default"` (keeps game's original color).
    Default,
    /// Valid `#RRGGBB` color saved in `config.json`.
    Custom(String, u32),
    /// Invalid string saved in `config.json` (for example, missing leading `#`).
    Invalid(String),
}

fn skill_state(skills: &Value, name: &str) -> ColorState {
    match skills.get(name) {
        None | Some(Value::Null) => ColorState::Unset,
        Some(Value::String(s)) if s == "default" => ColorState::Default,
        Some(Value::String(s)) if s.len() == 7 && s.starts_with('#') => match parse_u32(s) {
            Some(rgb) => ColorState::Custom(s.to_ascii_uppercase(), rgb),
            None => ColorState::Invalid(s.clone()),
        },
        Some(Value::String(s)) => ColorState::Invalid(s.clone()),
        Some(other) => ColorState::Invalid(other.to_string()),
    }
}

fn updated_skills(current: &Value, name: &str, value: Option<&str>) -> Value {
    let mut map = current.as_object().cloned().unwrap_or_default();
    match value {
        Some(val) => {
            map.insert(name.into(), Value::String(val.into()));
        }
        None => {
            map.remove(name);
        }
    }
    Value::Object(map)
}

impl SettingsWindow {
    fn ninja_skills(&self) -> &Value {
        &self.data["skills"]
    }

    fn ninja_set_skill(&mut self, name: &str, value: Option<&str>, cx: &mut Context<Self>) -> bool {
        let next = updated_skills(self.ninja_skills(), name, value);
        if self.persist("skills", next, cx) {
            self.saved = Some(name.to_owned());
            cx.notify();
            true
        } else {
            false
        }
    }

    pub(super) fn ninja_commit_edit(&mut self, key: &str, raw: &str, cx: &mut Context<Self>) -> bool {
        if key == APPLY_ALL_KEY {
            match parse_hex(raw) {
                Some(hex) => {
                    self.ninja_apply_color = hex;
                    self.error = None;
                    cx.notify();
                    true
                }
                None => self.refuse(key, "Enter a 6-digit hex color such as #FF4400.".into(), cx),
            }
        } else if let Some(name) = key.strip_prefix(SKILL_PREFIX) {
            match normalize_color_input(raw) {
                Ok(val) if val == "default" => {
                    let stored = if INTERFACE_KEYS.contains(&name) {
                        Some("default")
                    } else {
                        None
                    };
                    self.ninja_set_skill(name, stored, cx)
                }
                Ok(hex) => self.ninja_set_skill(name, Some(&hex), cx),
                Err(msg) => self.refuse(key, msg, cx),
            }
        } else {
            false
        }
    }

    fn ninja_apply_all(&mut self, cx: &mut Context<Self>) {
        if !self.finish_edit(cx) {
            return;
        }
        let Some(hex) = parse_hex(&self.ninja_apply_color) else {
            self.error = Some((APPLY_ALL_KEY.into(), "Enter a 6-digit hex color such as #FF4400.".into()));
            cx.notify();
            return;
        };
        let mut map = self.ninja_skills().as_object().cloned().unwrap_or_default();
        for &skill in &SKILL_KEYS {
            map.insert(skill.into(), Value::String(hex.clone()));
        }
        if self.persist("skills", Value::Object(map), cx) {
            self.saved = Some(format!("All skills ({hex})"));
            cx.notify();
        }
    }

    fn ninja_reset_all(&mut self, cx: &mut Context<Self>) {
        if !self.finish_edit(cx) {
            return;
        }
        if self.persist("skills", Value::Object(Default::default()), cx) {
            self.saved = Some("Reset all colors".into());
            cx.notify();
        }
    }

    fn ninja_pick_color(
        &mut self,
        target: Option<String>,
        initial: u32,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        if self.color_picker_open || !self.finish_edit(cx) {
            return;
        }
        let owner = match crate::launcher_window::handle(window) {
            Ok(owner) => owner,
            Err(error) => {
                let key = target.map_or_else(|| APPLY_ALL_KEY.into(), |n| format!("{SKILL_PREFIX}{n}"));
                self.error = Some((key, format!("{error:#}")));
                cx.notify();
                return;
            }
        };
        self.color_picker_open = true;
        cx.spawn(async move |view, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { crate::launcher_window::choose_color(owner, initial) })
                .await;
            let _ = view.update(cx, |view, cx| {
                view.color_picker_open = false;
                match result {
                    Ok(Some(color)) => {
                        let hex = format!("#{color:06X}");
                        match target {
                            Some(name) => {
                                view.ninja_set_skill(&name, Some(&hex), cx);
                            }
                            None => {
                                view.ninja_apply_color = hex;
                                view.error = None;
                                cx.notify();
                            }
                        }
                    }
                    Ok(None) => {}
                    Err(error) => {
                        let key = target.map_or_else(|| APPLY_ALL_KEY.into(), |n| format!("{SKILL_PREFIX}{n}"));
                        view.error = Some((key, format!("{error:#}")));
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }

    fn ninja_color_row(
        &self,
        name: &'static str,
        is_interface: bool,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let p = self.colors;
        let skills = self.ninja_skills();
        let edit_key = format!("{SKILL_PREFIX}{name}");
        let editing = self.editing.as_deref() == Some(edit_key.as_str());
        let error = self.error.as_ref().filter(|(k, _)| k == &edit_key);
        let state = skill_state(skills, name);
        let ih_color = match skill_state(skills, "Inner Harmony") {
            ColorState::Custom(hex, rgb) => Some((hex, rgb)),
            _ => None,
        };
        let (swatch_rgb, badge, initial_rgb, invalid_msg, input_seed, is_custom) = match &state {
            ColorState::Custom(hex, rgb_val) => (
                Some(*rgb_val),
                hex.clone(),
                *rgb_val,
                None,
                hex.clone(),
                true,
            ),
            ColorState::Invalid(raw) => (
                parse_hex(raw).and_then(|h| parse_u32(&h)),
                raw.clone(),
                parse_hex(raw).and_then(|h| parse_u32(&h)).unwrap_or(0xff4400),
                Some(if parse_hex(raw).is_some() {
                    "Missing # prefix — click swatch or hex box to fix."
                } else {
                    "Invalid hex color — expected #RRGGBB."
                }),
                raw.clone(),
                true,
            ),
            ColorState::Default => (None, "Original".into(), 0xff4400, None, String::new(), false),
            ColorState::Unset if is_interface => (
                ih_color.as_ref().map(|(_, rgb_val)| *rgb_val),
                ih_color
                    .as_ref()
                    .map_or_else(|| "Follows IH".into(), |(hex, _)| format!("IH {hex}")),
                ih_color.as_ref().map_or(0xff4400, |(_, rgb_val)| *rgb_val),
                None,
                String::new(),
                false,
            ),
            ColorState::Unset => (None, "Original".into(), 0xff4400, None, String::new(), false),
        };
        let target_pick = name.to_owned();
        let swatch = div()
            .id(SharedString::from(format!("ninja-swatch-{name}")))
            .w(px(30.))
            .h(px(26.))
            .flex_shrink_0()
            .p(px(2.))
            .rounded(px(6.))
            .border_1()
            .border_color(if invalid_msg.is_some() {
                rgb(p.error()).into()
            } else {
                p.edge()
            })
            .bg(p.field(0x08))
            .cursor_pointer()
            .hover(move |d| d.border_color(rgb(p.pick(p.accent, p.muted))))
            .child(
                div()
                    .size_full()
                    .rounded(px(4.))
                    .when_some(swatch_rgb, |d, c| d.bg(rgb(c)))
                    .when(swatch_rgb.is_none(), |d| {
                        d.bg(tint(p.muted, 0x22))
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_size(px(p.pick(10., 12.)))
                            .text_color(rgb(p.muted))
                            .child("—")
                    }),
            )
            .on_click(cx.listener(move |view, _, window, cx| {
                view.ninja_pick_color(Some(target_pick.clone()), initial_rgb, window, cx);
            }));
        let value_control: gpui::AnyElement = if editing {
            div()
                .w(px(p.pick(112., 92.)))
                .flex_shrink_0()
                .px_2()
                .py(px(2.))
                .rounded(px(6.))
                .border_1()
                .border_color(rgb(if error.is_some() { p.error() } else { p.accent }))
                .bg(p.field(0x06))
                .small(p)
                .child(self.input.clone())
                .into_any_element()
        } else {
            let key_click = edit_key.clone();
            let seed = input_seed.clone();
            div()
                .id(SharedString::from(format!("ninja-hex-{name}")))
                .w(px(p.pick(112., 92.)))
                .h(px(p.pick(26., 28.)))
                .flex_shrink_0()
                .px_2()
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(6.))
                .border_1()
                .border_color(if invalid_msg.is_some() {
                    rgb(p.error()).into()
                } else if is_custom {
                    p.pick(tint(p.accent, 0x70), p.field_edge())
                } else {
                    p.field_edge()
                })
                .bg(p.field(0x06))
                .text_xs()
                .font_family("Monaspace Neon")
                .text_color(rgb(if invalid_msg.is_some() {
                    p.error()
                } else if is_custom {
                    p.ink
                } else {
                    p.muted
                }))
                .cursor_pointer()
                .hover(move |d| d.border_color(p.pick(tint(p.accent, 0xa0), rgb(p.muted).into())))
                .child(div().truncate().child(badge))
                .on_click(cx.listener(move |view, _, window, cx| {
                    if !view.finish_edit(cx) {
                        return;
                    }
                    view.editing = Some(key_click.clone());
                    view.error = None;
                    view.input.update(cx, |input, cx| input.set_text(seed.clone(), cx));
                    view.input.read(cx).focus.clone().focus(window, cx);
                    cx.notify();
                }))
                .into_any_element()
        };
        let reset_btn = (is_custom || is_interface).then(|| {
            let target = name.to_owned();
            let label = match (&state, is_interface) {
                (ColorState::Unset, true) => "Original",
                (ColorState::Default, true) => "Follow IH",
                (_, true) => "Original",
                _ => "Reset",
            };
            div()
                .id(SharedString::from(format!("ninja-reset-{name}")))
                .h(px(26.))
                .px_2()
                .flex_shrink_0()
                .flex()
                .items_center()
                .rounded(px(6.))
                .border_1()
                .border_color(p.pick(p.line(), p.edge()))
                .bg(p.pick(tint(p.ink, 0x05), gpui::transparent_black()))
                .when(p.slate, |b| b.h(px(28.)).rounded_full())
                .text_xs()
                .text_color(rgb(p.muted))
                .cursor_pointer()
                .hover(move |d| d.bg(p.hover(false, 0x20)).text_color(rgb(p.ink)))
                .child(label)
                .on_click(cx.listener(move |view, _, _, cx| {
                    if !view.finish_edit(cx) {
                        return;
                    }
                    if is_interface {
                        match skill_state(view.ninja_skills(), &target) {
                            ColorState::Default => view.ninja_set_skill(&target, None, cx),
                            _ => view.ninja_set_skill(&target, Some("default"), cx),
                        };
                    } else {
                        view.ninja_set_skill(&target, None, cx);
                    }
                }))
        });
        div()
            .flex()
            .flex_1()
            .min_w_0()
            .flex_col()
            .gap(px(3.))
            .px(px(12.))
            .py(px(7.))
            .rounded(px(p.pick(10., 14.)))
            .border_1()
            .border_color(if invalid_msg.is_some() {
                tint(p.error(), 0x90)
            } else {
                p.card_edge(is_custom, 0x64)
            })
            .bg(p.card(is_custom, if is_custom { 0x10 } else { 0x06 }))
            .child(
                div()
                    .flex()
                    .w_full()
                    .items_center()
                    .gap(px(p.pick(8., 6.)))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(px(p.pick(13., 14.)))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(name),
                    )
                    .child(swatch)
                    .child(value_control)
                    .when_some(reset_btn, |d, b| d.child(b)),
            )
            .when_some(error.map(|(_, m)| m.as_str()).or(invalid_msg), |d, msg| {
                d.child(div().small(p).text_color(rgb(p.error())).child(msg.to_owned()))
            })
            .into_any_element()
    }

    fn ninja_caption(&self, text: &'static str) -> gpui::Div {
        if self.colors.slate {
            return slate::caption(text);
        }
        div()
            .px(px(1.))
            .text_size(px(11.))
            .font_weight(FontWeight::MEDIUM)
            .text_color(rgb(self.colors.muted))
            .child(text)
    }
    pub(super) fn ninja_section(&self, cx: &mut Context<Self>) -> Vec<gpui::AnyElement> {
        let p = self.colors;
        let apply_rgb = parse_hex(&self.ninja_apply_color)
            .and_then(|h| parse_u32(&h))
            .unwrap_or(0xff4400);
        let editing_apply = self.editing.as_deref() == Some(APPLY_ALL_KEY);
        let apply_err = self.error.as_ref().filter(|(k, _)| k == APPLY_ALL_KEY);
        let apply_swatch = div()
            .id("ninja-apply-swatch")
            .w(px(34.))
            .h(px(30.))
            .flex_shrink_0()
            .p(px(2.))
            .rounded(px(6.))
            .border_1()
            .border_color(p.edge())
            .bg(p.field(0x08))
            .cursor_pointer()
            .hover(move |d| d.border_color(rgb(p.pick(p.accent, p.muted))))
            .child(div().size_full().rounded(px(4.)).bg(rgb(apply_rgb)))
            .on_click(cx.listener(move |view, _, window, cx| {
                view.ninja_pick_color(None, apply_rgb, window, cx);
            }));
        let apply_hex: gpui::AnyElement = if editing_apply {
            div()
                .w(px(96.))
                .flex_shrink_0()
                .px_2()
                .py(px(3.))
                .rounded(px(6.))
                .border_1()
                .border_color(rgb(if apply_err.is_some() { p.error() } else { p.accent }))
                .bg(p.field(0x06))
                .small(p)
                .child(self.input.clone())
                .into_any_element()
        } else {
            let current = self.ninja_apply_color.clone();
            div()
                .id("ninja-apply-hex")
                .w(px(96.))
                .h(px(30.))
                .flex_shrink_0()
                .px_2()
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(6.))
                .border_1()
                .border_color(p.field_edge())
                .bg(p.field(0x06))
                .small(p)
                .font_family("Monaspace Neon")
                .cursor_pointer()
                .hover(move |d| d.border_color(rgb(p.pick(p.accent, p.muted))))
                .child(current.clone())
                .on_click(cx.listener(move |view, _, window, cx| {
                    if !view.finish_edit(cx) {
                        return;
                    }
                    view.editing = Some(APPLY_ALL_KEY.into());
                    view.error = None;
                    view.input.update(cx, |input, cx| input.set_text(current.clone(), cx));
                    view.input.read(cx).focus.clone().focus(window, cx);
                    cx.notify();
                }))
                .into_any_element()
        };
        let has_any = self
            .ninja_skills()
            .as_object()
            .is_some_and(|map| !map.is_empty());
        let toolbar = div()
            .flex()
            .flex_col()
            .flex_shrink_0()
            .gap(px(4.))
            .px(px(12.))
            .py(px(9.))
            .rounded(px(p.pick(10., 14.)))
            .border_1()
            .border_color(p.card_edge(false, 0))
            .bg(p.card(false, 0x07))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .child(
                        div()
                            .small(p)
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(p.muted))
                            .child("ALL SKILLS"),
                    )
                    .child(apply_swatch)
                    .child(apply_hex)
                    .child(
                        div()
                            .id("ninja-apply-all")
                            .h(px(30.))
                            .px_3()
                            .flex_shrink_0()
                            .flex()
                            .items_center()
                            .rounded(px(7.))
                            .border_1()
                            .border_color(tint(p.accent, 0x90))
                            .bg(tint(p.accent, 0x22))
                            .small(p)
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(p.accent))
                            .when(p.slate, |b| {
                                b.h(px(34.)).rounded_full().border_0().bg(rgb(slate::primary())).text_color(rgb(slate::on_primary()))
                            })
                            .cursor_pointer()
                            .hover(move |d| d.bg(p.pick(tint(p.accent, 0x35), rgb(slate::primary_hover()).into())))
                            .child("Apply to all skills")
                            .on_click(cx.listener(|view, _, _, cx| view.ninja_apply_all(cx))),
                    )
                    .child(div().flex_1())
                    .child(
                        div()
                            .id("ninja-reset-all")
                            .h(px(30.))
                            .px_3()
                            .flex_shrink_0()
                            .flex()
                            .items_center()
                            .rounded(px(7.))
                            .border_1()
                            .border_color(p.edge())
                            .bg(p.pick(tint(p.ink, 0x06), gpui::transparent_black()))
                            .small(p)
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(p.ink))
                            .when(p.slate, |b| b.h(px(34.)).rounded_full())
                            .when(!has_any, |d| d.opacity(0.42).cursor_default())
                            .when(has_any, |d| {
                                d.cursor_pointer()
                                    .hover(move |s| s.bg(p.hover(false, 0x1e)))
                                    .on_click(cx.listener(|view, _, _, cx| view.ninja_reset_all(cx)))
                            })
                            .child("Reset all to default"),
                    ),
            )
            .when_some(apply_err, |d, (_, msg)| {
                d.child(div().small(p).text_color(rgb(p.error())).child(msg.clone()))
            });

        let mut ui_section = div()
            .flex()
            .flex_col()
            .flex_shrink_0()
            .gap(px(6.))
            .child(
                div()
                    .flex()
                    .items_baseline()
                    .justify_between()
                    .gap(px(12.))
                    .child(
                        self.ninja_caption("INTERFACE COLORS"),
                    )
                    .child(
                        div()
                            .small(p)
                            .text_color(rgb(p.muted))
                            .child("Unset follows Inner Harmony; Original keeps the game's UI color."),
                    ),
            );
        let mut ui_row = div().flex().w_full().gap(px(8.));
        for name in INTERFACE_KEYS {
            ui_row = ui_row.child(self.ninja_color_row(name, true, cx));
        }
        ui_section = ui_section.child(ui_row);

        let mut skills_section = div()
            .flex()
            .flex_col()
            .flex_shrink_0()
            .gap(px(6.))
            .child(
                self.ninja_caption("SKILL COLORS"),
            );
        for pair in SKILL_KEYS.chunks(2) {
            let mut row = div().flex().w_full().items_start().gap(px(8.)).flex_shrink_0();
            for col in 0..2 {
                if let Some(&name) = pair.get(col) {
                    row = row.child(self.ninja_color_row(name, false, cx));
                } else {
                    row = row.child(div().flex_1().min_w_0());
                }
            }
            skills_section = skills_section.child(row);
        }

        vec![
            toolbar.into_any_element(),
            ui_section.into_any_element(),
            skills_section.into_any_element(),
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn normalizes_hex_and_default_inputs() {
        assert_eq!(normalize_color_input("#ff44aa"), Ok("#FF44AA".into()));
        assert_eq!(normalize_color_input("f5f8f8"), Ok("#F5F8F8".into()));
        assert_eq!(normalize_color_input(""), Ok("default".into()));
        assert_eq!(normalize_color_input("DEFAULT"), Ok("default".into()));
        assert!(normalize_color_input("#12345").is_err());
        assert!(normalize_color_input("red").is_err());
    }

    #[test]
    fn updates_and_clears_individual_skills_without_losing_others() {
        let base = json!({ "Inner Harmony": "#0099FF" });
        let added = updated_skills(&base, "Skyfall", Some("#FF4400"));
        assert_eq!(added, json!({ "Inner Harmony": "#0099FF", "Skyfall": "#FF4400" }));
        let removed = updated_skills(&added, "Skyfall", None);
        assert_eq!(removed, json!({ "Inner Harmony": "#0099FF" }));
        let ui_default = updated_skills(&removed, "Chi Bar", Some("default"));
        assert_eq!(ui_default, json!({ "Inner Harmony": "#0099FF", "Chi Bar": "default" }));
    }

    #[test]
    fn detects_invalid_missing_hash_color() {
        let skills = json!({ "Noctenium": "F5F8F8", "Hit Effect": "#F5F8F8" });
        assert!(matches!(skill_state(&skills, "Noctenium"), ColorState::Invalid(s) if s == "F5F8F8"));
        assert!(matches!(skill_state(&skills, "Hit Effect"), ColorState::Custom(s, 0xf5f8f8) if s == "#F5F8F8"));
        assert!(matches!(skill_state(&skills, "Skyfall"), ColorState::Unset));
    }
}
