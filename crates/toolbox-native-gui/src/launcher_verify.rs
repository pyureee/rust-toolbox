// Hidden-window input checks, compiled only into the UI review build.
pub async fn exercise_launcher(
    handle: gpui::WindowHandle<Launcher>,
    output: &std::path::Path,
    cx: &mut gpui::AsyncApp,
) -> anyhow::Result<()> {
    use anyhow::ensure;
    use anyhow::Context as _;
    let root = handle.update(cx, |view, window, cx| {
        ensure!(
            view.tray.is_none() && view.state.engine.is_none(),
            "Review must stay offline"
        );
        ensure!(
            view.state.profile.join(".ui-verification").is_file(),
            "Use an isolated UI review profile"
        );
        view.focus.focus(window, cx);
        Ok(view.state.profile.clone())
    })??;
    async fn settle(handle: gpui::WindowHandle<Launcher>, cx: &mut gpui::AsyncApp) {
        cx.background_executor()
            .timer(Duration::from_millis(120))
            .await;
        let _ = cx.update_window(handle.into(), |_, window, cx| {
            let _ = window.draw(cx);
        });
    }
    fn click(
        handle: gpui::WindowHandle<Launcher>,
        x: f32,
        y: f32,
        cx: &mut gpui::AsyncApp,
    ) -> anyhow::Result<()> {
        cx.update_window(handle.into(), |_, window, cx| {
            let position = gpui::point(px(x), px(y));
            window.dispatch_event(
                gpui::PlatformInput::MouseMove(gpui::MouseMoveEvent {
                    position,
                    ..Default::default()
                }),
                cx,
            );
            window.dispatch_event(
                gpui::PlatformInput::MouseDown(gpui::MouseDownEvent {
                    position,
                    button: MouseButton::Left,
                    click_count: 1,
                    ..Default::default()
                }),
                cx,
            );
            window.dispatch_event(
                gpui::PlatformInput::MouseUp(gpui::MouseUpEvent {
                    position,
                    button: MouseButton::Left,
                    click_count: 1,
                    ..Default::default()
                }),
                cx,
            );
        })?;
        Ok(())
    }
    fn press(
        handle: gpui::WindowHandle<Launcher>,
        key: &'static str,
        cx: &mut gpui::AsyncApp,
    ) -> anyhow::Result<()> {
        cx.update_window(handle.into(), |_, window, cx| {
            window.dispatch_event(
                gpui::PlatformInput::KeyDown(gpui::KeyDownEvent {
                    keystroke: gpui::Keystroke::parse(key).unwrap(),
                    is_held: false,
                    prefer_character_input: false,
                }),
                cx,
            );
        })?;
        Ok(())
    }
    let mut checks = Vec::new();
    // Direction B layout: 36 px title bar, 132 px header, then the tab row
    // (tabs centered at y 195) and the page from y 237, x 27.
    click(handle, 160., 195., cx)?;
    settle(handle, cx).await;
    ensure!(
        handle.update(cx, |view, _, _| view.tab == Tab::Mods)?,
        "My Mods navigation failed"
    );
    click(handle, 250., 298., cx)?;
    settle(handle, cx).await;
    ensure!(
        handle.update(cx, |view, _, _| view.expanded_mod.as_deref()
            == Some("afker"))?,
        "Mod expansion failed"
    );
    checks.push("My Mods navigation and expansion");
    handle.update(cx, |view, _, cx| {
        view.filter
            .update(cx, |field, cx| field.set_text("camera".into(), cx));
    })?;
    settle(handle, cx).await;
    ensure!(
        handle.update(cx, |view, _, _| view.filtered().len() == 1)?,
        "Mod search failed"
    );
    checks.push("Mod search");
    click(handle, 390., 195., cx)?;
    settle(handle, cx).await;
    ensure!(
        handle.update(cx, |view, _, _| view.tab == Tab::Settings)?,
        "Settings navigation failed"
    );
    let slider = handle.update(cx, |view, _, _| {
        view.slider_bounds.context("Slider was not laid out")
    })??;
    click(
        handle,
        f32::from(slider.left() + slider.size.width * 0.66),
        f32::from(slider.center().y),
        cx,
    )?;
    settle(handle, cx).await;
    ensure!(
        handle.update(cx, |view, _, _| view.state.transparency == 66)?,
        "Slider did not persist"
    );
    checks.push("Transparency slider");
    handle.update(cx, |view, _, cx| {
        view.colors[0].update(cx, |field, cx| field.set_text("#E0E5EF".into(), cx))
    })?;
    settle(handle, cx).await;
    ensure!(
        handle.update(cx, |view, _, cx| view.state.theme_color == "#E0E5EF"
            && view.colors[1].read(cx).text == "224")?,
        "HEX and RGB synchronization failed"
    );
    checks.push("Theme color and synchronized RGB fields");
    let clean = handle.update(cx, |view, _, _| view.state.clean_start)?;
    click(handle, 700., 580., cx)?;
    settle(handle, cx).await;
    ensure!(
        handle.update(cx, |view, _, _| view.state.clean_start != clean)?,
        "Clean log checkbox failed"
    );
    click(handle, 700., 580., cx)?;
    click(handle, 110., 332., cx)?;
    settle(handle, cx).await;
    ensure!(
        handle.update(cx, |view, _, _| view.state.theme_color == "#2C3037"
            && view.state.transparency == 36)?,
        "Appearance reset failed"
    );
    checks.push("Clean log checkbox and appearance reset");
    // Restore the isolated review profile to the requested black tint.
    handle.update(cx, |view, _, cx| view.appearance("#000000".into(), 37, cx))?;
    click(handle, 64., 195., cx)?;
    settle(handle, cx).await;
    // Exercise the native hit-testing and drag handlers without replacing the desktop clipboard.
    let drag = |from: (f32, f32), to: (f32, f32), cx: &mut gpui::AsyncApp| {
        cx.update_window(handle.into(), |_, window, cx| {
            let start = gpui::point(px(from.0), px(from.1));
            let end = gpui::point(px(to.0), px(to.1));
            window.dispatch_event(
                gpui::PlatformInput::MouseMove(gpui::MouseMoveEvent {
                    position: start,
                    ..Default::default()
                }),
                cx,
            );
            window.dispatch_event(
                gpui::PlatformInput::MouseDown(gpui::MouseDownEvent {
                    position: start,
                    button: MouseButton::Left,
                    click_count: 1,
                    ..Default::default()
                }),
                cx,
            );
            window.dispatch_event(
                gpui::PlatformInput::MouseMove(gpui::MouseMoveEvent {
                    position: end,
                    pressed_button: Some(MouseButton::Left),
                    ..Default::default()
                }),
                cx,
            );
            window.dispatch_event(
                gpui::PlatformInput::MouseUp(gpui::MouseUpEvent {
                    position: end,
                    button: MouseButton::Left,
                    click_count: 1,
                    ..Default::default()
                }),
                cx,
            );
        })
    };
    drag((100., 258.), (170., 258.), cx)?;
    handle.update(cx, |view, _, _| {
        let text = view.log_copy_text(true);
        ensure!(
            view.selected_log_range().is_some()
                && !view.log_dragging
                && text.contains("launcher")
                && !text.contains("Profile")
                && !text.contains('\n')
                && view.log_copy_text(false).contains("Profile"),
            "Log drag/copy selected the wrong text: {text:?}"
        );
        Ok(())
    })??;
    checks.push("Partial log selection with native pointer events and copy text");
    settle(handle, cx).await;
    drag((170., 279.), (100., 258.), cx)?;
    handle.update(cx, |view, _, _| {
        let text = view.log_copy_text(true);
        ensure!(
            !view.log_dragging
                && text.lines().count() == 2
                && text
                    .lines()
                    .next()
                    .is_some_and(|line| line.contains("Profile"))
                && !text.contains("First GPUI"),
            "Reverse drag across rows copied the wrong text: {text:?}"
        );
        Ok(())
    })??;
    checks.push("Reverse log selection across rows");
    handle.update(cx, |view, _, _| view.clear_log_selection())?;
    click(handle, 1228., 195., cx)?;
    settle(handle, cx).await;
    ensure!(
        handle.update(cx, |view, _, _| view.state.logs.is_empty()
            && !view.search_visible)?,
        "Clear log failed"
    );
    checks.push("Log navigation and clear");
    let mut original_day = handle.update(cx, |view, _, _| {
        view.controller.lock().unwrap().read_dynamic_day()
    })??;
    original_day.as_object_mut().unwrap().remove("randomActive");
    handle.update(cx, |view, _, _| {
        view.controller.lock().unwrap().update_dynamic_day(
            serde_json::json!({"enabled":false,"useWeather":false,"timeType":"local","staticTime":"night"})
                .as_object()
                .unwrap()
                .clone(),
        )
    })??;
    handle.update(cx, |view, _, cx| {
        view.tab = Tab::Mods;
        view.filter_text.clear();
        view.filter.update(cx, |field, cx| field.set_text(String::new(), cx));
        view.mod_settings("macro-maker", cx);
        view.mod_settings("dynamic-day", cx);
    })?;
    settle(handle, cx).await;
    ensure!(
        handle.update(cx, |view, _, _| view.tab == Tab::ModSettings
            && view.mod_settings_tab.as_ref().is_some_and(|tab| tab.id == "dynamic-day")
            && view.day_data.is_some()
            && view.filtered().iter().any(|module| module.id == "dynamic-day"))?,
        "Dynamic Day should replace Macro Maker in the settings tab"
    );
    checks.push("Dynamic Day replaces Macro Maker in the single settings tab");
    ensure!(
        handle.update(cx, |view, _, _| view
            .day_data
            .as_ref()
            .is_some_and(|day| day["enabled"] == false))?,
        "Dynamic Day did not start off"
    );
    click(handle, 1200., 278., cx)?;
    settle(handle, cx).await;
    ensure!(
        handle.update(cx, |view, _, _| view
            .controller
            .lock()
            .unwrap()
            .read_dynamic_day()
            .unwrap()["enabled"]
            == true)?,
        "Enable did not persist when reopening settings"
    );
    checks.push("Dynamic Day starts off and saves Enable");
    click(handle, 465., 195., cx)?;
    settle(handle, cx).await;
    handle.update(cx, |view, _, cx| {
        anyhow::ensure!(view.tab == Tab::Mods && view.mod_settings_tab.is_none(),
            "Closing settings did not return to My Mods");
        view.mod_settings("dynamic-day", cx);
        anyhow::ensure!(view.day_data.as_ref().is_some_and(|day| day["enabled"] == true),
            "Reopening lost the saved effect setting");
        Ok::<(), anyhow::Error>(())
    })??;
    settle(handle, cx).await;
    checks.push("Closing and reopening Dynamic Day preserves the saved setting");
    // Restore switch focus before testing navigation around the lighting options.
    handle.update(cx, |view, window, cx| view.day_focus[0].focus(window, cx))?;
    press(handle, "tab", cx)?;
    settle(handle, cx).await;
    ensure!(
        handle.update(cx, |view, window, _| view.day_focus[1].is_focused(window))?,
        "Tab did not move from the switch to the selected lighting mode"
    );
    press(handle, "down", cx)?;
    settle(handle, cx).await;
    ensure!(
        handle.update(cx, |view, window, _| view.day_focus[2].is_focused(window)
            && view
                .day_data
                .as_ref()
                .is_some_and(|day| day["timeType"] == "static"))?,
        "Arrow selection did not move focus and switch to Static"
    );
    press(handle, "tab", cx)?;
    settle(handle, cx).await;
    ensure!(
        handle.update(cx, |view, window, _| view.day_focus[4].is_focused(window))?,
        "Tab did not reach the Static preset grid"
    );
    checks.push("Tab and arrow keys navigate the Dynamic Day controls");
    click(handle, 505., 535., cx)?;

    settle(handle, cx).await;
    ensure!(
        handle.update(cx, |view, _, _| view.day_data.as_ref().is_some_and(
            |day| day["timeType"] == "static" && day["staticTime"] == "morning"
        ))?,
        "Static preset did not save"
    );
    click(handle, 105., 669., cx)?;
    settle(handle, cx).await;
    ensure!(
        handle.update(cx, |view, _, _| view.day_error.is_none()
            && view
                .day_data
                .as_ref()
                .is_some_and(|day| day["timeType"] == "static"))?,
        "Random must not activate or change the mode while disconnected"
    );
    checks.push("Random is an action and is unavailable while disconnected");
    // Simulate the state returned by a successful Random request without starting the game.
    handle.update(cx, |view, _, cx| {
        view.day_data.as_mut().unwrap()["randomActive"] = serde_json::json!(true);
        cx.notify();
    })?;
    settle(handle, cx).await;
    cx.update_window(handle.into(), |_, window, cx| {
        let _ = window.draw(cx);
        window
            .render_to_image()?
            .save(output.with_extension("random-active.png"))?;
        Ok::<_, anyhow::Error>(())
    })??;
    click(handle, 660., 439., cx)?;
    settle(handle, cx).await;
    ensure!(
        handle.update(cx, |view, _, _| view.day_data.as_ref().is_some_and(
            |day| day["randomActive"] == false
                && day["timeType"] == "static"
                && day["staticTime"] == "morning"
        ))?,
        "Selecting the last used Static mode must dismiss Random and restore the saved preset"
    );
    checks.push("One click on Static leaves the simulated Random state");
    click(handle, 660., 439., cx)?;
    settle(handle, cx).await;
    press(handle, "down", cx)?;
    settle(handle, cx).await;
    ensure!(
        handle.update(cx, |view, _, _| view
            .day_data
            .as_ref()
            .is_some_and(|day| day["timeType"] == "local"))?,
        "Dynamic mode did not save the local clock"
    );
    checks.push("Dynamic and Static save without losing the saved preset");
    press(handle, "shift-tab", cx)?;
    settle(handle, cx).await;
    ensure!(
        handle.update(cx, |view, window, _| view.day_focus[0].is_focused(window))?,
        "Shift+Tab did not return to the switch"
    );
    press(handle, "space", cx)?;
    checks.push("Space activates the focused on/off switch");
    settle(handle, cx).await;
    ensure!(
        handle.update(cx, |view, _, _| {
            view.day_data.as_ref().is_some_and(|day| {
                day["enabled"] == false
                    && day["timeType"] == "local"
                    && day["staticTime"] == "morning"
            }) && view
                .state
                .modules
                .iter()
                .any(|module| module.id == "dynamic-day" && !module.enabled)
        })?,
        "Disable did not save or changed other settings"
    );
    checks.push("Disable preserves Dynamic Day preferences without changing the profile");
    handle.update(cx, |view, _, cx| {
        let result = view
            .controller
            .lock()
            .unwrap()
            .update_dynamic_day(original_day.as_object().unwrap().clone());
        result?;
        view.reload_dynamic_day(cx);
        verify_settings_switch(view, cx)
    })??;
    checks.push("My Mods reopens the same editor and replaces it when another mod is selected");
    let saved: serde_json::Value =
        serde_json::from_slice(&std::fs::read(root.join("desktop-ui.json"))?)?;
    ensure!(
        saved["themeColor"] == "#000000"
            && saved["transparency"] == 37
            && saved["cleanStart"] == clean,
        "Saved preferences differ from the UI"
    );
    ensure!(
        handle.update(cx, |view, _, _| view.state.engine.is_none())?,
        "Review started an engine"
    );
    std::fs::write(
        output.with_extension("checks.json"),
        serde_json::to_vec_pretty(
            &serde_json::json!({"passed":checks,"engine_started":false,"window_visible":false}),
        )?,
    )?;
    Ok(())
}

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
            let p = view.palette();
            assert!(view.begin_update_check(false));
            assert!(view.update_notice(p, cx).is_none());
            view.update_status = offer();
            assert!(view.update_notice(p, cx).is_some());
            view.toggle_auto_updates(cx);
            assert!(view.state.auto_updates_off);
            assert!(view.update_notice(p, cx).is_none());
            assert!(!view.begin_update_check(false));
            assert!(view.begin_update_check(true));
            view.update_status = offer();
            assert!(view.update_notice(p, cx).is_none());
            view.toggle_auto_updates(cx);
            assert!(view.update_notice(p, cx).is_none());
            assert!(view.begin_update_check(false));
            view.toggle_auto_updates(cx);
            view.update_status = offer(); // a slow automatic check completed after opt-out
            assert!(view.update_notice(p, cx).is_none());
            view.toggle_auto_updates(cx);
            assert!(view.begin_update_check(true));
            for status in [offer(), UpdateStatus::Downloading { latest: "0.2.0".into(), transfer: store::sample_transfer() },
                           UpdateStatus::Ready { version: "0.2.0".into() }] {
                view.update_status = status;
                view.tab = Tab::Settings;
                let _ = view.settings_page(p, cx);
                view.tab = Tab::Logs;
                assert!(view.update_notice(p, cx).is_none());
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
        search(&mut view, "");
        window.update(&mut view.cx, |view, _, cx| { view.tab = Tab::Mods; cx.notify(); }).unwrap();
        click(&mut view, "open-get-mods");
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
        assert!(heights.len() > 15 && heights.iter().all(|height| *height == px(44.)), "{heights:?}");
        assert!((4..heights.len() - 4).contains(&built), "{built} of {}", heights.len());
        // An open card is always laid out, also below the fold.
        let last = window.update(&mut view.cx, |view, _, _| view.filtered().last().unwrap().id.clone()).unwrap();
        assert_eq!(look(&mut view, &|view| view.expanded_mod = Some(last.clone())), built + 1);
        assert_eq!(look(&mut view, &|view| view.expanded_mod = None), built);
        // A card built this way takes clicks.
        view.simulate_click(gpui::point(px(250.), px(320.)), gpui::Modifiers::default());
        let first = window.update(&mut view.cx, |view, _, _| (view.expanded_mod.clone(), view.filtered()[0].id.clone())).unwrap();
        assert_eq!(first.0, Some(first.1));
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
