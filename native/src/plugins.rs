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
use toolbox_plugin::{api::Plugin, KIT};

/// Mods' own tests use this to run them with parts of the app.
#[doc(hidden)]
pub mod host;

/// Mods that are downloaded instead of being part of the app.
pub const IDS: [&str; 40] = [
    "achievement-tracker",
    "afker",
    "anti-bodyblock",
    "anywhere",
    "auto-banker",
    "auto-boss-cards",
    "auto-cutscene",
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
    "card-fusion",
    "dynamic-day",
    "fps-utils",
    "friendlist-fix",
    "generic-box-opener-item-user",
    "instant-everything",
    "itemcachelight",
    "justspamf",
    "lotus-cycle",
    "no-more-delayed-buffs",
    "no-more-motes",
    "nomoreinventorylag-master",
    "party-deaths-notifier",
    "pinger.js",
    "preset-switch",
    "resistance-tracker",
    "salt-remover",
    "tera-swear-words",
    "translate-chat",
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
        .context("Its file is missing. Press Get Files in My Mods")?;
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
/// Loads a mod's DLL. This runs what is in it, so check the file first.
#[cfg(windows)]
pub fn load(path: &Path, id: &str) -> Result<&'static Plugin> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryExW, LOAD_LIBRARY_SEARCH_SYSTEM32};
    let wide: Vec<u16> = std::path::absolute(path)?.as_os_str().encode_wide().chain([0]).collect();
    let name = std::ffi::CString::new(toolbox_plugin::symbol(id))?;
    unsafe {
        // Other DLLs it needs only come from Windows, never from the folder it is in.
        let library = LoadLibraryExW(wide.as_ptr(), std::ptr::null_mut(), LOAD_LIBRARY_SEARCH_SYSTEM32);
        if library.is_null() {
            return Err(std::io::Error::last_os_error()).with_context(|| format!("Windows couldn't load {}", path.display()));
        }
        let plugin = GetProcAddress(library, name.as_ptr().cast()).with_context(|| format!("{} isn't {id}", path.display()))?;
        let plugin: &'static Plugin = &*std::mem::transmute::<_, *const Plugin>(plugin);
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
    let offered = host::services(id, services);
    let port = (plugin.install)(root, &mut host::runtime(runtime), owner, dispatch, chat, clock, &offered)?;
    host::port(id, port, services)
}
/// Whether a downloaded mod's file is here.
pub fn is_ready(root: &Path, id: &str) -> bool {
    BUILT_IN.lock().unwrap().contains_key(id) || crate::updates::plugins::installed(root, id).is_some()
}
