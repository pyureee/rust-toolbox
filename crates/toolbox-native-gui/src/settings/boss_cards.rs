use super::*;
use toolbox_native::auto_boss_cards::{format_mresist, parse_mresist, CollectionOption};

const MRESIST_KEY: &str = "healerMagicResist";
const MAIN_KEY: &str = "fixedCollectionEffect";
const SECONDARY_KEY: &str = "secondaryCollectionEffect";
const DECK_KEY: &str = "changeDeck";

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum BossCardsSlot {
    Main,
    Secondary,
}

impl BossCardsSlot {
    fn index(self) -> usize {
        match self {
            Self::Main => 0,
            Self::Secondary => 1,
        }
    }
    fn key(self) -> &'static str {
        match self {
            Self::Main => MAIN_KEY,
            Self::Secondary => SECONDARY_KEY,
        }
    }
    fn other_key(self) -> &'static str {
        match self {
            Self::Main => SECONDARY_KEY,
            Self::Secondary => MAIN_KEY,
        }
    }
    fn title(self) -> &'static str {
        match self {
            Self::Main => "Card Bonus 1",
            Self::Secondary => "Card Bonus 2",
        }
    }
    fn other_label(self) -> &'static str {
        match self {
            Self::Main => "Used in Bonus 2",
            Self::Secondary => "Used in Bonus 1",
        }
    }
}

pub(super) fn is_mresist_key(key: &str) -> bool {
    key == MRESIST_KEY
}

pub(super) fn validate_mresist(raw: &str) -> Result<Value, String> {
    let value = parse_mresist(raw)
        .ok_or_else(|| "Type a number, like 116,821.".to_string())?;
    Ok(if value.fract() == 0.0 && value <= (u64::MAX as f64) {
        serde_json::json!(value as u64)
    } else {
        serde_json::json!(value)
    })
}

fn format_with_commas(value: f64) -> String {
    let raw = format_mresist(value);
    let (int_part, frac_part) = match raw.split_once('.') {
        Some((i, f)) => (i, Some(f)),
        None => (raw.as_str(), None),
    };
    let mut out = String::with_capacity(int_part.len() + int_part.len() / 3);
    for (idx, ch) in int_part.chars().enumerate() {
        if idx > 0 && (int_part.len() - idx) % 3 == 0 {
            out.push(',');
        }
        out.push(ch);
    }
    if let Some(frac) = frac_part {
        out.push('.');
        out.push_str(frac);
    }
    out
}

fn collection_id(data: &Value, key: &str) -> u32 {
    data.get(key)
        .and_then(Value::as_u64)
        .and_then(|id| u32::try_from(id).ok())
        .unwrap_or(0)
}

fn fallback_label(id: u32) -> String {
    match id {
        17 => "At Last United".into(),
        23 => "Immense".into(),
        25 => "Nyah, Nyah!".into(),
        35 => "Lie Like a Rug".into(),
        _ => format!("Card bonus {id}"),
    }
}

/// The saved list uses the game data's short names. Spell them out.
fn friendly_label(label: &str) -> String {
    label
        .strip_prefix("Collection #")
        .map_or_else(|| label.to_owned(), |id| format!("Card bonus {id}"))
}

fn friendly_detail(detail: &str) -> String {
    detail
        .split(" · ")
        .map(|part| {
            if part.starts_with("Species #") {
                return "One boss type only".to_owned();
            }
            part.replace("Phys. Ignore", "Ignore Physical Resistance")
                .replace("Mag. Ignore", "Ignore Magic Resistance")
                .replace("Phys.", "Physical")
                .replace("Mag.", "Magic")
                .replace("Amp ", "Amplification ")
        })
        .collect::<Vec<_>>()
        .join(" · ")
}

const AUTO_LABEL: &str = "Automatic (recommended)";
const AUTO_DETAIL: &str = "Picks the best bonus for each boss";

fn resolve_option(options: &[CollectionOption], id: u32) -> (String, String) {
    if id == 0 {
        return (AUTO_LABEL.into(), AUTO_DETAIL.into());
    }
    if let Some(opt) = options.iter().find(|o| o.id == id) {
        return (friendly_label(&opt.label), friendly_detail(&opt.detail));
    }
    (fallback_label(id), "Open TERA to see what this does".into())
}

