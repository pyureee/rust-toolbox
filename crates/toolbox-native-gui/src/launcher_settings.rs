// Settings: the look of the sidebar, Fast Connect, the log, the window and updates.
/// One section of Settings: its icon, name and description on the left, its controls on the
/// right. `stacked` puts the controls below the name, when there is no room beside it.
fn settings_band(
    icon: &str,
    title: &'static str,
    detail: impl IntoElement,
    controls: gpui::Div,
    stacked: bool,
) -> gpui::Div {
    let name = div()
        .flex()
        .flex_col()
        .gap(px(5.))
        .pt(px(1.))
        .child(div().text_size(px(17.)).line_height(px(23.)).font_weight(FontWeight::SEMIBOLD).child(title))
        .child(
            div()
                .when(!stacked, |d| d.max_w(px(252.)))
                .text_size(px(14.))
                .line_height(px(20.))
                .text_color(rgb(slate::muted()))
                .child(detail),
        );
    let controls = controls.min_w_0().flex().flex_col().gap(px(10.));
    div()
        .w_full()
        .flex()
        .items_start()
        .gap(px(13.))
        .px(px(4.))
        .py(px(20.))
        .border_t_1()
        .border_color(rgb(slate::rule()))
        .child(
            div().w(px(47.)).flex_shrink_0().child(
                div()
                    .size(px(42.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_full()
                    .bg(rgb(slate::well()))
                    .child(slate::icon(icon, slate::ink(), 21.)),
            ),
        )
        .map(|d| {
            if stacked {
                d.child(div().flex_1().min_w_0().flex().flex_col().gap(px(14.)).child(name).child(controls))
            } else {
                d.child(name.w(px(300.)).flex_shrink_0()).child(controls.flex_1().pl(px(22.)))
            }
        })
}
/// A setting that is on or off. Its text can be pressed too.
fn settings_switch(
    id: &'static str,
    title: &'static str,
    detail: Option<&'static str>,
    on: bool,
    cx: &mut Context<Launcher>,
    change: fn(&mut Launcher, &mut Context<Launcher>),
) -> impl IntoElement {
    div()
        .id(SharedString::from(format!("{id}-row")))
        .debug_selector(|| format!("{id}-row"))
        .w_full()
        .flex()
        .items_center()
        .gap(px(16.))
        .cursor_pointer()
        .on_click(cx.listener(move |view, _, _, cx| change(view, cx)))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(2.))
                .child(div().text_size(px(15.)).line_height(px(21.)).font_weight(FontWeight::MEDIUM).child(title))
                .children(detail.map(settings_hint)),
        )
        .child(
            slate::switch_button(id, on, false)
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(cx.listener(move |view, _, _, cx| {
                    cx.stop_propagation();
                    change(view, cx)
                })),
        )
}
/// A smaller line below a setting.
fn settings_hint(text: impl Into<SharedString>) -> gpui::Div {
    div().text_size(px(13.)).line_height(px(18.)).text_color(rgb(slate::muted())).child(text.into())
}
/// What came of something: an icon and a text.
fn settings_result(name: Option<&str>, color: u32, text: impl Into<SharedString>) -> gpui::Div {
    div()
        .min_w_0()
        .flex()
        .items_center()
        .gap(px(7.))
        .children(name.map(|name| slate::icon(name, color, 16.)))
        .child(settings_hint(text).min_w_0().text_color(rgb(color)))
}
impl Launcher {
    fn sync_colors(&mut self, cx: &mut Context<Self>) {
        let tint = self.tint();
        for (input, value) in self.colors.iter().zip([
            format!("#{tint:06X}"),
            (tint >> 16 & 255).to_string(),
            (tint >> 8 & 255).to_string(),
            (tint & 255).to_string(),
        ]) {
            if input.read(cx).text != value {
                input.update(cx, |input, cx| input.set_text(value, cx));
            }
        }
        cx.notify();
    }
    fn appearance(&mut self, color: String, transparency: u8, cx: &mut Context<Self>) {
        let result = self
            .controller
            .lock()
            .unwrap()
            .set_appearance(&color, transparency);
        match result {
            Ok(()) => {
                let state = self.controller.lock().unwrap().snapshot();
                self.adopt_state(state);
                self.appearance_error = None;
                self.sync_colors(cx);
            }
            Err(error) => self.appearance_error = Some(format!("{error:#}")),
        }
        cx.notify();
    }
    fn apply_color_input(&mut self, index: usize, cx: &mut Context<Self>) {
        let value = self.colors[index].read(cx).text.trim().to_owned();
        let result = if index == 0 {
            let hex = value.trim_start_matches('#');
            if hex.len() == 6 && hex.bytes().all(|c| c.is_ascii_hexdigit()) {
                Ok(format!("#{}", hex.to_uppercase()))
            } else {
                Err("Enter a six-digit HEX color.")
            }
        } else if let Ok(channel) = value.parse::<u8>() {
            let shift = (3 - index) * 8;
            let tint = (self.tint() & !(255 << shift)) | (u32::from(channel) << shift);
            Ok(format!("#{tint:06X}"))
        } else {
            Err("RGB values must be 0 to 255.")
        };
        match result {
            Ok(color) if color != self.state.theme_color => {
                self.appearance(color, self.state.transparency, cx)
            }
            Ok(_) => {
                self.appearance_error = None;
                cx.notify();
            }
            Err(error) => {
                self.appearance_error = Some(error.into());
                self.sync_colors(cx);
            }
        }
    }
    fn pick_color(&mut self, window: &Window, cx: &mut Context<Self>) {
        if self.color_picker_open {
            return;
        }
        let owner = match crate::launcher_window::handle(window) {
            Ok(owner) => owner,
            Err(error) => {
                self.appearance_error = Some(format!("{error:#}"));
                cx.notify();
                return;
            }
        };
        self.color_picker_open = true;
        let tint = self.tint();
        cx.spawn(async move |view, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { crate::launcher_window::choose_color(owner, tint) })
                .await;
            let _ = view.update(cx, |view, cx| {
                view.color_picker_open = false;
                match result {
                    Ok(Some(color)) => {
                        view.appearance(format!("#{color:06X}"), view.state.transparency, cx)
                    }
                    Ok(None) => {}
                    Err(error) => view.appearance_error = Some(format!("{error:#}")),
                }
                cx.notify();
            });
        })
        .detach();
    }
    fn move_slider(&mut self, position: Point<Pixels>, cx: &mut Context<Self>) {
        if let Some(bounds) = self.slider_bounds {
            let value = (f32::from(position.x - bounds.left()) / f32::from(bounds.size.width)
                * 100.)
                .round()
                .clamp(0., 100.) as u8;
            self.preview_transparency = Some(value);
            cx.notify();
        }
    }
    fn finish_slider(&mut self, cx: &mut Context<Self>) {
        self.slider_dragging = false;
        if let Some(value) = self.preview_transparency.take() {
            self.appearance(self.state.theme_color.clone(), value, cx);
        }
    }
    fn toggle_clean_start(&mut self, cx: &mut Context<Self>) {
        let enabled = !self.state.clean_start;
        let result = self.controller.lock().unwrap().set_clean_start(enabled);
        match result {
            Ok(()) => self.state.clean_start = enabled,
            Err(error) => self.appearance_error = Some(format!("{error:#}")),
        }
        cx.notify();
    }
    fn toggle_minimize_on_close(&mut self, cx: &mut Context<Self>) {
        let enabled = !self.state.minimize_on_close;
        let result = self.controller.lock().unwrap().set_minimize_on_close(enabled);
        match result {
            Ok(()) => self.state.minimize_on_close = enabled,
            Err(error) => self.appearance_error = Some(format!("{error:#}")),
        }
        cx.notify();
    }
    fn toggle_dark_mode(&mut self, cx: &mut Context<Self>) {
        let enabled = !self.state.dark_mode;
        let result = self.controller.lock().unwrap().set_dark_mode(enabled);
        match result {
            Ok(()) => {
                self.state.dark_mode = enabled;
                slate::set_dark(enabled);
                self.mod_rows.clear();
                self.log_rows_cache = None;
                if let Some(editor) = self.mod_settings_tab.as_ref().and_then(|tab| tab.editor.clone()) {
                    editor.update(cx, |editor, cx| editor.set_slate(cx));
                }
            }
            Err(error) => self.appearance_error = Some(format!("{error:#}")),
        }
        cx.notify();
    }

    fn appearance_band(&self, stacked: bool, cx: &mut Context<Self>) -> gpui::Div {
        let swatch = div()
            .id("theme-color-picker")
            .debug_selector(|| "theme-color-picker".into())
            .size(px(37.))
            .flex_shrink_0()
            .rounded_full()
            .border_1()
            .border_color(slate::alpha(slate::ink(), 0.25))
            .bg(rgb(self.tint()))
            .cursor_pointer()
            .tab_index(0)
            .focus_visible(slate::ring)
            .tooltip(crate::meter_tooltip::text("Pick a color"))
            .on_click(cx.listener(|view, _, window, cx| view.pick_color(window, cx)));
        let mut fields = div().flex().flex_wrap().items_center().gap(px(13.)).child(swatch);
        for (index, label) in ["HEX", "R", "G", "B"].into_iter().enumerate() {
            fields = fields.child(
                div()
                    .flex()
                    .flex_shrink_0()
                    .items_center()
                    .gap(px(7.))
                    .font_family(slate::MONO)
                    .text_size(px(13.))
                    .text_color(rgb(slate::muted()))
                    .child(label)
                    .child(
                        slate::input()
                            .w(px(if index == 0 { 100. } else { 55. }))
                            .child(div().flex_1().min_w_0().child(self.colors[index].clone())),
                    ),
            );
        }
        let entity = cx.entity();
        let value = self.preview_transparency.unwrap_or(self.state.transparency);
        let part = f32::from(value) / 100.;
        let slider = div()
            .id("transparency-slider")
            .debug_selector(|| "transparency-slider".into())
            .flex_1()
            .min_w_0()
            .h(px(24.))
            .flex()
            .items_center()
            .relative()
            .rounded_full()
            .cursor_pointer()
            .track_focus(&self.slider_focus.clone().tab_index(0).tab_stop(true))
            .focus_visible(slate::ring)
            .child(
                canvas(
                    move |bounds, _, cx| {
                        entity.update(cx, |view, _| view.slider_bounds = Some(bounds));
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .size_full(),
            )
            .child(slate::bar(part, 6.))
            .child(
                div()
                    .absolute()
                    .left(relative(part))
                    .ml(px(-8.))
                    .size(px(16.))
                    .rounded_full()
                    .bg(rgb(slate::rust())),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|view, event: &gpui::MouseDownEvent, window, cx| {
                    view.slider_focus.focus(window, cx);
                    view.slider_dragging = true;
                    view.move_slider(event.position, cx);
                    cx.stop_propagation();
                }),
            )
            .on_key_down(cx.listener(|view, event: &KeyDownEvent, _, cx| {
                let delta = match event.keystroke.key.as_str() {
                    "left" | "down" => -1,
                    "right" | "up" => 1,
                    _ => return,
                };
                let value = (i16::from(view.state.transparency) + delta).clamp(0, 100) as u8;
                view.appearance(view.state.theme_color.clone(), value, cx);
                cx.stop_propagation();
            }));
        let transparency = div()
            .flex()
            .items_center()
            .gap(px(20.))
            .child("Transparency")
            .child(slider)
            .child(
                div()
                    .w(px(38.))
                    .flex_shrink_0()
                    .flex()
                    .justify_end()
                    .font_family(slate::MONO)
                    .child(format!("{value}%")),
            );
        settings_band(
            "palette",
            "Appearance",
            "The color and transparency of the left sidebar. Changes show at once.",
            div()
                .child(fields)
                .child(transparency)
                .children(self.appearance_error.clone().map(|error| settings_result(Some("alert"), slate::bad(), error))),
            stacked,
        )
    }

    fn fast_connect_band(&self, stacked: bool, cx: &mut Context<Self>) -> gpui::Div {
        let enabled = self.fast_connect.enabled;
        let automatic = self.fast_connect.target_rtt_ms == 0;
        let mode = slate::segments()
            .child(
                slate::segment("fast-connect-auto", automatic)
                    .child("Lowest ping (auto)")
                    .on_click(cx.listener(|view, _, _, cx| view.save_fast_connect(None, Some(0), cx))),
            )
            .child(
                slate::segment("fast-connect-target", !automatic)
                    .child("Target ping")
                    .on_click(cx.listener(|view, _, window, cx| {
                        if view.fast_connect_text.read(cx).text.trim().is_empty() {
                            // A target needs a number first: put the cursor there.
                            view.fast_connect_text.read(cx).focus.clone().focus(window, cx);
                            cx.notify();
                        } else {
                            view.save_fast_connect_target(cx);
                        }
                    })),
            );
        // Goes below the segments as a whole when there is no room beside them.
        let target = div()
            .flex_1()
            .min_w(px(250.))
            .flex()
            .items_center()
            .gap(px(10.))
            .child(
                slate::input()
                    .w(px(130.))
                    .flex_shrink_0()
                    .font_family(slate::MONO)
                    .child(div().flex_1().min_w_0().child(self.fast_connect_text.clone())),
            )
            .child("ms")
            .child(div().flex_1())
            .child(
                slate::button("fast-connect-save", Kind::Primary, true)
                    .child("Save")
                    .on_click(cx.listener(|view, _, _, cx| view.save_fast_connect_target(cx))),
            );
        let current = match self.fast_connect.target_rtt_ms {
            0 => "lowest ping (auto)".to_owned(),
            ms => format!("target {ms} ms"),
        };
        settings_band(
            "zap",
            "Fast Connect",
            "Tries several connections when you log in and keeps a fast one. If none meets the target, it keeps the best it found.",
            div()
                .child(settings_switch("fast-connect-toggle", "Enable Fast Connect", None, enabled, cx, |view, cx| {
                    view.save_fast_connect(Some(!view.fast_connect.enabled), None, cx)
                }))
                .child(div().flex().flex_wrap().items_center().gap(px(10.)).child(mode).child(target))
                .child(settings_hint(format!(
                    "Current mode: {current}{}",
                    if enabled { "" } else { " · Fast Connect is off" }
                )))
                .children(self.fast_connect_message.as_ref().map(|(error, message)| {
                    let (name, color) = if *error { ("alert", slate::bad()) } else { ("check", slate::good()) };
                    settings_result(Some(name), color, message.clone())
                })),
            stacked,
        )
    }

    /// What the search for a new version found, and the button for it.
    fn update_result(&self, cx: &mut Context<Self>) -> Option<gpui::Div> {
        let running = self.state.engine.is_some();
        let status = match &self.update_status {
            UpdateStatus::Idle => return None,
            UpdateStatus::Checking => {
                settings_result(None, slate::muted(), "Checking GitHub for a newer version…")
            }
            UpdateStatus::NotConfigured => {
                settings_result(None, slate::muted(), "Update checks aren't set up in this build yet.")
            }
            UpdateStatus::UpToDate => {
                settings_result(Some("check"), slate::good(), "You have the latest version.")
            }
            UpdateStatus::Available { latest, notes, page, .. } => {
                let url = page.clone();
                div()
                    .flex()
                    .flex_col()
                    .gap(px(3.))
                    .child(settings_result(None, slate::ink(), format!("v{latest} available · {notes}")))
                    .child(div().flex().child(
                        div()
                            .id("about-release-notes")
                            .debug_selector(|| "about-release-notes".into())
                            .cursor_pointer()
                            .tab_index(0)
                            .focus_visible(slate::ring)
                            .text_size(px(13.))
                            .text_color(rgb(slate::rust()))
                            .underline()
                            .child("Full release notes")
                            .on_click(move |_, _, cx| cx.open_url(&url)),
                    ))
            }
            UpdateStatus::Downloading { latest, transfer } => {
                download_line(app_download(latest, *transfer), *transfer, false)
            }
            UpdateStatus::Ready { version } => settings_result(
                Some("check"),
                slate::good(),
                if running {
                    format!("v{version} is ready. Stop Toolbox to install and restart.")
                } else {
                    format!("v{version} is ready to install.")
                },
            ),
            UpdateStatus::Failed(error) => {
                settings_result(Some("alert"), slate::bad(), format!("{}.", error.trim_end_matches('.')))
            }
        };
        let action = match &self.update_status {
            UpdateStatus::Available { download: Some(_), .. } => Some(
                slate::button("about-download", Kind::Primary, true)
                    .child(slate::icon("download", slate::on_primary(), 17.))
                    .child("Download Update")
                    .on_click(cx.listener(|view, _, _, cx| {
                        view.update_banner = false;
                        view.download_update(cx);
                    })),
            ),
            UpdateStatus::Available { page, .. } => {
                let url = page.clone();
                Some(
                    slate::button("about-open-release", Kind::Primary, true)
                        .child("Open release page")
                        .on_click(move |_, _, cx| cx.open_url(&url)),
                )
            }
            UpdateStatus::Downloading { transfer, .. } => Some(
                slate::button("about-progress", Kind::Primary, false).child(
                    transfer
                        .percent()
                        .map_or_else(|| "Downloading...".to_owned(), |percent| format!("Downloading {percent}%")),
                ),
            ),
            UpdateStatus::Ready { .. } => {
                let can_restart = !running && self.update_install.is_some();
                Some(
                    slate::button("restart-to-update", Kind::Primary, can_restart)
                        .child(slate::icon("refresh", slate::on_primary(), 17.))
                        .child("Install and Restart")
                        .when(can_restart, |b| {
                            b.on_click(cx.listener(|view, _, _, cx| view.restart_to_update(cx)))
                        }),
                )
            }
            _ => None,
        };
        // With little room the button goes below what needs the width.
        let least = match self.update_status {
            UpdateStatus::Available { .. } | UpdateStatus::Downloading { .. } => 330.,
            _ => 0.,
        };
        Some(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(16.))
                .child(status.flex_1().min_w(px(least)))
                .children(action),
        )
    }
    fn about_band(&self, stacked: bool, cx: &mut Context<Self>) -> gpui::Div {
        let profile = self.state.profile.clone();
        let folder = settings_hint(profile.display().to_string());
        let version = format!(
            "Rust Toolbox v{}{}",
            env!("CARGO_PKG_VERSION"),
            if crate::elevation::is_admin() { " · running as administrator" } else { "" },
        );
        let busy = self.update_status.busy() || matches!(self.update_status, UpdateStatus::Ready { .. });
        let checking = self.update_status == UpdateStatus::Checking;
        let buttons = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(10.))
            .child(
                slate::button("check-for-updates", Kind::Outline, !busy)
                    .child(slate::icon("refresh", slate::ink(), 17.))
                    .child(if checking { "Checking…" } else { "Check for updates" })
                    .when(!busy, |b| b.on_click(cx.listener(|view, _, _, cx| view.check_for_updates(true, cx)))),
            )
            .child(
                slate::button("show-toolbox-folder", Kind::Outline, true)
                    .child(slate::icon("folder", slate::ink(), 17.))
                    .child("Show Toolbox folder")
                    .on_click(move |_, _, cx| cx.reveal_path(&profile)),
            );
        settings_band(
            "info",
            "About",
            version,
            div()
                // The saved value is the other way around: that they are off.
                .child(settings_switch(
                    "turn-off-auto-updates",
                    "Automatic updates",
                    None,
                    !self.state.auto_updates_off,
                    cx,
                    Self::toggle_auto_updates,
                ))
                .child(buttons)
                .children(self.update_result(cx))
                .child(folder),
            stacked,
        )
    }

    fn settings_page(&self, f: Frame, _: &Window, cx: &mut Context<Self>) -> AnyElement {
        // The colors and the ping need this much beside the names.
        let stacked = f.page < 840.;
        let log = settings_band(
            "terminal-box",
            "Log",
            "Manage session history.",
            div().child(settings_switch(
                "clean-start",
                "Clear the log every time you press Start",
                Some("Each session starts with an empty log."),
                self.state.clean_start,
                cx,
                Self::toggle_clean_start,
            )),
            stacked,
        );
        let window = settings_band(
            "window",
            "Window",
            "Control what happens on close.",
            div().child(settings_switch(
                "minimize-on-close",
                "Minimize to tray on close",
                Some("Closing the window hides it to the system tray instead of exiting. Quit from the tray icon or Ctrl+Q."),
                self.state.minimize_on_close,
                cx,
                Self::toggle_minimize_on_close,
            )),
            stacked,
        );
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(
                slate::heading("Settings", None).child(
                    slate::button("reset-appearance", Kind::Outline, true)
                        .child(slate::icon("reset", slate::ink(), 17.))
                        .child("Reset appearance")
                        .on_click(cx.listener(|view, _, _, cx| {
                            let (color, transparency) = toolbox_native::frontend::DEFAULT_LOOK;
                            view.appearance(color.into(), transparency, cx);
                        })),
                ),
            )
            .child(
                div()
                    .id("settings-scroll")
                    .flex_1()
                    .min_h_0()
                    // Room for the ring around a switch at the edge.
                    .mx(px(-10.))
                    .px(px(10.))
                    .overflow_y_scroll()
                    .child(self.appearance_band(stacked, cx))
                    .child(self.fast_connect_band(stacked, cx))
                    .child(log)
                    .child(window)
                    .child(self.about_band(stacked, cx)),
            )
            .into_any_element()
    }
}
