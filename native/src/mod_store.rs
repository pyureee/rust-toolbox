//! Get Mods: every mod this version has, which of them someone picked, and adding one.
//! "Not added" means it isn't in `profile.json`. Its small files are built in; the mod itself
//! ([`plugins`]) and its big files ([`packs`]) come from GitHub.
use crate::{
    desktop::{removals, write_bytes, write_json, ModDetails},
    emulator_swapper::PING_REMOVER,
    profile::{is_core, Module, Profile},
    updates::{packs::{self, Pack}, plugins},
};
use anyhow::{Context, Result};
use serde::Serialize;
use serde_json::json;
use std::{
    collections::{BTreeMap, HashMap},
    fs,
    path::Path,
    sync::LazyLock,
};

mod files {
    include!(concat!(env!("OUT_DIR"), "/mod_files.rs"));
}
/// Mods that were only there for another one and are part of it now, and what they needed.
const MERGED: [(&str, &str); 2] = [("tera-guide-core", "library"), (PING, "library")];
const PING: &str = "ping";
/// Mods a new install comes with, switched on, next to the core ones. People can turn them
/// off or remove them, and get them back in Get Mods.
const STARTERS: [&str; 1] = [PING_REMOVER];
/// (mod, whose files it uses, whether it works without them)
const USES: [(&str, &str, bool); 6] = [
    ("shinra-meter-asura", "shinra-meter-asura", false),
    ("ninja-skill-effects", "ninja-skill-effects", false),
    ("priest-colors", "priest-colors", false),
    ("ping-remover-legacy", "ping-remover-legacy", false),
    // The names and icons on its settings page.
    ("battle-notify", "shinra-meter-asura", false),
    // Gets its icons from Shinra Meter if they are there, else from its own site.
    ("tcc", "shinra-meter-asura", true),
];

static SHIPPED: LazyLock<Profile> = LazyLock::new(|| {
    serde_json::from_str(include_str!("../../release/defaults/profile.json")).expect("The release profile is valid")
});
static ABOUT: LazyLock<HashMap<String, String>> = LazyLock::new(|| {
    serde_json::from_str(include_str!("../assets/mod-about.json")).expect("mod-about.json is valid")
});
static DETAILS: LazyLock<BTreeMap<String, ModDetails>> = LazyLock::new(|| {
    serde_json::from_str(include_str!("../../release/defaults/module-catalog.json")).expect("The catalog is valid")
});
/// Names and authors of every mod in this version.
pub(crate) fn details() -> &'static BTreeMap<String, ModDetails> {
    &DETAILS
}
/// Makes the packs out of a folder laid out like the install folder (for a release).
pub fn make_packs(from: &Path, out: &Path) -> Result<Vec<Pack>> {
    let mut ids: Vec<String> = USES.iter().map(|(_, pack, _)| (*pack).to_owned()).collect();
    ids.sort();
    ids.dedup();
    // Not what the app has built in, nor what mods write there themselves.
    let own = |path: &str| {
        files::FILES.binary_search_by(|(name, _)| (*name).cmp(path)).is_ok()
            || ["ninja-skill-effects/data/selected.gpk"].contains(&path)
            || ["config.json", "history.json"].iter().any(|name| path.ends_with(name))
    };
    packs::make(from, &ids, &own, out)
}
/// The mods a new install has.
pub fn starter_profile() -> Profile {
    let mut profile = SHIPPED.clone();
    profile.modules.retain(|module| (is_core(&module.id) || STARTERS.contains(&module.id.as_str())) && module.is_ported());
    profile.modules.iter_mut().for_each(|module| module.enabled = true);
    profile
}
/// Turns `root` into a new install (for a release). The packs and signed plugin files its mods
/// use have to be in [`packs::LOCAL_FOLDER`] there.
pub fn make_starter(root: &Path) -> Result<Profile> {
    let profile = starter_profile();
    let mut starter_plugins = Vec::new();
    for module in &profile.modules {
        write_built_in(root, &module.id)?;
        if let Some(pack) = pack_of(&module.id) {
            anyhow::ensure!(
                root.join(packs::LOCAL_FOLDER).join(&pack.archive).is_file(), "{} is missing", pack.archive
            );
            packs::download(root, env!("CARGO_PKG_VERSION"), &pack.id, &mut |_, _| {})?;
            packs::place(root, &pack.id)?;
        }
        if crate::plugins::is_plugin(&module.id) {
            starter_plugins.push(module.id.as_str());
        }
    }
    if !starter_plugins.is_empty() {
        plugins::install_local(root, &starter_plugins)?;
    }
    write_json(&root.join("profile.json"), &profile)?;
    Ok(profile)
}
/// Writes the small files of a mod. Settings that are already there stay.
fn write_built_in(root: &Path, id: &str) -> Result<()> {
    for (name, bytes) in files::FILES.iter().filter(|(name, _)| name.split('/').next() == Some(id)) {
        let path = name.split('/').fold(root.join("modules"), |path, part| path.join(part));
        if !path.exists() {
            write_bytes(&path, bytes)?;
        }
    }
    fs::create_dir_all(root.join("modules").join(id))?;
    Ok(())
}

