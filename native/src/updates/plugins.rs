//! Getting and updating downloaded mods, separately from the app. All of them are attached to
//! one GitHub release, tagged [`TAG`], with [`LIST`]: the newest version of each mod and the
//! SHA-256 of its file, signed with the same key as app updates. App releases don't touch it,
//! and publishing a mod doesn't make a new app version.
//!
//! An installed mod is `plugins/<id>-<version>-<kit>.dll` with the signed list it came with next
//! to it, which is checked again every time the mod is loaded. The kit says which apps can run
//! the file (`crates/toolbox-plugin/build.rs`): the same version of a mod can be there for
//! several, and an app with a new kit gets files of its own.
use super::{
    manifest::{file_hash, sign, verify_signature, Blob},
    stage, UPDATE_PUBLIC_KEY,
};
use crate::plugins::IDS;
use anyhow::{anyhow, ensure, Context, Result};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicUsize, Ordering},
        mpsc,
    },
};
use toolbox_plugin::KIT;

/// The GitHub release that mods are attached to. It is a pre-release, so that app updates,
/// which look at the latest release, never see it.
pub const TAG: &str = "mods";
pub const LIST: &str = "mods.json";
const FOLDER: &str = "plugins";
const REMOVED: &str = "removed-";
const KIND: &str = "rust-toolbox-mods";
const MAX_LIST: usize = 1 << 20;
const MAX_FILE: u64 = 64 << 20;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    pub id: String,
    pub version: String,
    /// Which apps can run it: [`KIT`].
    pub kit: String,
    pub size: u64,
    pub sha256: String,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
struct List {
    kind: String,
    /// Seconds since 1970. An older list never replaces a newer one.
    made: u64,
    mods: Vec<Entry>,
}
/// The list and its signature in one file, so that they can't be from two versions.
#[derive(Serialize, Deserialize)]
struct Signed {
    list: String,
    signature: String,
}

impl Entry {
    fn name(&self) -> String {
        format!("{}-{}-{}", self.id, self.version, self.kit)
    }
    fn file(&self) -> String {
        format!("{}.dll", self.name())
    }
    fn blob(&self) -> Blob {
        Blob { path: String::new(), size: self.size, sha256: self.sha256.clone() }
    }
    fn validate(&self) -> Result<()> {
        let plain = |text: &str| {
            !text.is_empty() && !text.starts_with('.') && text.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
        };
        ensure!(
            plain(&self.id) && split(&self.name(), &self.id) == Some((&self.version, &self.kit)),
            "The mod list has an invalid entry"
        );
        ensure!(self.size <= MAX_FILE && self.sha256.len() == 64, "The mod list has an invalid file for {}", self.id);
        Ok(())
    }
}
/// The version and the kit in the name of a mod's file, without its ending. Nothing if it belongs
/// to another mod or isn't one.
fn split<'a>(name: &'a str, id: &str) -> Option<(&'a str, &'a str)> {
    let (version, kit) = name.strip_prefix(id)?.strip_prefix('-')?.rsplit_once('-')?;
    let real = super::parse_version(version).is_some() && !kit.is_empty() && kit.bytes().all(|b| b.is_ascii_alphanumeric());
    real.then_some((version, kit))
}
fn newer(a: &str, b: &str) -> bool {
    super::is_newer(a, b) == Some(true)
}
fn read(bytes: &[u8], key: &str) -> Result<List> {
    let signed: Signed = serde_json::from_slice(bytes).context("The mod list is unreadable")?;
    verify_signature(signed.list.as_bytes(), &signed.signature, key)?;
    let list: List = serde_json::from_str(&signed.list).context("The mod list is unreadable")?;
    ensure!(list.kind == KIND, "The mod list is something else");
    list.mods.iter().try_for_each(Entry::validate)?;
    Ok(list)
}
fn read_file(path: &Path, key: &str) -> Option<List> {
    read(&fs::read(path).ok()?, key).ok()
}
impl List {
    /// The newest version of a mod that this app can run.
    fn newest(&self, id: &str) -> Option<&Entry> {
        self.mods
            .iter()
            .filter(|entry| entry.id == id && entry.kit == KIT)
            .reduce(|best, entry| if newer(&entry.version, &best.version) { entry } else { best })
    }
}

