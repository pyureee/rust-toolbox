//! Native port of dahlia's `aacoin` v1.1.0: automatically uses 400-point Adventure Coin
//! items when Adventure Coins drop below the configured threshold.
use serde_json::{json, Value};

#[cfg(feature = "mod")]
mod engine;

pub const ID: &str = "aacoin";
pub const DEFAULT_THRESHOLD: u32 = 500;
pub const MIN_THRESHOLD: u32 = 1;
pub const MAX_THRESHOLD: u32 = 2400;

pub fn defaults() -> Value {
    json!({
        "threshold": DEFAULT_THRESHOLD,
    })
}

/// Matches JS `Number(value)` followed by `Number.isInteger(n) && n >= 1 && n <= 2400`.
pub fn parse_threshold_f64(value: f64) -> Option<u32> {
    if value.is_finite()
        && value.fract() == 0.0
        && value >= f64::from(MIN_THRESHOLD)
        && value <= f64::from(MAX_THRESHOLD)
    {
        Some(value as u32)
    } else {
        None
    }
}

pub fn parse_threshold_value(value: &Value) -> Option<u32> {
    parse_threshold_f64(toolbox_plugin::js_number::number(value))
}

pub fn parse_threshold_str(value: &str) -> Option<u32> {
    parse_threshold_f64(toolbox_plugin::js_number::number_string(value))
}

pub fn migrate_settings(data: Value) -> Value {
    let mut result = match data {
        Value::Object(map) => map,
        _ => serde_json::Map::new(),
    };
    let threshold = result
        .get("threshold")
        .and_then(parse_threshold_value)
        .unwrap_or(DEFAULT_THRESHOLD);
    result.insert("threshold".into(), json!(threshold));
    Value::Object(result)
}

#[cfg(feature = "mod")]
toolbox_plugin::export!("aacoin", toolbox_plugin_aacoin, engine::install);