/// A mod on the Get Mods page.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Offer {
    pub id: String,
    pub name: String,
    pub author: String,
    pub about: String,
    /// It is in My Mods and has its files.
    pub installed: bool,
    /// Bytes to download first; 0 if it is installed, or if it isn't known yet.
    pub download: u64,
    /// The mod itself is a download, not only its big files.
    pub plugin: bool,
}
/// A newer version of a downloaded mod.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ModUpdate {
    pub version: String,
    pub download: u64,
}
/// What [`downloads_of`] puts before a mod that is a download itself.
const PLUGIN: &str = "plugin:";
fn plugin_size(root: &Path, id: &str) -> u64 {
    plugins::waiting(root, id).map_or(0, |entry| entry.size)
}
fn lacks_plugin(root: &Path, id: &str) -> bool {
    crate::plugins::is_plugin(id) && !crate::plugins::is_ready(root, id)
}
fn lacks_plugin_in(snapshot: &plugins::Snapshot, id: &str) -> bool {
    crate::plugins::is_plugin(id)
        && !crate::plugins::is_built_in(id)
        && !snapshot.is_installed(id)
}
fn plugin_size_in(snapshot: &plugins::Snapshot, id: &str) -> u64 {
    snapshot.waiting(id).map_or(0, |entry| entry.size)
}
/// Combined view of installed files, offers and pending updates built from a single
/// directory/signature scan instead of re-scanning `plugins/` and packs per mod.
pub struct Status {
    pub incomplete: BTreeMap<String, u64>,
    pub offers: Vec<Offer>,
    pub updates: BTreeMap<String, ModUpdate>,
}
pub fn status(root: &Path, profile: &Profile) -> Status {
    let snapshot = plugins::Snapshot::scan(root);
    let ready: HashMap<&str, bool> = packs::all()
        .iter()
        .map(|pack| (pack.id.as_str(), pack.is_ready(root)))
        .collect();
    let incomplete: BTreeMap<String, u64> = USES
        .iter()
        .filter(|(user, _, optional)| !optional && has(profile, user))
        .filter_map(|(user, pack, _)| {
            let pack = packs::find(pack)?;
            let is_ready = ready.get(pack.id.as_str()).copied().unwrap_or(false);
            (!is_ready).then(|| ((*user).to_owned(), pack.size))
        })
        .chain(
            crate::plugins::IDS
                .iter()
                .filter(|id| has(profile, id) && lacks_plugin_in(&snapshot, id))
                .map(|id| ((*id).to_owned(), plugin_size_in(&snapshot, id))),
        )
        .collect();
    let mut offers: Vec<Offer> = SHIPPED
        .modules
        .iter()
        .filter(|module| !is_core(&module.id) && module.is_ported())
        .map(|module| {
            let installed = has(profile, &module.id) && !incomplete.contains_key(&module.id);
            let details = DETAILS.get(&module.id);
            Offer {
                id: module.id.clone(),
                name: details.map_or_else(|| module.id.clone(), |details| details.name.clone()),
                author: details.map_or_else(String::new, |details| details.author.clone()),
                about: ABOUT.get(&module.id).cloned().unwrap_or_default(),
                installed,
                download: if installed {
                    0
                } else {
                    pack_of(&module.id)
                        .filter(|pack| !ready.get(pack.id.as_str()).copied().unwrap_or(false))
                        .map_or(0, |pack| pack.size)
                        + if lacks_plugin_in(&snapshot, &module.id) {
                            plugin_size_in(&snapshot, &module.id)
                        } else {
                            0
                        }
                },
                plugin: crate::plugins::is_plugin(&module.id),
            }
        })
        .collect();
    offers.sort_by_key(|offer| offer.name.to_lowercase());
    let updates: BTreeMap<String, ModUpdate> = crate::plugins::IDS
        .iter()
        .filter(|id| has(profile, id) && !lacks_plugin_in(&snapshot, id))
        .filter_map(|id| {
            let entry = snapshot.waiting(id)?;
            Some(((*id).to_owned(), ModUpdate { version: entry.version.clone(), download: entry.size }))
        })
        .collect();
    Status { incomplete, offers, updates }
}
/// Newer versions of the mods in the profile, from the last check.
pub fn updates(root: &Path, profile: &Profile) -> BTreeMap<String, ModUpdate> {
    let snapshot = plugins::Snapshot::scan(root);
    crate::plugins::IDS
        .iter()
        .filter(|id| has(profile, id) && !lacks_plugin_in(&snapshot, id))
        .filter_map(|id| {
            let entry = snapshot.waiting(id)?;
            Some(((*id).to_owned(), ModUpdate { version: entry.version.clone(), download: entry.size }))
        })
        .collect()
}
/// Everything to pass to [`download`] before `id` can be added, repaired or updated.
pub fn downloads_of(root: &Path, profile: &Profile, id: &str) -> Vec<String> {
    let mut mods: Vec<&str> = missing(profile, id).iter().map(|module| module.id.as_str()).collect();
    if !mods.contains(&id) {
        mods.push(id);
    }
    let plugins = mods
        .into_iter()
        .filter(|id| crate::plugins::is_plugin(id))
        .map(|id| format!("{PLUGIN}{id}"))
        .filter(|name| is_missing(root, name));
    plugins.chain(downloads(root, profile, id).iter().map(|pack| pack.id.clone())).collect()
}
/// Whether one of [`downloads_of`] didn't arrive.
pub fn is_missing(root: &Path, name: &str) -> bool {
    match name.strip_prefix(PLUGIN) {
        Some(id) => lacks_plugin(root, id) || plugins::waiting(root, id).is_some(),
        None => packs::find(name).is_none_or(|pack| !pack.is_ready(root) && !pack.can_continue(root)),
    }
}
/// Gets [`downloads_of`] one or more mods: first the mods together, then the packs. Everything
/// that can be had is there afterwards, also if this returns an error. `progress` counts all of
/// it as one download. Blocks, so call it off the UI thread.
pub fn download(root: &Path, current: &str, names: &[String], progress: &mut dyn FnMut(u64, u64)) -> Result<()> {
    let ids: Vec<&str> = names.iter().filter_map(|name| name.strip_prefix(PLUGIN)).collect();
    let packs: Vec<&String> = names.iter().filter(|name| !name.starts_with(PLUGIN)).collect();
    let mut parts = vec![(0, ids.iter().map(|id| plugin_size(root, id)).sum())];
    parts.extend(packs.iter().map(|name| {
        let size = packs::find(name).map_or(0, |pack| pack.size);
        (if is_missing(root, name) { 0 } else { size }, size)
    }));
    one_run(parts, progress, &mut |at, progress| match at.checked_sub(1) {
        None if ids.is_empty() => Ok(()),
        None => plugins::download(root, current, &ids, progress),
        Some(pack) => packs::download(root, current, packs[pack], progress),
    })
}
/// Fetches parts one after another, also if one fails. Each only says how much of itself is
/// here; `progress` gets the sum. `parts` has that for each, as far as it is known before.
fn one_run(
    mut parts: Vec<(u64, u64)>,
    progress: &mut dyn FnMut(u64, u64),
    fetch: &mut dyn FnMut(usize, &mut dyn FnMut(u64, u64)) -> Result<()>,
) -> Result<()> {
    let mut say = |parts: &[(u64, u64)]| progress(parts.iter().map(|part| part.0).sum(), parts.iter().map(|part| part.1).sum());
    say(&parts);
    let mut result = Ok(());
    for at in 0..parts.len() {
        let got = fetch(at, &mut |done, total| {
            parts[at] = (done, total);
            say(&parts);
        });
        if got.is_ok() {
            parts[at].0 = parts[at].1;
            say(&parts);
        }
        result = result.and(got);
    }
    result
}

