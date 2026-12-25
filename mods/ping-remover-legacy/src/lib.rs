//! Ping Remover (patch 100): predicts your skills locally instead of waiting for the server.
//!
//! Without the feature `mod` there is only what the app needs for its Auto Block settings panel.
use serde_json::{json, Value};

pub const ID: &str = "ping-remover-legacy";

fn truthy(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(value) => *value,
        Value::Number(value) => value.as_f64().is_some_and(|value| value != 0.0),
        Value::String(value) => !value.is_empty(),
        _ => true,
    }
}

pub fn skill_enabled(entry: &Value) -> bool {
    entry.get("enabled").map_or_else(|| truthy(entry), truthy)
}

pub fn set_skill_enabled(entry: &mut Value, enabled: bool) {
    // Rule objects also hold cooldown prerequisites. Keep them across toggles.
    if entry.is_object() {
        entry["enabled"] = json!(enabled);
    } else {
        *entry = json!(enabled);
    }
}

#[cfg(feature = "mod")]
pub use toolbox_compact::{compact_attributes, snapshot_value};
#[cfg(feature = "mod")]
pub use toolbox_input as input;
#[cfg(feature = "mod")]
pub use toolbox_mod_macro_maker as macro_maker;
#[cfg(feature = "mod")]
pub use toolbox_plugin::{
    chat, game_model, js_number, library, library_state, packet, ping, ports, query, runtime,
    settings, transport,
};
#[cfg(all(feature = "mod", test))]
pub use toolbox_core::test_env;

#[cfg(feature = "mod")]
pub mod library_query;
#[cfg(feature = "mod")]
pub mod prediction;

#[cfg(feature = "mod")]
toolbox_plugin::export!(
    "ping-remover-legacy",
    toolbox_plugin_ping_remover_legacy,
    prediction::app::install
);
