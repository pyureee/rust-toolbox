//! For mods that change the game's own files while it starts: a second way into their DLL, next to
//! [`export!`](crate::export).
//!
//! The app does what these mods share: it has a session folder in the game, hands the game's package
//! maps from mod to mod and writes them. A mod only brings its own packages and its own rows.
//!
//! This is not part of the kit's name. Raise [`VERSION`] after a change here: the app then asks for
//! an entry that older mods don't have, and tells people to update them.
use crate::caught;
use anyhow::{anyhow, Result};
use serde_json::Value;
use std::{path::Path, sync::Arc};

pub const VERSION: u32 = 1;

pub struct Launch {
    /// Reads the mod's files from the folder of the install.
    pub load: fn(&Path) -> Result<Box<dyn Effects>>,
}
/// A line for the Log page; `true` for an error.
pub type Say<'a> = &'a mut dyn FnMut(bool, String);

/// A game that starts and waits for its packages.
pub struct Game<'a> {
    pub client: u64,
    /// What the game says about itself.
    pub metadata: &'a Value,
    pub cooked_pc: Option<&'a Path>,
    /// The name of the session folder in `cooked_pc`.
    pub folder: &'a str,
    /// Another game, or something else in this one, already uses the session folder.
    pub shared: bool,
}
/// The package maps on their way from mod to mod.
pub struct Maps<'a> {
    pub cooked_pc: &'a Path,
    pub folder: &'a str,
    pub cpm: Vec<u8>,
    pub pm: Vec<u8>,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Staged {
    /// There is a file of this mod in the session folder now.
    pub installed: bool,
    /// The mod wants to change the maps.
    pub waiting: bool,
}
pub trait Effects: Send + Sync {
    /// Puts the mod's packages into the session folder.
    fn start(&self, game: &Game, say: Say) -> Staged;
    /// Changes the maps, or leaves them as they are if something doesn't fit.
    fn reroute(&self, client: u64, maps: &mut Maps);
    /// The maps are written, or they couldn't be: then the text says why.
    fn done(&self, client: u64, error: Option<&str>, say: Say);
    /// After that, the game's own maps are back, or not: then the text says why. Only one mod tells it.
    fn restored(&self, error: Option<&str>, say: Say);
    /// The game closed. With `folder`, no other game uses it anymore.
    fn end(&self, client: u64, folder: Option<&Path>);
}
impl<T: Effects + ?Sized> Effects for Arc<T> {
    fn start(&self, game: &Game, say: Say) -> Staged { (**self).start(game, say) }
    fn reroute(&self, client: u64, maps: &mut Maps) { (**self).reroute(client, maps) }
    fn done(&self, client: u64, error: Option<&str>, say: Say) { (**self).done(client, error, say) }
    fn restored(&self, error: Option<&str>, say: Say) { (**self).restored(error, say) }
    fn end(&self, client: u64, folder: Option<&Path>) { (**self).end(client, folder) }
}

/// Keeps panics inside the DLL.
struct Contained(Box<dyn Effects>);
impl Effects for Contained {
    fn start(&self, game: &Game, say: Say) -> Staged {
        caught(|| self.0.start(game, say)).unwrap_or_else(|panic| {
            say(true, format!("Stopped by a problem: {panic}"));
            // It may have got as far as putting a file there.
            Staged { installed: true, waiting: false }
        })
    }
    fn reroute(&self, client: u64, maps: &mut Maps) {
        let before = (maps.cpm.clone(), maps.pm.clone());
        if caught(|| self.0.reroute(client, maps)).is_err() {
            (maps.cpm, maps.pm) = before;
        }
    }
    fn done(&self, client: u64, error: Option<&str>, say: Say) {
        if let Err(panic) = caught(|| self.0.done(client, error, say)) {
            say(true, format!("Stopped by a problem: {panic}"));
        }
    }
    fn restored(&self, error: Option<&str>, say: Say) {
        let _ = caught(|| self.0.restored(error, say));
    }
    fn end(&self, client: u64, folder: Option<&Path>) {
        let _ = caught(|| self.0.end(client, folder));
    }
}
#[doc(hidden)]
pub fn load<T: Effects + 'static>(work: impl FnOnce() -> Result<T>) -> Result<Box<dyn Effects>> {
    let effects = caught(work).unwrap_or_else(|panic| Err(anyhow!("panicked: {panic}")))?;
    Ok(Box::new(Contained(Box::new(effects))))
}
/// Makes this second way in. The name is `toolbox_launch1_` and the ID, with `_` for every other
/// sign; see [`symbol`].
#[macro_export]
macro_rules! export_launch {
    ($name:ident, $load:path) => {
        #[cfg_attr(not(test), no_mangle)]
        #[allow(non_upper_case_globals)]
        pub static $name: $crate::launch::Launch = $crate::launch::Launch { load: |root| $crate::launch::load(|| $load(root)) };
        /// The same one, for running it without its DLL.
        pub use $name as LAUNCH;
    };
}
pub fn symbol(id: &str) -> String {
    crate::symbol(id).replacen("toolbox_plugin_", &format!("toolbox_launch{VERSION}_"), 1)
}
/// The [`export!`](crate::export) of a mod that does nothing in a connection.
pub fn only(
    _: &Path, _: &mut crate::api::Runtime, owner: &crate::api::Owner, _: &mut crate::Dispatch,
    _: Arc<crate::chat::Chat>, _: crate::api::Millis, _: &crate::api::Services,
) -> Result<crate::api::Port> {
    Ok(crate::api::Port::new(owner))
}