/// A mod's file that is here, from a list with a valid signature.
#[derive(Clone, Debug)]
pub struct Installed {
    pub version: String,
    pub path: PathBuf,
    file: Blob,
}
impl Installed {
    /// Checks every byte, and keeps the file from being changed until the result is dropped.
    pub fn open_checked(&self) -> Result<fs::File> {
        let mut options = fs::OpenOptions::new();
        options.read(true);
        #[cfg(windows)]
        std::os::windows::fs::OpenOptionsExt::share_mode(&mut options, 1); // Others may only read.
        let mut file = options.open(&self.path)?;
        let (size, sha256) = super::manifest::copy_hashed(&mut file, &mut std::io::sink())?;
        ensure!(
            size == self.file.size && sha256 == self.file.sha256,
            "Its file is damaged. Remove the mod and get it again"
        );
        Ok(file)
    }
}
/// Single-pass view of `plugins/`: reads the folder once and verifies each unique
/// signed manifest at most once instead of repeating Ed25519 checks per mod.
pub(crate) struct Snapshot {
    installed: HashMap<String, Installed>,
    latest: Option<List>,
    entries: Vec<(String, PathBuf)>,
}
impl Snapshot {
    pub(crate) fn scan(root: &Path) -> Self {
        Self::scan_with(root, UPDATE_PUBLIC_KEY)
    }
    fn scan_with(root: &Path, key: &str) -> Self {
        let folder = root.join(FOLDER);
        let mut entries = Vec::new();
        let mut dll_sizes: HashMap<String, u64> = HashMap::new();
        let mut json_files: Vec<(String, PathBuf)> = Vec::new();
        for entry in fs::read_dir(&folder).into_iter().flatten().flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            let path = entry.path();
            if name.ends_with(".dll") {
                if let Some(info) = entry.metadata().ok().filter(|info| info.is_file()) {
                    dll_sizes.insert(name.clone(), info.len());
                }
            } else if name.ends_with(".json") && name != LIST {
                json_files.push((name.clone(), path.clone()));
            }
            entries.push((name, path));
        }
        // Installed `.json` files are copies of `mods.json`, so most share identical bytes.
        fn read_cached<'a>(
            verified: &'a mut HashMap<Vec<u8>, Option<List>>,
            path: &Path,
            key: &str,
        ) -> Option<&'a List> {
            let bytes = fs::read(path).ok()?;
            verified
                .entry(bytes)
                .or_insert_with_key(|bytes| read(bytes, key).ok())
                .as_ref()
        }
        let mut verified: HashMap<Vec<u8>, Option<List>> = HashMap::new();
        let mut installed: HashMap<String, Installed> = HashMap::new();
        for (name, path) in &json_files {
            let Some(stem) = name.strip_suffix(".json") else { continue };
            let Some((id, version)) = IDS
                .iter()
                .find_map(|&id| split(stem, id).filter(|&(_, kit)| kit == KIT).map(|(ver, _)| (id, ver)))
            else {
                continue;
            };
            if installed.get(id).is_some_and(|best| !newer(version, &best.version)) {
                continue;
            }
            let Some(list) = read_cached(&mut verified, path, key) else { continue };
            let Some(entry) = list
                .mods
                .iter()
                .find(|entry| entry.id == id && entry.version == version && entry.kit == KIT)
            else {
                continue;
            };
            let dll_name = entry.file();
            if dll_sizes.get(&dll_name) == Some(&entry.size) {
                installed.insert(
                    id.to_owned(),
                    Installed {
                        version: version.to_owned(),
                        path: folder.join(dll_name),
                        file: entry.blob(),
                    },
                );
            }
        }
        let latest = read_cached(&mut verified, &folder.join(LIST), key).cloned();
        Self { installed, latest, entries }
    }
    pub(crate) fn is_installed(&self, id: &str) -> bool {
        self.installed.contains_key(id)
    }
    pub(crate) fn waiting(&self, id: &str) -> Option<&Entry> {
        let newest = self.latest.as_ref()?.newest(id)?;
        let has = self.installed.get(id);
        has.is_none_or(|has| newer(&newest.version, &has.version)).then_some(newest)
    }
}
/// The newest installed version that this app can run.
pub fn installed(root: &Path, id: &str) -> Option<Installed> {
    installed_with(root, id, UPDATE_PUBLIC_KEY)
}
fn installed_with(root: &Path, id: &str, key: &str) -> Option<Installed> {
    let folder = root.join(FOLDER);
    let mut best: Option<Installed> = None;
    for entry in fs::read_dir(&folder).ok()?.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let Some((version, KIT)) = name.strip_suffix(".json").and_then(|name| split(name, id)) else { continue };
        if best.as_ref().is_some_and(|best| !newer(version, &best.version)) {
            continue;
        }
        let Some(list) = read_file(&entry.path(), key) else { continue };
        let Some(entry) = list.mods.iter().find(|entry| entry.id == id && entry.version == version && entry.kit == KIT) else {
            continue;
        };
        let path = folder.join(entry.file());
        if fs::metadata(&path).is_ok_and(|info| info.is_file() && info.len() == entry.size) {
            best = Some(Installed { version: version.to_owned(), path, file: entry.blob() });
        }
    }
    best
}
/// The newest version on the last list that was fetched, if it isn't installed.
pub fn waiting(root: &Path, id: &str) -> Option<Entry> {
    waiting_with(root, id, UPDATE_PUBLIC_KEY)
}
fn waiting_with(root: &Path, id: &str, key: &str) -> Option<Entry> {
    let newest = read_file(&root.join(FOLDER).join(LIST), key)?.newest(id)?.clone();
    let has = installed_with(root, id, key);
    has.is_none_or(|has| newer(&newest.version, &has.version)).then_some(newest)
}

