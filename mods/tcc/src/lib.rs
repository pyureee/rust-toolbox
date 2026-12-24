//! TERA Custom Cooldowns: new windows over the game. The rules are in `tcc/`, the windows in
//! `crates/toolbox-tcc-gui`; this connects both with the game.
//!
//! Without the feature `mod` there are only the names that the app needs.
#[cfg(all(feature = "mod", windows))]
mod apart;
#[cfg(feature = "mod")]
pub mod data;
#[cfg(feature = "mod")]
pub mod files;
#[cfg(feature = "mod")]
mod host;
#[cfg(feature = "mod")]
mod windows;

#[cfg(feature = "mod")]
pub use host::{folder, host, Host};

pub const ID: &str = "tcc";
/// The toolbox's own switch for TCC. Everything else is in TCC's settings window.
pub const SETTINGS: &str = include_str!("../../../release/modules/tcc/config.json");
/// Where TCC keeps its settings, in its folder.
pub const FILE: &str = "tcc-settings.json";
/// The game's own windows that TCC can hide. The app has to know every package that TCC brings.
pub const WINDOWS: [&str; 11] = [
    "S1UI_CharacterWindow",
    "S1UI_TargetInfo",
    "S1UI_GageBoss",
    "S1UI_Abnormality",
    "S1UI_PartyWindow",
    "S1UI_PartyWindowRaidInfo",
    "S1UI_ProgressBar",
    "S1UI_PartyBoard",
    "S1UI_PartyBoardMemberInfo",
    "S1UI_Chat2",
    "S1UI_DistributionWindow",
];

#[cfg(feature = "mod")]
toolbox_plugin::export!("tcc", toolbox_plugin_tcc, host::install);
#[cfg(feature = "mod")]
toolbox_plugin::export_windows!(toolbox_windows1_tcc, windows::Tcc);
