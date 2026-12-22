use super::*;
use toolbox_native::translate::LANGUAGES;

const FROM: &str = "sourceLang";
const TO: &str = "targetLang";
const SEND: &str = "sendMode";
const SEND_TO: &str = "sendLang";
/// Only for chat you read: the language of each message is found automatically.
const AUTO: &str = "auto";

pub(super) fn saved_label(key: &str) -> Option<&'static str> {
    Some(match key {
        FROM | TO => "Chat You Read",
        SEND | SEND_TO => "Chat You Send",
        _ => return None,
    })
}

/// What can be picked for one setting, as (code, name) in alphabetical order.
fn choices(key: &str) -> impl Iterator<Item = (&'static str, &'static str)> {
    let auto = (key == FROM).then_some((AUTO, "Automatic"));
    auto.into_iter().chain(LANGUAGES.iter().copied())
}

/// The name of a saved language. Anything unknown is shown as it was saved.
fn name(code: &str) -> &str {
    choices(FROM).find(|(known, _)| *known == code).map_or(code, |(_, name)| name)
}

impl SettingsWindow {
    #[cfg(feature = "ui-verify")]
    pub(crate) fn preview_languages(&mut self, menu: &str, cx: &mut Context<Self>) {
        self.language_menu = [FROM, TO, SEND_TO].into_iter().find(|key| *key == menu);
        cx.notify();
    }

    /// A button with the chosen language. It opens the list below it.
    fn language_button(
        &self,
        label: &'static str,
        key: &'static str,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let open = self.language_menu == Some(key);
        let focus = self.focus.get(key).cloned();
        div()
            .flex()
            .items_center()
            .gap(px(9.))
            .child(div().text_sm().child(label))
            .child(
                self.push_button(
                    key.into(),
                    name(self.data[key].as_str().unwrap_or_default()).to_owned(),
                    open,
                    false,
                    move |view, _| {
                        view.language_menu = (view.language_menu != Some(key)).then_some(key);
                    },
                    cx,
                )
                .min_w(px(170.))
                .justify_between()
                .when_some(focus, |button, focus| {
                    button.track_focus(&focus.tab_index(0).tab_stop(true))
                })
                .child(div().text_size(px(10.)).child(if open { "▲" } else { "▼" })),
            )
    }

    /// The open list, if it belongs to one of these settings.
    fn language_list(&self, keys: &[&'static str], cx: &mut Context<Self>) -> Option<gpui::Div> {
        let key = self.language_menu.filter(|key| keys.contains(key))?;
        let mut list = self.fps_wrap();
        for (code, name) in choices(key) {
            list = list.child(self.push_button(
                format!("{key}.{code}"),
                name.to_owned(),
                self.data[key] == code,
                false,
                move |view, cx| {
                    if view.persist(key, Value::String(code.into()), cx) {
                        view.language_menu = None;
                        view.restore_focus = Some(key.into());
                    }
                },
                cx,
            ));
        }
        Some(
            div()
                .flex()
                .flex_col()
                .gap(px(7.))
                .child(list)
                .when(key != FROM, |list| {
                    list.child(self.fps_small("Some languages may not show correctly in game."))
                }),
        )
    }

    pub(super) fn translate_section(
        &self,
        on: bool,
        cx: &mut Context<Self>,
    ) -> Vec<gpui::AnyElement> {
        let row = || div().flex().flex_wrap().items_center().gap_x(px(22.)).gap_y(px(8.));
        let sending = self.data[SEND] == true;
        let mut cards = vec![
            self.fps_card(
                "Chat You Read",
                "Messages from other players get a second line in your language. Keep \"Automatic\" unless everyone you chat with uses the same language.",
            )
            .child(
                row()
                    .child(self.language_button("From", FROM, cx))
                    .child(self.language_button("To", TO, cx)),
            )
            .children(self.language_list(&[FROM, TO], cx))
            .children([FROM, TO].into_iter().filter_map(|key| self.pot_note(key, cx)))
            .into_any_element(),
            self.pot_card(sending)
                .gap(px(10.))
                .py(px(12.))
                .child(self.switch_row(
                    SEND,
                    "Chat You Send",
                    "What you type is translated before other players see it. If that fails, your own words are sent.",
                    sending,
                    cx,
                ))
                .child(row().child(self.language_button("To", SEND_TO, cx)))
                .children(self.language_list(&[SEND_TO], cx))
                .children([SEND, SEND_TO].into_iter().filter_map(|key| self.pot_note(key, cx)))
                .into_any_element(),
            self.play_card("In the Toolbox chat channel, type \"translate\" to turn Translate Chat on or off. Type \"translate send\" to turn only \"Chat You Send\" on or off."),
        ];
        if !on {
            cards.insert(0, self.mod_off("Translate Chat is off. Turn it on in My Mods."));
        }
        cards
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn languages_are_listed_by_name() {
        assert_eq!(name("zh-TW"), "Chinese (Traditional)");
        assert_eq!(name(AUTO), "Automatic");
        // Chat can save this one. It is shown as it is.
        assert_eq!(name("any"), "any");
        let [from, to, send_to] = [FROM, TO, SEND_TO].map(|key| choices(key).map(|(code, _)| code).collect::<Vec<_>>());
        assert_eq!(from[..2], [AUTO, "af"]);
        assert_eq!(from[1..], to);
        assert_eq!(to, send_to);
        assert_eq!(to.len(), 64);
        let mut names: Vec<_> = to.iter().map(|code| name(code)).collect();
        assert!(names.is_sorted());
        names.dedup();
        assert_eq!(names.len(), 64);
    }

    #[cfg(feature = "ui-verify")]
    #[test]
    fn clicking_the_page_saves_every_setting() -> anyhow::Result<()> {
        use serde_json::json;
        let mut page = page_test::Page::open("translate-chat", 1400.)?;
        let start = page.saved();
        page.click_saves(SEND, SEND, json!(true));
        page.click_saves(SEND, SEND, json!(false));
        for (key, last) in [(FROM, AUTO), (TO, "en"), (SEND_TO, "en")] {
            for code in ["ko", last] {
                page.click(key);
                assert!(page.shows(&format!("{key}.yi")), "{key} opened");
                page.click_saves(&format!("{key}.{code}"), key, json!(code));
                assert!(!page.shows(&format!("{key}.yi")), "{key} closed");
            }
            page.click(key);
            assert_eq!(page.shows(&format!("{key}.{AUTO}")), key == FROM);
            // Picking the same language again only closes the list.
            page.click(&format!("{key}.{last}"));
            assert!(!page.shows(&format!("{key}.yi")));
            // The keyboard is back on the button, and presses it once.
            for open in [true, false] {
                page.press_key("space");
                assert_eq!(page.shows(&format!("{key}.yi")), open);
            }
        }
        // Opening one list closes the other, and the button closes its own.
        page.click(FROM);
        page.click(SEND_TO);
        assert!(!page.shows("sourceLang.yi") && page.shows("sendLang.yi"));
        page.click(SEND_TO);
        assert!(!page.shows("sendLang.yi"));
        assert_eq!(page.saved(), start);
        assert_eq!(page.error(), None);
        // The page covers every setting. The mod's own On switch is in My Mods.
        assert_eq!(page.missing(|key| [FROM, TO, SEND, SEND_TO].contains(&key)), ["enabled"]);
        page.close()
    }
}
