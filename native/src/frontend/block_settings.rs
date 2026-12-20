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

pub fn skill_path(key: &str) -> Option<(&str, &str)> {
    let (plugin, id) = key.split_once(".skills.")?;
    class(plugin)?;
    numbers(id)?;
    Some((plugin, id))
}

pub fn label(plugin: &str, id: &str) -> String {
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
    if skill_enabled(&data[plugin]["skills"][id]) {
        &Value::Bool(true)
    } else {
        &Value::Bool(false)
    }
}

pub(super) fn set(data: &mut Value, plugin: &str, id: &str, value: Value) -> Result<()> {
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
