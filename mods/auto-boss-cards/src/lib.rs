//! Native port of Auto Boss Cards 1.6.30-sheet.1.
//!
//! This file has what the settings page in the app uses too. The mod itself is in `engine`.
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::path::Path;

#[cfg(feature = "mod")]
mod engine;

pub const ID: &str = "auto-boss-cards";
/// Written by the running mod, read by its page.
const COLLECTIONS_CACHE: &str = "modules/auto-boss-cards/collections.json";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CollectionOption {
    pub id: u32,
    pub label: String,
    pub detail: String,
}

pub fn defaults() -> Value {
    json!({
        "enabled": true,
        "healerMagicResist": 0,
        "fixedCollectionEffect": 0,
        "secondaryCollectionEffect": 0,
        "changeDeck": false
    })
}

pub fn read_collections(root: &Path) -> Vec<CollectionOption> {
    let path = root.join(COLLECTIONS_CACHE);
    let Ok(raw) = std::fs::read_to_string(path) else {
        return Vec::new();
    };
    serde_json::from_str(raw.trim_start_matches('\u{feff}')).unwrap_or_default()
}

pub fn format_mresist(value: f64) -> String {
    if value.fract() == 0.0 && value >= 0.0 && value <= (u64::MAX as f64) {
        format!("{}", value as u64)
    } else {
        format!("{value:.1}")
    }
}

pub fn parse_mresist(raw: &str) -> Option<f64> {
    let cleaned: String = raw
        .trim()
        .chars()
        .filter(|&c| c != ',' && c != '_')
        .collect();
    if cleaned.is_empty() {
        return None;
    }
    let value: f64 = cleaned.parse().ok()?;
    (value.is_finite() && value >= 0.0).then_some(value)
}

#[cfg(feature = "mod")]
toolbox_plugin::export!("auto-boss-cards", toolbox_plugin_auto_boss_cards, engine::install);
