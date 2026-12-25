use serde_json::Value;
use std::{collections::BTreeMap, path::Path};

pub type Flags = BTreeMap<&'static str, Flag>;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Flag {
    On,
    Off,
    Unknown,
}

impl Flag {
    pub fn effective(self, loaded: bool) -> bool {
        loaded && self != Self::Off
    }
}
// Only include known feature switches. A command-only tool or a module
// with separate modes has no single saved on/off value.
const IDS: &[&str] = &[
    "afker",
    "anti-bodyblock",
    "pinger.js",
    "auto-banker",
    "auto-boss-cards",
    "auto-cutscene",
    "auto-ice-lances",
    "auto-pet",
    "auto-pot",
    "auto-vanguard",
    "auto-wine",
    "true-everful-nostrum",
    "barsetrum.js",
    "broker-watcher",
    "justspamf",
    "lotus-cycle",
    "macro-maker",
    "ngsp_100",
    "no-more-motes",
    "ping-remover-legacy",
    "resistance-tracker",
    "salt-remover",
    "sorc-arcane-pulse-charge",
    "sorc-fusion-counter",
    "achievement-tracker",
    "party-deaths-notifier",
    "warrior-scythe-counter",
    "emulator-swapper",
    "tcc",
    "tera-guide",
    "translate-chat",
    "translate-chat-ai",
];

