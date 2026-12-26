// My Mods: the list, and the panel with one mod's details and actions.

/// A word beside a mod's name.
fn tag_chip(tag: &'static str) -> gpui::Div {
    let (fill, ink) = match tag {
        "Preview" => (rgb(slate::offer_well()).into(), slate::offer_ink()),
        "Check config" | "Port pending" => (rgb(slate::warn_fill()).into(), slate::warn()),
        _ => (slate::alpha(slate::ink(), 0.07), slate::muted()),
    };
    div()
        .flex_shrink_0()
        .h(px(22.))
        .px(px(9.))
        .flex()
        .items_center()
        .rounded_full()
        .bg(fill)
        .text_size(px(12.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(rgb(ink))
        .child(tag)
}
/// Opens a folder directly in Explorer (inside the folder, rather than selecting it in its parent).
fn open_directory(path: &std::path::Path) {
    #[cfg(windows)]
    {
        let _ = std::process::Command::new("explorer.exe").arg(path).spawn();
    }
    #[cfg(not(windows))]
    {
        let _ = path;
    }
}
/// The round place of a mod's icon in the list.
fn icon_well(name: &str, selected: bool) -> gpui::Div {
    div()
        .size(px(42.))
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .rounded_full()
        .border_1()
        .border_color(rgb(if selected { slate::peach_edge() } else { slate::rule() }))
        .when(selected, |d| d.bg(rgb(slate::peach_well())))
        .child(slate::icon(name, if selected { slate::peach_ink() } else { slate::ink() }, 21.))
}
/// A line of the panel that does something when pressed. Its handler must check `on` itself.
fn panel_action(id: String, name: &str, text: impl Into<SharedString>, ink: u32, on: bool) -> gpui::Stateful<gpui::Div> {
    let selector = id.clone();
    div()
        .debug_selector(move || selector)
        .id(SharedString::from(id))
        .w_full()
        .h(px(53.))
        .flex_shrink_0()
        .flex()
        .items_center()
        .gap(px(11.))
        .border_b_1()
        .border_color(slate::hairline())
        .text_size(px(15.))
        .font_weight(FontWeight::MEDIUM)
        .text_color(rgb(ink))
        .child(slate::icon(name, ink, 16.))
        .child(div().flex_1().min_w_0().truncate().child(text.into()))
        .child(slate::icon("chevron-right", ink, 16.))
        .when(!on, |d| d.opacity(0.4).cursor_default())
        .when(on, |d| d.cursor_pointer().tab_index(0).focus_visible(slate::ring).hover(|s| s.bg(slate::wash())))
}
/// What the list and the panel both say about a mod, and what it can do now.
struct ModFacts {
    id: String,
    name: String,
    tag: Option<&'static str>,
    /// Its saved on/off setting can't be read.
    unreadable: bool,
    core: bool,
    /// The switch of Dynamic Day edits the live effect, not the mod.
    day: bool,
    active: bool,
    /// The switch can't be changed now.
    locked: bool,
    /// Turning it on downloads its files first.
    gets_files: bool,
    has_settings: bool,
    /// The files it can get: what the button says, and their size.
    get: Option<(String, u64)>,
    /// Why things are as they are.
    notes: Vec<&'static str>,
    /// What went wrong last.
    error: Option<String>,
}
impl Launcher {
    fn mod_facts(&self, module: &Module) -> ModFacts {
        let id = module.id.clone();
        let detail = self.state.details.get(&id);
        let disabled = self.busy || self.state.engine.is_some();
        let core = toolbox_native::profile::is_core(&id);
        let supported = module.implementation == "native-fixture"
            || (cfg!(feature = "shinra-preview") && id == "shinra-meter-asura");
        let day = id == "dynamic-day";
        let loaded = self.mod_loaded(module);
        let live_switch =
            toolbox_native::frontend::saved_features::live_switch(&id) && module.enabled && loaded;
        let active = self.mod_active(module);
        // Without its files a mod can't work. Turning it on gets them first.
        let missing = self.state.incomplete.get(&id).copied();
        let gets_files = missing.is_some() && !active;
        let locked = if gets_files {
            self.busy || disabled || !supported
        } else if day {
            self.busy || self.day_busy || self.day_data.is_none() || !loaded
        } else {
            self.busy || (disabled && !live_switch) || core || !supported
        };
        let tag = if core {
            Some("Core")
        } else if !supported {
            Some("Port pending")
        } else if id == "shinra-meter-asura" {
            Some("Preview")
        } else {
            None
        };
        let progress = self.store.of(&id);
        let swapper_emulator = matches!(
            id.as_str(),
            toolbox_native::emulator_swapper::NGSP | toolbox_native::emulator_swapper::PING_REMOVER
        ) && self
            .state
            .modules
            .iter()
            .any(|module| module.id == toolbox_native::emulator_swapper::ID);
        let get = match missing {
            Some(size) => (active || swapper_emulator || progress != store::Progress::Idle)
                .then(|| ("Install".to_owned(), size)),
            None => self.state.mod_updates.get(&id).map(|update| (format!("Update to {}", update.version), 0)),
        };
        let reason = if core {
            Some("Core module: always on.")
        } else if gets_files && !swapper_emulator {
            Some("Its files aren't here yet. Turning it on downloads them first.")
        } else if missing.is_some() {
            Some("This mod needs its files first. Press Install.")
        } else if !supported {
            Some("Native port pending: this mod can't run yet.")
        } else if day {
            Some(if self.day_data.is_none() {
                "Dynamic Day settings are unavailable."
            } else {
                "The switch changes the effect live. Use Mod settings for time and weather."
            })
        } else {
            None
        };
        let flag = self.saved_features.get(id.as_str());
        let unreadable = flag == Some(&saved_features::Flag::Unknown);
        let saved = flag
            .filter(|_| !live_switch || unreadable)
            .and_then(|flag| saved_features::explanation(flag, loaded));
        let stop = (disabled && !day && !live_switch)
            .then_some("Stop Toolbox to turn this mod on/off or remove it. Settings edit live.");
        let failed = if let store::Progress::Failed(error) = progress { Some(error) } else { None };
        ModFacts {
            name: detail.map_or_else(|| id.clone(), |detail| detail.name.clone()),
            tag,
            unreadable,
            core,
            day,
            active,
            locked,
            gets_files,
            has_settings: Self::mod_settings_enabled(&id) && detail.is_some_and(|detail| detail.settings),
            get,
            notes: [reason, saved, stop].into_iter().flatten().collect(),
            error: self.day_error.clone().filter(|_| day).or(failed),
            id,
        }
    }
    /// The mod in the panel. Beside the list the panel starts with the first mod.
    fn inspected(&self, f: Frame, shown: &[usize]) -> Option<&Module> {
        let modules = &self.state.modules;
        self.expanded_mod
            .as_ref()
            .and_then(|id| modules.iter().find(|module| module.id == *id))
            .or_else(|| {
                let first = shown.first().filter(|_| !f.sheet && !self.inspector_closed);
                first.and_then(|&ix| modules.get(ix))
            })
    }
    /// Checks mods for updates, or gets the ones that were found. App updates are in Settings.
    fn mod_updates_button(&self, running: bool, cx: &mut Context<Self>) -> AnyElement {
        use store::Check;
        let count = self.state.mod_updates.len();
        let busy = self.store.check == Check::Checking || self.store.busy();
        let text = match &self.store.check {
            _ if self.store.busy() => "Installing...".to_owned(),
            Check::Checking => "Checking...".to_owned(),
            _ if count > 0 => format!("Update Mods ({count})"),
            _ => "Check for Mod Updates".to_owned(),
        };
        let off = busy || running && count > 0;
        let found = count > 0;
        slate::button("mod-updates", if found { Kind::Primary } else { Kind::Outline }, !off)
            .h(px(38.))
            // The same for every text, so that the buttons stay where they are.
            .min_w(px(184.))
            .child(text)
            .on_click(cx.listener(move |view, _, _, cx| {
                if off {
                    return;
                }
                let ids: Vec<String> = view.state.mod_updates.keys().cloned().collect();
                if ids.is_empty() {
                    view.check_mods(true, cx);
                }
                view.get_mods(ids, cx);
            }))
            .into_any_element()
    }
    /// What came of looking for updates, or how far a download is.
    fn mod_updates_answer(&self, narrow: bool, running: bool) -> Option<gpui::Div> {
        use store::Check;
        if let Some((title, transfer)) = self.mod_download() {
            return Some(download_line(title, transfer, narrow));
        }
        let count = self.state.mod_updates.len();
        let (answer, ink) = match &self.store.check {
            _ if count > 0 && running => ("Stop Toolbox to update mods.".to_owned(), slate::muted()),
            Check::UpToDate if count == 0 => ("Your mods are up to date.".to_owned(), slate::muted()),
            Check::Failed(error) if count == 0 => (format!("Couldn't check: {error}"), slate::bad()),
            _ => return None,
        };
        Some(div().text_size(px(13.)).line_height(px(18.)).text_color(rgb(ink)).child(answer))
    }
    /// What the button that gets a mod's files says, and whether it has been pressed already.
    fn get_text(&self, id: &str, label: &str, download: u64) -> (String, bool) {
        use store::{megabytes, Progress};
        match self.store.of(id) {
            Progress::Waiting => ("Waiting".to_owned(), true),
            Progress::Downloading(transfer) => {
                (transfer.percent().map_or_else(|| "Installing...".to_owned(), |percent| format!("{percent}%")), true)
            }
            Progress::Failed(_) => ("Try Again".to_owned(), false),
            Progress::Idle if download > 0 => (format!("{label} ({})", megabytes(download)), false),
            Progress::Idle => (label.to_owned(), false),
        }
    }
    /// The button that adds a mod or gets its files, or how far that is.
    fn get_button(&self, id: &str, label: &str, download: u64, running: bool, cx: &mut Context<Self>) -> AnyElement {
        let (text, working) = self.get_text(id, label, download);
        let on = !running && !working;
        let name = format!("get-{id}");
        let id = id.to_owned();
        div()
            .debug_selector({
                let name = name.clone();
                move || name
            })
            .id(SharedString::from(name))
            .flex_shrink_0()
            .h(px(34.))
            .px(px(15.))
            .flex()
            .items_center()
            .justify_center()
            .rounded_full()
            .whitespace_nowrap()
            .text_size(px(13.))
            .font_weight(FontWeight::SEMIBOLD)
            .when(working, |d| d.bg(slate::alpha(slate::ink(), 0.08)).text_color(rgb(slate::muted())))
            .when(!working, |d| d.bg(rgb(slate::primary())).text_color(rgb(slate::on_primary())))
            .child(text)
            .when(!on, |d| d.cursor_default())
            .when(on, |d| {
                d.cursor_pointer().tab_index(0).focus_visible(slate::ring).hover(|s| s.bg(rgb(slate::primary_hover())))
            })
            .when(running, |d| d.opacity(0.4))
            // What is behind the button can be pressed too.
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(move |view, _, _, cx| {
                cx.stop_propagation();
                view.get_mods(vec![id.clone()], cx);
            }))
            .into_any_element()
    }
    /// Picks which mods are listed, also for the next time the app starts.
    fn show_mods(&mut self, filter: ModFilter, cx: &mut Context<Self>) {
        self.mod_filter = filter;
        let mut controller = self.controller.lock().unwrap();
        if let Err(error) = controller.set_mod_filter(filter) {
            controller.note("WARN", format!("[launcher] Could not save the My Mods filter: {error:#}"));
        }
        cx.notify();
    }
    fn mods_page(&self, f: Frame, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let shown: Vec<usize> = self.mod_filter_cache.as_ref().map_or_else(
            || {
                let all = &self.state.modules;
                self.filtered().into_iter().filter_map(|shown| all.iter().position(|module| std::ptr::eq(module, shown))).collect()
            },
            |(_, _, rows)| rows.clone(),
        );
        let running = self.state.engine.is_some();
        let inspected = self.inspected(f, &shown);
        let panel = inspected.map(|module| self.mod_panel(module, f, window, cx));
        let inspected = inspected.map(|module| module.id.clone());

        let undo = self.state.last_change.is_some();
        // The width of the list, without the space beside it.
        let width = f.page + 2. * (f.side - f.edge) - if panel.is_some() && !f.sheet { Frame::INSPECTOR } else { 0. };
        let root = self.state.profile.join("modules");
        let fallback = self.state.profile.clone();
        let folder = if f.compact || undo && width < 740. {
            slate::icon_button("open-mods-folder", "folder", 18., slate::wash())
                .size(px(38.))
                .border_1()
                .border_color(rgb(slate::rule()))
                .tooltip(crate::meter_tooltip::text("Open folder"))
        } else {
            slate::button("open-mods-folder", Kind::Outline, true)
                .child(slate::icon("folder", slate::ink(), 18.))
                .child("Open folder")
        };
        let heading = slate::heading("My Mods", Some(format!("{} of {}", shown.len(), self.state.modules.len())))
            .when(undo, |d| {
                d.child(
                    slate::button("undo-mod", Kind::Outline, !self.busy)
                        .child("Undo removal")
                        .on_click(cx.listener(|view, _, _, cx| view.perform(Controller::undo_remove, cx))),
                )
            })
            .child(self.mod_updates_button(running, cx))
            .child(folder.on_click(move |_, _, _| open_directory(if root.is_dir() { &root } else { &fallback })));

        let segment = |id: &'static str, text: &'static str, filter: ModFilter, cx: &mut Context<Self>| {
            slate::segment(id, self.mod_filter == filter)
                .child(text)
                .on_click(cx.listener(move |view, _, _, cx| view.show_mods(filter, cx)))
        };
        let toolbar = div()
            .flex_shrink_0()
            .flex()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap(px(12.))
            .child(slate::search(&self.filter, true, window, cx).w(relative(0.48)).min_w(px(260.)))
            .child(
                slate::segments()
                    .child(segment("mod-filter-all", "All", ModFilter::All, cx))
                    .child(segment("mod-filter-enabled", "Enabled", ModFilter::Enabled, cx))
                    .child(segment("mod-filter-disabled", "Disabled", ModFilter::Disabled, cx)),
            );

        let mut list = div().w_full().flex().flex_col();
        if shown.is_empty() {
            let all = slate::button("clear-mod-search", Kind::Outline, true).child("Show all mods").on_click(cx.listener(
                |view, _, _, cx| {
                    view.filter_text.clear();
                    view.filter.update(cx, |input, cx| input.set_text(String::new(), cx));
                    view.show_mods(ModFilter::All, cx);
                },
            ));
            list = list.child(slate::nothing("No mods match.", Some(all.into_any_element())));
        }
        for ix in shown {
            let id = &self.state.modules[ix].id;
            let selected = inspected.as_ref() == Some(id);
            let view = cx.entity();
            // Every row is the same height.
            list = list.child(self.mod_rows.row(Some(id.clone().into()), move |cx| {
                view.update(cx, |view, cx| match view.state.modules.get(ix) {
                    Some(module) => view.mod_row(module, selected, cx),
                    None => div().into_any_element(),
                })
            }));
        }
        if self.state.offers.iter().any(|offer| !offer.installed) {
            list = list.child(
                div()
                    .debug_selector(|| "open-get-mods".into())
                    .id("open-get-mods")
                    .h(px(79.))
                    .flex_shrink_0()
                    .px(px(14.))
                    .flex()
                    .items_center()
                    .gap(px(16.))
                    .rounded(px(13.))
                    .cursor_pointer()
                    .tab_index(0)
                    .focus_visible(slate::ring)
                    .hover(|s| s.bg(slate::wash()))
                    .child(icon_well("plus", false))
                    .child(div().flex_1().text_size(px(16.)).font_weight(FontWeight::SEMIBOLD).child("Get more mods"))
                    .child(slate::icon("chevron-right", slate::muted(), 17.))
                    .on_click(cx.listener(|view, _, _, cx| view.go_to(Tab::Store, cx))),
            );
        }
        let library = div()
            .flex_1()
            .min_w_0()
            .h_full()
            .px(px(f.edge))
            .flex()
            .flex_col()
            .child(heading)
            .child(toolbar)
            .children(self.mod_updates_answer(f.compact, running).map(|answer| answer.flex_shrink_0().mt(px(12.))))
            .children(self.mod_settings_error.clone().map(|message| {
                div().flex_shrink_0().mt(px(12.)).text_size(px(13.)).text_color(rgb(slate::bad())).child(message)
            }))
            .when(running, |d| {
                d.child(
                    slate::notice(
                        "lock",
                        "Stop Toolbox to remove mods or change locked switches. Other switches apply live. Use Reload for disk edits.",
                    )
                    .mt(px(12.)),
                )
            })
            .child(
                div()
                    .id("installed-mods-scroll")
                    .track_scroll(&self.mods_scroll)
                    .mt(px(16.))
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .child(list),
            );
        div().relative().size_full().overflow_hidden().flex().child(library).children(panel).into_any_element()
    }
    /// One mod in the list. Pressing it shows the mod in the panel.
    fn mod_row(&self, module: &Module, selected: bool, cx: &mut Context<Self>) -> AnyElement {
        let facts = self.mod_facts(module);
        let ModFacts { id, active, locked, gets_files, day, .. } = facts;
        let ink = if selected { slate::peach_ink() } else { slate::ink() };
        let toggle = slate::switch_button(format!("toggle-{id}"), active, locked)
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener({
                let id = id.clone();
                move |view, _, _, cx| {
                    // The row behind the switch can be pressed too.
                    cx.stop_propagation();
                    if locked {
                        // Show why the switch is locked instead of doing nothing.
                        view.inspect(&id, cx);
                    } else if gets_files {
                        view.get_and_turn_on(&id, cx);
                    } else if day {
                        view.change_day(serde_json::json!({"enabled": !active}), cx);
                    } else {
                        let id = id.clone();
                        view.perform(move |controller| controller.set_module_enabled(&id, !active), cx);
                    }
                }
            }));
        let name = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_size(px(16.))
                            .line_height(px(24.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(ink))
                            .child(facts.name),
                    )
                    .children(facts.tag.map(tag_chip))
                    .when(facts.unreadable, |d| d.child(tag_chip("Check config"))),
            )
            // Only its start: the panel has all of it.
            .children(facts.error.map(|error| {
                div().truncate().text_size(px(13.)).line_height(px(18.)).text_color(rgb(slate::bad())).child(error)
            }));
        let row = div()
            .debug_selector({
                let id = id.clone();
                move || format!("expand-{id}")
            })
            .id(SharedString::from(format!("expand-{id}")))
            .size_full()
            .px(px(14.))
            .flex()
            .items_center()
            .gap(px(16.))
            .rounded(px(13.))
            .cursor_pointer()
            .tab_index(0)
            .focus_visible(slate::ring)
            .when(selected, |d| d.bg(rgb(slate::peach())))
            .when(!selected, |d| d.hover(|s| s.bg(slate::wash())))
            .child(icon_well(slate::mod_icon(&id), selected))
            .child(name)
            .children(facts.get.map(|(label, size)| {
                self.get_button(&id, &label, size, self.state.engine.is_some(), cx)
            }))
            .child(toggle)
            .child(slate::icon("chevron-right", if selected { ink } else { slate::muted() }, 17.))
            .on_click(cx.listener({
                let id = id.clone();
                move |view, _, _, cx| view.inspect(&id, cx)
            }));
        div()
            .id(SharedString::from(format!("mod-{id}")))
            .w_full()
            .h(px(79.))
            .flex_shrink_0()
            .when(!selected, |d| d.border_b_1().border_color(slate::hairline()))
            .child(row)
            .into_any_element()
    }
    /// The panel with everything about one mod: beside the list, or over it in a small window.
    fn mod_panel(&self, module: &Module, f: Frame, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let facts = self.mod_facts(module);
        let id = facts.id;
        let running = self.state.engine.is_some();
        let detail = self.state.details.get(&id);
        let about = self.state.offers.iter().find(|offer| offer.id == id).map(|offer| offer.about.clone());
        let origin: Vec<String> = detail
            .into_iter()
            .flat_map(|detail| [("Version ", &detail.version), ("by ", &detail.author)])
            .filter(|(_, text)| !text.is_empty())
            .map(|(word, text)| format!("{word}{text}"))
            .collect();
        // Leave the primary action in reach when the inspector also has status notes.
        let art_height = if f.short {
            104.
        } else if !facts.notes.is_empty() || facts.error.is_some() {
            152.
        } else {
            207.
        };
        let picture = if id == "macro-maker" {
            // A bit wider than the space it has: it ends closer to the edge.
            let scale = art_height / 207.;
            gpui::img("slate/keys.png").w(px(288. * scale)).h(px(157. * scale)).flex_shrink_0()
                .when(scale == 1., |d| d.mr(px(-14.))).into_any_element()
        } else {
            slate::icon(slate::mod_icon(&id), slate::off(), 92.).into_any_element()
        };

        let mut actions = div().mt(px(14.)).flex().flex_col();
        if let Some((label, size)) = &facts.get {
            let (text, working) = self.get_text(&id, label, *size);
            let id = id.clone();
            actions = actions.child(
                panel_action(format!("panel-get-{id}"), "download", text, slate::ink(), !running && !working)
                    .on_click(cx.listener(move |view, _, _, cx| view.get_mods(vec![id.clone()], cx))),
            );
        }
        // An operation keeps the controller for itself, so it isn't asked meanwhile.
        let can_reload = running
            && if self.busy {
                module.enabled && module.reloadable
            } else {
                self.controller.lock().is_ok_and(|controller| controller.can_reload_module(&id))
            };
        if can_reload {
            let id = id.clone();
            actions = actions.child(
                panel_action(format!("reload-{id}"), "refresh", "Reload", slate::ink(), true).on_click(cx.listener(
                    move |view, _, _, cx| {
                        let id = id.clone();
                        view.perform(move |controller| controller.reload_module(&id), cx);
                    },
                )),
            );
        }
        if id == "packet-logger" || id == "packet-logger-legacy" {
            actions = actions.child(
                panel_action("open-packet-logger".into(), "terminal-box", "Open Packet Logger", slate::ink(), true).on_click(
                    cx.listener(|view, _, _, cx| {
                        view.show_logger = true;
                        cx.notify();
                    }),
                ),
            );
        }
        #[cfg(feature = "shinra-preview")]
        if id == "shinra-meter-asura" {
            actions = actions.child(
                panel_action("open-native-shinra".into(), "chart", "Open Shinra Meter", slate::ink(), true)
                    .on_click(cx.listener(|view, _, _, cx| view.show_shinra(cx))),
            );
        }
        let settings_open = self.mod_settings_tab.as_ref().is_some_and(|tab| tab.id == id);
        let remove_locked = self.busy || running || facts.core || settings_open || (facts.day && self.day_busy);
        actions = actions.child(
            panel_action(format!("remove-{id}"), "trash", "Remove", slate::rust(), !remove_locked).on_click(cx.listener({
                let id = id.clone();
                move |view, _, _, cx| {
                    if !remove_locked {
                        view.remove_mod(id.clone(), cx);
                    }
                }
            })),
        );

        let body = div()
            .id(SharedString::from(format!("inspector-{id}")))
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .px(px(26.))
            .pb(px(26.))
            .child(div().h(px(art_height)).flex().items_center().justify_center().child(picture))
            .child(div().text_size(px(26.)).line_height(px(32.)).font_weight(FontWeight::BOLD).child(facts.name))
            .when(!origin.is_empty(), |d| {
                d.child(
                    div().mt(px(7.)).text_size(px(14.)).line_height(px(19.)).text_color(rgb(slate::muted())).child(origin.join(" · ")),
                )
            })
            .children(about.filter(|about| !about.is_empty()).map(|about| {
                div().mt(px(19.)).text_size(px(15.)).line_height(px(23.)).text_color(rgb(slate::copy())).child(about)
            }))
            .children(facts.error.map(|error| {
                div().mt(px(14.)).text_size(px(13.)).line_height(px(19.)).text_color(rgb(slate::bad())).child(error)
            }))
            .children(facts.notes.into_iter().map(|note| {
                div().mt(px(14.)).text_size(px(13.)).line_height(px(19.)).text_color(rgb(slate::muted())).child(note)
            }))
            .when(facts.has_settings, |d| {
                d.child(
                    slate::button(SharedString::from(format!("settings-{id}")), Kind::Primary, true)
                        .mt(px(24.))
                        .w_full()
                        .h(px(44.))
                        .text_size(px(15.))
                        .child(slate::icon("sliders", slate::on_primary(), 17.))
                        .child("Mod settings")
                        .on_click(cx.listener(move |view, _, _, cx| view.mod_settings(&id, cx))),
                )
            })
            .child(actions);
        let panel = div()
            .w(px(Frame::INSPECTOR))
            .h_full()
            .flex_shrink_0()
            .flex()
            .flex_col()
            .border_l_1()
            .border_color(rgb(slate::panel_edge()))
            .bg(rgb(slate::parchment()))
            .when(!window.is_maximized(), |d| d.rounded_br(px(14.)))
            .child(
                div()
                    .h(px(64.))
                    .flex_shrink_0()
                    .pt(px(26.))
                    .pl(px(26.))
                    .pr(px(24.))
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(slate::caption("MOD DETAILS"))
                    .child(
                        slate::icon_button("close-inspector", "close", 17., slate::wash())
                            .tooltip(crate::meter_tooltip::text("Close"))
                            .on_click(cx.listener(|view, _, window, cx| view.close_inspector(window, cx))),
                    ),
            )
            .child(body);
        if !f.sheet {
            return panel.into_any_element();
        }
        // Over the list, with a soft shadow on it.
        div()
            .absolute()
            .top_0()
            .right_0()
            .h_full()
            .flex()
            .child(div().w(px(26.)).h_full().bg(linear_gradient(
                90.,
                linear_color_stop(slate::alpha(slate::ink(), 0.), 0.),
                linear_color_stop(slate::alpha(slate::ink(), 0.13), 1.),
            )))
            .child(panel.occlude())
            .into_any_element()
    }
}

