use super::*;

pub(super) const SWITCHES: &[cards::Switch] = &[
    (
        "advancedCooldowns",
        "On-Time Cooldowns",
        "Cooldowns end a little sooner on your screen, to make up for your ping.",
    ),
    (
        "advancedNpcsAttacks",
        "On-Time Monster Attacks",
        "Monsters attack and turn a little faster on your screen, to make up for your ping.",
    ),
    (
        "advancedProjectiles",
        "On-Time Projectiles",
        "Other players' arrows and shots fly a little faster, to make up for your ping.",
    ),
    (
        "notifications",
        "Missing Buff Reminders",
        "Tells you in chat when you are missing a buff in a dungeon fight, such as nostrum.",
    ),
];

impl SettingsWindow {
    pub(super) fn ngsp_section(
        &self,
        on: bool,
        by_chat: bool,
        ping_remover: bool,
        cx: &mut Context<Self>,
    ) -> Vec<gpui::AnyElement> {
        let mut cards = vec![
            self.switch_card(self.pot_card(false).py(px(12.)), SWITCHES, cx),
            self.dial_card(
                &camera::SERVER_WAIT,
                "If the server doesn't confirm your skill in this time, it stops on your screen. Go higher if your skills get cut off. More time is added for your ping automatically.",
                cx,
            )
            .py(px(12.))
            .children(self.pot_note(camera::SERVER_WAIT.key, cx))
            .into_any_element(),
            self.play_card("In the Toolbox chat channel, type \"ngsp off\" or \"ngsp on\" to turn NGSP off or on. Type \"ngsp ping\" to see your ping."),
        ];
        if !on {
            cards.insert(0, self.mod_off(if by_chat {
                "NGSP is off. To turn it on, type \"ngsp on\" in the Toolbox chat channel, or stop Toolbox and use My Mods."
            } else if ping_remover {
                "NGSP is off. It can't be on together with Ping-Remover. Turn NGSP on in My Mods, and Ping-Remover turns off by itself. Emulator Swapper can do this for you."
            } else {
                "NGSP is off. Turn it on in My Mods."
            }));
        }
        cards
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn the_wait_is_saved_as_a_whole_number_the_mod_accepts() {
        let key = camera::SERVER_WAIT.key;
        assert!(camera::dial("camera-control", key).is_none());
        let dial = camera::dial("ngsp_100", key).unwrap();
        for (typed, saved) in [("250", 250), (" 300 ms ", 300), ("300ms", 300), ("250.6", 251), ("50", 50), ("2000", 2000)] {
            let value = dial.parse(typed).unwrap();
            assert_eq!(value, json!(saved), "{typed}");
            assert!(value.is_u64(), "{typed}");
        }
        for typed in ["49", "2001", "-1", "fast", "NaN"] {
            assert!(dial.parse(typed).is_err(), "{typed}");
        }
    }

    #[cfg(feature = "ui-verify")]
    #[test]
    fn clicking_the_page_saves_every_setting() -> anyhow::Result<()> {
        let mut page = page_test::Page::open("ngsp_100", 1400.)?;
        page.click_switches(SWITCHES);
        // The last switch has the keyboard now. Each press flips it once.
        let last = SWITCHES.last().unwrap().0;
        let on = page.saved()[last] == true;
        for on in [!on, on] {
            page.press_key("space");
            assert_eq!(page.saved()[last], on);
        }
        let wait = camera::SERVER_WAIT.key;
        page.click_saves("camera.serverTimeout.1", wait, json!(200));
        page.press_key("enter");
        assert_eq!(page.saved()[wait], json!(250), "One step for each press");
        page.click_saves("camera.serverTimeout.0", wait, json!(200));
        page.click_saves("camera.serverTimeout.0", wait, json!(150));
        page.click_saves("camera.serverTimeout.3", wait, json!(300));
        page.click_saves("camera.serverTimeout.2", wait, json!(150));
        page.enter(wait, "225");
        assert_eq!(page.saved()[wait], json!(225));
        page.enter(wait, "5000");
        assert_eq!(page.saved()[wait], json!(225));
        assert_eq!(page.error().as_deref(), Some("Type a number from 50 to 2000."));
        page.press_key("escape");
        assert_eq!(page.error(), None);
        // The page covers every setting. The mod's own On switch is in My Mods.
        let missing = page.missing(|key| key == wait || SWITCHES.iter().any(|(name, ..)| *name == key));
        assert_eq!(missing, ["enabled"]);
        page.close()
    }
}
