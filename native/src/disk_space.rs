//! Keeps the big data files small on disk. Windows can store a file compressed
//! and unpack it while it is read, so every reader still sees the same bytes and
//! the same size; only "Size on disk" gets smaller. Changing or replacing a file
//! simply stores it uncompressed again.
use std::{
    path::Path,
    sync::{Mutex, MutexGuard, PoisonError},
};

/// Shipped data that the app only ever reads. Settings, saved lists and logs stay
/// out: a file must not be busy here while a mod wants to save it.
const READ_ONLY: [(&str, &[&str]); 5] = [
    ("modules/ninja-skill-effects/data", &["NinjaSkillColors.gpk", "S1UI_CardComposeWindow.gpk", "extra.bin"]),
    ("modules/priest-colors/data", &["celestial-gold.gpk", "sakura.gpk", "S1UI_CardComposeWindow.gpk"]),
    ("modules/ping-remover-legacy/skills", &[]),
    ("modules/shinra-meter-asura/resources/data", &[]),
    ("modules/fps-utils/lib/data", &["npcData.json"]),
];
/// Smaller files would save next to nothing.
const SMALLEST: u64 = 16 * 1024;

/// Held while a file or folder is open here. Windows won't move a folder with an open
/// file in it, so whoever moves a mod's folder holds this for that moment.
static BUSY: Mutex<()> = Mutex::new(());
pub(crate) fn wait() -> MutexGuard<'static, ()> {
    BUSY.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Compresses what isn't compressed yet, quietly in the background. Drives and
