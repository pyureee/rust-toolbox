//! Get Mods: adding the mods someone picks, one after another. A few of them have big files,
//! which are downloaded first (`toolbox_native::updates::packs`).
use super::*;
use std::collections::{BTreeMap, BTreeSet, VecDeque};

#[derive(Default)]
pub(super) struct Store {
    /// Each is one or more mods whose files are fetched together.
    waiting: VecDeque<Vec<String>>,
    now: Option<Now>,
    failed: BTreeMap<String, String>,
    /// Mods in My Mods whose switch was pressed before their files were here.
    turn_on: BTreeSet<String>,
    /// Start was pressed meanwhile: Toolbox starts once everything is here.
    pub then_start: bool,
    pub check: Check,
}
/// The mods being added, with how much of their files is here.
struct Now {
    ids: Vec<String>,
    /// They were in My Mods already.
    updating: bool,
    transfer: Transfer,
}
/// Looking for newer versions of mods, which has nothing to do with updates of the app.
#[derive(Default, PartialEq)]
pub(super) enum Check {
    #[default]
    Idle,
    Checking,
    UpToDate,
    Failed(String),
}
/// How far one mod is.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Progress {
    Idle,
    Waiting,
    Downloading(Transfer),
    Failed(String),
}
impl Store {
    pub fn of(&self, id: &str) -> Progress {
        match &self.now {
            Some(now) if now.ids.iter().any(|now| now == id) => Progress::Downloading(now.transfer),
            _ if self.waiting.iter().flatten().any(|waiting| waiting == id) => Progress::Waiting,
            _ => self.failed.get(id).map_or(Progress::Idle, |error| Progress::Failed(error.clone())),
        }
    }
    pub fn busy(&self) -> bool {
        self.now.is_some()
    }
    #[cfg(feature = "ui-verify")]
    pub fn preview(&mut self, ids: &[&str], updating: bool) {
        self.now = Some(Now { ids: ids.iter().map(|id| (*id).into()).collect(), updating, transfer: sample_transfer() });
        self.waiting.push_back(vec!["afker".into()]);
        self.failed.insert("anti-bodyblock".into(), "Couldn't download the files. Check your internet and try again.".into());
    }
}

#[cfg(feature = "ui-verify")]
pub(super) fn sample_transfer() -> Transfer {
    Transfer { done: 14_300_000, total: 31_000_000, speed: Some(4_230_000) }
}

/// Gets files through `Rust Toolbox.exe`, like updates, so that NoPing and ExitLag
/// can't stall it. Development builds have no launcher and do it themselves.
fn download(root: &std::path::Path, names: &[String], progress: &mut dyn FnMut(u64, u64)) -> anyhow::Result<()> {
    let current = env!("CARGO_PKG_VERSION");
    let result = match launcher_helper_cmd(root, "--mod-download", current) {
        Some(mut helper) => helper.args(names).spawn().map_err(Into::into)
            .and_then(|helper| follow_helper(helper, progress).map(|_| ())),
        None => toolbox_native::mod_store::download(root, current, names, progress),
    };
    result.map_err(|error| {
        let text = error.to_string();
        if ["on GitHub", "Update the app", "Restart Rust Toolbox"].iter().any(|clear| text.contains(clear)) {
            return error;
        }
        error.context("Couldn't download the files. Check your internet and try again. The Log page says more")
    })
}
/// "31 MB" or "0.2 MB", the way people see it on a download.
pub(super) fn megabytes(bytes: u64) -> String {
    let size = bytes as f64 / 1_000_000.;
    if size < 1. { format!("{:.1} MB", size.max(0.1)) } else { format!("{} MB", size.round()) }
}
/// "14 of 31 MB".
pub(super) fn amount(transfer: Transfer) -> String {
    let done = if transfer.done == 0 { "0".to_owned() } else { megabytes(transfer.done).replace(" MB", "") };
    format!("{done} of {}", megabytes(transfer.total))
}
/// "4.2 MB/s" or "350 KB/s".
pub(super) fn speed(bytes: u64) -> String {
    let kilobytes = (bytes as f64 / 1000.).round();
    if kilobytes < 1000. { format!("{kilobytes} KB/s") } else { format!("{:.1} MB/s", kilobytes / 1000.) }
}
/// Fetches the list of mods, also through `Rust Toolbox.exe`.
fn check(root: &std::path::Path) -> anyhow::Result<()> {
    let current = env!("CARGO_PKG_VERSION");
    match launcher_helper_cmd(root, "--mod-check", current) {
        Some(mut helper) => follow_helper(helper.spawn()?, &mut |_, _| {}).map(|_| ()),
        None => toolbox_native::updates::plugins::check(root, current),
    }
}

