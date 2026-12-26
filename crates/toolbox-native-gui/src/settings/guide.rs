use super::{cards::Switch, *};
use toolbox_native::guide::menu::{color, dungeons, Action, Voice, COLORS, LANGUAGES, VOLUMES};

pub(super) const SEARCH: &str = "guide.search";
pub(super) const SPEAK: &str = "speech.enabled";

pub(super) const SWITCHES: [Switch; 4] = [
    ("spawnObject", "Markers on the Ground", "Shows where attacks will land and where it is safe to stand."),
    (SPEAK, "Read Messages Aloud", "A voice reads each message, so you can keep your eyes on the boss."),
    ("stream", "Streamer Mode", "Keeps messages and markers off your screen. Messages go to your Toolbox chat channel instead."),
    ("gNotice", "Also Show in Party Chat", "Adds each message to your party chat. Only you can see it."),
];

/// (saved name, button) of what each dungeon can show.
const SHOWN: [(&str, &str); 2] = [("verbose", "Messages"), ("spawnObject", "Markers")];

/// What a button on the page does.
#[derive(Clone)]
enum Press {
    Save(Action),
    Tab(bool),
    Test,
}

/// One line on the Dungeons tab. Dungeons with the same name share a line.
struct Dungeon {
    name: String,
    ids: Vec<String>,
}

pub(super) struct Page {
    dungeons: bool,
    search: String,
    voice: Arc<Voice>,
    pub(super) rows: crate::lazy_row::Rows,
    /// False when Windows has only one voice, so there is nothing to choose.
    both_voices: bool,
}
impl Default for Page {
    fn default() -> Self {
        Self {
            dungeons: false,
            search: String::new(),
            rows: Default::default(),
            voice: Arc::new(Voice::new(!cfg!(test))),
            both_voices: true,
        }
    }
}

pub(super) fn field<'a>(data: &'a Value, key: &str) -> Option<&'a Value> {
    if key == SPEAK { data["speech"].get("enabled") } else { data.get(key) }
}
pub(super) fn switch(key: &str, value: &Value) -> Option<Action> {
    let on = value.as_bool()?;
    let (name, ..) = SWITCHES.into_iter().find(|(name, ..)| *name == key)?;
    Some(if name == SPEAK { Action::Speak(on) } else { Action::Switch(name, on) })
}

/// Dungeons whose name has every typed word, in alphabetical order.
fn listed(data: &Value, search: &str) -> Vec<Dungeon> {
    let search = search.to_lowercase();
    let mut found: Vec<Dungeon> = Vec::new();
    for (id, title) in dungeons() {
        let name = data["dungeons"][id]["name"]
            .as_str()
            // Some saved names have broken letters.
            .filter(|name| !name.trim().is_empty() && !name.contains('Ð'))
            .unwrap_or(title);
        let lower = name.to_lowercase();
        if !search.split_whitespace().all(|word| lower.contains(word)) {
            continue;
        }
        match found.iter_mut().find(|dungeon| dungeon.name == name) {
            Some(dungeon) => dungeon.ids.push(id.into()),
            None => found.push(Dungeon { name: name.into(), ids: vec![id.into()] }),
        }
    }
    found.sort_by_cached_key(|dungeon| dungeon.name.to_lowercase());
    found
}
/// A dungeon that is not saved yet shows everything.
fn shows(data: &Value, dungeon: &Dungeon, key: &str) -> bool {
    dungeon.ids.iter().any(|id| data["dungeons"][id][key].as_bool().unwrap_or(true))
}

