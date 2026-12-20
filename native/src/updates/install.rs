//! Installing a staged update. The launcher does this before it starts the
//! app, so no program file is in use. It moves each file the update replaces
//! into `update/backup` and writes `update/journal.json` first; the new app
//! deletes the journal once its window opens. A journal that is still there
//! means the new version never started, and [`rollback`] puts the old files
//! back. Files the update doesn't list (settings, mod configs, logs) are never
//! touched.
use super::manifest::{file_hash, under, Manifest, PACKAGE_MANIFEST, PACKAGE_SIGNATURE};
use anyhow::{ensure, Context, Result};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

/// The launcher and the app, relative to the install folder.
pub const LAUNCHER_FILE: &str = "Rust Toolbox.exe";
pub const APP_FILE: &str = "bin/electron.exe";
pub(super) const STAGED_FILES: &str = "files";

pub(super) fn update_dir(install: &Path) -> PathBuf {
    install.join("update")
}
pub(super) fn staged_dir(install: &Path) -> PathBuf {
    update_dir(install).join("staged")
}
fn backup_dir(install: &Path) -> PathBuf {
    update_dir(install).join("backup")
}
fn journal_path(install: &Path) -> PathBuf {
    update_dir(install).join("journal.json")
}
fn result_path(install: &Path) -> PathBuf {
    update_dir(install).join("result.json")
}
fn skipped_path(install: &Path) -> PathBuf {
    update_dir(install).join("skipped-version.txt")
}

#[derive(Serialize, Deserialize)]
struct Journal {
    version: String,
    previous: String,
    files: Vec<JournalEntry>,
}

#[derive(Serialize, Deserialize)]
struct JournalEntry {
    path: String,
    existed: bool,
}

/// What the launcher did with an update, for the app to report once.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct InstallResult {
    pub version: String,
    pub previous: String,
    pub installed: bool,
    pub message: String,
}

/// The install folder of the running app, if `exe` is `<folder>\bin\electron.exe`
/// next to `<folder>\Rust Toolbox.exe`. Development builds aren't, and never
/// update themselves.
pub fn install_dir_of(exe: &Path) -> Option<PathBuf> {
    let bin = exe.parent()?;
    if !bin.file_name()?.eq_ignore_ascii_case("bin") {
        return None;
    }
    let install = bin.parent()?;
    install.join(LAUNCHER_FILE).is_file().then(|| install.to_path_buf())
}

/// The version waiting in `update/staged`, if any (as its file list says).
pub fn staged_version(install: &Path) -> Option<String> {
    #[derive(Deserialize)]
    struct Version {
        version: String,
    }
    let bytes = fs::read(staged_dir(install).join(PACKAGE_MANIFEST)).ok()?;
    Some(serde_json::from_slice::<Version>(&bytes).ok()?.version)
}

/// Whether an installed update is waiting for the new version to start.
pub fn has_pending_install(install: &Path) -> bool {
    journal_path(install).is_file()
}

/// Called by the app once its window opens: the new version works, so the
/// replaced files are no longer needed.
pub fn confirm_started(install: &Path) {
    if fs::remove_file(journal_path(install)).is_ok() {
        let _ = discard(install, &backup_dir(install));
    }
}

/// Holds `update/launcher.lock` so a second launcher started at the same time
/// leaves updates alone. `None` if there is no update folder or another
/// launcher has it.
pub fn lock_launcher(install: &Path) -> Option<fs::File> {
    let update = update_dir(install);
    if !update.is_dir() {
        return None;
    }
    let mut options = fs::OpenOptions::new();
    options.write(true).create(true).truncate(false);
    #[cfg(windows)]
    std::os::windows::fs::OpenOptionsExt::share_mode(&mut options, 0);
    options.open(update.join("launcher.lock")).ok()
}

/// Installs the staged update if it is newer than `current`. On failure the
/// old files stay (or are put back) and the staged copy is removed. Either
/// way the outcome is saved for the app to report.
pub fn apply_staged(install: &Path, current: &str) -> Option<InstallResult> {
    apply_with(install, current, super::UPDATE_PUBLIC_KEY)
}

