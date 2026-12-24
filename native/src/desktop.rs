//! Native desktop metadata and reversible profile management. No legacy code runs.
use crate::profile::{Module, Profile};
use anyhow::{ensure, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::BTreeMap,
    fs,
    io::Write,
    path::{Path, PathBuf},
};
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ModDetails {
    pub name: String,
    pub author: String,
    pub version: String,
    pub settings: bool,
}
pub fn details(info: &toolbox_core::ModInfo) -> ModDetails {
    ModDetails {
        name: info.display_name(),
        author: info.author.as_str().unwrap_or("").into(),
        version: match &info.version {
            Value::String(value) => value.clone(),
            Value::Number(value) => value.to_string(),
            _ => String::new(),
        },
        settings: info.has_settings_schema(),
    }
}
/// Mods that came after the first release, and the settings each one starts with. The release profile
/// has every mod off, for new installations. In an existing one these are loaded, and their settings
/// decide whether they are on. The ones in `STARTS_OFF` wait to be turned on.
const NEW_MODS: &[(&str, &str)] = &[
    (
        "true-everful-nostrum",
        include_str!("../../release/modules/true-everful-nostrum/config.json"),
    ),
    (
        "achievement-tracker",
        include_str!("../../release/modules/achievement-tracker/config.json"),
    ),
    (crate::party_deaths::ID, crate::party_deaths::SETTINGS),
    (crate::emulator_swapper::ID, crate::emulator_swapper::SETTINGS),
    (crate::tcc::ID, crate::tcc::SETTINGS),
    (crate::priest_colors::ID, crate::priest_colors::SETTINGS),
    (crate::scythe_counter::ID, crate::scythe_counter::SETTINGS),
    (crate::edge_ui::ID, crate::edge_ui::SETTINGS),
    (crate::preset_switch::ID, crate::preset_switch::SETTINGS),
];
/// These have no switch in their settings, or one that leaves their windows open.
const STARTS_OFF: [&str; 4] =
    [crate::tcc::ID, crate::priest_colors::ID, crate::edge_ui::ID, crate::preset_switch::ID];