/// Windows versions that can't do this just keep the files as they are.
pub fn shrink_in_background(install: &Path) {
    let install = install.to_owned();
    let _ = std::thread::Builder::new()
        .name("disk-space".into())
        .spawn(move || {
            #[cfg(windows)]
            unsafe {
                use windows_sys::Win32::System::Threading::*;
                SetThreadPriority(GetCurrentThread(), THREAD_MODE_BACKGROUND_BEGIN);
            }
            shrink(&install);
        });
}
/// Returns how many files were compressed.
fn shrink(install: &Path) -> usize {
    let mut done = 0;
    for (folder, names) in READ_ONLY {
        let mut folders = vec![install.join(folder)];
        while let Some(folder) = folders.pop() {
            let listing = wait();
            let entries: Vec<_> = std::fs::read_dir(folder).into_iter().flatten().flatten().collect();
            drop(listing);
            for entry in entries {
                let Ok(info) = entry.metadata() else { continue };
                if info.is_dir() {
                    folders.push(entry.path());
                    continue;
                }
                let listed = names.is_empty() || names.iter().any(|name| entry.file_name() == *name);
                if !listed || info.len() < SMALLEST {
                    continue;
                }
                let _busy = wait();
                if size_on_disk(&entry.path()) != Some(info.len()) {
                    continue;
                }
                match compress(&entry.path()) {
                    Ok(()) => done += 1,
                    // Not an NTFS drive, or a Windows without this feature.
                    Err(error) if matches!(error.raw_os_error(), Some(1 | 50)) => return done,
                    Err(_) => {}
                }
            }
        }
    }
    done
}
#[cfg(windows)]
fn size_on_disk(path: &Path) -> Option<u64> {
    use std::os::windows::ffi::OsStrExt;
    let path: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    let mut high = 0;
    let low = unsafe {
        windows_sys::Win32::Storage::FileSystem::GetCompressedFileSizeW(path.as_ptr(), &mut high)
    };
    (low != u32::MAX).then_some(u64::from(high) << 32 | u64::from(low))
}
#[cfg(windows)]
fn compress(path: &Path) -> std::io::Result<()> {
    use std::os::windows::{fs::OpenOptionsExt, io::AsRawHandle};
    use windows_sys::Win32::{
        Storage::FileSystem::{FILE_SHARE_DELETE, FILE_SHARE_READ},
        System::{Ioctl::FSCTL_SET_EXTERNAL_BACKING, IO::DeviceIoControl},
    };
    // WOF_EXTERNAL_INFO { version, provider: this file }, then
    // FILE_PROVIDER_EXTERNAL_INFO_V1 { version, algorithm: XPRESS16K, flags }.
    let request: [u32; 5] = [1, 2, 1, 3, 0];
    let file = std::fs::OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_DELETE)
        .open(path)?;
    let mut returned = 0;
    let ok = unsafe {
        DeviceIoControl(
            file.as_raw_handle(),
            FSCTL_SET_EXTERNAL_BACKING,
            request.as_ptr().cast(),
            std::mem::size_of_val(&request) as u32,
            std::ptr::null_mut(),
            0,
            &mut returned,
            std::ptr::null_mut(),
        )
    };
    if ok == 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(())
}
#[cfg(not(windows))]
fn size_on_disk(_: &Path) -> Option<u64> {
    None
}
#[cfg(not(windows))]
fn compress(_: &Path) -> std::io::Result<()> {
    Err(std::io::ErrorKind::Unsupported.into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn only_big_read_only_data_is_compressed_and_reads_back_the_same() {
        let install = tempfile::tempdir().unwrap();
        let text = "Rust Toolbox keeps this text the same. ".repeat(4000);
        let write = |path: &str, text: &str| {
            let path = install.path().join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(&path, text).unwrap();
            path
        };
        let table = write("modules/ping-remover-legacy/skills/male/human/Lancer.json", &text);
        let package = write("modules/ninja-skill-effects/data/NinjaSkillColors.gpk", &text);
        let kept = [
            write("modules/ninja-skill-effects/data/selected.gpk", &text),
            write("modules/ping-remover-legacy/config.json", &text),
            write("modules/ping-remover-legacy/skills/small.json", "{}"),
            write("camera-control.json", &text),
        ];
        let written = fs::metadata(&table).unwrap().modified().unwrap();
        let done = shrink(install.path());
        for path in [&table, &package] {
            assert_eq!(fs::read_to_string(path).unwrap(), text);
            assert_eq!(fs::metadata(path).unwrap().len(), text.len() as u64);
        }
        assert_eq!(fs::metadata(&table).unwrap().modified().unwrap(), written);
        for path in &kept {
            assert_eq!(size_on_disk(path), Some(fs::metadata(path).unwrap().len()));
        }
        assert_eq!(shrink(install.path()), 0, "nothing is done twice");
        if done == 0 {
            return; // This drive can't store files compressed.
        }
        assert_eq!(done, 2);
        assert!(size_on_disk(&table).unwrap() < text.len() as u64 / 4);
        // An update can still replace, change and delete the file.
        fs::write(&table, "new").unwrap();
        assert_eq!(fs::read_to_string(&table).unwrap(), "new");
        fs::rename(&package, install.path().join("old.gpk")).unwrap();
        assert_eq!(fs::read_to_string(install.path().join("old.gpk")).unwrap(), text);
    }

    #[test]
    fn a_mod_can_be_removed_and_brought_back_while_its_files_are_compressed() {
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path().join("profile");
        crate::profile::init_demo(&root).unwrap();
        let mut profile = crate::profile::Profile::load(&root).unwrap();
        let id = "ping-remover-legacy";
        profile.modules.push(crate::profile::Module {
            id: id.into(),
            enabled: true,
            implementation: "native-fixture".into(),
            source_hash: String::new(),
            settings_hash: String::new(),
            dependencies: vec![],
            conflicts: vec![],
            reason: String::new(),
            command_prefix: id.into(),
            reloadable: false,
        });
        fs::write(root.join("profile.json"), serde_json::to_vec(&profile).unwrap()).unwrap();
        let skills = root.join("modules").join(id).join("skills");
        fs::create_dir_all(&skills).unwrap();
        for file in 0..30 {
            fs::write(skills.join(format!("{file}.json")), "skill ".repeat(20_000)).unwrap();
        }
        let done = std::sync::atomic::AtomicBool::new(false);
        std::thread::scope(|threads| {
            threads.spawn(|| {
                while !done.load(std::sync::atomic::Ordering::Relaxed) {
                    shrink(&root);
                }
            });
            let moved = (0..60).try_for_each(|_| {
                let history = crate::desktop::remove(&root, &mut profile, id)?;
                profile = crate::desktop::undo_remove(&root, &history)?;
                anyhow::Ok(())
            });
            done.store(true, std::sync::atomic::Ordering::Relaxed);
            moved.unwrap();
        });
        assert_eq!(fs::read(skills.join("29.json")).unwrap().len(), 120_000);
    }
}
