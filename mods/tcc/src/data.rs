//! TCC's tables (names, texts, icons' places) and the game's icons: loaded in the background, and brought
//! up to date from the same places TCC used. What is on the disk is used right away; the net comes after.
use crate::host::{clock, Host, Work};
use anyhow::{ensure, Context, Result};
use std::{fs, io::Read, path::{Path, PathBuf}, sync::{atomic::Ordering, Arc, Weak}, time::Duration};
use toolbox_tcc::{db::{self, update::{self, Download, IconPlan, IconStep}}, notifications, Db, NotificationTemplate, NotificationType, Shared, Tcc};

pub fn icons(folder: &Path) -> PathBuf { folder.join("resources/images") }

/// Load the tables of a language; the windows use them as soon as they are there.
pub(crate) fn load(host: Weak<Host>, tcc: Shared, folder: PathBuf, language: String) {
    let _ = std::thread::Builder::new().name("tcc-data".into()).spawn(move || {
        let tables = folder.join(db::FOLDER);
        let early = put(&tcc, &tables, &language);
        let log = |problems: Vec<String>| { let mut t = tcc.lock(); for problem in problems { t.log(problem); } };
        let online = || host.upgrade().is_some_and(|host| host.online.load(Ordering::Acquire));
        if !online() { return log(early); }
        let Ok(net) = Net::new() else { return log(early) };
        // What is still missing now may be about to arrive: only what stays wrong after that is worth a word.
        match net.tables(&tables, &language) {
            Ok(0) => log(early),
            Ok(_) => log(put(&tcc, &tables, &language)),
            Err(error) => { log(vec![format!("Updating the tables: {error:#}")]); log(put(&tcc, &tables, &language)); }
        }
        let Some(host) = host.upgrade() else { return };
        if host.icons_checked.swap(true, Ordering::AcqRel) { return; }
        let progress = Progress { host: host.clone(), id: Default::default() };
        if let Err(error) = net.icons(&icons(&folder), &folder, &progress) {
            tcc.lock().log(format!("Updating the icons: {error:#}"));
            progress.end(IconStep::DOWNLOAD_FAILED.trim_end_matches(", try again?").into(), NotificationType::Error);
        }
    });
}
/// Use what is on the disk; what could not be read is returned.
fn put(tcc: &Shared, tables: &Path, language: &str) -> Vec<String> {
    let (db, problems) = Db::load(tables, language);
    {
        let mut t = tcc.lock();
        // Another language may have been picked meanwhile.
        if toolbox_tcc::game::language(&t) != language { return vec![]; }
        t.set_db(Arc::new(db));
    }
    #[cfg(windows)]
    unsafe {
        let heap = windows_sys::Win32::System::Memory::GetProcessHeap();
        if !heap.is_null() {
            windows_sys::Win32::System::Memory::HeapCompact(heap, 0);
        }
    }
    problems
}
/// TCC's notification with a bar that shows how far the icons are.
struct Progress { host: Arc<Host>, id: Arc<std::sync::Mutex<Option<i32>>> }
impl Progress {
    fn call(&self, change: impl FnOnce(&mut Tcc, &mut Option<i32>) + Send + 'static) {
        let id = self.id.clone();
        self.host.push(Work::Call(Box::new(move |t| change(t, &mut id.lock().unwrap()))));
    }
    fn show(&self, step: IconStep) {
        self.call(move |t, id| {
            let id = *id.get_or_insert_with(|| notifications::add(t, IconStep::TITLE, &step.text(), NotificationType::Info, -1, NotificationTemplate::Progress, -1));
            notifications::update(t, id, |n| { n.text = step.text(); n.progress = step.progress(); });
        });
    }
    fn end(&self, text: String, kind: NotificationType) {
        self.call(move |t, id| match id.take() {
            Some(id) => { notifications::update(t, id, |n| { n.text = text; n.kind = kind; n.progress = 100.; }); notifications::finish(t, id, 2000); }
            None => { notifications::add(t, IconStep::TITLE, &text, kind, -1, NotificationTemplate::Default, -1); }
        });
    }
}
struct Net { runtime: tokio::runtime::Runtime, client: reqwest::Client }
impl Net {
    fn new() -> Result<Self> {
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build()?;
        let client = reqwest::Client::builder().no_hickory_dns().connect_timeout(Duration::from_secs(15)).read_timeout(Duration::from_secs(30)).build()?;
        Ok(Self { runtime, client })
    }
    fn get(&self, url: &str, limit: u64, mut progress: impl FnMut(u64, Option<u64>)) -> Result<Vec<u8>> {
        self.runtime.block_on(async {
            let mut answer = self.client.get(url).send().await?.error_for_status()?;
            let of = answer.content_length();
            let mut bytes = Vec::with_capacity(of.unwrap_or(0).min(limit) as usize);
            while let Some(chunk) = answer.chunk().await? {
                bytes.extend_from_slice(&chunk);
                ensure!(bytes.len() as u64 <= limit, "{url} is too large");
                progress(bytes.len() as u64, of);
            }
            Ok(bytes)
        }).with_context(|| format!("Downloading {url}"))
    }
    /// Several files, a few at the same time, each one tried again once.
    fn get_all(&self, files: Vec<Download>, mut done: impl FnMut(usize)) -> Vec<String> {
        let (of, mut problems) = (files.len(), vec![]);
        self.runtime.block_on(async {
            let mut waiting = files.into_iter();
            let mut running = tokio::task::JoinSet::new();
            let start = |running: &mut tokio::task::JoinSet<_>, file: Download| {
                let client = self.client.clone();
                running.spawn(async move {
                    let mut last = String::new();
                    for _ in 0..2 {
                        let bytes = async { client.get(&file.url).send().await?.error_for_status()?.bytes().await }.await;
                        match bytes.map_err(anyhow::Error::from).and_then(|bytes| file.save(&bytes)) { Ok(_) => return Ok(()), Err(error) => last = format!("{}: {error:#}", file.relative) }
                    }
                    Err(last)
                });
            };
            for file in waiting.by_ref().take(6) { start(&mut running, file); }
            while let Some(result) = running.join_next().await {
                if let Err(problem) = result.unwrap_or_else(|error| Err(error.to_string())) { problems.push(problem); }
                if let Some(file) = waiting.next() { start(&mut running, file); }
                done(of - waiting.len() - running.len());
            }
        });
        problems
    }
    /// How many tables were replaced.
    fn tables(&self, folder: &Path, language: &str) -> Result<usize> {
        // Without the list, tables that are missing completely can still be fetched.
        let hashes = self.get(update::HASHES_URL, 1 << 20, |_, _| {}).and_then(|text| update::parse_hashes(std::str::from_utf8(&text)?)).unwrap_or_default();
        let wanted = update::outdated_tables(&hashes, folder, language);
        let of = wanted.len();
        let problems = self.get_all(wanted, |_| {});
        ensure!(problems.is_empty(), "{} of {of} could not be updated: {}", problems.len(), problems.join("; "));
        Ok(of)
    }
    fn icons(&self, images: &Path, folder: &Path, progress: &Progress) -> Result<()> {
        // Shinra Meter has most of the icons already: begin with those.
        if update::icons_missing(images) { let _ = from_shinra(images, folder); }
        let plan = if update::icons_missing(images) { IconPlan::Archive } else {
            let Ok(list) = self.get(update::ICON_HASHES_URL, 16 << 20, |_, _| {}) else { progress.end(IconStep::NoList.text(), NotificationType::Error); return Ok(()) };
            update::plan_icons(std::str::from_utf8(&list)?, images)?
        };
        match plan {
            IconPlan::UpToDate => {}
            IconPlan::Files(files) => {
                let of = files.len();
                progress.show(IconStep::Files { done: 0, of });
                let failed = self.get_all(files, |done| progress.show(IconStep::Files { done, of })).len();
                progress.end(IconStep::FilesDone { of, failed }.text(), if failed == 0 { NotificationType::Success } else { NotificationType::Warning });
            }
            IconPlan::Archive => {
                progress.show(IconStep::ManyMissing);
                let mut told = 0;
                let archive = self.get(update::ICON_ARCHIVE_URL, 1 << 30, |read, of| if clock() - told > 250 { told = clock(); progress.show(IconStep::Archive { read, of }); })?;
                progress.show(IconStep::Extracting);
                unpack(&archive, |name| update::archived_icon(name, images), |done, of| progress.show(IconStep::Copying { done, of }))?;
                progress.end(IconStep::Done.text(), NotificationType::Success);
            }
        }
        Ok(())
    }
}
fn unpack(archive: &[u8], place: impl Fn(&str) -> Option<PathBuf>, mut progress: impl FnMut(usize, usize)) -> Result<()> {
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(archive)).context("The icon archive is damaged")?;
    let of = archive.len();
    for index in 0..of {
        let mut entry = archive.by_index(index)?;
        if entry.is_dir() || entry.size() > 8 << 20 { continue; }
        let Some(path) = entry.name().ok().and_then(|name| place(&name)).filter(|path| path.extension().is_some_and(|kind| kind.eq_ignore_ascii_case("png") || kind.eq_ignore_ascii_case("jpg"))) else { continue };
        let mut bytes = Vec::with_capacity(entry.size() as usize);
        entry.read_to_end(&mut bytes)?;
        if let Some(folder) = path.parent() { fs::create_dir_all(folder)?; }
        fs::write(path, bytes)?;
        if index % 250 == 0 { progress(index, of); }
    }
    Ok(())
}
/// Shinra's icons are named `icon_skills.name.png`; TCC keeps them as `icon_skills/name.png`.
fn from_shinra(images: &Path, folder: &Path) -> Result<()> {
    let Some(modules) = folder.parent() else { return Ok(()) };
    for entry in fs::read_dir(modules.join("shinra-meter-asura/resources/icons"))?.flatten() {
        let Some(path) = entry.file_name().to_str().and_then(|name| shinra_icon(name, images)) else { continue };
        if let Some(group) = path.parent() { fs::create_dir_all(group)?; }
        fs::copy(entry.path(), path)?;
    }
    Ok(())
}
fn shinra_icon(name: &str, images: &Path) -> Option<PathBuf> {
    let (group, file) = name.rsplit(['/', '\\']).next()?.split_once('.')?;
    (group.starts_with("icon_") && !file.contains("..") && file.ends_with(".png")).then(|| images.join(group).join(file))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn shinras_icons_find_their_place() {
        let images = Path::new("images");
        assert_eq!(shinra_icon("icon_skills.rapidfire_tex.png", images).unwrap(), images.join("icon_skills").join("rapidfire_tex.png"));
        assert_eq!(shinra_icon("icons/icon_status.a_tex.png", images).unwrap(), images.join("icon_status").join("a_tex.png"));
        for strange in ["readme.txt", "icon_a...png", "nothing"] { assert_eq!(shinra_icon(strange, images), None, "{strange}"); }
    }
    #[test]
    fn an_archive_only_writes_icons_into_the_icon_folder() {
        let folder = tempfile::tempdir().unwrap();
        let mut zip = zip::ZipWriter::new(std::io::Cursor::new(vec![]));
        for (name, text) in [("tera-used-icons-master/icon_items/a_tex.png", "a"), ("tera-used-icons-master/../../out.png", "b"), ("tera-used-icons-master/run.exe", "c"), ("tera-used-icons-master/dungeons/9713.jpg", "d")] {
            zip.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
            std::io::Write::write_all(&mut zip, text.as_bytes()).unwrap();
        }
        let bytes = zip.finish().unwrap().into_inner();
        let images = folder.path().join("images");
        unpack(&bytes, |name| update::archived_icon(name, &images), |_, _| {}).unwrap();
        assert_eq!(fs::read_to_string(images.join("icon_items/a_tex.png")).unwrap(), "a");
        assert!(images.join("dungeons/9713.jpg").is_file());
        assert!(!folder.path().join("out.png").exists() && !images.join("run.exe").exists());
    }
    /// The real thing, all of it: tables of every language, and the icons.
    #[test]
    #[ignore = "downloads about 100 MB from the internet"]
    fn everything_tcc_downloads_is_still_there() {
        let folder = tempfile::tempdir().unwrap();
        let (tables, images) = (folder.path().join(db::FOLDER), icons(folder.path()));
        let net = Net::new().unwrap();
        for language in ["EU-EN", "EU-GER", "EU-FR", "NA", "RU", "JP", "TW", "KR", "THA", "SE"] {
            let got = net.tables(&tables, language);
            let (db, problems) = Db::load(&tables, language);
            println!("{language}: {got:?}; {} skills, {} items, {} effects, {} monsters, {} dungeons, {} messages; {problems:?}",
                db.skills.values().map(|class| class.len()).sum::<usize>(), db.items.len(), db.abnormalities.len(), db.monsters.len(), db.dungeons.len(), db.messages.len());
            println!("   second look: {:?}", net.tables(&tables, language));
        }
        let archive = net.get(update::ICON_ARCHIVE_URL, 1 << 30, |_, _| {}).unwrap();
        unpack(&archive, |name| update::archived_icon(name, &images), |_, _| {}).unwrap();
        let list = net.get(update::ICON_HASHES_URL, 16 << 20, |_, _| {}).unwrap();
        println!("icons: {} MB, then {:?}", archive.len() >> 20, update::plan_icons(std::str::from_utf8(&list).unwrap(), &images).unwrap());
    }
}
