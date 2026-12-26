use super::*;
use toolbox_native::emulator_swapper::{picked, CLASSES, ID, NGSP, PING_REMOVER};

const SAVED: &str = "classes";
const EMULATORS: [(&str, &str); 2] = [(PING_REMOVER, "Ping Remover"), (NGSP, "NGSP")];

fn name(emulator: &str) -> &'static str {
    if emulator == NGSP { "NGSP" } else { "Ping Remover" }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum EmulatorStatus {
    Ready,
    MissingFiles,
    Removed,
}

impl SettingsWindow {
    /// The class that is being set.
    fn swap_class(&self) -> &'static str {
        let selected = self.selected_class.as_deref();
        CLASSES.into_iter().find(|class| Some(*class) == selected).unwrap_or(CLASSES[0])
    }
    fn pick_emulator(&mut self, class: &'static str, emulator: &'static str, cx: &mut Context<Self>) {
        if self.data[SAVED][class] == emulator {
            return;
        }
        let mut classes = self.data[SAVED].clone();
        classes[class] = emulator.into();
        let label = format!("{} uses {}", fps::title(class), name(emulator));
        if let Some(data) = self.save(SAVED, &label, |c| c.set_setting(ID, SAVED, classes), cx) {
            self.data = data;
        }
    }

    /// `status` tells whether each emulator is ready, missing its downloaded files, or removed from My Mods.
    pub(super) fn swapper_section(
        &self,
        on: bool,
        status: impl Fn(&str) -> EmulatorStatus,
        cx: &mut Context<Self>,
    ) -> Vec<gpui::AnyElement> {
        let p = self.colors;
        let chosen = self.swap_class();
        let mut classes = self.fps_wrap();
        for class in CLASSES {
            let emulator = picked(&self.data, class);
            classes = classes.child(
                self.push_button(
                    format!("swapper.{class}"),
                    fps::title(class),
                    class == chosen,
                    false,
                    move |view, _| view.selected_class = Some(class.into()),
                    cx,
                )
                .w(px(146.))
                .h(px(p.pick(48., 54.)))
                .rounded(px(p.pick(8., 13.)))
                .flex_col()
                .items_start()
                .justify_center()
                .gap(px(1.))
                .child(
                    div()
                        .small(p)
                        .font_weight(FontWeight::NORMAL)
                        .text_color(rgb(if emulator == NGSP { p.accent } else { p.muted }))
                        .child(name(emulator)),
                ),
            );
        }
        let current = picked(&self.data, chosen);
        let mut choices = self.fps_wrap();
        for (emulator, label) in EMULATORS {
            choices = choices.child(
                self.push_button(
                    format!("swapper.use.{emulator}"),
                    label.into(),
                    emulator == current,
                    status(emulator) == EmulatorStatus::Removed,
                    move |view, cx| view.pick_emulator(chosen, emulator, cx),
                    cx,
                )
                .h(px(40.))
                .min_w(px(146.))
                .justify_center(),
            );
        }
        let mut cards = vec![
            self.fps_card(
                "Pick a Class",
                "Under each class is the emulator it uses. Classes you don't set use Ping Remover.",
            )
            .child(classes)
            .into_any_element(),
            self.pot_card(true)
                .gap(px(10.))
                .py(px(12.))
                .child(
                    div()
                        .text_size(px(p.pick(16., 17.)))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(format!("Emulator for {}", fps::title(chosen))),
                )
                .child(choices)
                .children(self.pot_note(SAVED, cx))
                .into_any_element(),
            self.fps_card(
                "When It Swaps",
                "Each time you log in to a character. If you change the class you are playing now, go back to character selection and log in again.",
            )
            .child(self.fps_small("My Mods shows which emulator is on."))
            .into_any_element(),
        ];
        let missing_files: Vec<_> = EMULATORS
            .into_iter()
            .filter(|(emulator, _)| status(emulator) == EmulatorStatus::MissingFiles)
            .map(|(_, label)| label)
            .collect();
        if !missing_files.is_empty() {
            let notice = match missing_files.as_slice() {
                ["Ping Remover", "NGSP"] => {
                    "Ping Remover and NGSP are missing their files, so they can't be swapped in yet. Press Install on them in My Mods."
                }
                ["NGSP"] => {
                    "NGSP is missing its files, so it can't be swapped in yet. Press Install on it in My Mods."
                }
                _ => {
                    "Ping Remover is missing its files, so it can't be swapped in yet. Press Install on it in My Mods."
                }
            };
            cards.insert(
                0,
                div()
                    .debug_selector(|| "swapper.missing-files".into())
                    .child(self.mod_off(notice))
                    .into_any_element(),
            );
        }
        if let Some((_, missing)) = EMULATORS
            .into_iter()
            .find(|(emulator, _)| status(emulator) == EmulatorStatus::Removed)
        {
            cards.insert(0, self.mod_off(if missing == "NGSP" {
                "NGSP was removed from My Mods, so it can't be used."
            } else {
                "Ping Remover was removed from My Mods, so it can't be used."
            }));
        }
        if !on {
            cards.insert(0, self.mod_off("Emulator Swapper is off. Turn it on in My Mods."));
        }
        cards
    }
}

#[cfg(all(test, feature = "ui-verify"))]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn every_class_can_get_either_emulator() -> anyhow::Result<()> {
        let mut page = page_test::Page::open(ID, 1400.)?;
        assert_eq!(page.saved(), json!({"enabled":false,"classes":{}}));
        // Every class starts on Ping Remover. Looking at a class saves nothing.
        for class in CLASSES {
            assert_eq!(picked(&page.saved(), class), PING_REMOVER);
            page.click_saves_nothing(&format!("swapper.{class}"));
        }
        for class in CLASSES {
            page.click(&format!("swapper.{class}"));
            page.click_changes(&format!("swapper.use.{NGSP}"), |saved| saved[SAVED][class] = json!(NGSP));
        }
        // Setting one back leaves the others alone. Pressing the same one again does nothing.
        page.click("swapper.archer");
        page.click_changes(&format!("swapper.use.{PING_REMOVER}"), |saved| {
            saved[SAVED]["archer"] = json!(PING_REMOVER);
        });
        page.click_saves_nothing(&format!("swapper.use.{PING_REMOVER}"));
        for class in CLASSES {
            assert_eq!(picked(&page.saved(), class), if class == "archer" { PING_REMOVER } else { NGSP });
        }
        assert_eq!(page.error(), None);
        // The page covers every setting. The mod's own On switch is in My Mods.
        assert_eq!(page.missing(|key| key == SAVED), ["enabled"]);
        page.close()
    }

    #[test]
    fn warns_when_an_installed_emulator_is_missing_files() -> anyhow::Result<()> {
        // Default test profile includes both emulators without their DLLs on disk.
        let mut page = page_test::Page::open(ID, 1400.)?;
        assert!(page.shows("swapper.missing-files"));
        page.close()
    }
}