fn shipped(id: &str) -> Option<&'static Module> {
    SHIPPED.modules.iter().find(|module| module.id == id)
}
fn has(profile: &Profile, id: &str) -> bool {
    profile.modules.iter().any(|module| module.id == id)
}
fn pack_of(id: &str) -> Option<&'static Pack> {
    USES.iter().find(|(user, ..)| *user == id).and_then(|(_, pack, _)| packs::find(pack))
}
/// Whether a mod in `profile` uses the pack.
fn in_use(profile: &Profile, pack: &str) -> bool {
    USES.iter().any(|(user, used, _)| *used == pack && has(profile, user))
}
/// `id` and the mods it needs that aren't in the profile yet, in the order of the release.
fn missing(profile: &Profile, id: &str) -> Vec<&'static Module> {
    let mut ids = vec![id];
    let mut at = 0;
    while at < ids.len() {
        for need in shipped(ids[at]).into_iter().flat_map(|module| &module.dependencies) {
            if !ids.contains(&need.as_str()) {
                ids.push(need);
            }
        }
        at += 1;
    }
    SHIPPED.modules.iter().filter(|module| ids.contains(&module.id.as_str()) && !has(profile, &module.id)).collect()
}

/// The packs that have to be downloaded before `id` can be added, or repaired.
pub fn downloads(root: &Path, profile: &Profile, id: &str) -> Vec<&'static Pack> {
    let mut needed: Vec<&Pack> = missing(profile, id)
        .iter()
        .map(|module| module.id.as_str())
        .chain([id])
        .filter_map(pack_of)
        .filter(|pack| !pack.is_ready(root) && !removals(root).iter().any(|removal| removal.id == pack.id && pack.is_in(&removal.files)))
        .collect();
    needed.dedup_by_key(|pack| pack.id.clone());
    needed
}
/// Every mod but the core ones, which are always there. `lacking` is from [`incomplete`].
pub fn offers(root: &Path, profile: &Profile, lacking: &BTreeMap<String, u64>) -> Vec<Offer> {
    let ready: Vec<&str> = packs::all().iter().filter(|pack| pack.is_ready(root)).map(|pack| pack.id.as_str()).collect();
    let mut offers: Vec<Offer> = SHIPPED
        .modules
        .iter()
        .filter(|module| !is_core(&module.id) && module.is_ported())
        .map(|module| {
            let installed = has(profile, &module.id) && !lacking.contains_key(&module.id);
            let details = DETAILS.get(&module.id);
            Offer {
                id: module.id.clone(),
                name: details.map_or_else(|| module.id.clone(), |details| details.name.clone()),
                author: details.map_or_else(String::new, |details| details.author.clone()),
                about: ABOUT.get(&module.id).cloned().unwrap_or_default(),
                installed,
                download: if installed {
                    0
                } else {
                    pack_of(&module.id).filter(|pack| !ready.contains(&pack.id.as_str())).map_or(0, |pack| pack.size)
                        + if lacks_plugin(root, &module.id) { plugin_size(root, &module.id) } else { 0 }
                },
                plugin: crate::plugins::is_plugin(&module.id),
            }
        })
        .collect();
    offers.sort_by_key(|offer| offer.name.to_lowercase());
    offers
}
/// Mods that were added but whose files are missing or from an older version, with the size of the download.
pub fn incomplete(root: &Path, profile: &Profile) -> BTreeMap<String, u64> {
    let mut ready = HashMap::new();
    USES.iter()
        .filter(|(user, _, optional)| !optional && has(profile, user))
        .filter_map(|(user, pack, _)| {
            let pack = packs::find(pack)?;
            let ready = *ready.entry(pack.id.as_str()).or_insert_with(|| pack.is_ready(root));
            (!ready).then(|| ((*user).to_owned(), pack.size))
        })
        .chain(crate::plugins::IDS.iter().filter(|id| has(profile, id) && lacks_plugin(root, id)).map(|id| {
            ((*id).to_owned(), plugin_size(root, id))
        }))
        .collect()
}