#[cfg(all(test, feature = "ui-verify"))]
mod mods_page_tests {
    use super::*;

    #[test]
    fn the_list_and_the_panel_show_the_same_mod() -> anyhow::Result<()> {
        let root = std::env::temp_dir().join(format!("toolbox-mods-page-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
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
            let options =
                gpui::WindowOptions { window_bounds: Some(gpui::WindowBounds::Windowed(bounds)), ..Default::default() };
            cx.open_window(options, |_, cx| cx.new(|cx| Launcher::new(controller, true, cx)))
        })?;
        let mut view = gpui::VisualTestContext::from_window(window.into(), &app);
        let place = |view: &mut gpui::VisualTestContext, name: &str| {
            view.update(|window, cx| {
                window.refresh();
                let _ = window.draw(cx);
            });
            view.debug_bounds(Box::leak(name.to_owned().into_boxed_str()))
        };
        let click = |view: &mut gpui::VisualTestContext, name: &str| {
            let bounds = place(view, name).unwrap_or_else(|| panic!("{name} is not on the page"));
            view.simulate_click(bounds.center(), gpui::Modifiers::default());
            view.run_until_parked();
        };
        let opened = |view: &mut gpui::VisualTestContext| {
            window.update(&mut view.cx, |view, _, _| view.expanded_mod.clone()).unwrap()
        };
        let ids = window.update(&mut view.cx, |view, _, cx| {
            view.tab = Tab::Mods;
            cx.notify();
            view.filtered().iter().map(|module| module.id.clone()).collect::<Vec<_>>()
        })?;

        // The panel starts with the first mod, and closes.
        assert!(place(&mut view, &format!("remove-{}", ids[0])).is_some());
        click(&mut view, "close-inspector");
        assert!(place(&mut view, "close-inspector").is_none());
        // A row opens its mod, and pressed again leaves it open.
        for _ in 0..2 {
            click(&mut view, &format!("expand-{}", ids[1]));
            assert_eq!(opened(&mut view).as_ref(), Some(&ids[1]));
            assert!(place(&mut view, &format!("remove-{}", ids[1])).is_some());
        }
        // A switch that can be used leaves the panel alone. A locked one shows why.
        let (free, core) = window.update(&mut view.cx, |view, _, _| {
            // As if every mod had its files.
            view.state.incomplete = Default::default();
            let facts: Vec<ModFacts> =
                view.filtered().into_iter().filter(|module| module.id != ids[1]).map(|module| view.mod_facts(module)).collect();
            let free = facts.iter().find(|facts| !facts.locked && !facts.gets_files).map(|facts| (facts.id.clone(), facts.active));
            (free, facts.iter().find(|facts| facts.core && facts.locked).map(|facts| facts.id.clone()))
        })?;
        let search = |view: &mut gpui::VisualTestContext, id: &str| {
            window.update(&mut view.cx, |view, _, cx| view.filter.update(cx, |field, cx| field.set_text(id.into(), cx))).unwrap();
            view.run_until_parked();
        };
        let (free, active) = free.expect("a mod that can be switched");
        search(&mut view, &free);
        click(&mut view, &format!("toggle-{free}"));
        let now = window.update(&mut view.cx, |view, _, _| {
            view.state.modules.iter().find(|module| module.id == free).map(|module| view.mod_active(module))
        })?;
        assert_eq!((opened(&mut view).as_ref(), now), (Some(&ids[1]), Some(!active)));
        let core = core.expect("a core mod");
        search(&mut view, &core);
        click(&mut view, &format!("toggle-{core}"));
        assert_eq!(opened(&mut view), Some(core));
        // Get Mods is behind the last row.
        search(&mut view, "nothing is called this");
        click(&mut view, "open-get-mods");
        assert!(window.update(&mut view.cx, |view, _, _| view.tab == Tab::Store)?);
        // When Emulator Swapper is installed, an inactive incomplete emulator still offers Install,
        // while an unrelated disabled incomplete mod keeps its toggle-to-install behavior.
        window.update(&mut view.cx, |view, _, _| {
            view.state.incomplete = std::sync::Arc::new(
                [("ngsp_100".to_owned(), 1234), ("afker".to_owned(), 567)]
                    .into_iter()
                    .collect(),
            );
            let ngsp = view.state.modules.iter().find(|m| m.id == "ngsp_100").expect("ngsp_100");
            let afker = view.state.modules.iter().find(|m| m.id == "afker").expect("afker");
            let ngsp_facts = view.mod_facts(ngsp);
            let afker_facts = view.mod_facts(afker);
            assert!(!ngsp_facts.active);
            assert_eq!(ngsp_facts.get, Some(("Install".to_owned(), 1234)));
            assert!(ngsp_facts.notes.contains(&"This mod needs its files first. Press Install."));
            assert!(!afker_facts.active);
            assert_eq!(afker_facts.get, None);
        })?;
        drop(view);
        drop(app);
        std::fs::remove_dir_all(root)?;
        Ok(())
    }
}
