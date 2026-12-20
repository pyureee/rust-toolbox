use crate::ModInfo;
use anyhow::{bail, ensure, Context, Result};
use serde::Deserialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::fs;
use std::io::ErrorKind;
use std::path::Path;

#[derive(Clone, Deserialize)]
pub struct Control {
    pub key: String,
    pub name: String,
    #[serde(flatten)]
    pub kind: ControlKind,
}

#[derive(Clone, Deserialize)]
#[serde(tag = "type")]
pub enum ControlKind {
    #[serde(rename = "bool")]
    Toggle,
    #[serde(rename = "number")]
    Number { min: f64, max: f64, step: f64 },
}

pub struct NativeSettings {
    pub controls: Vec<Control>,
    pub document: Value,
}

pub fn supported(info: &ModInfo) -> bool {
    matches!(info.name.as_str(), "camera-control" | "instant-everything")
        && info.options.get("settingsFile") == Some(&json!("config.json"))
}

impl NativeSettings {
    pub fn load(info: &ModInfo) -> Result<Self> {
        ensure!(
            supported(info),
            "Use this mod's compatibility settings window"
        );
        let dir = Path::new(&info.path);
        let structure = fs::read_to_string(dir.join("settings_structure.js"))?;
        let array = structure
            .trim()
            .strip_prefix("module.exports")
            .and_then(|s| s.trim_start().strip_prefix('='))
            .context("Schema requires JavaScript")?;
        let controls: Vec<Control> = serde_json::from_str(array.trim().trim_end_matches(';'))?;
        for control in &controls {
            if let ControlKind::Number { min, max, step } = control.kind {
                ensure!(
                    min <= max && step > 0.0,
                    "Invalid bounds for {}",
                    control.name
                );
            }
        }
        let path = dir.join("config.json");
        let saved: Option<Value> = match fs::read(&path) {
            Ok(b) => Some(
                serde_json::from_slice(&b)
                    .with_context(|| format!("Reading {}", path.display()))?,
            ),
            Err(e) if e.kind() == ErrorKind::NotFound => None,
            Err(e) => return Err(e.into()),
        };
        let version = info
            .settings_version()
            .context("Missing settings version")?;
        if let Some(doc) = &saved {
            if doc.get("version") == Some(&version) {
                ensure!(doc["data"].is_object(), "Invalid settings data");
                return Ok(Self {
                    controls,
                    document: doc.clone(),
                });
            }
        }

        // Only translate the original migrators. A locally edited one still belongs to its JS host.
        let (target, hash, mut defaults) = match info.name.as_str() {
            "camera-control" => (
                2,
                "a43d4169bf88085644783fecddcd9efe5ac7a6c5344eb7f1230ae6f2c4d2ffb9",
                json!({"shakeEnabled":true,"shakePower":1,"shakeSpeed":1,"fovEnabled":false,"fovValue":71,"distanceEnabled":false,"distanceValue":170}),
            ),
            "instant-everything" => (
                1,
                "823fc1c204003a4a782e23b1a0781b9ee48d2865004a8acb73359777c0c067bc",
                json!({"enchant":true,"upgrade":true,"soulbind":true,"merge":true,"dismantle":true}),
            ),
            _ => unreachable!(),
        };
        let migrator = fs::read_to_string(dir.join("settings_migrator.js"))?.replace("\r\n", "\n");
        ensure!(
            version == target && format!("{:x}", Sha256::digest(migrator.as_bytes())) == hash,
            "Updated settings migrator requires the compatibility host"
        );
        let mut document = json!({"version":target});
        if let Some(mut previous) = saved {
            match previous.get("version") {
                None => defaults.as_object_mut().unwrap().extend(
                    previous
                        .as_object()
                        .context("Invalid legacy config")?
                        .clone(),
                ),
                Some(v) if v == 1 && target == 2 => {
                    let mut data = previous["data"]
                        .as_object()
                        .context("Invalid v1 settings")?
                        .clone();
                    for (old, new) in [
                        ("enabled", "shakeEnabled"),
                        ("power", "shakePower"),
                        ("speed", "shakeSpeed"),
                    ] {
                        if let Some(value) = data.remove(old) {
                            data.insert(new.into(), value);
                        } else {
                            data.remove(new);
                        }
                    }
                    for key in ["fovEnabled", "fovValue", "distanceEnabled", "distanceValue"] {
                        data.insert(key.into(), defaults[key].clone());
                    }
                    defaults = Value::Object(data);
                    previous["version"] = version;
                    document = previous;
                }
                _ => bail!("Unsupported saved settings version"),
            }
        }
        document["data"] = defaults;
        Ok(Self { controls, document })
    }

    pub fn set(info: &ModInfo, key: &str, value: Value) -> Result<Self> {
        ensure!(supported(info), "Unsupported settings schema");
        let dir = Path::new(&info.path);
        let _profile_lock = if dir
            .parent()
            .and_then(|p| p.file_name())
            .is_some_and(|p| p == "mods")
        {
            Some(crate::profile::lock_profile(
                dir.parent()
                    .unwrap()
                    .parent()
                    .context("Missing profile directory")?,
            )?)
        } else {
            None
        };
        let locks = dir
            .parent()
            .context("Missing module parent")?
            .join(".toolbox-settings-locks");
        fs::create_dir_all(&locks)?;
        let lock = fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(locks.join(format!("{}.lock", info.name)))?;
        lock.try_lock()
            .context("Settings are being edited by another native window")?;
        let mut fresh = Self::load(info)?;
        let field = fresh
            .controls
            .iter()
            .find(|f| f.key == key)
            .context("Unknown setting")?;
        match field.kind {
            ControlKind::Toggle => {
                ensure!(value.is_boolean(), "Expected a boolean for {}", field.name)
            }
            ControlKind::Number { min, max, .. } => {
                let n = value.as_f64().context("Expected a number")?;
                ensure!(
                    (min..=max).contains(&n),
                    "Value must be within {min} to {max}"
                );
            }
        }
        fresh.document["data"][key] = value;
        crate::profile::atomic_write(
            &dir.join("config.json"),
            &serde_json::to_vec_pretty(&fresh.document)?,
        )?;
        Ok(fresh)
    }
}