impl SettingsWindow {
    #[cfg(feature = "ui-verify")]
    pub(crate) fn preview_guide(&mut self, page: &str, cx: &mut Context<Self>) {
        self.guide.dungeons = page.contains("dungeons");
        if page.contains("search") {
            self.guide.search = "hard".into();
        }
        cx.notify();
    }
    /// Asks Windows which voices it has, without holding up the page.
    pub(super) fn guide_voices(&mut self, cx: &mut Context<Self>) {
        if self.id != "tera-guide" || cfg!(test) {
            return;
        }
        let (voice, data) = (self.guide.voice.clone(), self.data.clone());
        let voices = cx.background_executor().spawn(async move { voice.has_both(&data) });
        cx.spawn(async move |page, cx| {
            let both = voices.await;
            let _ = page.update(cx, |page, cx| {
                page.guide.both_voices = both;
                cx.notify();
            });
        })
        .detach();
    }
    pub(super) fn guide_search(&mut self, text: &str, cx: &mut Context<Self>) {
        if self.guide.search != text {
            self.guide.search = text.into();
            self.scroll.set_offset(gpui::point(px(0.), px(0.)));
            cx.notify();
        }
    }
    fn guide_press(&mut self, key: &str, label: &str, press: &Press, cx: &mut Context<Self>) {
        match press {
            Press::Tab(dungeons) => {
                self.guide.dungeons = *dungeons;
                self.scroll.set_offset(gpui::point(px(0.), px(0.)));
            }
            Press::Test => self.guide.voice.test(&self.data),
            Press::Save(action) => {
                let Some(data) = self.save(key, label, |c| c.guide_action(action), cx) else {
                    return;
                };
                self.data = data;
                if matches!(action, Action::Language(_)) {
                    self.guide_voices(cx);
                }
            }
        }
    }

    fn guide_button(
        &self,
        key: impl Into<String>,
        label: impl Into<String>,
        on: bool,
        press: Press,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let (key, label) = (key.into(), label.into());
        let (at, name) = (key.clone(), label.clone());
        self.push_button(
            key,
            label,
            on,
            false,
            move |view, cx| view.guide_press(&at, &name, &press, cx),
            cx,
        )
    }
    /// A name on the left with its choices next to it.
    fn guide_row(&self, name: &'static str, choices: gpui::Div) -> gpui::Div {
        div()
            .flex()
            .items_center()
            .gap(px(12.))
            .child(div().w(px(76.)).flex_shrink_0().text_sm().font_weight(FontWeight::MEDIUM).child(name))
            .child(choices.flex_1().min_w_0())
    }
    fn guide_switch(&self, key: &'static str, cx: &mut Context<Self>) -> gpui::Div {
        let (_, title, tip) = SWITCHES.into_iter().find(|(name, ..)| *name == key).unwrap();
        let on = field(&self.data, key) == Some(&Value::Bool(true));
        self.switch_row(key, title, tip, on, cx)
    }

