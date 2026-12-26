use super::*;

impl SettingsWindow {
    pub(super) fn aacoin_section(
        &self,
        on: bool,
        cx: &mut Context<Self>,
    ) -> Vec<gpui::AnyElement> {
        let mut cards = Vec::new();
        if !on {
            cards.push(self.mod_off("Auto Adventure Coin is off. Turn it on in My Mods."));
        }
        cards.push(
            self.dial_card(
                &camera::AACOIN_THRESHOLD,
                "Automatically uses a 400-point Adventure Coin item from your inventory when your Adventure Coins drop below this amount.",
                cx,
            )
            .py(px(12.))
            .children(self.pot_note(camera::AACOIN_THRESHOLD.key, cx))
            .into_any_element(),
        );
        cards.push(self.play_card(
            "In the Toolbox chat channel, type \"aacoin 500\" (1 to 2400) to change the threshold in game, or \"aacoin ui\" to open this page.",
        ));
        cards
    }
}

#[cfg(all(test, feature = "ui-verify"))]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn clicking_the_page_saves_threshold_and_rejects_out_of_range() -> anyhow::Result<()> {
        let mut page = page_test::Page::open("aacoin", 900.)?;
        let key = camera::AACOIN_THRESHOLD.key;
        assert_eq!(page.saved(), json!({"threshold": 600}));
        assert_eq!(field_label("aacoin", key), camera::AACOIN_THRESHOLD.label);

        // Step down (-100) and up (+100).
        page.click_saves("camera.threshold.0", key, json!(500));
        page.click_saves("camera.threshold.1", key, json!(600));

        // Presets save exact values (2=400, 3=500, 4=1000, 5=1600).
        page.click_saves("camera.threshold.4", key, json!(1000));
        page.click_saves("camera.threshold.2", key, json!(400));

        // Typing valid and invalid numbers.
        page.enter(key, "1250");
        assert_eq!(page.saved()[key], json!(1250));
        assert_eq!(page.error(), None);

        page.enter(key, "2500");
        assert_eq!(page.saved()[key], json!(1250));
        assert!(page.error().is_some());
        page.press_key("escape");

        page.enter(key, "0");
        assert_eq!(page.saved()[key], json!(1250));
        assert!(page.error().is_some());
        page.press_key("escape");

        assert!(page.missing(|k| k == key).is_empty());
        page.close()
    }
}
