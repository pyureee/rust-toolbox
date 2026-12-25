#![windows_subsystem = "windows"]
mod app_icon;
mod desktop_ui;
mod edge_window;
mod elevation;
mod game_menu;
mod gear;
mod launcher_assets;
mod lazy_row;
mod log_search;
mod launcher_window;
mod mod_overlays;
mod overlay;
mod preset_switch;
mod logger;
mod tcc_windows;
#[cfg(feature = "memory-profile")]
mod memory_profile;
#[cfg(feature = "shinra-preview")]
mod meter;
#[cfg(feature = "shinra-preview")]
mod meter_assets;
#[cfg(feature = "shinra-preview")]
mod meter_boss;
#[cfg(feature = "shinra-preview")]
mod meter_chat;
#[cfg(feature = "shinra-preview")]
mod meter_details;
#[cfg(feature = "shinra-preview")]
mod meter_encounter;
#[cfg(feature = "shinra-preview")]
mod meter_events_editor;
#[cfg(feature = "shinra-preview")]
mod meter_events_names;
#[cfg(feature = "shinra-preview")]
mod meter_geometry;
#[cfg(feature = "shinra-preview")]
mod meter_graph;
#[cfg(feature = "shinra-preview")]
mod meter_history;
#[cfg(feature = "shinra-preview")]
mod meter_keyboard;
#[cfg(feature = "shinra-preview")]
mod meter_notify;
#[cfg(feature = "shinra-preview")]
mod meter_presence;
#[cfg(feature = "shinra-preview")]
#[path = "meter_settings_full.rs"]
mod meter_settings;
mod meter_tooltip;
#[cfg(feature = "shinra-preview")]
mod meter_theme;
#[cfg(feature = "shinra-preview")]
mod meter_window;
#[cfg(feature = "shinra-preview")]
mod overlay_geometry;
mod settings;
mod text_field;
mod tray;
use desktop_ui::Launcher;
use gpui::{
    prelude::*, px, size, App, Bounds, WindowBackgroundAppearance, WindowBounds, WindowOptions,
};
use gpui_platform::application;
use std::path::PathBuf;
use toolbox_native::frontend::Controller;
fn show_error(message: &str) {
    #[cfg(windows)]
    {
        let message: Vec<u16> = message.encode_utf16().chain(Some(0)).collect();
        let title: Vec<u16> = "TERA Toolbox".encode_utf16().chain(Some(0)).collect();
        unsafe {
            windows_sys::Win32::UI::WindowsAndMessaging::MessageBoxW(
                std::ptr::null_mut(),
                message.as_ptr(),
                title.as_ptr(),
                0x10,
            );
        }
    }
    #[cfg(not(windows))]
    eprintln!("{message}");
}
fn main() {
    match elevation::ensure_admin() {
        Ok(true) => {}
        Ok(false) => return,
        Err(error) => {
            show_error(&format!("{error:#}"));
            return;
        }
    }
    let args: Vec<_> = std::env::args().skip(1).collect();
    let mut root = None;
    let mut render = None;
    let mut render_meter = false;
    let mut render_player = false;
    let mut render_notification = false;
    let mut render_page = String::from("log");
    let mut at = 0;
    while at < args.len() {
        match args[at].as_str() {
            "--profile" => {
                root = args.get(at + 1).map(PathBuf::from);
                at += 2;
            }
            "--render-ui" => {
                render = args.get(at + 1).map(PathBuf::from);
                at += 2;
            }
            "--render-ui-page" => {
                render_page = args.get(at + 1).cloned().unwrap_or_default();
                at += 2;
            }
            "--render-meter" => {
                render = args.get(at + 1).map(PathBuf::from);
                render_meter = true;
                at += 2;
            }
            "--render-notification" => {
                render = args.get(at + 1).map(PathBuf::from);
                render_meter = true;
                render_notification = true;
                at += 2;
            }
            #[cfg(all(feature = "ui-verify", feature = "shinra-preview"))]
            "--render-settings" => {
                render = args.get(at + 1).map(PathBuf::from);
                render_meter = true;
                at += 2;
                render_page = format!("settings:{}", args.get(at).and_then(|v| v.parse::<usize>().ok()).unwrap_or(0).min(12));
                if args.get(at).is_some_and(|v| v.parse::<usize>().is_ok()) { at += 1; }
            }
            // The window over the game, with the mod named after the file ("fps-utils:players+game").
            #[cfg(all(feature = "ui-verify", feature = "shinra-preview"))]
            "--render-game-menu" => {
                render = args.get(at + 1).map(PathBuf::from);
                render_meter = true;
                render_page = format!("game-menu:{}", args.get(at + 2).map_or("fps-utils:main+game", String::as_str));
                at += 3;
            }
            // One of the mods' own windows: "edge:10", "bar", "manager:look".
            #[cfg(all(feature = "ui-verify", feature = "shinra-preview"))]
            "--render-overlay" => {
                render = args.get(at + 1).map(PathBuf::from);
                render_meter = true;
                render_page = format!("overlay:{}", args.get(at + 2).map_or("bar", String::as_str));
                at += 3;
            }
            "--render-player" => {
                render = args.get(at + 1).map(PathBuf::from);
                render_meter = true;
                render_player = true;
                at += 2;
            }
            _ => {
                show_error("Use: toolbox-native-gui [--profile <native directory>]");
                return;
            }
        }
    }
    #[cfg(not(feature = "ui-verify"))]
    if render.is_some() {
        show_error("Offscreen verification requires the ui-verify development feature");
        return;
    }
    let _ = render_player;
    let _ = render_notification;
    #[cfg(not(all(feature = "ui-verify", feature = "shinra-preview")))]
    if render_meter {
        show_error(
            "Meter rendering requires the ui-verify and shinra-preview development features",
        );
        return;
    }
    let root = match root.map(Ok).unwrap_or_else(|| {
        let executable = std::env::current_exe()?;
        toolbox_native::profile::desktop_profile(executable.parent().unwrap())
    }) {
        Ok(root) => root,
        Err(error) => {
            show_error(&format!("{error:#}"));
            return;
        }
    };
    if !root.exists() {
        if let Err(error) = toolbox_native::profile::init_demo(&root) {
            show_error(&format!("{error:#}"));
            return;
        }
    }
    let controller = match Controller::open(&root) {
        Ok(controller) => controller,
        Err(error) => {
            if render.is_some() {
                std::fs::write(root.join("ui-render-error.txt"), format!("{error:#}")).ok();
            } else {
                show_error(&format!("{error:#}"));
            }
            return;
        }
    };
    let app = application().with_assets(launcher_assets::LauncherAssets::new(&root));
    app.run(move |cx: &mut App| {
        if let Err(error) = cx.text_system().add_fonts(vec![
            std::borrow::Cow::Borrowed(include_bytes!("../assets/MonaspaceNeon-Regular.otf")),
            std::borrow::Cow::Borrowed(include_bytes!("../assets/MonaspaceNeon-Bold.otf")),
        ]) {
            eprintln!("Could not load Monaspace Neon: {error:#}");
        }
        cx.on_window_closed(|cx, _| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();
        #[cfg(all(feature = "ui-verify", feature = "shinra-preview"))]
        if render_meter {
            let output = render.expect("Meter output path");
            let controller = std::sync::Arc::new(std::sync::Mutex::new(controller));
            let exercise = render_page == "exercise";
            let mut compact_handle = None;
            let mut settings_handle = None;
            let popup_controller = render_notification.then(|| controller.clone());
            if render_notification {
                // The app would quit when the check closes the only window.
                crate::meter_settings::MeterSettings::open_page(controller.clone(), 0, 0, false, cx)
                    .expect("Opening settings preview");
            }
            // SHINRA_VERIFY_EVENTS=<class>:<rule> draws the alerts window instead, and
            // SHINRA_VERIFY_SEARCH opens its options and searches for a buff;
            // SHINRA_VERIFY_HEIGHT shows what is below the fold.
            let events = std::env::var("SHINRA_VERIFY_EVENTS").ok().and_then(|at| {
                let (class, rule) = at.split_once(':')?;
                Some((class.parse().ok()?, rule.parse().ok()?))
            });
            let handle: gpui::AnyWindowHandle = if let Some((class, rule)) = events {
                let handle = crate::meter_events_editor::Editor::open_at(controller, class, rule, false, cx)
                    .expect("Opening alerts preview");
                if let Ok(text) = std::env::var("SHINRA_VERIFY_SEARCH") {
                    let _ = handle.update(cx, |view, window, cx| view.preview_search(text, window, cx));
                }
                let height = std::env::var("SHINRA_VERIFY_HEIGHT")
                    .ok()
                    .and_then(|height| height.parse::<f32>().ok())
                    .unwrap_or(700.);
                let _ = handle.update(cx, |_, window, _| window.resize(size(px(1000.), px(height))));
                handle.into()
            } else if let Some(page) = render_page.strip_prefix("game-menu:") {
                let (id, page) = page.split_once(':').unwrap_or((page, ""));
                let controller = std::sync::Arc::try_unwrap(controller).ok().expect("Only this uses the profile").into_inner().unwrap();
                let launcher = cx.new(|cx| desktop_ui::Launcher::new(controller, true, cx));
                let ask = launcher.update(cx, |launcher, cx| launcher.game_menu(id, None, cx));
                let handle = crate::game_menu::GameMenu::open_at(ask, 0, false, cx)
                    .expect("Opening game menu preview");
                let _ = handle.update(cx, |view, window, cx| {
                    view.preview(page, cx);
                    window.resize(size(px(1000.), px(680.)));
                });
                handle.into()
            } else if let Some(page) = render_page.strip_prefix("overlay:") {
                crate::mod_overlays::preview(&root, page, cx).expect("Opening overlay preview")
            } else if let Some(page) = render_page.strip_prefix("settings:") {
                let handle = crate::meter_settings::MeterSettings::open_page(controller, 0, page.parse().unwrap_or(0), false, cx).expect("Opening settings preview");
                settings_handle=Some(handle);
                handle.into()
            } else if render_notification {
                crate::meter_notify::Popup::render_fixture(controller, cx)
                    .expect("Opening hidden Shinra notification")
                    .into()
            } else if render_player {
                let handle =
                    crate::meter_details::DetailsWindow::open_visible(controller, None, false, cx)
                        .expect("Opening hidden player details");
                let _ = handle.update(cx, |view, _, cx| view.render_fixture(cx));
                handle.into()
            } else {
                let handle = crate::meter::MeterWindow::open_visible(controller, false, cx)
                    .expect("Opening hidden native meter");
                let _ = handle.update(cx, |view, _, cx| view.render_fixture(cx));
                compact_handle = Some(handle);
                handle.into()
            };
            cx.spawn(async move |cx| {
                if render_notification || std::env::var_os("SHINRA_VERIFY_EVENTS").is_some() {
                    // The names take a while to read, and the icons load once they were drawn.
                    for wait in [5000, 1500] {
                        cx.background_executor().timer(std::time::Duration::from_millis(wait)).await;
                        let _ = cx.update_window(handle, |_, window, cx| {
                            let _ = window.draw(cx);
                        });
                    }
                }
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(500))
                    .await;
                if render_notification && std::env::var_os("SHINRA_VERIFY_PLACES").is_some() {
                    let result = crate::meter_notify::exercise_places(popup_controller.expect("Set for notifications"), cx).await;
                    std::fs::write(output.with_extension("places.txt"), format!("{result:?}")).unwrap();
                }
                if let Some(settings) = settings_handle.filter(|_| std::env::var_os("SHINRA_VERIFY_CONTROLS").is_some()) {
                    let result=crate::meter_settings::exercise_settings(settings,cx);
                    std::fs::write(output.with_extension("controls.txt"),format!("{result:?}")).unwrap();
                }
                if exercise {
                    if let Some(compact) = compact_handle {
                        if let Err(error) =
                            crate::meter::exercise_meter_geometry(compact, &output, cx).await
                        {
                            std::fs::write(
                                output.with_extension("checks-error.txt"),
                                format!("{error:#}"),
                            )
                            .ok();
                        }
                    }
                }
                let result = cx.update_window(handle, |_, window, cx| {
                    let _ = window.draw(cx);
                    window.render_to_image()?.save(&output)?;
                    Ok::<_, anyhow::Error>(())
                });
                if let Ok(Err(error)) = result {
                    std::fs::write(output.with_extension("error.txt"), format!("{error:#}")).ok();
                }
                let _ = cx.update(|cx| cx.quit());
            })
            .detach();
            return;
        }
        let bounds = Bounds::centered(None, size(px(1295.), px(708.)), cx);
        let hidden = render.is_some();
        #[cfg(feature = "ui-verify")]
        let exercise = render_page == "exercise";
        #[cfg(feature = "ui-verify")]
        let review_gear = render_page == "gear-running";
        #[cfg(feature = "ui-verify")]
        let review_fast_connect_help = render_page == "fast-connect-help";
        #[cfg(feature = "ui-verify")]
        let review_live_update = render_page == "update-live";
        let handle = cx
            .open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    titlebar: None,
                    window_background: WindowBackgroundAppearance::Transparent,
                    window_min_size: Some(size(px(900.), px(600.))),
                    show: !hidden,
                    focus: !hidden,
                    is_resizable: true,
                    is_minimizable: true,
                    app_id: Some("tera.toolbox.native".into()),
                    ..Default::default()
                },
                move |window, cx| {
                    cx.new(|cx| {
                        window.set_window_title("TERA Toolbox");
                        if let Err(error) = app_icon::apply(window) {
                            controller.note("WARN", format!("[launcher] App icon: {error:#}"));
                        }
                        let mut view = Launcher::new(controller, hidden, cx);
                        if hidden {
                            let page = if render_page == "fast-connect-help" { "settings" } else { &render_page };
                            view.verification_page(page, cx);
                        }
                        if !hidden {
                            gpui::Focusable::focus_handle(&view, cx).focus(window, cx);
                        }
                        let weak = cx.weak_entity();
                        window.on_window_should_close(cx, move |_, cx| {
                            let _ = weak.update(cx, |view, cx| view.request_close(cx));
                            false
                        });
                        view
                    })
                },
            )
            .expect("Opening native GPUI window");
        if !hidden {
            toolbox_native::disk_space::shrink_in_background(&root);
        }
        // GPUI defers placement of hidden Windows windows until first show.
        // Resize explicitly so offscreen reviews use the requested client size.
        #[cfg(feature = "ui-verify")]
        if hidden {
            // TOOLBOX_UI_REVIEW_WIDTH reviews narrow windows (the minimum is 900);
            // TOOLBOX_UI_REVIEW_HEIGHT shows what is below the fold.
            let width = std::env::var("TOOLBOX_UI_REVIEW_WIDTH")
                .ok()
                .and_then(|width| width.parse::<f32>().ok())
                .map_or(1295., |width| width.clamp(900., 1295.));
            let height = std::env::var("TOOLBOX_UI_REVIEW_HEIGHT")
                .ok()
                .and_then(|height| height.parse::<f32>().ok())
                .map_or(708., |height| height.clamp(600., 1400.));
            let _ = handle.update(cx, |_, window, _| window.resize(size(px(width), px(height))));
        }
        #[cfg(feature = "ui-verify")]
        if let Some(output) = render {
            cx.spawn(async move |cx| {
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(700))
                    .await;
                // A real release metadata check: wait (up to a minute) for it to finish.
                for _ in 0..240 {
                    if !review_live_update
                        || !handle.update(cx, |view, _, _| view.update_busy()).unwrap_or(false)
                    {
                        break;
                    }
                    cx.background_executor()
                        .timer(std::time::Duration::from_millis(250))
                        .await;
                }
                if review_fast_connect_help {
                    let _ = cx.update_window(handle.into(), |_, window, cx| {
                        let _ = window.draw(cx);
                        window.dispatch_event(
                            gpui::PlatformInput::MouseMove(gpui::MouseMoveEvent {
                                position: gpui::point(px(182.), px(499.)),
                                ..Default::default()
                            }),
                            cx,
                        );
                        let _ = window.draw(cx);
                    });
                    cx.background_executor()
                        .timer(std::time::Duration::from_millis(900))
                        .await;
                }
                if exercise {
                    if let Err(error) = desktop_ui::exercise_launcher(handle, &output, cx).await {
                        std::fs::write(
                            output.with_extension("checks-error.txt"),
                            format!("{error:#}"),
                        )
                        .ok();
                    }
                }
                let result = cx.update_window(handle.into(), |_, window, cx| {
                    let _ = window.draw(cx);
                    window.render_to_image()?.save(&output)?;
                    Ok::<_, anyhow::Error>(())
                });
                let _ = handle.update(cx, |view, window, _| {
                    app_icon::verify(window, &output)?;
                    view.write_verification(&output)
                });
                if review_fast_connect_help {
                    let _ = cx.update_window(handle.into(), |_, window, cx| {
                        window.dispatch_event(
                            gpui::PlatformInput::MouseMove(gpui::MouseMoveEvent {
                                position: gpui::point(px(240.), px(520.)),
                                ..Default::default()
                            }),
                            cx,
                        );
                        let _ = window.draw(cx);
                        window.render_to_image()?.save(output.with_extension("away.png"))?;
                        Ok::<_, anyhow::Error>(())
                    });
                }
                if review_gear {
                    cx.background_executor()
                        .timer(std::time::Duration::from_millis(240))
                        .await;
                    let _ = cx.update_window(handle.into(), |_, window, cx| {
                        let _ = window.draw(cx);
                        window
                            .render_to_image()?
                            .save(output.with_extension("frame2.png"))?;
                        Ok::<_, anyhow::Error>(())
                    });
                    let _ = handle.update(cx, |view, _, cx| {
                        view.preview_stop_gear(cx);
                    });
                    let _ = cx.update_window(handle.into(), |_, window, cx| {
                        let _ = window.draw(cx);
                        window
                            .render_to_image()?
                            .save(output.with_extension("stopped.png"))?;
                        Ok::<_, anyhow::Error>(())
                    });
                }
                if let Ok(Err(error)) = result {
                    std::fs::write(output.with_extension("error.txt"), format!("{error:#}")).ok();
                }
                let _ = handle.update(cx, |view, _, cx| view.close(cx));
            })
            .detach();
        } else {
            cx.activate(true);
        }
        #[cfg(not(feature = "ui-verify"))]
        {
            let _ = handle;
            cx.activate(true);
        }
    });
}