pub(super) fn apply_with(install: &Path, current: &str, public_key: &str) -> Option<InstallResult> {
    let staged = staged_dir(install);
    let Ok(listed) = fs::read(staged.join(PACKAGE_MANIFEST)) else {
        return None;
    };
    // An earlier update is still waiting for its window: settle that first.
    if has_pending_install(install) {
        return None;
    }
    // Files still in use (the app opened again from Rust Toolbox.exe while it
    // runs, or the game holding a DLL) wait for a later start. An unreadable
    // list is reported by install_files below.
    if let Ok(manifest) = serde_json::from_slice::<Manifest>(&listed) {
        if any_in_use(install, manifest.files.iter().map(|entry| entry.path.as_str())) {
            return None;
        }
    }
    let version = staged_version(install).unwrap_or_default();
    let outcome = install_files(install, current, public_key);
    let _ = discard(install, &staged);
    let result = match outcome {
        Ok(version) => InstallResult {
            version,
            previous: current.into(),
            installed: true,
            message: String::new(),
        },
        Err(error) => InstallResult {
            version,
            previous: current.into(),
            installed: false,
            message: format!("{error:#}"),
        },
    };
    let _ = write_result(install, &result);
    Some(result)
}

fn install_files(install: &Path, current: &str, public_key: &str) -> Result<String> {
    let staged = staged_dir(install);
    ensure!(!has_pending_install(install), "An earlier update is still unconfirmed");
    let bytes = fs::read(staged.join(PACKAGE_MANIFEST))?;
    let signature = fs::read_to_string(staged.join(PACKAGE_SIGNATURE))?;
    let manifest = Manifest::verify(&bytes, &signature, public_key)?;
    ensure!(
        super::is_newer(&manifest.version, current) == Some(true),
        "Version {} isn't newer than {current}",
        manifest.version
    );
    let files = staged.join(STAGED_FILES);
    for entry in &manifest.files {
        let (size, sha256) = file_hash(&under(&files, &entry.path))
            .with_context(|| format!("The downloaded {} is missing", entry.path))?;
        ensure!(
            size == entry.size && sha256 == entry.sha256,
            "The downloaded {} is damaged",
            entry.path
        );
    }
    discard(install, &backup_dir(install))?;
    fs::create_dir_all(backup_dir(install))?;
    let journal = Journal {
        version: manifest.version.clone(),
        previous: current.into(),
        files: manifest
            .files
            .iter()
            .map(|entry| JournalEntry {
                path: entry.path.clone(),
                existed: under(install, &entry.path).exists(),
            })
            .collect(),
    };
    write_atomic(&journal_path(install), &serde_json::to_vec_pretty(&journal)?)?;
    for entry in &journal.files {
        let target = under(install, &entry.path);
        let moved = (|| -> Result<()> {
            if entry.existed {
                let saved = under(&backup_dir(install), &entry.path);
                fs::create_dir_all(saved.parent().context("No folder")?)?;
                // Renaming works even for a running program, such as this launcher.
                fs::rename(&target, &saved)?;
            }
            fs::create_dir_all(target.parent().context("No folder")?)?;
            fs::rename(under(&files, &entry.path), &target)?;
            Ok(())
        })();
        if let Err(error) = moved {
            restore(install, &journal);
            let _ = fs::remove_file(journal_path(install));
            return Err(error).with_context(|| format!("Couldn't replace {}", entry.path));
        }
    }
    Ok(manifest.version)
}

/// Puts back the files an unconfirmed update replaced. Returns what was undone.
pub fn rollback(install: &Path) -> Result<Option<InstallResult>> {
    let Ok(bytes) = fs::read(journal_path(install)) else {
        return Ok(None);
    };
    let journal: Journal = serde_json::from_slice(&bytes).context("The update journal is unreadable")?;
    // The new version is running after all (it just took long to open).
    if any_in_use(install, journal.files.iter().map(|entry| entry.path.as_str())) {
        return Ok(None);
    }
    let failures = restore(install, &journal);
    ensure!(
        failures.is_empty(),
        "Couldn't put back {} after a failed update. Reinstall Rust Toolbox if it doesn't start",
        failures.join(", ")
    );
    fs::remove_file(journal_path(install))?;
    let _ = discard(install, &backup_dir(install));
    let result = InstallResult {
        message: format!(
            "Version {} didn't start, so Rust Toolbox went back to {}",
            journal.version, journal.previous
        ),
        version: journal.version,
        previous: journal.previous,
        installed: false,
    };
    let _ = write_result(install, &result);
    // Don't download the same version again automatically.
    let _ = fs::write(skipped_path(install), &result.version);
    Ok(Some(result))
}

