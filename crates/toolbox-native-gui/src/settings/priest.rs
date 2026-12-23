use super::*;

/// Off is Celestial Gold, on is Sakura Contrast.
pub(super) const CHOICE: &str = "sakuraContrast";
pub(super) const CHOICE_TITLE: &str = "Colors";
const CHOICES: [(bool, &str, &str); 2] = [
    (false, "Celestial Gold", "priest.gold"),
    (true, "Sakura Contrast", "priest.sakura"),
];

impl SettingsWindow {
    pub(super) fn priest_section(&self, on: bool, cx: &mut Context<Self>) -> Vec<gpui::AnyElement> {
        let saved = self.data[CHOICE] == true;
        let mut buttons = div().flex().flex_shrink_0().gap(px(7.));
        for (value, name, key) in CHOICES {
            buttons = buttons.child(self.push_button(
                key.into(),
                name.into(),
                saved == value,
                false,
                move |view, cx| {
                    view.persist(CHOICE, Value::Bool(value), cx);
                },
                cx,
            ));
        }
        let mut cards = vec![self
            .pot_card(false)
            .py(px(12.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_4()
                    .child(self.pot_text(
                        CHOICE_TITLE,
                        "To see a change, close every TERA window and start the game again.",
                    ))
                    .child(buttons),
            )
            .children(self.pot_note(CHOICE, cx))
            .into_any_element()];
        if !on {
            cards.insert(0, self.mod_off("Priest Colors is off. Turn it on in My Mods."));
        }
        cards
    }
}

#[cfg(all(test, feature = "ui-verify"))]
mod tests {
    use super::*;

    #[test]
    fn clicking_the_page_saves_the_colors() -> anyhow::Result<()> {
        let mut page = page_test::Page::open("priest-colors", 700.)?;
        assert_eq!(page.saved()[CHOICE], false);
        page.click_saves("priest.sakura", CHOICE, Value::Bool(true));
        page.click_saves_nothing("priest.sakura");
        page.click_saves("priest.gold", CHOICE, Value::Bool(false));
        assert!(page.missing(|key| key == CHOICE).is_empty());
        page.close()
    }
}
