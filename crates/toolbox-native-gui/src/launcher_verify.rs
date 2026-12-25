// Checks of the launcher in a window that is never shown.
#[cfg(test)]
fn verify_settings_switch(view: &mut Launcher, cx: &mut Context<Launcher>) -> anyhow::Result<()> {
    use anyhow::ensure;
    view.tab = Tab::Mods;
    view.mod_settings("macro-maker", cx);
    let editor = view.mod_settings_tab.as_ref()
        .filter(|page| page.id == "macro-maker")
        .and_then(|page| page.editor.clone())
        .ok_or_else(|| anyhow::anyhow!("Macro Maker did not replace the previous settings page"))?;
    view.tab = Tab::Mods;
    view.mod_settings("macro-maker", cx);
    ensure!(view.tab == Tab::ModSettings && view.mod_settings_tab.as_ref()
        .is_some_and(|page| page.editor.as_ref() == Some(&editor)), "Same editor was recreated");
    view.tab = Tab::Mods;
    view.mod_settings("auto-boss-cards", cx);
    ensure!(view.tab == Tab::ModSettings && view.mod_settings_tab.as_ref()
        .is_some_and(|page| page.id == "auto-boss-cards" && page.editor.is_some()),
        "Auto Boss Cards did not replace Macro Maker");
    view.mod_settings("dynamic-day", cx);
    ensure!(view.mod_settings_tab.as_ref().is_some_and(|page| page.id == "dynamic-day" && page.editor.is_none()),
        "Dynamic Day did not replace Auto Boss Cards");
    view.close_mod_settings(cx);
    ensure!(view.tab == Tab::Mods && view.mod_settings_tab.is_none(), "Closing should return to My Mods");
    Ok(())
}

#[cfg(test)]
#[test]
fn settings_switch_replaces_the_previous_page() -> anyhow::Result<()> {
    use std::fs;
    let root = std::env::temp_dir().join(format!("toolbox-settings-switch-{}", std::process::id()));
    fs::create_dir(&root)?;
    let packaged = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../release");
    for name in ["profile.json", "camera-control.json", "module-catalog.json", "desktop-ui.json"] {
        fs::copy(packaged.join("defaults").join(name), root.join(name))?;
    }
    for name in ["macro-maker/config.json", "auto-boss-cards/config.json", "dynamic-day/settings.json"] {
        let file = root.join("modules").join(name);
        fs::create_dir_all(file.parent().unwrap())?;
        fs::copy(packaged.join("modules").join(name), file)?;
    }
    let controller = Controller::open(&root)?;
    let app = gpui::TestAppContext::single();
    let result = app.update(|cx| {
        let view = cx.new(|cx| Launcher::new(controller, true, cx));
        view.update(cx, |view, cx| {
            view.mod_settings("dynamic-day", cx);
            verify_settings_switch(view, cx)
        })
    });
    drop(app);
    fs::remove_dir_all(root)?;
    result
}

#[cfg(test)]
#[test]
fn automatic_offers_and_manual_updates_stay_separate() -> anyhow::Result<()> {
    let root = std::env::temp_dir().join(format!("toolbox-update-ui-{}", std::process::id()));
    toolbox_native::profile::init_demo(&root)?;
    let controller = Controller::open(&root)?;
    let app = gpui::TestAppContext::single();
    app.update(|cx| {
        let view = cx.new(|cx| Launcher::new(controller, true, cx));
        view.update(cx, |view, cx| {
            let offer = || {
                let release = sample_release();
                UpdateStatus::Available {
                    latest: release.latest.clone(), notes: release.notes.clone(),
                    page: release.page.clone(), download: Some(release),
                }
            };
            view.tab = Tab::Logs;
            let f = Frame::new(1295., 708.);
            assert!(view.begin_update_check(false));
            assert!(view.update_notice(f, cx).is_none());
            view.update_status = offer();
            assert!(view.update_notice(f, cx).is_some());
            view.toggle_auto_updates(cx);
            assert!(view.state.auto_updates_off);
            assert!(view.update_notice(f, cx).is_none());
            assert!(!view.begin_update_check(false));
            assert!(view.begin_update_check(true));
            view.update_status = offer();
            assert!(view.update_notice(f, cx).is_none());
            view.toggle_auto_updates(cx);
            assert!(view.update_notice(f, cx).is_none());
            assert!(view.begin_update_check(false));
            view.toggle_auto_updates(cx);
            view.update_status = offer(); // a slow automatic check completed after opt-out
            assert!(view.update_notice(f, cx).is_none());
            view.toggle_auto_updates(cx);
            assert!(view.begin_update_check(true));
            for status in [offer(), UpdateStatus::Downloading { latest: "0.2.0".into(), transfer: store::sample_transfer() },
                           UpdateStatus::Ready { version: "0.2.0".into() }] {
                view.update_status = status;
                view.tab = Tab::Settings;
                assert!(view.update_notice(f, cx).is_none());
                view.tab = Tab::Logs;
                assert!(view.update_notice(f, cx).is_none());
            }
            assert!(!view.begin_update_check(true));
        });
    });
    drop(app);
    std::fs::remove_dir_all(root)?;
    Ok(())
}

