//! Native desktop metadata and reversible profile management. No legacy code runs.
use crate::profile::{Module, Profile};
use anyhow::{ensure, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::BTreeMap,
    fs,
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
/// What a removed mod left behind.
pub(crate) struct Removal {
    pub id: String,
    /// Its folder, as it was in `modules`.
    pub files: PathBuf,
}
/// The mods in `desktop-history` that left files, the last one first.
pub(crate) fn removals(root: &Path) -> Vec<Removal> {
    #[derive(Deserialize)]
    struct Id {
        id: String,
    }
    let mut found: Vec<_> = fs::read_dir(root.join("desktop-history"))
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| {
            let change = entry.path().join("change.json");
            let when = fs::metadata(&change).and_then(|info| info.modified()).ok()?;
            let files = entry.path().join("module");
            let id = serde_json::from_slice::<Id>(&fs::read(change).ok()?).ok()?.id;
            files.is_dir().then_some((when, Removal { id, files }))
        })
        .collect();
    found.sort_by_key(|(when, _)| std::cmp::Reverse(*when));
    found.into_iter().map(|(_, removal)| removal).collect()
}
pub fn catalog(root: &Path, modules: &[Module]) -> Result<BTreeMap<String, ModDetails>> {
    let path = root.join("module-catalog.json");
    let mut values: BTreeMap<String, ModDetails> = if path.exists() {
        serde_json::from_slice(&fs::read(path)?)?
    } else {
        BTreeMap::new()
    };
    // Updates keep the old file, which does not know the names of new mods.
    for (id, details) in crate::mod_store::details() {
        values.entry(id.clone()).or_insert_with(|| details.clone());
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
    // It was part of the app first. An older version still finds its settings there.
    if id == crate::camera_control::ID {
        return Ok(root.join("camera-control.json"));
    }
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
pub use toolbox_plugin::desktop::{write_bytes, write_json};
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
/// `ids` and every mod that is on and needs one of them.
fn with_users(profile: &Profile, mut ids: Vec<String>) -> Vec<String> {
    loop {
        let add = profile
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
            return ids;
        }
        ids.extend(add);
    }
}
/// Turns a mod on, with what it needs, or off, with what needs it. Turning one on turns off
/// the mods that it can't be on together with.
pub fn toggle(profile: &mut Profile, id: &str) -> Result<()> {
    let current = profile
        .modules
        .iter()
        .find(|module| module.id == id)
        .context("Module is not installed")?;
    ensure!(
        !crate::profile::is_core(id),
        "This is a core mod. It is always on"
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
        let clash = |other: &&Module| {
            other.enabled
                && !ids.contains(&other.id)
                && !crate::profile::is_core(&other.id)
                && next.modules.iter().any(|module| {
                    ids.contains(&module.id)
                        && (module.conflicts.contains(&other.id) || other.conflicts.contains(&module.id))
                })
        };
        let clashes = next.modules.iter().filter(clash).map(|module| module.id.clone()).collect();
        let off = with_users(&next, clashes);
        for module in next.modules.iter_mut().filter(|module| off.contains(&module.id)) {
            module.enabled = false;
        }
    } else {
        ids = with_users(&next, ids);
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
        !crate::profile::is_core(id),
        "This is a core mod. It can't be removed"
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
    let done = crate::mod_store::keep_shared(root, &next, id, &saved.join("module"))
        .and_then(|()| write_json(&root.join("profile.json"), &next));
    if let Err(error) = done {
        if moved {
            let _ = crate::mod_store::return_shared(root, id, &saved.join("module"));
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
    let moved = saved.join("module").exists();
    if moved {
        crate::mod_store::return_shared(root, &change.id, &saved.join("module"))?;
    }
    ensure!(!destination.exists(), "Module folder already exists");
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
    fn disabling_dependencies_and_removing_modules_are_reversible_and_preserve_settings() {
        let tmp = tempfile::tempdir().unwrap();
        crate::profile::init_demo(&tmp.path().join("profile")).unwrap();
        let root = tmp.path().join("profile");
        let mut profile = Profile::load(&root).unwrap();
        for (id, deps) in [("yarm", vec![]), ("ping", vec!["yarm".into()])] {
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
        toggle(&mut profile, "yarm").unwrap();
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
