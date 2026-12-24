//! For a mod that draws windows of its own: a way into its DLL for the app, next to
//! [`export!`](crate::export). The windows are there without a game too, and the app only says when
//! they may be seen.
//!
//! This is not part of the kit's name. Raise [`VERSION`] after a change here: the app then asks for
//! an entry that older mods don't have, and tells people to update them.
use crate::caught;
use anyhow::{anyhow, Result};
use std::{path::Path, sync::Arc};

pub const VERSION: u32 = 1;

/// Takes an error for the Log page, from any thread.
pub type Say = Arc<dyn Fn(String) + Send + Sync>;
/// A package that hides one of the game's own windows: its name and its file.
pub type Package = (&'static str, &'static [u8]);

/// None of these waits for a window, except `end`.
pub struct Windows {
    /// Gets the windows ready for the folder of the install. Does nothing if they are.
    pub start: fn(&Path, Say) -> Result<()>,
    /// Opens a window by its name and brings it to the front. `false` if that can't be done.
    pub open: fn(&str) -> bool,
    /// `true` closes every window and keeps the game's ones away, until `false`.
    pub rest: fn(bool),
    /// Ends everything, for good or until the next `start`. Waits for it a moment, so not for the app's window.
    pub end: fn(),
    /// What a game that starts now needs in its session folder.
    pub packages: fn(&Path) -> Result<Vec<Package>>,
}
/// The mod's side of [`Windows`].
pub trait Own {
    fn start(root: &Path, say: Say) -> Result<()>;
    fn open(window: &str) -> bool;
    fn rest(resting: bool);
    fn end();
    fn packages(root: &Path) -> Result<Vec<Package>>;
}
impl Windows {
    /// Keeps panics inside the DLL.
    #[doc(hidden)]
    pub const fn of<T: Own>() -> Self {
        Self {
            start: |root, say| contained(|| T::start(root, say)),
            open: |window| caught(|| T::open(window)).unwrap_or(false),
            rest: |resting| drop(caught(|| T::rest(resting))),
            end: || drop(caught(T::end)),
            packages: |root| contained(|| T::packages(root)),
        }
    }
}
fn contained<T>(work: impl FnOnce() -> Result<T>) -> Result<T> {
    caught(work).unwrap_or_else(|panic| Err(anyhow!("panicked: {panic}")))
}
/// Makes this way in. The name is `toolbox_windows1_` and the ID, with `_` for every other sign;
/// see [`symbol`].
#[macro_export]
macro_rules! export_windows {
    ($name:ident, $own:ty) => {
        #[cfg_attr(not(test), no_mangle)]
        #[allow(non_upper_case_globals)]
        pub static $name: $crate::windows::Windows = $crate::windows::Windows::of::<$own>();
        /// The same one, for running it without its DLL.
        pub use $name as OWN_WINDOWS;
    };
}
pub fn symbol(id: &str) -> String {
    crate::symbol(id).replacen("toolbox_plugin_", &format!("toolbox_windows{VERSION}_"), 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Broken;
    impl Own for Broken {
        fn start(_: &Path, _: Say) -> Result<()> { panic!("start") }
        fn open(_: &str) -> bool { panic!("open") }
        fn rest(_: bool) { panic!("rest") }
        fn end() { panic!("end") }
        fn packages(_: &Path) -> Result<Vec<Package>> { panic!("packages") }
    }
    #[test]
    fn a_panic_stays_inside_the_dll() {
        let windows = Windows::of::<Broken>();
        assert_eq!((windows.start)(Path::new(""), Arc::new(|_| {})).unwrap_err().to_string(), "panicked: start");
        assert!(!(windows.open)("settings"));
        (windows.rest)(true);
        (windows.end)();
        assert_eq!((windows.packages)(Path::new("")).unwrap_err().to_string(), "panicked: packages");
    }
    #[test]
    fn the_name_has_the_version() {
        assert_eq!(symbol("tcc"), "toolbox_windows1_tcc");
    }
}
