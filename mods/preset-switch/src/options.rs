//! The settings a new file starts with, how older ones are brought up to date, and what the windows
//! may change.
use super::text::LANGUAGES;
use super::transfer::is_color;
use serde_json::{json, Map, Value};
use std::sync::OnceLock;
use toolbox_plugin::js_number;

pub const VERSION: f64 = 3.;

pub fn defaults() -> Value {
    let mut file: Value = serde_json::from_str(super::SETTINGS).expect("Compiled settings");
    file["data"].take()
}
fn shipped() -> &'static Value {
    static SHIPPED: OnceLock<Value> = OnceLock::new();
    SHIPPED.get_or_init(defaults)
}
/// A setting such as `gui.opacity`, or what it starts with if the file has none.
pub fn read<'a>(data: &'a Value, key: &str) -> &'a Value {
    let get = |data: &'a Value| match key.split_once('.') {
        Some((group, key)) => &data[group][key],
        None => &data[key],
    };
    let value = get(data);
    if value.is_null() { get(shipped()) } else { value }
}
pub fn on(data: &Value, key: &str) -> bool {
    toolbox_plugin::settings::truthy(read(data, key))
}
pub fn number(data: &Value, key: &str) -> f32 {
    read(data, key).as_f64().unwrap_or(0.) as f32
}
pub fn word<'a>(data: &'a Value, key: &str) -> &'a str {
    read(data, key).as_str().unwrap_or("")
}

/// Saved values over the ones a new file starts with. Unknown keys are left out.
fn overlay(defaults: &Value, saved: &Value) -> Value {
    let mut result = defaults.clone();
    let (Some(defaults), Some(saved)) = (defaults.as_object(), saved.as_object()) else { return result };
    for (key, default) in defaults {
        let Some(value) = saved.get(key) else { continue };
        let nested = default.as_object().is_some_and(|keys| !keys.is_empty());
        if nested && !["characters", "customIcons"].contains(&key.as_str()) {
            result[key] = overlay(default, value);
        } else if default.is_null() || std::mem::discriminant(default) == std::mem::discriminant(value) {
            result[key] = value.clone();
        }
    }
    result
}
/// How an active preset looks no longer follows the other buttons.
fn to_2(gui: &mut Map<String, Value>) {
    let is_off = |value: Option<&Value>| value == Some(&Value::Bool(false));
    let back = !is_off(gui.get("buttonBg"));
    let border = back && !is_off(gui.get("buttonBorder"));
    for (key, same) in [("activeButtonBg", back), ("activeButtonBorder", border)] {
        let on = match gui.get(key) {
            Some(Value::String(word)) if word == "on" => true,
            Some(Value::String(word)) if word == "off" => false,
            Some(Value::Bool(on)) => *on,
            _ => same,
        };
        gui.insert(key.into(), json!(on));
    }
    for (key, least, from, otherwise) in [
        ("activeBgOpacity", 0., "buttonBgOpacity", 100),
        ("activeBorderWidth", 1., "borderWidth", 1),
    ] {
        if !gui.get(key).and_then(Value::as_f64).is_some_and(|number| number >= least) {
            let value = gui.get(from).cloned().unwrap_or(json!(otherwise));
            gui.insert(key.into(), value);
        }
    }
    for (key, from) in [("activeBgColor", "buttonBgColor"), ("activeIconColor", "iconColor")] {
        if !gui.get(key).is_some_and(toolbox_plugin::settings::truthy) {
            let value = gui.get(from).cloned().unwrap_or(json!(""));
            gui.insert(key.into(), value);
        }
    }
}
/// The border no longer needs the background, and the glow has its own switches and colors.
fn to_3(gui: &mut Map<String, Value>) {
    if gui.get("buttonBg") == Some(&json!(false)) {
        gui.insert("buttonBorder".into(), json!(false));
    }
    let glow = gui.shift_remove("glow") != Some(json!(false));
    let color = gui.get("activeBorderColor").cloned().unwrap_or(json!(""));
    gui.entry("normalGlow").or_insert(json!(if glow { "hover" } else { "off" }));
    gui.entry("activeGlow").or_insert(json!(glow));
    gui.entry("activeGlowColor").or_insert(color);
}
pub fn migrate(from: Option<f64>, mut saved: Value) -> Value {
    if let (Some(from), Some(gui)) = (from, saved["gui"].as_object_mut()) {
        if from < 2. {
            to_2(gui);
        }
        if from < 3. {
            to_3(gui);
        }
    }
    overlay(shipped(), &saved)
}

