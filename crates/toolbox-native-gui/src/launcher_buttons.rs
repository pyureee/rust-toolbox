/// Presses the buttons of the launcher by their names on the screen, at the size the window
/// opens with and at its smallest one.
#[cfg(test)]
mod button_tests {
    use super::*;
    use gpui::{point, size, Modifiers, Pixels, Point, TestAppContext, VisualTestContext, WindowHandle};
    use serde_json::json;

    struct Screen {
        root: std::path::PathBuf,
        window: WindowHandle<Launcher>,
        view: VisualTestContext,
        app: TestAppContext,
    }
    impl Screen {
        /// The launcher with every mod of a release in its list, but no files of theirs.
        fn open(name: &str, width: f32, height: f32) -> Self {
            let root = Self::folder(name);
            let packaged = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../release/defaults");
            std::fs::create_dir_all(root.join("modules")).unwrap();
            for name in ["profile.json", "camera-control.json", "module-catalog.json", "desktop-ui.json"] {
                std::fs::copy(packaged.join(name), root.join(name)).unwrap();
            }
            for id in ["dynamic-day", "camera-control", "macro-maker"] {
                std::fs::create_dir(root.join("modules").join(id)).unwrap();
            }
            Self::show(root, width, height)
        }
        /// The launcher with a few mods, which can start.
        fn demo(name: &str, width: f32, height: f32) -> Self {
            let root = Self::folder(name);
            toolbox_native::profile::init_demo(&root).unwrap();
            Self::show(root, width, height)
        }
        fn folder(name: &str) -> std::path::PathBuf {
            let root = std::env::temp_dir().join(format!("toolbox-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&root);
            root
        }
        fn show(root: std::path::PathBuf, width: f32, height: f32) -> Self {
            let controller = Controller::open(&root).unwrap();
            let app = TestAppContext::single();
            let window = app
                .update(|cx| {
                    let bounds = gpui::Bounds { origin: point(px(0.), px(0.)), size: size(px(width), px(height)) };
                    let options = gpui::WindowOptions {
                        window_bounds: Some(gpui::WindowBounds::Windowed(bounds)),
                        ..Default::default()
                    };
                    cx.open_window(options, |window, cx| {
                        let view = cx.new(|cx| Launcher::new(controller, true, cx));
                        view.read(cx).focus.clone().focus(window, cx);
                        view
                    })
                })
                .unwrap();
            let view = VisualTestContext::from_window(window.into(), &app);
            let mut screen = Self { root, window, view, app };
            screen.settle();
            screen
        }
        fn settle(&mut self) {
            self.view.run_until_parked();
            self.view.executor().advance_clock(Duration::from_millis(1100));
            self.view.run_until_parked();
            self.view.update(|window, cx| {
                let _ = window.draw(cx);
            });
        }
        fn read<T>(&mut self, read: impl FnOnce(&Launcher) -> T) -> T {
            self.window.update(&mut self.view.cx, |view, _, _| read(view)).unwrap()
        }
        fn change<T>(&mut self, change: impl FnOnce(&mut Launcher, &mut Window, &mut Context<Launcher>) -> T) -> T {
            let result = self
                .window
                .update(&mut self.view.cx, |view, window, cx| {
                    cx.notify();
                    change(view, window, cx)
                })
                .unwrap();
            self.settle();
            result
        }
        fn place(&mut self, name: &str) -> Option<gpui::Bounds<Pixels>> {
            // The test window asks for names that live as long as the program.
            self.view.debug_bounds(Box::leak(name.to_owned().into_boxed_str()))
        }
        fn at(&mut self, name: &str) -> gpui::Bounds<Pixels> {
            self.place(name).unwrap_or_else(|| panic!("{name} is not on the page"))
        }
        fn click(&mut self, name: &str) {
            let place = self.at(name).center();
            self.click_at(place);
        }
        fn click_at(&mut self, place: Point<Pixels>) {
            let area = self.view.update(|window, _| window.viewport_size());
            assert!(place.x < area.width && place.y < area.height && place.y > px(0.), "{place:?} is outside the window");
            self.view.simulate_click(place, Modifiers::default());
            self.settle();
        }
        fn keys(&mut self, keys: &'static str) {
            for key in keys.split(' ') {
                let keystroke = gpui::Keystroke::parse(key).unwrap();
                self.view.simulate_event(KeyDownEvent { keystroke: keystroke.clone(), is_held: false, prefer_character_input: false });
                self.view.simulate_event(gpui::KeyUpEvent { keystroke });
                self.settle();
            }
        }
        fn type_into(&mut self, field: impl FnOnce(&Launcher) -> Entity<text_field::TextField>, text: &str) {
            let text = text.to_owned();
            self.change(|view, _, cx| {
                field(view).update(cx, |field, cx| {
                    field.set_text(text.clone(), cx);
                    cx.emit(text_field::TextEvent::Changed(text));
                })
            });
        }
        fn note(&mut self, level: &'static str, text: &str) {
            self.change(|view, _, _| view.controller.lock().unwrap().note(level, text));
        }
        fn close(mut self) {
            self.window.update(&mut self.view.cx, |_, window, _| window.remove_window()).unwrap();
            self.view.run_until_parked();
            // The launcher's own timers notice that it is gone, and let go of the profile.
            self.view.executor().advance_clock(Duration::from_secs(2));
            self.view.run_until_parked();
            drop(self.view);
            drop(self.app);
            std::fs::remove_dir_all(self.root).unwrap();
        }
    }

    #[test]
    fn the_sidebar_and_the_top_row_work_at_every_size() {
        for (width, height) in [(1295., 708.), (900., 600.)] {
            let mut screen = Screen::demo("buttons-frame", width, height);
            for (name, tab) in [("nav-mods", Tab::Mods), ("nav-store", Tab::Store), ("nav-settings", Tab::Settings), ("nav-log", Tab::Logs)] {
                screen.click(name);
                assert!(screen.read(|view| view.tab == tab), "{name} at {width}");
            }
            assert!(!screen.read(|view| view.state.dark_mode));
            screen.click("toggle-dark-mode");
            assert!(screen.read(|view| view.state.dark_mode));
            let saved: serde_json::Value =
                serde_json::from_str(&std::fs::read_to_string(screen.root.join("desktop-ui.json")).unwrap()).unwrap();
            assert_eq!(saved["darkMode"], true);
            screen.click("toggle-dark-mode");
            assert!(!screen.read(|view| view.state.dark_mode));

            // A mod's settings get a page in the top row.
            screen.change(|view, _, cx| view.mod_settings("dynamic-day", cx));
            assert!(screen.read(|view| view.tab == Tab::ModSettings));
            screen.click("nav-log");
            screen.click("active-mod-settings");
            assert!(screen.read(|view| view.tab == Tab::ModSettings), "The page is still there");
            // Nothing in the row touches its neighbor, or leaves the window.
            let row = [
                "nav-mods", "nav-store", "nav-log", "nav-settings", "active-mod-settings",
                "toggle-dark-mode", "minimize-launcher", "maximize-launcher", "close-launcher",
            ];
            let places = row.map(|name| screen.at(name));
            assert!(places.windows(2).all(|two| two[0].right() <= two[1].left()), "{width}: {places:?}");
            assert!(places[8].right() <= px(width));
            screen.click("close-mod-settings");
            assert!(screen.read(|view| view.tab == Tab::Mods && view.mod_settings_tab.is_none()));
            screen.change(|view, _, cx| view.mod_settings("dynamic-day", cx));
            screen.click("back-to-mods");
            assert!(screen.read(|view| view.tab == Tab::Mods && view.mod_settings_tab.is_none()));

            screen.click("start-stop");
            assert!(screen.read(|view| view.state.engine.is_some() && view.tab == Tab::Logs), "Start shows the log");
            screen.click("start-stop");
            screen.settle();
            assert!(screen.read(|view| view.state.engine.is_none()));
            screen.click("close-launcher");
            assert!(screen.read(|view| view.closing));
            screen.close();
        }
    }

    #[test]
    fn my_mods_shows_one_mod_and_does_what_its_buttons_say() {
        for (width, height) in [(1295., 1000.), (900., 1000.)] {
            let mut screen = Screen::open("buttons-mods", width, height);
            #[cfg(feature = "shinra-preview")]
            {
                let (start, meter) = (screen.at("start-stop"), screen.at("start-shinra"));
                assert!(start.bottom() <= meter.top() && meter.bottom() <= px(height));
            }
            screen.click("nav-mods");
            let beside = width > 1200.;
            let first = screen.read(|view| view.filtered()[0].id.clone());
            assert_eq!(screen.place("close-inspector").is_some(), beside, "Only a wide window shows the first mod by itself");

            // Pressing a row shows it, closing goes back to the list.
            screen.type_into(|view| view.filter.clone(), "camera");
            assert_eq!(screen.read(|view| view.filtered().len()), 1);
            screen.click("expand-camera-control");
            assert_eq!(screen.read(|view| view.expanded_mod.clone()).as_deref(), Some("camera-control"));
            screen.click("close-inspector");
            assert!(screen.place("close-inspector").is_none());
            screen.click("expand-camera-control");
            screen.click("settings-camera-control");
            assert!(screen.read(|view| view.mod_settings_tab.as_ref().is_some_and(|page| page.id == "camera-control")));
            screen.click("back-to-mods");
            assert_eq!(screen.read(|view| view.expanded_mod.clone()).as_deref(), Some("camera-control"), "It is still picked");
            screen.keys("escape");
            assert_eq!(screen.read(|view| view.filter_text.clone()), "", "Escape first ends the search");
            screen.keys("escape");
            assert!(screen.read(|view| view.expanded_mod.is_none()), "then closes the panel");

            // A core mod can't be switched off or removed. Pressing its switch tells why.
            screen.type_into(|view| view.filter.clone(), "library");
            screen.click("toggle-library");
            assert!(screen.read(|view| view.expanded_mod.as_deref() == Some("library")
                && view.state.modules.iter().any(|module| module.id == "library" && module.enabled)));
            screen.click("remove-library");
            assert!(screen.read(|view| view.state.modules.iter().any(|module| module.id == "library")));

            // Remove, and get it back.
            screen.type_into(|view| view.filter.clone(), "camera");
            screen.click("expand-camera-control");
            screen.click("remove-camera-control");
            assert!(screen.read(|view| view.state.modules.iter().all(|module| module.id != "camera-control")));
            screen.click("undo-mod");
            assert!(screen.read(|view| view.state.modules.iter().any(|module| module.id == "camera-control")));

            screen.type_into(|view| view.filter.clone(), "no mod is called this");
            screen.click("clear-mod-search");
            assert_eq!(screen.read(|view| view.filtered()[0].id.clone()), first);
            screen.keys("/");
            screen.view.simulate_input("wine");
            screen.settle();
            assert_eq!(screen.read(|view| view.filter_text.clone()), "wine", "A slash goes to the search box");
            screen.close();
        }
    }

    #[test]
    fn get_mods_filters_and_offers_everything() {
        for (width, height) in [(1295., 708.), (900., 600.)] {
            let mut screen = Screen::open("buttons-store", width, height);
            // Installed status depends on the optional files and plugins on disk.
            // Give the filter test a stable mix, independent of other plugin tests.
            screen.change(|view, _, cx| view.verification_page("store:mixed", cx));
            screen.click("nav-mods");
            screen.click("nav-store");
            let shown = |screen: &mut Screen| screen.read(|view| view.offers_shown().len());
            let all = shown(&mut screen);
            let installed = screen.read(|view| view.state.offers.iter().filter(|offer| offer.installed).count());
            assert_eq!(installed, 2);
            assert!(all > installed);
            screen.click("store-filter-installed");
            assert_eq!(shown(&mut screen), installed);
            assert!(screen.place("get-all-mods").is_none(), "Nothing to add on this list");
            screen.click("store-filter-not-installed");
            assert_eq!(shown(&mut screen), all - installed);
            screen.at("get-all-mods");
            screen.type_into(|view| view.filter.clone(), "no mod is called this");
            screen.click("clear-store-search");
            assert_eq!(shown(&mut screen), all, "It also shows every mod again");
            assert!(screen.read(|view| view.store_filter == StoreFilter::All));
            screen.close();
        }
    }

    #[test]
    fn packet_logger_controls_work_at_both_sizes() {
        for (width, height) in [(1295., 708.), (900., 600.)] {
            let mut screen = Screen::open("buttons-packet-logger", width, height);
            screen.change(|view, _, cx| view.verification_page("packet-logger", cx));
            for (button, expected) in [
                ("logger-copy-hex", "1c00a5f3"),
                ("logger-copy-data", "120000"),
                ("logger-copy-definition", "gameId"),
            ] {
                screen.click(button);
                let text = screen.app.read_from_clipboard().and_then(|item| item.text()).unwrap_or_default();
                assert!(text.contains(expected), "{button} at {width}: {text}");
            }
            screen.click("logger-hex-tool");
            screen.click("logger-compact");
            assert!(screen.place("logger-copy-hex").is_none());
            screen.click("logger-compact");
            screen.at("logger-copy-hex");
            screen.click("back-from-logger");
            assert!(!screen.read(|view| view.show_logger));
            screen.close();
        }
    }

    #[test]
    fn the_log_finds_filters_copies_and_clears() {
        let mut screen = Screen::open("buttons-log", 1295., 708.);
        for (level, text) in [
            ("INFO", "[06:00:02] [proxy] Connected to TERA"),
            ("WARN", "[mods] A mod is off"),
            ("ERR", "[mods] A mod failed"),
            ("INFO", "[proxy] Отключено [снова]"),
        ] {
            screen.note(level, text);
        }
        let shown = |screen: &mut Screen| screen.read(|view| view.visible_log_len(&view.state.logs));
        let all = shown(&mut screen);
        for (name, left) in [("log-level-warnings", 1), ("log-level-errors", 1), ("log-level-info", all - 2), ("log-level-all", all)] {
            screen.click(name);
            assert_eq!(shown(&mut screen), left, "{name}");
        }
        screen.click("copy-log");
        let copied = |screen: &Screen| screen.app.read_from_clipboard().and_then(|item| item.text()).unwrap_or_default();
        assert!(copied(&screen).contains("[ERR] [mods] A mod failed") && copied(&screen).lines().count() == all);

        screen.type_into(|view| view.log_search.clone(), "mods");
        let found = screen.read(|view| (view.log_matches.len(), view.current_match));
        assert_eq!(found, (2, Some(0)));
        screen.click("log-next-match");
        assert_eq!(screen.read(|view| view.current_match), Some(1));
        screen.click("log-next-match");
        assert_eq!(screen.read(|view| view.current_match), Some(0), "It goes around");
        screen.click("log-previous-match");
        assert_eq!(screen.read(|view| view.current_match), Some(1));
        screen.click("log-latest");
        assert!(screen.read(|view| view.follow_logs));
        screen.click("clear-logs");
        assert!(screen.read(|view| view.state.logs.is_empty() && !view.search_visible && view.log_query.is_empty()));
        screen.close();
    }

    #[test]
    fn settings_are_saved_by_every_control() {
        let mut screen = Screen::open("buttons-settings", 1295., 1300.);
        screen.click("nav-settings");
        let saved = |screen: &Screen| -> serde_json::Value {
            serde_json::from_slice(&std::fs::read(screen.root.join("desktop-ui.json")).unwrap()).unwrap()
        };
        // The slider follows a press, a drag and the arrow keys.
        let slider = screen.read(|view| view.slider_bounds).unwrap();
        let at = |part: f32| point(slider.left() + slider.size.width * part, slider.center().y);
        screen.click_at(at(0.66));
        assert_eq!(saved(&screen)["transparency"], 66);
        screen.view.simulate_mouse_down(at(0.66), MouseButton::Left, Modifiers::default());
        screen.view.simulate_mouse_move(at(0.25), MouseButton::Left, Modifiers::default());
        assert_eq!(screen.read(|view| (view.preview_transparency, view.state.transparency)), (Some(25), 66));
        screen.view.simulate_mouse_up(at(0.25), MouseButton::Left, Modifiers::default());
        screen.settle();
        assert_eq!(saved(&screen)["transparency"], 25);
        screen.keys("right");
        assert_eq!(saved(&screen)["transparency"], 26);

        screen.type_into(|view| view.colors[0].clone(), "#E0E5EF");
        assert_eq!(saved(&screen)["themeColor"], "#E0E5EF");
        assert_eq!(screen.change(|view, _, cx| view.colors[1].read(cx).text.clone()), "224", "R follows HEX");
        screen.click("reset-appearance");
        assert_eq!((&saved(&screen)["themeColor"], &saved(&screen)["transparency"]), (&json!("#333230"), &json!(0)));

        // The switch and the text beside it both change the setting, once.
        let switches = |screen: &mut Screen| {
            screen.read(|view| {
                let state = &view.state;
                [view.fast_connect.enabled, state.clean_start, state.minimize_on_close, state.auto_updates_off]
            })
        };
        for (index, id) in ["fast-connect-toggle", "clean-start", "minimize-on-close", "turn-off-auto-updates"].into_iter().enumerate() {
            let before = switches(&mut screen);
            let mut changed = before;
            changed[index] = !changed[index];
            screen.click(id);
            assert_eq!(switches(&mut screen), changed, "{id}");
            let row = screen.at(&format!("{id}-row"));
            screen.click_at(point(row.left() + px(8.), row.center().y));
            assert_eq!(switches(&mut screen), before, "The text of {id}");
        }

        screen.type_into(|view| view.fast_connect_text.clone(), "45");
        screen.click("fast-connect-save");
        assert_eq!(screen.read(|view| view.fast_connect.target_rtt_ms), 45);
        screen.click("fast-connect-auto");
        assert_eq!(screen.read(|view| view.fast_connect.target_rtt_ms), 0);
        screen.type_into(|view| view.fast_connect_text.clone(), "");
        screen.click("fast-connect-target");
        let typing = screen.change(|view, window, cx| view.fast_connect_text.read(cx).focus.is_focused(window));
        assert!(typing, "An empty target asks for a number");
        for name in ["theme-color-picker", "show-toolbox-folder", "check-for-updates"] {
            screen.at(name);
        }
        // Everything an update can be doing, and the buttons that go with it.
        let release = sample_release();
        let offer = |download| UpdateStatus::Available {
            latest: release.latest.clone(), page: release.page.clone(), notes: release.notes.clone(), download,
        };
        for (status, buttons) in [
            (UpdateStatus::Checking, &[][..]),
            (UpdateStatus::UpToDate, &["check-for-updates"][..]),
            (offer(Some(release.clone())), &["about-release-notes", "about-download"][..]),
            (offer(None), &["about-release-notes", "about-open-release"][..]),
            (UpdateStatus::Downloading { latest: "0.2.0".into(), transfer: store::sample_transfer() }, &["about-progress"][..]),
            (UpdateStatus::Ready { version: "0.2.0".into() }, &[][..]),
            (UpdateStatus::Failed("No connection".into()), &["check-for-updates"][..]),
        ] {
            screen.change(|view, _, _| view.update_status = status);
            for name in buttons {
                screen.at(name);
            }
        }
        screen.close();
    }

    #[test]
    fn dynamic_day_works_by_mouse_and_keyboard() {
        let mut screen = Screen::open("buttons-day", 1295., 1000.);
        let day = |screen: &mut Screen| screen.read(|view| view.controller.lock().unwrap().read_dynamic_day().unwrap());
        screen.change(|view, _, cx| {
            view.change_day(json!({"enabled":false,"useWeather":false,"timeType":"local","staticTime":"night"}), cx)
        });
        screen.change(|view, _, cx| view.mod_settings("macro-maker", cx));
        screen.change(|view, _, cx| view.mod_settings("dynamic-day", cx));
        assert!(screen.read(|view| view.mod_settings_tab.as_ref().is_some_and(|page| page.id == "dynamic-day")), "One page for all mods");
        screen.click("day-effect");
        assert_eq!(day(&mut screen)["enabled"], true);

        screen.change(|view, window, cx| view.day_focus[0].focus(window, cx));
        let focused = |screen: &mut Screen, index: usize| screen.change(move |view, window, _| view.day_focus[index].is_focused(window));
        screen.keys("tab");
        assert!(focused(&mut screen, 1), "From the switch to the picked mode");
        screen.keys("down");
        assert!(focused(&mut screen, 2) && day(&mut screen)["timeType"] == "static", "Arrows pick the other mode");
        screen.keys("tab");
        assert!(focused(&mut screen, 4), "Then to the times of day");
        screen.click("morning");
        assert_eq!(day(&mut screen)["staticTime"], "morning");
        screen.click("day-random");
        assert!(day(&mut screen)["timeType"] == "static" && screen.read(|view| view.day_error.is_none()), "Random needs the game");
        // What a successful Random leaves behind. One press on a mode ends it.
        screen.change(|view, _, _| view.day_data.as_mut().unwrap()["randomActive"] = json!(true));
        screen.click("day-static");
        assert!(day(&mut screen)["staticTime"] == "morning" && screen.read(|view| view.day_data.as_ref().unwrap()["randomActive"] != true));
        screen.click("day-local");
        assert_eq!(day(&mut screen)["timeType"], "local");
        screen.click("day-use-weather");
        assert_eq!(day(&mut screen)["useWeather"], true);
        screen.change(|view, window, cx| view.day_focus[0].focus(window, cx));
        screen.keys("space");
        let left = day(&mut screen);
        assert!(left["enabled"] == false && left["staticTime"] == "morning", "Off keeps the rest: {left}");
        screen.close();
    }

    #[test]
    fn shortcuts_do_what_they_did() {
        let mut screen = Screen::demo("buttons-keys", 1295., 708.);
        screen.keys("ctrl-s");
        assert!(screen.read(|view| view.state.engine.is_some()));
        screen.keys("ctrl-s");
        screen.settle();
        assert!(screen.read(|view| view.state.engine.is_none()));
        screen.change(|view, _, cx| view.mod_settings("dynamic-day", cx));
        screen.keys("ctrl-w");
        assert!(screen.read(|view| view.mod_settings_tab.is_none() && view.tab == Tab::Mods));
        // The keyboard goes through the buttons in the order they stand in.
        screen.click("nav-log");
        screen.keys("space");
        assert!(screen.read(|view| view.state.engine.is_none()), "Nothing is picked yet");
        screen.keys("tab enter");
        assert!(screen.read(|view| view.state.engine.is_some()), "The first one is Start");
        screen.keys("space");
        screen.settle();
        assert!(screen.read(|view| view.state.engine.is_none()));
        for tab in [Tab::Mods, Tab::Store, Tab::Logs, Tab::Settings] {
            screen.keys("tab enter");
            assert!(screen.read(|view| view.tab == tab));
        }
        screen.keys("shift-tab enter");
        assert!(screen.read(|view| view.tab == Tab::Logs));
        screen.keys("ctrl-q");
        assert!(screen.read(|view| view.closing));
        screen.close();
    }
}
