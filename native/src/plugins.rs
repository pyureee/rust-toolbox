//! Runs downloaded mods (`mods/`). They are DLLs inside this program, called directly.
//! [`crate::updates::plugins`] gets them and checks them.
use crate::{
    chat::Chat,
    ports::{Millis, Port, Services},
    runtime::{Owner, Runtime},
};
use anyhow::{ensure, Context as _, Result};
use std::{
    collections::HashMap,
    path::Path,
    sync::{Arc, LazyLock, Mutex},
};
use toolbox_core::Dispatch;
pub use toolbox_plugin::windows::Windows;
use toolbox_plugin::{api::Plugin, launch, KIT};

pub(crate) mod emulators;
/// Mods' own tests use this to run them with parts of the app.
#[doc(hidden)]
pub mod host;
pub mod inspector;

/// Mods that are downloaded instead of being part of the app.
pub const IDS: [&str; 55] = [
    "aacoin",
    "achievement-tracker",
    "afker",
    "anti-bodyblock",
    "anywhere",
    "auto-banker",
    "auto-boss-cards",
    "auto-cutscene",
    "auto-ice-lances",
    "auto-loot",
    "auto-negotiate",
    "auto-pet",
    "auto-pot",
    "auto-vanguard",
    "auto-wine",
    "backstabs-manager",
    "barsetrum.js",
    "battle-notify",
    "broker-watcher",
    "camera-control",
    "card-fusion",
    "dynamic-day",
    "emulator-swapper",
    "fps-utils",
    "friendlist-fix",
    "generic-box-opener-item-user",
    "instant-everything",
    "itemcachelight",
    "justspamf",
    "lotus-cycle",
    "macro-maker",
    "ngsp_100",
    "ninja-skill-effects",
    "no-more-delayed-buffs",
    "no-more-motes",
    "nomoreinventorylag-master",
    "packet-logger",
    "party-deaths-notifier",
    "ping-remover-legacy",
    "pinger.js",
    "preset-switch",
    "priest-colors",
    "resistance-tracker",
    "salt-remover",
    "sorc-arcane-pulse-charge",
    "sorc-fusion-counter",
    "tcc",
    "tera-guide",
    "tera-swear-words",
    "translate-chat",
    "translate-chat-ai",
    "true-everful-nostrum",
    "warrior-edge-ui",
    "warrior-scythe-counter",
    "yarm",
];
pub fn is_plugin(id: &str) -> bool {
    IDS.contains(&id)
}

