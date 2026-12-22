use super::*;
use toolbox_native::frontend::{WatchEdit, BROKER_STATS};

fn key(id: u32, part: &str) -> String {
    format!("broker.{id}.{part}")
}

/// One watched item, as the page shows it.
struct Item<'a> {
    id: u32,
    name: &'a str,
    /// Its broker search was saved in game, so it can be looked for.
    ready: bool,
    /// The support option it must have, and the stats that count.
    wanted: Option<(&'a str, Vec<&'a str>)>,
}

fn items(data: &Value) -> Vec<Item<'_>> {
    data["watches"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|watch| {
            let rules = &watch["rules"];
            Some(Item {
                id: watch["id"].as_u64()?.try_into().ok()?,
                name: watch["name"].as_str()?,
                ready: watch["query"].is_object(),
                wanted: rules["supportName"].as_str().map(|name| {
                    let stats = rules["allowedStats"].as_array().into_iter().flatten();
                    (name, stats.filter_map(Value::as_str).collect())
                }),
            })
        })
        .collect()
}

impl SettingsWindow {
    fn broker_button(&self, id: u32, label: &str, on: bool, edit: WatchEdit, cx: &mut Context<Self>) -> gpui::Stateful<gpui::Div> {
        let at = key(id, label);
        self.push_button(
            at.clone(),
            label.into(),
            on,
            false,
            move |view, cx| {
                if let Some(data) = view.save(&at, "Watched Items", |c| c.edit_watch(id, &edit), cx) {
                    view.data = data;
                }
            },
            cx,
        )
    }

