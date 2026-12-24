//! Party Deaths Notifier, by SaltyMonkey: a beam of light where a party member died.
//!
//! A beam is a dropped item that only this player sees and nobody can pick up.
use serde_json::Value;

#[cfg(feature = "mod")]
mod engine;

pub const ID: &str = "party-deaths-notifier";

/// The settings a fresh install starts with. The original starts switched on.
pub const SETTINGS: &str =
    include_str!("../../../release/modules/party-deaths-notifier/settings/settings.json");

pub fn defaults() -> Value {
    let mut file: Value = serde_json::from_str(SETTINGS).expect("Compiled settings");
    file["data"].take()
}

#[cfg(feature = "mod")]
toolbox_plugin::export!("party-deaths-notifier", toolbox_plugin_party_deaths_notifier, engine::install);
