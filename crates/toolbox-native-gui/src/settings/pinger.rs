use super::*;

pub(super) const SWITCHES: &[cards::Switch] = &[(
    "reportAfterBoss",
    "Report Network Quality After Every Boss Fight",
    "When a boss fight ends, you see in chat how good your connection was for the whole fight.",
)];
/// Matches how the mod rates a connection.
const RATINGS: [(&str, &str, u32); 4] = [
    ("Excellent", "5 ms or less", 0x00ff00),
    ("Very good", "6 to 10 ms", 0xccff33),
    ("Good", "11 to 15 ms", 0xffff00),
    ("Bad", "16 ms or more", 0xff0000),
];

impl SettingsWindow {
    pub(super) fn pinger_section(&self, on: bool, by_chat: bool, cx: &mut Context<Self>) -> Vec<gpui::AnyElement> {
        let p = self.colors;
        let mut cards = Vec::new();
        if !on {
            cards.push(self.mod_off(if by_chat {
                "Pinger is off. Type \"pinger\" in the Toolbox chat channel to turn it on."
            } else {
                "Pinger is off. Turn it on in My Mods."
            }));
        }
        cards.push(self.switch_card(self.pot_card(false).py(px(12.)), SWITCHES, cx));
        let mut example = div()
            .flex()
            .flex_wrap()
            .gap(px(5.))
            .px(px(10.))
            .py(px(6.))
            .rounded(px(7.))
            .bg(p.pick(gpui::rgba(0x0b0d12d0), rgb(cards::GAME)))
            .text_sm();
        for (text, color) in [
            ("Boss fight (4 min 12 sec):", 0xffffff),
            ("average ping 48 ms,", 0xffffff),
            ("average jitter", 0xffffff),
            ("3 ms,", 0x00ff00),
            ("no ping spikes.", 0xffffff),
            ("Connection:", 0xffffff),
            ("Excellent", 0x00ff00),
        ] {
            example = example.child(div().text_color(rgb(color)).child(text));
        }
        cards.push(
            self.fps_card("What You Will See", "It also works when you wipe. Fights under 10 seconds are skipped.")
                .child(example)
                .into_any_element(),
        );
        let mut ratings = div().flex().flex_wrap().gap(px(8.));
        for (name, jitter, color) in RATINGS {
            ratings = ratings.child(
                div()
                    .w(px(150.))
                    .px(px(12.))
                    .py(px(8.))
                    .rounded(px(8.))
                    // These colors are for the dark chat of the game.
                    .bg(p.pick(tint(p.ink, 0x06), rgb(cards::GAME).into()))
                    .child(div().text_sm().font_weight(FontWeight::SEMIBOLD).text_color(rgb(color)).child(name))
                    .child(self.fps_small(jitter).when(p.slate, |tip| tip.text_color(rgb(0xd6d8dd)))),
            );
        }
        cards.push(
            self.fps_card("How It Is Rated", "By jitter: how much your ping jumps around. A high ping is fine, as long as it stays steady.")
                .child(ratings)
                .into_any_element(),
        );
        cards.push(self.play_card("In the Toolbox chat channel, type \"pinger report\" to see how the last 5 minutes were."));
        cards
    }
}

#[cfg(all(test, feature = "ui-verify"))]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn the_switch_starts_off_and_is_saved_in_an_older_file() -> anyhow::Result<()> {
        let mut page = page_test::Page::open_with("pinger.js", "config.json", 1200., |file| {
            Ok(std::fs::write(file, br#"{"enabled":true}"#)?)
        })?;
        let key = SWITCHES[0].0;
        page.click(key);
        assert_eq!(page.saved(), json!({"enabled":true, key:true}));
        page.click_switches(SWITCHES);
        page.click_saves(key, key, json!(false));
        assert_eq!(field_label("pinger.js", key), SWITCHES[0].1);
        assert_eq!(page.error(), None);
        // The mod's own On switch is in My Mods.
        assert_eq!(page.missing(|name| name == key), ["enabled"]);
        page.close()
    }
}