#[cfg(test)]
mod news_tests {
    use super::*;

    struct Fixture {
        root: std::path::PathBuf,
        view: Entity<Launcher>,
        app: gpui::TestAppContext,
    }
    impl Fixture {
        fn open(name: &str) -> Self {
            Self::open_with(name, |_| ())
        }
        fn open_with(name: &str, prepare: impl FnOnce(&std::path::Path)) -> Self {
            let root = std::env::temp_dir().join(format!("toolbox-{name}-{}", std::process::id()));
            toolbox_native::profile::init_demo(&root).unwrap();
            prepare(&root);
            let controller = Controller::open(&root).unwrap();
            let app = gpui::TestAppContext::single();
            let view = app.update(|cx| cx.new(|cx| Launcher::new(controller, true, cx)));
            let page = Self { root, view, app };
            page.pass(1000); // The launcher's own first lines.
            page
        }
        fn read<T>(&self, read: impl FnOnce(&Launcher) -> T) -> T {
            self.app.read(|cx| read(self.view.read(cx)))
        }
        fn update<T>(&self, update: impl FnOnce(&mut Launcher, &mut Context<Launcher>) -> T) -> T {
            self.app.update(|cx| self.view.update(cx, update))
        }
        fn last_line(&self) -> String {
            self.read(|view| view.state.logs.last().map(|line| line.message.clone()).unwrap_or_default())
        }
        fn note(&self, text: &str) {
            self.read(|view| view.controller.clone()).lock().unwrap().note("INFO", text);
            self.app.run_until_parked();
        }
        fn pass(&self, ms: u64) {
            self.app.executor().advance_clock(Duration::from_millis(ms));
            self.app.run_until_parked();
        }
        fn close(self) {
            self.update(|view, _| view.controller.lock().unwrap().stop()).unwrap();
            let Self { root, view, app } = self;
            drop(view);
            drop(app);
            std::fs::remove_dir_all(root).unwrap();
        }
    }

    #[test]
    fn log_lines_and_settings_pages_reach_the_window_without_waiting() {
        let page = Fixture::open("news-ui");
        page.note("first");
        assert_eq!(page.last_line(), "first", "No time has passed");
        page.note("second");
        assert_ne!(page.last_line(), "second", "A burst is collected");
        page.pass(30);
        assert_eq!(page.last_line(), "second");

        page.update(|view, _| view.controller.lock().unwrap().start()).unwrap();
        page.pass(1000);
        assert!(page.read(|view| view.state.engine.is_some()));
        assert!(page.read(|view| view.tab == Tab::Logs));
        page.update(|view, _| view.controller.lock().unwrap().ask_for_mod_settings("dynamic-day"));
        page.app.run_until_parked();
        assert!(page.read(|view| view.tab == Tab::ModSettings), "The page opens at once");
        // A "ui" command opens a window over the game and leaves the launcher as it was.
        page.update(|view, _| view.tab = Tab::Logs);
        for id in ["dynamic-day", "camera-control"] {
            page.update(|view, _| view.controller.lock().unwrap().ask_for_mod_settings(&format!("{id}@0")));
            page.app.run_until_parked();
            assert_eq!(page.app.windows().len(), 1, "{id}: one window for every page");
            assert!(page.read(|view| view.tab == Tab::Logs));
        }
        page.close();
    }