impl SettingsWindow {
    #[cfg(feature = "ui-verify")]
    pub(crate) fn preview_boss_cards_menu(&mut self, main: bool) {
        self.boss_cards_menu = Some(if main {
            BossCardsSlot::Main
        } else {
            BossCardsSlot::Secondary
        });
    }

    pub(super) fn boss_cards_commit_mresist(
        &mut self,
        raw: &str,
        cx: &mut Context<Self>,
    ) -> bool {
        match validate_mresist(raw) {
            Ok(value) => self.persist(MRESIST_KEY, value, cx),
            Err(message) => {
                self.error = Some((MRESIST_KEY.into(), message));
                cx.notify();
                false
            }
        }
    }

    fn boss_cards_mresist_card(&self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let p = self.colors;
        let current = self
            .data
            .get(MRESIST_KEY)
            .map(toolbox_native::js_number::number)
            .filter(|v| v.is_finite())
            .map_or(0., |v| v.max(0.));
        let editing = self.editing.as_deref() == Some(MRESIST_KEY);
        let error = self
            .error
            .as_ref()
            .filter(|(k, _)| k == MRESIST_KEY)
            .map(|(_, m)| m.clone());
        let focus = self
            .focus
            .get(MRESIST_KEY)
            .cloned()
            .unwrap_or_else(|| self.discard_focus.clone());

        let control = if editing {
            div()
                .w(px(190.))
                .flex_shrink_0()
                .px_3()
                .py_1()
                .rounded(px(8.))
                .border_1()
                .border_color(rgb(if error.is_some() {
                    p.error()
                } else {
                    p.accent
                }))
                .bg(tint(p.ink, 0x08))
                .child(self.input.clone())
                .into_any_element()
        } else {
            div()
                .id("boss-cards-mresist")
                .track_focus(&focus.tab_index(0).tab_stop(true))
                .w(px(190.))
                .h(px(38.))
                .flex_shrink_0()
                .flex()
                .items_center()
                .justify_between()
                .gap_2()
                .px_3()
                .rounded(px(9.))
                .border_1()
                .border_color(p.edge())
                .bg(tint(p.ink, 0x06))
                .cursor_pointer()
                .hover(move |s| s.bg(tint(p.accent, 0x1c)).border_color(tint(p.accent, 0xa8)))
                .focus_visible(move |s| s.border_color(rgb(p.accent)))
                .child(
                    div()
                        .text_size(px(15.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(format_with_commas(current)),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(rgb(p.accent))
                        .child("Change"),
                )
                .on_click(cx.listener(|view, _, window, cx| {
                    view.boss_cards_menu = None;
                    view.editing = Some(MRESIST_KEY.into());
                    let cur = view
                        .data
                        .get(MRESIST_KEY)
                        .map(toolbox_native::js_number::number)
                        .filter(|v| v.is_finite())
                        .map_or(0., |v| v.max(0.));
                    view.input
                        .update(cx, |input, cx| input.set_text(format_mresist(cur), cx));
                    view.input.read(cx).focus.clone().focus(window, cx);
                    cx.notify();
                }))
                .on_key_down(cx.listener(|view, event: &KeyDownEvent, window, cx| {
                    if !event.is_held
                        && !event.keystroke.modifiers.control
                        && matches!(event.keystroke.key.as_str(), "space" | "enter")
                    {
                        view.boss_cards_menu = None;
                        view.editing = Some(MRESIST_KEY.into());
                        let cur = view
                            .data
                            .get(MRESIST_KEY)
                            .map(toolbox_native::js_number::number)
                            .filter(|v| v.is_finite())
                            .map_or(0., |v| v.max(0.));
                        view.input
                            .update(cx, |input, cx| input.set_text(format_mresist(cur), cx));
                        view.input.read(cx).focus.clone().focus(window, cx);
                        cx.stop_propagation();
                        cx.notify();
                    }
                }))
                .into_any_element()
        };

        let card = div()
            .flex()
            .flex_col()
            .flex_shrink_0()
            .gap(px(8.))
            .child(self.boss_cards_heading("Step 1: Enter your healer's number"))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .px(px(16.))
                    .py(px(8.))
                    .rounded(px(11.))
                    .border_1()
                    .border_color(if editing {
                        tint(p.accent, 0x90)
                    } else {
                        p.edge()
                    })
                    .bg(if editing {
                        tint(p.accent, 0x18)
                    } else {
                        tint(p.ink, 0x08)
                    })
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
                                            .child("Healer's Magic Resistance"),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(rgb(p.muted))
                                            .child("Healers weaken bosses, so this changes which bonus is best. Ask your healer, or use your own if you heal. Not sure? Leave it."),
                                    ),
                            )
                            .child(control),
                    )
                    .when_some(error, |box_el, msg| {
                        box_el.child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap_2()
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(rgb(p.error()))
                                        .child(format!("Not saved: {msg}")),
                                )
                                .child(
                                    div()
                                        .id("discard-boss-mresist")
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
                    .when(editing, |box_el| {
                        box_el.child(
                            div()
                                .text_xs()
                                .text_color(rgb(p.muted))
                                .child("Press Enter to save, or Esc to cancel."),
                        )
                    }),
            );
        card.into_any_element()
    }

