//! Native settings envelopes; unknown keys and original filenames survive.
use anyhow::{ensure, Context, Result};
use serde_json::{json, Value};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Mutex,
    },
};
/// A setting of Pinger.
const PINGER_AFTER_BOSS: &str = "reportAfterBoss";

pub struct Bank {
    this: std::sync::Weak<Bank>,
    root: PathBuf,
    /// The pages and windows of downloaded mods.
    pub desks: toolbox_plugin::desk::Desks,
    numbers: Mutex<std::collections::HashMap<String, Arc<AtomicU64>>>,
    stores: Mutex<std::collections::HashMap<String, Arc<Settings>>>,
    open_window: Mutex<Option<String>>,
    window_wake: Mutex<Option<crate::transport::Wake>>,
    sessions: Mutex<Vec<std::sync::Weak<crate::ports::Manager>>>,
    mod_config_revisions: Mutex<std::collections::HashMap<String, u64>>,
    mod_config_seq: AtomicU64,
    reload_requests: Mutex<std::collections::HashMap<String, u64>>,
    reload_seq: AtomicU64,
    wakers: Mutex<Vec<std::sync::Weak<Mutex<Option<crate::transport::Wake>>>>>,
    /// What Emulator Swapper turned on last.
    emulator: Mutex<Option<&'static str>>,
}
impl Bank {
    pub fn new(root: &Path) -> Arc<Self> {
        Arc::new_cyclic(|this| Self {
            this: this.clone(),
            desks: Default::default(),
            numbers: Default::default(),
            root: root.to_owned(),
            stores: Mutex::new(std::collections::HashMap::new()),
            open_window: Mutex::new(None),
            window_wake: Mutex::new(None),
            sessions: Mutex::new(Vec::new()),
            mod_config_revisions: Mutex::new(std::collections::HashMap::new()),
            mod_config_seq: AtomicU64::new(0),
            reload_requests: Mutex::new(std::collections::HashMap::new()),
            reload_seq: AtomicU64::new(0),
            wakers: Mutex::new(Vec::new()),
            emulator: Mutex::new(None),
        })
    }
    pub(crate) fn track_session(&self, manager: &Arc<crate::ports::Manager>) {
        let mut sessions = self.sessions.lock().unwrap();
        sessions.retain(|session| session.strong_count() > 0);
        sessions.push(Arc::downgrade(manager));
    }
    // A temporary unload affects this session only. Never rewrite the startup
    // profile when a connection ends or a dependency is reloaded.
    pub(crate) fn active_modules(&self) -> Option<std::collections::BTreeSet<String>> {
        let sessions: Vec<_> = self.sessions.lock().unwrap().iter()
            .filter_map(std::sync::Weak::upgrade).collect();
        (!sessions.is_empty()).then(|| sessions.iter().flat_map(|m| m.active()).collect())
    }
    pub(crate) fn emulator(&self) -> Option<&'static str> {
        *self.emulator.lock().unwrap()
    }
    /// Returns whether it was another one before.
    pub(crate) fn set_emulator(&self, id: &'static str) -> bool {
        self.emulator.lock().unwrap().replace(id) != Some(id)
    }
    pub fn get(&self, id: &str) -> Result<Arc<Settings>> {
        let mut stores = self.stores.lock().unwrap();
        if let Some(settings) = stores.get(id) {
            return Ok(settings.clone());
        }
        let settings = Settings::load(&crate::desktop::settings_path(&self.root, id)?, id)?;
        stores.insert(id.into(), settings.clone());
        Ok(settings)
    }
    pub fn update_dynamic_day(&self, changes: serde_json::Map<String, Value>) -> Result<()> {
        crate::dynamic_day::update(self, changes)
    }
    pub fn request_dynamic_day_roll(&self) -> Result<()> {
        crate::dynamic_day::request_roll(self)
    }
    pub fn dynamic_day_random_active(&self) -> bool {
        crate::dynamic_day::random_active(self)
    }

    pub fn bump_mod_config(&self, id: &str) {
        let key = id.to_ascii_lowercase();
        {
            let mut revs = self.mod_config_revisions.lock().unwrap();
            let entry = revs.entry(key).or_insert(0);
            *entry = entry.wrapping_add(1);
        }
        self.mod_config_seq.fetch_add(1, Ordering::Release);
        self.wake_all();
    }

    pub fn mod_config_revision(&self, id: &str) -> u64 {
        // Asked around every packet, almost always with a lowercase name.
        let key = if id.bytes().any(|byte| byte.is_ascii_uppercase()) {
            std::borrow::Cow::Owned(id.to_ascii_lowercase())
        } else {
            std::borrow::Cow::Borrowed(id)
        };
        self.mod_config_revisions
            .lock()
            .unwrap()
            .get(&*key)
            .copied()
            .unwrap_or(0)
    }

    pub(crate) fn mod_config_seq(&self) -> u64 {
        self.mod_config_seq.load(Ordering::Acquire)
    }

    pub fn request_reload(&self, id: &str) {
        let key = id.to_ascii_lowercase();
        {
            let mut reqs = self.reload_requests.lock().unwrap();
            let entry = reqs.entry(key).or_insert(0);
            *entry = entry.wrapping_add(1);
        }
        self.reload_seq.fetch_add(1, Ordering::Release);
        self.wake_all();
    }

    #[cfg(test)]
    pub(crate) fn reload_revision(&self, id: &str) -> u64 {
        let key = id.to_ascii_lowercase();
        self.reload_requests
            .lock()
            .unwrap()
            .get(&key)
            .copied()
            .unwrap_or(0)
    }

    pub(crate) fn reload_seq(&self) -> u64 {
        self.reload_seq.load(Ordering::Acquire)
    }

    pub(crate) fn reload_revisions_snapshot(&self) -> std::collections::HashMap<String, u64> {
        self.reload_requests.lock().unwrap().clone()
    }

    pub fn register_waker(&self, slot: &crate::transport::WakeSlot) {
        let weak = Arc::downgrade(slot);
        let mut wakers = self.wakers.lock().unwrap();
        wakers.retain(|existing| existing.strong_count() > 0);
        if !wakers.iter().any(|existing| existing.ptr_eq(&weak)) {
            wakers.push(weak);
        }
    }

    pub fn wake_all(&self) {
        let callbacks: Vec<crate::transport::Wake> = {
            let mut wakers = self.wakers.lock().unwrap();
            let mut live = Vec::new();
            wakers.retain(|weak| match weak.upgrade() {
                Some(slot) => {
                    if let Some(wake) = slot.lock().unwrap().as_ref() {
                        live.push(wake.clone());
                    }
                    true
                }
                None => false,
            });
            live
        };
        for wake in callbacks {
            wake();
        }
    }

    pub fn request_macro_config_reload(&self) {
        self.bump_mod_config("macro-maker");
    }

    /// What the Fps Utils page can show about each running game.
    pub fn fps_games(&self) -> Vec<crate::fps::menu::Game> {
        let games = crate::fps::menu::games(&self.desks);
        if !games.is_empty() {
            self.wake_all();
        }
        games
    }
    pub fn fps_command(&self, game: u64, command: &[&str]) -> Result<()> {
        crate::fps::menu::send(&self.desks, game, command.iter().map(|part| (*part).to_owned()).collect())?;
        self.wake_all();
        Ok(())
    }

    /// A desk between a running mod and its page or window. It is there as long as the mod keeps it.
    pub(crate) fn open_desk(&self, id: &str, game: u64) -> Arc<dyn toolbox_plugin::api::Desk> {
        let bank = self.this.clone();
        let wake = move || {
            if let Some(bank) = bank.upgrade() {
                bank.wake_all();
            }
        };
        let desk = toolbox_plugin::desk::Desk::new(id, game, Arc::new(wake));
        self.desks.add(&desk);
        desk.seat()
    }
    /// A number that a mod shares with its page, 0 at first. It isn't saved.
    pub(crate) fn number(&self, name: &str) -> Arc<AtomicU64> {
        self.numbers.lock().unwrap().entry(name.to_owned()).or_default().clone()
    }
    pub(crate) fn request_window(&self, id: &str) {
        *self.open_window.lock().unwrap() = Some(id.to_owned());
        self.wake_windows();
    }
    /// Lets the app look again at which windows should be open.
    pub(crate) fn wake_windows(&self) {
        if let Some(wake) = self.window_wake.lock().unwrap().as_ref() {
            wake();
        }
    }
    /// Whether an app is listening that can open windows.
    pub(crate) fn has_windows(&self) -> bool {
        self.window_wake.lock().unwrap().is_some()
    }
    pub fn on_window_request(&self, wake: crate::transport::Wake) {
        *self.window_wake.lock().unwrap() = Some(wake);
    }
    pub fn take_window_request(&self) -> Option<String> {
        self.open_window.lock().unwrap().take()
    }
}

