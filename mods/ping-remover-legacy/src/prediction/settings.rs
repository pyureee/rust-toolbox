//! PR's three-way settings merge: disk edits win conflicts, independent
//! in-game edits survive, and malformed files remain available for repair.
use anyhow::{ensure, Context, Result};
use serde_json::{json, Value};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Arc, Mutex,
    },
};
fn equal(a: Option<&Value>, b: Option<&Value>) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(Value::Number(a)), Some(Value::Number(b))) => a
            .as_f64()
            .zip(b.as_f64())
            .is_some_and(|(a, b)| a.to_bits() == b.to_bits()),
        (Some(Value::Object(a)), Some(Value::Object(b))) => {
            a.len() == b.len() && a.iter().all(|(key, value)| equal(Some(value), b.get(key)))
        }
        (Some(Value::Array(a)), Some(Value::Array(b))) => {
            a.len() == b.len() && a.iter().zip(b).all(|(a, b)| equal(Some(a), Some(b)))
        }
        _ => a == b,
    }
}

#[cfg(test)]
mod snapshot_tests {
    use super::*;
    #[test]
    fn repeated_reads_share_data_and_commands_detach_without_changing_old_readers() {
        let root = tempfile::tempdir().unwrap();
        let settings = FileSettings::open(&root.path().join("settings.json"));
        let before = settings.shared();
        assert!(Arc::ptr_eq(&before, &settings.shared()));
        settings.mutate(|value| value["debug"] = json!(true));
        assert_eq!(before["debug"], false);
        assert_eq!(settings.data()["debug"], true);
        assert!(!Arc::ptr_eq(&before, &settings.shared()));
    }
    #[test]
    fn reload_from_disk_updates_hot_flags_and_merge_base() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("config.json");
        fs::write(&path, br#"{"enabled":true,"dash":25,"delay":0,"debug":false}"#).unwrap();
        let settings = FileSettings::open(&path);
        assert!(settings.enabled());
        assert!(!settings.debug());
        assert_eq!(settings.dash(), 25.0);
        fs::write(&path, br#"{"enabled":false,"dash":40,"delay":5,"debug":true,"extra":"ok"}"#).unwrap();
        settings.reload_from_disk().unwrap();
        assert!(!settings.enabled());
        assert!(settings.debug());
        assert_eq!(settings.dash(), 40.0);
        assert_eq!(settings.delay(), 5.0);
        assert_eq!(settings.data()["extra"], "ok");
    }
}
pub fn merge(
    original: Option<&Value>,
    current: Option<&Value>,
    disk: Option<&Value>,
) -> Option<Value> {
    if equal(original, disk) {
        return current.cloned();
    }
    if equal(original, current) {
        return disk.cloned();
    }
    let (Some(Value::Object(current)), Some(Value::Object(disk))) = (current, disk) else {
        return disk.cloned();
    };
    if original.is_some_and(|original| !original.is_object()) {
        return Some(Value::Object(disk.clone()));
    }
    let mut result = serde_json::Map::new();
    for key in current.keys().chain(disk.keys()) {
        if result.contains_key(key) {
            continue;
        }
        if let Some(value) = merge(
            original.and_then(|value| value.get(key)),
            current.get(key),
            disk.get(key),
        ) {
            result.insert(key.clone(), value);
        }
    }
    Some(Value::Object(result))
}
pub fn read(path: &Path) -> Result<Value> {
    let bytes = match fs::read(path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(json!({})),
        Err(error) => return Err(error.into()),
    };
    let text = std::str::from_utf8(&bytes)?.trim_start_matches('\u{feff}');
    let mut settings: Value = serde_json::from_str(text)?;
    ensure!(settings.is_object(), "Expected a settings object");
    let object = settings.as_object_mut().unwrap();
    for key in [
        "lancer_silent_block",
        "ninja_shima",
        "ninja_qa",
        "ninja_retry_policy",
        "ninja_transition_buffer",
        "ninja_load_reduce",
        "flatten_chain",
        "priest_entry_precast",
        "priest_divine_charge",
    ] {
        object.remove(key);
    }
    Ok(settings)
}
pub struct FileSettings {
    path: PathBuf,
    original: Mutex<Option<Value>>,
    data: Mutex<crate::snapshot_value::SnapshotValue>,
    enabled: AtomicBool,
    block: AtomicBool,
    jaunt: AtomicBool,
    debug: AtomicBool,
    dash_bits: AtomicU64,
    delay_bits: AtomicU64,
    pb_bits: AtomicU64,
    easy_ohs: AtomicBool,
    sorc_arcane_pulse: AtomicBool,
    pub load_error: Option<String>,
}
impl FileSettings {
    fn read_number(value: &Value) -> f64 {
        if value.is_null() {
            f64::NAN
        } else {
            crate::js_number::number(value)
        }
    }
    fn sync_hot(&self, data: &Value) {
        self.enabled
            .store(crate::settings::truthy(&data["enabled"]), Ordering::Release);
        self.block
            .store(crate::settings::truthy(&data["block"]), Ordering::Release);
        self.jaunt
            .store(crate::settings::truthy(&data["jaunt"]), Ordering::Release);
        self.debug
            .store(crate::settings::truthy(&data["debug"]), Ordering::Release);
        self.dash_bits
            .store(Self::read_number(&data["dash"]).to_bits(), Ordering::Release);
        self.delay_bits
            .store(Self::read_number(&data["delay"]).to_bits(), Ordering::Release);
        self.pb_bits
            .store(Self::read_number(&data["pb"]).to_bits(), Ordering::Release);
        self.easy_ohs
            .store(data["easy_ohs"] != false, Ordering::Release);
        self.sorc_arcane_pulse
            .store(data["sorc_arcane_pulse"] != false, Ordering::Release);
    }
    pub fn open(path: &Path) -> Arc<Self> {
        let defaults =
            json!({"enabled":true,"block":true,"jaunt":true,"debug":false,"dash":25,"delay":0});
        let (original, load_error) = match read(path) {
            Ok(data) => (Some(data), None),
            Err(error) => (None, Some(format!("{error:#}"))),
        };
        let mut data = defaults;
        if let Some(original) = &original {
            data.as_object_mut()
                .unwrap()
                .extend(original.as_object().unwrap().clone());
        }
        let enabled = AtomicBool::new(crate::settings::truthy(&data["enabled"]));
        let block = AtomicBool::new(crate::settings::truthy(&data["block"]));
        let jaunt = AtomicBool::new(crate::settings::truthy(&data["jaunt"]));
        let debug = AtomicBool::new(crate::settings::truthy(&data["debug"]));
        let dash_bits = AtomicU64::new(Self::read_number(&data["dash"]).to_bits());
        let delay_bits = AtomicU64::new(Self::read_number(&data["delay"]).to_bits());
        let pb_bits = AtomicU64::new(Self::read_number(&data["pb"]).to_bits());
        let easy_ohs = AtomicBool::new(data["easy_ohs"] != false);
        let sorc_arcane_pulse = AtomicBool::new(data["sorc_arcane_pulse"] != false);
        Arc::new(Self {
            path: path.to_owned(),
            original: Mutex::new(original),
            data: Mutex::new(data.into()),
            enabled,
            block,
            jaunt,
            debug,
            dash_bits,
            delay_bits,
            pb_bits,
            easy_ohs,
            sorc_arcane_pulse,
            load_error,
        })
    }
    pub fn data(&self) -> Value {
        self.data.lock().unwrap().owned()
    }
    /// Stable read without copying every class's settings on a cast. Commands
    /// detach on mutation, preserving reentrant readers of the previous state.
    pub fn shared(&self) -> Arc<Value> {
        self.data.lock().unwrap().shared()
    }
    #[inline]
    pub fn enabled(&self) -> bool {
        self.enabled.load(Ordering::Acquire)
    }
    #[inline]
    pub fn debug(&self) -> bool {
        self.debug.load(Ordering::Acquire)
    }
    #[inline]
    pub fn block(&self) -> bool {
        self.block.load(Ordering::Acquire)
    }
    #[inline]
    pub fn jaunt(&self) -> bool {
        self.jaunt.load(Ordering::Acquire)
    }
    #[inline]
    pub fn dash(&self) -> f64 {
        f64::from_bits(self.dash_bits.load(Ordering::Acquire))
    }
    #[inline]
    pub fn delay(&self) -> f64 {
        f64::from_bits(self.delay_bits.load(Ordering::Acquire))
    }
    #[inline]
    pub fn pb(&self) -> f64 {
        let value = f64::from_bits(self.pb_bits.load(Ordering::Acquire));
        if value.is_finite() && value > 0. {
            value
        } else {
            300.
        }
    }
    #[inline]
    pub fn easy_ohs(&self) -> bool {
        self.easy_ohs.load(Ordering::Acquire)
    }
    #[inline]
    pub fn sorc_arcane_pulse(&self) -> bool {
        self.sorc_arcane_pulse.load(Ordering::Acquire)
    }
    #[inline]
    pub fn flag(&self, key: &str) -> bool {
        match key {
            "enabled" => self.enabled.load(Ordering::Acquire),
            "block" => self.block.load(Ordering::Acquire),
            "jaunt" => self.jaunt.load(Ordering::Acquire),
            "debug" => self.debug.load(Ordering::Acquire),
            _ => crate::settings::truthy(&self.data.lock().unwrap()[key]),
        }
    }
    pub fn mutate(&self, callback: impl FnOnce(&mut Value)) {
        let mut guard = self.data.lock().unwrap();
        callback(&mut guard);
        self.sync_hot(&guard);
    }
    pub fn reload_from_disk(&self) -> Result<()> {
        let disk = read(&self.path)?;
        let mut data =
            json!({"enabled":true,"block":true,"jaunt":true,"debug":false,"dash":25,"delay":0});
        data.as_object_mut()
            .unwrap()
            .extend(disk.as_object().unwrap().clone());
        *self.original.lock().unwrap() = Some(disk);
        let mut guard = self.data.lock().unwrap();
        *guard = data.into();
        self.sync_hot(&guard);
        Ok(())
    }
    pub fn save(&self) -> Result<bool> {
        let original = self.original.lock().unwrap().clone();
        let Some(original) = original else {
            return Ok(false);
        };
        let disk = read(&self.path)?;
        let data = self.data();
        let merged =
            merge(Some(&original), Some(&data), Some(&disk)).context("Settings root was removed")?;
        let bytes = serde_json::to_vec_pretty(&merged)?;
        if fs::read(&self.path).ok().as_deref() == Some(&bytes) {
            *self.original.lock().unwrap() = Some(merged);
            return Ok(false);
        }
        let parent = self.path.parent().context("Missing settings parent")?;
        fs::create_dir_all(parent)?;
        let mut staged = tempfile::NamedTempFile::new_in(parent)?;
        staged.write_all(&bytes)?;
        staged.as_file().sync_all()?;
        staged
            .persist(&self.path)
            .context("Saving prediction settings")?;
        *self.original.lock().unwrap() = Some(merged);
        Ok(true)
    }
}
