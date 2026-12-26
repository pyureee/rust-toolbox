use crate::{
    logger, settings, text_field,
    tray::{self, TrayAction, TrayController},
};
use gpui::{
    div, prelude::*, px, rgb, uniform_list, Context, Entity, FocusHandle, Focusable,
    KeyDownEvent, PathPromptOptions, SharedString, Window,
};
use std::{
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use toolbox_native::{
    frontend::{Controller, ModFilter, StoreFilter, ViewState},
    profile::Module,
    transfer::{follow, Transfer},
};
#[derive(Clone, Copy, PartialEq, Eq)]
enum Tab {
    Mods,
    /// Get Mods: every mod but the core ones.
    Store,
    Logs,
    Settings,
    ModSettings,
}

/// Which log levels the Log page shows. Matches, selection and copying
/// follow the same set of rows.
#[derive(Clone, Copy, PartialEq, Eq)]
enum LogLevel {
    All,
    Info,
    Warn,
    Error,
}
impl LogLevel {
    fn of(level: &str) -> Self {
        match level {
            "ERR" | "ERROR" => Self::Error,
            "WARN" | "WARNING" => Self::Warn,
            _ => Self::Info,
        }
    }
    fn shows(self, level: &str) -> bool {
        self == Self::All || Self::of(level) == self
    }
}
/// What Settings > About shows about updates.
#[derive(Clone, Debug, PartialEq)]
enum UpdateStatus {
    Idle,
    Checking,
    NotConfigured,
    UpToDate,
    Available {
        latest: String,
        page: String,
        notes: String,
        download: Option<toolbox_native::updates::Release>,
    },
    Downloading { latest: String, transfer: Transfer },
    /// Downloaded and checked; the launcher installs it on the next start.
    Ready { version: String },
    Failed(String),
}
impl UpdateStatus {
    fn busy(&self) -> bool {
        matches!(self, Self::Checking | Self::Downloading { .. })
    }
}
enum UpdateEvent {
    Status(UpdateStatus),
    Note(&'static str, String),
}
#[cfg(any(test, feature = "ui-verify"))]
fn sample_release() -> toolbox_native::updates::Release {
    use toolbox_native::updates::{parse_release_metadata, UpdateCheck};
    let api = "https://github.com/pyureee/rust-toolbox/releases/download/v0.2.0";
    let files = ["rust-toolbox-update.json", "rust-toolbox-update.json.sig", "rust-toolbox-update.zip"];
    let assets = files.map(|name| serde_json::json!({"name":name,"browser_download_url":format!("{api}/{name}")}));
    let body = serde_json::json!({
        "tag_name":"v0.2.0",
        "body":"## Changes\n- Interrupted updates retry automatically.\n- Ping now measures game-server latency.\n- Macro Maker highlights the selected class.",
        "assets":assets
    }).to_string();
    let result = parse_release_metadata("0.1.2", &body).unwrap();
    let UpdateCheck::Available(release) = result else { panic!() };
    release
}

enum UpdateAction {
    Check { manual: bool },
    Download(toolbox_native::updates::Release),
}

fn launcher_helper_cmd(install: &std::path::Path, mode: &str, current: &str) -> Option<std::process::Command> {
    let exe = install.join(toolbox_native::updates::LAUNCHER_FILE);
    if !exe.is_file() {
        return None;
    }
    let mut cmd = std::process::Command::new(exe);
    cmd.arg(mode)
        .arg(current)
        .current_dir(install)
        .stdin(if mode == "--update-download" {
            std::process::Stdio::piped()
        } else {
            std::process::Stdio::null()
        })
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    Some(cmd)
}

/// Checks GitHub via `Rust Toolbox.exe` when installed so game-VPN hooks on
/// `bin\electron.exe` (NoPing, ExitLag) cannot interfere with update traffic.
fn check_via_launcher(
    install: Option<&std::path::Path>,
    current: &str,
) -> anyhow::Result<toolbox_native::updates::UpdateCheck> {
    let Some(mut cmd) = install.and_then(|dir| launcher_helper_cmd(dir, "--update-check", current)) else {
        return toolbox_native::updates::check(current);
    };
    let output = cmd.output()?;
    let line = std::str::from_utf8(&output.stdout)?
        .lines()
        .rev()
        .find(|line| !line.trim().is_empty())
        .ok_or_else(|| anyhow::anyhow!("Update helper exited without an answer"))?;
    let payload: serde_json::Value = serde_json::from_str(line)?;
    if let Some(error) = payload.get("err").and_then(|v| v.as_str()) {
        anyhow::bail!("{error}");
    }
    let ok = payload
        .get("ok")
        .ok_or_else(|| anyhow::anyhow!("Update helper returned an unreadable answer"))?;
    Ok(serde_json::from_value(ok.clone())?)
}

/// Downloads and stages via `Rust Toolbox.exe` when installed so NoPing /
/// ExitLag hooks on `bin\electron.exe` do not stall the archive transfer.
fn download_via_launcher(
    install: &std::path::Path,
    current: &str,
    release: &toolbox_native::updates::Release,
    progress: &mut dyn FnMut(u64, u64),
) -> anyhow::Result<String> {
    let Some(mut cmd) = launcher_helper_cmd(install, "--update-download", current) else {
        return toolbox_native::updates::download_and_stage(install, current, release, progress);
    };
    let mut child = cmd.spawn()?;
    if let Some(mut stdin) = child.stdin.take() {
        serde_json::to_writer(&mut stdin, release)?;
    }
    follow_helper(child, progress)
}
/// Reads what the helper reports until it ends.
fn follow_helper(mut child: std::process::Child, progress: &mut dyn FnMut(u64, u64)) -> anyhow::Result<String> {
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| anyhow::anyhow!("Update helper pipe was unavailable"))?;
    let mut final_ok = None;
    let mut final_err = None;
    for line in std::io::BufRead::lines(std::io::BufReader::new(stdout)) {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        let payload: serde_json::Value = serde_json::from_str(&line)?;
        if let Some(pair) = payload.get("progress").and_then(|v| v.as_array()) {
            if let (Some(done), Some(total)) = (pair.first().and_then(|v| v.as_u64()), pair.get(1).and_then(|v| v.as_u64())) {
                progress(done, total);
            }
        } else if let Some(version) = payload.get("ok").and_then(|v| v.as_str()) {
            final_ok = Some(version.to_owned());
        } else if let Some(error) = payload.get("err").and_then(|v| v.as_str()) {
            final_err = Some(error.to_owned());
        }
    }
    let status = child.wait()?;
    if let Some(error) = final_err {
        anyhow::bail!("{error}");
    }
    if let Some(version) = final_ok {
        return Ok(version);
    }
    anyhow::bail!("Update helper stopped unexpectedly (exit {status})")
}

fn update_worker(
    install: Option<std::path::PathBuf>,
    action: UpdateAction,
    check: impl FnOnce(&str) -> anyhow::Result<toolbox_native::updates::UpdateCheck>,
    events: async_channel::Sender<UpdateEvent>,
) {
    use toolbox_native::updates::{self, UpdateCheck};
    let status = |status| {
        let _ = events.send_blocking(UpdateEvent::Status(status));
    };
    let note = |level, text: String| {
        let _ = events.send_blocking(UpdateEvent::Note(level, format!("[updates] {text}")));
    };
    let current = env!("CARGO_PKG_VERSION");
    let release = match action {
        UpdateAction::Check { manual } => {
            let result = match check(current) {
                Ok(UpdateCheck::Available(release)) => {
                    let download = install.as_ref().is_some_and(|_| updates::installs_updates())
                        && release.has_package();
                    let skipped = install.as_deref().and_then(updates::skipped_version)
                        .is_some_and(|v| v == release.latest);
                    note("INFO", format!("Version {} is available. {}", release.latest, release.notes));
                    UpdateStatus::Available {
                        latest: release.latest.clone(),
                        page: release.page.clone(),
                        notes: if skipped {
                            "This version was rolled back after a startup failure. ".to_owned() + &release.notes
                        } else {
                            release.notes.clone()
                        },
                        download: download.then_some(release),
                    }
                }
                Ok(UpdateCheck::NotConfigured) if manual => UpdateStatus::NotConfigured,
                Ok(UpdateCheck::UpToDate { .. }) if manual => UpdateStatus::UpToDate,
                Ok(_) => UpdateStatus::Idle,
                Err(error) => {
                    note("INFO", format!("Couldn't check for updates: {error:#}"));
                    if manual {
                        UpdateStatus::Failed(format!("Couldn't check for updates: {error:#}"))
                    } else {
                        UpdateStatus::Idle
                    }
                }
            };
            return status(result);
        }
        UpdateAction::Download(release) => release,
    };
    let Some(install) = install else {
        return status(UpdateStatus::Failed("Open the installed copy to download updates.".into()));
    };
    let latest = release.latest.clone();
    let staged = follow(
        |transfer| status(UpdateStatus::Downloading { latest: latest.clone(), transfer }),
        |progress| download_via_launcher(&install, current, &release, progress),
    );
    match staged {
        Ok(version) => {
            note("INFO", format!("Version {version} is downloaded. It installs the next time you open Rust Toolbox."));
            status(UpdateStatus::Ready { version });
        }
        Err(error) => {
            note("WARN", format!("Couldn't download version {latest}: {error:#}"));
            status(UpdateStatus::Failed(format!("Couldn't download version {latest}: {error:#}")));
        }
    }
}
#[test]
fn both_update_checks_stop_at_the_offer() {
    for manual in [true, false] {
        let (tx, rx) = async_channel::unbounded();
        let release = sample_release();
        let path = std::env::temp_dir().join(format!("toolbox-check-only-{}-{manual}", std::process::id()));
        update_worker(Some(path.clone()), UpdateAction::Check { manual },
            |_| Ok(toolbox_native::updates::UpdateCheck::Available(release)), tx);
        assert!(!path.exists());
        assert!(matches!(rx.try_recv(), Ok(UpdateEvent::Note(..))));
        let Ok(UpdateEvent::Status(UpdateStatus::Available { notes, download: Some(_), .. })) = rx.try_recv() else { panic!() };
        assert!(notes.contains("Ping now"));
        assert!(rx.is_empty());
    }
}

/// The RAM in use, as the Log page shows it.
fn memory_label(mib: f64) -> String {
    #[cfg(feature = "memory-profile")]
    return crate::memory_profile::label(mib);
    #[cfg(not(feature = "memory-profile"))]
    if mib > 0. { format!("{mib:.1} MiB") } else { "RAM —".into() }
}

struct ModSettingsTab {
    id: String,
    title: String,
    editor: Option<Entity<settings::SettingsWindow>>,
}
// Profile order and the lowercased search corpus are stable between
// installs/refreshes. A repaint must not clone whole modules or sort them again.
#[derive(Default)]
struct ModIndex(Vec<(usize, String)>);

impl ModIndex {
    fn new(state: &ViewState) -> Self {
        let mut rows = state.modules.iter().enumerate().map(|(index, module)| {
            let detail = state.details.get(&module.id);
            let name = detail.map_or("", |value| value.name.as_str());
            let author = detail.map_or("", |value| value.author.as_str());
            let searchable = format!("{} {name} {author}", module.id).to_lowercase();
            let sort = detail.map_or_else(|| module.id.clone(), |_| name.to_lowercase());
            (sort, index, searchable)
        }).collect::<Vec<_>>();
        rows.sort_unstable_by(|a, b| a.0.cmp(&b.0).then(a.1.cmp(&b.1)));
        Self(rows.into_iter().map(|(_, index, text)| (index, text)).collect())
    }

    fn filter<'a>(&self, modules: &'a [Module], query: &str) -> Vec<&'a Module> {
        let needle = query.to_lowercase();
        let mut matches = Vec::with_capacity(self.0.len());
        for (index, text) in &self.0 {
            if needle.is_empty() || text.contains(&needle) {
                matches.push(&modules[*index]);
            }
        }
        matches
    }
}