/// Whether a window may set `key` to `value`, and the value to save.
pub(super) fn check(key: &str, value: &Value) -> Option<Value> {
    let whole = |low: f64, high: f64| {
        let number = (js_number::number(value) + 0.5).floor();
        number.is_finite().then(|| json!(number.clamp(low, high) as i64))
    };
    let one_of = |words: &[&str]| value.as_str().filter(|word| words.contains(word)).map(|word| json!(word));
    match key {
        "gui.opacity" => whole(30., 100.),
        "gui.idleOpacity" => whole(15., 100.),
        "gui.iconSize" => whole(32., 96.),
        "gui.buttonBgOpacity" | "gui.activeBgOpacity" => whole(0., 100.),
        "gui.borderWidth" | "gui.activeBorderWidth" => whole(1., 4.),
        "gui.iconPadding" => whole(-1., 30.),
        "gui.radius" => whole(0., 30.),
        "gui.zoom" => whole(70., 150.),
        "gui.toastSeconds" => whole(0., 60.),
        "delay" => whole(200., 1500.),
        "gui.layout" => one_of(&["row", "column"]),
        "gui.normalGlow" => one_of(&["off", "hover", "always"]),
        "gui.theme" => one_of(&["tera", "graphite", "crimson", "emerald", "light"]),
        "crestsWhenBusy" => one_of(&["single", "skip", "abort"]),
        "language" => one_of(&LANGUAGES.map(|(code, _)| code)),
        "gui.buttonBgColor" | "gui.iconColor" | "gui.borderColor" | "gui.activeIconColor" | "gui.activeBgColor"
        | "gui.activeBorderColor" | "gui.glowColor" | "gui.activeGlowColor" => {
            value.as_str().filter(|text| is_color(text)).map(|text| json!(text))
        }
        "gui.barOnLogin" | "gui.barOnTop" | "gui.barNoFocus" | "gui.barLocked" | "gui.hideUnfocused" | "gui.labels"
        | "gui.buttonBg" | "gui.buttonBorder" | "gui.activeButtonBg" | "gui.activeButtonBorder" | "gui.iconShadow"
        | "gui.activeGlow" | "gui.barDebug" | "gui.transparentBg" | "gui.managerOnLogin" | "gui.managerOnTop"
        | "gui.confirmDelete" | "hotkeysEnabled" | "chatReports" | "blockInCombat" | "summonOnLogin" => {
            Some(json!(toolbox_plugin::settings::truthy(value)))
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn older_settings_keep_their_look() {
        let old = json!({"language":"ru","delay":500,"old":1,"characters":{"Me":{"builds":{"tank":{"crests":[1]}}}},
            "gui":{"buttonBg":false,"iconColor":"#112233","borderWidth":3,"activeButtonBg":"on","activeButtonBorder":"same","glow":false,"activeBorderColor":"#abcdef","opacity":"x"}});
        let new = migrate(Some(1.), old.clone());
        assert_eq!((&new["language"], &new["delay"], new.get("old")), (&json!("ru"), &json!(500), None));
        assert_eq!(new["characters"], old["characters"]);
        let gui = &new["gui"];
        for (key, value) in [
            ("buttonBorder", json!(false)), ("activeButtonBg", json!(true)), ("activeButtonBorder", json!(false)),
            ("activeBgOpacity", json!(100)), ("activeBorderWidth", json!(3)), ("activeIconColor", json!("#112233")),
            ("normalGlow", json!("off")), ("activeGlow", json!(false)), ("activeGlowColor", json!("#abcdef")),
            ("opacity", json!(100)), ("glow", Value::Null),
        ] {
            assert_eq!(gui[key], value, "{key}");
        }
        assert_eq!(migrate(None, json!({})), defaults());
    }
    #[test]
    fn windows_can_only_save_sensible_values() {
        for (key, value, saved) in [
            ("gui.opacity", json!(7), Some(json!(30))), ("gui.iconPadding", json!(-1), Some(json!(-1))),
            ("delay", json!("x"), None), ("gui.theme", json!("x"), None), ("gui.theme", json!("light"), Some(json!("light"))),
            ("gui.iconColor", json!(""), Some(json!(""))), ("gui.iconColor", json!("red"), None),
            ("gui.labels", json!(0), Some(json!(false))), ("characters", json!({}), None),
        ] {
            assert_eq!(check(key, &value), saved, "{key} {value}");
        }
    }
    #[test]
    fn every_setting_starts_with_a_value_it_may_have() {
        let data = defaults();
        for (key, value) in data["gui"].as_object().unwrap() {
            if !["barPosition", "position", "size"].contains(&key.as_str()) {
                assert_eq!(check(&format!("gui.{key}"), value).as_ref(), Some(value), "{key}");
            }
        }
    }
}
