//! Which tables and icons are missing or out of date, where they come from, and putting them in place
//! (`UpdateManager`, `DatabaseBase.CheckVersion`, `IconsUpdater`). Nothing here talks to the net:
//!
//! 1. get [`HASHES_URL`], hand its text to [`parse_hashes`]; 2. ask [`outdated_tables`] what to get;
//! 3. get each [`Download::url`] and give the bytes to [`Download::save`]; 4. `Db::load`.
//!
//! Icons: [`plan_icons`] with the text of [`ICON_HASHES_URL`] says "nothing", "these files" (then as above)
//! or "the whole archive", whose entries go where [`archived_icon`] says.
use anyhow::{bail, ensure, Context, Result};
use sha2::{Digest, Sha256};
use std::{collections::HashMap, path::{Path, PathBuf}};

/// The list of tables with their sums.
pub const HASHES_URL: &str = "https://raw.githubusercontent.com/Foglio1024/Tera-custom-cooldowns/master/database-hashes.json";
const TABLES_URL: &str = "https://raw.githubusercontent.com/neowutran/TeraDpsMeterData/menma/";
const SERVERS_URL: &str = "https://raw.githubusercontent.com/neowutran/TeraDpsMeterData/master/servers.txt";
/// The list of icons with their sums.
pub const ICON_HASHES_URL: &str = "https://github.com/Foglio1024/tera-used-icons/raw/master/hashes.json";
/// Every icon in one file.
pub const ICON_ARCHIVE_URL: &str = "https://github.com/Foglio1024/tera-used-icons/archive/master.zip";
const ICONS_URL: &str = "https://github.com/Foglio1024/tera-used-icons/raw/master/";

/// Each table and the kind of file it is.
const TABLES: [(&str, &str); 15] = [("hotdot", "tsv"), ("acc_benefits", "tsv"), ("achievements", "tsv"), ("achi_grade", "tsv"), ("dungeons", "tsv"),
    ("guild_quests", "tsv"), ("equip_exp", "xml"), ("items", "tsv"), ("world_map", "xml"), ("monsters", "xml"), ("quests", "tsv"), ("regions", "tsv"),
    ("skills", "tsv"), ("social", "tsv"), ("sys_msg", "tsv")];
pub(super) const MONSTER_OVERRIDE: &str = "monsters/monsters-override.xml";
pub(super) const DEFAULT_DUNGEON_LIST: &str = "default-dungeon-defs.tsv";
/// The player's own dungeon list; never downloaded.
pub(super) const DUNGEON_LIST: &str = "dungeon-defs.tsv";
pub(super) const SECTION_IMAGES: &str = "section_images.tsv";
pub(super) const SERVERS: &str = "servers.txt";
pub(super) fn table_path(table: &str, language: &str, extension: &str) -> String { format!("{table}/{table}-{language}.{extension}") }

/// One file to get.
#[derive(Clone, Debug, PartialEq)]
pub struct Download {
    /// Its name below the data or icon folder, with `/`.
    pub relative: String,
    pub url: String,
    pub path: PathBuf,
    /// The sum it should have, when the list knows it.
    pub sha256: Option<String>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Saved { /** Exactly the listed file. */ Checked, /** Not what the list says, but usable, and there was nothing before. */ Different }
impl Download {
    /// Whether these bytes are the listed file.
    pub fn matches(&self, bytes: &[u8]) -> bool { self.sha256.as_ref().is_some_and(|sum| sum.eq_ignore_ascii_case(&sum_of(bytes))) }
    /// Check downloaded bytes and put them in place in one step. The tables sometimes change before their list does: such a file
    /// is only taken when there is none yet, so a working one is never lost.
    pub fn save(&self, bytes: &[u8]) -> Result<Saved> {
        let checked = self.matches(bytes);
        if !checked {
            ensure!(looks_right(&self.relative, bytes), "{} came broken from {}", self.relative, self.url);
            if self.sha256.is_some() && self.path.exists() { bail!("{} is not the file the list describes; the old one stays", self.relative); }
        }
        crate::files::write(&self.path, bytes)?;
        Ok(if checked { Saved::Checked } else { Saved::Different })
    }
    /// What TCC asks when a download fails (`SR.DbDownloadFailed`), with yes and no as answers.
    pub fn failed_text(&self) -> String {
        if self.relative == SERVERS { return "Failed to download servers file. Try again?".into(); }
        let name = self.relative.rsplit('/').next().unwrap_or_default();
        format!("Failed to download database file {}. Try again?", name.rsplit_once('.').map_or(name, |(stem, _)| stem))
    }
}
/// Not an error page or half a file.
fn looks_right(name: &str, bytes: &[u8]) -> bool {
    let bytes = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes);
    let text = || std::str::from_utf8(bytes).unwrap_or_default();
    match name.rsplit('.').next() {
        Some("xml") => roxmltree::Document::parse(text()).is_ok(),
        Some("tsv") => text().lines().next().is_some_and(|line| line.contains('\t') || line.starts_with('#')),
        Some("txt") => text().lines().next().is_some_and(|line| line.split(' ').count() >= 4),
        Some("png") => bytes.starts_with(b"\x89PNG"),
        _ => !bytes.is_empty(),
    }
}
pub fn sum_of(bytes: &[u8]) -> String { Sha256::digest(bytes).iter().map(|byte| format!("{byte:02x}")).collect() }
fn sum_of_file(path: &Path) -> Option<String> { std::fs::read(path).ok().map(|bytes| sum_of(&bytes)) }

