use crate::{
    build_inventory,
    catalog::load_module_info,
    profile::{atomic_write, copy_tree, lock_profile},
};
use anyhow::{ensure, Context, Result};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    path::{Component, Path, PathBuf},
};

fn component(name: &str) -> Result<()> {
    let parts: Vec<_> = Path::new(name).components().collect();
    ensure!(
        parts.len() == 1 && matches!(parts[0], Component::Normal(_)) && !name.starts_with('.'),
        "Expected a module directory name"
    );
    Ok(())
}

#[derive(Debug, Serialize, Deserialize)]
struct Receipt {
    directory: String,
    had_previous: bool,
    state: String,
}

#[derive(Debug, Serialize)]
pub struct Change {
    pub module: String,
    pub history_id: String,
    pub files_changed: usize,
}

fn history_root(profile: &Path) -> PathBuf {
    profile.join(".toolbox-rust-state/history")
}

fn save_receipt(folder: &Path, receipt: &Receipt) -> Result<()> {
    atomic_write(
        &folder.join("receipt.json"),
        &serde_json::to_vec_pretty(receipt)?,
    )
}

fn managed_mods(profile: &Path) -> Result<PathBuf> {
    let root = fs::canonicalize(profile)?;
    let mods = root.join("mods");
    fs::create_dir_all(&mods)?;
    ensure!(
        mods.canonicalize()?.starts_with(&root),
        "The mods directory must belong to this profile"
    );
    Ok(mods)
}

pub(crate) fn recover_unlocked(profile: &Path) -> Result<()> {
    let root = history_root(profile);
    if !root.exists() {
        return Ok(());
    }
    let mods = managed_mods(profile)?;
    for entry in fs::read_dir(root)? {
        let folder = entry?.path();
        if !folder.is_dir() || !folder.join("receipt.json").exists() {
            continue;
        }
        let mut receipt: Receipt = serde_json::from_slice(&fs::read(folder.join("receipt.json"))?)?;
        component(&receipt.directory)?;
        if receipt.state != "prepared" && receipt.state != "rolling_back" {
            continue;
        }
        let target = mods.join(&receipt.directory);
        let previous = folder.join("previous");
        if !target.exists() && previous.exists() {
            fs::rename(previous, &target).context("Restoring interrupted module operation")?;
            receipt.state = "rolled_back".into();
        } else if receipt.state == "rolling_back" {
            ensure!(
                !receipt.had_previous || target.exists(),
                "Interrupted rollback needs its original module"
            );
            receipt.state = "rolled_back".into();
        } else {
            receipt.state = if target.exists() && (!receipt.had_previous || previous.exists()) {
                "active"
            } else {
                "aborted"
            }
            .into();
        }
        save_receipt(&folder, &receipt)?;
    }
    Ok(())
}

fn activate(profile: &Path, directory: &str, candidate: &Path, changed: usize) -> Result<Change> {
    component(directory)?;
    let mods = managed_mods(profile)?;
    let history = history_root(profile);
    fs::create_dir_all(&history)?;
    let folder = tempfile::Builder::new()
        .prefix("change-")
        .tempdir_in(history)?
        .keep();
    let target = mods.join(directory);
    ensure!(
        !target.try_exists()?,
        "A module already exists at the destination"
    );
    let mut receipt = Receipt {
        directory: directory.into(),
        had_previous: false,
        state: "prepared".into(),
    };
    save_receipt(&folder, &receipt)?;
    if let Err(error) = fs::rename(candidate, &target) {
        receipt.state = "aborted".into();
        save_receipt(&folder, &receipt)?;
        return Err(error).context("Activating staged module");
    }
    receipt.state = "active".into();
    save_receipt(&folder, &receipt)?;
    Ok(Change {
        module: directory.into(),
        history_id: folder.file_name().unwrap().to_string_lossy().into(),
        files_changed: changed,
    })
}

/// Install a local module folder or standalone JavaScript file selected by the user.
pub fn install_local(profile: &Path, selected: &Path) -> Result<Change> {
    let _lock = lock_profile(profile)?;
    recover_unlocked(profile)?;

    let directory = selected
        .file_name()
        .and_then(|name| name.to_str())
        .context("Select a module folder or .js file")?;
    component(directory)?;
    let source = fs::canonicalize(selected).context("Locating selected module")?;
    let metadata = fs::metadata(&source)?;
    ensure!(
        metadata.is_dir() || (metadata.is_file() && directory.ends_with(".js")),
        "Select a module folder or .js file"
    );

    let mods = managed_mods(profile)?;
    ensure!(
        !mods.join(directory).try_exists()?,
        "A module with this folder or filename already exists"
    );
    let history = history_root(profile);
    fs::create_dir_all(&history)?;
    ensure!(
        !history.canonicalize()?.starts_with(&source),
        "Select a module inside its own folder or a standalone .js file"
    );

    let staging = tempfile::Builder::new()
        .prefix(".install-")
        .tempdir_in(history)?;
    let candidate = staging.path().join(directory);
    let copied_files = if metadata.is_dir() {
        fs::create_dir(&candidate)?;
        copy_tree(&source, &candidate, false, false)?
    } else {
        fs::copy(&source, &candidate).context("Copying selected module")?;
        1
    };
    let info = load_module_info(staging.path(), directory)?;
    ensure!(
        info.name != "skill-emulator",
        "Skill Emulator is excluded from this migration"
    );
    ensure!(
        !build_inventory(profile)?
            .mods
            .iter()
            .any(|existing| existing.name == info.name),
        "A module with this ID is already installed"
    );
    ensure!(
        !mods.join(directory).try_exists()?,
        "A module was created at the destination"
    );
    activate(profile, directory, &candidate, copied_files)
}