    /// TCC draws its windows by itself. This one only writes down what the app tells it, in its own thread for each test.
    struct ToldTcc;
    thread_local! { static TOLD: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(Vec::new()) }; }
    fn tell(what: impl Into<String>) { TOLD.with_borrow_mut(|told| told.push(what.into())); }
    fn told() -> Vec<String> { TOLD.take() }
    impl toolbox_plugin::windows::Own for ToldTcc {
        fn start(_: &std::path::Path, _: toolbox_plugin::windows::Say) -> anyhow::Result<()> { tell("start"); Ok(()) }
        fn open(window: &str) -> bool { tell(format!("open {window}")); true }
        fn rest(resting: bool) { tell(if resting { "hide" } else { "show" }); }
        fn end() { tell("end"); }
        fn packages(_: &std::path::Path) -> anyhow::Result<Vec<toolbox_plugin::windows::Package>> { Ok(vec![]) }
    }

    #[test]
    fn tcc_windows_follow_its_switch_and_the_toolbox() {
        static TCC: toolbox_native::plugins::Windows = toolbox_native::plugins::Windows::of::<ToldTcc>();
        toolbox_native::plugins::use_built_in_entries(&[(toolbox_plugin::windows::symbol("tcc"), &TCC)]);
        let page = Fixture::open_with("tcc-ui", |root| {
            let shipped: toolbox_native::profile::Profile = serde_json::from_str(include_str!("../../../release/defaults/profile.json")).unwrap();
            let mut tcc = shipped.modules.into_iter().find(|module| module.id == "tcc").unwrap();
            tcc.enabled = true;
            tcc.dependencies.clear();
            let mut profile = toolbox_native::profile::Profile::load(root).unwrap();
            profile.modules.push(tcc);
            toolbox_native::desktop::write_json(&root.join("profile.json"), &profile).unwrap();
        });
        let settle = || { page.app.run_until_parked(); page.pass(2000); };
        assert_eq!(told(), Vec::<String>::new(), "TCC stays unloaded until Toolbox starts or a TCC window is opened");
        page.update(|view, cx| view.mod_settings("tcc", cx));
        assert_eq!(told(), ["start", "open settings"], "without a game");
        page.update(|view, cx| view.toggle_engine(cx));
        settle();
        assert_eq!(told(), ["start", "show"]);
        page.update(|view, cx| view.toggle_engine(cx));
        assert_eq!(told(), ["hide"], "before the connection has ended");
        settle();
        assert_eq!(told(), ["hide"]);
        let switch = |on| page.update(|view, cx| view.perform(move |controller| controller.set_module_enabled("tcc", on), cx));
        switch(false);
        settle();
        assert_eq!(told(), ["hide"]);
        page.update(|view, cx| view.tcc_window("dashboard", cx));
        assert_eq!(told(), ["start", "open dashboard"], "also while it is off");
        switch(true);
        settle();
        assert_eq!(told(), ["hide"]);
        page.update(|view, cx| view.remove_mod("tcc".into(), cx));
        assert_eq!(told(), ["hide"], "before its files are gone");
        settle();
        assert_eq!(told(), ["end"]);
        assert!(page.read(|view| view.state.modules.iter().all(|module| module.id != "tcc")));
        page.update(|view, cx| view.tcc_window("settings", cx));
        told();
        page.update(|view, cx| view.close(cx));
        assert_eq!(told(), ["hide"], "before the connection has ended");
        settle();
        assert_eq!(told(), ["end"]);
        page.close();
    }

    #[test]
    fn a_window_in_the_tray_only_looks_once_a_second() {
        let page = Fixture::open("tray-ui");
        page.update(|view, _| {
            view.hidden = true;
            view.hidden_flag.store(true, std::sync::atomic::Ordering::Relaxed);
        });
        page.pass(250);
        page.note("hidden");
        page.pass(990);
        assert_ne!(page.last_line(), "hidden");
        page.pass(10);
        assert_eq!(page.last_line(), "hidden");
        page.note("still hidden");
        // A chat command still opens its page at once.
        page.update(|view, _| view.controller.lock().unwrap().start()).unwrap();
        page.update(|view, _| view.controller.lock().unwrap().ask_for_mod_settings("dynamic-day"));
        page.app.run_until_parked();
        assert!(page.read(|view| view.tab == Tab::ModSettings));
        page.close();
    }

    #[test]
    fn my_mods_shows_a_switch_changed_elsewhere_as_soon_as_it_opens() {
        let page = Fixture::open("mods-ui");
        let flag = |page: &Fixture| page.read(|view| view.saved_features.get("afker").copied());
        let before = flag(&page);
        let dir = page.root.join("modules/afker");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("config.json"), br#"{"enabled":true}"#).unwrap();
        page.pass(5000);
        assert!(flag(&page) == before, "Nothing is read while the tab is closed");
        page.update(|view, cx| {
            view.tab = Tab::Mods;
            view.mods_bell.ring();
            cx.notify();
        });
        page.app.run_until_parked();
        assert!(flag(&page) == Some(saved_features::Flag::On));
        page.close();
    }

    #[test]
    fn my_mods_opens_with_the_filter_that_was_last_picked() {
        let root = std::env::temp_dir().join(format!("toolbox-mod-filter-{}", std::process::id()));
        toolbox_native::profile::init_demo(&root).unwrap();
        // Starts the app, opens My Mods, and returns the filter it starts with after clicking another.
        let pick = |button: &'static str| {
            let controller = Controller::open(&root).unwrap();
            let app = gpui::TestAppContext::single();
            let window = app
                .update(|cx| {
                    let bounds = gpui::Bounds { origin: gpui::point(px(0.), px(0.)), size: gpui::size(px(1295.), px(708.)) };
                    let options = gpui::WindowOptions {
                        window_bounds: Some(gpui::WindowBounds::Windowed(bounds)),
                        ..Default::default()
                    };
                    cx.open_window(options, |_, cx| cx.new(|cx| Launcher::new(controller, true, cx)))
                })
                .unwrap();
            let mut view = gpui::VisualTestContext::from_window(window.into(), &app);
            let started = window
                .update(&mut view.cx, |view, _, cx| {
                    view.tab = Tab::Mods;
                    cx.notify();
                    view.mod_filter
                })
                .unwrap();
            view.run_until_parked();
            view.update(|window, cx| {
                let _ = window.draw(cx);
            });
            let bounds = view.debug_bounds(button).unwrap_or_else(|| panic!("{button} is not on the page"));
            view.simulate_click(bounds.center(), gpui::Modifiers::default());
            window.update(&mut view.cx, |_, window, _| window.remove_window()).unwrap();
            view.run_until_parked();
            // The launcher's own timers notice that it is gone, and let go of the profile.
            view.executor().advance_clock(Duration::from_secs(2));
            view.run_until_parked();
            started
        };
        assert_eq!(pick("mod-filter-enabled"), ModFilter::All);
        assert_eq!(pick("mod-filter-disabled"), ModFilter::Enabled);
        assert_eq!(pick("mod-filter-all"), ModFilter::Disabled);
        assert_eq!(pick("mod-filter-all"), ModFilter::All);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn get_mods_opens_with_the_filter_that_was_last_picked() {
        toolbox_native::plugins::use_built_in(&[&toolbox_mod_afker::PLUGIN]);
        let root = std::env::temp_dir().join(format!("toolbox-store-filter-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let packaged = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../release");
        toolbox_native::profile::init_demo(&root).unwrap();
        for name in ["camera-control.json", "module-catalog.json", "desktop-ui.json"] {
            std::fs::copy(packaged.join("defaults").join(name), root.join(name)).unwrap();
        }
        // Keep one non-core mod installed so Installed, Not Installed, and All are each non-empty.
        let mut profile = toolbox_native::profile::Profile::load(&packaged.join("defaults")).unwrap();
        profile.modules.retain(|module| module.id == "afker");
        toolbox_native::desktop::write_json(&root.join("profile.json"), &profile).unwrap();
        // Starts the app, opens Get Mods, checks visible offers match the restored filter, and clicks another.
        let pick = |button: &'static str| {
            let controller = Controller::open(&root).unwrap();
            let app = gpui::TestAppContext::single();
            let window = app
                .update(|cx| {
                    let bounds = gpui::Bounds { origin: gpui::point(px(0.), px(0.)), size: gpui::size(px(1295.), px(708.)) };
                    let options = gpui::WindowOptions {
                        window_bounds: Some(gpui::WindowBounds::Windowed(bounds)),
                        ..Default::default()
                    };
                    cx.open_window(options, |_, cx| cx.new(|cx| Launcher::new(controller, true, cx)))
                })
                .unwrap();
            let mut view = gpui::VisualTestContext::from_window(window.into(), &app);
            let (started, count) = window
                .update(&mut view.cx, |view, _, cx| {
                    view.tab = Tab::Store;
                    cx.notify();
                    let shown = view.offers_shown();
                    assert!(!shown.is_empty());
                    assert!(shown.iter().all(|&at| view.store_filter.shows(view.state.offers[at].installed)));
                    (view.store_filter, shown.len())
                })
                .unwrap();
            view.run_until_parked();
            view.update(|window, cx| {
                let _ = window.draw(cx);
            });
            let bounds = view.debug_bounds(button).unwrap_or_else(|| panic!("{button} is not on the page"));
            view.simulate_click(bounds.center(), gpui::Modifiers::default());
            window.update(&mut view.cx, |_, window, _| window.remove_window()).unwrap();
            view.run_until_parked();
            view.executor().advance_clock(Duration::from_secs(2));
            view.run_until_parked();
            (started, count)
        };
        let (first, all_count) = pick("store-filter-installed");
        let (second, installed_count) = pick("store-filter-not-installed");
        let (third, not_installed_count) = pick("store-filter-all");
        let (fourth, restored_all_count) = pick("store-filter-all");
        assert_eq!((first, second, third, fourth), (StoreFilter::All, StoreFilter::Installed, StoreFilter::NotInstalled, StoreFilter::All));
        assert_eq!(installed_count, 1);
        assert_eq!(installed_count + not_installed_count, all_count);
        assert_eq!(restored_all_count, all_count);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_new_install_picks_its_mods_with_a_click() {
        toolbox_native::plugins::use_built_in(&[
            &toolbox_mod_afker::PLUGIN, &toolbox_mod_macro_maker::PLUGIN, &toolbox_mod_packet_logger::PLUGIN, &toolbox_mod_yarm::PLUGIN,
        ]);
        let root = std::env::temp_dir().join(format!("toolbox-get-mods-{}", std::process::id()));
        let packaged = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../release");
        toolbox_native::profile::init_demo(&root).unwrap();
        for name in ["camera-control.json", "module-catalog.json", "desktop-ui.json"] {
            std::fs::copy(packaged.join("defaults").join(name), root.join(name)).unwrap();
        }
        let mut profile = toolbox_native::profile::Profile::load(&root).unwrap();
        profile.modules = toolbox_native::mod_store::starter_profile().modules;
        // External Interface listens on a fixed address, which a Toolbox that is in use already has. The meter needs it.
        // Without Command this isn't an install whose core mods are looked after.
        profile.modules.retain(|module| !matches!(module.id.as_str(), "command" | "external-interface" | "shinra-meter-asura"));
        profile.modules.iter_mut().for_each(|module| module.dependencies.clear());
        toolbox_native::desktop::write_json(&root.join("profile.json"), &profile).unwrap();
        let controller = Controller::open(&root).unwrap();
        let app = gpui::TestAppContext::single();
        let window = app
            .update(|cx| {
                let bounds = gpui::Bounds { origin: gpui::point(px(0.), px(0.)), size: gpui::size(px(1295.), px(708.)) };
                let options = gpui::WindowOptions {
                    window_bounds: Some(gpui::WindowBounds::Windowed(bounds)),
                    ..Default::default()
                };
                cx.open_window(options, |_, cx| cx.new(|cx| Launcher::new(controller, true, cx)))
            })
            .unwrap();
        let mut view = gpui::VisualTestContext::from_window(window.into(), &app);
        view.run_until_parked();
        let click = |view: &mut gpui::VisualTestContext, button: &'static str| {
            view.update(|window, cx| {
                let _ = window.draw(cx);
            });
            let bounds = view.debug_bounds(button).unwrap_or_else(|| panic!("{button} is not on the page"));
            view.simulate_click(bounds.center(), gpui::Modifiers::default());
            view.run_until_parked();
        };
        let has = |view: &mut gpui::VisualTestContext, id: &str| {
            window.update(&mut view.cx, |view, _, _| view.state.modules.iter().any(|module| module.id == id)).unwrap()
        };
        let search = |view: &mut gpui::VisualTestContext, text: &str| {
            window.update(&mut view.cx, |view, _, cx| view.filter.update(cx, |field, cx| field.set_text(text.into(), cx))).unwrap();
            view.run_until_parked();
        };
        window.update(&mut view.cx, |view, _, cx| { view.tab = Tab::Store; cx.notify(); }).unwrap();
        search(&mut view, "macro");
        click(&mut view, "get-macro-maker");
        assert!(has(&mut view, "macro-maker") && root.join("modules/macro-maker").is_dir());
        // Its card stays, without a button.
        window.update(&mut view.cx, |view, _, _| {
            assert!(view.offers_shown().iter().any(|&at| view.state.offers[at].id == "macro-maker" && view.state.offers[at].installed));
        }).unwrap();
        click(&mut view, "installed-macro-maker");
        assert!(view.debug_bounds("get-macro-maker").is_none());
        assert!(window.update(&mut view.cx, |view, _, _| view.store.of("macro-maker") == store::Progress::Idle && !view.store.busy()).unwrap());
        // Nothing can be added while the engine runs.
        search(&mut view, "Packet Logger");
        window.update(&mut view.cx, |view, _, _| view.controller.lock().unwrap().start().unwrap()).unwrap();
        view.executor().advance_clock(Duration::from_secs(2));
        view.run_until_parked();
        click(&mut view, "get-packet-logger");
        assert!(!has(&mut view, "packet-logger"));
        window.update(&mut view.cx, |view, _, _| view.controller.lock().unwrap().stop().unwrap()).unwrap();
        view.executor().advance_clock(Duration::from_secs(2));
        view.run_until_parked();
        // Start waits for a mod that is still coming.
        window.update(&mut view.cx, |view, _, cx| {
            view.get_mods(vec!["packet-logger".into()], cx);
            view.toggle_engine(cx);
            assert!(view.store.then_start && !view.busy);
        }).unwrap();
        view.run_until_parked();
        view.executor().advance_clock(Duration::from_secs(2));
        view.run_until_parked();
        assert!(has(&mut view, "packet-logger"));
        window.update(&mut view.cx, |view, _, _| {
            assert!(!view.store.then_start && view.state.engine.is_some());
            view.controller.lock().unwrap().stop().unwrap();
        }).unwrap();
        view.executor().advance_clock(Duration::from_secs(2));
        view.run_until_parked();
        // Pressed again, it starts right away.
        window.update(&mut view.cx, |view, _, cx| {
            view.store.preview(&["yarm"], false);
            view.toggle_engine(cx);
            assert!(view.store.then_start && !view.busy);
            view.toggle_engine(cx);
            assert!(!view.store.then_start && view.busy);
            view.store = Default::default();
        }).unwrap();
        view.run_until_parked();
        view.executor().advance_clock(Duration::from_secs(2));
        view.run_until_parked();
        window.update(&mut view.cx, |view, _, _| view.controller.lock().unwrap().stop().unwrap()).unwrap();
        view.executor().advance_clock(Duration::from_secs(2));
        view.run_until_parked();
        // My Mods leads back to the rest.
        // It is the last row of the list, so look at a short one.
        search(&mut view, "no mod is called this");
        window.update(&mut view.cx, |view, _, cx| { view.tab = Tab::Mods; cx.notify(); }).unwrap();
        click(&mut view, "open-get-mods");
        search(&mut view, "");
        assert!(window.update(&mut view.cx, |view, _, _| view.tab == Tab::Store).unwrap());
        // Every mod at once, in a queue. Files that can't be had leave a message.
        let few = ["afker", "macro-maker", "yarm"];
        window.update(&mut view.cx, |view, _, _| view.state.offers = view.state.offers.iter().filter(|offer| few.contains(&offer.id.as_str()) && offer.download == 0).cloned().collect()).unwrap();
        window.update(&mut view.cx, |view, _, _| {
            assert_eq!(view.state.offers.len(), few.len());
            assert_eq!(view.not_installed(), ["afker", "yarm"]);
        }).unwrap();
        click(&mut view, "get-all-mods");
        assert!(has(&mut view, "afker") && has(&mut view, "yarm"));
        let left = window.update(&mut view.cx, |view, _, _| {
            assert!(!view.store.busy());
            view.not_installed()
        }).unwrap();
        assert!(!left.is_empty() && !left.iter().any(|id| id == "afker" || id == "yarm"), "{left:?}");
        window.update(&mut view.cx, |_, window, _| window.remove_window()).unwrap();
        view.run_until_parked();
        view.executor().advance_clock(Duration::from_secs(2));
        view.run_until_parked();
        std::fs::remove_dir_all(root).unwrap();
    }

    /// Closed cards that cannot be seen are not built, so they must all be as tall as each other.
    #[test]
    fn my_mods_cards_open_and_close_the_same_when_only_the_visible_ones_are_built() -> anyhow::Result<()> {
        let root = std::env::temp_dir().join(format!("toolbox-mod-cards-{}", std::process::id()));
        let packaged = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../release");
        std::fs::create_dir(&root)?;
        for name in ["profile.json", "camera-control.json", "module-catalog.json", "desktop-ui.json"] {
            std::fs::copy(packaged.join("defaults").join(name), root.join(name))?;
        }
        std::fs::create_dir(root.join("modules"))?;
        let controller = Controller::open(&root)?;
        let app = gpui::TestAppContext::single();
        let window = app.update(|cx| {
            let bounds = gpui::Bounds { origin: gpui::point(px(0.), px(0.)), size: gpui::size(px(1295.), px(708.)) };
            let options = gpui::WindowOptions {
                window_bounds: Some(gpui::WindowBounds::Windowed(bounds)),
                ..Default::default()
            };
            cx.open_window(options, |_, cx| cx.new(|cx| Launcher::new(controller, true, cx)))
        })?;
        let mut view = gpui::VisualTestContext::from_window(window.into(), &app);
        // Changes something and returns how many lines of cards the next frame builds.
        let look = |view: &mut gpui::VisualTestContext, act: &dyn Fn(&mut Launcher)| {
            let rows = window.update(&mut view.cx, |view, _, _| view.mod_rows.clone()).unwrap();
            rows.take_built();
            window.update(&mut view.cx, |view, _, cx| { act(view); cx.notify(); }).unwrap();
            rows.take_built()
        };
        look(&mut view, &|view| view.tab = Tab::Mods);
        let built = look(&mut view, &|_| ());
        let heights = window.update(&mut view.cx, |view, _, _| view.mod_rows.heights()).unwrap();
        assert!(heights.len() > 15 && heights.iter().all(|height| *height == px(79.)), "{heights:?}");
        assert!((4..heights.len() - 4).contains(&built), "{built} of {}", heights.len());
        // Its panel is beside the list, so the rows stay as they are.
        let last = window.update(&mut view.cx, |view, _, _| view.filtered().last().unwrap().id.clone()).unwrap();
        assert_eq!(look(&mut view, &|view| view.expanded_mod = Some(last.clone())), built);
        assert_eq!(look(&mut view, &|view| view.expanded_mod = None), built);
        // A row built this way takes clicks.
        let second = window.update(&mut view.cx, |view, _, _| view.filtered()[1].id.clone()).unwrap();
        let row = view.debug_bounds(Box::leak(format!("expand-{second}").into_boxed_str())).unwrap();
        view.simulate_click(row.center(), gpui::Modifiers::default());
        assert_eq!(window.update(&mut view.cx, |view, _, _| view.expanded_mod.clone()).unwrap(), Some(second));
        drop(view);
        drop(app);
        std::fs::remove_dir_all(root)?;
        Ok(())
    }

    #[test]
    fn titlebar_has_maximize_minimize_on_close_persists_and_my_mods_keeps_scroll() -> anyhow::Result<()> {
        let root = std::env::temp_dir().join(format!("toolbox-window-ux-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let packaged = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../release");
        std::fs::create_dir(&root)?;
        for name in ["profile.json", "camera-control.json", "module-catalog.json", "desktop-ui.json"] {
            std::fs::copy(packaged.join("defaults").join(name), root.join(name))?;
        }
        std::fs::create_dir(root.join("modules"))?;
        let ngsp_dir = root.join("modules/ngsp_100");
        std::fs::create_dir_all(&ngsp_dir)?;
        std::fs::write(ngsp_dir.join("config.json"), r#"{"enabled":true}"#)?;

        let open = || {
            let controller = Controller::open(&root).unwrap();
            let app = gpui::TestAppContext::single();
            let window = app
                .update(|cx| {
                    let bounds = gpui::Bounds { origin: gpui::point(px(0.), px(0.)), size: gpui::size(px(1295.), px(708.)) };
                    let options = gpui::WindowOptions {
                        window_bounds: Some(gpui::WindowBounds::Windowed(bounds)),
                        ..Default::default()
                    };
                    cx.open_window(options, |_, cx| cx.new(|cx| Launcher::new(controller, true, cx)))
                })
                .unwrap();
            let view = gpui::VisualTestContext::from_window(window.into(), &app);
            (app, window, view)
        };

        let (app, window, mut view) = open();
        view.run_until_parked();
        view.update(|window, cx| { let _ = window.draw(cx); });

        // 1. Maximize button sits directly between minimize and close.
        let min = view.debug_bounds("minimize-launcher").expect("minimize-launcher missing");
        let max = view.debug_bounds("maximize-launcher").expect("maximize-launcher missing");
        let close = view.debug_bounds("close-launcher").expect("close-launcher missing");
        assert!(min.right() <= max.left() && max.right() <= close.left(), "min={min:?} max={max:?} close={close:?}");

        // 2. My Mods keeps its scrolled position after opening and closing a mod's settings tab.
        window.update(&mut view.cx, |view, _, cx| { view.tab = Tab::Mods; cx.notify(); }).unwrap();
        view.run_until_parked();
        view.update(|window, cx| { let _ = window.draw(cx); });
        let scrolled = window.update(&mut view.cx, |view, _, cx| {
            view.mods_scroll.set_offset(gpui::point(px(0.), px(-280.)));
            cx.notify();
            view.mods_scroll.offset()
        }).unwrap();
        view.run_until_parked();
        view.update(|window, cx| { let _ = window.draw(cx); });
        assert!(scrolled.y < px(-100.), "Expected non-zero scroll offset, got {scrolled:?}");
        window.update(&mut view.cx, |view, _, cx| view.mod_settings("ngsp_100", cx)).unwrap();
        view.run_until_parked();
        view.update(|window, cx| { let _ = window.draw(cx); });
        assert!(window.update(&mut view.cx, |view, _, _| view.tab == Tab::ModSettings).unwrap());
        window.update(&mut view.cx, |view, _, cx| view.close_mod_settings(cx)).unwrap();
        view.run_until_parked();
        view.update(|window, cx| { let _ = window.draw(cx); });
        let restored = window.update(&mut view.cx, |view, _, _| (view.tab == Tab::Mods, view.mods_scroll.offset())).unwrap();
        assert!(restored.0);
        assert_eq!(restored.1, scrolled);

        // 3. Settings page "Minimize to tray on close" persists and prevents request_close from quitting.
        window.update(&mut view.cx, |view, _, cx| { view.tab = Tab::Settings; cx.notify(); }).unwrap();
        view.run_until_parked();
        view.update(|window, cx| { let _ = window.draw(cx); });
        let toggle = view.debug_bounds("minimize-on-close").expect("minimize-on-close toggle missing");
        view.simulate_click(toggle.center(), gpui::Modifiers::default());
        view.run_until_parked();
        assert!(window.update(&mut view.cx, |view, _, _| view.state.minimize_on_close).unwrap());
        window.update(&mut view.cx, |view, _, cx| {
            view.request_close(cx);
            assert!(view.hidden && !view.closing, "Minimize to tray on close must hide, not exit");
        }).unwrap();
        window.update(&mut view.cx, |_, window, _| window.remove_window()).unwrap();
        view.run_until_parked();
        view.executor().advance_clock(Duration::from_secs(2));
        view.run_until_parked();
        drop(view);
        drop(app);

        // Reopen and verify the toggle survived exit.
        let (app2, window2, mut view2) = open();
        assert!(window2.update(&mut view2.cx, |view, _, _| view.state.minimize_on_close).unwrap());
        window2.update(&mut view2.cx, |_, window, _| window.remove_window()).unwrap();
        view2.run_until_parked();
        view2.executor().advance_clock(Duration::from_secs(2));
        view2.run_until_parked();
        drop(view2);
        drop(app2);
        std::fs::remove_dir_all(root)?;
        Ok(())
    }
}