pub use toolbox_plugin::settings::truthy;
struct SettingsInner {
    document: Value,
    data_shared: Arc<Value>,
}
pub struct Settings {
    path: PathBuf,
    inner: Mutex<SettingsInner>,
    envelope: bool,
    revision: AtomicU64,
    /// One save at a time, without holding up the mods that read `inner`.
    saving: Mutex<()>,
}
impl Settings {
    pub fn load(path: &Path, id: &str) -> Result<Arc<Self>> {
        let saved = match fs::read(path) {
            Ok(bytes) => Some(
                serde_json::from_slice::<Value>(&bytes)
                    .with_context(|| format!("Reading {}", path.display()))?,
            ),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
            Err(error) => return Err(error.into()),
        };
        let (version, defaults) = match id {
            "command" => (
                Some(3.0),
                json!({"silent_mode":false,"login_message":true,"private_channel_name":"Toolbox","public_enable":true,"hide_module_names":false}),
            ),
            "anti-bodyblock" => (None, json!({"enabled":true})),
            "pinger.js" => (None, json!({"enabled":true, PINGER_AFTER_BOSS:false})),
            "barsetrum.js" => (None, json!({"enabled":false})),
            "afker" => (Some(81.3), json!({"enabled":true,"logs":false})),
            "auto-wine" => (Some(1.0), json!({"enabled":true})),
            crate::aacoin::ID => (Some(1.0), crate::aacoin::defaults()),
            crate::auto_ice_lances::ID => (Some(1.0), crate::auto_ice_lances::defaults()),
            crate::sorc_arcane_pulse_charge::ID => {
                (Some(1.0), crate::sorc_arcane_pulse_charge::defaults())
            }
            crate::sorc_fusion_counter::ID => (Some(1.0), crate::sorc_fusion_counter::defaults()),
            "true-everful-nostrum" => (Some(3.0), crate::everful_nostrum::defaults()),
            "ngsp_100" => (None, crate::mods::ngsp::defaults()),
            "auto-boss-cards" => (Some(3.0), crate::auto_boss_cards::defaults()),
            "resistance-tracker" => (Some(3.0), crate::resistance_tracker::defaults()),
            "tera-guide" => (Some(1.19), crate::guide::defaults()),
            "no-more-motes" => (Some(1.0), json!({"enabled":true,"mysticMode":false})),
            "justspamf" => (Some(4.0), json!({"enabled":true})),
            "fps-utils" => (Some(19.0), crate::fps::settings::defaults()),
            "translate-chat" => (
                Some(2.0),
                json!({"enabled":true,"sourceLang":"auto","targetLang":"en","sendMode":false,"sendLang":"en"}),
            ),
            crate::translate_ai::ID => (Some(crate::translate_ai::options::VERSION), crate::translate_ai::options::defaults()),
            "dynamic-day" => (Some(3.0), crate::dynamic_day::defaults()),
            crate::camera_control::ID => {
                (Some(crate::camera_control::VERSION), crate::camera_control::defaults())
            }
            "auto-loot" => (
                None,
                json!({"enable":true,"enableAuto":true,"interval":30,"throttleMax":45,"scanInterval":60,"radius":180,"blacklist":[]}),
            ),
            "instant-everything" => (
                Some(1.0),
                json!({"enchant":true,"upgrade":true,"soulbind":true,"merge":true,"dismantle":true}),
            ),
            "auto-vanguard" => (Some(4.0), json!({"enabled":true,"exclude":{}})),
            "auto-banker" => (
                Some(3.0),
                json!({"enabled":true,"blacklist":{},"delay":150}),
            ),
            "auto-pet" => (
                Some(2.0),
                json!({"enabled":true,"petFood":[{"id":206049,"name":"Puppy Figurine","cd":2},{"id":206050,"name":"Piglet Figurine","cd":2},{"id":206051,"name":"Popori Figurine","cd":2}],"feedWhenBelow":90,"servantsList":{},"characters":{}}),
            ),
            "auto-cutscene" => (None, json!({"enable":true})),
            "salt-remover" => (None, json!({"enabled":true})),
            "achievement-tracker" => (Some(1.0), crate::achievements::defaults()),
            "party-deaths-notifier" => (Some(1.0), crate::party_deaths::defaults()),
            crate::scythe_counter::ID => (Some(1.0), crate::scythe_counter::defaults()),
            crate::edge_ui::ID => (Some(3.0), crate::edge_ui::defaults()),
            crate::preset_switch::ID => {
                (Some(crate::preset_switch::options::VERSION), crate::preset_switch::options::defaults())
            }
            crate::emulator_swapper::ID => (None, crate::emulator_swapper::defaults()),
            crate::tcc::ID => (None, serde_json::from_str(crate::tcc::SETTINGS)?),
            "broker-watcher" => (None, crate::broker_watcher::defaults()),
            _ => anyhow::bail!("No native settings schema for {id}"),
        };
        let mut document = if let Some(mut saved) = saved {
            ensure!(saved.is_object(), "Settings must be an object");
            if let Some(target) = version {
                if let Some(previous) = saved.get("version") {
                    if id == "resistance-tracker" && previous.is_null() {
                        saved["data"] = defaults.clone();
                        saved["version"] = json!(target);
                        saved
                    } else {
                        let previous = previous.as_f64().context("Invalid settings version")?;
                        ensure!(previous <= target, "Unsupported newer settings version");
                        ensure!(saved["data"].is_object(), "Settings data must be an object");
                        if previous != target {
                            match id {
                                "fps-utils" => {
                                    saved["data"] = crate::fps::settings::migrate(
                                        previous,
                                        target,
                                        saved["data"].take(),
                                    )?;
                                }
                                "translate-chat" => {
                                    if previous < 2.0 {
                                        saved["data"]["sendMode"] = json!(false);
                                        saved["data"]["sendLang"] = json!("en");
                                    }
                                }
                                crate::translate_ai::ID => {
                                    saved["data"] = crate::translate_ai::options::migrate_settings(previous, saved["data"].take());
                                }
                                "dynamic-day" => {
                                    if previous < 2.0 {
                                        saved["data"]["staticTime"] = json!("night");
                                    }
                                    if previous < 3.0 {
                                        saved["data"]["useWeather"] = json!(true);
                                    }
                                }
                                "auto-wine" => {
                                    // The JS migrator defaults to enabled except explicit false.
                                    // Retain unknown user fields in the native envelope.
                                    saved["data"]["enabled"] =
                                        json!(saved["data"]["enabled"] != false);
                                }
                                "true-everful-nostrum" => {
                                    for (key, added) in [("dungeon_only", 2.0), ("civil_unrest", 3.0)] {
                                        if previous < added {
                                            saved["data"][key] = json!(false);
                                        }
                                    }
                                    for key in ["multi_nostrum", "canephora"] {
                                        if saved["data"].get(key).is_none() {
                                            saved["data"][key] = defaults[key].clone();
                                        }
                                    }
                                }
                                "tera-guide" => {
                                    saved["data"] = crate::guide::migrate_settings(
                                        previous,
                                        saved["data"].take(),
                                    )?;
                                }
                                "resistance-tracker" => {
                                    saved["data"] = crate::resistance_tracker::migrate_settings(
                                        saved["data"].take(),
                                    );
                                }
                                crate::preset_switch::ID => {
                                    saved["data"] = crate::preset_switch::options::migrate(
                                        Some(previous),
                                        saved["data"].take(),
                                    );
                                }
                                crate::camera_control::ID => {
                                    saved["data"] = crate::camera_control::migrate(previous, saved["data"].take())?;
                                }
                                "auto-pet" => saved["data"] = defaults.clone(),
                                "auto-banker" => {
                                    let previous = saved["data"].as_object().unwrap();
                                    let mut next = defaults.clone();
                                    for (key, value) in previous {
                                        if next.get(key).is_some() {
                                            next[key] = value.clone();
                                        }
                                    }
                                    saved["data"] = next;
                                }
                                "auto-vanguard" => {
                                    let data = saved["data"].as_object_mut().unwrap();
                                    for (old, new, stage) in [
                                        ("charExclusion", "exclude", 3.0),
                                        ("enable", "enabled", 4.0),
                                    ] {
                                        if previous < stage {
                                            if let Some(value) = data.remove(old) {
                                                data.insert(new.into(), value);
                                            } else {
                                                data.remove(new);
                                            }
                                        }
                                    }
                                }
                                "command" => {
                                    ensure!(
                                        previous.fract() == 0.0 && previous >= 1.0,
                                        "Unsupported command settings version"
                                    );
                                    if previous < 2.0
                                        && saved["data"]["private_channel_name"] == "Proxy"
                                    {
                                        saved["data"]["private_channel_name"] = json!("Toolbox");
                                    }
                                    if previous < 3.0 {
                                        saved["data"]["silent_mode"] = json!(false);
                                    }
                                }
                                "no-more-motes" | "justspamf" | crate::edge_ui::ID => {
                                    let old = saved["data"].as_object().unwrap();
                                    let mut next = defaults.clone();
                                    for (key, value) in old {
                                        if truthy(&next[key]) {
                                            next[key] = value.clone();
                                        }
                                    }
                                    saved["data"] = next;
                                }
                                _ => {
                                    anyhow::bail!("This mod has no older-version settings migrator")
                                }
                            }
                            saved["version"] = json!(target);
                        } else if id == "resistance-tracker" {
                            saved["data"] =
                                crate::resistance_tracker::migrate_settings(saved["data"].take());
                        } else if id == crate::translate_ai::ID {
                            saved["data"] = crate::translate_ai::options::migrate_settings(target, saved["data"].take());
                        } else if id == crate::aacoin::ID {
                            saved["data"] = crate::aacoin::migrate_settings(saved["data"].take());
                        } else if id == crate::auto_ice_lances::ID {
                            saved["data"] =
                                crate::auto_ice_lances::migrate_settings(saved["data"].take());
                        } else if id == crate::sorc_arcane_pulse_charge::ID {
                            saved["data"] =
                                crate::sorc_arcane_pulse_charge::migrate_settings(saved["data"].take());
                        } else if id == crate::sorc_fusion_counter::ID {
                            saved["data"] =
                                crate::sorc_fusion_counter::migrate_settings(saved["data"].take());
                        } else if matches!(id, "auto-boss-cards" | "achievement-tracker" | "true-everful-nostrum") {
                            if let (Some(data), Some(defaults)) =
                                (saved["data"].as_object_mut(), defaults.as_object())
                            {
                                for (key, value) in defaults {
                                    data.entry(key.clone()).or_insert_with(|| value.clone());
                                }
                            }
                        }
                        saved
                    }
                } else {
                    let mut data = defaults.clone();
                    data.as_object_mut()
                        .unwrap()
                        .extend(saved.as_object().unwrap().clone());
                    let data = match id {
                        "resistance-tracker" => crate::resistance_tracker::migrate_settings(data),
                        crate::translate_ai::ID => crate::translate_ai::options::migrate_settings(target, data),
                        crate::aacoin::ID => crate::aacoin::migrate_settings(data),
                        crate::auto_ice_lances::ID => crate::auto_ice_lances::migrate_settings(data),
                        crate::sorc_arcane_pulse_charge::ID => {
                            crate::sorc_arcane_pulse_charge::migrate_settings(data)
                        }
                        crate::sorc_fusion_counter::ID => {
                            crate::sorc_fusion_counter::migrate_settings(data)
                        }
                        _ => data,
                    };
                    json!({"version":target,"data":data})
                }
            } else {
                saved
            }
        } else if let Some(version) = version {
            json!({"version":version,"data":defaults})
        } else {
            defaults
        };
        if version.is_some() {
            ensure!(document["data"].is_object(), "Invalid native settings data");
            if id == crate::camera_control::ID {
                crate::camera_control::validate(&document["data"])?;
            }
        } else {
            ensure!(document.is_object(), "Invalid native configuration");
            if matches!(id, "anti-bodyblock" | "pinger.js" | "barsetrum.js") && document.get("enabled").is_none() {
                document["enabled"] = json!(id != "barsetrum.js");
            }
            // Files from before this setting don't have it.
            if id == "pinger.js" && !document[PINGER_AFTER_BOSS].is_boolean() {
                document[PINGER_AFTER_BOSS] = json!(false);
            }
            if id == "broker-watcher" {
                crate::broker_watcher::validate_settings_value(&document)?;
            }
            if id == crate::emulator_swapper::ID {
                if !document["enabled"].is_boolean() {
                    document["enabled"] = json!(false);
                }
                if !document["classes"].is_object() {
                    document["classes"] = json!({});
                }
            }
        }
        // Normalize only the known envelope version; keep every other field.
        if let Some(version) = version {
            document["version"] = json!(version);
        }
        let envelope = version.is_some();
        let data_shared = Arc::new(if envelope {
            document["data"].clone()
        } else {
            document.clone()
        });
        let value = Arc::new(Self {
            path: path.to_owned(),
            inner: Mutex::new(SettingsInner {
                document,
                data_shared,
            }),
            envelope,
            revision: AtomicU64::new(1),
            saving: Mutex::new(()),
        });
        #[cfg(feature = "memory-profile")]
        crate::memory_profile::register(&value);
        Ok(value)
    }
    pub fn data_shared(&self) -> Arc<Value> {
        Arc::clone(&self.inner.lock().unwrap().data_shared)
    }
    pub fn data(&self) -> Value {
        (*self.data_shared()).clone()
    }
    pub fn revision(&self) -> u64 {
        self.revision.load(Ordering::Acquire)
    }
    pub fn enabled(&self, key: &str) -> bool {
        let inner = self.inner.lock().unwrap();
        truthy(&inner.data_shared[key])
    }
    pub fn change(&self, key: &str, value: Value, save: bool) -> Result<()> {
        let mut inner = self.inner.lock().unwrap();
        if self.envelope {
            inner.document["data"][key] = value;
            inner.data_shared = Arc::new(inner.document["data"].clone());
        } else {
            inner.document[key] = value;
            inner.data_shared = Arc::new(inner.document.clone());
        }
        self.revision.fetch_add(1, Ordering::Release);
        drop(inner);
        if save {
            self.save()?;
        }
        Ok(())
    }
    pub fn toggle(&self, key: &str, save: bool) -> Result<bool> {
        let next = !self.enabled(key);
        self.change(key, json!(next), save)?;
        Ok(next)
    }
    pub fn mutate(
        &self,
        save: bool,
        callback: impl FnOnce(&mut Value) -> Result<()>,
    ) -> Result<()> {
        let mut inner = self.inner.lock().unwrap();
        let mut next = inner.document.clone();
        callback(if self.envelope {
            &mut next["data"]
        } else {
            &mut next
        })?;
        inner.data_shared = Arc::new(if self.envelope {
            next["data"].clone()
        } else {
            next.clone()
        });
        inner.document = next;
        self.revision.fetch_add(1, Ordering::Release);
        drop(inner);
        if save {
            self.save()?;
        }
        Ok(())
    }
    pub fn reload_validated(&self, validate: impl FnOnce(&Value) -> Result<()>) -> Result<()> {
        let bytes =
            fs::read(&self.path).with_context(|| format!("Reading {}", self.path.display()))?;
        let text = String::from_utf8_lossy(&bytes);
        let stripped = text.strip_prefix('\u{feff}').unwrap_or(&text);
        let document: Value = serde_json::from_str(stripped)
            .with_context(|| format!("Parsing {}", self.path.display()))?;
        ensure!(document.is_object(), "Invalid native configuration");
        let data = if self.envelope {
            ensure!(document["data"].is_object(), "Invalid native settings data");
            &document["data"]
        } else {
            &document
        };
        validate(data)?;
        let mut inner = self.inner.lock().unwrap();
        inner.data_shared = Arc::new(data.clone());
        inner.document = document;
        self.revision.fetch_add(1, Ordering::Release);
        Ok(())
    }
    pub fn save(&self) -> Result<()> {
        let _saving = self.saving.lock().unwrap();
        let bytes = serde_json::to_vec_pretty(&self.inner.lock().unwrap().document)?;
        let parent = self.path.parent().context("Missing settings parent")?;
        fs::create_dir_all(parent)?;
        let mut staged = tempfile::NamedTempFile::new_in(parent)?;
        staged.write_all(&bytes)?;
        staged.as_file().sync_all()?;
        staged
            .persist(&self.path)
            .context("Saving native mod settings")?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bank_revisions_and_wakers_fan_out_without_consuming() {
        let dir = tempfile::tempdir().unwrap();
        let bank = Bank::new(dir.path());
        let w1 = Arc::new(Mutex::new(None::<crate::transport::Wake>));
        let w2 = Arc::new(Mutex::new(None::<crate::transport::Wake>));
        let hits1 = Arc::new(AtomicU64::new(0));
        let hits2 = Arc::new(AtomicU64::new(0));
        {
            let h = hits1.clone();
            *w1.lock().unwrap() = Some(Arc::new(move || { h.fetch_add(1, Ordering::Relaxed); }));
        }
        {
            let h = hits2.clone();
            *w2.lock().unwrap() = Some(Arc::new(move || { h.fetch_add(1, Ordering::Relaxed); }));
        }
        bank.register_waker(&w1);
        bank.register_waker(&w1); // deduplicated
        bank.register_waker(&w2);
        assert_eq!(bank.mod_config_revision("ping"), 0);
        assert_eq!(bank.reload_revision("ping"), 0);
        bank.bump_mod_config("ping");
        bank.request_reload("ping");
        assert_eq!(bank.mod_config_revision("ping"), 1);
        assert_eq!(bank.mod_config_revision("PING"), 1);
        assert_eq!(bank.reload_revision("ping"), 1);
        assert_eq!(bank.mod_config_seq(), 1);
        assert_eq!(bank.reload_seq(), 1);
        assert_eq!(hits1.load(Ordering::Relaxed), 2);
        assert_eq!(hits2.load(Ordering::Relaxed), 2);
        // Dropping one waker slot cleans up safely without affecting the other.
        drop(w1);
        bank.bump_mod_config("auto-pot");
        assert_eq!(hits2.load(Ordering::Relaxed), 3);
        assert_eq!(bank.mod_config_revision("auto-pot"), 1);
    }

    #[test]
    fn emulator_swapper_settings_normalize_missing_fields() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.json");
        fs::write(&path, "{}").unwrap();
        let settings = Settings::load(&path, crate::emulator_swapper::ID).unwrap();
        assert_eq!(settings.data(), json!({"enabled": false, "classes": {}}));
    }
}

#[cfg(feature = "memory-profile")]
impl crate::memory_profile::Source for Settings {
    fn memory_stats(&self) -> Value {
        json!({"kind":"module_settings","module":self.path.parent().and_then(Path::file_name).and_then(|name|name.to_str()),
            "estimated_heap":crate::memory_profile::json_heap(&self.inner.lock().unwrap().document).json(),"scope":"settings only; opaque runtime closures are not counted"})
    }
}