    fn guide_settings(&self, cx: &mut Context<Self>) -> Vec<gpui::Div> {
        let data = &self.data;
        let speech = &data["speech"];
        let hidden = data["stream"] == true;
        let hidden_note = || hidden.then(|| self.fps_small("Hidden for now, because Streamer Mode is on."));

        let mut places = self.fps_wrap();
        for (label, chat) in [("On Screen", false), ("In Chat", true)] {
            let press = Press::Save(Action::Switch("lNotice", chat));
            let on = (data["lNotice"] == true) == chat;
            places = places.child(self.guide_button(format!("guide.chat.{chat}"), label, on, press, cx));
        }
        let mut colors = self.fps_wrap();
        for (command, name, shown) in COLORS {
            let on = data["cc"][0] == color(command);
            let press = Press::Save(Action::Color(command));
            colors = colors.child(
                self.guide_button(format!("guide.color.{command}"), name, on, press, cx).child(
                    div()
                        .size(px(12.))
                        .rounded_full()
                        .border_1()
                        .border_color(self.colors.edge())
                        .bg(rgb(shown)),
                ),
            );
        }
        let mut voices = self.fps_wrap();
        for (gender, name) in [("female", "Female"), ("male", "Male")] {
            let on = speech["gender"] == gender;
            let press = Press::Save(Action::Gender(gender));
            voices = voices.child(self.guide_button(format!("guide.voice.{gender}"), name, on, press, cx));
        }
        let mut speeds = self.fps_wrap();
        for speed in 1..=10 {
            let on = speech["rate"].as_f64() == Some(f64::from(speed));
            let press = Press::Save(Action::Speed(speed));
            speeds = speeds.child(self.guide_button(format!("guide.speed.{speed}"), speed.to_string(), on, press, cx));
        }
        let mut volumes = self.fps_wrap();
        for volume in VOLUMES {
            let on = speech["volume"].as_f64() == Some(f64::from(volume));
            let press = Press::Save(Action::Volume(volume));
            volumes = volumes.child(self.guide_button(format!("guide.volume.{volume}"), format!("{volume}%"), on, press, cx));
        }
        let mut languages = self.fps_wrap().flex_shrink_0();
        for (language, name) in LANGUAGES {
            let on = data["language"].as_str().unwrap_or("auto").eq_ignore_ascii_case(language);
            let press = Press::Save(Action::Language(language));
            languages = languages.child(self.guide_button(format!("guide.language.{language}"), name, on, press, cx));
        }
        vec![
            self.fps_card("Messages", "Short warnings that tell you what the boss is about to do.")
                .children(hidden_note())
                .child(self.guide_row("Show", places))
                .child(self.guide_row("Text Color", colors))
                .child(self.guide_switch("gNotice", cx)),
            self.pot_card(false).child(self.guide_switch("spawnObject", cx)).children(hidden_note()),
            self.pot_card(false)
                .gap(px(10.))
                .child(self.guide_switch(SPEAK, cx))
                .when(self.guide.both_voices, |card| card.child(self.guide_row("Voice", voices)))
                .child(self.guide_row("Speed", speeds))
                .child(self.guide_row("Volume", volumes))
                .child(div().flex().items_center().gap(px(10.)).child(
                    self.guide_button("guide.test", "Play a Test", false, Press::Test, cx),
                ).child(self.fps_small("Hear how it will sound."))),
            self.pot_card(false).child(self.guide_switch("stream", cx)),
            self.pot_card(false).child(
                div()
                    .flex()
                    .items_center()
                    .gap_4()
                    .child(self.pot_text("Language", "Automatic uses the language of your game or Windows."))
                    .child(languages),
            ),
        ]
    }
    fn guide_pair(&self, pair: &[Dungeon], cx: &mut Context<Self>) -> gpui::Div {
        let mut row = div().w_full().flex().gap(px(28.));
        for dungeon in pair {
            let mut cell = div().flex_1().flex_basis(px(0.)).min_w_0().flex().items_center().gap(px(7.)).child(
                div().flex_1().min_w_0().text_sm().font_weight(FontWeight::MEDIUM).child(dungeon.name.clone()),
            );
            for (key, label) in SHOWN {
                let on = shows(&self.data, dungeon, key);
                let press = Press::Save(Action::Dungeons(key, dungeon.ids.clone(), !on));
                let button = format!("guide.{key}.{}", dungeon.ids[0]);
                cell = cell.child(self.guide_button(button, label, on, press, cx));
            }
            row = row.child(cell);
        }
        if pair.len() == 1 {
            row = row.child(div().flex_1().flex_basis(px(0.)));
        }
        row
    }
    fn guide_dungeons(&self, cx: &mut Context<Self>) -> Vec<gpui::Div> {
        let found = listed(&self.data, &self.guide.search);
        let mut rows = div().flex().flex_col().gap(px(8.));
        let nothing = found.is_empty();
        let mut found = found.into_iter();
        while let Some(first) = found.next() {
            let pair: Vec<_> = std::iter::once(first).chain(found.next()).collect();
            // The names can wrap, and a lit button is wider.
            let key = pair.iter().fold(String::new(), |key, dungeon| {
                let [messages, markers] = SHOWN.map(|(key, _)| u8::from(shows(&self.data, dungeon, key)));
                key + &dungeon.name + &format!("\n{messages}{markers}\n")
            });
            let view = cx.entity();
            rows = rows.child(self.guide.rows.row(Some(key.into()), move |cx| {
                view.update(cx, |view, cx| view.guide_pair(&pair, cx).into_any_element())
            }));
        }
        let search = self.pot_box(SEARCH.into(), self.guide.search.clone(), "Search by name", 240., false, cx);
        vec![self
            .fps_card(
                "Dungeons",
                "Click to choose what you see in each dungeon. Turning off Messages also turns off the voice there.",
            )
            .when(self.data["spawnObject"] != true, |card| {
                card.child(self.fps_small("Markers are turned off for every dungeon on the Settings tab."))
            })
            .child(search)
            .when(nothing, |card| card.child(self.fps_small("Nothing found. Try part of the name.")))
            .child(rows)]
    }

