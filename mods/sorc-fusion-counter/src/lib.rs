//! Native port of `Sorc-Fusion-Counter` (Hail . Snug + Archer counter extension):
//! counts Sorcerer Fusion casts during Mana Boost (up to 10) and Archer 80611 casts (up to 20).
use serde_json::{json, Value};

#[cfg(feature = "mod")]
mod engine;

pub const ID: &str = "sorc-fusion-counter";
pub const SETTINGS: &str =
    include_str!("../../../release/modules/sorc-fusion-counter/config.json");

pub fn defaults() -> Value {
    json!({
        "enabled": true,
        "inchat": true,
        "popup": false,
    })
}

pub fn migrate_settings(data: Value) -> Value {
    let mut result = match data {
        Value::Object(map) => map,
        _ => serde_json::Map::new(),
    };
    for (key, fallback) in [("enabled", true), ("inchat", true), ("popup", false)] {
        let value = result
            .get(key)
            .and_then(Value::as_bool)
            .unwrap_or(fallback);
        result.insert(key.into(), json!(value));
    }
    Value::Object(result)
}

#[cfg(feature = "mod")]
toolbox_plugin::export!(
    "sorc-fusion-counter",
    toolbox_plugin_sorc_fusion_counter,
    engine::install
);
