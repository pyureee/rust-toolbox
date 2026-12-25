//! Native port of dahlia's `sorc-arcane-pulse-charge` v1.0.0: Sorcerer Arcane Pulse
//! auto charge/release using Rust Toolbox's built-in `toolbox-input` backend instead of AHK.
use serde_json::{json, Value};
use toolbox_input::Binding;

#[cfg(feature = "mod")]
mod engine;

pub const ID: &str = "sorc-arcane-pulse-charge";
pub const DEFAULT_KEY: &str = "2";

pub fn defaults() -> Value {
    json!({
        "enabled": true,
        "key": DEFAULT_KEY,
    })
}

/// Validates a hotkey string matching the original `normalizeKey` grammar plus
/// `toolbox-input` key resolution (`2`, `ctrl+2`, `shift+f1`, `LButton`, `left-click`, ...).
pub fn parse_hotkey(value: &str) -> Option<(String, Binding)> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return None;
    }
    let lower = trimmed.to_ascii_lowercase();
    let mut parts: Vec<&str> = lower
        .split('+')
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .collect();
    let key = parts.pop()?;
    if !key
        .bytes()
        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-')
    {
        return None;
    }
    if !parts
        .iter()
        .all(|modifier| matches!(*modifier, "shift" | "ctrl" | "alt"))
    {
        return None;
    }
    let canonical = if parts.is_empty() {
        key.to_owned()
    } else {
        format!("{}+{key}", parts.join("+"))
    };
    let binding = Binding::parse(&canonical).ok()?;
    Some((trimmed.to_owned(), binding))
}

pub fn migrate_settings(data: Value) -> Value {
    let mut result = match data {
        Value::Object(map) => map,
        _ => serde_json::Map::new(),
    };
    let enabled = result
        .get("enabled")
        .and_then(Value::as_bool)
        .unwrap_or(true);
    let key = result
        .get("key")
        .and_then(Value::as_str)
        .and_then(parse_hotkey)
        .map_or_else(|| DEFAULT_KEY.to_owned(), |(display, _)| display);
    result.insert("enabled".into(), json!(enabled));
    result.insert("key".into(), json!(key));
    Value::Object(result)
}

#[cfg(feature = "mod")]
toolbox_plugin::export!(
    "sorc-arcane-pulse-charge",
    toolbox_plugin_sorc_arcane_pulse_charge,
    engine::install
);