fn address(name: &str) -> String {
    format!("{}/releases/download/{TAG}/{name}", super::RELEASES_REPOSITORY.trim_end_matches('/'))
}
/// Fetches the newest list. Says nothing about the app's own version. Blocks, so call it off
/// the UI thread.
pub fn check(root: &Path, current: &str) -> Result<()> {
    check_with(root, current, &address(LIST), UPDATE_PUBLIC_KEY).map(|_| ())
}
fn check_with(root: &Path, current: &str, url: &str, key: &str) -> Result<List> {
    let folder = root.join(FOLDER);
    // Placed there by hand, to try mods that aren't on GitHub.
    let local = fs::read(root.join(super::packs::LOCAL_FOLDER).join(LIST)).ok();
    let known = fs::read(folder.join(LIST)).ok();
    let online = fetch(url, current);
    let best = [online.as_ref().ok(), local.as_ref(), known.as_ref()]
        .into_iter()
        .flatten()
        .filter_map(|bytes| Some((read(bytes, key).ok()?, bytes)))
        .reduce(|best, next| if next.0.made > best.0.made { next } else { best });
    // Without a connection only a list placed by hand counts as an answer.
    if let Err(error) = &online {
        if !local.as_ref().is_some_and(|bytes| read(bytes, key).is_ok()) {
            return Err(anyhow!("{error:#}"));
        }
    } else if let (Ok(bytes), None) = (&online, &best) {
        read(bytes, key)?;
    }
    let (list, bytes) = best.context("The mod list is unreadable")?;
    if known.as_ref() != Some(bytes) {
        write(&folder.join(LIST), bytes)?;
    }
    Ok(list)
}
fn fetch(url: &str, current: &str) -> Result<Vec<u8>> {
    stage::download_small(url, current, MAX_LIST).map_err(|error| {
        let status = error.downcast_ref::<reqwest::Error>().and_then(reqwest::Error::status);
        if status == Some(reqwest::StatusCode::NOT_FOUND) { anyhow!("Mod downloads aren't on GitHub yet") } else { error }
    })
}
/// Whole or not at all.
fn write(path: &Path, bytes: &[u8]) -> Result<()> {
    let folder = path.parent().context("No folder")?;
    fs::create_dir_all(folder)?;
    let mut file = tempfile::Builder::new().prefix("incoming-").tempfile_in(folder)?;
    std::io::Write::write_all(&mut file, bytes)?;
    file.persist(path).with_context(|| format!("Couldn't write {}", path.display()))?;
    Ok(())
}

