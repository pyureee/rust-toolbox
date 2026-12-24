//! Emulator Swapper: turns on Ping Remover or NGSP, whichever was picked for the class that
//! logs in, and turns the other one off.
//!
//! The mod knows when and which one. The app does the swap: `native/src/plugins/emulators.rs`.
use serde_json::Value;

pub const ID: &str = "emulator-swapper";
pub const PING_REMOVER: &str = "ping-remover-legacy";
pub const NGSP: &str = "ngsp_100";

/// The event with the bytes of an S_LOGIN that no other mod has seen yet. Only this mod gets it.
pub const LOGIN: &str = "toolbox.first.S_LOGIN.emulator-swapper";
/// What this mod can ask [`control`](toolbox_plugin::api::Chat::control) for: turns on the named
/// emulator and the other one off. It tells whether another one was on before.
pub const SWAP: &str = "swap";

/// In the order of the numbers that the game gives them.
pub const CLASSES: [&str; 13] = [
    "warrior",
    "lancer",
    "slayer",
    "berserker",
    "sorcerer",
    "archer",
    "priest",
    "mystic",
    "reaper",
    "gunner",
    "brawler",
    "ninja",
    "valkyrie",
];

/// The settings a fresh install starts with.
pub const SETTINGS: &str = include_str!("../../../release/modules/emulator-swapper/config.json");

pub fn defaults() -> Value {
    serde_json::from_str(SETTINGS).expect("Compiled settings")
}

/// The emulator a class uses. That is Ping Remover, unless NGSP was picked for it.
pub fn picked(settings: &Value, class: &str) -> &'static str {
    if settings["classes"][class] == NGSP {
        NGSP
    } else {
        PING_REMOVER
    }
}

#[cfg(feature = "mod")]
mod engine;
#[cfg(feature = "mod")]
toolbox_plugin::export!("emulator-swapper", toolbox_plugin_emulator_swapper, engine::install);
