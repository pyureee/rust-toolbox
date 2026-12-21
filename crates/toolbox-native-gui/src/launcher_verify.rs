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
    click(handle, 270., 195., cx)?;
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
            for status in [offer(), UpdateStatus::Downloading { latest: "0.2.0".into(), percent: 50 },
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