mod news;
mod saved_features;
mod store;
pub struct Launcher {
    saved_features: saved_features::Flags,
    live_modules: Option<std::collections::BTreeSet<String>>,
    controller: Arc<Mutex<Controller>>,
    state: ViewState,
    ping_ms: Option<u64>,
    /// Whether TCC is on and the toolbox runs, as last seen.
    tcc: (bool, bool),
    tcc_windows: crate::tcc_windows::TccWindows,
    #[cfg(feature = "ui-verify")]
    preview_ping: Option<u64>,
    filter: Entity<text_field::TextField>,
    filter_text: String,
    mod_filter: ModFilter,
    store_filter: StoreFilter,
    mod_index: std::cell::OnceCell<ModIndex>,
    mod_filter_cache: Option<(String, ModFilter, Vec<usize>)>,
    mod_rows: crate::lazy_row::Rows,
    mods_scroll: gpui::ScrollHandle,
    mods_scroll_offset: Option<gpui::Point<gpui::Pixels>>,
    /// Adding mods from the Get Mods page.
    store: store::Store,
    log_rows_cache: Option<(
        Arc<[Arc<toolbox_native::frontend::UiLog>]>,
        LogLevel,
        Option<Arc<[usize]>>,
    )>,
    day_data: Option<serde_json::Value>,
    day_error: Option<String>,
    day_busy: bool,
    day_focus: [FocusHandle; 13],
    tab: Tab,
    mod_settings_tab: Option<ModSettingsTab>,
    mod_settings_error: Option<String>,
    focus: FocusHandle,
    busy: bool,
    closing: bool,
    hidden: bool,
    hidden_flag: Arc<std::sync::atomic::AtomicBool>,
    /// Wakes the loop that keeps My Mods up to date.
    mods_bell: news::Bell,
    tray: Option<Arc<TrayController>>,
    logger: Entity<logger::Panel>,
    show_logger: bool,
    started: Instant,
    first_frame: bool,
    /// Takes the keyboard back when the button that had it is gone.
    focus_lost: Option<gpui::Subscription>,
    colors: Vec<Entity<text_field::TextField>>,
    fast_connect: toolbox_native::transport::FastConnectConfig,
    fast_connect_text: Entity<text_field::TextField>,
    fast_connect_message: Option<(bool, String)>,
    /// Settings > About: what updating is doing or found.
    update_status: UpdateStatus,
    // Only the automatic check can opt into the top banner.
    update_banner: bool,
    /// The install folder this copy updates; `None` for development builds.
    update_install: Option<std::path::PathBuf>,
    /// After closing, start `Rust Toolbox.exe` to install the downloaded update.
    relaunch: bool,
    appearance_error: Option<String>,
    color_picker_open: bool,
    slider_bounds: Option<gpui::Bounds<gpui::Pixels>>,
    slider_dragging: bool,
    /// The mod shown in the panel of My Mods. Without one it is the first of the list.
    expanded_mod: Option<String>,
    /// The panel of My Mods was closed, so it stays closed until a mod is picked.
    inspector_closed: bool,
    log_level: LogLevel,
    memory_mib: f64,
    last_memory_update: Instant,
    log_scroll: gpui::UniformListScrollHandle,
    follow_logs: bool,
    log_anchor: Option<(usize, usize)>,
    log_cursor: Option<(usize, usize)>,
    log_dragging: bool,
    color_blur_registered: bool,
    preview_transparency: Option<u8>,
    log_search: Entity<text_field::TextField>,
    log_query: String,
    search_visible: bool,
    log_matches: Vec<(usize, std::ops::Range<usize>)>,
    current_match: Option<usize>,
    slider_focus: FocusHandle,
    gear: Entity<crate::gear::Gear>,
    #[cfg(feature = "shinra-preview")]
    presence: Option<crate::meter_presence::Presence>,
    #[cfg(feature = "ui-verify")]
    preview_gear_running: bool,
}
impl Focusable for Launcher {
    fn focus_handle(&self, _: &gpui::App) -> FocusHandle {
        self.focus.clone()
    }
}
impl Launcher {
    pub fn new(mut controller: Controller, verification: bool, cx: &mut Context<Self>) -> Self {
        let hidden_flag = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let (changed, mut news) = news::bell();
        let (page_bell, page_asked) = news::bell();
        let in_tray = hidden_flag.clone();
        controller.on_news(
            // Nothing is drawn while the window is in the tray, so the timer is enough there.
            Arc::new(move || if !in_tray.load(std::sync::atomic::Ordering::Relaxed) { changed.ring() }),
            Arc::new(move || page_bell.ring()),
        );
        let (state, initial_poll_token) = controller.snapshot_with_token();
        // The meter's own close button doesn't change the engine snapshot.
        #[cfg(feature = "shinra-preview")]
        cx.observe_global::<crate::meter_presence::MeterRunning>(|_, cx| cx.notify())
            .detach();
        let gear = cx.new(|_| crate::gear::Gear::new());
        let day_data = controller.read_dynamic_day().ok();
        let (fast_connect, fast_connect_warning) = controller.fast_connect_settings();
        let fast_connect_text = cx.new(|cx| {
            let mut field = text_field::TextField::new("Blank = lowest", cx);
            if fast_connect.target_rtt_ms != 0 {
                field.set_text(fast_connect.target_rtt_ms.to_string(), cx);
            }
            field
        });
        cx.subscribe(&fast_connect_text, |view, _, event, cx| {
            if matches!(event, text_field::TextEvent::Submit) {
                view.save_fast_connect_target(cx);
            }
        }).detach();
        let modules_dir = controller.module_settings_dir();
        let saved_features = saved_features::read(&modules_dir);
        let controller = Arc::new(Mutex::new(controller));
        let filter = cx.new(|cx| text_field::TextField::new("Search mods", cx));
        cx.subscribe(&filter, |view, _, event, cx| {
            match event {
                text_field::TextEvent::Changed(text) => view.filter_text = text.clone(),
                text_field::TextEvent::Cancel => {
                    view.filter_text.clear();
                    view.filter
                        .update(cx, |input, cx| input.set_text(String::new(), cx));
                }
                _ => {}
            }
            cx.notify();
        })
        .detach();
        let log_search = cx.new(|cx| text_field::TextField::new("Search log", cx));
        cx.subscribe(&log_search, |view, _, event, cx| {
            match event {
                text_field::TextEvent::Changed(text) => {
                    view.log_query = text.clone();
                    // The field is always visible now; typing starts a search.
                    if !text.is_empty() {
                        view.search_visible = true;
                    }
                    view.search_logs(true);
                }
                text_field::TextEvent::Submit => view.next_log_match(1),
                text_field::TextEvent::Cancel => view.clear_log_search(cx),
            }
            cx.notify();
        })
        .detach();
        let tint = u32::from_str_radix(state.theme_color.trim_start_matches('#'), 16).unwrap_or(0);
        let values = [
            format!("#{tint:06X}"),
            (tint >> 16 & 255).to_string(),
            (tint >> 8 & 255).to_string(),
            (tint & 255).to_string(),
        ];
        let colors = values
            .into_iter()
            .enumerate()
            .map(|(index, value)| {
                let field = cx.new(|cx| {
                    let mut input = text_field::TextField::new("", cx);
                    input.set_text(value, cx);
                    input
                });
                cx.subscribe(&field, move |view, _, event, cx| match event {
                    text_field::TextEvent::Submit => view.apply_color_input(index, cx),
                    text_field::TextEvent::Cancel => view.sync_colors(cx),
                    text_field::TextEvent::Changed(text)
                        if index == 0
                            && text.trim_start_matches('#').len() == 6
                            && format!("#{}", text.trim_start_matches('#').to_uppercase())
                                != view.state.theme_color =>
                    {
                        view.apply_color_input(index, cx);
                    }
                    _ => {}
                })
                .detach();
                field
            })
            .collect();
        let panel = controller.clone();
        let logger = cx.new(|cx| logger::Panel::new(panel, cx));
        let tray = if verification {
            None
        } else {
            Some(Arc::new(TrayController::spawn()))
        };
        if let Some(tray) = &tray {
            let actions = tray.actions();
            cx.spawn(async move |view, cx| {
                while let Ok(action) = actions.recv().await {
                    let quit = view
                        .update(cx, |view, cx| {
                            match action {
                                TrayAction::Restore => view.hide(false, cx),
                                TrayAction::ToggleVisibility => view.hide(!view.hidden, cx),
                                TrayAction::TccDashboard => view.tcc_window("dashboard", cx),
                                TrayAction::TccSettings => view.tcc_window("settings", cx),
                                TrayAction::Quit => {
                                    view.close(cx);
                                    return true;
                                }
                            }
                            false
                        })
                        .unwrap_or(true);
                    if quit {
                        break;
                    }
                }
            })
            .detach();
        }
        // A chat command that asks for a settings page never waits for the loop below.
        let asked = Arc::downgrade(&controller);
        cx.spawn(async move |view, cx| {
            while page_asked.ring().await.is_some() {
                let Some(controller) = asked.upgrade() else { break };
                let (id, screens) = cx.background_executor()
                    .spawn(async move {
                        let controller = controller.lock().unwrap();
                        (controller.take_mod_settings_request(), controller.mod_screens())
                    })
                    .await;
                let shown = view.update(cx, |view, cx| {
                    if !view.closing {
                        crate::mod_overlays::sync(screens, cx);
                    }
                    view.open_asked_page(id, cx);
                });
                if shown.is_err() {
                    break;
                }
            }
        })
        .detach();
        let poll = controller.clone();
        let poll_hidden = hidden_flag.clone();
        cx.spawn(async move |view, cx| {
            let mut poll_token = initial_poll_token;
            #[cfg(feature = "shinra-preview")]
            let mut last_presence_seq: u64 = u64::MAX;
            #[cfg(feature = "shinra-preview")]
            let mut last_meter_running: bool = false;
            #[cfg(feature = "shinra-preview")]
            let mut cached_activity: Option<serde_json::Value> = None;
            loop {
                let delay = if poll_hidden.load(std::sync::atomic::Ordering::Relaxed) {
                    Duration::from_millis(1000)
                } else {
                    Duration::from_millis(250)
                };
                // Ping, camera chat commands and the packet logger have no bell, so the timer stays.
                let executor = cx.background_executor().clone();
                news.next(delay, &executor).await;
                let controller = poll.clone();
                #[cfg(feature = "shinra-preview")]
                let prev_presence = last_presence_seq;
                let (next_token, state, activity_update, settings_request, ping_ms) = cx
                    .background_executor()
                    .spawn(async move {
                        let mut controller = controller.lock().unwrap();
                        controller.sync_emulator();
                        #[cfg(feature = "shinra-preview")]
                        let activity_update = {
                            let seq = controller.discord_presence_seq();
                            if seq != prev_presence {
                                Some((seq, controller.discord_activity()))
                            } else {
                                None
                            }
                        };
                        #[cfg(not(feature = "shinra-preview"))]
                        let activity_update = ();
                        let state = controller.poll_snapshot(&mut poll_token);
                        (
                            poll_token,
                            state,
                            activity_update,
                            controller.take_mod_settings_request(),
                            controller.display_ping_ms(),
                        )
                    })
                    .await;
                poll_token = next_token;
                #[cfg(feature = "shinra-preview")]
                let mut activity_dirty = false;
                #[cfg(feature = "shinra-preview")]
                if let Some((seq, activity)) = activity_update {
                    last_presence_seq = seq;
                    cached_activity = activity;
                    activity_dirty = true;
                }
                #[cfg(not(feature = "shinra-preview"))]
                let _ = activity_update;
                if view
                    .update(cx, |view, cx| {
                        if view.ping_ms != ping_ms {
                            view.ping_ms = ping_ms;
                            cx.notify();
                        }
                        if view.tab == Tab::ModSettings && !view.closing {
                            if let Some(editor) = view
                                .mod_settings_tab
                                .as_ref()
                                .and_then(|tab| tab.editor.clone())
                            {
                                editor.update(cx, |editor, cx| editor.refresh(cx));
                            }
                        }
                        view.open_asked_page(settings_request, cx);
                        #[cfg(feature = "shinra-preview")]
                        if !view.closing && !view.busy && view.state.engine.is_some() {
                            let running = cx
                                .try_global::<crate::meter_presence::MeterRunning>()
                                .is_some_and(|meter| meter.0);
                            if activity_dirty || running != last_meter_running {
                                last_meter_running = running;
                                if let Some(presence) = &mut view.presence {
                                    presence.update(if running {
                                        cached_activity.clone()
                                    } else {
                                        None
                                    });
                                }
                            }
                        }
                        let mut memory_changed = !view.hidden
                            && view.tab == Tab::Logs
                            && view.last_memory_update.elapsed() >= Duration::from_secs(1);
                        #[cfg(feature = "memory-profile")]
                        crate::memory_profile::update_context(
                            !view.hidden,
                            state
                                .as_ref()
                                .unwrap_or(&view.state)
                                .engine
                                .as_ref()
                                .is_some_and(|engine| engine.running_connections > 0),
                        );
                        if memory_changed {
                            let shown = memory_label(view.memory_mib);
                            view.memory_mib =
                                tray::current_process_memory().private_working_set_bytes as f64 / 1048576.;
                            view.last_memory_update = Instant::now();
                            memory_changed = shown != memory_label(view.memory_mib);
                        }
                        if let Some(state) = state {
                            if view.state != state {
                                let shown = view.visible_log_len(&state.logs);
                                if view.follow_logs
                                    && shown > 0
                                    && state.total_logs != view.state.total_logs
                                {
                                    view.log_scroll.scroll_to_item(
                                        shown - 1,
                                        gpui::ScrollStrategy::Bottom,
                                    );
                                }
                                let request = state.loggers.iter().any(|logger| {
                                    logger.state.open_requested
                                        && !view.state.loggers.iter().any(|old| {
                                            old.id == logger.id && old.state.open_requested
                                        })
                                });
                                let open = view.logger.update(cx, |panel, cx| {
                                    panel.update(state.loggers.clone(), cx)
                                });
                                if open {
                                    view.show_logger = true;
                                    if request {
                                        cx.activate(true);
                                    }
                                }
                                if view.state.engine.is_some() && state.engine.is_none() {
                                    view.live_modules = None;
                                    view.mod_filter_cache = None;
                                    if let Some(day) = view.day_data.as_mut() {
                                        day["randomActive"] = serde_json::Value::Bool(false);
                                    }
                                }
                                let route = |state: &ViewState| {
                                    state.engine.as_ref().map(|e| (e.active_connections, e.running_connections))
                                };
                                let connected_now = state.engine.as_ref().is_some_and(|e| e.running_connections > 0);
                                let was_connected = view.state.engine.as_ref().is_some_and(|e| e.running_connections > 0);
                                if route(&view.state) != route(&state) {
                                    view.mods_bell.ring();
                                }
                                view.adopt_state(state);
                                view.sync_tcc();
                                #[cfg(feature = "shinra-preview")]
                                if !view.closing
                                    && connected_now
                                    && !was_connected
                                    && view.shinra_enabled()
                                    && !cx
                                        .try_global::<crate::meter_presence::MeterRunning>()
                                        .is_some_and(|meter| meter.0)
                                {
                                    if let Err(error) =
                                        crate::meter::MeterWindow::open(view.controller.clone(), cx)
                                    {
                                        view.controller.lock().unwrap().note(
                                            "ERROR",
                                            format!("[Shinra] Opening meter: {error:#}"),
                                        );
                                    }
                                }
                                if !view.hidden {
                                    cx.notify();
                                }
                            }
                        }
                        if memory_changed {
                            cx.notify();
                        }
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
        // Keep disk reads off the UI thread and outside the controller lock.
        let switch_source = controller.clone();
        let (mods_bell, mut mods_news) = news::bell();
        cx.spawn(async move |view, cx| {
            loop {
                let Ok(visible) = view.update(cx, |v, _| v.tab == Tab::Mods && !v.hidden) else { break };
                if visible {
                    let dir = modules_dir.clone();
                    let source = switch_source.clone();
                    let (flags, live, day) = cx.background_executor().spawn(async move {
                        let flags = saved_features::read(&dir);
                        let controller = source.lock().unwrap();
                        let live = controller.active_session_modules();
                        let day = live.as_ref().and_then(|_| controller.read_dynamic_day().ok());
                        (flags, live, day)
                    }).await;
                    if view.update(cx, |v, cx| {
                        if v.busy || v.day_busy { return; }
                        let day_changed = day.is_some() && day != v.day_data;
                        if v.saved_features != flags || v.live_modules != live || day_changed {
                            v.saved_features = flags;
                            v.live_modules = live;
                            if day_changed { v.day_data = day; }
                            v.mod_filter_cache = None;
                            cx.notify();
                        }
                    }).is_err() { break; }
                }
                let executor = cx.background_executor().clone();
                mods_news.next(Duration::from_secs(1), &executor).await;
            }
        }).detach();
        let (mod_filter, store_filter) = {
            let controller = controller.lock().unwrap();
            (controller.mod_filter(), controller.store_filter())
        };
        slate::set_dark(state.dark_mode);
        let mut view = Self {
            saved_features,
            live_modules: None,
            controller,
            state,
            filter,
            filter_text: String::new(),
            mod_filter,
            store_filter,
            mod_index: std::cell::OnceCell::new(),
            mod_filter_cache: None,
            mod_rows: Default::default(),
            mods_scroll: gpui::ScrollHandle::new(),
            mods_scroll_offset: None,
            store: Default::default(),
            log_rows_cache: None,
            tab: Tab::Logs,
            mod_settings_tab: None,
            mod_settings_error: None,
            day_data,
            day_error: None,
            day_busy: false,
            day_focus: std::array::from_fn(|_| cx.focus_handle()),
            focus: cx.focus_handle(),
            busy: false,
            closing: false,
            hidden: false,
            hidden_flag,
            mods_bell,
            tray,
            logger,
            show_logger: false,
            started: Instant::now(),
            first_frame: false,
            focus_lost: None,
            colors,
            fast_connect,
            fast_connect_text,
            fast_connect_message: fast_connect_warning.map(|message| (true, message)),
            update_status: UpdateStatus::Idle,
            update_banner: false,
            update_install: std::env::current_exe()
                .ok()
                .and_then(|exe| toolbox_native::updates::install_dir_of(&exe)),
            relaunch: false,
            appearance_error: None,
            color_picker_open: false,
            slider_bounds: None,
            slider_dragging: false,
            expanded_mod: None,
            inspector_closed: false,
            log_level: LogLevel::All,
            memory_mib: tray::current_process_memory().private_working_set_bytes as f64 / 1048576.,
            last_memory_update: Instant::now(),
            log_scroll: gpui::UniformListScrollHandle::new(),
            follow_logs: true,
            log_anchor: None,
            log_cursor: None,
            log_dragging: false,
            color_blur_registered: false,
            preview_transparency: None,
            log_search,
            log_query: String::new(),
            search_visible: false,
            log_matches: Vec::new(),
            current_match: None,
            slider_focus: cx.focus_handle(),
            gear,
            #[cfg(feature = "shinra-preview")]
            presence: (!verification).then(crate::meter_presence::Presence::default),
            #[cfg(feature = "ui-verify")]
            preview_gear_running: false,
            #[cfg(feature = "ui-verify")]
            preview_ping: None,
            ping_ms: None,
            tcc: (false, false),
            tcc_windows: Default::default(),
        };
        view.start_updates(verification, cx);

        view.sync_tcc();
        view
    }
    /// Opens the settings page a chat command asked for.
    fn open_asked_page(&mut self, id: Option<String>, cx: &mut Context<Self>) {
        if let Some(id) = id.filter(|_| !self.closing) {
            if let Some((id, game)) = toolbox_native::mod_windows::requested(&id) {
                let ask = self.game_menu(id, (game != 0).then_some(game), cx);
                // Drawing the Dynamic Day page needs this view, so open the window after this.
                cx.defer(move |cx| {
                    let (controller, name) = (ask.controller.clone(), ask.name.clone());
                    if let Err(error) = crate::game_menu::GameMenu::open(ask, cx) {
                        controller.lock().unwrap().note("ERR", format!("[{name}] Opening the window: {error:#}"));
                    }
                });
                return;
            }
            self.mod_settings(&id, cx);
            cx.activate(true);
        }
    }
    #[cfg(test)]
    pub(crate) fn controller(&self) -> Arc<Mutex<Controller>> {
        self.controller.clone()
    }
    /// What the window over the game needs to show a mod's page.
    pub(crate) fn game_menu(&self, id: &str, game: Option<u64>, cx: &mut Context<Self>) -> crate::game_menu::Ask {
        crate::game_menu::Ask {
            id: id.into(),
            name: self.state.details.get(id).map_or_else(|| id.into(), |detail| detail.name.clone()),
            game,
            look: Self::game_menu_look(&self.state.theme_color),
            controller: self.controller.clone(),
            launcher: cx.entity(),
        }
    }
    fn adopt_state(&mut self, state: ViewState) {
        let refresh_search = self.search_visible && !Arc::ptr_eq(&self.state.logs, &state.logs);
        self.reconcile_log_selection(&state.logs);
        if !Arc::ptr_eq(&self.state.modules, &state.modules)
            || !Arc::ptr_eq(&self.state.details, &state.details)
        {
            self.mod_index.take();
            self.mod_filter_cache = None;
        }
        if self.state.dark_mode != state.dark_mode {
            slate::set_dark(state.dark_mode);
            self.mod_rows.clear();
            self.log_rows_cache = None;
        }
        self.state = state;
        if refresh_search {
            self.search_logs(false);
        }
    }

    pub fn request_close(&mut self, cx: &mut Context<Self>) {
        if self.state.minimize_on_close && !self.relaunch && !self.closing {
            if !self.finish_mod_settings_edit(cx) {
                return;
            }
            if self.tray.is_some() {
                self.hide(true, cx);
            } else {
                self.hidden = true;
                self.hidden_flag
                    .store(true, std::sync::atomic::Ordering::Relaxed);
                cx.notify();
            }
            return;
        }
        self.close(cx);
    }

    pub fn close(&mut self, cx: &mut Context<Self>) {
        if self.closing {
            return;
        }
        if !self.finish_mod_settings_edit(cx) {
            return;
        }
        if std::mem::take(&mut self.relaunch) {
            // The launcher waits for this process to end, then installs.
            let started = self.update_install.as_ref().map(|install| {
                std::process::Command::new(install.join(toolbox_native::updates::LAUNCHER_FILE))
                    .arg("--after")
                    .arg(std::process::id().to_string())
                    .current_dir(install)
                    .spawn()
            });
            if let Some(Err(error)) = started {
                self.update_status = UpdateStatus::Failed(format!("Couldn't restart Rust Toolbox: {error}"));
                cx.notify();
                return;
            }
        }
        self.closing = true;
        // Right away: ending the connection can take a moment.
        self.tcc_windows.stop();
        crate::mod_overlays::close(cx);
        #[cfg(feature = "shinra-preview")]
        if let Some(presence) = &mut self.presence {
            presence.update(None);
        }
        self.busy = true;
        let controller = self.controller.clone();
        let tray = self.tray.clone();
        let tcc = self.tcc_windows.clone();
        cx.spawn(async move |view, cx| {
            cx.background_executor()
                .spawn(async move {
                    let _ = controller.lock().unwrap().stop();
                    tcc.end();
                    if let Some(tray) = tray {
                        tray.shutdown();
                    }
                })
                .await;
            let _ = view.update(cx, |_, cx| cx.quit());
        })
        .detach();
    }
    fn hide(&mut self, hidden: bool, cx: &mut Context<Self>) {
        if tray::set_main_window_visible(!hidden) {
            self.hidden = hidden;
            self.hidden_flag
                .store(hidden, std::sync::atomic::Ordering::Relaxed);
            if hidden {
                self.gear.update(cx, |gear, cx| gear.set_running(false, cx));
                self.mod_filter_cache = None;
                self.log_rows_cache = None;
                self.mod_index.take();
                self.mod_rows.clear();
                if !self.search_visible {
                    self.log_matches.clear();
                    self.log_matches.shrink_to_fit();
                }
                toolbox_native::compact_heap();
            }
            self.controller.lock().unwrap().note(
                "INFO",
                if hidden {
                    "[launcher] Window hidden to tray; proxy state retained"
                } else {
                    "[launcher] Window restored from tray"
                },
            );
            if !hidden {
                let state = self.controller.lock().unwrap().snapshot();
                self.adopt_state(state);
                self.mods_bell.ring();
                self.memory_mib =
                    tray::current_process_memory().private_working_set_bytes as f64 / 1048576.;
                self.last_memory_update = Instant::now();
                cx.notify();
            }
        } else {
            self.controller
                .lock()
                .unwrap()
                .note("ERR", "[launcher] Could not change window visibility");
        }
    }
    fn perform(
        &mut self,
        operation: impl FnOnce(&mut Controller) -> anyhow::Result<()> + Send + 'static,
        cx: &mut Context<Self>,
    ) {
        if self.busy {
            return;
        }
        self.busy = true;
        let controller = self.controller.clone();
        let refresh_flags = self.tab == Tab::Mods;
        // Only an operation starts or stops the engine. The loop above may show the new
        // state first, so it is no use asking afterwards.
        let was_running = self.state.engine.is_some();
        cx.notify();
        cx.spawn(async move |view, cx| {
            let (state, flags) = cx
                .background_executor()
                .spawn(async move {
                    let mut controller = controller.lock().unwrap();
                    if let Err(error) = operation(&mut controller) {
                        controller.note("ERR", format!("{error:#}"));
                    }
                    let flags = refresh_flags.then(|| saved_features::read(&controller.module_settings_dir()));
                    (controller.snapshot(), flags)
                })
                .await;
            let _ = view.update(cx, |view, cx| {
                if let Some(flags) = flags {
                    view.saved_features = flags;
                    view.mod_filter_cache = None;
                }
                view.busy = false;
                if was_running && state.engine.is_none() {
                    if let Some(day) = view.day_data.as_mut() {
                        day["randomActive"] = serde_json::Value::Bool(false);
                    }
                }
                view.adopt_state(state);
                view.sync_tcc();
                #[cfg(feature = "shinra-preview")]
                if !was_running && view.state.engine.is_some() && view.shinra_enabled()
                {
                    // When "Hide when there's no fight" is enabled, wait until a game session
                    // actually connects before creating a hidden second D3D11 overlay window.
                    let open_now = view
                        .controller
                        .lock()
                        .unwrap()
                        .meter_preferences_shared()
                        .map_or(true, |prefs| {
                            prefs.advanced.always_visible
                                || !prefs.advanced.invisible_when_no_stats
                        });
                    if open_now {
                        if let Err(error) = crate::meter::MeterWindow::open(view.controller.clone(), cx)
                        {
                            view.controller
                                .lock()
                                .unwrap()
                                .note("ERROR", format!("[Shinra] Opening meter: {error:#}"));
                        }
                    }
                } else if was_running && view.state.engine.is_none() {
                    crate::meter::MeterWindow::close(cx);
                }
                view.logger.update(cx, |panel, cx| {
                    panel.update(view.state.loggers.clone(), cx);
                });
                view.mods_bell.ring();
                cx.notify();
            });
        })
        .detach();
    }
    fn tcc_window(&mut self, window: &str, cx: &mut Context<Self>) {
        if self.closing { return; }
        if let Err(error) = self.tcc_windows.open(window, &self.controller) {
            self.controller.lock().unwrap().note("ERR", format!("[TCC] Opening its {window}: {error:#}"));
            self.mod_settings_error = Some(format!("TCC: {error:#}."));
            cx.notify();
        }
    }
    fn remove_mod(&mut self, id: String, cx: &mut Context<Self>) {
        // Its windows go right away. What it still has to save goes with its settings.
        let tcc = (id == toolbox_native::tcc::ID).then(|| self.tcc_windows.clone());
        if let Some(tcc) = &tcc {
            tcc.stop();
        }
        self.perform(
            move |controller| {
                if let Some(tcc) = tcc {
                    tcc.end();
                }
                controller.remove_module(&id)
            },
            cx,
        );
    }
    /// Follow TCC's switch in My Mods, and the toolbox when it starts and stops.
    fn sync_tcc(&mut self) {
        let on = self.state.modules.iter().any(|m| m.enabled && m.id == toolbox_native::tcc::ID);
        let now = (on, self.state.engine.is_some());
        if self.closing || std::mem::replace(&mut self.tcc, now) == now { return; }
        tray::TCC_ON.store(on, std::sync::atomic::Ordering::Relaxed);
        // Do not spawn TCC's second GPUI/D3D11 runtime or load its tables while Toolbox is
        // stopped. Clicking Dashboard/Settings from tray or My Mods still starts it on demand.
        if !on || !now.1 { return self.tcc_windows.stop(); }
        // Its tables are read as soon as Toolbox starts, before the game reaches character select.
        match self.tcc_windows.start(&self.controller) {
            Ok(windows) => (windows.rest)(false),
            Err(error) => {
                self.tcc_windows.stop();
                let controller = self.controller.lock().unwrap();
                controller.note("ERR", format!("[TCC] Its windows can't be shown: {error:#}"));
            }
        }
    }
    #[cfg(feature = "shinra-preview")]
    fn shinra_enabled(&self) -> bool {
        self.state.modules.iter().any(|m| m.enabled && m.id == "shinra-meter-asura")
    }

    #[cfg(feature = "shinra-preview")]
    fn show_shinra(&mut self, cx: &mut Context<Self>) {
        if self.closing || self.busy {
            return;
        }
        // Manual requests may raise an existing window. Auto-start keeps
        // its usual non-focusing behavior and the same session controller.
        let result = crate::meter::MeterWindow::open(self.controller.clone(), cx)
            .and_then(|handle| handle.update(cx, |_, window, _| crate::meter_window::bring_up(window)));
        if let Err(error) = result {
            self.controller.lock().unwrap().note("ERR", format!("[Shinra] Opening meter: {error:#}"));
        }
    }

    fn toggle_engine(&mut self, cx: &mut Context<Self>) {
        let active = self.state.engine.is_some();
        // Mods that are still coming would be missing in the game. Pressed again, it doesn't wait.
        let waits = !active && !self.busy && self.store.busy();
        if waits && !std::mem::replace(&mut self.store.then_start, true) {
            cx.notify();
            return;
        }
        self.store.then_start = false;
        if active {
            self.tcc_windows.stop();
            crate::mod_overlays::close(cx);
        }
        #[cfg(feature = "shinra-preview")]
        if active {
            if let Some(presence) = &mut self.presence {
                presence.update(None);
            }
        }
        if !active {
            self.tab = Tab::Logs;
            self.show_logger = false;
        }
        self.perform(
            move |controller| {
                if active {
                    controller.stop()
                } else {
                    controller.start()
                }
            },
            cx,
        );
    }
    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let key = event.keystroke.key.as_str();
        if event.keystroke.modifiers.control {
            match key {
                "q" => self.close(cx),
                "s" => self.toggle_engine(cx),
                "h" => self.hide(!self.hidden, cx),
                "w" if self.tab == Tab::ModSettings => {
                    self.close_mod_settings(cx);
                    if self.mod_settings_tab.is_none() {
                        self.focus.focus(window, cx);
                    }
                    cx.stop_propagation();
                }
                "i" if self.tab == Tab::Mods && self.state.engine.is_none() => {
                    self.install(event.keystroke.modifiers.shift, cx);
                }
                "c" if self.tab == Tab::Logs && !self.show_logger && !self.typing(window, cx) => {
                    self.copy_logs(true, cx);
                    cx.stop_propagation();
                }
                _ => {}
            }
        } else {
            match key {
                "escape" => {
                    let searching = !self.filter_text.is_empty() || self.search_visible;
                    if self.tab == Tab::Mods && !self.show_logger && !searching && self.expanded_mod.is_some() {
                        self.close_inspector(window, cx);
                    }
                    self.clear_log_search(cx);
                    self.filter_text.clear();
                    self.filter
                        .update(cx, |input, cx| input.set_text(String::new(), cx));
                    cx.notify();
                }
                "/" if !self.typing(window, cx) => {
                    let field = match self.tab {
                        _ if self.show_logger => return,
                        Tab::Mods | Tab::Store => &self.filter,
                        Tab::Logs => &self.log_search,
                        Tab::ModSettings => {
                            let editor = self.mod_settings_tab.as_ref().and_then(|tab| tab.editor.as_ref());
                            if editor.is_some_and(|editor| editor.update(cx, |editor, cx| editor.focus_skill_search(window, cx))) {
                                window.prevent_default();
                                cx.stop_propagation();
                            }
                            return;
                        }
                        Tab::Settings => return,
                    };
                    field.read(cx).focus.clone().focus(window, cx);
                    window.prevent_default();
                    cx.stop_propagation();
                }
                "tab" => {
                    if event.keystroke.modifiers.shift {
                        window.focus_prev(cx);
                    } else {
                        window.focus_next(cx);
                    }
                    cx.stop_propagation();
                }
                "f5" => self.perform(Controller::refresh, cx),
                _ => {}
            }
        }
    }
    fn install(&mut self, folder: bool, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let selection = cx.prompt_for_paths(PathPromptOptions {
            files: !folder,
            directories: folder,
            multiple: false,
            prompt: Some(
                if folder {
                    "Select a mod folder with a compiled native port"
                } else {
                    "Select a recognized .js mod to import as its native port"
                }
                .into(),
            ),
        });
        cx.spawn(async move |view, cx| {
            if let Ok(Ok(Some(paths))) = selection.await {
                if let Some(path) = paths.into_iter().next() {
                    let _ = view.update(cx, |view, cx| {
                        view.perform(move |controller| controller.install_module(&path), cx)
                    });
                }
            }
        })
        .detach();
    }

    /// At startup: confirm a just-installed update works, report what the
    /// launcher did, and look for a newer release in the background.
    fn start_updates(&mut self, verification: bool, cx: &mut Context<Self>) {
        use toolbox_native::updates;
        let Some(install) = self.update_install.clone() else {
            return;
        };
        // This window opening is what tells the launcher the new version works.
        updates::confirm_started(&install);
        // Only now: an older version that comes back after a failed update has no Get Mods.
        // Run off the UI thread shortly after the first frame so startup rendering never stalls or contends on disk I/O.
        let tidy_controller = self.controller.clone();
        cx.spawn(async move |_, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(50))
                .await;
            cx.background_executor()
                .spawn(async move {
                    let mut controller = tidy_controller.lock().unwrap();
                    if let Err(error) = controller.tidy_mod_files() {
                        controller.note(
                            "WARN",
                            format!("[mods] Couldn't clean up unused mod files: {error:#}"),
                        );
                    }
                })
                .await;
        })
        .detach();
        let result = updates::take_result(&install);
        let updated = result.as_ref().is_some_and(|result| result.installed);
        if !verification && (updated || !self.state.auto_updates_off) {
            // Mods that are on can't work without their files. An app update may have changed those.
            // When Emulator Swapper is on, keep both installed emulators downloaded even though only one is enabled.
            let missing = startup_missing_mods(
                &self.state.modules,
                &self.state.incomplete,
                |module| module.enabled || self.mod_active(module),
            );
            if missing.is_empty() {
                self.check_mods(false, cx);
            } else {
                self.get_mods(missing, cx);
            }
        }
        if let Some(result) = result {
            let controller = self.controller.lock().unwrap();
            if result.installed {
                controller.note("INFO", format!("[updates] Updated to version {}.", result.version));
            } else if result.message.starts_with("Version") {
                controller.note("WARN", format!("[updates] {}.", result.message));
            } else {
                controller.note(
                    "WARN",
                    format!("[updates] Couldn't install version {}: {}", result.version, result.message),
                );
            }
        }
        let current = env!("CARGO_PKG_VERSION");
        if let Some(version) = updates::staged_version(&install)
            .filter(|version| updates::is_newer(version, current) == Some(true))
        {
            self.update_status = UpdateStatus::Ready { version };
            return;
        }
        if !verification && !self.state.auto_updates_off {
            self.check_for_updates(false, cx);
        }
    }

    fn toggle_auto_updates(&mut self, cx: &mut Context<Self>) {
        let off = !self.state.auto_updates_off;
        let result = self.controller.lock().unwrap().set_auto_updates_off(off);
        match result {
            Ok(()) => {
                self.state.auto_updates_off = off;
                // Do not revive a dismissed or in-flight offer when re-enabled.
                self.update_banner = false;
            }
            Err(error) => self.appearance_error = Some(format!("{error:#}")),
        }
        cx.notify();
    }

    fn begin_update_check(&mut self, manual: bool) -> bool {
        if !manual && self.state.auto_updates_off {
            return false;
        }
        if self.update_status.busy() || matches!(self.update_status, UpdateStatus::Ready { .. }) {
            return false;
        }
        self.update_banner = !manual;
        self.update_status = UpdateStatus::Checking;
        true
    }

    fn check_for_updates(&mut self, manual: bool, cx: &mut Context<Self>) {
        if self.begin_update_check(manual) {
            self.run_update(UpdateAction::Check { manual }, cx);
        }
    }

    fn download_update(&mut self, cx: &mut Context<Self>) {
        let UpdateStatus::Available { download: Some(release), .. } = &self.update_status else {
            return;
        };
        let release = release.clone();
        self.update_status = UpdateStatus::Downloading { latest: release.latest.clone(), transfer: Transfer::default() };
        self.run_update(UpdateAction::Download(release), cx);
    }

    fn run_update(&mut self, action: UpdateAction, cx: &mut Context<Self>) {
        cx.notify();
        let (sender, events) = async_channel::unbounded();
        let install = self.update_install.clone();
        let started = std::thread::Builder::new()
            .name("updates".into())
            .spawn(move || {
                let helper_install = install.clone();
                update_worker(
                    install,
                    action,
                    move |current| check_via_launcher(helper_install.as_deref(), current),
                    sender,
                )
            });
        if let Err(error) = started {
            self.update_status = UpdateStatus::Failed(format!("Couldn't start the update task: {error}"));
            return;
        }
        cx.spawn(async move |view, cx| {
            while let Ok(event) = events.recv().await {
                let updated = view.update(cx, |view, cx| {
                    match event {
                        UpdateEvent::Status(status) => view.update_status = status,
                        UpdateEvent::Note(level, text) => view.controller.lock().unwrap().note(level, text),
                    }
                    cx.notify();
                });
                if updated.is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    /// Closes and lets the launcher install the downloaded update.
    fn restart_to_update(&mut self, cx: &mut Context<Self>) {
        if self.state.engine.is_some() || self.update_install.is_none() {
            return;
        }
        self.relaunch = true;
        self.close(cx);
        if !self.closing {
            self.relaunch = false;
        }
    }

    fn save_fast_connect_target(&mut self, cx: &mut Context<Self>) {
        let input = self.fast_connect_text.read(cx).text.trim();
        let target = if input.is_empty() { Ok(0) } else { input.parse::<u64>() };
        match target {
            Ok(value) if value <= 60_000 => self.save_fast_connect(None, Some(value), cx),
            _ => {
                self.fast_connect_message = Some((true, "Enter a whole number from 1 to 60,000 ms, or leave it blank for Auto.".into()));
                cx.notify();
            }
        }
    }

    fn save_fast_connect(&mut self, enabled: Option<bool>, target: Option<u64>, cx: &mut Context<Self>) {
        let result = self.controller.lock().unwrap().update_fast_connect(enabled, target);
        match result {
            Ok(config) => {
                self.fast_connect = config;
                if target.is_some() {
                    let value = self.fast_connect.target_rtt_ms;
                    self.fast_connect_text.update(cx, |field, cx| {
                        field.set_text(if value == 0 { String::new() } else { value.to_string() }, cx);
                    });
                }
                self.fast_connect_message = Some((false, "Saved. Applies on your next connection.".into()));
            }
            Err(error) => self.fast_connect_message = Some((true, format!("{error:#}"))),
        }
        cx.notify();
    }

    fn mod_settings_enabled(id: &str) -> bool {
        matches!(
            id,
            "ping-remover-legacy"
                | "ninja-skill-effects"
                | "macro-maker"
                | "dynamic-day"
                | "auto-boss-cards"
                | "aacoin"
                | "auto-ice-lances"
                | "camera-control"
                | "auto-pot"
                | "auto-pet"
                | "true-everful-nostrum"
                | "fps-utils"
                | "tera-guide"
                | "broker-watcher"
                | "ngsp_100"
                | "translate-chat"
                | "translate-chat-ai"
                | "achievement-tracker"
                | "warrior-scythe-counter"
                | "warrior-edge-ui"
                | "battle-notify"
                | "pinger.js"
                | "preset-switch"
                | "emulator-swapper"
                | "tcc"
                | "priest-colors"
        )
    }
    /// Whether a text box of the launcher itself has the keyboard.
    fn typing(&self, window: &Window, cx: &gpui::App) -> bool {
        [&self.filter, &self.log_search, &self.fast_connect_text]
            .into_iter()
            .chain(&self.colors)
            .any(|field| field.read(cx).focus.is_focused(window))
    }
    /// Shows a mod in the panel of My Mods.
    fn inspect(&mut self, id: &str, cx: &mut Context<Self>) {
        self.expanded_mod = Some(id.to_owned());
        self.inspector_closed = false;
        cx.notify();
    }
    fn close_inspector(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.expanded_mod = None;
        self.inspector_closed = true;
        self.focus.focus(window, cx);
        cx.notify();
    }
    fn remember_mods_scroll(&mut self) {
        if self.tab == Tab::Mods && !self.show_logger {
            self.mods_scroll_offset = Some(self.mods_scroll.offset());
        }
    }
    fn open_mods_tab(&mut self, cx: &mut Context<Self>) {
        let returning = self.tab != Tab::Mods || self.show_logger;
        self.tab = Tab::Mods;
        self.show_logger = false;
        if returning {
            if let Some(offset) = self.mods_scroll_offset {
                self.mods_scroll.set_offset(offset);
            }
        }
        self.mods_bell.ring();
        cx.notify();
    }
    fn mod_settings(&mut self, id: &str, cx: &mut Context<Self>) {
        if !Self::mod_settings_enabled(id) {
            return;
        }
        self.mod_settings_error = None;
        if self.mod_settings_tab.as_ref().is_some_and(|page| page.id == id) {
            self.remember_mods_scroll();
            self.tab = Tab::ModSettings;
            self.show_logger = false;
            cx.notify();
            return;
        }
        // Finish pending edits before replacing the tab. Keep it on failure.
        if !self.finish_mod_settings_edit(cx) {
            return;
        }
        if id == toolbox_native::tcc::ID {
            self.tcc_window("settings", cx);
            return;
        }
        // Its settings belong to a character, so its own window needs a game.
        if id == toolbox_native::preset_switch::ID {
            let screens = self.controller.lock().unwrap().mod_screens();
            if !crate::mod_overlays::open_presets(&screens) {
                self.mod_settings_error = Some("Preset Switch has its own window. Turn the mod on, start TERA, then press Settings again.".into());
                cx.notify();
            }
            return;
        }
        #[cfg(feature = "shinra-preview")]
        if id == "shinra-meter-asura" {
            let meter_id = self
                .controller
                .lock()
                .unwrap()
                .meters()
                .first()
                .map_or(0, |view| view.id);
            if let Err(error) =
                crate::meter_settings::MeterSettings::open(self.controller.clone(), meter_id, cx)
            {
                self.controller
                    .lock()
                    .unwrap()
                    .note("ERROR", format!("[Shinra] Settings: {error:#}"));
            }
            return;
        }
        let name = self
            .state
            .details
            .get(id)
            .map(|detail| detail.name.clone())
            .unwrap_or_else(|| id.into());
        let editor = if id == "dynamic-day" {
            self.reload_dynamic_day(cx);
            None
        } else {
            match settings::SettingsWindow::embedded(id.into(), name.clone(), self.controller.clone(), cx) {
                Ok(editor) => Some(editor),
                Err(error) => {
                    let message = format!("Couldn't open {name} settings: {error:#}");
                    self.controller.lock().unwrap().note("ERR", &message);
                    self.mod_settings_error = Some(message);
                    cx.notify();
                    return;
                }
            }
        };
        self.remember_mods_scroll();
        self.mod_settings_tab = Some(ModSettingsTab { id: id.into(), title: name, editor });
        self.tab = Tab::ModSettings;
        self.show_logger = false;
        cx.notify();
    }
    fn finish_mod_settings_edit(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(page) = &self.mod_settings_tab else { return true };
        if page.id == "dynamic-day" && self.day_busy {
            return false;
        }
        if let Some(editor) = &page.editor {
            if !editor.update(cx, |editor, cx| {
                editor.discard_action(cx);
                editor.finish_edit(cx)
            }) {
                self.tab = Tab::ModSettings;
                self.show_logger = false;
                cx.notify();
                return false;
            }
        }
        true
    }
    fn close_mod_settings(&mut self, cx: &mut Context<Self>) {
        if !self.finish_mod_settings_edit(cx) {
            return;
        }
        self.mod_settings_tab.take();
        if self.tab == Tab::ModSettings {
            self.open_mods_tab(cx);
        } else {
            cx.notify();
        }
    }
    fn mod_loaded(&self, module: &Module) -> bool {
        if self.state.engine.is_some() && !matches!(module.id.as_str(),
            "command" | "tera-game-state" | "ninja-skill-effects" | "priest-colors") {
            if let Some(live) = &self.live_modules {
                return live.contains(&module.id);
            }
        }
        module.enabled || module.id == "dynamic-day"
    }
    fn mod_active(&self, module: &Module) -> bool {
        let loaded = self.mod_loaded(module);
        if module.id == "dynamic-day" {
            if !loaded { return false; }
            self.day_data
                .as_ref()
                .map_or(module.enabled, |data| data["enabled"] == true)
        } else {
            self.saved_features
                .get(module.id.as_str())
                .map_or(loaded, |flag| flag.effective(loaded))
        }
    }
    fn filtered(&self) -> Vec<&Module> {
        self.mod_index
            .get_or_init(|| ModIndex::new(&self.state))
            .filter(&self.state.modules, &self.filter_text)
            .into_iter()
            .filter(|module| self.mod_filter.shows(self.mod_active(module)))
            .collect()
    }
    fn refresh_view_caches(&mut self) {
        if self
            .mod_filter_cache
            .as_ref()
            .is_none_or(|(query, filter, _)| *query != self.filter_text || *filter != self.mod_filter)
        {
            let index = self.mod_index.get_or_init(|| ModIndex::new(&self.state));
            let needle = self.filter_text.to_lowercase();
            let mut matches = Vec::with_capacity(index.0.len());
            for (idx, text) in &index.0 {
                if (needle.is_empty() || text.contains(&needle))
                    && self.mod_filter.shows(self.mod_active(&self.state.modules[*idx]))
                {
                    matches.push(*idx);
                }
            }
            self.mod_filter_cache = Some((self.filter_text.clone(), self.mod_filter, matches));
        }
        let log_hit = self.log_rows_cache.as_ref().is_some_and(|(logs, level, _)| {
            Arc::ptr_eq(logs, &self.state.logs) && *level == self.log_level
        });
        if !log_hit {
            let rows = (self.log_level != LogLevel::All).then(|| {
                self.state
                    .logs
                    .iter()
                    .enumerate()
                    .filter(|(_, entry)| self.log_level.shows(&entry.level))
                    .map(|(row, _)| row)
                    .collect()
            });
            self.log_rows_cache = Some((self.state.logs.clone(), self.log_level, rows));
        }
    }
    #[cfg(feature = "ui-verify")]
    pub fn write_verification(&mut self, output: &std::path::Path) -> anyhow::Result<()> {
        anyhow::ensure!(
            self.state.engine.is_none(),
            "UI verification must never start the engine"
        );
        let total = self.filtered().len();
        self.filter_text = "camera".into();
        let camera = self.filtered().len();
        self.filter_text = String::new();
        std::fs::write(
            output.with_extension("json"),
            serde_json::to_vec_pretty(
                &serde_json::json!({"engine_started":false,"window_visible":false,"tray_started":self.tray.is_some(),"first_frame":self.first_frame,"modules":total,"camera_filter_matches":camera,"settings_buttons":self.state.details.iter().filter(|(id, detail)| Self::mod_settings_enabled(id) && detail.settings).count(),"tabs":NAV.map(|(_, _, label, _)| label),"ram_visible":true,"settings":["Appearance","Fast Connect","Log","Window","About"],"logs":self.state.logs.len()}),
            )?,
        )?;
        Ok(())
    }
    #[cfg(feature = "ui-verify")]
    pub fn update_busy(&self) -> bool {
        self.update_status.busy()
    }
    pub fn verification_page(&mut self, page: &str, cx: &mut Context<Self>) {
        #[cfg(feature = "ui-verify")]
        {
            self.preview_ping = match page {
                "ping-preview" => Some(36),
                "ping-yellow" => Some(100),
                "ping-red" => Some(200),
                _ => None,
            };
            self.preview_gear_running = page == "gear-running" || self.preview_ping.is_some();
            // Each update state, for offscreen review. update-live really checks
            // metadata only, and the review waits for it to finish.
            let preview = match page {
                "update-checking" => Some(UpdateStatus::Checking),
                "update-unset" => Some(UpdateStatus::NotConfigured),
                "update-latest" => Some(UpdateStatus::UpToDate),
                "update-available" => {
                    let release = sample_release();
                    Some(UpdateStatus::Available {
                        latest: release.latest.clone(),
                        page: release.page.clone(),
                        notes: release.notes.clone(),
                        download: Some(release),
                    })
                }
                "update-downloading" | "logs:update" => {
                    self.update_banner = true;
                    Some(UpdateStatus::Downloading { latest: "0.2.0".into(), transfer: store::sample_transfer() })
                }
                "update-ready" => Some(UpdateStatus::Ready { version: "0.2.0".into() }),
                "update-error" => Some(UpdateStatus::Failed(
                    "Couldn't check for updates: GitHub is limiting update checks right now. Try again later".into(),
                )),
                _ => None,
            };
            if let Some(status) = preview {
                self.update_status = status;
            }
            if page == "update-live" {
                self.check_for_updates(true, cx);
            }
            if self.preview_ping.is_some() {
                let controller = self.controller.lock().unwrap();
                controller.note("INFO", "[launcher] Toolbox ready");
                controller.note("INFO", "[06:00:02] [proxy] Connected to TERA");
                controller.note("INFO", "[pinger] Monitoring connection latency");
                controller.note("WARN", "[mods] A sample module is disabled");
            }
        }
        self.tab = match page {
            page if page == "mods" || page.starts_with("mods:") => Tab::Mods,
            page if page == "store" || page.starts_with("store:") => Tab::Store,
            "settings" => Tab::Settings,
            page if page.starts_with("update-") => Tab::Settings,
            _ => Tab::Logs,
        };
        #[cfg(feature = "ui-verify")]
        if let Some(what) = page.strip_prefix("log:") {
            self.preview_log(what, cx);
            return;
        }
        #[cfg(feature = "ui-verify")]
        if let Some(what) = page.strip_prefix("packet-logger") {
            self.logger.update(cx, |panel, cx| panel.preview(what, cx));
            self.show_logger = true;
            return;
        }
        #[cfg(feature = "ui-verify")]
        if page == "mods:update" {
            let update = toolbox_native::mod_store::ModUpdate { version: "1.0.1".into(), download: 150_000 };
            self.state.mod_updates = Arc::new([("afker".to_owned(), update)].into());
            self.state.incomplete = Default::default();
            // The first frame would look at the real mods again.
            self.first_frame = true;
        }
        // The panel of one mod, like "mods:macro-maker".
        #[cfg(feature = "ui-verify")]
        if let Some(id) = page.strip_prefix("mods:") {
            self.expanded_mod = self.state.modules.iter().map(|module| &module.id).find(|own| *own == id).cloned();
        }
        #[cfg(feature = "ui-verify")]
        if page == "mods:busy" {
            self.store.preview(&["afker", "auto-loot", "auto-pet"], true);
        }
        #[cfg(feature = "ui-verify")]
        if matches!(page, "store:mixed" | "store:busy" | "store:installed" | "store:available" | "store:complete") {
            if page == "store:busy" {
                self.store.preview(&["achievement-tracker"], false);
            }
            self.store_filter = match page {
                "store:installed" => StoreFilter::Installed,
                "store:available" => StoreFilter::NotInstalled,
                _ => StoreFilter::All,
            };
            let offers = self.state.offers.iter().cloned().map(|mut offer| {
                offer.installed = page == "store:complete"
                    || ["anywhere", "auto-boss-cards"].contains(&offer.id.as_str());
                offer.download = if offer.installed { 0 } else { offer.download.max(150_000) };
                offer
            });
            self.state.offers = offers.collect();
            // The first frame would look at the real mods again.
            self.first_frame = true;
        }
        #[cfg(feature = "ui-verify")]
        if matches!(page, "macro-class" | "macro-menu" | "macro-action") {
            self.mod_settings("macro-maker", cx);
            if let Some(editor) = self.mod_settings_tab.as_ref().and_then(|tab| tab.editor.clone()) {
                editor.update(cx, |v, cx| {
                    v.preview_class(page == "macro-menu");
                    if page == "macro-action" {
                        v.preview_action(cx);
                    }
                });
            }
            return;
        }
        #[cfg(feature = "ui-verify")]
        if matches!(page, "boss-cards-menu" | "boss-cards-secondary") {
            self.mod_settings("auto-boss-cards", cx);
            if let Some(editor) = self.mod_settings_tab.as_ref().and_then(|tab| tab.editor.clone()) {
                editor.update(cx, |v, _| v.preview_boss_cards_menu(page == "boss-cards-menu"));
            }
            return;
        }
        #[cfg(feature = "ui-verify")]
        if matches!(page, "camera-input" | "camera-input-error") {
            self.mod_settings("camera-control", cx);
            if let Some(editor) = self.mod_settings_tab.as_ref().and_then(|tab| tab.editor.clone()) {
                let text = if page == "camera-input" { "350" } else { "5000" };
                editor.update(cx, |v, cx| v.preview_camera_input(text, cx));
            }
            return;
        }
        #[cfg(feature = "ui-verify")]
        if page == "auto-pot-error" {
            self.mod_settings("auto-pot", cx);
            if let Some(editor) = self.mod_settings_tab.as_ref().and_then(|tab| tab.editor.clone()) {
                editor.update(cx, |v, cx| v.preview_pot_input("Potion", cx));
            }
            return;
        }
        #[cfg(feature = "ui-verify")]
        {
            let (id, state) = match page {
                "ngsp-error" => ("ngsp_100", ""),
                "nostrum-error" => ("true-everful-nostrum", ""),
                _ => page.split_once(':').unwrap_or_default(),
            };
            if matches!(id, "ngsp_100" | "true-everful-nostrum" | "translate-chat" | "translate-chat-ai" | "fps-utils" | "tera-guide" | "battle-notify") {
                self.mod_settings(id, cx);
                if let Some(editor) = self.mod_settings_tab.as_ref().and_then(|tab| tab.editor.clone()) {
                    editor.update(cx, |v, cx| match id {
                        "translate-chat" => v.preview_languages(state, cx),
                        "translate-chat-ai" => v.preview_translate_ai(state, cx),
                        "fps-utils" => v.preview_fps(state, cx),
                        "tera-guide" => v.preview_guide(state, cx),
                        "battle-notify" => v.preview_notify(state, cx),
                        _ => v.preview_camera_input("5000", cx),
                    });
                }
                return;
            }
        }
        if page == "dynamic-day" {
            self.mod_settings("dynamic-day", cx);
        } else if let Some(id) = page.strip_prefix("mod-settings:") {
            self.mod_settings(id, cx);
        }
    }
}
impl Launcher {
    fn tera_connected(&self) -> bool {
        #[cfg(feature = "ui-verify")]
        if self.preview_ping.is_some() {
            return true;
        }
        self.state.engine.as_ref().is_some_and(|s| s.running_connections > 0)
    }
    fn badge_ping_ms(&self) -> Option<u64> {
        #[cfg(feature = "ui-verify")]
        if self.preview_ping.is_some() {
            return self.preview_ping;
        }
        self.tera_connected().then_some(self.ping_ms).flatten()
    }
    fn gear_running(&self) -> bool {
        #[cfg(feature = "ui-verify")]
        if self.preview_gear_running {
            return true;
        }
        self.state.engine.is_some()
    }
    #[cfg(feature = "ui-verify")]
    pub fn preview_stop_gear(&mut self, cx: &mut Context<Self>) {
        self.preview_gear_running = false;
        cx.notify();
    }
}
/// Mods whose missing files should be downloaded on startup. Includes any installed
/// emulator (`ngsp_100` / `ping-remover-legacy`) when Emulator Swapper is on, since
/// only one emulator can be enabled in `profile.json` at a time.
fn startup_missing_mods(
    modules: &[Module],
    incomplete: &std::collections::BTreeMap<String, u64>,
    mut is_on: impl FnMut(&Module) -> bool,
) -> Vec<String> {
    let mut swapper_on = false;
    let mut missing = Vec::new();
    for module in modules {
        let on = is_on(module);
        if module.id == toolbox_native::emulator_swapper::ID && on {
            swapper_on = true;
        }
        if on && incomplete.contains_key(&module.id) {
            missing.push(module.id.clone());
        }
    }
    if swapper_on {
        for id in [
            toolbox_native::emulator_swapper::PING_REMOVER,
            toolbox_native::emulator_swapper::NGSP,
        ] {
            if modules.iter().any(|module| module.id == id)
                && incomplete.contains_key(id)
                && !missing.iter().any(|queued| queued == id)
            {
                missing.push(id.to_owned());
            }
        }
    }
    missing
}
#[cfg(test)]
mod mod_index_tests {
    use super::*;
    use toolbox_native::desktop::ModDetails;

    #[test]
    fn filter_preserves_author_id_unicode_and_stable_name_order() {
        let modules: Vec<Module> = ["z", "first", "second", "camera-control"].iter()
            .map(|id| Module {
                id: id.to_string(), enabled: true, implementation: String::new(),
                source_hash: String::new(), settings_hash: String::new(), dependencies: vec![],
                conflicts: vec![], reason: String::new(), command_prefix: String::new(), reloadable: false,
            }).collect();
        let details = [("first", "Auto", "Müller"), ("second", "auto", "June"),
                       ("camera-control", "Camera", "June")].into_iter()
            .map(|(id, name, author)| (id.into(), ModDetails {
                name: name.into(), author: author.into(), version: String::new(), settings: true,
            })).collect();
        let state = ViewState {
            details: Arc::new(details), modules: modules.into(), logs: Arc::default(),
            loggers: Arc::default(), engine: None,
            total_logs: 0, transparency: 0, theme_color: String::new(), clean_start: false, minimize_on_close: false, dark_mode: false, auto_updates_off: false,
            last_change: None, startup_blocker: None, profile: Default::default(),
            offers: Arc::from([]), incomplete: Default::default(), mod_updates: Default::default(),
        };
        let index = ModIndex::new(&state);
        let ids = |needle| index.filter(&state.modules, needle).into_iter()
            .map(|module| module.id.as_str()).collect::<Vec<_>>();
        assert_eq!(ids(""), ["first", "second", "camera-control", "z"]);
        assert_eq!(ids("AUTO"), ["first", "second"]);
        assert_eq!(ids("mÜLLer"), ["first"]);
        assert_eq!(ids("June"), ["second", "camera-control"]);
        assert_eq!(ids("control Camera"), ["camera-control"]);
        assert_eq!(ids("z"), ["z"]);
    }

    #[test]
    fn only_allowed_mods_expose_settings_pages() {
        for id in [
            "ping-remover-legacy",
            "ninja-skill-effects",
            "macro-maker",
            "dynamic-day",
            "auto-boss-cards",
            "aacoin",
            "auto-ice-lances",
            "camera-control",
            "auto-pot",
            "auto-pet",
            "true-everful-nostrum",
            "fps-utils",
            "tera-guide",
            "broker-watcher",
            "ngsp_100",
            "translate-chat",
            "translate-chat-ai",
            "achievement-tracker",
            "warrior-scythe-counter",
            "warrior-edge-ui",
            "battle-notify",
            "pinger.js",
            "preset-switch",
            "emulator-swapper",
            "tcc",
            "priest-colors",
        ] {
            assert!(Launcher::mod_settings_enabled(id), "{id}");
        }
        assert!(!Launcher::mod_settings_enabled("shinra-meter-asura"));
    }

    #[test]
    fn mod_filter_matches_enabled_and_disabled_states() {
        assert!(ModFilter::All.shows(true));
        assert!(ModFilter::All.shows(false));
        assert!(ModFilter::Enabled.shows(true));
        assert!(!ModFilter::Enabled.shows(false));
        assert!(!ModFilter::Disabled.shows(true));
        assert!(ModFilter::Disabled.shows(false));
    }

    #[test]
    fn store_filter_matches_installed_and_not_installed_states() {
        assert!(StoreFilter::All.shows(true));
        assert!(StoreFilter::All.shows(false));
        assert!(StoreFilter::Installed.shows(true));
        assert!(!StoreFilter::Installed.shows(false));
        assert!(!StoreFilter::NotInstalled.shows(true));
        assert!(StoreFilter::NotInstalled.shows(false));
    }

    #[test]
    fn startup_missing_mods_includes_inactive_emulator_when_swapper_is_on() {
        let mk = |id: &str, enabled: bool| Module {
            id: id.to_string(),
            enabled,
            implementation: String::new(),
            source_hash: String::new(),
            settings_hash: String::new(),
            dependencies: vec![],
            conflicts: vec![],
            reason: String::new(),
            command_prefix: String::new(),
            reloadable: false,
        };
        let incomplete: std::collections::BTreeMap<String, u64> = [
            ("ngsp_100".to_owned(), 100),
            ("afker".to_owned(), 50),
        ]
        .into_iter()
        .collect();
        // Swapper on, Ping Remover on, NGSP off + missing files: NGSP is queued, unrelated disabled afker is not.
        let modules = vec![
            mk("ping-remover-legacy", true),
            mk("ngsp_100", false),
            mk("emulator-swapper", true),
            mk("afker", false),
        ];
        assert_eq!(
            startup_missing_mods(&modules, &incomplete, |m| m.enabled),
            vec!["ngsp_100"]
        );
        // Reverse: NGSP on, Ping Remover off + missing files.
        let incomplete_pr: std::collections::BTreeMap<String, u64> = [
            ("ping-remover-legacy".to_owned(), 200),
            ("afker".to_owned(), 50),
        ]
        .into_iter()
        .collect();
        let modules_pr = vec![
            mk("ping-remover-legacy", false),
            mk("ngsp_100", true),
            mk("emulator-swapper", true),
            mk("afker", false),
        ];
        assert_eq!(
            startup_missing_mods(&modules_pr, &incomplete_pr, |m| m.enabled),
            vec!["ping-remover-legacy"]
        );
        // Swapper off: disabled inactive emulator is not auto-downloaded.
        let modules_off = vec![
            mk("ping-remover-legacy", true),
            mk("ngsp_100", false),
            mk("emulator-swapper", false),
            mk("afker", false),
        ];
        assert!(startup_missing_mods(&modules_off, &incomplete, |m| m.enabled).is_empty());
        // Both emulators and swapper incomplete: each appears once.
        let all_missing: std::collections::BTreeMap<String, u64> = [
            ("ping-remover-legacy".to_owned(), 200),
            ("ngsp_100".to_owned(), 100),
            ("emulator-swapper".to_owned(), 30),
        ]
        .into_iter()
        .collect();
        assert_eq!(
            startup_missing_mods(&modules, &all_missing, |m| m.enabled),
            vec!["ping-remover-legacy", "emulator-swapper", "ngsp_100"]
        );
    }
}

include!("launcher_layout.rs");
#[cfg(feature = "ui-verify")]
include!("launcher_verify.rs");
#[cfg(feature = "ui-verify")]
include!("launcher_buttons.rs");