/// Core mods are always there and on, also in an install from before they were core ones.
/// Returns whether that changed something.
pub(crate) fn keep_core(root: &Path, profile: &mut Profile) -> Result<bool> {
    // Not one of ours: the demo, for example.
    if !has(profile, "command") {
        return Ok(false);
    }
    if has(profile, PING) && has(profile, PING_REMOVER) {
        take_ping_settings(root)?;
    }
    let mut next = profile.clone();
    for (old, need) in MERGED {
        next.modules.retain(|module| module.id != old);
        for module in &mut next.modules {
            if let Some(at) = module.dependencies.iter().position(|id| id == old) {
                module.dependencies.remove(at);
                if !module.dependencies.iter().any(|id| id == need) {
                    module.dependencies.insert(at, need.into());
                }
            }
        }
    }
    for module in SHIPPED.modules.iter().filter(|module| is_core(&module.id) && module.is_ported()) {
        if !has(&next, &module.id) {
            bring_back(root, &module.id)?;
            write_built_in(root, &module.id)?;
            insert(&mut next, module);
        }
    }
    for module in next.modules.iter_mut().filter(|module| is_core(&module.id) && module.is_ported()) {
        module.enabled = true;
    }
    if next == *profile {
        return Ok(false);
    }
    write_json(&root.join("profile.json"), &next)?;
    *profile = next;
    Ok(true)
}
/// Ping Remover had its own copy of these settings, but only those of the Ping mod counted.
/// From now on its own do, so they get the values that were in use.
fn take_ping_settings(root: &Path) -> Result<()> {
    let read = |id: &str| {
        let path = crate::desktop::settings_path(root, id).ok()?;
        crate::frontend::Controller::read_separate_mod_config(&path).ok().map(|settings| (path, settings))
    };
    // Damaged settings stay as they are, to be repaired by hand.
    let Some((path, mut settings)) = read(PING_REMOVER) else { return Ok(()) };
    let used = read(PING).map(|(_, settings)| settings).unwrap_or_default();
    let before = settings.clone();
    for (key, usual) in [("maxPingCacheSize", json!(25)), ("maxAcceptedJitter", json!(300)), ("fakePing", json!(false))] {
        settings[key] = used.get(key).filter(|value| !value.is_null()).cloned().unwrap_or(usual);
    }
    if settings != before {
        write_json(&path, &settings)?;
    }
    Ok(())
}
/// Puts a mod in the list, switched on, in the same place as in the release: mods that handle
/// the same thing run in this order.
fn insert(profile: &mut Profile, module: &Module) {
    let place = |id: &str| SHIPPED.modules.iter().position(|module| module.id == id);
    let at = profile.modules.iter().rposition(|other| place(&other.id) < place(&module.id) && place(&other.id).is_some());
    profile.modules.insert(at.map_or(0, |at| at + 1), Module { enabled: true, ..module.clone() });
}

