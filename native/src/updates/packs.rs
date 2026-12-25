//! The big files that a few mods need (skill effects, icons, tables). They are
//! not part of the Toolbox download: each pack is a zip attached to the same
//! GitHub release, fetched when someone adds a mod that needs it.
//!
//! `release/mod-packs.json` lists every pack and the SHA-256 of every file in
//! it, and is built into the app. A pack is only used if it matches that list,
//! so it needs no signature of its own. `scripts/make-mod-packs.ps1` makes both.
use super::{
    install::update_dir,
    manifest::{check_path, collect, copy_hashed, file_hash, under, Blob},
    stage,
};
use anyhow::{anyhow, ensure, Context, Result};
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet},
    fs,
    path::{Path, PathBuf},
    sync::LazyLock,
};

/// Packs placed here by hand are used instead of downloading them.
pub const LOCAL_FOLDER: &str = "mod-packs";
/// Written next to a pack's files once all of them are in place: which pack they are from.
const MARKER: &str = "files-version.txt";

/// The files that belong in `modules/<id>/`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Pack {
    pub id: String,
    /// Its name on the GitHub release.
    pub archive: String,
    /// Size of the download.
    pub size: u64,
    sha256: String,
    /// Paths relative to `modules/<id>/`.
    files: Vec<Blob>,
}

#[derive(Deserialize)]
struct PackHeader {
    id: String,
    archive: String,
    size: u64,
    sha256: String,
}

const MOD_PACKS_JSON: &str = include_str!("../../../release/mod-packs.json");

/// Keeps only the lightweight pack headers permanently in memory; the 2,100+ file
/// entries are parsed on demand and immediately dropped after each check/install.
static PACKS: LazyLock<Vec<Pack>> = LazyLock::new(|| {
    let headers: Vec<PackHeader> =
        serde_json::from_str(MOD_PACKS_JSON).expect("mod-packs.json is valid");
    headers
        .into_iter()
        .map(|h| Pack {
            id: h.id,
            archive: h.archive,
            size: h.size,
            sha256: h.sha256,
            files: Vec::new(),
        })
        .collect()
});
pub fn all() -> &'static [Pack] {
    &PACKS
}
pub fn find(id: &str) -> Option<&'static Pack> {
    PACKS.iter().find(|pack| pack.id == id)
}

