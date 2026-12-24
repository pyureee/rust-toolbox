//! NGSP: plays your own skills right away instead of after the server's answer (patch 100).
//!
//! Without the feature `mod` there is only what the app needs for the settings page.
#[cfg(feature = "mod")]
mod engine;

use serde_json::{json, Value};

pub const ID: &str = "ngsp_100";

pub fn defaults() -> Value {
    json!({
        "enabled": true,
        "advancedCooldowns": true,
        "advancedProjectiles": true,
        "advancedNpcsAttacks": true,
        "notifications": false,
        "serverTimeout": 150
    })
}

#[cfg(feature = "mod")]
toolbox_plugin::export!("ngsp_100", toolbox_plugin_ngsp_100, engine::install);
