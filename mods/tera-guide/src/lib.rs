//! TERA Guide with its core: what bosses do, told on screen, in chat, with markers or by voice.
//! All guides are compiled into `assets/guide.bin`.
//!
//! Without the feature `mod` there is only what the app needs for the settings page.
#[cfg(feature = "mod")]
mod compiled;
#[cfg(feature = "mod")]
mod core;
#[cfg(feature = "mod")]
mod engine;
#[cfg(feature = "mod")]
mod host;
pub mod menu;
#[cfg(feature = "mod")]
mod names;
#[cfg(feature = "mod")]
mod runtime;
#[cfg(feature = "mod")]
mod shapes;
#[cfg_attr(not(feature = "mod"), allow(dead_code))]
mod speech;
#[cfg(all(test, feature = "mod"))]
mod tests;

use anyhow::{Context as _, Result};
#[cfg(feature = "mod")]
use engine::{packet_version, Engine};
use serde_json::{json, Value};
use std::sync::{LazyLock, OnceLock};

pub const ID: &str = "tera-guide";
static DATA: LazyLock<Value> = LazyLock::new(|| {
    serde_json::from_str(include_str!("../assets/data.json"))
        .expect("compiled guide data")
});
fn data() -> &'static Value {
    &DATA
}
pub fn defaults() -> Value {
    let mut value = data()["defaults"].clone();
    value["enabled"] = json!(false);
    value
}
pub fn migrate_settings(from: f64, mut settings: Value) -> Result<Value> {
    if from < 1.12 {
        if let Some(entries) = settings["dungeons"].as_array() {
            let mut values = serde_json::Map::new();
            for entry in entries {
                let mut entry = entry.clone();
                if let Some(id) = entry.get("id").cloned() {
                    entry.as_object_mut().unwrap().remove("id");
                    let key = id
                        .as_str()
                        .map(str::to_owned)
                        .unwrap_or_else(|| id.to_string());
                    values.insert(key, entry);
                }
            }
            settings["dungeons"] = Value::Object(values);
        }
    }
    if from < 1.14 {
        settings["debug"] = defaults()["debug"].clone();
    }
    if from < 1.15 {
        if let Some(enabled) = settings.get("speaks").cloned() {
            settings["speech"]["enabled"] = enabled;
        }
        if let Some(rate) = settings.get("rate").cloned() {
            let rate = toolbox_plugin::js_number::number(&rate).trunc();
            settings["speech"]["rate"] = json!(rate);
        }
    }
    let mut base = defaults();
    for (key, value) in settings
        .as_object()
        .context("Guide settings must be an object")?
    {
        base[key] = value.clone();
    }
    Ok(base)
}
fn system_culture() -> String {
    static CULTURE: OnceLock<String> = OnceLock::new();
    CULTURE
        .get_or_init(|| {
            #[cfg(windows)]
            unsafe {
                use windows::Win32::Globalization::{GetSystemDefaultUILanguage, LCIDToLocaleName};
                let mut buffer = [0u16; 85];
                let count =
                    LCIDToLocaleName(GetSystemDefaultUILanguage() as u32, Some(&mut buffer), 0);
                if count > 0 {
                    return String::from_utf16_lossy(&buffer[..count as usize - 1]);
                }
            }
            "en-US".into()
        })
        .clone()
}

#[cfg(feature = "mod")]
toolbox_plugin::export!("tera-guide", toolbox_plugin_tera_guide, engine::install);
