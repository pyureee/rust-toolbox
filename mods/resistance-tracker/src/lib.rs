//! Native port of Boss True Resistance (`resistance-tracker` v1.0.0).
//! Here is what the app needs for its settings file; the mod itself is in `engine`.
use serde_json::{json, Value};

#[cfg(feature = "mod")]
mod engine;

pub const ID: &str = "resistance-tracker";

pub fn defaults() -> Value {
    json!({
        "enabled": true,
        "mode": "accurate",
        "minThrottle": 20000,
        "debug": false,
        "customOpcodes": {},
        "overrides": {},
    })
}

pub fn migrate_settings(data: Value) -> Value {
    let mut result = defaults();
    if let Value::Object(source) = data {
        if let Some(target) = result.as_object_mut() {
            for (key, value) in source {
                target.insert(key, value);
            }
        }
    }

    if !result["enabled"].is_boolean() {
        result["enabled"] = json!(true);
    }
    if !matches!(result["mode"].as_str(), Some("accurate" | "prediction")) {
        result["mode"] = json!("accurate");
    }

    let throttle = toolbox_plugin::js_number::number(&result["minThrottle"]);
    result["minThrottle"] = if throttle.is_finite() && throttle >= 500.0 {
        let rounded = js_round_f64(throttle);
        if rounded <= u64::MAX as f64 {
            json!(rounded as u64)
        } else {
            json!(rounded)
        }
    } else {
        json!(20000)
    };

    if !result["debug"].is_boolean() {
        result["debug"] = json!(false);
    }
    if !result["customOpcodes"].is_object() {
        result["customOpcodes"] = json!({});
    }
    if !result["overrides"].is_object() {
        result["overrides"] = json!({});
    }

    result
}

/// Matches ECMAScript `Math.round(x)` (ties round toward `+Infinity`).
pub fn js_round_f64(value: f64) -> f64 {
    if !value.is_finite() {
        return 0.0;
    }
    let floor = value.floor();
    if value - floor >= 0.5 {
        floor + 1.0
    } else {
        floor
    }
}

#[cfg(feature = "mod")]
toolbox_plugin::export!("resistance-tracker", toolbox_plugin_resistance_tracker, engine::install);