/// Gets the newest versions of mods, a few at the same time. The ones that are running aren't
/// touched: the next Start uses the new ones. If some can't be had, the others are there anyway,
/// and this returns the first error. Blocks, so call it off the UI thread.
pub fn download(root: &Path, current: &str, ids: &[&str], progress: &mut dyn FnMut(u64, u64)) -> Result<()> {
    download_with(root, current, ids, &address(""), UPDATE_PUBLIC_KEY, progress)
}
fn download_with(root: &Path, current: &str, ids: &[&str], base: &str, key: &str, progress: &mut dyn FnMut(u64, u64)) -> Result<()> {
    const AT_ONCE: usize = 6;
    let list = check_with(root, current, &format!("{base}{LIST}"), key)?;
    let (mut entries, mut failed) = (Vec::new(), None);
    for id in ids {
        match list.newest(id) {
            Some(entry) => entries.push(entry),
            None => failed = Some(anyhow!("{id} isn't available for this version of Rust Toolbox. Update the app")),
        }
    }
    let total = entries.iter().map(|entry| entry.size).sum();
    let (next, (say, heard)) = (AtomicUsize::new(0), mpsc::channel());
    std::thread::scope(|scope| {
        for _ in 0..AT_ONCE.min(entries.len()) {
            let (say, next, entries) = (say.clone(), &next, &entries);
            scope.spawn(move || {
                while let Some((at, entry)) = { let at = next.fetch_add(1, Ordering::Relaxed); entries.get(at).map(|entry| (at, entry)) } {
                    let result = get(root, current, entry, base, &mut |done, _| { let _ = say.send((at, done, None)); });
                    let _ = say.send((at, entry.size, result.err()));
                }
            });
        }
        drop(say);
        let mut here = vec![0; entries.len()];
        for (at, done, error) in heard {
            here[at] = done;
            progress(here.iter().sum(), total);
            failed = failed.take().or(error);
        }
    });
    failed.map_or(Ok(()), Err)
}
fn get(root: &Path, current: &str, entry: &Entry, base: &str, progress: &mut dyn FnMut(u64, u64)) -> Result<()> {
    let folder = root.join(FOLDER);
    let target = folder.join(entry.file());
    let good = |path: &Path| file_hash(path).is_ok_and(|(size, sha256)| size == entry.size && sha256 == entry.sha256);
    if !good(&target) {
        let incoming = tempfile::Builder::new().prefix("incoming-").tempdir_in(&folder)?;
        let mut path = root.join(super::packs::LOCAL_FOLDER).join(entry.file());
        if good(&path) {
            let copy = incoming.path().join("mod.dll");
            fs::copy(&path, &copy)?;
            path = copy;
        } else {
            path = incoming.path().join("mod.dll");
            stage::download_archive(&format!("{base}{}", entry.file()), current, &path, &entry.blob(), progress)?;
        }
        ensure!(good(&path), "The download is damaged. Try again");
        fs::rename(&path, &target).with_context(|| format!("Couldn't replace {}. Restart Rust Toolbox and try again", entry.file()))?;
    }
    // Last: only now does it count as installed.
    fs::copy(folder.join(LIST), folder.join(format!("{}.json", entry.name())))?;
    Ok(())
}
/// Installs mods from signed local files in [`super::packs::LOCAL_FOLDER`] (`mods.json` and
/// `<id>-<version>-<kit>.dll`), without network access. Used to bundle starter plugins into
/// fresh installs.
pub fn install_local(root: &Path, ids: &[&str]) -> Result<()> {
    install_local_with(root, ids, UPDATE_PUBLIC_KEY, true)
}
fn install_local_with(root: &Path, ids: &[&str], key: &str, verify_load: bool) -> Result<()> {
    if ids.is_empty() {
        return Ok(());
    }
    let local = root.join(super::packs::LOCAL_FOLDER);
    let list_bytes = fs::read(local.join(LIST))
        .with_context(|| format!("Missing {} in {}", LIST, local.display()))?;
    let list = read(&list_bytes, key)?;
    let folder = root.join(FOLDER);
    write(&folder.join(LIST), &list_bytes)?;
    for id in ids {
        let entry = list
            .newest(id)
            .with_context(|| format!("{id} isn't in {LIST} for this version of Rust Toolbox (kit {KIT})"))?;
        let source = local.join(entry.file());
        let (size, sha256) = file_hash(&source)
            .with_context(|| format!("Missing {} in {}", entry.file(), local.display()))?;
        ensure!(
            size == entry.size && sha256 == entry.sha256,
            "{} does not match the signed {LIST}",
            entry.file()
        );
        let target = folder.join(entry.file());
        let good = |path: &Path| file_hash(path).is_ok_and(|(s, h)| s == entry.size && h == entry.sha256);
        if !good(&target) {
            let incoming = tempfile::Builder::new().prefix("incoming-").tempdir_in(&folder)?;
            let staged = incoming.path().join("mod.dll");
            fs::copy(&source, &staged)?;
            let _ = fs::remove_file(&target);
            fs::rename(&staged, &target)
                .with_context(|| format!("Couldn't place {}", entry.file()))?;
        }
        write(&folder.join(format!("{}.json", entry.name())), &list_bytes)?;
        let installed = installed_with(root, id, key)
            .with_context(|| format!("{id} failed installation check"))?;
        let _held = installed.open_checked()?;
        if verify_load {
            let plugin = crate::plugins::load(&installed.path, id)?;
            ensure!(
                unsafe { plugin.version.get() } == installed.version,
                "{id} isn't version {}",
                installed.version
            );
        }
    }
    Ok(())
}
/// Deletes every version of a mod right away, so that it has to be downloaded again.
pub fn delete(root: &Path, id: &str) {
    let folder = root.join(FOLDER);
    for entry in fs::read_dir(&folder).into_iter().flatten().flatten() {
        let (name, path) = (entry.file_name().to_string_lossy().into_owned(), entry.path());
        let stem = name.strip_suffix(".dll").or_else(|| name.strip_suffix(".json"));
        if stem.is_none_or(|stem| split(stem, id).is_none()) || fs::remove_file(&path).is_ok() {
            continue;
        }
        // Windows doesn't delete a file that was loaded, but it can be renamed. The next start deletes it.
        for number in 0..1000 {
            let aside = folder.join(format!("{REMOVED}{number}-{name}"));
            if !aside.exists() {
                let _ = fs::rename(&path, aside);
                break;
            }
        }
    }
}
/// Deletes mods that aren't in `keep`, and versions that a newer one replaced. Only right after
/// starting, before anything is loaded.
pub fn tidy(root: &Path, keep: &dyn Fn(&str) -> bool) {
    tidy_with(root, keep, UPDATE_PUBLIC_KEY);
}
fn tidy_with(root: &Path, keep: &dyn Fn(&str) -> bool, key: &str) {
    let snapshot = Snapshot::scan_with(root, key);
    for (name, path) in &snapshot.entries {
        if name.starts_with("incoming-") || name.starts_with(REMOVED) {
            let _ = if path.is_dir() { fs::remove_dir_all(path) } else { fs::remove_file(path) };
            continue;
        }
        let Some(stem) = name.strip_suffix(".dll").or_else(|| name.strip_suffix(".json")) else { continue };
        let old = IDS.iter().any(|id| {
            split(stem, id).is_some_and(|this| {
                // Without a version that runs, the old file stays until there is one.
                !keep(id)
                    || snapshot
                        .installed
                        .get(*id)
                        .is_some_and(|installed| (installed.version.as_str(), KIT) != this)
            })
        });
        if old {
            let _ = fs::remove_file(path);
        }
    }
}

