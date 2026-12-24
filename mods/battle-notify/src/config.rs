//! Reads and changes the alert files, for the settings page.
use super::{
    events::{list, Event},
    state::CLASSES,
};
use anyhow::{bail, ensure, Context, Result};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

pub const ID: &str = "battle-notify";
/// The alerts of every class.
pub const COMMON: &str = "common";
/// What is put before each message.
pub const STYLE: &str = "common_styling";
/// The switch of one alert. Alerts without it are on.
pub const ENABLED: &str = "enabled";

/// One change to a file's alerts. `old` is the alert as it was shown, so that
/// nothing else is changed if the file was edited in the meantime.
#[derive(Clone, Debug)]
pub enum Edit {
    Insert { at: usize, new: Value },
    Change { at: usize, old: Value, new: Value },
    Remove { at: usize, old: Value },
}
pub fn folder(modules: &Path) -> PathBuf {
    modules.join(ID).join("config")
}
pub fn is_on(alert: &Value) -> bool {
    alert[ENABLED] != false
}
fn read(folder: &Path, name: &str) -> Result<Option<Value>> {
    let file = folder.join(format!("{name}.json"));
    match std::fs::read_to_string(&file) {
        Ok(text) => serde_json::from_str(text.trim_start_matches('\u{feff}'))
            .map(Some)
            .with_context(|| format!("The file {name}.json has a mistake in it")),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error).with_context(|| format!("Reading {name}.json")),
    }
}
fn alerts(folder: &Path, name: &str) -> Result<Vec<Value>> {
    Ok(list(read(folder, name)?.as_ref()))
}
/// Every file by its name.
pub fn read_all(folder: &Path) -> Result<Value> {
    let mut all = serde_json::Map::new();
    for name in CLASSES.into_iter().chain([COMMON]) {
        all.insert(name.into(), Value::Array(alerts(folder, name)?));
    }
    let style = read(folder, STYLE)?.filter(Value::is_string).unwrap_or_else(|| json!(""));
    all.insert(STYLE.into(), style);
    Ok(Value::Object(all))
}
pub fn set_style(folder: &Path, style: &str) -> Result<()> {
    toolbox_plugin::desktop::write_json(&folder.join(format!("{STYLE}.json")), &style)
}
pub fn edit(folder: &Path, name: &str, edit: Edit) -> Result<()> {
    ensure!(name == COMMON || CLASSES.contains(&name), "Unknown class {name}");
    let mut all = alerts(folder, name)?;
    match edit {
        Edit::Insert { at, new } => {
            Event::compile(&new)?;
            all.insert(at.min(all.len()), new);
        }
        Edit::Change { at, old, new } => {
            Event::compile(&new)?;
            match all.get_mut(at) {
                Some(alert) if *alert == old => *alert = new,
                _ => bail!("This alert was changed somewhere else. Try again"),
            }
        }
        Edit::Remove { at, old } => {
            ensure!(all.get(at) == Some(&old), "This alert was changed somewhere else. Try again");
            all.remove(at);
        }
    }
    toolbox_plugin::desktop::write_json(&folder.join(format!("{name}.json")), &all)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_shipped_file_can_be_read_and_edits_touch_one_alert() {
        let shipped = folder(&Path::new(env!("CARGO_MANIFEST_DIR")).join("../../release/modules"));
        let all = read_all(&shipped).unwrap();
        for name in CLASSES.into_iter().chain([COMMON]) {
            for alert in all[name].as_array().unwrap().iter().filter(|alert| !alert.is_null()) {
                Event::compile(alert).unwrap_or_else(|error| panic!("{name}: {alert}: {error:#}"));
            }
        }
        let temp = tempfile::tempdir().unwrap();
        std::fs::copy(shipped.join("berserker.json"), temp.path().join("berserker.json")).unwrap();
        let before = read_all(temp.path()).unwrap()["berserker"].clone();
        let old = before[2].clone();
        let mut new = old.clone();
        new[ENABLED] = json!(false);
        edit(temp.path(), "berserker", Edit::Change { at: 2, old: old.clone(), new: new.clone() }).unwrap();
        // The page showed the old one.
        assert!(edit(temp.path(), "berserker", Edit::Remove { at: 2, old: old.clone() }).is_err());
        edit(temp.path(), "berserker", Edit::Remove { at: 2, old: new }).unwrap();
        edit(temp.path(), "berserker", Edit::Insert { at: 2, new: old }).unwrap();
        assert_eq!(read_all(temp.path()).unwrap()["berserker"], before, "The empty entry stays too");
        for (name, new) in [("../berserker", before[2].clone()), ("berserker", json!({"type":"Added"}))] {
            assert!(edit(temp.path(), name, Edit::Insert { at: 0, new }).is_err(), "{name}");
        }
        set_style(temp.path(), "{chat}{red}").unwrap();
        assert_eq!(read_all(temp.path()).unwrap()[STYLE], "{chat}{red}");
        std::fs::write(temp.path().join("archer.json"), "[{]").unwrap();
        assert!(format!("{:#}", read_all(temp.path()).unwrap_err()).contains("archer.json"));
    }
}
