//! Macro Maker: key repeaters and key macros for the skills and hotkeys of each class.
//!
//! Without the feature `mod` there is only what the app needs: reading profiles for the settings
//! page and for importing them from the old Toolbox.
pub mod definition;
#[cfg(feature = "mod")]
mod engine;
#[cfg(feature = "mod")]
pub mod entry;
#[cfg(feature = "mod")]
mod install;
pub mod retired;
pub mod skill_keys;

pub const ID: &str = "macro-maker";
/// The names of each class's skills.
pub const SKILL_NAMES: &str = include_str!("skill_names.json");

#[cfg(feature = "mod")]
toolbox_plugin::export!("macro-maker", toolbox_plugin_macro_maker, install::install);