/// Makes the signed list for a release out of built DLLs (`<folder>/<id>.dll`) and the list that
/// is published now. Versions that are published already stay as they are; the files of the
/// others are written to `out`. Returns their names.
pub fn make(
    folder: &Path,
    published: Option<&Path>,
    private_key: &str,
    out: &Path,
    prune_old_kits: bool,
) -> Result<Vec<String>> {
    let key = super::public_key_of(private_key)?;
    let mut mods = match published {
        Some(path) => read(&fs::read(path)?, &key).context("The published mod list")?.mods,
        None => Vec::new(),
    };
    if prune_old_kits {
        mods.retain(|entry| entry.kit == KIT);
    }
    fs::create_dir_all(out)?;
    let mut new = Vec::new();
    for id in IDS {
        let path = folder.join(format!("{id}.dll"));
        let plugin = crate::plugins::load(&path, id)?;
        let version = unsafe { plugin.version.get() }.to_owned();
        if mods.iter().any(|entry| entry.id == id && entry.version == version && entry.kit == KIT) {
            continue;
        }
        ensure!(
            mods.iter().filter(|entry| entry.id == id && entry.kit == KIT).all(|entry| newer(&version, &entry.version)),
            "Raise the version in mods/{id}/Cargo.toml: {version} isn't newer than what is published"
        );
        let (size, sha256) = file_hash(&path)?;
        let entry = Entry { id: id.to_owned(), version, kit: KIT.to_owned(), size, sha256 };
        entry.validate()?;
        fs::copy(&path, out.join(entry.file()))?;
        new.push(entry.file());
        // Older apps keep the last version they can run.
        mods.retain(|other| other.id != id || other.kit != KIT);
        mods.push(entry);
    }
    let made = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?.as_secs();
    let list = serde_json::to_string(&List { kind: KIND.into(), made, mods })?;
    let signed = Signed { signature: sign(list.as_bytes(), private_key)?, list };
    let bytes = serde_json::to_vec(&signed)?;
    read(&bytes, &key)?;
    fs::write(out.join(LIST), bytes)?;
    Ok(new)
}
/// Whether the published list has every mod that this app needs (before an app release).
pub fn all_published(current: &str) -> Result<Vec<String>> {
    let list = read(&fetch(&address(LIST), current)?, UPDATE_PUBLIC_KEY)?;
    IDS.iter()
        .map(|id| {
            let entry = list.newest(id).with_context(|| format!("{id} isn't published for this app. Run scripts/release-mods.ps1 first"))?;
            Ok(entry.file())
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::updates::{generate_key, tests::FakeGitHub};

    struct Shop {
        github: FakeGitHub,
        private: String,
        public: String,
        root: tempfile::TempDir,
    }
    impl Shop {
        fn open() -> Self {
            let (private, public) = generate_key().unwrap();
            Self { github: FakeGitHub::start(), private, public, root: tempfile::tempdir().unwrap() }
        }
        fn list(&self, made: u64, mods: &[(&str, &str, &str)]) -> Vec<u8> {
            self.list_of(made, mods.iter().map(|(version, kit, body)| Self::entry("afker", version, kit, body)).collect())
        }
        fn entry(id: &str, version: &str, kit: &str, body: &str) -> Entry {
            let (size, sha256) = super::super::manifest::copy_hashed(&mut body.as_bytes(), &mut std::io::sink()).unwrap();
            Entry { id: id.into(), version: version.into(), kit: kit.into(), size, sha256 }
        }
        fn list_of(&self, made: u64, mods: Vec<Entry>) -> Vec<u8> {
            let list = serde_json::to_string(&List { kind: KIND.into(), made, mods }).unwrap();
            serde_json::to_vec(&Signed { signature: sign(list.as_bytes(), &self.private).unwrap(), list }).unwrap()
        }
        fn publish(&self, made: u64, mods: &[(&str, &str, &str)]) {
            let mut files = self.github.files.lock().unwrap();
            files.insert(format!("/mods/{LIST}"), self.list(made, mods));
            for (version, kit, body) in mods {
                files.insert(format!("/mods/afker-{version}-{kit}.dll"), body.as_bytes().to_vec());
            }
        }
        fn check(&self) -> Result<List> {
            check_with(self.root.path(), "0.4.0", &format!("{}/mods/{LIST}", self.github.base), &self.public)
        }
        fn download(&self) -> Result<()> {
            download_with(self.root.path(), "0.4.0", &["afker"], &format!("{}/mods/", self.github.base), &self.public, &mut |_, _| {})
        }
        fn installed(&self) -> Option<Installed> {
            installed_with(self.root.path(), "afker", &self.public)
        }
        fn waiting(&self) -> Option<String> {
            waiting_with(self.root.path(), "afker", &self.public).map(|entry| entry.version)
        }
        fn files(&self) -> Vec<String> {
            let mut names: Vec<String> = fs::read_dir(self.root.path().join(FOLDER)).unwrap().flatten()
                .map(|entry| entry.file_name().to_string_lossy().into_owned()).collect();
            names.sort();
            names
        }
    }
    const NOW: &str = KIT;
    const OTHER: &str = "another1kit";

    #[test]
    fn a_mod_is_downloaded_updated_and_tidied_without_an_app_update() {
        let shop = Shop::open();
        assert!(shop.check().unwrap_err().to_string().contains("aren't on GitHub yet"));
        shop.publish(1, &[("1.0.0", NOW, "one")]);
        shop.check().unwrap();
        assert_eq!(shop.waiting().as_deref(), Some("1.0.0"));
        assert!(shop.installed().is_none());
        shop.download().unwrap();
        assert_eq!(shop.installed().unwrap().version, "1.0.0");
        shop.installed().unwrap().open_checked().unwrap();
        assert_eq!(shop.waiting(), None);
        // Versions for other apps don't count, whether newer or not.
        shop.publish(2, &[("1.0.0", NOW, "one"), ("3.0.0", OTHER, "three")]);
        shop.check().unwrap();
        assert_eq!(shop.waiting(), None);
        shop.publish(3, &[("1.0.10", NOW, "ten"), ("3.0.0", OTHER, "three")]);
        // Only a check finds it; nothing is installed by itself.
        assert_eq!(shop.waiting(), None);
        shop.check().unwrap();
        assert_eq!(shop.waiting().as_deref(), Some("1.0.10"));
        assert_eq!(shop.installed().unwrap().version, "1.0.0");
        shop.download().unwrap();
        assert_eq!(shop.installed().unwrap().version, "1.0.10");
        assert_eq!(shop.files(), [file("1.0.0", "dll"), file("1.0.0", "json"), file("1.0.10", "dll"), file("1.0.10", "json"), LIST.into()]);
        // Left behind by an app with another kit: it stays until there is one for this app.
        for name in ["afker-1.0.9-another1kit.dll", "afker-1.0.9-another1kit.json"] {
            fs::write(shop.root.path().join(FOLDER).join(name), "").unwrap();
        }
        tidy_with(shop.root.path(), &|_| true, &shop.public);
        assert_eq!(shop.files(), [file("1.0.10", "dll"), file("1.0.10", "json"), LIST.into()]);
        // Without a connection, what is here keeps working.
        shop.github.files.lock().unwrap().clear();
        assert!(shop.check().is_err() && shop.installed().is_some());
        tidy_with(shop.root.path(), &|_| false, &shop.public);
        assert_eq!(shop.files(), [LIST]);
    }

    #[test]
    fn many_mods_are_fetched_together_and_one_that_fails_does_not_stop_the_others() {
        let shop = Shop::open();
        let mods: Vec<Entry> = IDS.iter().map(|id| Shop::entry(id, "1.0.0", NOW, id)).collect();
        let total: u64 = mods.iter().map(|entry| entry.size).sum();
        {
            let mut files = shop.github.files.lock().unwrap();
            for entry in &mods {
                files.insert(format!("/mods/{}", entry.file()), entry.id.clone().into_bytes());
            }
            files.insert(format!("/mods/{LIST}"), shop.list_of(1, mods));
        }
        let get = |ids: &[&str]| {
            let mut last = (0, 0);
            let base = format!("{}/mods/", shop.github.base);
            let result = download_with(shop.root.path(), "0.4.0", ids, &base, &shop.public, &mut |done, total| last = (done, total));
            (result, last)
        };
        let here = |id: &str| installed_with(shop.root.path(), id, &shop.public).is_some();
        let (result, last) = get(&IDS);
        result.unwrap();
        assert_eq!(last, (total, total));
        for id in IDS {
            assert_eq!(fs::read_to_string(installed_with(shop.root.path(), id, &shop.public).unwrap().path).unwrap(), id);
            delete(shop.root.path(), id);
        }
        shop.github.files.lock().unwrap().insert(format!("/mods/{}", Shop::entry("yarm", "1.0.0", NOW, "").file()), b"bad".to_vec());
        assert!(get(&["no-such-mod", "afker", "yarm", "auto-pot"]).0.is_err());
        assert!(here("afker") && here("auto-pot") && !here("yarm"));
    }

    #[test]
    fn a_removed_mod_has_to_be_downloaded_again() {
        let shop = Shop::open();
        shop.publish(1, &[("1.0.0", NOW, "one")]);
        shop.download().unwrap();
        let another = file("1.0.0", "dll").replace("afker", "afker-plus");
        fs::write(shop.root.path().join(FOLDER).join(&another), "another mod").unwrap();
        // Held open like a loaded file: it can't be deleted, only renamed.
        #[cfg(windows)]
        let held = {
            let mut options = fs::OpenOptions::new();
            options.read(true);
            std::os::windows::fs::OpenOptionsExt::share_mode(&mut options, 1 | 4);
            options.open(shop.installed().unwrap().path).unwrap()
        };
        delete(shop.root.path(), "afker");
        assert!(shop.installed().is_none());
        assert_eq!(shop.waiting().as_deref(), Some("1.0.0"));
        #[cfg(windows)]
        drop(held);
        tidy_with(shop.root.path(), &|_| true, &shop.public);
        assert_eq!(shop.files(), [another, LIST.into()]);
        shop.download().unwrap();
        shop.installed().unwrap().open_checked().unwrap();
    }

    #[test]
    fn nothing_unsigned_changed_or_older_is_used() {
        let shop = Shop::open();
        shop.publish(5, &[("1.0.0", NOW, "one")]);
        shop.download().unwrap();
        // An old list put back in its place can't hide or undo an update.
        shop.publish(4, &[("0.9.0", NOW, "old")]);
        assert_eq!(shop.check().unwrap().made, 5);
        // Another key.
        let other = Shop::open();
        shop.github.files.lock().unwrap().insert(format!("/mods/{LIST}"), other.list(9, &[("2.0.0", NOW, "two")]));
        assert_eq!(shop.check().unwrap().made, 5);
        assert_eq!(shop.waiting(), None);
        let fresh = Shop { public: shop.public.clone(), root: tempfile::tempdir().unwrap(), github: other.github, private: other.private };
        fresh.publish(9, &[("2.0.0", NOW, "two")]);
        assert!(fresh.download().is_err() && fresh.installed().is_none());
        // The right list with another file.
        shop.publish(10, &[("2.0.0", NOW, "two")]);
        shop.github.files.lock().unwrap().insert(format!("/mods/{}", file("2.0.0", "dll")), b"bad".to_vec());
        assert!(shop.download().is_err());
        assert_eq!(shop.installed().unwrap().version, "1.0.0");
        // Changed on this computer, also to something of the same size.
        fs::write(&shop.installed().unwrap().path, "two").unwrap();
        assert!(shop.installed().unwrap().open_checked().is_err());
        fs::write(shop.root.path().join(FOLDER).join(file("1.0.0", "json")), other_list(&shop)).unwrap();
        assert!(shop.installed().is_none());
        // Names can't lead out of the folder.
        let bad = Entry { id: "../afker".into(), version: "1.0.0".into(), kit: NOW.into(), size: 1, sha256: "0".repeat(64) };
        assert!(bad.validate().is_err());
    }
    fn file(version: &str, ending: &str) -> String {
        format!("afker-{version}-{KIT}.{ending}")
    }
    fn other_list(shop: &Shop) -> Vec<u8> {
        let mut bytes = shop.list(1, &[("1.0.0", NOW, "two")]);
        let at = bytes.windows(5).position(|part| part == b"1.0.0").unwrap();
        bytes[at + 4] = b'1';
        bytes
    }

    #[test]
    fn mods_can_be_tried_from_a_folder() {
        let shop = Shop::open();
        let local = shop.root.path().join(super::super::packs::LOCAL_FOLDER);
        fs::create_dir_all(&local).unwrap();
        fs::write(local.join(LIST), shop.list(7, &[("1.0.0", NOW, "one")])).unwrap();
        fs::write(local.join(file("1.0.0", "dll")), "one").unwrap();
        shop.download().unwrap();
        assert_eq!(shop.installed().unwrap().version, "1.0.0");
        // Once GitHub has something newer, that is used.
        shop.publish(8, &[("1.0.1", NOW, "new")]);
        shop.download().unwrap();
        assert_eq!(shop.installed().unwrap().version, "1.0.1");
    }

    #[test]
    fn starter_plugins_are_installed_offline_and_checked() {
        let shop = Shop::open();
        let local = shop.root.path().join(super::super::packs::LOCAL_FOLDER);
        fs::create_dir_all(&local).unwrap();
        let pr = Shop::entry("ping-remover-legacy", "1.0.0", NOW, "pr-body");
        let list = shop.list_of(7, vec![pr.clone()]);
        // Missing mods.json fails.
        assert!(install_local_with(shop.root.path(), &["ping-remover-legacy"], &shop.public, false).is_err());
        // Missing DLL fails.
        fs::write(local.join(LIST), &list).unwrap();
        assert!(install_local_with(shop.root.path(), &["ping-remover-legacy"], &shop.public, false).is_err());
        // Tampered DLL fails.
        fs::write(local.join(pr.file()), "wrong-bytes").unwrap();
        assert!(install_local_with(shop.root.path(), &["ping-remover-legacy"], &shop.public, false).is_err());
        // Wrong kit fails.
        let other_kit = Shop::entry("ping-remover-legacy", "1.0.0", OTHER, "pr-body");
        fs::write(local.join(LIST), shop.list_of(8, vec![other_kit.clone()])).unwrap();
        fs::write(local.join(other_kit.file()), "pr-body").unwrap();
        assert!(install_local_with(shop.root.path(), &["ping-remover-legacy"], &shop.public, false).is_err());
        // Wrong signature fails.
        let other_shop = Shop::open();
        fs::write(local.join(LIST), other_shop.list_of(9, vec![pr.clone()])).unwrap();
        fs::write(local.join(pr.file()), "pr-body").unwrap();
        assert!(install_local_with(shop.root.path(), &["ping-remover-legacy"], &shop.public, false).is_err());
        // Valid signed list + matching DLL installs cleanly offline.
        fs::write(local.join(LIST), &list).unwrap();
        install_local_with(shop.root.path(), &["ping-remover-legacy"], &shop.public, false).unwrap();
        let installed = installed_with(shop.root.path(), "ping-remover-legacy", &shop.public).unwrap();
        assert_eq!(installed.version, "1.0.0");
        installed.open_checked().unwrap();
        assert!(shop.root.path().join(FOLDER).join(LIST).is_file());
        assert!(shop.root.path().join(FOLDER).join(format!("{}.json", pr.name())).is_file());
    }
}