pub fn uninstall(profile: &Path, module: &str) -> Result<Change> {
    let _lock = lock_profile(profile)?;
    recover_unlocked(profile)?;
    let info = build_inventory(profile)?
        .mods
        .into_iter()
        .find(|m| m.name == module.to_lowercase())
        .context("Module is not installed")?;
    let path = Path::new(&info.path);
    let directory = path
        .file_name()
        .context("Missing module directory")?
        .to_str()
        .context("Invalid module directory")?;
    component(directory)?;
    let mods = managed_mods(profile)?;
    ensure!(
        path.parent()
            .context("Missing module parent")?
            .canonicalize()?
            == mods.canonicalize()?,
        "Module belongs to another profile"
    );
    let history = history_root(profile);
    fs::create_dir_all(&history)?;
    let folder = tempfile::Builder::new()
        .prefix("removed-")
        .tempdir_in(history)?
        .keep();
    let receipt = Receipt {
        directory: directory.into(),
        had_previous: true,
        state: "removed".into(),
    };
    save_receipt(&folder, &receipt)?;
    fs::rename(path, folder.join("previous"))?;
    Ok(Change {
        module: info.name,
        history_id: folder.file_name().unwrap().to_string_lossy().into(),
        files_changed: 0,
    })
}

pub fn rollback(profile: &Path, history_id: &str) -> Result<()> {
    let _lock = lock_profile(profile)?;
    recover_unlocked(profile)?;
    component(history_id)?;
    let folder = history_root(profile).join(history_id);
    let mut receipt: Receipt = serde_json::from_slice(&fs::read(folder.join("receipt.json"))?)?;
    component(&receipt.directory)?;
    ensure!(
        matches!(receipt.state.as_str(), "active" | "removed"),
        "This change has already been rolled back"
    );
    let target = managed_mods(profile)?.join(&receipt.directory);
    ensure!(
        receipt.state != "removed" || !target.exists(),
        "A module was installed after this removal"
    );
    receipt.state = "rolling_back".into();
    save_receipt(&folder, &receipt)?;
    if target.exists() {
        fs::rename(&target, folder.join("replaced"))?;
    }
    if receipt.had_previous {
        if let Err(error) = fs::rename(folder.join("previous"), &target) {
            if folder.join("replaced").exists() {
                fs::rename(folder.join("replaced"), &target)?;
            }
            return Err(error).context("Restoring previous module");
        }
    }
    receipt.state = "rolled_back".into();
    save_receipt(&folder, &receipt)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_install_preserves_data_rejects_duplicates_and_supports_rollback() {
        let temporary = tempfile::tempdir().unwrap();
        let profile = temporary.path().join("profile");
        let source = temporary.path().join("source-mod");
        fs::create_dir_all(profile.join("mods")).unwrap();
        fs::create_dir_all(source.join("data")).unwrap();
        fs::write(source.join("module.json"), r#"{"name":"example"}"#).unwrap();
        fs::write(source.join("index.js"), "module.exports = function() {}").unwrap();
        fs::write(source.join("data/config.json"), r#"{"custom":true}"#).unwrap();

        let installed = install_local(&profile, &source).unwrap();
        assert_eq!(installed.files_changed, 3);
        assert_eq!(build_inventory(&profile).unwrap().mods[0].name, "example");
        assert_eq!(
            fs::read(profile.join("mods/source-mod/data/config.json")).unwrap(),
            br#"{"custom":true}"#
        );
        assert!(install_local(&profile, &source).is_err());
        assert_eq!(
            fs::read(source.join("data/config.json")).unwrap(),
            br#"{"custom":true}"#
        );

        let duplicate = temporary.path().join("duplicate");
        fs::create_dir(&duplicate).unwrap();
        fs::write(duplicate.join("module.json"), r#"{"name":"EXAMPLE"}"#).unwrap();
        assert!(install_local(&profile, &duplicate).is_err());
        assert!(!profile.join("mods/duplicate").exists());

        let excluded = temporary.path().join("excluded");
        fs::create_dir(&excluded).unwrap();
        fs::write(excluded.join("module.json"), r#"{"name":"skill-emulator"}"#).unwrap();
        assert!(install_local(&profile, &excluded).is_err());
        assert!(!profile.join("mods/excluded").exists());

        let removal = uninstall(&profile, "example").unwrap();
        assert!(!profile.join("mods/source-mod").exists());
        rollback(&profile, &removal.history_id).unwrap();
        assert!(profile.join("mods/source-mod/data/config.json").is_file());
        rollback(&profile, &installed.history_id).unwrap();
        assert!(!profile.join("mods/source-mod").exists());

        let standalone = temporary.path().join("sample.js");
        fs::write(&standalone, "module.exports = function() {}").unwrap();
        install_local(&profile, &standalone).unwrap();
        assert_eq!(build_inventory(&profile).unwrap().legacy_entries, 1);
        assert!(install_local(&profile, &profile).is_err());
    }

    #[test]
    fn interrupted_old_update_receipt_can_still_be_recovered() {
        let temporary = tempfile::tempdir().unwrap();
        let profile = temporary.path();
        fs::create_dir_all(profile.join("mods")).unwrap();
        let interrupted = history_root(profile).join("interrupted");
        fs::create_dir_all(interrupted.join("previous")).unwrap();
        fs::write(interrupted.join("previous/index.js"), "original").unwrap();
        save_receipt(
            &interrupted,
            &Receipt {
                directory: "test-mod".into(),
                had_previous: true,
                state: "prepared".into(),
            },
        )
        .unwrap();
        recover_unlocked(profile).unwrap();
        assert_eq!(
            fs::read(profile.join("mods/test-mod/index.js")).unwrap(),
            b"original"
        );
    }
}
