use super::macro_settings::NAMES;
use crate::prediction::auto_block::{set_skill_enabled, skill_enabled};
use anyhow::{ensure, Context, Result};
use serde_json::Value;
use std::collections::BTreeSet;

fn class(plugin: &str) -> Option<&'static str> {
    match plugin {
        "lancer_auto_block" => Some("Lancer"),
        "zerk_auto_block" => Some("Berserker"),
        _ => None,
    }
}

fn numbers(id: &str) -> Option<(u32, Option<u32>)> {
    match id.split_once('-') {
        Some((base, sub)) => Some((base.parse().ok()?, Some(sub.parse().ok()?))),
        None => Some((id.parse().ok()?, None)),
    }
}

/// Lancer Entry Precast shares the Auto Block panel: one switch and the in-game keys it reads.
pub const ENTRY: &str = "lancer_entry_precast";
const ENTRY_KEYS: [(&str, &str, bool); 7] = [
    ("spring", "Spring Attack Key", true),
    ("onslaught", "Onslaught Key", true),
    ("backstep", "Backstep Key", true),
    ("block", "Stand Fast Key", true),
    ("wallop", "Wallop Key (Optional)", false),
    ("superleap", "Super Leap Key (Optional)", false),
    ("divine", "Divine Protection Key (Optional)", false),
];

pub fn is_entry_key(key: &str) -> bool {
    skill_path(key).is_some_and(|(plugin, id)| plugin == ENTRY && id != "enabled")
}

/// Labels of the keys Entry Precast still needs before it can read the keyboard.
pub fn missing_entry_keys(data: &Value) -> Vec<&'static str> {
    ENTRY_KEYS
        .iter()
        .filter(|(id, _, required)| {
            *required
                && data[ENTRY]["keyboard"][*id]
                    .as_str()
                    .is_none_or(|key| key.trim().is_empty())
        })
        .map(|(_, label, _)| *label)
        .collect()
}

fn set_entry(data: &mut Value, id: &str, value: Value) -> Result<()> {
    let missing = missing_entry_keys(data);
    let value = if id == "enabled" {
        ensure!(value.is_boolean(), "Expected a switch");
        ensure!(
            value == false || missing.is_empty(),
            "Set these keys first: {}",
            missing.join(", ")
        );
        value
    } else {
        let key = value.as_str().context("Expected a key")?.trim();
        // The key monitor reads the original config format, such as ^q or RButton.
        let key = crate::input::Binding::parse(key)?.source_name();
        crate::input::Binding::from_source_name(&key)?;
        Value::String(key)
    };
    let entry = data[ENTRY]
        .as_object_mut()
        .context("Missing Lancer Entry Precast settings")?;
    let keyboard = entry
        .entry("keyboard")
        .or_insert_with(|| Value::Object(Default::default()));
    ensure!(keyboard.is_object(), "Invalid Lancer entry keys");
    keyboard[id] = value;
    // The keys do nothing by themselves, so setting the last one turns them on.
    // A later key change leaves the switch as the player set it.
    if !missing.is_empty() && missing_entry_keys(data).is_empty() {
        data[ENTRY]["keyboard"]["enabled"] = Value::Bool(true);
    }
    Ok(())
}

pub fn skill_path(key: &str) -> Option<(&str, &str)> {
    if let Some(id) = key.strip_prefix("lancer_entry_precast.keyboard.") {
        return (id == "enabled" || ENTRY_KEYS.iter().any(|(key, _, _)| *key == id))
            .then_some((ENTRY, id));
    }
    let (plugin, id) = key.split_once(".skills.")?;
    class(plugin)?;
    numbers(id)?;
    Some((plugin, id))
}

pub fn label(plugin: &str, id: &str) -> String {
    if plugin == ENTRY {
        return ENTRY_KEYS
            .iter()
            .find(|(key, _, _)| *key == id)
            .map_or("React to Key Presses", |(_, label, _)| *label)
            .into();
    }
    let (base, sub) = numbers(id).unwrap();
    let name = NAMES[class(plugin).unwrap()]
        .get(&base)
        .cloned()
        .unwrap_or_else(|| format!("Skill {base}"));
    match sub {
        Some(sub) => format!("{name} · Sub-ID {sub}"),
        None => name,
    }
}

pub fn fields(data: &Value, plugin: &str) -> Vec<String> {
    if plugin == ENTRY {
        return std::iter::once("enabled")
            .chain(ENTRY_KEYS.iter().map(|(id, _, _)| *id))
            .map(|id| format!("{ENTRY}.keyboard.{id}"))
            .collect();
    }
    let Some(class) = class(plugin) else {
        return Vec::new();
    };
    let Some(skills) = data[plugin]["skills"].as_object() else {
        return Vec::new();
    };
    let mut ids = BTreeSet::new();
    let mut bases = BTreeSet::new();
    for id in skills.keys() {
        if let Some((base, sub)) = numbers(id) {
            ids.insert((base, sub, id.clone()));
            bases.insert(base);
        }
    }
    // A configured sub-ID takes precedence over the base. Don't add a new
    // catch-all for skills the profile deliberately splits into variants.
    for &base in NAMES[class].keys() {
        if !bases.contains(&base) {
            ids.insert((base, None, base.to_string()));
        }
    }
    ids.into_iter()
        .map(|(_, _, id)| format!("{plugin}.skills.{id}"))
        .collect()
}

