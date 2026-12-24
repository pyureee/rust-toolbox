use super::*;
use std::time::SystemTime;
use toolbox_native::edge_ui;

pub(super) const PICTURE: &str = "laurel";
pub(super) const PICTURE_TITLE: &str = "Picture";
const PLACE: &str = "windowPos";
const PLACE_TITLE: &str = "Position";
/// The one the player makes.
const OWN: &str = "custom";
const CHOICES: [(&str, &str); 7] = [
    ("champ", "Champion"),
    ("diamond", "Diamond"),
    ("gold", "Gold"),
    ("silver", "Silver"),
    ("bronze", "Bronze"),
    (OWN, "Your Own"),
    ("none", "No Picture"),
];

/// The pictures to choose from, and when each was saved.
#[derive(Default)]
pub(super) struct Page(Vec<(Option<SystemTime>, Option<Arc<gpui::Image>>)>);
impl Page {
    /// Reads the pictures again that the player changed.
    pub(super) fn look(&mut self, folder: &std::path::Path) {
        self.0.resize_with(CHOICES.len(), Default::default);
        for ((name, _), (date, picture)) in CHOICES.iter().zip(&mut self.0) {
            let now = edge_ui::picture_date(folder, name);
            if picture.is_none() || *date != now {
                *date = now;
                *picture = edge_ui::picture(folder, name)
                    .map(|bytes| Arc::new(gpui::Image::from_bytes(gpui::ImageFormat::Png, bytes)));
            }
        }
    }
}
pub(super) fn saved_label(key: &str) -> Option<&'static str> {
    match key {
        PICTURE => Some(PICTURE_TITLE),
        PLACE => Some(PLACE_TITLE),
        _ => None,
    }
}

impl SettingsWindow {
    pub(super) fn edge_section(&self, on: bool, cx: &mut Context<Self>) -> Vec<gpui::AnyElement> {
        let mut cards = Vec::new();
        if !on {
            cards.push(self.mod_off("Warrior Edge UI is off. Turn it on in My Mods."));
        }
        let mut choices = div().flex().flex_wrap().gap(px(10.));
        for ((name, title), (_, picture)) in CHOICES.iter().zip(&self.edge.0) {
            choices = choices.child(self.edge_choice(name, title, picture.clone(), cx));
        }
        cards.push(
            self.pot_card(false)
                .py(px(12.))
                .child(self.pot_text(PICTURE_TITLE, "The frame around your edge number."))
                .child(choices)
                .children(self.pot_note(PICTURE, cx))
                .into_any_element(),
        );
        cards.push(
            self.edge_row(
                "Use Your Own Picture",
                "Save a see-through PNG in this folder as \"custom.png\", then choose Your Own above.",
                self.push_button("edge.folder".into(), "Open Folder".into(), false, false, |view, cx| view.edge_folder(cx), cx),
            ),
        );
        cards.push(
            self.dial_card(&camera::EDGE_SIZE, "How big the edge window is.", cx)
                .children(self.pot_note(camera::EDGE_SIZE.key, cx))
                .into_any_element(),
        );
        cards.push(self.edge_row(
            PLACE_TITLE,
            "Drag the edge window in game to move it. Can't find it? Bring it back to the middle of your main screen.",
            self.push_button("edge.middle".into(), "Move to Middle".into(), false, false, |view, cx| view.edge_middle(cx), cx),
        ));
        cards.extend(self.pot_note(PLACE, cx));
        cards.push(self.play_card(
            "The window opens when you log in on a Warrior. If you closed it, type \"edgeui\" in the Toolbox chat channel.",
        ));
        cards
    }
    fn edge_row(&self, title: &'static str, tip: &'static str, button: impl IntoElement) -> gpui::AnyElement {
        self.pot_card(false)
            .py(px(12.))
            .child(div().flex().items_center().gap_4().child(self.pot_text(title, tip)).child(button))
            .into_any_element()
    }
    fn edge_choice(
        &self,
        name: &'static str,
        title: &'static str,
        picture: Option<Arc<gpui::Image>>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let p = self.colors;
        let on = self.data[PICTURE] == name;
        let key = format!("edge.{name}");
        let choose = move |view: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
            if view.finish_or_refocus(window, cx) {
                view.persist(PICTURE, Value::String(name.into()), cx);
                cx.notify();
            }
        };
        let choice = div()
            .debug_selector(|| key.clone())
            .id(SharedString::from(key))
            .flex()
            .flex_col()
            .items_center()
            .gap(px(6.))
            .p(px(8.))
            .rounded(px(10.))
            .border_1()
            .border_color(if on { tint(p.accent, 0xa8) } else { p.edge() })
            .bg(if on { tint(p.accent, 0x30) } else { tint(p.ink, 0x06) })
            .tab_index(0)
            .cursor_pointer()
            .hover(move |s| s.bg(tint(p.accent, 0x24)))
            .focus_visible(move |s| s.border_color(rgb(p.accent)))
            .child(
                div()
                    .relative()
                    .flex()
                    .items_center()
                    .justify_center()
                    .size(px(104.))
                    .rounded(px(8.))
                    .bg(rgb(0x20242c))
                    .child(div().text_size(px(24.)).text_color(rgb(0xb5ead7)).child("5"))
                    .children(picture.map(|picture| {
                        gpui::img(picture).absolute().inset_0().size_full().object_fit(gpui::ObjectFit::Contain)
                    })),
            )
            .child(div().text_sm().when(on, |text| text.font_weight(FontWeight::SEMIBOLD)).child(title));
        cards::on_press(choice, choose, cx)
    }
    pub(super) fn edge_look(&mut self) {
        let folder = self.edge_pictures();
        self.edge.look(&folder);
    }
    fn edge_pictures(&self) -> std::path::PathBuf {
        edge_ui::picture_folder(&self.controller.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).module_settings_dir())
    }
    fn edge_folder(&mut self, cx: &mut Context<Self>) {
        cx.reveal_path(&edge_ui::explain_pictures(&self.edge_pictures()));
    }
    fn edge_middle(&mut self, cx: &mut Context<Self>) {
        let scale = self.data[camera::EDGE_SIZE.key].as_f64().unwrap_or(0.75);
        let (x, y) = crate::overlay::middle(((182. * scale) as i32, (178. * scale) as i32));
        self.persist(PLACE, serde_json::json!([x, y]), cx);
    }
}