use anyhow::{ensure, Context, Result};
fn path(dir: &Path, id: &str) -> std::path::PathBuf {
    dir.join(id).join(match id {
        "broker-watcher" | "no-more-motes" => "settings.json",
        crate::party_deaths::ID => "settings/settings.json",
        _ => "config.json",
    })
}
/// These mods gate their behavior on the shared setting itself. Keep
/// their commands registered even when the user turns the effect off.
pub fn live_switch(id: &str) -> bool {
    matches!(id, "tera-guide" | "afker" | "auto-banker" | "auto-cutscene" | "auto-ice-lances"
        | "auto-pet" | "auto-vanguard" | "auto-wine" | "true-everful-nostrum" | "justspamf" | "no-more-motes"
        | "salt-remover" | "sorc-arcane-pulse-charge" | "sorc-fusion-counter"
        | "achievement-tracker" | "party-deaths-notifier" | "emulator-swapper" | "translate-chat" | "translate-chat-ai"
        | "warrior-scythe-counter")
}
pub(super) fn key(id: &str) -> &'static str {
    if id == "auto-cutscene" {
        "enable"
    } else {
        "enabled"
    }
}
fn parse(raw: &[u8]) -> Result<Value> {
    Ok(serde_json::from_slice(
        raw.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(raw),
    )?)
}
fn decode(id: &str, raw: &[u8]) -> Option<bool> {
    let doc = parse(raw).ok()?;
    let data = doc.get("data").unwrap_or(&doc);
    if let Some(keys) = mode_keys(id) {
        return keys.iter().filter_map(|key| data[*key].as_bool()).reduce(|a, b| a || b);
    }
    data.get(key(id))?.as_bool()
}
fn load(file: &Path, id: &str) -> std::io::Result<Vec<u8>> {
    match std::fs::read(file) {
        Err(e) if matches!(id, "anti-bodyblock" | "pinger.js" | "true-everful-nostrum") && e.kind() == std::io::ErrorKind::NotFound => {
            Ok(br#"{"enabled":true}"#.to_vec())
        }
        Err(e) if id == "barsetrum.js" && e.kind() == std::io::ErrorKind::NotFound => {
            Ok(br#"{"enabled":false}"#.to_vec())
        }
        Err(e) if id == crate::party_deaths::ID && e.kind() == std::io::ErrorKind::NotFound => {
            Ok(crate::party_deaths::SETTINGS.into())
        }
        Err(e) if id == crate::scythe_counter::ID && e.kind() == std::io::ErrorKind::NotFound => {
            Ok(crate::scythe_counter::SETTINGS.into())
        }
        Err(e) if id == crate::auto_ice_lances::ID && e.kind() == std::io::ErrorKind::NotFound => {
            Ok(crate::auto_ice_lances::SETTINGS.into())
        }
        Err(e) if id == crate::sorc_fusion_counter::ID && e.kind() == std::io::ErrorKind::NotFound => {
            Ok(crate::sorc_fusion_counter::SETTINGS.into())
        }
        Err(e) if id == crate::emulator_swapper::ID && e.kind() == std::io::ErrorKind::NotFound => {
            Ok(crate::emulator_swapper::SETTINGS.into())
        }
        Err(e) if id == crate::tcc::ID && e.kind() == std::io::ErrorKind::NotFound => {
            Ok(crate::tcc::SETTINGS.into())
        }
        Err(e) if id == crate::achievements::ID && e.kind() == std::io::ErrorKind::NotFound => {
            Ok(serde_json::to_vec(&crate::achievements::settings_file())?)
        }
        result => result,
    }
}
pub(crate) fn setting(dir: &Path, id: &str) -> Option<bool> {
    load(&path(dir, id), id)
        .ok()
        .and_then(|raw| decode(id, &raw))
}
fn mode_keys(id: &str) -> Option<&'static [&'static str]> {
    match id {
        "auto-loot" => Some(&["enable", "enableAuto"]),
        "instant-everything" => Some(&["enchant", "upgrade", "soulbind", "merge", "dismantle"]),
        _ => None,
    }
}
pub fn read(dir: &Path) -> Flags {
    IDS.iter().chain(["auto-loot", "instant-everything"].iter())
        .map(|&id| {
            let flag = match setting(dir, id) {
                Some(true) => Flag::On,
                Some(false) => Flag::Off,
                None => Flag::Unknown,
            };
            (id, flag)
        })
        .collect()
}

// Only change the selected mod. Dependency loading must not opt the user
// into a different mod's automatic behavior.
pub(crate) fn commit(
    root: &Path,
    profile: &crate::profile::Profile,
    id: &str,
    on: bool,
) -> Result<()> {
    let save_profile = || crate::desktop::write_json(&root.join("profile.json"), profile);
    let modes = mode_keys(id);
    // Preserve individual modes when unloading. If every mode was disabled
    // by command, the master switch can turn them back on.
    if !IDS.contains(&id) && !(on && modes.is_some()) {
        return save_profile();
    }
    let file = path(&root.join("modules"), id);
    let raw = load(&file, id).with_context(|| format!("Read {}", file.display()))?;
    let mut doc = parse(&raw).with_context(|| format!("Invalid {}", file.display()))?;
    let data = if doc.get("data").is_some() {
        &mut doc["data"]
    } else {
        &mut doc
    };
    if let Some(keys) = modes {
        if keys.iter().any(|k| data[*k] == true) {
            return save_profile();
        }
        for &key in keys {
            ensure!(data[key].is_boolean(), "Invalid {key} in {}", file.display());
            data[key] = Value::Bool(true);
        }
    } else {
        ensure!(
            data[key(id)].is_boolean(),
            "Missing or invalid {} in {}",
            key(id),
            file.display()
        );
        data[key(id)] = Value::Bool(on);
    }
    if id == "lotus-cycle" {
        data["startOnLogin"] = Value::Bool(on);
    }
    crate::desktop::write_json(&file, &doc)?;
    if let Err(error) = save_profile() {
        crate::desktop::write_bytes(&file, &raw).with_context(|| {
            format!(
                "Profile save failed ({error:#}) and could not restore {}",
                file.display()
            )
        })?;
        return Err(error);
    }
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    /// A new installation, as the release puts it together.
    fn fresh_install(root: &Path) {
        fn copy(from: &Path, to: &Path) {
            std::fs::create_dir_all(to).unwrap();
            for entry in std::fs::read_dir(from).unwrap().flatten() {
                let (from, target) = (entry.path(), to.join(entry.file_name()));
                // Only settings matter here, not the data that the mods read.
                if from.is_dir() { copy(&from, &target) } else if from.extension().is_some_and(|kind| kind == "json") { std::fs::copy(from, target).unwrap(); }
            }
        }
        let release = Path::new(env!("CARGO_MANIFEST_DIR")).join("../release");
        copy(&release.join("defaults"), root);
        copy(&release.join("modules"), &root.join("modules"));
    }
    #[test]
    fn true_everful_nostrums_original_folder_has_no_settings_file_and_counts_as_on() {
        let (mods, id) = (tempfile::tempdir().unwrap(), crate::everful_nostrum::ID);
        assert_eq!(setting(mods.path(), id), Some(true));
        std::fs::create_dir(mods.path().join(id)).unwrap();
        std::fs::write(mods.path().join(id).join("config.json"), r#"{"enabled":false}"#).unwrap();
        assert_eq!(setting(mods.path(), id), Some(false));
    }
    #[test]
    fn only_core_mods_are_on_at_first_and_each_other_one_can_be_turned_on() {
        use crate::{frontend::Controller, profile::{is_core, Profile}};
        let temp = tempfile::tempdir().unwrap();
        fresh_install(temp.path());
        let root = temp.path();
        let ui = Controller::open(root).unwrap();

        let fresh = Profile::load(root).unwrap();
        fresh.ensure_startable().unwrap();
        assert!(!fresh.camera_enabled);
        assert!(fresh.modules.iter().all(|m| m.enabled == (is_core(&m.id) && m.is_ported())));
        assert_eq!(ui.read_dynamic_day().unwrap()["enabled"], false);
        for module in &fresh.modules {
            let id = module.id.as_str();
            if is_core(id) { continue; }
            let temp = tempfile::tempdir().unwrap();
            fresh_install(temp.path());
            let root = temp.path();
            let mut ui = Controller::open(root).unwrap();
            ui.set_module_enabled(id, true).unwrap_or_else(|error| panic!("{id}: {error:#}"));
            let now = Profile::load(root).unwrap();
            now.ensure_startable().unwrap();
            // It is on, with what it needs, and nothing else.
            let mut needed = vec![id.to_owned()];
            let mut at = 0;
            while at < needed.len() {
                let more = fresh.modules.iter().find(|m| m.id == needed[at]).unwrap().dependencies.clone();
                needed.extend(more.into_iter().filter(|need| !needed.contains(need)).collect::<Vec<_>>());
                at += 1;
            }
            for m in &now.modules {
                assert_eq!(m.enabled, is_core(&m.id) && m.is_ported() || needed.contains(&m.id), "{} after turning on {id}", m.id);
            }
            let flag = read(&root.join("modules")).get(id).copied();
            assert!(flag.is_none_or(|flag| flag.effective(true)), "{id} still shows as off");
            ui.set_module_enabled(id, false).unwrap_or_else(|error| panic!("{id} off: {error:#}"));
        }
    }
    #[test]
    fn packaged_switches_round_trip() {
        use crate::{frontend::Controller, profile::Profile};
        let release = Path::new(env!("CARGO_MANIFEST_DIR")).join("../release");
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let dir = root.join("modules");
        for file in [
            "profile.json",
            "camera-control.json",
            "module-catalog.json",
            "desktop-ui.json",
        ] {
            std::fs::copy(release.join("defaults").join(file), root.join(file)).unwrap();
        }
        for &id in IDS {
            let file = path(&dir, id);
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            if !matches!(id, "barsetrum.js" | "anti-bodyblock" | "pinger.js") {
                std::fs::copy(path(&release.join("modules"), id), file).unwrap();
            }
        }
        #[cfg(not(feature = "shinra-preview"))]
        {
            // The release ships with the meter, but the standalone library can omit it.
            let mut profile = Profile::load(root).unwrap();
            profile
                .modules
                .iter_mut()
                .find(|m| m.id == "shinra-meter-asura")
                .unwrap()
                .enabled = false;
            crate::desktop::write_json(&root.join("profile.json"), &profile).unwrap();
        }
        let original = std::fs::read(root.join("profile.json")).unwrap();
        for &id in IDS {
            std::fs::write(root.join("profile.json"), &original).unwrap();
            let mut ui = Controller::open(root).unwrap();
            if id == "ngsp_100" {
                // Only one of the two is on at a time.
                for (emulator, other) in [("ping-remover-legacy", id), (id, "ping-remover-legacy")] {
                    ui.set_module_enabled(emulator, true).unwrap();
                    let on = |id: &str| Profile::load(root).unwrap().modules.iter().any(|m| m.id == id && m.enabled);
                    assert!(on(emulator) && !on(other));
                }
                ui.set_module_enabled(id, false).unwrap();
            }
            let file = path(&dir, id);
            let mut expected = parse(&load(&file, id).unwrap()).unwrap();
            for on in [true, false, true] {
                ui.set_module_enabled(id, on).unwrap();
                let profile = Profile::load(root).unwrap();
                assert_eq!(
                    profile.modules.iter().find(|m| m.id == id).unwrap().enabled,
                    on || live_switch(id),
                    "{id}"
                );
                assert_eq!(setting(&dir, id), Some(on), "{id}");
                let loaded = profile.modules.iter().find(|m| m.id == id).unwrap().enabled;
                assert_eq!(read(&dir)[id].effective(loaded), on, "{id} after reopen");
                if expected.get("data").is_some() {
                    expected["data"][key(id)] = Value::Bool(on);
                } else {
                    expected[key(id)] = Value::Bool(on);
                }
                if id == "lotus-cycle" {
                    expected["startOnLogin"] = Value::Bool(on);
                }
                assert_eq!(
                    parse(&std::fs::read(&file).unwrap()).unwrap(),
                    expected,
                    "{id}"
                );
            }
        }
        let mut ui = Controller::open(root).unwrap();
        let file = path(&dir, "lotus-cycle");
        std::fs::write(&file, b"invalid").unwrap();
        let before = std::fs::read(root.join("profile.json")).unwrap();
        assert!(ui.set_module_enabled("lotus-cycle", false).is_err());
        assert_eq!(std::fs::read(&file).unwrap(), b"invalid");
        assert_eq!(std::fs::read(root.join("profile.json")).unwrap(), before);
    }
    #[test]
    fn failed_profile_save_restores_feature() {
        let root = tempfile::tempdir().unwrap();
        let profile = crate::profile::Profile::load(
            &Path::new(env!("CARGO_MANIFEST_DIR")).join("../release/defaults"),
        )
        .unwrap();
        let file = path(&root.path().join("modules"), "lotus-cycle");
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::create_dir(root.path().join("profile.json")).unwrap();
        let original = br#"{"enabled": false, "custom":42}"#;
        std::fs::write(&file, original).unwrap();
        assert!(commit(root.path(), &profile, "lotus-cycle", true).is_err());
        assert_eq!(std::fs::read(file).unwrap(), original);
    }
    #[test]
    fn saved_switches() {
        assert_eq!(
            decode(
                "lotus-cycle",
                br#"{"enabled":false,"fastTransition":{"enabled":true}}"#
            ),
            Some(false)
        );
        assert_eq!(
            decode("auto-pet", br#"{"version":2,"data":{"enabled":true}}"#),
            Some(true)
        );
        assert_eq!(decode("auto-cutscene", br#"{"enable":true}"#), Some(true));
        assert_eq!(decode("auto-loot", br#"{"enable":false,"enableAuto":true}"#), Some(true));
        assert_eq!(decode("auto-loot", br#"{"enable":false,"enableAuto":false}"#), Some(false));
        assert_eq!(decode("instant-everything", br#"{"data":{"enchant":false,"merge":true}}"#), Some(true));
        assert_eq!(decode("auto-pot", b"{}"), None);
        assert_eq!(decode("auto-pot", b"invalid"), None);
    }
}