/// Loaded mods by ID and version. A loaded DLL stays until Toolbox closes; a new version is
/// another file, so it can start without that.
static LOADED: LazyLock<Mutex<HashMap<(String, String), &'static Plugin>>> = LazyLock::new(Default::default);
/// Tests run a mod that is linked in, without a file.
static BUILT_IN: LazyLock<Mutex<HashMap<String, &'static Plugin>>> = LazyLock::new(Default::default);
/// The same for a mod's further ways in, by their names.
static BUILT_IN_ENTRIES: LazyLock<Mutex<HashMap<String, Entry>>> = LazyLock::new(Default::default);
type Entry = &'static (dyn std::any::Any + Send + Sync);
#[doc(hidden)]
pub fn use_built_in_entries(entries: &[(String, Entry)]) {
    BUILT_IN_ENTRIES.lock().unwrap().extend(entries.iter().cloned());
}
#[doc(hidden)]
pub fn use_built_in(plugins: &[&'static Plugin]) {
    let mut built_in = BUILT_IN.lock().unwrap();
    for plugin in plugins {
        built_in.insert(unsafe { plugin.id.get() }.to_owned(), plugin);
    }
}

fn find(root: &Path, id: &str) -> Result<&'static Plugin> {
    if let Some(plugin) = BUILT_IN.lock().unwrap().get(id) {
        return Ok(plugin);
    }
    let installed = crate::updates::plugins::installed(root, id)
        .context("Its file is missing. Press Install in My Mods")?;
    let key = (id.to_owned(), installed.version.clone());
    let mut loaded = LOADED.lock().unwrap();
    if let Some(plugin) = loaded.get(&key) {
        return Ok(plugin);
    }
    // Nobody can change the file between the check and loading it.
    let _held = installed.open_checked()?;
    let plugin = load(&installed.path, id)?;
    ensure!(unsafe { plugin.version.get() } == installed.version, "{id} isn't version {}", installed.version);
    loaded.insert(key, plugin);
    Ok(plugin)
}
/// What a mod does to the game's files while it starts.
pub(crate) fn launch(root: &Path, id: &str) -> Result<&'static launch::Launch> {
    unsafe { further(root, id, &launch::symbol(id)) }
}
/// The windows that a mod draws by itself.
pub fn windows(root: &Path, id: &str) -> Result<&'static Windows> {
    unsafe { further(root, id, &toolbox_plugin::windows::symbol(id)) }
}
/// Another way into a mod than [`install`], for what happens without a connection.
///
/// # Safety
/// `name` must say which `T` it is, with a number that changes when `T` does.
pub(crate) unsafe fn further<T: Send + Sync + 'static>(root: &Path, id: &str, name: &str) -> Result<&'static T> {
    if let Some(entry) = BUILT_IN_ENTRIES.lock().unwrap().get(name) {
        return entry.downcast_ref().with_context(|| format!("{name} is something else"));
    }
    // Checked, and loaded from here on: a loaded file can't change.
    let checked = find(root, id)?;
    let installed = crate::updates::plugins::installed(root, id).context("Its file is missing. Press Install in My Mods")?;
    ensure!(checked.version.get() == installed.version, "{id} was updated just now. Try again");
    load_further(&installed.path, id, name)
}
/// Like [`load`], of which this only gets another way in.
///
/// # Safety
/// As for the one that finds the file by itself.
#[doc(hidden)]
#[cfg(windows)]
pub unsafe fn load_further<T: Send + Sync + 'static>(path: &Path, id: &str, name: &str) -> Result<&'static T> {
    // The kit is the same, so what both sides call T is the same too.
    load(path, id)?;
    let found = entry(path, name)?;
    let found = found.with_context(|| format!("{id} is too old for this version of Rust Toolbox. Update it in My Mods"))?;
    Ok(&*found.cast::<T>())
}
#[doc(hidden)]
#[cfg(not(windows))]
pub unsafe fn load_further<T: Send + Sync + 'static>(_: &Path, _: &str, _: &str) -> Result<&'static T> {
    anyhow::bail!("Downloaded mods need Windows")
}
/// Loads a DLL and finds a name in it.
#[cfg(windows)]
fn entry(path: &Path, name: &str) -> Result<Option<*const ()>> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryExW, LOAD_LIBRARY_SEARCH_SYSTEM32};
    let wide: Vec<u16> = std::path::absolute(path)?.as_os_str().encode_wide().chain([0]).collect();
    let name = std::ffi::CString::new(name)?;
    unsafe {
        // Other DLLs it needs only come from Windows, never from the folder it is in.
        let library = LoadLibraryExW(wide.as_ptr(), std::ptr::null_mut(), LOAD_LIBRARY_SEARCH_SYSTEM32);
        if library.is_null() {
            return Err(std::io::Error::last_os_error()).with_context(|| format!("Windows couldn't load {}", path.display()));
        }
        Ok(GetProcAddress(library, name.as_ptr().cast()).map(|found| found as *const ()))
    }
}
/// Loads a mod's DLL. This runs what is in it, so check the file first.
#[cfg(windows)]
pub fn load(path: &Path, id: &str) -> Result<&'static Plugin> {
    let plugin = entry(path, &toolbox_plugin::symbol(id))?.with_context(|| format!("{} isn't {id}", path.display()))?;
    unsafe {
        let plugin: &'static Plugin = &*plugin.cast::<Plugin>();
        // The texts are the same in every kit. Nothing else may be touched before this.
        ensure!(plugin.kit.get() == KIT, "{id} was made for another version of Rust Toolbox");
        ensure!(plugin.id.get() == id, "{} isn't {id}", path.display());
        ensure!(plugin.shape == toolbox_plugin::api::SHAPE, "{id} was built in another way than Rust Toolbox");
        Ok(plugin)
    }
}
#[cfg(not(windows))]
pub fn load(_: &Path, _: &str) -> Result<&'static Plugin> {
    anyhow::bail!("Downloaded mods need Windows")
}