fn has(profile: &Profile, id: &str) -> bool {
    profile.modules.iter().any(|module| module.id == id)
}
pub(crate) fn has_new_mods(profile: &Profile) -> bool {
    NEW_MODS.iter().all(|(id, _)| has(profile, id))
}
/// An update keeps everyone's own list of mods, so a new mod would never show up in it.
/// This adds the ones that are missing and returns their IDs. A removed mod stays away.
pub(crate) fn add_new_mods(root: &Path) -> Result<Vec<&'static str>> {
    let _lock = lock(root)?;
    let mut profile = Profile::load(root)?;
    let shipped: Profile =
        serde_json::from_str(include_str!("../../release/defaults/profile.json"))?;
    let removed = removed_ids(root);
    let mut added = Vec::new();
    for (id, settings) in NEW_MODS {
        if has(&profile, id) || removed.iter().any(|removed| removed == id) {
            continue;
        }
        let mut module = shipped
            .modules
            .iter()
            .find(|module| module.id == *id)
            .context("New mod is missing from the release profile")?
            .clone();
        // Never keep Toolbox from starting because of a mod nobody asked for.
        module.enabled = !STARTS_OFF.contains(id) && module.dependencies.iter().all(|need| {
            profile.modules.iter().any(|module| module.id == *need && module.enabled)
        });
        let file = settings_path(root, id)?;
        if !file.exists() {
            write_bytes(&file, settings.as_bytes())?;
        }
        profile.modules.push(module);
        added.push(*id);
    }
    if !added.is_empty() {
        write_json(&root.join("profile.json"), &profile)?;
    }
    Ok(added)
}
fn removed_ids(root: &Path) -> Vec<String> {
    fs::read_dir(root.join("desktop-history"))
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| {
            let raw = fs::read(entry.path().join("change.json")).ok()?;
            Some(serde_json::from_slice::<Removed>(&raw).ok()?.id)
        })
        .collect()
}
pub fn catalog(root: &Path, modules: &[Module]) -> Result<BTreeMap<String, ModDetails>> {
    let path = root.join("module-catalog.json");
    let mut values: BTreeMap<String, ModDetails> = if path.exists() {
        serde_json::from_slice(&fs::read(path)?)?
    } else {
        BTreeMap::new()
    };
    // Updates keep the old file, which does not know the names of new mods.
    let mut shipped: BTreeMap<String, ModDetails> =
        serde_json::from_str(include_str!("../../release/defaults/module-catalog.json"))?;
    for (id, _) in NEW_MODS {
        if let Some(details) = shipped.remove(*id) {
            values.entry((*id).into()).or_insert(details);
        }
    }
    let revisions = crate::ports::revisions_shared();
    for module in modules {
        let item = values
            .entry(module.id.clone())
            .or_insert_with(|| ModDetails {
                name: revisions[&module.id]["label"]
                    .as_str()
                    .unwrap_or(&module.id)
                    .into(),
                author: String::new(),
                version: String::new(),
                settings: false,
            });
        item.settings |= module.id == "camera-control" || settings_path(root, &module.id)?.exists();
    }
    values.retain(|id, _| modules.iter().any(|module| module.id == *id));
    Ok(values)
}
pub fn settings_path(root: &Path, id: &str) -> Result<PathBuf> {
    ensure!(
        Path::new(id).components().count() == 1
            && Path::new(id)
                .components()
                .all(|part| matches!(part, std::path::Component::Normal(_)))
            && !id.starts_with('.'),
        "Invalid module ID"
    );
    let revisions = crate::ports::revisions_shared();
    let name = revisions[id]["options"]["settingsFile"]
        .as_str()
        .unwrap_or("config.json");
    ensure!(
        Path::new(name).components().all(|part| matches!(
            part,
            std::path::Component::Normal(_) | std::path::Component::CurDir
        )),
        "Invalid settings path"
    );
    Ok(root.join("modules").join(id).join(name))
}
pub fn write_json(path: &Path, value: &impl Serialize) -> Result<()> {
    write_bytes(path, &serde_json::to_vec_pretty(value)?)
}
pub(crate) fn write_bytes(path: &Path, bytes: &[u8]) -> Result<()> {
    let parent = path.parent().context("Missing profile directory")?;
    fs::create_dir_all(parent)?;
    let mut staged = tempfile::NamedTempFile::new_in(parent)?;
    staged.write_all(bytes)?;
    staged.as_file().sync_all()?;
    staged.persist(path).context("Saving native desktop data")?;
    Ok(())
}
pub fn lock(root: &Path) -> Result<fs::File> {
    let file = fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(root.join("native.lock"))?;
    file.try_lock()
        .context("Stop this profile's proxy before changing modules")?;
    Ok(file)
}
pub fn toggle(profile: &mut Profile, id: &str) -> Result<()> {
    let current = profile
        .modules
        .iter()
        .find(|module| module.id == id)
        .context("Module is not installed")?;
    ensure!(
        !matches!(id, "command" | "tera-game-state"),
        "This is a required core module"
    );
    let enabling = !current.enabled;
    if enabling {
        ensure!(
            current.is_ported(),
            "This module still needs a native Rust port"
        );
    }
    let mut next = profile.clone();
    let mut ids = vec![id.to_owned()];
    if enabling {
        let mut at = 0;
        while at < ids.len() {
            let module = next
                .modules
                .iter()
                .find(|module| module.id == ids[at])
                .with_context(|| format!("{id} requires enabled native module {}", ids[at]))?;
            ensure!(
                module.is_ported(),
                "Dependency {} has no native port",
                module.id
            );
            for dependency in &module.dependencies {
                if !ids.contains(dependency) {
                    ids.push(dependency.clone());
                }
            }
            at += 1;
        }
    } else {
        loop {
            let add = next
                .modules
                .iter()
                .filter(|module| {
                    module.enabled
                        && !ids.contains(&module.id)
                        && module
                            .dependencies
                            .iter()
                            .any(|dependency| ids.contains(dependency))
                })
                .map(|module| module.id.clone())
                .collect::<Vec<_>>();
            if add.is_empty() {
                break;
            }
            ids.extend(add);
        }
    }
    for module in &mut next.modules {
        if ids.contains(&module.id) {
            module.enabled = enabling;
        }
    }
    next.camera_enabled = next
        .modules
        .iter()
        .any(|module| module.id == "camera-control" && module.enabled);
    if enabling {
        next.ensure_startable()?;
    }
    *profile = next;
    Ok(())
}
#[derive(Serialize, Deserialize)]
struct Removed {
    profile: Profile,
    after: Profile,
    id: String,
}
pub fn remove(root: &Path, profile: &mut Profile, id: &str) -> Result<String> {
    settings_path(root, id)?;
    ensure!(
        !matches!(id, "command" | "tera-game-state"),
        "Core modules cannot be removed"
    );
    ensure!(
        profile.modules.iter().any(|module| module.id == id),
        "Module is not installed"
    );
    let mut next = profile.clone();
    if next
        .modules
        .iter()
        .find(|module| module.id == id)
        .unwrap()
        .enabled
    {
        toggle(&mut next, id)?;
    }
    next.modules.retain(|module| module.id != id);
    let history = root.join("desktop-history");
    fs::create_dir_all(&history)?;
    ensure!(
        history.canonicalize()?.starts_with(root.canonicalize()?),
        "History directory escaped this profile"
    );
    let saved = tempfile::Builder::new()
        .prefix("removed-")
        .tempdir_in(&history)?
        .keep();
    let name = saved.file_name().unwrap().to_string_lossy().into_owned();
    write_json(
        &saved.join("change.json"),
        &Removed {
            profile: profile.clone(),
            after: next.clone(),
            id: id.into(),
        },
    )?;
    let folder = root.join("modules").join(id);
    let moved = folder.exists();
    if moved {
        ensure!(
            folder
                .canonicalize()?
                .starts_with(root.canonicalize()?.join("modules")),
            "Module folder escaped this profile"
        );
        let _still = crate::disk_space::wait();
        fs::rename(&folder, saved.join("module"))?;
    }
    if let Err(error) = write_json(&root.join("profile.json"), &next) {
        if moved {
            let _ = fs::rename(saved.join("module"), &folder);
        }
        return Err(error);
    }
    *profile = next;
    Ok(name)
}
pub fn undo_remove(root: &Path, history: &str) -> Result<Profile> {
    ensure!(
        Path::new(history).components().count() == 1 && history.starts_with("removed-"),
        "Invalid history ID"
    );
    let saved = root.join("desktop-history").join(history);
    let change: Removed = serde_json::from_slice(&fs::read(saved.join("change.json"))?)?;
    let current = Profile::load(root)?;
    settings_path(root, &change.id)?;
    ensure!(
        current == change.after,
        "Module flags changed after removal; the saved files remain in desktop-history"
    );
    ensure!(
        !current.modules.iter().any(|module| module.id == change.id),
        "A module with this ID has already been installed"
    );
    let destination = root.join("modules").join(&change.id);
    ensure!(!destination.exists(), "Module folder already exists");
    let moved = saved.join("module").exists();
    if moved {
        let _still = crate::disk_space::wait();
        fs::rename(saved.join("module"), &destination)?;
    }
    if let Err(error) = write_json(&root.join("profile.json"), &change.profile) {
        if moved {
            let _ = fs::rename(&destination, saved.join("module"));
        }
        return Err(error);
    }
    Ok(change.profile)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn unported_modules_can_be_disabled_one_by_one_and_unknown_javascript_is_not_installed() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("native");
        crate::profile::init_demo(&root).unwrap();
        let mut profile = Profile::load(&root).unwrap();
        for id in ["tera-guide", "tera-guide-core"] {
            profile.modules.push(Module {
                id: id.into(),
                enabled: true,
                implementation: "needs-porting".into(),
                source_hash: String::new(),
                settings_hash: String::new(),
                dependencies: vec![],
                conflicts: vec![],
                reason: String::new(),
                command_prefix: id.into(),
                reloadable: false,
            });
        }
        toggle(&mut profile, "tera-guide").unwrap();
        assert!(profile.ensure_startable().is_err());
        toggle(&mut profile, "tera-guide-core").unwrap();
        profile.ensure_startable().unwrap();
        write_json(&root.join("profile.json"), &profile).unwrap();
        let js = tmp.path().join("unknown.js");
        fs::write(&js, "throw new Error('must never run');").unwrap();
        assert!(crate::import::install_local_native(&root, &js).is_err());
        assert_eq!(Profile::load(&root).unwrap(), profile);
        assert!(!root.join("modules/unknown.js").exists());
    }
    #[test]
    fn new_mods_reach_people_who_update_and_stay_removed() {
        let release = Path::new(env!("CARGO_MANIFEST_DIR")).join("../release");
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        for file in ["profile.json", "camera-control.json", "module-catalog.json", "desktop-ui.json"] {
            fs::copy(release.join("defaults").join(file), root.join(file)).unwrap();
        }
        // A fresh install already has them, so nothing is touched.
        let fresh = fs::read(root.join("profile.json")).unwrap();
        assert!(add_new_mods(root).unwrap().is_empty());
        assert_eq!(fs::read(root.join("profile.json")).unwrap(), fresh);

        // Someone who updates has an older list, with their own choices in it.
        let ids = NEW_MODS.iter().map(|(id, _)| *id).collect::<Vec<_>>();
        let has_switch = |id: &str| ![crate::priest_colors::ID, crate::edge_ui::ID].contains(&id);
        let mut old = Profile::load(root).unwrap();
        old.modules.retain(|module| !ids.contains(&module.id.as_str()));
        old.modules.iter_mut().for_each(|module| module.enabled = !["auto-pot", "ngsp_100"].contains(&module.id.as_str()));
        let mut names: BTreeMap<String, ModDetails> =
            serde_json::from_slice(&fs::read(root.join("module-catalog.json")).unwrap()).unwrap();
        names.retain(|id, _| !ids.contains(&id.as_str()));
        write_json(&root.join("module-catalog.json"), &names).unwrap();
        let start_over = || {
            write_json(&root.join("profile.json"), &old).unwrap();
            let _ = fs::remove_dir_all(root.join("modules"));
        };
        start_over();
        let mut ui = crate::frontend::Controller::open(root).unwrap();
        ui.add_new_mods().unwrap();
        let now = Profile::load(root).unwrap();
        assert_eq!(now.modules[..old.modules.len()], old.modules[..]);
        assert_eq!(now.modules.iter().map(|module| module.id.as_str()).collect::<Vec<_>>()[old.modules.len()..], ids);
        let view = ui.snapshot();
        for (id, settings) in NEW_MODS {
            // Same settings and name as a fresh install, which is also what decides whether it starts on.
            assert!(view.modules.iter().any(|module| module.id == *id && module.enabled != STARTS_OFF.contains(id)), "{id}");
            assert_eq!(fs::read_to_string(settings_path(root, id).unwrap()).unwrap(), *settings);
            let on = has_switch(id).then(|| {
                ![crate::party_deaths::ID, crate::emulator_swapper::ID, crate::tcc::ID, crate::scythe_counter::ID].contains(id)
            });
            assert_eq!(crate::frontend::saved_features::setting(&root.join("modules"), id), on, "{id}");
        }
        assert_eq!(view.details["true-everful-nostrum"].name, "True Everful Nostrum");
        assert_eq!(view.details["achievement-tracker"].author, "Memenymous");
        assert_eq!(view.details["party-deaths-notifier"].name, "Party Deaths Notifier");
        assert_eq!(view.details["emulator-swapper"].name, "Emulator Swapper");
        assert_eq!(view.details["tcc"].name, "TCC");
        assert_eq!(view.details["priest-colors"].name, "Priest Colors");
        assert_eq!(view.details["warrior-scythe-counter"].name, "Warrior Scythe Counter");
        assert_eq!(view.details["warrior-edge-ui"].name, "Warrior Edge UI");
        assert_eq!(view.details["preset-switch"].name, "Preset Switch");

        // Turned off in My Mods, they stay off. Removed, they stay removed.
        for id in &ids {
            ui.set_module_enabled(id, false).unwrap();
        }
        let off = Profile::load(root).unwrap();
        assert!(add_new_mods(root).unwrap().is_empty());
        assert_eq!(Profile::load(root).unwrap(), off);
        for id in &ids {
            // Preset Switch keeps its own `preset on` and `preset off`.
            let off = has_switch(id).then_some(*id == crate::preset_switch::ID);
            assert_eq!(crate::frontend::saved_features::setting(&root.join("modules"), id), off);
        }
        let mut left = off;
        remove(root, &mut left, ids[1]).unwrap();
        assert!(add_new_mods(root).unwrap().is_empty());
        assert_eq!(Profile::load(root).unwrap(), left);

        // Settings that are already there are kept, and a missing dependency only leaves the mod off.
        fs::remove_dir_all(root.join("desktop-history")).unwrap();
        start_over();
        let mut bare = old.clone();
        bare.modules.retain(|module| module.id != "tera-game-state");
        write_json(&root.join("profile.json"), &bare).unwrap();
        let kept = settings_path(root, ids[1]).unwrap();
        fs::create_dir_all(kept.parent().unwrap()).unwrap();
        fs::write(&kept, "{\"mine\":1}").unwrap();
        assert_eq!(add_new_mods(root).unwrap(), ids);
        assert_eq!(fs::read_to_string(&kept).unwrap(), "{\"mine\":1}");
        let now = Profile::load(root).unwrap();
        for module in now.modules.iter().filter(|module| ids.contains(&module.id.as_str())) {
            assert_eq!(module.enabled, !STARTS_OFF.contains(&module.id.as_str()) && !module.dependencies.iter().any(|need| need == "tera-game-state"));
        }
    }
    #[test]
    fn disabling_dependencies_and_removing_modules_are_reversible_and_preserve_settings() {
        let tmp = tempfile::tempdir().unwrap();
        crate::profile::init_demo(&tmp.path().join("profile")).unwrap();
        let root = tmp.path().join("profile");
        let mut profile = Profile::load(&root).unwrap();
        for (id, deps) in [("library", vec![]), ("ping", vec!["library".into()])] {
            profile.modules.push(Module {
                id: id.into(),
                enabled: true,
                implementation: "native-fixture".into(),
                source_hash: String::new(),
                settings_hash: String::new(),
                dependencies: deps,
                conflicts: vec![],
                reason: String::new(),
                command_prefix: id.into(),
                reloadable: false,
            });
        }
        fs::create_dir_all(root.join("modules/ping")).unwrap();
        fs::write(root.join("modules/ping/config.json"), r#"{"custom":123}"#).unwrap();
        write_json(&root.join("profile.json"), &profile).unwrap();
        toggle(&mut profile, "library").unwrap();
        assert!(profile.modules.iter().all(|module| !module.enabled));
        toggle(&mut profile, "ping").unwrap();
        assert!(profile.modules.iter().all(|module| module.enabled));
        let history = remove(&root, &mut profile, "ping").unwrap();
        assert!(!root.join("modules/ping").exists());
        let restored = undo_remove(&root, &history).unwrap();
        assert_eq!(restored.modules.len(), 2);
        assert_eq!(
            fs::read_to_string(root.join("modules/ping/config.json")).unwrap(),
            r#"{"custom":123}"#
        );
    }
}
