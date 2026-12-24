//! Broker Watcher (`broker-watcher` v1.0.0) for Asura protocol 376012.
//! Watches selected Trade Broker items, verifies Mythical equipment support passivities
//! and support rolls via background tooltips, and announces matching listings in Toolbox chat.
//!
//! Without the feature `mod` there is only what the app needs for the settings page.

#[cfg(feature = "mod")]
mod capture;
pub mod catalog;
#[cfg(feature = "mod")]
mod engine;
#[cfg(feature = "mod")]
mod seen;
pub mod store;
#[cfg(all(test, feature = "mod"))]
mod tests;
#[cfg(feature = "mod")]
mod tooltip;

use anyhow::Result;
use serde_json::Value;

pub const ID: &str = "broker-watcher";

pub fn defaults() -> Value {
    store::defaults_value()
}

pub fn validate_settings_value(value: &Value) -> Result<()> {
    let _ = store::parse_settings_value(value)?;
    Ok(())
}

#[cfg(feature = "mod")]
toolbox_plugin::export!("broker-watcher", toolbox_plugin_broker_watcher, engine::install);
