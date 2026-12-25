//! Native port of Salchy's `auto-ice-lances` (with boss aiming & smart early-stop):
//! automatically casts Ice Lances (350100) while casting configured Sorcerer skills.
use serde_json::{json, Value};

#[cfg(feature = "mod")]
mod engine;

pub const ID: &str = "auto-ice-lances";
pub const SETTINGS: &str = include_str!("../../../release/modules/auto-ice-lances/config.json");
pub const MIN_DISTANCE: f64 = 1.0;
pub const MAX_DISTANCE: f64 = 99_999.0;
pub const DEFAULT_DISTANCE: f64 = 1000.0;

pub fn defaults() -> Value {
    json!({
        "enabled": true,
        "nova": true,
        "fireblast": true,
        "arcane": true,
        "hailstorm": true,
        "fusion": true,
        "distance": 1000,
    })
}

pub fn migrate_settings(data: Value) -> Value {
    let mut result = match data {
        Value::Object(map) => map,
        _ => serde_json::Map::new(),
    };
    for key in ["enabled", "nova", "fireblast", "arcane", "hailstorm", "fusion"] {
        let value = result.get(key).and_then(Value::as_bool).unwrap_or(true);
        result.insert(key.into(), json!(value));
    }
    let distance = result
        .get("distance")
        .map(toolbox_plugin::js_number::number)
        .filter(|v| v.is_finite() && *v >= MIN_DISTANCE && *v <= MAX_DISTANCE)
        .unwrap_or(DEFAULT_DISTANCE);
    if distance.fract() == 0.0 {
        result.insert("distance".into(), json!(distance as u64));
    } else {
        result.insert("distance".into(), json!(distance));
    }
    Value::Object(result)
}

#[cfg(feature = "mod")]
toolbox_plugin::export!(
    "auto-ice-lances",
    toolbox_plugin_auto_ice_lances,
    engine::install
);
