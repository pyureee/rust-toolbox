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
pub fn catalog(root: &Path, modules: &[Module]) -> Result<BTreeMap<String, ModDetails>> {
    let path = root.join("module-catalog.json");
    let mut values: BTreeMap<String, ModDetails> = if path.exists() {
        serde_json::from_slice(&fs::read(path)?)?
    } else {
        BTreeMap::new()
    };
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
            current.implementation == "native-fixture" && crate::ports::implemented(id),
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
                .context("Missing dependency")?;
            ensure!(
                module.implementation == "native-fixture" && crate::ports::implemented(&module.id),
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
