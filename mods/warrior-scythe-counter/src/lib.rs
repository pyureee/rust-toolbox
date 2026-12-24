//! Warrior Scythe Counter, by Dominic: how many Aerial Scythes and Scythes hit during Deadly Gamble.
use serde_json::Value;

#[cfg(feature = "mod")]
mod engine;

pub const ID: &str = "warrior-scythe-counter";
/// The settings a fresh install starts with. The original starts switched on.
pub const SETTINGS: &str = include_str!("../../../release/modules/warrior-scythe-counter/config.json");

pub fn defaults() -> Value {
    let mut file: Value = serde_json::from_str(SETTINGS).expect("Compiled settings");
    file["data"].take()
}

#[cfg(feature = "mod")]
toolbox_plugin::export!("warrior-scythe-counter", toolbox_plugin_warrior_scythe_counter, engine::install);
