use super::*;
use toolbox_native::achievements::{CHAT, SCREEN};

pub(super) const SWITCHES: &[cards::Switch] = &[
    (SCREEN, "On Your Screen", "Each message pops up in the game."),
    (CHAT, "In Chat", "Each message is added to the Toolbox chat channel."),
];

impl SettingsWindow {
    pub(super) fn achievements_section(
        &self,
        on: bool,
        cx: &mut Context<Self>,
    ) -> Vec<gpui::AnyElement> {
        let mut cards = Vec::new();
        if !on {
            cards.push(self.mod_off("Achievement Tracker is off. Turn it on in My Mods."));
        } else if SWITCHES.iter().all(|(key, ..)| self.data[*key] != true) {
            cards.push(self.mod_off("Both are off, so you won't see any messages."));
        }
        cards.push(self.switch_card(self.fps_card("Where Messages Appear", ""), SWITCHES, cx));
        cards.push(
            self.fps_card(
                "How It Works",
                "When you make progress on an achievement, you see a message like \"Slayer: Kill monsters (12/50)\".",
            )
            .child(self.fps_small(
                "After you start the game or turn this on, each character's first step on an achievement is only remembered. Messages start with the next step.",
            ))
            .into_any_element(),
        );
        cards
    }
}

#[cfg(all(test, feature = "ui-verify"))]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn clicking_the_page_saves_every_setting() -> anyhow::Result<()> {
        let mut page = page_test::Page::open("achievement-tracker", 1400.)?;
        let start = page.saved();
        // It comes switched on, with both places on, like the original.
        assert_eq!(start, json!({"enabled":true,"screen":true,"chat":true}));
        page.click_switches(SWITCHES);
        // Both can be off at the same time, and turned on again.
        page.click_saves(SCREEN, SCREEN, json!(false));
        page.click_saves(CHAT, CHAT, json!(false));
        page.click_saves(SCREEN, SCREEN, json!(true));
        page.click_saves(CHAT, CHAT, json!(true));
        assert_eq!(page.saved(), start);
        assert_eq!(page.error(), None);
        for (key, title, _) in SWITCHES {
            assert_eq!(field_label("achievement-tracker", key), *title);
        }
        // The page covers every setting. The mod's own On switch is in My Mods.
        assert_eq!(page.missing(|key| SWITCHES.iter().any(|(name, ..)| *name == key)), ["enabled"]);
        page.close()
    }
}