/// Adds `id`, switched on, with the mods it needs. Its [`downloads`] have to be there already.
/// If it was removed before, its settings come back. For a mod that is added already this only
/// puts its downloaded files in place. If it has to stay off, this returns why.
pub(crate) fn add(root: &Path, profile: &mut Profile, id: &str) -> Result<Option<String>> {
    let own = shipped(id).filter(|module| module.is_ported()).with_context(|| format!("{id} isn't a mod of this version"))?;
    let new = missing(profile, &own.id);
    for id in new.iter().map(|module| module.id.as_str()).chain([id]) {
        anyhow::ensure!(!lacks_plugin(root, id), "{id} isn't downloaded yet");
    }
    for module in &new {
        bring_back(root, &module.id)?;
        write_built_in(root, &module.id)?;
    }
    let mut needed: Vec<&Pack> = new.iter().map(|module| module.id.as_str()).chain([id]).filter_map(pack_of).collect();
    needed.dedup_by_key(|pack| pack.id.clone());
    for pack in needed.into_iter().filter(|pack| !pack.is_ready(root)) {
        let folder = root.join("modules").join(&pack.id);
        match removals(root).into_iter().find(|removal| removal.id == pack.id && pack.is_in(&removal.files)) {
            Some(removal) => pack.move_files(&removal.files, &folder)?,
            None => packs::place(root, &pack.id)?,
        }
    }
    if new.is_empty() {
        return Ok(None);
    }
    let mut next = profile.clone();
    new.iter().for_each(|module| insert(&mut next, module));
    let clash = next.modules.iter().find(|other| {
        other.enabled && has(profile, &other.id) && (own.conflicts.contains(&other.id) || other.conflicts.contains(&own.id))
    });
    let mut why = clash.map(|other| {
        let name = DETAILS.get(&other.id).map_or(&other.id, |details| &details.name);
        format!("it can't be on together with {name}. Turn it on in My Mods to use it instead.")
    });
    let mut off = next.clone();
    off.modules.iter_mut().filter(|module| module.id == own.id).for_each(|module| module.enabled = false);
    if why.is_none() {
        turn_on_needs(&mut next, &own.id);
        // The mod's own switch too: it may have been off when the mod was removed.
        why = crate::frontend::saved_features::commit(root, &next, &own.id, true).err().map(|error| format!("{error:#}"));
    }
    if why.is_some() {
        write_json(&root.join("profile.json"), &off)?;
        next = off;
    }
    *profile = next;
    Ok(why)
}
/// A mod that is on needs the ones it uses on as well.
fn turn_on_needs(profile: &mut Profile, id: &str) {
    let mut ids = vec![id.to_owned()];
    let mut at = 0;
    while at < ids.len() {
        if let Some(module) = profile.modules.iter_mut().find(|module| module.id == ids[at]) {
            module.enabled = true;
            let more: Vec<_> = module.dependencies.iter().filter(|need| !ids.contains(need)).cloned().collect();
            ids.extend(more);
        }
        at += 1;
    }
}
/// Puts back what a removed mod left in `desktop-history`, except where something is already.
fn bring_back(root: &Path, id: &str) -> Result<()> {
    let folder = root.join("modules").join(id);
    let Some(removal) = removals(root).into_iter().find(|removal| removal.id == id) else { return Ok(()) };
    let _still = crate::disk_space::wait();
    if let Some(pack) = packs::find(id).filter(|pack| folder.exists() && pack.is_ready(root)) {
        // Another mod kept using these.
        pack.move_files(&folder, &removal.files)?;
    }
    if !folder.exists() {
        fs::rename(&removal.files, &folder).with_context(|| format!("Bringing back the settings of {id}"))?;
    }
    Ok(())
}
/// The removed mod's big files that others still use go back to where those look for them.
pub(crate) fn keep_shared(root: &Path, profile: &Profile, id: &str, removed: &Path) -> Result<()> {
    match packs::find(id).filter(|_| in_use(profile, id)) {
        Some(pack) => pack.move_files(removed, &root.join("modules").join(id)),
        None => Ok(()),
    }
}
/// The reverse of [`keep_shared`], before the removed folder moves back.
pub(crate) fn return_shared(root: &Path, id: &str, removed: &Path) -> Result<()> {
    let folder = root.join("modules").join(id);
    match packs::find(id).filter(|_| folder.is_dir()) {
        Some(pack) => pack.move_files(&folder, removed),
        None => Ok(()),
    }
}
/// Right after starting: deletes downloads that no mod uses anymore. Settings stay.
pub fn tidy(root: &Path) -> Result<()> {
    let profile = Profile::load(root)?;
    plugins::tidy(root, &|id| has(&profile, id));
    delete_packs(root, &profile);
    Ok(())
}
/// Right after removing a mod: deletes what was downloaded for it. Settings stay.
pub fn removed(root: &Path, profile: &Profile, id: &str) {
    if crate::plugins::is_plugin(id) {
        plugins::delete(root, id);
    }
    delete_packs(root, profile);
}
fn delete_packs(root: &Path, profile: &Profile) {
    let _still = crate::disk_space::wait();
    let removals = removals(root);
    for pack in packs::all() {
        if in_use(profile, &pack.id) {
            pack.mark(root);
        } else {
            pack.delete_from(&root.join("modules").join(&pack.id));
        }
        for removal in removals.iter().filter(|removal| removal.id == pack.id) {
            pack.delete_from(&removal.files);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::emulator_swapper::NGSP;
    use crate::frontend::Controller;
    const METER: &str = "shinra-meter-asura";
    const RELEASE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../release");

    /// Stand-ins for a pack's files, with the right names and sizes.
    fn fake_files(root: &Path, id: &str) {
        let list: serde_json::Value = serde_json::from_str(include_str!("../../release/mod-packs.json")).unwrap();
        let pack = list.as_array().unwrap().iter().find(|pack| pack["id"] == id).unwrap();
        let folder = root.join("modules").join(id);
        for file in pack["files"].as_array().unwrap() {
            let path = folder.join(file["path"].as_str().unwrap());
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::File::create(path).unwrap().set_len(file["size"].as_u64().unwrap()).unwrap();
        }
    }
    /// The smallest list of mods there can be.
    fn core_profile() -> Profile {
        let mut profile = SHIPPED.clone();
        profile.modules.retain(|module| is_core(&module.id) && module.is_ported());
        profile.modules.iter_mut().for_each(|module| module.enabled = true);
        profile
    }
    fn core() -> Vec<String> {
        core_profile().modules.into_iter().map(|module| module.id).collect()
    }
    /// An install where every mod but the core ones was removed.
    fn new_install(root: &Path) {
        crate::built_in::use_mods();
        for file in fs::read_dir(format!("{RELEASE}/defaults")).unwrap().flatten().filter(|file| file.path().is_file()) {
            fs::copy(file.path(), root.join(file.file_name())).unwrap();
        }
        write_json(&root.join("profile.json"), &core_profile()).unwrap();
        fs::create_dir_all(root.join("modules")).unwrap();
    }
    fn ids(root: &Path) -> Vec<String> {
        Profile::load(root).unwrap().modules.into_iter().map(|module| module.id).collect()
    }
    fn to_install(ui: &Controller) -> Vec<String> {
        ui.snapshot().offers.iter().filter(|offer| !offer.installed).map(|offer| offer.id.clone()).collect()
    }
    fn count(folder: &Path) -> usize {
        fs::read_dir(folder).map_or(0, |entries| entries.flatten().map(|entry| if entry.path().is_dir() { count(&entry.path()) } else { 1 }).sum())
    }

    #[test]
    fn every_mod_is_offered_with_a_description_and_the_packs_are_known() {
        let tmp = tempfile::tempdir().unwrap();
        let offers = offers(tmp.path(), &core_profile(), &BTreeMap::new());
        assert!(offers.iter().all(|offer| !offer.installed));
        let known: Vec<&str> = offers.iter().map(|offer| offer.id.as_str()).collect();
        for module in &SHIPPED.modules {
            assert_ne!(known.contains(&module.id.as_str()), is_core(&module.id), "{}", module.id);
        }
        for offer in &offers {
            assert!(!offer.about.is_empty() && !offer.name.is_empty(), "{} needs a description", offer.id);
        }
        assert_eq!(ABOUT.len(), offers.len());
        for (mod_id, pack, _) in USES {
            assert!(shipped(mod_id).is_some() && packs::find(pack).is_some_and(|pack| pack.size > 1_000_000), "{mod_id}");
        }
        assert_eq!(packs::all().len(), 4);
        // Settings are never part of a pack, and neither is what the app has built in.
        let list = include_str!("../../release/mod-packs.json");
        assert!(!list.contains("config.json") && !list.contains("selected.gpk") && !list.contains("events-"));
    }

    #[cfg(feature = "shinra-preview")]
    #[test]
    fn a_new_install_has_the_starter_mods_on_and_they_can_leave_and_come_back() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        new_install(root);
        let profile = starter_profile();
        let mut wanted: Vec<_> = STARTERS.iter().chain(&crate::profile::CORE).map(|id| (*id).to_owned()).collect();
        let mut listed: Vec<_> = profile.modules.iter().map(|module| module.id.clone()).collect();
        wanted.sort();
        listed.sort();
        assert_eq!(listed, wanted);
        assert!(profile.modules.iter().all(|module| module.enabled));
        profile.ensure_startable().unwrap();
        write_json(&root.join("profile.json"), &profile).unwrap();
        profile.modules.iter().for_each(|module| write_built_in(root, &module.id).unwrap());
        fake_files(root, METER);
        fake_files(root, "ping-remover-legacy");
        let mut ui = Controller::open(root).unwrap();
        assert!(ui.snapshot().incomplete.is_empty() && ui.snapshot().startup_blocker.is_none());
        for id in crate::profile::CORE {
            assert!(ui.remove_module(id).is_err() && ui.set_module_enabled(id, false).is_err(), "{id} stays");
        }
        for id in STARTERS {
            ui.set_module_enabled(id, false).unwrap();
            ui.remove_module(id).unwrap_or_else(|error| panic!("{id}: {error:#}"));
            assert!(to_install(&ui).iter().any(|offer| offer == id), "{id}");
        }
        assert_eq!(ids(root), core());
        assert_eq!(ui.mod_downloads("ping-remover-legacy"), ["ping-remover-legacy"]);
        fake_files(root, "ping-remover-legacy");
        // On again, although it was off when it was removed.
        ui.add_mod("ping-remover-legacy").unwrap();
        assert_eq!(Profile::load(root).unwrap(), profile);
    }

    #[test]
    fn core_mods_come_back_and_on_without_touching_the_others() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        new_install(root);
        fake_files(root, METER);
        // From before they were core mods: one is gone, the others are off.
        let mut old = SHIPPED.clone();
        old.modules.retain(|module| module.id != "bugfix" && module.is_ported());
        for module in &mut old.modules {
            module.enabled = ["command", "tera-game-state", "auto-loot"].contains(&module.id.as_str());
        }
        write_json(&root.join("profile.json"), &old).unwrap();
        drop(Controller::open(root).unwrap());
        let now = Profile::load(root).unwrap();
        assert_eq!(now.modules.len(), old.modules.len() + 1);
        for module in &now.modules {
            assert_eq!(module.enabled, is_core(&module.id) || module.id == "auto-loot", "{}", module.id);
        }
        now.ensure_startable().unwrap();
        // Nothing left to do: the file stays as it is.
        let written = fs::metadata(root.join("profile.json")).unwrap().modified().unwrap();
        drop(Controller::open(root).unwrap());
        assert_eq!(fs::metadata(root.join("profile.json")).unwrap().modified().unwrap(), written);
    }

    #[test]
    fn a_new_install_that_gets_every_mod_equals_the_old_full_download() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        new_install(root);
        let mut ui = Controller::open(root).unwrap();
        assert_eq!(ids(root), core());
        for pack in packs::all() {
            assert!(!ui.mod_downloads(&pack.id).is_empty() || pack.id == METER && !cfg!(feature = "shinra-preview"));
            fake_files(root, &pack.id);
        }
        let mut offered: Vec<String> = ui.snapshot().offers.iter().map(|offer| offer.id.clone()).collect();
        offered.reverse();
        for id in offered {
            assert!(ui.mod_downloads(&id).is_empty());
            ui.add_mod(&id).unwrap_or_else(|error| panic!("{id}: {error:#}"));
        }
        // Same mods, same order. All are on, except the one of two that can't be on together
        // which came last.
        let mut expected = SHIPPED.clone();
        expected.modules.retain(Module::is_ported);
        expected.modules.iter_mut().for_each(|module| module.enabled = module.id != "ngsp_100");
        let now = Profile::load(root).unwrap();
        assert_eq!(now, expected);
        now.ensure_startable().unwrap();
        assert!(ui.snapshot().logs.iter().any(|log| log.message.contains("can't be on together with")));
        assert!(to_install(&ui).is_empty() && ui.snapshot().incomplete.is_empty());
        for (name, bytes) in files::FILES {
            let id = name.split('/').next().unwrap();
            // The switch in a mod's own settings is on as well.
            if !is_core(id) && !name.ends_with("config.json") && !name.ends_with("settings.json") {
                assert_eq!(fs::read(root.join("modules").join(name)).unwrap(), *bytes, "{name}");
            }
        }
    }

    #[test]
    fn an_installed_mod_keeps_its_place_in_get_mods() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        new_install(root);
        let mut ui = Controller::open(root).unwrap();
        let before = ui.snapshot().offers;
        assert_eq!(to_install(&ui).len(), before.len());
        ui.add_mod("tera-guide").unwrap();
        let after = ui.snapshot().offers;
        assert_eq!(after.len(), before.len());
        for (after, before) in after.iter().zip(before.iter()) {
            assert_eq!((&after.id, after.installed), (&before.id, after.id == "tera-guide"));
        }
        ui.remove_module("tera-guide").unwrap();
        assert_eq!(ui.snapshot().offers, before);
    }

    #[test]
    fn a_download_in_parts_counts_as_one() {
        // The mods' own files, of which nothing is known yet, a pack that is here and one that isn't.
        let mut shown = Vec::new();
        let result = one_run(vec![(0, 0), (50, 50), (0, 30)], &mut |done, total| shown.push((done, total)), &mut |at, progress| {
            match at {
                0 => [5, 20].into_iter().for_each(|done| progress(done, 20)),
                1 => progress(50, 50),
                _ => [10, 30].into_iter().for_each(|done| progress(done, 30)),
            }
            Ok(())
        });
        assert!(result.is_ok());
        shown.dedup();
        assert_eq!(shown, [(50, 80), (55, 100), (70, 100), (80, 100), (100, 100)]);
        // One that fails doesn't stop the others, and isn't counted as here.
        let mut last = (0, 0);
        let result = one_run(vec![(0, 20), (0, 50), (0, 30)], &mut |done, total| last = (done, total), &mut |at, _| {
            anyhow::ensure!(at != 1, "No connection");
            Ok(())
        });
        assert!(result.is_err());
        assert_eq!(last, (50, 100));
    }

    #[test]
    fn adding_brings_what_a_mod_needs_and_it_can_be_turned_on() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        new_install(root);
        let mut ui = Controller::open(root).unwrap();
        ui.add_mod("tera-guide").unwrap();
        let (mut now, mut wanted) = (ids(root), core());
        wanted.push("tera-guide".into());
        now.sort();
        wanted.sort();
        assert_eq!(now, wanted);
        let now = Profile::load(root).unwrap();
        assert!(now.modules.iter().all(|module| module.enabled));
        now.ensure_startable().unwrap();
        assert!(ui.add_mod("no-such-mod").is_err());
        // A mod with big files waits for them.
        assert!(ui.add_mod("ninja-skill-effects").is_err());
        assert!(!ids(root).contains(&"ninja-skill-effects".to_owned()));
    }

    #[test]
    fn tera_guide_core_becomes_part_of_tera_guide() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        new_install(root);
        for on in [true, false] {
            let mut old = SHIPPED.clone();
            let at = old.modules.iter().position(|module| module.id == "tera-guide").unwrap();
            old.modules[at].enabled = on;
            old.modules[at].dependencies = vec!["tera-guide-core".into()];
            let core = Module { id: "tera-guide-core".into(), dependencies: vec!["library".into()], ..old.modules[at].clone() };
            old.modules.insert(at + 1, core);
            assert!(keep_core(root, &mut old).unwrap());
            let mut expected = SHIPPED.clone();
            expected.modules[at].enabled = on;
            expected.modules.iter_mut().filter(|module| is_core(&module.id)).for_each(|module| module.enabled = true);
            assert_eq!(old, expected);
            assert_eq!(Profile::load(root).unwrap(), expected);
            assert!(!keep_core(root, &mut old).unwrap());
        }
    }

    /// The mods of a version in which Ping was its own mod, which these three needed.
    fn with_ping(on: &[&str]) -> Profile {
        let mut old = SHIPPED.clone();
        let at = old.modules.iter().position(|module| module.id == PING_REMOVER).unwrap();
        let ping = Module { id: PING.into(), dependencies: vec!["library".into()], conflicts: vec![], ..old.modules[at].clone() };
        old.modules.insert(at, ping);
        for module in &mut old.modules {
            if [PING_REMOVER, NGSP, crate::emulator_swapper::ID].contains(&module.id.as_str()) {
                module.dependencies = ["library", PING, "tera-game-state"].map(str::to_owned).into();
            }
            module.enabled = is_core(&module.id) || on.contains(&module.id.as_str());
        }
        old
    }
    fn is_on(root: &Path) -> Vec<String> {
        let modules = Profile::load(root).unwrap().modules;
        modules.into_iter().filter(|module| module.enabled && !is_core(&module.id)).map(|module| module.id).collect()
    }

    #[test]
    fn ping_becomes_part_of_ping_remover() {
        for on in [&[PING, PING_REMOVER][..], &[PING, NGSP], &[PING, NGSP, crate::emulator_swapper::ID], &[PING], &[]] {
            let tmp = tempfile::tempdir().unwrap();
            let root = tmp.path();
            new_install(root);
            let file = |id: &str| root.join("modules").join(id).join("config.json");
            write_json(&root.join("profile.json"), &with_ping(on)).unwrap();
            // Only the settings of Ping counted, so they are what stays.
            write_json(&file(PING), &json!({"maxPingCacheSize":40,"maxAcceptedJitter":120,"fakePing":true,"usingVPN":true})).unwrap();
            let mine = json!({"enabled":false,"dash":31,"maxPingCacheSize":10,"maxAcceptedJitter":350,"fakePing":false});
            write_json(&file(PING_REMOVER), &mine).unwrap();
            drop(Controller::open(root).unwrap());
            let kept: Vec<_> = on.iter().filter(|id| **id != PING).copied().collect();
            assert_eq!(is_on(root), kept, "Everything else stays as it was");
            let now = Profile::load(root).unwrap();
            now.ensure_startable().unwrap();
            assert!(!has(&now, PING) && now.modules.iter().all(|module| !module.dependencies.iter().any(|need| need == PING)));
            assert_eq!(ids(root), SHIPPED.modules.iter().map(|module| module.id.clone()).collect::<Vec<_>>());
            let saved = || Controller::read_separate_mod_config(&file(PING_REMOVER)).unwrap();
            let wanted = json!({"enabled":false,"dash":31,"maxPingCacheSize":40,"maxAcceptedJitter":120,"fakePing":true});
            assert_eq!(saved(), wanted);
            // It happens once: what someone picks later stays.
            let later = json!({"enabled":true,"maxPingCacheSize":7});
            write_json(&file(PING_REMOVER), &later).unwrap();
            drop(Controller::open(root).unwrap());
            assert_eq!(saved(), later);
        }
    }

    #[test]
    fn damaged_or_missing_ping_settings_do_not_stop_an_update() {
        // (Ping's file, Ping Remover's file, what Ping Remover has afterwards)
        let usual = r#"{"maxPingCacheSize":25,"maxAcceptedJitter":300,"fakePing":false}"#;
        for (ping, own, expected) in [
            (None, Some(r#"{"maxPingCacheSize":10,"maxAcceptedJitter":350}"#), Some(usual)),
            (Some("damaged"), Some("{}"), Some(usual)),
            (Some(r#"{"maxPingCacheSize":null}"#), Some("{}"), Some(usual)),
            (Some(usual), Some("damaged"), Some("damaged")),
            (Some(usual), None, None),
        ] {
            let tmp = tempfile::tempdir().unwrap();
            let root = tmp.path();
            new_install(root);
            write_json(&root.join("profile.json"), &with_ping(&[PING, PING_REMOVER])).unwrap();
            let file = |id: &str| root.join("modules").join(id).join("config.json");
            for (id, text) in [(PING, ping), (PING_REMOVER, own)] {
                if let Some(text) = text {
                    write_bytes(&file(id), text.as_bytes()).unwrap();
                }
            }
            drop(Controller::open(root).unwrap());
            assert!(!ids(root).contains(&PING.to_owned()));
            let now = fs::read_to_string(file(PING_REMOVER)).ok();
            let parse = |text: &str| serde_json::from_str::<serde_json::Value>(text).unwrap_or_else(|_| json!(text));
            assert_eq!(now.as_deref().map(parse), expected.map(parse));
        }
    }

    #[test]
    fn ping_remover_and_ngsp_switch_each_other_off_and_nothing_else() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        new_install(root);
        for id in [PING_REMOVER, NGSP] {
            write_built_in(root, id).unwrap();
        }
        let mut old = SHIPPED.clone();
        old.modules.iter_mut().for_each(|module| {
            module.enabled = is_core(&module.id) || [PING_REMOVER, "auto-loot", "pinger.js"].contains(&module.id.as_str());
        });
        write_json(&root.join("profile.json"), &old).unwrap();
        let mut ui = Controller::open(root).unwrap();
        let mut others = is_on(root);
        others.retain(|id| id != PING_REMOVER);
        for (id, other) in [(NGSP, "Ping-Remover (patch 100)"), (PING_REMOVER, "NGSP (patch 100)"), (NGSP, "Ping-Remover (patch 100)")] {
            ui.set_module_enabled(id, true).unwrap();
            let on = is_on(root);
            let emulators: Vec<_> = on.iter().filter(|id| [PING_REMOVER, NGSP].contains(&id.as_str())).collect();
            assert_eq!(emulators, [id]);
            assert_eq!(on.len(), others.len() + 1);
            assert!(others.iter().all(|other| on.contains(other)));
            assert!(ui.snapshot().logs.iter().any(|log| log.message.contains(&format!("Turned off {other}: it can't be on together with"))));
        }
        // Off is only off.
        ui.set_module_enabled(NGSP, false).unwrap();
        assert_eq!(is_on(root), others);
        assert!(ui.set_module_enabled("command", false).is_err());
    }

    #[test]
    fn someone_who_updates_keeps_every_mod_setting_and_file() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        new_install(root);
        // 0.2.71: everything is there, with their own choices.
        for (name, bytes) in files::FILES {
            write_bytes(&root.join("modules").join(name), bytes).unwrap();
        }
        packs::all().iter().for_each(|pack| fake_files(root, &pack.id));
        let mut profile = SHIPPED.clone();
        for module in &mut profile.modules {
            module.enabled = is_core(&module.id) || ["ping-remover-legacy", "auto-loot"].contains(&module.id.as_str());
        }
        write_json(&root.join("profile.json"), &profile).unwrap();
        fs::write(root.join("modules/auto-loot/config.json"), "{\"mine\":1}").unwrap();
        let (before, listed) = (fs::read(root.join("profile.json")).unwrap(), count(&root.join("modules")));
        let mut ui = Controller::open(root).unwrap();
        ui.tidy_mod_files().unwrap();
        let view = ui.snapshot();
        assert_eq!(fs::read(root.join("profile.json")).unwrap(), before);
        assert!(to_install(&ui).is_empty() && view.incomplete.is_empty());
        assert_eq!(fs::read_to_string(root.join("modules/auto-loot/config.json")).unwrap(), "{\"mine\":1}");
        // Only one small marker per pack is new.
        assert_eq!(count(&root.join("modules")), listed + packs::all().len());
        ui.tidy_mod_files().unwrap();
        assert_eq!(count(&root.join("modules")), listed + packs::all().len());
    }

    #[test]
    fn a_mod_someone_never_had_shows_up_in_get_mods_and_not_by_itself() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        new_install(root);
        let mut old = SHIPPED.clone();
        old.modules.retain(|module| !["preset-switch", "tcc"].contains(&module.id.as_str()));
        write_json(&root.join("profile.json"), &old).unwrap();
        // An old list of names doesn't know them either.
        fs::write(root.join("module-catalog.json"), "{}").unwrap();
        packs::all().iter().for_each(|pack| fake_files(root, &pack.id));
        let mut ui = Controller::open(root).unwrap();
        assert_eq!(to_install(&ui), ["preset-switch", "tcc"]);
        assert_eq!(Profile::load(root).unwrap().modules.len(), old.modules.len());
        ui.add_mod("preset-switch").unwrap();
        assert_eq!(ui.snapshot().details["preset-switch"].name, "Preset Switch");
    }

    #[test]
    fn a_removed_mod_is_downloaded_again_and_keeps_its_settings() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        new_install(root);
        let id = "ping-remover-legacy";
        let folder = root.join("modules").join(id);
        fake_files(root, id);
        let mut ui = Controller::open(root).unwrap();
        ui.add_mod(id).unwrap();
        let mine = "{\"mine\":1}";
        fs::write(folder.join("config.json"), mine).unwrap();
        ui.remove_module(id).unwrap();
        // The big files are gone at once, the settings aren't.
        let size = packs::find(id).unwrap().size;
        let offered = |ui: &Controller| {
            let offers = ui.snapshot().offers;
            let offer = offers.iter().find(|offer| offer.id == id).unwrap();
            (offer.installed, offer.download)
        };
        assert!(!folder.exists());
        assert_eq!(offered(&ui), (false, size));
        ui.undo_remove().unwrap();
        // In My Mods again, but not installed without its files.
        assert_eq!(ui.snapshot().incomplete[id], size);
        assert_eq!(offered(&ui), (false, size));
        assert_eq!(fs::read_to_string(folder.join("config.json")).unwrap(), "{\"mine\":1}");
        ui.remove_module(id).unwrap();
        assert_eq!(ui.mod_downloads(id), [id]);
        let left = removals(root).into_iter().next().unwrap();
        assert!(!left.files.join("skills").exists() && !left.files.join("skills.json").exists());
        assert_eq!(fs::read_to_string(left.files.join("config.json")).unwrap(), "{\"mine\":1}");
        // Get Mods downloads them, and the settings are back.
        fake_files(root, id);
        ui.add_mod(id).unwrap();
        assert_eq!(fs::read_to_string(folder.join("config.json")).unwrap(), mine);
        assert!(!ui.snapshot().incomplete.contains_key(id));
        assert_eq!(offered(&ui), (true, 0));
        // These settings are damaged, so it stays off and says so.
        assert!(!Profile::load(root).unwrap().modules.iter().find(|module| module.id == id).unwrap().enabled);
        assert!(ui.snapshot().logs.iter().any(|log| log.message.contains("but it is off: Missing or invalid enabled")));
    }

    #[cfg(feature = "shinra-preview")]
    #[test]
    fn mods_that_share_files_never_take_them_from_each_other() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        new_install(root);
        fake_files(root, METER);
        let meter = root.join("modules").join(METER);
        let ready = || packs::find(METER).unwrap().is_ready(root);
        let mut ui = Controller::open(root).unwrap();
        ui.add_mod("battle-notify").unwrap();
        fs::write(meter.join("config.json"), "{\"mine\":1}").unwrap();
        ui.remove_module("battle-notify").unwrap();
        ui.tidy_mod_files().unwrap();
        assert!(ready() && ui.snapshot().incomplete.is_empty(), "The meter still needs them");
        // Without them the meter says so, and the mods that use the same files bring them.
        fs::remove_dir_all(&meter).unwrap();
        ui.tidy_mod_files().unwrap();
        ui.refresh_mod_files();
        assert!(ui.snapshot().incomplete.contains_key(METER) && ui.snapshot().startup_blocker.is_none());
        for id in ["battle-notify", "tcc", METER] {
            assert_eq!(ui.mod_downloads(id), [METER]);
        }
    }
}
