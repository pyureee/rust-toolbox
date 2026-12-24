//! Auto Potion: drinks HP and MP potions for you when you run low.
//! Here are the potion lists, which the settings page in the app edits; the mod is in `engine.rs`.
use anyhow::{ensure, Context, Result};
use serde_json::{json, Value};
use std::{fs, path::Path};

#[cfg(feature = "mod")]
mod engine;

fn hp_default() -> Value {
    json!({"6552":{"name":"Prime Recovery Potable","inBattleground":false,"inCombat":true,"use_at":80,"slay_at":30,"cd":10},"9310":{"name":"Veteran HP Potion","inBattleground":true,"inCombat":true,"use_at":50,"slay_at":30,"cd":30}})
}
fn mp_default() -> Value {
    json!({"6562":{"name":"Prime Replenishment Potable","inCombat":false,"use_at":50,"cd":10},"9311":{"name":"Verteran MP Potion","inBattleground":true,"inCombat":true,"use_at":30,"cd":30}})
}
fn list_file(hp: bool) -> &'static str {
    if hp {
        "hp.json"
    } else {
        "mp.json"
    }
}
fn list_default(hp: bool) -> Value {
    if hp {
        hp_default()
    } else {
        mp_default()
    }
}
/// The potion list for the settings page. A damaged file is reported, never
/// replaced, so nobody loses a list they wrote by hand.
pub fn read_list(root: &Path, hp: bool) -> Result<Value> {
    let path = root.join("modules/auto-pot").join(list_file(hp));
    let raw = match fs::read_to_string(&path) {
        Ok(raw) => raw,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(list_default(hp)),
        Err(error) => return Err(error).context("Reading the potion list"),
    };
    let list: Value = serde_json::from_str(raw.trim_start_matches('\u{feff}'))
        .with_context(|| format!("{} has a typing mistake in it", list_file(hp)))?;
    ensure!(
        list.as_object()
            .is_some_and(|list| list.values().all(Value::is_object)),
        "{} is not a potion list",
        list_file(hp)
    );
    Ok(list)
}
/// One change made on the settings page.
pub enum PotionEdit {
    Add,
    Remove,
    Set(&'static str, Value),
}
pub fn edit_list(root: &Path, hp: bool, id: u32, edit: PotionEdit) -> Result<Value> {
    let mut list = read_list(root, hp)?;
    let potions = list.as_object_mut().unwrap();
    let key = id.to_string();
    match edit {
        PotionEdit::Add => {
            ensure!(id != 0, "Type the item number");
            ensure!(!potions.contains_key(&key), "That potion is already in the list");
            let mut potion = json!({"name":format!("Potion {id}"),"inBattleground":false,"inCombat":hp,"use_at":50,"cd":10});
            if hp {
                potion["slay_at"] = json!(30);
            }
            potions.insert(key, potion);
        }
        PotionEdit::Remove => {
            potions.remove(&key).context("That potion is no longer in the list")?;
        }
        PotionEdit::Set(field, value) => {
            let valid = match field {
                "name" => value.as_str().is_some_and(|name| !name.trim().is_empty()),
                "use_at" | "slay_at" => value.as_f64().is_some_and(|n| (1.0..=100.0).contains(&n)),
                _ => false,
            };
            ensure!(valid, "That value does not fit this setting");
            potions
                .get_mut(&key)
                .context("That potion is no longer in the list")?[field] = value;
        }
    }
    toolbox_plugin::desktop::write_json(&root.join("modules/auto-pot").join(list_file(hp)), &list)?;
    Ok(list)
}
#[cfg(feature = "mod")]
toolbox_plugin::export!("auto-pot", toolbox_plugin_auto_pot, engine::install);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn list_edits_are_checked_saved_and_never_replace_a_damaged_file() {
        let root = tempfile::tempdir().unwrap();
        let root = root.path();
        let set = |field, value| edit_list(root, true, 77, PotionEdit::Set(field, value));
        assert!(set("use_at", json!(5)).is_err(), "not in the list yet");
        let list = edit_list(root, true, 77, PotionEdit::Add).unwrap();
        assert_eq!(list["77"]["inCombat"], true);
        assert!(list["6552"].is_object(), "the starting list stays");
        assert!(edit_list(root, true, 77, PotionEdit::Add).is_err());
        assert!(edit_list(root, true, 0, PotionEdit::Add).is_err());
        set("name", json!("My Potion")).unwrap();
        set("use_at", json!(65)).unwrap();
        for (field, value) in [
            ("use_at", json!(0)),
            ("slay_at", json!(101)),
            ("name", json!(" ")),
            ("other", json!(1)),
        ] {
            assert!(set(field, value).is_err(), "{field}");
        }
        assert_eq!(read_list(root, true).unwrap()["77"]["use_at"], 65);
        assert!(read_list(root, false).unwrap()["77"].is_null());
        edit_list(root, true, 77, PotionEdit::Remove).unwrap();
        assert!(read_list(root, true).unwrap()["77"].is_null());
        let file = root.join("modules/auto-pot/hp.json");
        fs::write(&file, "{\"1\":").unwrap();
        assert!(edit_list(root, true, 5, PotionEdit::Add).is_err());
        assert_eq!(fs::read_to_string(&file).unwrap(), "{\"1\":");
    }
}