impl Pack {
    /// Borrows `self.files` if already populated (e.g. from `make()` in tests), otherwise
    /// parses only this pack's file list from `mod-packs.json` and drops it on return.
    fn with_files<R>(&self, f: impl FnOnce(&[Blob]) -> R) -> R {
        if !self.files.is_empty() {
            return f(&self.files);
        }
        let packs: Vec<Pack> =
            serde_json::from_str(MOD_PACKS_JSON).expect("mod-packs.json is valid");
        let files = packs
            .into_iter()
            .find(|p| p.id == self.id)
            .map(|p| p.files)
            .unwrap_or_default();
        f(&files)
    }
    fn blob(&self) -> Blob {
        Blob { path: String::new(), size: self.size, sha256: self.sha256.clone() }
    }
    fn folder(&self, root: &Path) -> PathBuf {
        root.join("modules").join(&self.id)
    }
    fn staged(&self, root: &Path) -> PathBuf {
        update_dir(root).join("mods").join(&self.id)
    }
    /// Whether `staged` still has everything that isn't in place yet.
    pub(crate) fn can_continue(&self, root: &Path) -> bool {
        let (staged, folder) = (self.staged(root), self.folder(root));
        if !fs::read_to_string(staged.join(MARKER)).is_ok_and(|marker| marker == self.sha256) {
            return false;
        }
        self.with_files(|files| {
            files.iter().all(|file| {
                [&staged, &folder].iter().any(|at| {
                    fs::metadata(under(at, &file.path))
                        .is_ok_and(|info| info.is_file() && info.len() == file.size)
                })
            })
        })
    }
    fn validate(&self) -> Result<()> {
        self.with_files(|files| {
            ensure!(!files.is_empty(), "{} lists no files", self.id);
            let mut seen = HashSet::new();
            for file in files {
                check_path(&format!("modules/{}/{}", self.id, file.path))?;
                ensure!(
                    seen.insert(file.path.to_ascii_lowercase()),
                    "{} is listed twice",
                    file.path
                );
            }
            Ok(())
        })
    }
    /// Whether every file is in `folder` (a mod's own folder). Files that came with an
    /// older Toolbox have no marker and count as they are; ones from a pack must be from this one.
    pub fn is_in(&self, folder: &Path) -> bool {
        if !folder.is_dir() {
            return false;
        }
        let marker = fs::read_to_string(folder.join(MARKER)).ok();
        let exact = marker.is_some();
        !marker.is_some_and(|marker| marker.trim() != self.sha256) && self.all_there(folder, exact)
    }
    /// Lists folders instead of looking at each file: Shinra Meter alone has 2,000.
    fn all_there(&self, folder: &Path, same_size: bool) -> bool {
        self.with_files(|files| {
            let mut listed: HashMap<&str, HashMap<String, u64>> = HashMap::new();
            files.iter().all(|file| {
                let (rel_dir, name) = match file.path.rsplit_once('/') {
                    Some((dir, name)) => (dir, name),
                    None => ("", file.path.as_str()),
                };
                let names = listed.entry(rel_dir).or_insert_with(|| {
                    let dir = if rel_dir.is_empty() {
                        folder.to_path_buf()
                    } else {
                        under(folder, rel_dir)
                    };
                    fs::read_dir(dir)
                        .into_iter()
                        .flatten()
                        .flatten()
                        .filter_map(|entry| {
                            let info = entry.metadata().ok().filter(|info| info.is_file())?;
                            Some((entry.file_name().to_string_lossy().to_lowercase(), info.len()))
                        })
                        .collect()
                });
                names
                    .get(&name.to_lowercase())
                    .is_some_and(|size| !same_size || *size == file.size)
            })
        })
    }
    pub fn is_ready(&self, root: &Path) -> bool {
        self.is_in(&self.folder(root))
    }
    /// Remembers which pack the files of an older Toolbox are, if they are exactly this one,
    /// so that a later version can tell whether they changed.
    pub(crate) fn mark(&self, root: &Path) {
        let folder = self.folder(root);
        if folder.is_dir() && !folder.join(MARKER).exists() && self.all_there(&folder, true) {
            let _ = fs::write(folder.join(MARKER), &self.sha256);
        }
    }
    /// Moves the files that are in `from` to `to`, both a mod's own folder.
    pub(crate) fn move_files(&self, from: &Path, to: &Path) -> Result<()> {
        self.with_files(|files| {
            for path in files.iter().map(|file| file.path.as_str()).chain([MARKER]) {
                let (from, to) = (under(from, path), under(to, path));
                if from.is_file() {
                    fs::create_dir_all(to.parent().context("No folder")?)?;
                    fs::rename(&from, &to).with_context(|| format!("Moving {}", to.display()))?;
                }
            }
            self.prune_files(from, files);
            Ok(())
        })
    }
    /// Deletes the files from a mod's folder. Changed files and anything else in there stay.
    pub(crate) fn delete_from(&self, folder: &Path) {
        if !folder.is_dir() {
            return;
        }
        self.with_files(|files| {
            for file in files {
                let path = under(folder, &file.path);
                if fs::metadata(&path).is_ok_and(|info| info.is_file() && info.len() == file.size) {
                    let _ = fs::remove_file(path);
                }
            }
            let _ = fs::remove_file(folder.join(MARKER));
            self.prune_files(folder, files);
        });
    }
    /// Removes the folders that are empty now, `folder` too.
    fn prune_files(&self, folder: &Path, files: &[Blob]) {
        let mut folders: Vec<PathBuf> = files
            .iter()
            .flat_map(|file| {
                let path = under(folder, &file.path);
                path.ancestors().skip(1).take_while(|at| at.starts_with(folder)).map(Path::to_owned).collect::<Vec<_>>()
            })
            .collect::<HashSet<_>>()
            .into_iter()
            .collect();
        folders.sort_by_key(|folder| std::cmp::Reverse(folder.components().count()));
        for folder in folders {
            // Refuses folders that still have something in them.
            let _ = fs::remove_dir(folder);
        }
    }
}

/// Gets pack `id` and unpacks it under `update/mods/`, every file checked. [`place`] then
/// moves it into the mod's folder. Blocks while downloading, so call it off the UI thread.
pub fn download(root: &Path, current: &str, id: &str, progress: &mut dyn FnMut(u64, u64)) -> Result<()> {
    let base = super::RELEASES_REPOSITORY.trim_end_matches('/');
    let pack = find(id).with_context(|| format!("{id} has no files to download"))?;
    // The pack of exactly this version, which may be a beta that "latest" doesn't show.
    fetch(root, current, pack, &format!("{base}/releases/download/v{current}/{}", pack.archive), progress)
}

pub(super) fn fetch(root: &Path, current: &str, pack: &Pack, url: &str, progress: &mut dyn FnMut(u64, u64)) -> Result<()> {
    pack.validate()?;
    let staged = pack.staged(root);
    if pack.can_continue(root) {
        progress(pack.size, pack.size);
        return Ok(()); // Downloaded earlier, but not put in place yet.
    }
    let update = update_dir(root);
    fs::create_dir_all(&update)?;
    let incoming = tempfile::Builder::new()
        .prefix("incoming-")
        .tempdir_in(&update)
        .context("Couldn't make a folder for the download")?;
    let local = root.join(LOCAL_FOLDER).join(&pack.archive);
    let expected = pack.blob();
    let archive = if file_hash(&local).is_ok_and(|(size, sha256)| size == expected.size && sha256 == expected.sha256) {
        local
    } else {
        let archive = incoming.path().join("pack.zip");
        stage::download_archive(url, current, &archive, &expected, progress).map_err(|error| {
            let status = error.downcast_ref::<reqwest::Error>().and_then(reqwest::Error::status);
            if status == Some(reqwest::StatusCode::NOT_FOUND) {
                anyhow!("The files for this mod aren't on GitHub for version {current}")
            } else {
                error
            }
        })?;
        archive
    };
    let files = incoming.path().join("files");
    // Not flushed file by file: 2,000 small icons would take minutes on a hard disk, and
    // every file is checked again before it is used.
    pack.with_files(|expected_files| stage::extract(&archive, expected_files, &files, false))?;
    fs::write(files.join(MARKER), &pack.sha256)?;
    super::install::discard(root, &staged)?;
    fs::create_dir_all(staged.parent().context("No folder")?)?;
    fs::rename(&files, &staged).context("Couldn't keep the download")?;
    Ok(())
}

