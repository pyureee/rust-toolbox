//! Preset Switch, by omk-education (MIT): gear, costumes, servant, cards, talents, glyphs and skill
//! options in one preset, switched by a click, a key or `preset <name>`.
//!
//! The engine does the work in the game. The rest is what it shares with the windows in the app.
#[cfg(feature = "mod")]
mod engine;
pub mod icons;
#[cfg_attr(not(feature = "mod"), allow(dead_code))]
pub mod options;
mod screen;
#[cfg_attr(not(feature = "mod"), allow(dead_code))]
pub mod svg;
pub mod text;
#[cfg_attr(not(feature = "mod"), allow(dead_code))]
pub mod transfer;
mod words;

pub use screen::{Action, Current, Learned, Level, Preset, Report, Scope, Screen, Source, Thing, View, Windows};
pub use transfer::PARTS;

pub const ID: &str = "preset-switch";
pub const SETTINGS: &str = include_str!("../../../release/modules/preset-switch/config.json");
/// The version of the original this follows.
pub const MOD_VERSION: &str = "5.0.1";

#[cfg(feature = "mod")]
toolbox_plugin::export!("preset-switch", toolbox_plugin_preset_switch, engine::install);
