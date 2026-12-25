use super::*;

pub(super) const CHOICE: &str = "multi_nostrum";
pub(super) const CHOICE_TITLE: &str = "Which Multi-Nostrum";
/// (saved value, name)
const CHOICES: [(&str, &str); 2] = [("power", "Power"), ("crit", "Crit Factor")];

pub(super) const SWITCHES: &[cards::Switch] = &[
    (
        "canephora",
        "Use Strong Canephora Potion",
        "Takes it right after your Multi-Nostrum, in place of the Bravery that comes with it. The potion has to be on your premium item bar.",
    ),
    (
        "dungeon_only",
        "Only in Dungeons",
        "Takes nostrum only in dungeons. It is never taken in battlegrounds.",
    ),
    (
        "civil_unrest",
        "Also in Civil Unrest",
        "Takes nostrum in Civil Unrest too, unless Only in Dungeons is on.",
    ),
    (
        "keep_resurrection_invincibility",
        "Keep Revive Protection",
        "Waits until your protection after a revive is over. A Phoenix buff is always kept, even when this is off.",
    ),
    (
        "hide_message",
        "Hide Nostrum Messages",
        "Hides the game's messages that you used your nostrum or this potion, or can't use it again yet.",
    ),
];

impl SettingsWindow {
    pub(super) fn nostrum_section(&self, on: bool, cx: &mut Context<Self>) -> Vec<gpui::AnyElement> {
        // The mod uses Crit Factor for anything but "power".
        let saved = if self.data[CHOICE] == "power" { "power" } else { "crit" };
        let mut buttons = div().flex().flex_shrink_0().gap(px(7.));
        for (value, name) in CHOICES {
            buttons = buttons.child(self.push_button(
                format!("{CHOICE}.{value}"),
                name.into(),
                saved == value,
                false,
                move |view, cx| {
                    view.persist(CHOICE, Value::String(value.into()), cx);
                },
                cx,
            ));
        }
        let mut cards = vec![
            self.pot_card(false)
                .py(px(12.))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_4()
                        .child(self.pot_text(
                            CHOICE_TITLE,
                            "Used the next time your nostrum is taken. If you don't have the one you chose, the other one is taken.",
                        ))
                        .child(buttons),
                )
                .children(self.pot_note(CHOICE, cx))
                .into_any_element(),
            self.switch_card(self.pot_card(false).py(px(12.)), SWITCHES, cx),
            self.dial_card(
                &camera::NOSTRUM_EVERY,
                "How often it checks your buff. Nostrum is taken again when a minute or less is left.",
                cx,
            )
            .py(px(12.))
            .children(self.pot_note(camera::NOSTRUM_EVERY.key, cx))
            .into_any_element(),
            self.play_card("In the Toolbox chat channel, type \"ten off\" or \"ten on\" to turn it off or on. Type \"ten\" to open this page."),
        ];
        if !on {
            cards.insert(0, self.mod_off("True Everful Nostrum is off. Turn it on in My Mods."));
        }
        cards
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn seconds_are_saved_as_the_whole_thousandths_the_mod_reads() {
        let key = camera::NOSTRUM_EVERY.key;
        assert!(camera::dial("camera-control", key).is_none());
        let dial = camera::dial("true-everful-nostrum", key).unwrap();
        for (typed, saved) in [("1", 1000), (" 2.5 s ", 2500), ("0.5s", 500), ("5", 5000), ("0.7777", 778), ("1.1", 1100)] {
            let value = dial.parse(typed).unwrap();
            assert_eq!(value, json!(saved), "{typed}");
            assert!(value.is_u64(), "{typed}");
        }
        for typed in ["0.49", "5.01", "1000", "-1", "often", "NaN"] {
            assert_eq!(dial.parse(typed), Err("Type a number from 0.5 to 5.".into()), "{typed}");
        }
    }

    #[cfg(feature = "ui-verify")]
    #[test]
    fn clicking_the_page_saves_every_setting() -> anyhow::Result<()> {
        let mut page = page_test::Page::open("true-everful-nostrum", 1400.)?;
        let start = page.saved();
        page.click_switches(SWITCHES);
        assert_eq!(start[CHOICE], "crit");
        page.click_saves("multi_nostrum.power", CHOICE, json!("power"));
        page.click_saves("multi_nostrum.crit", CHOICE, json!("crit"));
        page.click_saves_nothing("multi_nostrum.crit");
        let every = camera::NOSTRUM_EVERY.key;
        page.click_saves("camera.interval.1", every, json!(1500));
        page.click_saves("camera.interval.0", every, json!(1000));
        page.click_saves("camera.interval.3", every, json!(3000));
        page.click_saves("camera.interval.2", every, json!(1000));
        page.click_saves("camera.interval.0", every, json!(500));
        // It can't go lower.
        page.click_saves_nothing("camera.interval.0");
        page.enter(every, "2.25");
        assert_eq!(page.saved()[every], json!(2250));
        page.enter(every, "60");
        assert_eq!(page.saved()[every], json!(2250));
        assert_eq!(page.error().as_deref(), Some("Type a number from 0.5 to 5."));
        page.press_key("escape");
        assert_eq!(page.error(), None);
        // The page covers every setting that does something. The mod's own On switch is in
        // My Mods, and "hide_duration" is only kept: the original never used it either.
        let missing = page.missing(|key| key == every || key == CHOICE || SWITCHES.iter().any(|(name, ..)| *name == key));
        assert_eq!(missing, ["enabled", "hide_duration"]);
        assert_eq!(page.saved()["hide_duration"], start["hide_duration"]);
        page.close()
    }
}