/// Moves a downloaded pack into the mod's folder. If it stops halfway (TERA has a file
/// open), the rest stays downloaded and the next try continues.
pub fn place(root: &Path, id: &str) -> Result<()> {
    let pack = find(id).with_context(|| format!("{id} has no files to download"))?;
    place_pack(root, pack)
}
pub(super) fn place_pack(root: &Path, pack: &Pack) -> Result<()> {
    let (staged, folder) = (pack.staged(root), pack.folder(root));
    ensure!(staged.is_dir(), "The files for this mod aren't downloaded yet");
    let intact = |path: &Path, file: &Blob| {
        file_hash(path).is_ok_and(|(size, sha256)| size == file.size && sha256 == file.sha256)
    };
    // Look at everything before changing anything.
    pack.with_files(|files| {
        for file in files {
            let new = under(&staged, &file.path);
            // It is in place already if an earlier try stopped halfway.
            let at = if new.is_file() { new } else { under(&folder, &file.path) };
            if !intact(&at, file) {
                let _ = super::install::discard(root, &staged);
                return Err(anyhow!("The download is damaged. Try again"));
            }
        }
        let _still = crate::disk_space::wait();
        // Until all of them are in place, files from two versions must not pass as one.
        fs::create_dir_all(&folder)?;
        fs::write(folder.join(MARKER), "incomplete")?;
        for file in files {
            let (new, target) = (under(&staged, &file.path), under(&folder, &file.path));
            if new.is_file() {
                fs::create_dir_all(target.parent().context("No folder")?)?;
                fs::rename(&new, &target)
                    .with_context(|| format!("Couldn't replace {}. Close TERA and try again", file.path))?;
            }
        }
        Ok(())
    })?;
    fs::write(folder.join(MARKER), &pack.sha256)?;
    let _ = super::install::discard(root, &staged);
    Ok(())
}

/// Packs `modules/<id>/` of `from` for each of `ids` into `out`, with their list
/// (`mod-packs.json`). Settings are left out, and so is `keep_out`: files the app has anyway.
pub fn make(from: &Path, ids: &[String], keep_out: &dyn Fn(&str) -> bool, out: &Path) -> Result<Vec<Pack>> {
    ensure!(
        !out.exists() || fs::read_dir(out)?.next().is_none(),
        "Choose a new or empty output folder, not {}",
        out.display()
    );
    fs::create_dir_all(out)?;
    let mut packs = Vec::new();
    for id in ids {
        let folder = from.join("modules").join(id);
        let mut paths = Vec::new();
        collect(&folder, String::new(), &mut paths)?;
        paths.retain(|path| !keep_out(&format!("{id}/{path}")));
        paths.sort();
        let archive = format!("mod-{id}.zip");
        let path = out.join(&archive);
        let mut zip = zip::ZipWriter::new(fs::File::create(&path)?);
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated)
            .large_file(true);
        let mut files = Vec::with_capacity(paths.len());
        for path in paths {
            zip.start_file(path.as_str(), options)?;
            let (size, sha256) = copy_hashed(&mut fs::File::open(under(&folder, &path))?, &mut zip)?;
            files.push(Blob { path, size, sha256 });
        }
        zip.finish()?.sync_all()?;
        let (size, sha256) = file_hash(&path)?;
        let pack = Pack { id: id.clone(), archive, size, sha256, files };
        pack.validate()?;
        packs.push(pack);
    }
    fs::write(out.join("mod-packs.json"), serde_json::to_vec(&packs)?)?;
    Ok(packs)
}

/// Checks the archives in `folder` against the list built into this program.
pub fn check(folder: &Path) -> Result<Vec<String>> {
    all()
        .iter()
        .map(|pack| {
            pack.validate()?;
            let (size, sha256) = file_hash(&folder.join(&pack.archive))
                .with_context(|| format!("{} is missing", pack.archive))?;
            ensure!(
                size == pack.size && sha256 == pack.sha256,
                "{} isn't the one in release/mod-packs.json. Run scripts/make-mod-packs.ps1",
                pack.archive
            );
            Ok(pack.archive.clone())
        })
        .collect()
}