pub fn value<'a>(data: &'a Value, plugin: &str, id: &str) -> &'a Value {
    if plugin == ENTRY {
        static UNSET: Value = Value::String(String::new());
        let value = &data[ENTRY]["keyboard"][id];
        return if id == "enabled" {
            if value == true { &Value::Bool(true) } else { &Value::Bool(false) }
        } else if value.is_string() {
            value
        } else {
            &UNSET
        };
    }
    if skill_enabled(&data[plugin]["skills"][id]) {
        &Value::Bool(true)
    } else {
        &Value::Bool(false)
    }
}

pub(super) fn set(data: &mut Value, plugin: &str, id: &str, value: Value) -> Result<()> {
    if plugin == ENTRY {
        return set_entry(data, id, value);
    }
    let enabled = value.as_bool().context("Expected a skill toggle")?;
    ensure!(data[plugin]["enabled"] == true, "Enable Auto Block first");
    let skills = data[plugin]["skills"]
        .as_object_mut()
        .context("Missing Auto Block skills")?;
    if !skills.contains_key(id) {
        let base = id.parse::<u32>()?;
        ensure!(
            NAMES[class(plugin).unwrap()].contains_key(&base) && base.to_string() == id,
            "Unknown skill"
        );
    }
    set_skill_enabled(skills.entry(id).or_insert(Value::Bool(false)), enabled);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::frontend::set_pr_nested_toggle;
    use serde_json::json;

    #[test]
    fn entry_keys_save_in_the_monitor_format_and_turn_on_when_complete() {
        let mut data = json!({"lancer_entry_precast":{"enabled":true,"keyboard":{
            "enabled":false,"spring":"","wallop":"","onslaught":"","backstep":"","block":"","divine":""}}});
        let path = |id: &str| format!("lancer_entry_precast.keyboard.{id}");
        let set = |data: &mut Value, id: &str, value: Value| {
            set_pr_nested_toggle(data, &path(id), value)
        };
        assert!(fields(&data, ENTRY).iter().all(|key| skill_path(key).is_some()));
        assert!(!is_entry_key(&path("enabled")) && is_entry_key(&path("spring")));
        assert!(skill_path(&path("ahkPath")).is_none());
        // Missing keys would make the key monitor fail, so the switch stays off.
        assert!(set(&mut data, "enabled", json!(true)).is_err());
        for (id, recorded) in [("wallop", "3"), ("spring", "2"), ("onslaught", "ctrl+q"), ("backstep", "xbutton1")] {
            set(&mut data, id, json!(recorded)).unwrap();
            assert_eq!(value(&data, ENTRY, "enabled"), false);
        }
        assert!(set(&mut data, "block", json!("no-such-key")).is_err());
        assert_eq!(value(&data, ENTRY, "block"), "");
        set(&mut data, "block", json!("right-click")).unwrap();
        assert_eq!(value(&data, ENTRY, "enabled"), true);
        for (id, recorded) in [("spring", "2"), ("onslaught", "ctrl+q"), ("backstep", "xbutton1"), ("block", "right-click")] {
            let saved = crate::input::Binding::from_source_name(value(&data, ENTRY, id).as_str().unwrap()).unwrap();
            let wanted = crate::input::Binding::parse(recorded).unwrap();
            assert_eq!((saved.key.code, saved.modifiers), (wanted.key.code, wanted.modifiers));
        }
        // Turning it off survives a later key change.
        set(&mut data, "enabled", json!(false)).unwrap();
        set(&mut data, "spring", json!("4")).unwrap();
        assert_eq!(value(&data, ENTRY, "enabled"), false);
        // Older settings without the keyboard part can be completed too.
        let mut old = json!({"lancer_entry_precast":{"enabled":true}});
        assert_eq!(value(&old, ENTRY, "spring"), "");
        set(&mut old, "spring", json!("2")).unwrap();
        assert_eq!(value(&old, ENTRY, "spring"), "2");
    }

    #[test]
    fn auto_block_preserves_rules_and_toggles_variants_independently() {
        let mut data = json!({
            "lancer_auto_block":{"enabled":true,"skills":{"13":{"needsCooldown":[21,25]}}},
            "zerk_auto_block":{"enabled":true,"skills":{"15-10":true,"15-11":true}}
        });
        let keys = fields(&data, "zerk_auto_block");
        assert!(keys.contains(&"zerk_auto_block.skills.15-10".into()));
        assert!(!keys.contains(&"zerk_auto_block.skills.15".into()));
        assert_eq!(
            label("zerk_auto_block", "15-10"),
            "Vampiric Blow · Sub-ID 10"
        );
        assert_eq!(value(&data, "lancer_auto_block", "13"), true);
        for on in [false, true] {
            set_pr_nested_toggle(&mut data, "lancer_auto_block.skills.13", json!(on)).unwrap();
            assert_eq!(value(&data, "lancer_auto_block", "13"), on);
            assert_eq!(
                data["lancer_auto_block"]["skills"]["13"]["needsCooldown"],
                json!([21, 25])
            );
        }
        set_pr_nested_toggle(&mut data, "zerk_auto_block.skills.15-10", json!(false)).unwrap();
        assert_eq!(
            data["zerk_auto_block"]["skills"],
            json!({"15-10":false,"15-11":true})
        );
        assert_eq!(value(&data, "lancer_auto_block", "8"), false);
        set_pr_nested_toggle(&mut data, "lancer_auto_block.skills.8", json!(true)).unwrap();
        assert_eq!(data["lancer_auto_block"]["skills"]["8"], true);
        set_pr_nested_toggle(&mut data, "lancer_auto_block.enabled", json!(false)).unwrap();
        assert!(
            set_pr_nested_toggle(&mut data, "lancer_auto_block.skills.8", json!(false)).is_err()
        );
        assert_eq!(data["lancer_auto_block"]["skills"]["8"], true);
    }
}