    pub(super) fn guide_tabs(&self, cx: &mut Context<Self>) -> gpui::Div {
        let mut tabs = self.tab_row();
        for (label, dungeons) in [("Settings", false), ("Dungeons", true)] {
            let key = format!("guide.tab.{label}");
            let open = {
                let key = key.clone();
                move |view: &mut Self, cx: &mut Context<Self>| view.guide_press(&key, label, &Press::Tab(dungeons), cx)
            };
            tabs = tabs.child(self.tab_button(key, label, self.guide.dungeons == dungeons, open, cx));
        }
        tabs
    }
    pub(super) fn guide_section(&self, on: bool, cx: &mut Context<Self>) -> Vec<gpui::AnyElement> {
        let cards = if self.guide.dungeons { self.guide_dungeons(cx) } else { self.guide_settings(cx) };
        (!on).then(|| self.mod_off("TERA Guide is off. Turn it on in My Mods."))
            .into_iter()
            .chain(self.error.is_some().then(|| self.pot_card(false).children(self.pot_note("", cx)).into_any_element()))
            .chain(cards.into_iter().map(IntoElement::into_any_element))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn dungeons_are_listed_once_by_name() {
        let data = json!({"dungeons":{
            "3101":{"name":"Zeta","verbose":false,"spawnObject":true},
            "3102":{"name":"Zeta","verbose":true,"spawnObject":false},
            "9043":{"name":"Wonderholme / Ð—Ð°","verbose":true,"spawnObject":true},
        }});
        let all = listed(&data, "");
        assert!(all.windows(2).all(|pair| pair[0].name.to_lowercase() < pair[1].name.to_lowercase()));
        assert_eq!(all.iter().map(|d| d.ids.len()).sum::<usize>(), dungeons().count());
        let zeta = listed(&data, " zet ");
        assert_eq!(zeta.len(), 1);
        assert_eq!(zeta[0].ids, ["3101", "3102"]);
        assert!(shows(&data, &zeta[0], "verbose") && shows(&data, &zeta[0], "spawnObject"));
        assert!(!listed(&data, "wonderholme")[0].name.contains('Ð'));
        assert_eq!(listed(&data, "hard ruinous").len(), 1);
        assert!(listed(&data, "nothing like this").is_empty());
    }

    #[cfg(feature = "ui-verify")]
    #[test]
    fn clicking_the_page_saves_like_the_game_menu() -> anyhow::Result<()> {
        use toolbox_native::guide::menu::apply;
        // Tall enough to reach every button without scrolling.
        let mut page = page_test::Page::open("tera-guide", 3000.)?;
        let press = |page: &mut page_test::Page, key: &str, action: Action| {
            page.click_changes(key, |saved| apply(saved, &action).unwrap());
        };
        for (key, ..) in SWITCHES {
            for _ in 0..2 {
                let on = field(&page.saved(), key) == Some(&json!(true));
                press(&mut page, key, switch(key, &json!(!on)).unwrap());
            }
        }
        for chat in [true, false] {
            press(&mut page, &format!("guide.chat.{chat}"), Action::Switch("lNotice", chat));
        }
        for (command, ..) in COLORS.into_iter().filter(|(c, ..)| *c != "cy").chain([COLORS[2]]) {
            press(&mut page, &format!("guide.color.{command}"), Action::Color(command));
        }
        for gender in ["male", "female"] {
            press(&mut page, &format!("guide.voice.{gender}"), Action::Gender(gender));
        }
        for speed in (1..=10).rev() {
            press(&mut page, &format!("guide.speed.{speed}"), Action::Speed(speed));
        }
        for volume in VOLUMES {
            press(&mut page, &format!("guide.volume.{volume}"), Action::Volume(volume));
        }
        for language in ["en", "ru", "auto"] {
            press(&mut page, &format!("guide.language.{language}"), Action::Language(language));
        }
        page.click_saves_nothing("guide.test");

        page.click_saves_nothing("guide.tab.Dungeons");
        let all = listed(&page.saved(), "");
        // Every dungeon has its two buttons. Press the first, the last and the ones that share a name.
        for (at, dungeon) in all.iter().enumerate() {
            for key in ["verbose", "spawnObject"] {
                let button = format!("guide.{key}.{}", dungeon.ids[0]);
                assert!(page.shows(&button), "{button}");
                if at == 0 || at + 1 == all.len() || dungeon.ids.len() > 1 {
                    press(&mut page, &button, Action::Dungeons(key, dungeon.ids.clone(), false));
                }
            }
        }
        assert!(all.iter().any(|dungeon| dungeon.ids.len() > 1), "Some dungeons share a name");
        page.click_saves_nothing(SEARCH);
        page.type_text("manglemire");
        // The keyboard presses it exactly once too.
        press(&mut page, "guide.verbose.9070", Action::Dungeons("verbose", vec!["9070".into()], false));
        page.press_key("space");
        assert_eq!(page.saved()["dungeons"]["9070"]["verbose"], true);
        assert!(!page.shows("guide.verbose.3101"), "The search narrows the list");
        assert_eq!(page.error(), None);
        page.close()
    }

    /// The buttons of the dungeons, where a window that fits them all has them.
    #[cfg(feature = "ui-verify")]
    fn everything(page: &mut page_test::Page, width: f32, scale: f32) -> Vec<(String, gpui::Bounds<gpui::Pixels>)> {
        page.resize(width, 9000., scale);
        page.scroll_to(0.);
        let keys: Vec<_> = listed(&page.saved(), "")
            .iter()
            .flat_map(|dungeon| SHOWN.map(|(key, _)| format!("guide.{key}.{}", dungeon.ids[0])))
            .collect();
        let bounds = page.all_bounds(keys.iter().map(String::as_str));
        keys.into_iter().zip(bounds).map(|(key, bounds)| (key, bounds.unwrap())).collect()
    }

    #[cfg(feature = "ui-verify")]
    #[test]
    fn a_scrolled_list_builds_only_what_shows_and_puts_it_in_the_same_place() -> anyhow::Result<()> {
        let mut page = page_test::Page::open("tera-guide", 900.)?;
        page.click_saves_nothing("guide.tab.Dungeons");
        for (width, scale) in [(1295., 1.), (700., 1.), (1295., 1.25), (700., 1.5)] {
            let all = everything(&mut page, width, scale);
            let search = page.bounds(SEARCH);
            page.resize(width, 900., scale);
            assert_eq!(page.bounds(SEARCH), search, "The rest of the page stays where it is");
            let end = page.scroll_to(0.);
            assert!(end > 900., "{end}");
            for y in [0., 37., 500., 1234., end - 1., end] {
                page.scroll_to(y);
                let mut shown = 0;
                let drawn = page.all_bounds(all.iter().map(|(key, _)| key.as_str()));
                for ((key, full), now) in all.iter().zip(drawn) {
                    let top = f32::from(full.top()) - y;
                    if (260.0..850.).contains(&top) {
                        let now = now.unwrap_or_else(|| panic!("{key} is missing at {y}"));
                        assert_eq!((now.size, now.left()), (full.size, full.left()), "{key}");
                        assert!((f32::from(now.top()) - top).abs() < 1., "{key} {now:?} {top}");
                        shown += 1;
                    } else if !(-60.0..1000.).contains(&top) {
                        assert_eq!(now, None, "{key} is not needed at {y}");
                    }
                }
                assert!(shown > 10, "{shown}");
            }
            assert_eq!(page.scroll_to(0.), end, "The page is as long as before");
        }
        page.close()
    }

    #[cfg(feature = "ui-verify")]
    #[test]
    fn the_button_with_the_focus_keeps_it_while_scrolled_away() -> anyhow::Result<()> {
        let mut page = page_test::Page::open("tera-guide", 900.)?;
        page.click_saves_nothing("guide.tab.Dungeons");
        let all = listed(&page.saved(), "");
        let id = all[2].ids[0].clone();
        let (button, other) = (format!("guide.verbose.{id}"), format!("guide.verbose.{}", all[8].ids[0]));
        page.click(&button);
        let clicked = page.saved()["dungeons"][&id]["verbose"].clone();
        let end = page.scroll_to(0.);
        page.scroll_to(end);
        assert!(page.shows(&button) && !page.shows(&other), "Only the button with the focus is kept");
        page.press_key("space");
        assert_ne!(page.saved()["dungeons"][&id]["verbose"], clicked, "Space still presses it");
        page.press_key("space");
        assert_eq!(page.saved()["dungeons"][&id]["verbose"], clicked);
        page.close()
    }
}