fn pr_ping_options(root: &Path) -> crate::ping::Options {
    let saved = std::fs::read(root.join("modules/ping-remover-legacy/config.json"))
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default();
    crate::ping::Options::read(&saved)
}

pub(crate) fn install(
    id: &str,
    root: &Path,
    runtime: &mut Runtime,
    owner: &Owner,
    dispatch: &mut Dispatch,
    chat: Arc<Chat>,
    clock: Millis,
    services: &Services,
) -> Result<Port> {
    let plugin = find(root, id)?;
    if id == crate::logger::ID {
        services.shared.logger.open(root, id)?;
    }
    let offered = host::services(id, services);
    let swaps = id == crate::emulator_swapper::ID;
    let is_pr = id == crate::emulator_swapper::PING_REMOVER;
    let is_ngsp = id == crate::emulator_swapper::NGSP;
    // Ping Remover and NGSP time skills by the ping, measured only while one is on.
    let ping = if is_pr {
        let ping = crate::ping::start(runtime, owner, dispatch, clock.clone(), services, pr_ping_options(root))?;
        crate::ping::register_command(&ping, runtime, owner, chat.clone())?;
        Some(ping)
    } else if is_ngsp {
        Some(crate::ping::start(runtime, owner, dispatch, clock.clone(), services, Default::default())?)
    } else {
        None
    };
    let chat: Arc<toolbox_plugin::chat::Chat> = if swaps { Arc::new(emulators::Swapper::new(root, chat, services)) } else { chat };
    let port = (plugin.install)(root, &mut host::runtime(runtime), owner, dispatch, chat, clock, &offered)?;
    if swaps {
        emulators::show_logins(runtime, owner, dispatch)?;
    }
    let mut port = host::port(id, port, services)?;
    if let Some(ping) = ping {
        if is_pr {
            let live_ping = Arc::clone(&ping);
            let bank = services.settings.clone();
            let pr_root = root.to_owned();
            let last_rev = std::sync::atomic::AtomicU64::new(
                bank.mod_config_revision(crate::emulator_swapper::PING_REMOVER),
            );
            let inner_poll = port.poll.take();
            port.poll = Some(Arc::new(move |dispatch: &mut Dispatch| {
                let rev = bank.mod_config_revision(crate::emulator_swapper::PING_REMOVER);
                if last_rev.load(std::sync::atomic::Ordering::Acquire) != rev {
                    last_rev.store(rev, std::sync::atomic::Ordering::Release);
                    live_ping.apply(pr_ping_options(&pr_root));
                }
                if let Some(poll) = &inner_poll {
                    poll(dispatch)?;
                }
                Ok(())
            }));
        }
        let cleanup = port.cleanup.take();
        port.cleanup = Some(Arc::new(move || {
            // Dropped with this port, which ends the measuring.
            let _ = &ping;
            if let Some(cleanup) = &cleanup {
                cleanup();
            }
        }));
    }
    Ok(port)
}
/// Whether a downloaded mod is linked into this process (tests only).
pub(crate) fn is_built_in(id: &str) -> bool {
    BUILT_IN.lock().unwrap().contains_key(id)
}
/// Whether a downloaded mod's file is here.
pub fn is_ready(root: &Path, id: &str) -> bool {
    is_built_in(id) || crate::updates::plugins::installed(root, id).is_some()
}
