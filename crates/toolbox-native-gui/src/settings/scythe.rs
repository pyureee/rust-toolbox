use super::*;

pub(super) const SWITCHES: &[cards::Switch] = &[
    ("print_as_combat_message", "On Your Screen", "The count pops up in the game."),
    ("print_to_chat", "In Chat", "The count is added to the Toolbox chat channel."),
];

impl SettingsWindow {
    pub(super) fn scythe_section(&self, on: bool, cx: &mut Context<Self>) -> Vec<gpui::AnyElement> {
        let mut cards = Vec::new();
        if !on {
            cards.push(self.mod_off("Warrior Scythe Counter is off. Turn it on in My Mods."));
        } else if SWITCHES.iter().all(|(key, ..)| self.data[*key] != true) {
            cards.push(self.mod_off("Both are off, so you won't see the count."));
        }
        cards.push(self.switch_card(self.fps_card("Where the Count Appears", ""), SWITCHES, cx));
        cards.push(
            self.fps_card("How It Works", "Counting starts when you use Deadly Gamble. When it ends, you see how many hit:")
                .child(self.fps_small("AERIAL: 3 / SCYTHE: 12"))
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
        let mut page = page_test::Page::open("warrior-scythe-counter", 1400.)?;
        let start = page.saved();
        assert_eq!(start, json!({"enabled":false,"print_as_combat_message":true,"print_to_chat":true}));
        page.click_switches(SWITCHES);
        assert_eq!(page.saved(), start);
        for (key, title, _) in SWITCHES {
            page.click_saves(key, key, json!(false));
            page.click_saves(key, key, json!(true));
            assert_eq!(field_label("warrior-scythe-counter", key), *title);
        }
        assert_eq!(page.error(), None);
        // The mod's own On switch is in My Mods.
        assert_eq!(page.missing(|key| SWITCHES.iter().any(|(name, ..)| *name == key)), ["enabled"]);
        page.close()
    }
}