/// Read the list of tables: relative path to sum.
pub fn parse_hashes(json: &str) -> Result<HashMap<String, String>> { serde_json::from_str(json).context("Reading the list of tables") }
/// Every file `Db::load` reads for a language.
pub fn needed_tables(language: &str) -> Vec<String> {
    TABLES.iter().map(|(table, extension)| table_path(table, language, extension))
        .chain([MONSTER_OVERRIDE, DEFAULT_DUNGEON_LIST, SECTION_IMAGES, SERVERS].map(String::from)).collect()
}
/// The files of a language that are missing in `folder` or differ from the list. Reads and sums the files: not for the packet thread.
/// With an empty list (it could not be downloaded) only missing files are named.
pub fn outdated_tables(hashes: &HashMap<String, String>, folder: &Path, language: &str) -> Vec<Download> {
    needed_tables(language).into_iter().filter_map(|relative| {
        let path = folder.join(&relative);
        let sha256 = hashes.get(&relative).cloned();
        let current = if path.exists() {
            // The player's changes are in the override file, so TCC never replaces it.
            relative == MONSTER_OVERRIDE || sha256.is_none() || sum_of_file(&path) == sha256.as_ref().map(|sum| sum.to_lowercase())
        } else { false };
        let url = if relative == SERVERS { SERVERS_URL.into() } else { format!("{TABLES_URL}{relative}") };
        (!current).then_some(Download { relative, url, path, sha256 })
    }).collect()
}

/// What has to be done for the icons.
#[derive(Clone, Debug, PartialEq)]
pub enum IconPlan { UpToDate, Files(Vec<Download>), /** Get [`ICON_ARCHIVE_URL`]. */ Archive }
/// Whether there are no icons at all yet, so the list is not even needed.
pub fn icons_missing(folder: &Path) -> bool {
    !std::fs::read_dir(folder).is_ok_and(|entries| entries.flatten().any(|entry| entry.path().is_dir()))
}
/// Compare the icons in `folder` with their list (`{"folder": {"file": "sum"}}`). More than a hundred differences: take them all at once.
pub fn plan_icons(json: &str, folder: &Path) -> Result<IconPlan> {
    if icons_missing(folder) { return Ok(IconPlan::Archive); }
    let list: std::collections::BTreeMap<String, std::collections::BTreeMap<String, String>> = serde_json::from_str(json).context("Reading the list of icons")?;
    let mut wrong = vec![];
    for (group, files) in &list {
        for (file, sum) in files {
            ensure!(is_plain_name(group) && is_plain_name(file), "The list of icons names a strange place: {group}/{file}");
            let path = folder.join(group).join(file);
            if sum_of_file(&path).is_some_and(|local| local.eq_ignore_ascii_case(sum)) { continue; }
            wrong.push(Download { relative: format!("{group}/{file}"), url: format!("{ICONS_URL}{group}/{file}"), path, sha256: Some(sum.clone()) });
        }
    }
    Ok(match wrong.len() { 0 => IconPlan::UpToDate, 1..=100 => IconPlan::Files(wrong), _ => IconPlan::Archive })
}
/// Where a file of the icon archive belongs; `None` for folders and for names that point outside the icon folder.
pub fn archived_icon(name: &str, folder: &Path) -> Option<PathBuf> {
    let (_, inside) = name.split_once('/')?;
    let parts: Vec<_> = inside.split('/').collect();
    parts.iter().all(|part| is_plain_name(part)).then(|| parts.iter().fold(folder.to_path_buf(), |path, part| path.join(part)))
}
/// A file or folder name that can't lead anywhere else.
fn is_plain_name(name: &str) -> bool { !name.is_empty() && !name.contains(['/', '\\', ':', '\0']) && name != "." && name != ".." }

/// The steps of updating the icons, with TCC's words for its progress notification.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum IconStep {
    NoList, ManyMissing, Files { done: usize, of: usize }, FilesDone { of: usize, failed: usize },
    /// Bytes so far, and of how many when known.
    Archive { read: u64, of: Option<u64> }, Extracting, Copying { done: usize, of: usize }, Done, Aborted,
}
impl IconStep {
    pub const TITLE: &'static str = "TCC icon updater";
    /// Asked with yes and no when the archive could not be downloaded or unpacked.
    pub const DOWNLOAD_FAILED: &'static str = "Failed to download icons, try again?";
    pub const EXTRACT_FAILED: &'static str = "Error while extracting some icons (details in error.log). Try again?";
    pub fn text(self) -> String {
        let mb = |bytes: u64| bytes as f64 / 1_048_576.;
        match self {
            Self::NoList => "Failed to retrieve icons hash file.\nIcons won't be updated.".into(),
            Self::ManyMissing => "Many icons are missing, downloading the whole archive...".into(),
            Self::Files { done: 0, of } => format!("Updating {of} icons..."),
            Self::Files { done, of } => format!("Updating icons... ({done}/{of})"),
            Self::FilesDone { of, failed: 0 } => format!("{of} icons successfully updated."),
            Self::FilesDone { of, failed } => format!("{} icons successfully updated ({failed} failed)", of.saturating_sub(failed)),
            Self::Archive { read, of: Some(of) } => format!("Downloading icons...\n({:.1}/{:.1}MB)", mb(read), mb(of)),
            Self::Archive { read, of: None } => format!("Downloading icons...\n({:.1}MB)", mb(read)),
            Self::Extracting => "Extracting icons...".into(),
            Self::Copying { done, of } => format!("Copying icons...\n({done}/{of})"),
            Self::Done => "Icons update completed successfully.".into(),
            Self::Aborted => "Icons update aborted.".into(),
        }
    }
    /// 0 to 100, for the bar.
    pub fn progress(self) -> f64 {
        match self {
            Self::Files { done, of } | Self::Copying { done, of } => done as f64 * 100. / of.max(1) as f64,
            Self::Archive { read, of: Some(of) } => read as f64 * 100. / of.max(1) as f64,
            _ => 0.,
        }
    }
}