    fn boss_cards_dropdown(
        &self,
        slot: BossCardsSlot,
        tab_index: isize,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let p = self.colors;
        let selected_id = collection_id(&self.data, slot.key());
        let other_id = collection_id(&self.data, slot.other_key());
        let open = self.boss_cards_menu == Some(slot);
        let (label, detail) = resolve_option(&self.boss_cards_collections, selected_id);
        let entity = cx.entity();
        let slot_idx = slot.index();
        let focus = self
            .focus
            .get(slot.key())
            .cloned()
            .unwrap_or_else(|| self.discard_focus.clone());

        let button = div()
            .id(SharedString::from(format!("boss-cards-picker-{slot_idx}")))
            .track_focus(&focus.tab_index(tab_index).tab_stop(true))
            .relative()
            .w(px(340.))
            .flex_shrink_0()
            .child(
                gpui::canvas(
                    move |bounds, _, cx| {
                        entity.update(cx, |view, cx| {
                            if view.boss_cards_bounds[slot_idx] != bounds {
                                view.boss_cards_bounds[slot_idx] = bounds;
                                if view.boss_cards_menu == Some(slot) {
                                    cx.notify();
                                }
                            }
                        });
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .inset_0(),
            )
            .flex()
            .items_center()
            .justify_between()
            .gap_3()
            .h(px(46.))
            .px_3()
            .rounded(px(9.))
            .border_1()
            .border_color(tint(p.accent, if open { 0xff } else { 0x90 }))
            .bg(tint(p.accent, if open { 0x36 } else { 0x1c }))
            .hover(move |s| s.bg(tint(p.accent, 0x34)).border_color(rgb(p.accent)))
            .focus_visible(move |s| s.border_color(rgb(p.accent)))
            .cursor_pointer()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .min_w_0()
                    .flex_1()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .min_w_0()
                            .child(
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(px(14.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(label),
                            ),
                    )
                    .when(!detail.is_empty(), |col| {
                        col.child(
                            div()
                                .min_w_0()
                                .truncate()
                                .text_xs()
                                .text_color(rgb(p.muted))
                                .child(detail),
                        )
                    }),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .text_size(px(12.))
                    .text_color(rgb(p.ink))
                    .child(if open { "▲" } else { "▼" }),
            )
            .on_click(cx.listener(move |view, _, _, cx| {
                if !view.finish_edit(cx) {
                    return;
                }
                view.boss_cards_menu = if view.boss_cards_menu == Some(slot) {
                    None
                } else {
                    view.boss_cards_collections = view
                        .controller
                        .lock()
                        .unwrap()
                        .read_boss_cards_collections();
                    Some(slot)
                };
                cx.notify();
            }))
            .on_key_down(cx.listener(move |view, event: &KeyDownEvent, _, cx| {
                if !event.is_held {
                    match event.keystroke.key.as_str() {
                        "space" | "enter" => {
                            if view.finish_edit(cx) {
                                view.boss_cards_menu = if view.boss_cards_menu == Some(slot) {
                                    None
                                } else {
                                    Some(slot)
                                };
                                cx.stop_propagation();
                                cx.notify();
                            }
                        }
                        "escape" if view.boss_cards_menu == Some(slot) => {
                            view.boss_cards_menu = None;
                            cx.stop_propagation();
                            cx.notify();
                        }
                        _ => {}
                    }
                }
            }));

        div()
            .flex()
            .items_center()
            .justify_between()
            .gap_4()
            .px(px(16.))
            .py(px(8.))
            .rounded(px(11.))
            .border_1()
            .border_color(if open { tint(p.accent, 0x86) } else { p.edge() })
            .bg(if open {
                tint(p.accent, 0x16)
            } else {
                tint(p.ink, 0x08)
            })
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
                            .child(slot.title()),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(p.muted))
                            .child(if selected_id == 0 {
                                "Collection Effect. Changes to suit each boss."
                            } else {
                                "Collection Effect. Your pick, stays the same for every boss."
                            }),
                    ),
            )
            .child(
                div()
                    .relative()
                    .w(px(340.))
                    .flex_shrink_0()
                    .child(button)
                    .when(open, |wrap| {
                        wrap.child(self.boss_cards_popup(slot, selected_id, other_id, cx))
                    }),
            )
            .into_any_element()
    }

    fn boss_cards_popup(
        &self,
        slot: BossCardsSlot,
        selected_id: u32,
        other_id: u32,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let p = self.colors;
        let slot_idx = slot.index();
        let mut menu = div()
            .id(SharedString::from(format!("boss-cards-menu-{slot_idx}")))
            .occlude()
            .max_h(px(248.))
            .overflow_y_scroll()
            .shadow_lg()
            .flex()
            .flex_col()
            .w(px(340.))
            .rounded(px(9.))
            .border_1()
            .border_color(tint(p.accent, 0x90))
            .bg(rgb(if p.ink > 0x808080 { 0x171717 } else { 0xffffff }))
            .text_color(rgb(p.ink))
            .p_1()
            .on_mouse_down_out(
                cx.listener(move |view, event: &gpui::MouseDownEvent, _, cx| {
                    if !view.boss_cards_bounds[slot_idx].contains(&event.position) {
                        view.boss_cards_menu = None;
                        cx.notify();
                    }
                }),
            );

        let mut items: Vec<(u32, String, String, bool)> = vec![(
            0,
            AUTO_LABEL.into(),
            AUTO_DETAIL.into(),
            false,
        )];
        for opt in &self.boss_cards_collections {
            items.push((
                opt.id,
                friendly_label(&opt.label),
                friendly_detail(&opt.detail),
                other_id != 0 && opt.id == other_id,
            ));
        }
        if selected_id != 0 && !items.iter().any(|(id, ..)| *id == selected_id) {
            let (label, detail) = resolve_option(&self.boss_cards_collections, selected_id);
            items.push((selected_id, label, detail, false));
        }

        for (id, label, detail, taken_by_other) in items {
            let is_selected = id == selected_id;
            let row = div()
                .id(SharedString::from(format!("boss-opt-{slot_idx}-{id}")))
                .px_3()
                .py(px(4.))
                .rounded(px(6.))
                .flex_shrink_0()
                .flex()
                .items_center()
                .justify_between()
                .gap_2()
                .when(is_selected, |el| el.bg(tint(p.accent, 0x44)))
                .when(taken_by_other, |el| el.opacity(0.45))
                .when(!is_selected && !taken_by_other, |el| {
                    el.cursor_pointer().hover(move |s| s.bg(tint(p.accent, 0x24)))
                })
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .min_w_0()
                        .flex_1()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .child(
                                    div()
                                        .min_w_0()
                                        .truncate()
                                        .text_size(px(14.))
                                        .when(is_selected, |el| el.font_weight(FontWeight::BOLD))
                                        .child(label),
                                ),
                        )
                        .when(!detail.is_empty(), |col| {
                            col.child(
                                div()
                                    .min_w_0()
                                    .text_xs()
                                    .text_color(rgb(p.muted))
                                    .child(detail),
                            )
                        }),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .text_xs()
                        .text_color(rgb(if is_selected { p.ink } else { p.muted }))
                        .child(if is_selected {
                            "✓"
                        } else if taken_by_other {
                            slot.other_label()
                        } else {
                            ""
                        }),
                );
            let row = if taken_by_other {
                row
            } else {
                row.on_click(cx.listener(move |view, _, _, cx| {
                    if view.persist(slot.key(), serde_json::json!(id), cx) {
                        view.boss_cards_menu = None;
                        cx.notify();
                    }
                }))
            };
            menu = menu.child(row);
        }

        if self.boss_cards_collections.is_empty() {
            menu = menu.child(
                div()
                    .px_3()
                    .py_2()
                    .mt_1()
                    .border_t_1()
                    .border_color(p.line())
                    .text_xs()
                    .text_color(rgb(p.muted))
                    .child("To see more choices here, turn this mod on and log in to TERA once."),
            );
        }

        // Open upward: both rows sit near the bottom of the window.
        let popup = div().absolute().right(px(348.)).bottom(px(-8.)).child(menu);
        gpui::deferred(popup).with_priority(2).into_any_element()
    }

    fn boss_cards_heading(&self, title: &'static str) -> gpui::Div {
        div()
            .flex()
            .flex_col()
            .gap(px(2.))
            .px(px(1.))
            .child(
                div()
                    .text_size(px(15.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(self.colors.accent))
                    .child(title),
            )
    }

    fn boss_cards_deck_row(&self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let p = self.colors;
        let on = self.data.get(DECK_KEY).and_then(Value::as_bool).unwrap_or(false);
        div()
            .flex()
            .items_center()
            .justify_between()
            .gap_4()
            .px(px(16.))
            .py(px(8.))
            .rounded(px(11.))
            .border_1()
            .border_color(if on { tint(p.accent, 0x86) } else { p.edge() })
            .bg(if on { tint(p.accent, 0x16) } else { tint(p.ink, 0x08) })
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
                            .child("Also change my deck"),
                    )
                    .child(div().text_xs().text_color(rgb(p.muted)).child(if on {
                        "Swaps the cards in the deck you are using for the best ones you own. It does not put your old cards back."
                    } else {
                        "Off: the cards in your deck stay as they are."
                    })),
            )
            .when(self.focus.contains_key(DECK_KEY), |row| {
                row.child(self.control(DECK_KEY, &Value::Bool(on), 3, false, cx))
            })
            .into_any_element()
    }

    pub(super) fn boss_cards_section(&self, cx: &mut Context<Self>) -> Vec<gpui::AnyElement> {
        let p = self.colors;
        let bonuses = div()
            .flex()
            .flex_col()
            .flex_shrink_0()
            .gap(px(8.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_4()
                    .child(self.boss_cards_heading("Step 2: Choose what it changes (optional)"))
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(p.muted))
                            .child("Not working? Type \"bcards refresh\" in the Toolbox chat channel."),
                    ),
            )
            .child(self.boss_cards_dropdown(BossCardsSlot::Main, 1, cx))
            .child(self.boss_cards_dropdown(BossCardsSlot::Secondary, 2, cx))
            .child(self.boss_cards_deck_row(cx));

        vec![
            self.boss_cards_mresist_card(cx),
            bonuses.into_any_element(),
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn mresist_validation_and_formatting_match_command() {
        assert_eq!(validate_mresist("116,821").unwrap(), json!(116821));
        assert_eq!(validate_mresist("66_893").unwrap(), json!(66893));
        assert_eq!(validate_mresist("72000.5").unwrap(), json!(72000.5));
        assert_eq!(validate_mresist("0").unwrap(), json!(0));
        assert!(validate_mresist("-10").is_err());
        assert!(validate_mresist("abc").is_err());
        assert!(validate_mresist("").is_err());
        assert_eq!(format_with_commas(116821.), "116,821");
        assert_eq!(format_with_commas(0.), "0");
    }

    #[test]
    fn bonus_names_have_no_ids_or_short_forms() {
        assert_eq!(friendly_label("Collection #12"), "Card bonus 12");
        assert_eq!(friendly_label("Immense"), "Immense");
        assert_eq!(
            friendly_detail("Demon · Phys. Amp +500 · Mag. Ignore +20"),
            "Demon · Physical Amplification +500 · Ignore Magic Resistance +20"
        );
        assert_eq!(friendly_detail("Species #4 · Power +3"), "One boss type only · Power +3");
    }
}