    fn broker_item(&self, item: Item<'_>, cx: &mut Context<Self>) -> gpui::Div {
        let p = self.colors;
        let id = item.id;
        let small = |text: String| div().text_sm().text_color(rgb(p.muted)).child(text);
        let number = format!("Item {id}");
        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .pt(px(9.))
            .border_t_1()
            .border_color(p.line())
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(item.name.to_owned()),
                    )
                    // The game may not know the name yet. Then it is the number already.
                    .when(item.name != number, |row| row.child(small(number)))
                    .child(
                        div()
                            .text_sm()
                            .text_color(rgb(if item.ready { p.accent } else { p.muted }))
                            .child(if item.ready { "Ready" } else { "Not ready yet" }),
                    )
                    .child(self.broker_button(id, "Remove", false, WatchEdit::Remove, cx)),
            )
            .when(!item.ready, |row| {
                row.child(small(format!(
                    "To finish, type \"bw watch {id}\" in the Toolbox chat channel, then do steps 2 and 3 below."
                )))
            })
            .when_some(item.wanted, |row, (option, picked)| {
                let mut stats = div().flex().flex_wrap().gap(px(7.));
                for stat in BROKER_STATS {
                    let on = picked.contains(&stat);
                    stats = stats.child(self.broker_button(id, stat, on, WatchEdit::Stat(stat.into()), cx));
                }
                row.child(small(format!(
                    "Only tells you about ones with {option}. Both support rolls must be stats you pick here:"
                )))
                .child(stats)
            })
            .children(self.pot_note(&key(id, ""), cx))
    }

    pub(super) fn broker_section(&self, on: bool, by_chat: bool, cx: &mut Context<Self>) -> Vec<gpui::AnyElement> {
        let muted = self.colors.muted;
        let note = |text: &'static str| div().text_sm().text_color(rgb(muted)).child(text);
        let items = items(&self.data);
        let mut watched = self.pot_card(!items.is_empty()).child(self.pot_text(
            "Watched Items",
            "When one is for sale, you get its price and seller in the Toolbox chat channel, and the game flashes in your taskbar.",
        ));
        if items.is_empty() {
            watched = watched.child(note("Nothing here yet. Add your first item with the steps below."));
        }
        for item in items {
            watched = watched.child(self.broker_item(item, cx));
        }
        let mut steps = self.pot_card(false).child(self.pot_text(
            "Add an Item",
            "Do this in game with Broker Watcher turned on, once for each item. Playing on another server? Do it again there.",
        ));
        for (step, text) in [
            ("1", "In the Toolbox chat channel, type \"bw watch\" and a space, Shift + left-click the item, then press Enter. Know its item number? You can type that instead."),
            ("2", "Open the Trade Broker and search for that item."),
            ("3", "Type \"bw confirm\" in the Toolbox chat channel, then close the broker."),
        ] {
            steps = steps.child(
                div()
                    .flex()
                    .gap(px(10.))
                    .text_sm()
                    .child(div().w(px(10.)).flex_shrink_0().font_weight(FontWeight::SEMIBOLD).text_color(rgb(self.colors.accent)).child(step))
                    .child(div().flex_1().min_w_0().child(text)),
            );
        }
        let mut cards = vec![
            watched.into_any_element(),
            steps.into_any_element(),
            self.dial_card(
                &camera::BROKER_EVERY,
                "How long to wait before looking again. It also waits while your broker is open. To look right now, type \"bw scan\".",
                cx,
            )
            .children(self.pot_note(camera::BROKER_EVERY.key, cx))
            .into_any_element(),
        ];
        if !on {
            cards.insert(0, self.mod_off(if by_chat {
                "Broker Watcher is off. To turn it on, type \"bw on\" in the Toolbox chat channel, or stop Toolbox and use My Mods."
            } else {
                "Broker Watcher is off. Turn it on in My Mods."
            }));
        }
        cards
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn list() -> Value {
        json!({"enabled":true,"intervalSeconds":60,"watches":[
            {"id":981035,"name":"Occult Mahtnan Shuriken (Mythical)",
             "rules":{"supportPassivityId":5160089,"supportName":"Storm Suppressor V","rollCount":2,
                      "allowedStats":["Magic Piercing","Magic Amplification"]},
             "query":{"packet":"BAAAAA==","scope":"gf/500/eur/376012"}},
            {"id":981068,"name":"Item 981068"},
        ]})
    }

    #[test]
    fn saved_items_become_rows() {
        let data = list();
        let rows = items(&data);
        assert_eq!((rows[0].id, rows[0].name, rows[0].ready), (981035, "Occult Mahtnan Shuriken (Mythical)", true));
        assert_eq!(rows[0].wanted, Some(("Storm Suppressor V", vec!["Magic Piercing", "Magic Amplification"])));
        assert_eq!((rows[1].id, rows[1].ready, rows[1].wanted.is_none()), (981068, false, true));
        assert!(items(&json!({"watches":[]})).is_empty());
        assert!(camera::dial("camera-control", "intervalSeconds").is_none());
        let dial = camera::dial("broker-watcher", "intervalSeconds").unwrap();
        assert_eq!(dial.parse("90s"), Ok(json!(90)));
        for bad in ["9", "3601", "soon"] {
            assert!(dial.parse(bad).is_err(), "{bad}");
        }
    }

    #[cfg(feature = "ui-verify")]
    #[test]
    fn clicking_the_page_saves_the_watch_list() -> anyhow::Result<()> {
        let mut page = page_test::Page::open_with("broker-watcher", "settings.json", 1200., |file| {
            Ok(std::fs::write(file, list().to_string())?)
        })?;
        let stats = |page: &page_test::Page, at: usize| page.saved()["watches"][at]["rules"]["allowedStats"].clone();

        // Every stat can be picked and dropped, and nothing else in the file moves.
        let before = page.saved();
        for stat in BROKER_STATS {
            let had = stats(&page, 0).as_array().unwrap().contains(&json!(stat));
            for has in [!had, had] {
                page.click(&key(981035, stat));
                assert_eq!(stats(&page, 0).as_array().unwrap().contains(&json!(stat)), has, "{stat}");
            }
        }
        assert_eq!(stats(&page, 0), json!(["Magic Amplification", "Magic Piercing"]));
        let mut expected = before.clone();
        expected["watches"][0]["rules"]["allowedStats"] = stats(&page, 0);
        assert_eq!(page.saved(), expected);
        // The last stat stays, because then nothing could ever match.
        page.click(&key(981035, "Magic Piercing"));
        page.click(&key(981035, "Magic Amplification"));
        assert_eq!(stats(&page, 0), json!(["Magic Amplification"]));
        assert_eq!(page.error().as_deref(), Some("Pick at least one stat."));

        for (part, seconds) in [(0, 50), (1, 60), (2, 30), (4, 300), (3, 60)] {
            page.click(&format!("camera.intervalSeconds.{part}"));
            assert_eq!(page.saved()["intervalSeconds"], seconds, "button {part}");
        }
        page.enter("intervalSeconds", "5");
        assert_eq!(page.saved()["intervalSeconds"], 60, "Too short is refused");
        page.press_key("escape");
        page.enter("intervalSeconds", "120");
        assert_eq!(page.saved()["intervalSeconds"], 120);

        page.click(&key(981068, "Remove"));
        assert_eq!(page.saved()["watches"].as_array().unwrap().len(), 1);
        assert_eq!(page.saved()["watches"][0]["query"], before["watches"][0]["query"], "The saved search stays");
        page.click(&key(981035, "Remove"));
        assert_eq!(page.saved(), json!({"enabled":true,"intervalSeconds":120,"watches":[]}));
        assert_eq!(page.error(), None);
        page.close()
    }
}