impl Launcher {
    /// Looks for newer versions of mods.
    pub(super) fn check_mods(&mut self, manual: bool, cx: &mut Context<Self>) {
        if self.store.check == Check::Checking {
            return;
        }
        self.store.check = Check::Checking;
        cx.notify();
        let controller = self.controller.clone();
        cx.spawn(async move |view, cx| {
            let owner = controller.clone();
            let result = cx
                .background_executor()
                .spawn(async move {
                    let root = owner.lock().unwrap().root().to_owned();
                    check(&root)
                })
                .await;
            let _ = view.update(cx, |view, cx| {
                let state = {
                    let mut controller = controller.lock().unwrap();
                    if let Err(error) = &result {
                        controller.note("INFO", format!("[mods] Couldn't check for mod updates: {error:#}"));
                    }
                    controller.refresh_mod_files();
                    controller.snapshot()
                };
                view.adopt_state(state);
                view.store.check = match result {
                    _ if !manual => Check::Idle,
                    Ok(()) => Check::UpToDate,
                    Err(error) => Check::Failed(format!("{error:#}")),
                };
                view.mods_bell.ring();
                cx.notify();
            });
        })
        .detach();
    }
    /// The switch of a mod that is off and whose files aren't here: gets them, then turns it on.
    pub(super) fn get_and_turn_on(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.state.engine.is_none() {
            self.store.turn_on.insert(id.into());
            self.get_mods(vec![id.into()], cx);
        }
    }
    /// Adds mods that aren't in My Mods yet, or gets the missing files of ones that are.
    pub(super) fn get_mods(&mut self, mut ids: Vec<String>, cx: &mut Context<Self>) {
        ids.retain(|id| !matches!(self.store.of(id), Progress::Waiting | Progress::Downloading(_)));
        if self.state.engine.is_some() || ids.is_empty() {
            return;
        }
        ids.iter().for_each(|id| { self.store.failed.remove(id); });
        self.store.waiting.push_back(ids);
        cx.notify();
        if self.store.busy() {
            return; // The one that is running takes this one next.
        }
        self.next_mod();
        cx.spawn(async move |view, cx| {
            loop {
                let Ok(Some((ids, controller))) = view.update(cx, |view, _| {
                    view.store.now.as_ref().map(|now| (now.ids.clone(), view.controller.clone()))
                }) else { break };
                let (sender, transfers) = async_channel::unbounded();
                let turn_on = view.update(cx, |view, _| {
                    ids.iter().filter(|id| view.store.turn_on.remove(*id)).cloned().collect::<Vec<_>>()
                }).unwrap_or_default();
                let tcc = ids.iter().any(|id| id == toolbox_native::tcc::ID);
                let tcc_windows = view.read_with(cx, |view, _| view.tcc_windows.clone()).ok().filter(|_| tcc);
                let owner = controller.clone();
                let work = cx.background_executor().spawn(async move {
                    let files = |id: &str| owner.lock().unwrap().mod_downloads(id);
                    let root = owner.lock().unwrap().root().to_owned();
                    let mut names: Vec<String> = Vec::new();
                    for name in ids.iter().flat_map(|id| files(id)) {
                        if !names.contains(&name) {
                            names.push(name);
                        }
                    }
                    let show = move |transfer| { let _ = sender.send_blocking(transfer); };
                    let fetched = if names.is_empty() { Ok(()) } else { follow(show, |progress| download(&root, &names, progress)) };
                    let mut failed = Vec::new();
                    for id in ids {
                        // Not all of its files came.
                        let short = fetched.as_ref().err().filter(|_| files(&id).iter().any(|name| toolbox_native::mod_store::is_missing(&root, name)));
                        let mut controller = owner.lock().unwrap();
                        let result = match short {
                            Some(error) => Err(anyhow::anyhow!("{error}")),
                            None => controller.finish_mod(&id, turn_on.contains(&id)),
                        };
                        if let Err(error) = result {
                            let detail = fetched.as_ref().err().map_or_else(|| format!("{error:#}"), |error| format!("{error:#}"));
                            controller.note("ERR", format!("[mods] Couldn't add {id}: {detail}"));
                            failed.push((id, format!("{error}.")));
                        }
                    }
                    if let Some(tcc) = tcc_windows {
                        tcc.renew(&root);
                    }
                    if !names.is_empty() {
                        toolbox_native::disk_space::shrink_in_background(&root);
                    }
                    failed
                });
                while let Ok(transfer) = transfers.recv().await {
                    let _ = view.update(cx, |view, cx| {
                        if let Some(now) = &mut view.store.now {
                            now.transfer = transfer;
                        }
                        cx.notify();
                    });
                }
                let failed = work.await;
                let updated = view.update(cx, |view, cx| {
                    view.store.failed.extend(failed);
                    let (state, day) = {
                        let controller = controller.lock().unwrap();
                        (controller.snapshot(), controller.read_dynamic_day().ok())
                    };
                    view.adopt_state(state);
                    if tcc {
                        view.tcc = (false, false);
                        view.sync_tcc();
                    }
                    view.saved_features = saved_features::read(&view.state.profile.join("modules"));
                    view.day_data = day;
                    view.mod_filter_cache = None;
                    view.next_mod();
                    view.mods_bell.ring();
                    if !view.store.busy() && view.store.then_start {
                        view.toggle_engine(cx);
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
    /// The mods on the page: active Installed/Not Installed filter and what was typed in the
    /// search box, in a name, author or description.
    pub(super) fn offers_shown(&self) -> Vec<usize> {
        let needle = self.filter_text.to_lowercase();
        let shows = |text: &str| text.to_lowercase().contains(&needle);
        self.state
            .offers
            .iter()
            .enumerate()
            .filter(|(_, offer)| {
                self.store_filter.shows(offer.installed)
                    && (needle.is_empty()
                        || [&offer.id, &offer.name, &offer.author, &offer.about]
                            .into_iter()
                            .any(|text| shows(text)))
            })
            .map(|(at, _)| at)
            .collect()
    }
    /// What Install All adds.
    pub(super) fn not_installed(&self) -> Vec<String> {
        self.state.offers.iter().filter(|offer| !offer.installed).map(|offer| offer.id.clone()).collect()
    }
    fn next_mod(&mut self) {
        self.store.now = self.store.waiting.pop_front().map(|ids| Now {
            updating: ids.iter().all(|id| self.state.modules.iter().any(|module| module.id == *id)),
            ids,
            transfer: Transfer::default(),
        });
    }
    /// What is being downloaded, "Installing Ping" or "Updating 3 mods", and how far it is.
    pub(super) fn mod_download(&self) -> Option<(String, Transfer)> {
        let Now { ids, updating, transfer } = self.store.now.as_ref()?;
        let what = match &ids[..] {
            [id] => self.state.offers.iter().find(|offer| offer.id == *id).map(|offer| &offer.name)
                .or_else(|| self.state.details.get(id).map(|detail| &detail.name))
                .unwrap_or(id).clone(),
            _ => format!("{} mods", ids.len()),
        };
        let title = match transfer.percent() {
            None => format!("Installing {what}..."),
            Some(_) if *updating => format!("Updating {what}"),
            Some(_) => format!("Installing {what}"),
        };
        Some((title, *transfer))
    }
}

#[test]
fn amounts_and_speeds_are_short() {
    let of = |done, total| amount(Transfer { done, total, speed: None });
    assert_eq!(of(0, 31_000_000), "0 of 31 MB");
    assert_eq!(of(14_300_000, 31_000_000), "14 of 31 MB");
    assert_eq!(of(100_000, 240_000), "0.1 of 0.2 MB");
    assert_eq!([0, 350_400, 999_700, 4_230_000, 52_000_000].map(speed), ["0 KB/s", "350 KB/s", "1.0 MB/s", "4.2 MB/s", "52.0 MB/s"]);
}
