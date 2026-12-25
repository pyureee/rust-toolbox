use super::*;

pub(super) const SWITCHES: &[cards::Switch] = &[
    ("nova", "Nova", "Auto cast Ice Lances when Nova is cast."),
    ("fireblast", "Fireblast", "Auto cast Ice Lances when Fireblast is cast."),
    ("arcane", "Arcane Pulse", "Auto cast Ice Lances when Arcane Pulse is cast."),
    ("hailstorm", "Hailstorm", "Auto cast Ice Lances when Hailstorm is cast."),
    ("fusion", "Fusion", "Auto cast Ice Lances when Fusion is cast."),
];

impl SettingsWindow {
    pub(super) fn auto_ice_lances_section(
        &self,
        on: bool,
        cx: &mut Context<Self>,
    ) -> Vec<gpui::AnyElement> {
        let mut cards = Vec::new();
        if !on {
            cards.push(self.mod_off("Salchy Auto Ice Lances is off. Turn it on in My Mods."));
        }
        cards.push(self.switch_card(self.fps_card("Trigger Skills", ""), SWITCHES, cx));
        cards.push(
            self.dial_card(
                &camera::LANCES_DISTANCE,
                "How far forward (or toward the tracked boss) Ice Lances are aimed.",
                cx,
            )
            .py(px(12.))
            .children(self.pot_note(camera::LANCES_DISTANCE.key, cx))
            .into_any_element(),
        );
        cards.push(self.play_card(
            "In the Toolbox chat channel, type \"al\" to turn it on or off, or \"alui\" to open this page.",
        ));
        cards
    }
}

#[cfg(all(test, feature = "ui-verify"))]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn clicking_the_page_saves_every_setting() -> anyhow::Result<()> {
        let mut page = page_test::Page::open("auto-ice-lances", 1400.)?;
        let start = page.saved();
        assert_eq!(
            start,
            json!({
                "enabled": true,
                "nova": true,
                "fireblast": true,
                "arcane": true,
                "hailstorm": true,
                "fusion": true,
                "distance": 1000
            })
        );
        page.click_switches(SWITCHES);
        assert_eq!(page.saved(), start);
        for (key, title, _) in SWITCHES {
            page.click_saves(key, key, json!(false));
            page.click_saves(key, key, json!(true));
            assert_eq!(field_label("auto-ice-lances", key), *title);
        }
        let dist = camera::LANCES_DISTANCE.key;
        page.enter(dist, "750");
        assert_eq!(page.saved()[dist], json!(750));
        assert_eq!(page.error(), None);
        assert_eq!(
            page.missing(|key| key == dist || SWITCHES.iter().any(|(name, ..)| *name == key)),
            ["enabled"]
        );
        page.close()
    }
}