/// Whether a running program holds one of these files open. Windows lets a
/// running .exe or loaded .dll be renamed, which would swap it out under that
/// program, so updates wait instead. The launcher itself is exempt: it is the
/// one running program that is meant to be replaced while it runs.
fn any_in_use<'a>(install: &Path, paths: impl IntoIterator<Item = &'a str>) -> bool {
    paths
        .into_iter()
        .filter(|path| *path != LAUNCHER_FILE && super::manifest::check_path(path).is_ok())
        .any(|path| in_use(&under(install, path)))
}

pub(super) fn in_use(path: &Path) -> bool {
    // Opening for writing (without changing anything) is refused with a
    // sharing violation (32) or lock violation (33) while it runs.
    match fs::OpenOptions::new().write(true).open(path) {
        Ok(_) => false,
        Err(error) => matches!(error.raw_os_error(), Some(32 | 33)),
    }
}

/// Restores every journal entry, newest first, whatever state it is in:
/// a saved original goes back; a file the update added goes away.
fn restore(install: &Path, journal: &Journal) -> Vec<String> {
    let mut failures = Vec::new();
    for entry in journal.files.iter().rev() {
        let target = under(install, &entry.path);
        let saved = under(&backup_dir(install), &entry.path);
        let restored = (|| -> Result<()> {
            if saved.exists() {
                if target.exists() {
                    discard(install, &target)?;
                }
                fs::rename(&saved, &target)?;
            } else if !entry.existed && target.exists() {
                discard(install, &target)?;
            }
            Ok(())
        })();
        if restored.is_err() {
            failures.push(entry.path.clone());
        }
    }
    failures
}

/// Removes a file or folder. If something in it is in use (such as an old
/// launcher that is still running), moves it to `update/trash` instead;
/// [`tidy`] empties that later.
pub(super) fn discard(install: &Path, path: &Path) -> Result<()> {
    if !path.exists() {
        return Ok(());
    }
    let removed = if path.is_dir() { fs::remove_dir_all(path) } else { fs::remove_file(path) };
    if removed.is_ok() || !path.exists() {
        return Ok(());
    }
    let trash = update_dir(install).join("trash");
    fs::create_dir_all(&trash)?;
    let stamp = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    let name = path.file_name().map_or_else(Default::default, |n| n.to_string_lossy().into_owned());
    fs::rename(path, trash.join(format!("{stamp}-{name}")))
        .with_context(|| format!("Couldn't remove {}", path.display()))
}

/// Clears leftovers of finished updates: unused backups, trash and
/// abandoned downloads. Never touches a pending install.
pub fn tidy(install: &Path) {
    let update = update_dir(install);
    if !has_pending_install(install) {
        let _ = fs::remove_dir_all(backup_dir(install));
    }
    let _ = fs::remove_dir_all(update.join("trash"));
    if let Ok(entries) = fs::read_dir(&update) {
        for entry in entries.flatten() {
            if entry.file_name().to_string_lossy().starts_with("incoming-") {
                let _ = fs::remove_dir_all(entry.path());
            }
        }
    }
}

pub(super) fn write_result(install: &Path, result: &InstallResult) -> Result<()> {
    fs::create_dir_all(update_dir(install))?;
    write_atomic(&result_path(install), &serde_json::to_vec_pretty(result)?)
}

/// The launcher's last install result, once: reading it removes it.
pub fn take_result(install: &Path) -> Option<InstallResult> {
    let bytes = fs::read(result_path(install)).ok()?;
    let _ = fs::remove_file(result_path(install));
    serde_json::from_slice(&bytes).ok()
}

/// A version that was rolled back; automatic checks don't download it again.
pub fn skipped_version(install: &Path) -> Option<String> {
    Some(fs::read_to_string(skipped_path(install)).ok()?.trim().to_owned())
}

pub(super) fn clear_skipped(install: &Path) {
    let _ = fs::remove_file(skipped_path(install));
}

fn write_atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    let partial = path.with_extension("partial");
    fs::write(&partial, bytes)?;
    fs::rename(&partial, path)?;
    Ok(())
}