#[cfg(all(test, feature = "ui-verify"))]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn clicking_the_page_saves_every_setting() -> anyhow::Result<()> {
        let mut page = page_test::Page::open(edge_ui::ID, 1400.)?;
        assert_eq!(page.saved()[PICTURE], OWN);
        for (name, _) in CHOICES {
            let click = format!("edge.{name}");
            if page.saved()[PICTURE] != name {
                page.click_saves(&click, PICTURE, json!(name));
            }
            page.click_saves_nothing(&click);
        }
        for (button, size) in [(0, 0.7), (1, 0.75), (2, 0.5), (4, 1.), (3, 0.75)] {
            page.click_saves(&format!("camera.scale.{button}"), "scale", if size == 1. { json!(1) } else { json!(size) });
        }
        page.enter("scale", "120");
        assert_eq!(page.saved()["scale"], json!(1.2));
        page.enter("scale", "0");
        assert!(page.error().is_some());
        page.press_key("escape");
        assert_eq!(page.saved()["scale"], json!(1.2));
        page.enter("scale", "150%");
        assert_eq!((page.saved()["scale"].clone(), page.error()), (json!(1.5), None));

        page.click("edge.middle");
        let place = page.saved()[PLACE].clone();
        assert_ne!(place, json!([448, 956]));
        assert!(place[0].as_i64().unwrap() > 0 && place[1].as_i64().unwrap() > 0, "{place}");
        assert!(page.shows("edge.folder"));
        assert!(page.missing(|key| [PICTURE, PLACE, "scale"].contains(&key)).is_empty());
        page.close()
    }

    #[test]
    fn a_new_picture_shows_without_opening_the_page_again() {
        let folder = std::env::temp_dir().join(format!("toolbox-edge-page-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let own = CHOICES.iter().position(|(name, _)| *name == OWN).unwrap();
        let mut page = Page::default();
        page.look(&folder);
        let shipped = page.0[own].1.clone().unwrap();
        page.look(&folder);
        assert!(Arc::ptr_eq(&shipped, page.0[own].1.as_ref().unwrap()));
        std::fs::write(folder.join("custom.png"), edge_ui::picture(&folder, "gold").unwrap()).unwrap();
        page.look(&folder);
        assert_ne!(shipped.bytes(), page.0[own].1.as_ref().unwrap().bytes());
        std::fs::remove_dir_all(folder).unwrap();
    }
}
