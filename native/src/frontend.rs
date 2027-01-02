//! UI-independent controller. GPUI and tests use this same engine owner.
pub use crate::auto_pot::PotionEdit;
pub use crate::broker_watcher::{
    store::{watch_rows, Row as WatchRow, WatchEdit},
};
mod macro_settings;
pub mod saved_features;
pub mod block_settings;
use crate::{
    engine::{Engine, Snapshot},
    profile::{Module, Profile},
};
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Mutex,
    },
};

#[derive(Clone, PartialEq, Serialize)]
pub struct ViewState {
    #[serde(serialize_with = "serialize_arc")]
    pub details: Arc<std::collections::BTreeMap<String, crate::desktop::ModDetails>>,
    #[serde(serialize_with = "serialize_shared_logs")]
    pub logs: Arc<[Arc<UiLog>]>,
    pub total_logs: u64,
    pub transparency: u8,
    pub theme_color: String,
    pub clean_start: bool,
    pub minimize_on_close: bool,
    pub dark_mode: bool,
    pub auto_updates_off: bool,
    pub last_change: Option<String>,
    #[serde(serialize_with = "serialize_arc")]
    pub loggers: Arc<[crate::logger::View]>,
    pub profile: PathBuf,
    pub engine: Option<Snapshot>,
    #[serde(serialize_with = "serialize_arc")]
    pub modules: Arc<[Module]>,
    /// The mods on the Get Mods page: all but the core ones.
    #[serde(serialize_with = "serialize_arc")]
    pub offers: Arc<[crate::mod_store::Offer]>,
    /// Added mods that still need their files, with the size of the download.
    #[serde(serialize_with = "serialize_arc")]
    pub incomplete: Arc<std::collections::BTreeMap<String, u64>>,
    /// Downloaded mods with a newer version. Has nothing to do with updates of the app.
    pub mod_updates: Arc<std::collections::BTreeMap<String, crate::mod_store::ModUpdate>>,
    pub startup_blocker: Option<String>,
}
#[derive(Clone, PartialEq, Eq, Serialize)]
pub struct UiLog {
    pub level: String,
    pub message: String,
    /// Local time of arrival, independent of when the launcher draws the row.
    #[serde(skip)]
    pub received_at: chrono::NaiveTime,
}
pub(crate) fn serialize_arc<T: Serialize + ?Sized, S: serde::Serializer>(
    value: &Arc<T>,
    serializer: S,
) -> std::result::Result<S::Ok, S::Error> {
    value.as_ref().serialize(serializer)
}

fn serialize_shared_logs<S>(
    logs: &Arc<[Arc<UiLog>]>,
    serializer: S,
) -> Result<S::Ok, S::Error>
where
    S: serde::Serializer,
{
    serializer.collect_seq(logs.iter().map(Arc::as_ref))
}

#[derive(Default)]
struct Logs {
    entries: std::collections::VecDeque<Arc<UiLog>>,
    published: Option<Arc<[Arc<UiLog>]>>,
    total: u64,
    version: u64,
    // Only remember messages still present in an engine snapshot. This avoids
    // replay after Clear Log without keeping every prior connection forever.
    seen: std::collections::HashMap<String, bool>,
    status: Option<String>,
}
#[derive(Clone, Default, PartialEq)]
pub struct PollToken {
    revision: u64,
    log_version: u64,
    has_engine: bool,
    engine_gen: (u64, u64, u64),
    logger_gen: u64,
    engine: Option<Snapshot>,
    loggers: Arc<[crate::logger::View]>,
}
/// Which mods My Mods lists.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ModFilter {
    Enabled,
    Disabled,
    #[default]
    #[serde(other)]
    All,
}
impl ModFilter {
    pub fn shows(self, active: bool) -> bool {
        match self {
            Self::All => true,
            Self::Enabled => active,
            Self::Disabled => !active,
        }
    }
}
/// Which mods Get Mods lists.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum StoreFilter {
    Installed,
    NotInstalled,
    #[default]
    #[serde(other)]
    All,
}
impl StoreFilter {
    pub fn shows(self, installed: bool) -> bool {
        match self {
            Self::All => true,
            Self::Installed => installed,
            Self::NotInstalled => !installed,
        }
    }
}
/// The color and transparency of the sidebar in a new install, and after Reset appearance.
/// `release/defaults/desktop-ui.json` says the same.
pub const DEFAULT_LOOK: (&str, u8) = ("#333230", 0);
#[derive(Clone, Deserialize, Serialize)]
#[serde(default)]
struct Preferences {
    transparency: u8,
    #[serde(rename = "themeColor")]
    theme_color: String,
    #[serde(rename = "cleanStart", alias = "cleanstart")]
    clean_start: bool,
    #[serde(rename = "minimizeOnClose")]
    minimize_on_close: bool,
    #[serde(rename = "darkMode")]
    dark_mode: bool,
    #[serde(rename = "turnOffAutoUpdates")]
    auto_updates_off: bool,
    #[serde(rename = "modFilter")]
    mod_filter: ModFilter,
    #[serde(rename = "storeFilter")]
    store_filter: StoreFilter,
}
impl Default for Preferences {
    fn default() -> Self {
        Self {
            theme_color: DEFAULT_LOOK.0.into(),
            transparency: DEFAULT_LOOK.1,
            clean_start: true,
            minimize_on_close: false,
            dark_mode: false,
            auto_updates_off: false,
            mod_filter: ModFilter::All,
            store_filter: StoreFilter::All,
        }
    }
}
/// What the mods with windows over the game want to show, one of each for every game.
#[derive(Default)]
pub struct ModScreens {
    pub edges: Vec<Arc<crate::edge_ui::Screen>>,
    pub presets: Vec<Arc<crate::preset_switch::Screen>>,
    pub brokers: Vec<Arc<crate::broker_checker::Screen>>,
}
impl ModScreens {
    /// The same screens as the last time, for every mod that is still running.
    pub fn of(bank: &crate::settings::Bank, root: &Path) -> Self {
        use crate::{broker_checker, edge_ui, preset_switch};
        let running = |id| {
            let settings = bank.get(id).ok();
            bank.desks.of(id).into_iter().filter_map(move |desk| Some((desk, settings.clone()?)))
        };
        Self {
            edges: running(edge_ui::ID)
                .map(|(desk, settings)| desk.page(|| edge_ui::Screen::new(desk.clone(), settings, root)))
                .collect(),
            presets: running(preset_switch::ID)
                .map(|(desk, settings)| desk.page(|| preset_switch::Screen::new(desk.clone(), settings)))
                .collect(),
            brokers: running(broker_checker::ID)
                .map(|(desk, settings)| desk.page(|| broker_checker::Screen::new(desk.clone(), settings)))
                .collect(),
        }
    }
}
fn day_on() -> serde_json::Map<String, Value> {
    [("enabled".to_owned(), Value::Bool(true))].into_iter().collect()
}
pub struct Controller {
    root: PathBuf,
    profile: Profile,
    engine: Option<Engine>,
    details: Arc<std::collections::BTreeMap<String, crate::desktop::ModDetails>>,
    // Rebuilt only on profile replacement; active UI polls share immutable metadata.
    view_modules: Arc<[Module]>,
    offers: Arc<[crate::mod_store::Offer]>,
    incomplete: Arc<std::collections::BTreeMap<String, u64>>,
    mod_updates: Arc<std::collections::BTreeMap<String, crate::mod_store::ModUpdate>>,
    logs: Mutex<Logs>,
    log_version: AtomicU64,
    preferences: Preferences,
    last_change: Option<String>,
    startup_blocker: Option<String>,
    revision: u64,
    /// (something changed, a chat command asks for a settings page)
    news: Option<(crate::transport::Wake, crate::transport::Wake)>,
    #[cfg(feature = "shinra-preview")]
    meter_cache: Mutex<Option<(Arc<crate::shinra::Preferences>, bool)>>,
    #[cfg(feature = "shinra-preview")]
    meter_prefs_seq: AtomicU64,
}
#[cfg(feature = "shinra-preview")]
pub struct MeterPollBatch {
    pub keys: Vec<(u64, crate::shinra::SessionPollKey)>,
    pub views: Option<Vec<crate::shinra::View>>,
    pub pending_inspect: Vec<String>,
    pub notifications: Vec<crate::shinra::events::Notify>,
    pub resources: Option<PathBuf>,
    pub idle_prefs: Option<(Arc<crate::shinra::Preferences>, u64)>,
}

impl Controller {
    #[cfg(feature = "shinra-preview")]
    pub fn meter_chat(&self, id: u64) -> Result<Vec<crate::shinra::chat::Message>> {
        self.engine
            .as_ref()
            .context("Start the engine first")?
            .shared
            .meter
            .chat(id)
    }
    #[cfg(feature = "shinra-preview")]
    pub fn meter_chat_if_changed(
        &self, id: u64, previous: (usize, Option<u64>),
    ) -> Result<Option<Vec<crate::shinra::chat::Message>>> {
        self.engine.as_ref().context("Start the engine first")?
            .shared.meter.chat_if_changed(id, Some(previous))
    }
    #[cfg(feature = "shinra-preview")]
    pub fn prepare_meter_uploads(&self, id: u64) -> Result<Vec<crate::shinra::UploadTask>> {
        self.engine
            .as_ref()
            .context("Start the engine first")?
            .shared
            .meter
            .prepare_uploads(id)
    }
    #[cfg(feature = "shinra-preview")]
    pub fn prepare_meter_glyph_uploads(
        &self,
        id: u64,
    ) -> Result<Vec<crate::shinra::GlyphUploadTask>> {
        self.engine
            .as_ref()
            .context("Start the engine first")?
            .shared
            .meter
            .prepare_glyph_uploads(id)
    }
    #[cfg(feature = "shinra-preview")]
    pub fn meter_rules(&self, class: u8) -> Result<crate::shinra::events::Rules> {
        anyhow::ensure!(class <= 13, "Unknown class");
        let file = self.meter_resources().join("config/events").join(format!(
            "events-{}.xml",
            crate::shinra::presentation::class_name(class).to_ascii_lowercase()
        ));
        if !file.exists() {
            return Ok(crate::shinra::events::Rules { rules: Vec::new() });
        }
        crate::shinra::events::Rules::parse(&std::fs::read_to_string(file)?)
    }
    #[cfg(feature = "shinra-preview")]
    pub fn set_meter_rules(&self, class: u8, rules: &crate::shinra::events::Rules) -> Result<()> {
        anyhow::ensure!(class <= 13, "Unknown class");
        let text = rules.to_xml();
        crate::shinra::events::Rules::parse(&text)?;
        let path = self.meter_resources().join("config/events").join(format!(
            "events-{}.xml",
            crate::shinra::presentation::class_name(class).to_ascii_lowercase()
        ));
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(path, text)?;
        if let Some(engine) = &self.engine {
            engine.shared.meter.reload_rules();
        }
        Ok(())
    }
    #[cfg(feature = "shinra-preview")]
    pub fn meter_resources(&self) -> PathBuf {
        self.root.join("modules/shinra-meter-asura/resources")
    }
    pub fn open(root: &Path) -> Result<Self> {
        let mut profile = Profile::load(root)?;
        let core = crate::desktop::lock(root).and_then(|_lock| crate::mod_store::keep_core(root, &mut profile));
        let details = crate::desktop::catalog(root, &profile.modules)?;
        let preferences = std::fs::read(root.join("desktop-ui.json"))
            .ok()
            .and_then(|data| serde_json::from_slice::<Preferences>(&data).ok())
            .unwrap_or_default();
        let startup_blocker = profile
            .ensure_startable()
            .err()
            .map(|error| format!("{error:#}"));
        let status = crate::mod_store::status(root, &profile);
        let controller = Self {
            root: root.to_owned(),
            view_modules: Arc::from(profile.modules.as_slice()),
            offers: status.offers.into(),
            incomplete: Arc::new(status.incomplete),
            mod_updates: Arc::new(status.updates),
            profile,
            engine: None,
            details: Arc::new(details),
            logs: Mutex::new(Logs::default()),
            log_version: AtomicU64::new(0),
            preferences,
            last_change: None,
            startup_blocker,
            revision: 1,
            news: None,
            #[cfg(feature = "shinra-preview")]
            meter_cache: Mutex::new(None),
            #[cfg(feature = "shinra-preview")]
            meter_prefs_seq: AtomicU64::new(1),
        };
        controller.note(
            "INFO",
            format!("[launcher] Profile loaded from {}", root.display()),
        );
        if let Err(error) = core {
            controller.note("ERR", format!("[mods] Couldn't turn on every core mod: {error:#}"));
        }
        Ok(controller)
    }
    pub fn fast_connect_settings(&self) -> (crate::transport::FastConnectConfig, Option<String>) {
        crate::transport::FastConnectConfig::load_or_default(&self.root.join("fast-connect.json"))
    }

    /// Save only the UI-managed fields; retain tuning settings and extension keys.
    pub fn update_fast_connect(
        &self,
        enabled: Option<bool>,
        target_ms: Option<u64>,
    ) -> Result<crate::transport::FastConnectConfig> {
        let path = self.root.join("fast-connect.json");
        let mut config: Value = match std::fs::read(&path) {
            Ok(bytes) => serde_json::from_slice(&bytes).context("Invalid Fast Connect settings file")?,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                serde_json::to_value(crate::transport::FastConnectConfig::default())?
            }
            Err(error) => return Err(error).context("Reading Fast Connect settings"),
        };
        let fields = config.as_object_mut().context("Fast Connect settings must be a JSON object")?;
        if let Some(enabled) = enabled {
            fields.insert("enabled".into(), json!(enabled));
        }
        if let Some(target_ms) = target_ms {
            fields.insert("targetRttMs".into(), json!(target_ms));
        }
        let validated: crate::transport::FastConnectConfig =
            serde_json::from_value(config.clone()).context("Invalid Fast Connect settings")?;
        crate::desktop::write_json(&path, &config)?;
        Ok(validated.sanitized())
    }

    fn touch(&mut self) {
        self.revision = self.revision.wrapping_add(1);
        self.ring();
    }
    /// Tells the window about news at once, so it does not have to keep looking.
    /// The callbacks run under locks and must not call back into the controller.
    pub fn on_news(&mut self, changed: crate::transport::Wake, page: crate::transport::Wake) {
        self.news = Some((changed, page));
    }
    fn ring(&self) {
        if let Some((changed, _)) = &self.news {
            changed();
        }
    }
    fn replace_profile(&mut self, profile: Profile) {
        self.view_modules = Arc::from(profile.modules.as_slice());
        self.profile = profile;
        self.look_at_files();
    }
    /// Which mods can be added and which lack files, for the window.
    fn look_at_files(&mut self) {
        let status = crate::mod_store::status(&self.root, &self.profile);
        self.offers = status.offers.into();
        self.incomplete = Arc::new(status.incomplete);
        self.mod_updates = Arc::new(status.updates);
    }
    fn refresh_startup_blocker(&mut self) {
        self.startup_blocker = self
            .profile
            .ensure_startable()
            .err()
            .map(|error| format!("{error:#}"));
    }
    fn sync_engine_logs(&self, snapshot: &Option<Snapshot>) -> u64 {
        let console = self
            .engine
            .as_ref()
            .map(Engine::take_console_logs)
            .unwrap_or_default();
        let mut logs = self.logs.lock().unwrap();
        if let Some(engine) = snapshot {
            sync_snapshot_logs(&mut logs, engine);
            if logs.status.as_deref() != Some(&engine.status) {
                logs.status = Some(engine.status.clone());
                push(
                    &mut logs,
                    "INFO",
                    format!(
                        "[engine] {} · {} active connection(s)",
                        engine.status, engine.active_connections
                    ),
                );
            }
        }
        for line in console {
            push_console(&mut logs, line);
        }
        let version = logs.version;
        self.log_version.store(version, Ordering::Release);
        version
    }
    fn build_view_state(
        &self,
        snapshot: Option<Snapshot>,
        loggers: Arc<[crate::logger::View]>,
    ) -> ViewState {
        let (entries, total) = {
            let mut logs = self.logs.lock().unwrap();
            if logs.published.is_none() {
                logs.published = Some(logs.entries.iter().cloned().collect());
            }
            (logs.published.as_ref().unwrap().clone(), logs.total)
        };
        ViewState {
            details: self.details.clone(),
            logs: entries,
            total_logs: total,
            transparency: self.preferences.transparency.min(100),
            theme_color: self.preferences.theme_color.clone(),
            clean_start: self.preferences.clean_start,
            minimize_on_close: self.preferences.minimize_on_close,
            dark_mode: self.preferences.dark_mode,
            auto_updates_off: self.preferences.auto_updates_off,
            last_change: self.last_change.clone(),
            loggers,
            profile: self.root.clone(),
            engine: snapshot,
            modules: self.view_modules.clone(),
            offers: self.offers.clone(),
            incomplete: self.incomplete.clone(),
            mod_updates: self.mod_updates.clone(),
            startup_blocker: self.startup_blocker.clone(),
        }
    }
    fn logger_snapshot(&self) -> Arc<[crate::logger::View]> {
        self.engine.as_ref().map(|engine| engine.shared.logger.snapshot().into()).unwrap_or_default()
    }
    /// Latest sample from the existing native pinger, not a new probe.
    pub fn display_ping_ms(&self) -> Option<u64> {
        // Pinger puts the time and the ping in one number: `mods/pinger.js`.
        let last = self.engine.as_ref()?.settings.number("pinger.js.display").load(Ordering::Acquire);
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).ok()?.as_millis() as u64;
        let fresh = now.checked_sub(last >> 20).is_some_and(|age| age < 3_000);
        (last != 0 && fresh).then_some(last & 0xF_FFFF)
    }
    pub fn snapshot(&self) -> ViewState {
        let snapshot = self.engine.as_ref().map(Engine::snapshot);
        self.sync_engine_logs(&snapshot);
        let loggers = self.logger_snapshot();
        self.build_view_state(snapshot, loggers)
    }
    pub fn snapshot_with_token(&self) -> (ViewState, PollToken) {
        let has_engine = self.engine.is_some();
        let engine_gen = self
            .engine
            .as_ref()
            .map_or((0, 0, 0), Engine::snapshot_generation);
        let logger_gen = self
            .engine
            .as_ref()
            .map_or(0, |engine| engine.shared.logger.generation());
        let snapshot = self.engine.as_ref().map(Engine::snapshot);
        let log_version = self.sync_engine_logs(&snapshot);
        let loggers = self.logger_snapshot();
        let token = PollToken {
            revision: self.revision,
            log_version,
            has_engine,
            engine_gen,
            logger_gen,
            engine: snapshot.clone(),
            loggers: loggers.clone(),
        };
        (self.build_view_state(snapshot, loggers), token)
    }
    pub fn poll_snapshot(&self, token: &mut PollToken) -> Option<ViewState> {
        let has_engine = self.engine.is_some();
        let engine_gen = self
            .engine
            .as_ref()
            .map_or((0, 0, 0), Engine::snapshot_generation);
        let logger_gen = self
            .engine
            .as_ref()
            .map_or(0, |engine| engine.shared.logger.generation());
        let has_console = self
            .engine
            .as_ref()
            .is_some_and(Engine::has_console_logs);
        let cur_log_version = self.log_version.load(Ordering::Acquire);
        if token.revision == self.revision
            && token.log_version == cur_log_version
            && token.has_engine == has_engine
            && token.engine_gen == engine_gen
            && token.logger_gen == logger_gen
            && !has_console
        {
            return None;
        }
        let engine_changed = token.has_engine != has_engine || token.engine_gen != engine_gen;
        let logger_changed = token.has_engine != has_engine || token.logger_gen != logger_gen;
        let snapshot = if engine_changed {
            self.engine.as_ref().map(Engine::snapshot)
        } else {
            token.engine.clone()
        };
        let log_version = if engine_changed || has_console {
            self.sync_engine_logs(&snapshot)
        } else {
            cur_log_version
        };
        let loggers = if logger_changed {
            self.logger_snapshot()
        } else {
            token.loggers.clone()
        };
        let same = token.revision == self.revision
            && token.log_version == log_version
            && token.engine == snapshot
            && token.loggers == loggers;
        token.has_engine = has_engine;
        token.engine_gen = engine_gen;
        token.logger_gen = logger_gen;
        if same {
            return None;
        }
        token.revision = self.revision;
        token.log_version = log_version;
        token.engine = snapshot.clone();
        token.loggers = loggers.clone();
        Some(self.build_view_state(snapshot, loggers))
    }
    #[cfg(feature = "memory-profile")]
    pub fn log_memory_stats(&self) -> Value {
        let logs = self.logs.lock().unwrap();
        json!({
            "visible_entries": logs.entries.len(),
            "visible_capacity": logs.entries.capacity(),
            "visible_string_capacity": logs.entries.iter().map(|line| line.level.capacity() + line.message.capacity()).sum::<usize>(),
            "snapshot_keys": logs.seen.len(),
            "snapshot_key_capacity": logs.seen.capacity(),
            "snapshot_string_capacity": logs.seen.keys().map(String::capacity).sum::<usize>()
        })
    }
    pub fn start(&mut self) -> Result<()> {
        anyhow::ensure!(self.engine.is_none(), "Native engine is already started");
        self.profile.ensure_startable()?;
        // The original cleanstart option clears the in-memory log on Start.
        if self.preferences.clean_start {
            self.clear_logs();
        }
        #[cfg(feature = "shinra-preview")]
        {
            let dirty_settings = self
                .meter_cache
                .lock()
                .unwrap()
                .as_ref()
                .and_then(|(settings, dirty)| dirty.then(|| settings.clone()));
            if let Some(settings) = dirty_settings {
                crate::desktop::write_json(
                    &self.root.join("modules/shinra-meter-asura/config.json"),
                    settings.as_ref(),
                )?;
            }
        }
        match Engine::start(&self.root) {
            Ok(engine) => {
                if let Some((changed, page)) = &self.news {
                    engine.on_news(changed.clone(), page.clone());
                }
                self.engine = Some(engine);
                self.touch();
                self.note(
                    "INFO",
                    "[engine] Native proxy started. Launch TERA after startup.",
                );
                Ok(())
            }
            Err(error) => Err(error),
        }
    }
    #[cfg(feature = "shinra-preview")]
    pub fn meter_poll_batch(
        &self,
        prev_keys: &[(u64, crate::shinra::SessionPollKey)],
        prev_prefs_seq: u64,
        foreground_pid: u32,
    ) -> MeterPollBatch {
        let batch = self
            .engine
            .as_ref()
            .map(|engine| engine.shared.meter.poll_batch(prev_keys, foreground_pid))
            .unwrap_or_else(|| crate::shinra::PollBatch {
                keys: Vec::new(),
                views: (!prev_keys.is_empty()).then(Vec::new),
                pending_inspect: Vec::new(),
                notifications: Vec::new(),
            });
        let resources = (!batch.notifications.is_empty()).then(|| self.meter_resources());
        let idle_prefs = if batch.keys.is_empty() {
            let seq = self.meter_prefs_seq.load(Ordering::Acquire);
            (seq != prev_prefs_seq)
                .then(|| self.meter_preferences_shared().ok().map(|p| (p, seq)))
                .flatten()
        } else {
            None
        };
        MeterPollBatch {
            keys: batch.keys,
            views: batch.views,
            pending_inspect: batch.pending_inspect,
            notifications: batch.notifications,
            resources,
            idle_prefs,
        }
    }
    #[cfg(feature = "shinra-preview")]
    pub fn meters(&self) -> Vec<crate::shinra::View> {
        self.engine
            .as_ref()
            .map(|engine| engine.shared.meter.snapshot())
            .unwrap_or_default()
    }
    #[cfg(feature = "shinra-preview")]
    pub fn meter_view(&self, id: u64) -> Option<crate::shinra::View> {
        self.engine.as_ref()?.shared.meter.snapshot_one(id)
    }
    #[cfg(feature = "shinra-preview")]
    pub fn meter_view_with_key(
        &self,
        id: u64,
    ) -> Option<(crate::shinra::View, crate::shinra::SessionPollKey, u64)> {
        let prefs_seq = self.meter_prefs_seq.load(Ordering::Acquire);
        let (view, key) = self.engine.as_ref()?.shared.meter.snapshot_one_with_key(id)?;
        Some((view, key, prefs_seq))
    }
    #[cfg(feature = "shinra-preview")]
    pub fn meter_session_poll_key(&self, id: u64) -> Option<crate::shinra::SessionPollKey> {
        self.engine.as_ref()?.shared.meter.session_poll_key(id)
    }
    #[cfg(feature = "shinra-preview")]
    pub fn meter_prefs_seq(&self) -> u64 {
        self.meter_prefs_seq.load(Ordering::Acquire)
    }
    #[cfg(feature = "shinra-preview")]
    pub fn discord_presence_seq(&self) -> u64 {
        self.engine
            .as_ref()
            .map_or(0, |engine| engine.shared.meter.presence_seq())
    }
    #[cfg(feature = "shinra-preview")]
    pub fn discord_activity(&self) -> Option<Value> {
        self.engine.as_ref()?.shared.meter.discord_activity()
    }
    #[cfg(feature = "shinra-preview")]
    pub fn meter_action(&self, id: u64, action: &str) -> Result<()> {
        self.engine
            .as_ref()
            .context("Start the engine first")?
            .shared
            .meter
            .action(id, action)
    }
    #[cfg(feature = "shinra-preview")]
    pub fn meter_preferences_shared(&self) -> Result<Arc<crate::shinra::Preferences>> {
        let mut cache = self.meter_cache.lock().unwrap();
        if let Some((settings, _)) = cache.as_ref() {
            return Ok(settings.clone());
        }
        let path = self.root.join("modules/shinra-meter-asura/config.json");
        let settings = Arc::new(if path.exists() {
            crate::shinra::Preferences::load(&path)?
        } else {
            Default::default()
        });
        *cache = Some((settings.clone(), false));
        Ok(settings)
    }
    #[cfg(feature = "shinra-preview")]
    pub fn meter_preferences_shared_with_seq(
        &self,
    ) -> Result<(Arc<crate::shinra::Preferences>, u64)> {
        let seq = self.meter_prefs_seq.load(Ordering::Acquire);
        let prefs = self.meter_preferences_shared()?;
        Ok((prefs, seq))
    }
    #[cfg(feature = "shinra-preview")]
    pub fn meter_preferences(&self) -> Result<crate::shinra::Preferences> {
        Ok((*self.meter_preferences_shared()?).clone())
    }
    #[cfg(feature = "shinra-preview")]
    pub fn meter_report_with_key(
        &self,
        id: u64,
        server: u32,
        player: u32,
    ) -> Result<(crate::shinra::report::PlayerReport, crate::shinra::SessionPollKey)> {
        self.engine
            .as_ref()
            .context("Start the engine first")?
            .shared
            .meter
            .player_report_with_key(id, server, player)
    }
    #[cfg(feature = "shinra-preview")]
    pub fn meter_encounter(&self, id: u64) -> Result<crate::shinra::report::EncounterReport> {
        self.engine
            .as_ref()
            .context("Start the engine first")?
            .shared
            .meter
            .encounter_report(id)
    }
    #[cfg(feature = "shinra-preview")]
    pub fn meter_logs(
        &self,
        id: u64,
        server: u32,
        player: u32,
        received: bool,
        offset: usize,
        limit: usize,
        mask: u8,
    ) -> Result<Vec<crate::shinra::report::LogRow>> {
        self.engine
            .as_ref()
            .context("Start the engine first")?
            .shared
            .meter
            .player_logs(id, server, player, received, offset, limit, mask)
    }
    #[cfg(feature = "shinra-preview")]
    pub fn set_meter_preferences(
        &self,
        id: u64,
        settings: crate::shinra::Preferences,
    ) -> Result<()> {
        self.update_meter_preferences(id, settings, true)
    }
    #[cfg(feature = "shinra-preview")]
    pub fn prepare_meter_export(
        &self,
        id: u64,
        kind: crate::shinra::ExportKind,
    ) -> Result<crate::shinra::ExportTask> {
        self.engine
            .as_ref()
            .context("Start the engine first")?
            .shared
            .meter
            .prepare_export(id, kind)
    }
    #[cfg(feature = "shinra-preview")]
    pub fn copy_meter(
        &self,
        id: u64,
        index: usize,
        measure: impl Fn(&str) -> f64,
    ) -> Result<crate::shinra::copy::Output> {
        self.engine
            .as_ref()
            .context("Start the engine first")?
            .shared
            .meter
            .copy(id, index, measure)
    }
    #[cfg(feature = "shinra-preview")]
    pub fn meter_history_path(&self) -> PathBuf {
        self.root.join("modules/shinra-meter-asura/history.json")
    }
    #[cfg(feature = "shinra-preview")]
    pub fn meter_history(&self) -> Result<Vec<crate::shinra::HistoryEntry>> {
        let path = self.meter_history_path();
        if !path.exists() {
            return Ok(Vec::new());
        }
        Ok(serde_json::from_slice(&std::fs::read(path)?)?)
    }
    #[cfg(feature = "shinra-preview")]
    pub fn update_meter_preferences(
        &self,
        id: u64,
        settings: crate::shinra::Preferences,
        save: bool,
    ) -> Result<()> {
        settings.validate()?;
        if save {
            crate::desktop::write_json(
                &self.root.join("modules/shinra-meter-asura/config.json"),
                &settings,
            )?;
        }
        if let Some(engine) = self
            .engine
            .as_ref()
            .filter(|engine| !engine.shared.meter.is_empty())
        {
            engine
                .shared
                .meter
                .configure_live(id, settings.clone(), save)?;
        }
        *self.meter_cache.lock().unwrap() = Some((Arc::new(settings), true));
        self.meter_prefs_seq.fetch_add(1, Ordering::Release);
        Ok(())
    }
    pub fn logger(&self, session: u64, action: &str, args: Value) -> Result<Value> {
        self.engine
            .as_ref()
            .context("Start the native engine before using Packet Logger")?
            .control(json!({"command":"logger","session":session,"action":action,"args":args}))
    }
    /// Emulator Swapper turns one emulator on and the other off while a game runs. This saves
    /// it in the mod list, so My Mods and the next start show the same.
    pub fn sync_emulator(&mut self) {
        let emulator = self.engine.as_ref().and_then(|engine| engine.settings.emulator());
        let on = |module: &Module| crate::plugins::emulators::is_on(module, emulator);
        if self.profile.modules.iter().all(|module| module.enabled == on(module)) {
            return;
        }
        let mut profile = self.profile.clone();
        for module in &mut profile.modules {
            module.enabled = on(module);
        }
        if let Err(error) = crate::desktop::write_json(&self.root.join("profile.json"), &profile) {
            self.note("ERR", format!("[mods] Saving which emulator is on: {error:#}"));
        }
        self.replace_profile(profile);
        self.last_change = None;
        self.refresh_startup_blocker();
        self.touch();
    }
    pub fn stop(&mut self) -> Result<()> {
        self.sync_emulator();
        if let Some(mut engine) = self.engine.take() {
            engine.stop();
            drop(engine);
        } else {
            return Ok(());
        }
        #[cfg(feature = "shinra-preview")]
        {
            let mut cache = self.meter_cache.lock().unwrap();
            if cache.as_ref().is_some_and(|(_, dirty)| !dirty) {
                *cache = None;
            }
        }
        self.touch();
        {
            let mut logs = self.logs.lock().unwrap();
            logs.status = None;
            logs.seen.clear();
            logs.seen.shrink_to_fit();
        }
        self.note("INFO", "[engine] Proxy stopped");
        crate::reclaim_memory();
        Ok(())
    }
    pub fn note(&self, level: &str, message: impl Into<String>) {
        let mut logs = self.logs.lock().unwrap();
        push(&mut logs, level, message.into());
        self.log_version.store(logs.version, Ordering::Release);
        drop(logs);
        self.ring();
    }
    pub fn clear_logs(&self) {
        let mut logs = self.logs.lock().unwrap();
        logs.entries.clear();
        logs.published = None;
        logs.version = logs.version.wrapping_add(1);
        self.log_version.store(logs.version, Ordering::Release);
        drop(logs);
        self.ring();
    }
    pub fn transparency(&mut self, delta: i16) -> Result<()> {
        let value = (i16::from(self.preferences.transparency) + delta).clamp(0, 100) as u8;
        self.set_appearance(&self.preferences.theme_color.clone(), value)
    }
    pub fn set_appearance(&mut self, theme_color: &str, transparency: u8) -> Result<()> {
        anyhow::ensure!(
            theme_color.len() == 7
                && theme_color.starts_with('#')
                && theme_color.as_bytes()[1..]
                    .iter()
                    .all(u8::is_ascii_hexdigit),
            "Enter a six-digit HEX color."
        );
        anyhow::ensure!(transparency <= 100, "Transparency must be 0 to 100.");
        let mut preferences = self.preferences.clone();
        preferences.theme_color = theme_color.to_ascii_uppercase();
        preferences.transparency = transparency;
        crate::desktop::write_json(&self.root.join("desktop-ui.json"), &preferences)?;
        self.preferences = preferences;
        self.touch();
        Ok(())
    }
    pub fn set_auto_updates_off(&mut self, off: bool) -> Result<()> {
        let mut preferences = self.preferences.clone();
        preferences.auto_updates_off = off;
        crate::desktop::write_json(&self.root.join("desktop-ui.json"), &preferences)?;
        self.preferences = preferences;
        self.touch();
        Ok(())
    }
    pub fn mod_filter(&self) -> ModFilter {
        self.preferences.mod_filter
    }
    pub fn set_mod_filter(&mut self, filter: ModFilter) -> Result<()> {
        if self.preferences.mod_filter == filter {
            return Ok(());
        }
        let mut preferences = self.preferences.clone();
        preferences.mod_filter = filter;
        crate::desktop::write_json(&self.root.join("desktop-ui.json"), &preferences)?;
        self.preferences = preferences;
        Ok(())
    }
    pub fn store_filter(&self) -> StoreFilter {
        self.preferences.store_filter
    }
    pub fn set_store_filter(&mut self, filter: StoreFilter) -> Result<()> {
        if self.preferences.store_filter == filter {
            return Ok(());
        }
        let mut preferences = self.preferences.clone();
        preferences.store_filter = filter;
        crate::desktop::write_json(&self.root.join("desktop-ui.json"), &preferences)?;
        self.preferences = preferences;
        Ok(())
    }
    pub fn set_clean_start(&mut self, enabled: bool) -> Result<()> {
        let mut preferences = self.preferences.clone();
        preferences.clean_start = enabled;
        crate::desktop::write_json(&self.root.join("desktop-ui.json"), &preferences)?;
        self.preferences = preferences;
        self.touch();
        Ok(())
    }
    pub fn set_minimize_on_close(&mut self, enabled: bool) -> Result<()> {
        if self.preferences.minimize_on_close == enabled {
            return Ok(());
        }
        let mut preferences = self.preferences.clone();
        preferences.minimize_on_close = enabled;
        crate::desktop::write_json(&self.root.join("desktop-ui.json"), &preferences)?;
        self.preferences = preferences;
        self.touch();
        Ok(())
    }
    pub fn set_dark_mode(&mut self, enabled: bool) -> Result<()> {
        if self.preferences.dark_mode == enabled {
            return Ok(());
        }
        let mut preferences = self.preferences.clone();
        preferences.dark_mode = enabled;
        crate::desktop::write_json(&self.root.join("desktop-ui.json"), &preferences)?;
        self.preferences = preferences;
        self.touch();
        Ok(())
    }
    /// The Macro Maker class name of the currently logged-in character, if any.
    pub fn logged_in_class(&self) -> Option<&'static str> {
        let job = self.engine.as_ref()?.shared.logged_in_job()?;
        macro_settings::class_for_job(job)
    }
    #[doc(hidden)]
    pub fn engine_shared(&self) -> Option<Arc<crate::ports::Shared>> {
        self.engine.as_ref().map(|engine| engine.shared.clone())
    }
    fn stopped(&self) -> Result<()> {
        anyhow::ensure!(
            self.engine.is_none(),
            "Stop Proxy before changing modules or their settings"
        );
        Ok(())
    }
    pub fn refresh(&mut self) -> Result<()> {
        self.stopped()?;
        self.replace_profile(Profile::load(&self.root)?);
        self.details = Arc::new(crate::desktop::catalog(&self.root, &self.profile.modules)?);
        #[cfg(feature = "shinra-preview")]
        {
            *self.meter_cache.lock().unwrap() = None;
            self.meter_prefs_seq.fetch_add(1, Ordering::Release);
        }
        self.refresh_startup_blocker();
        self.touch();
        Ok(())
    }
    /// None between connections. A mod is active if loaded in any live session.
    pub fn active_session_modules(&self) -> Option<std::collections::BTreeSet<String>> {
        self.engine.as_ref()?.settings.active_modules()
    }
    pub fn root(&self) -> &Path {
        &self.root
    }
    /// The running games' ends of the mods' own windows.
    pub fn mod_screens(&self) -> ModScreens {
        self.engine.as_ref().map(|engine| ModScreens::of(&engine.settings, &self.root)).unwrap_or_default()
    }
    pub fn module_settings_dir(&self) -> PathBuf {
        self.root.join("modules")
    }

    pub fn toggle_module(&mut self, id: &str) -> Result<()> {
        self.stopped()?;
        self.change_module(id, None)
    }
    pub fn set_module_enabled(&mut self, id: &str, on: bool) -> Result<()> {
        if let Some(engine) = &self.engine {
            if saved_features::live_switch(id) && self.profile.modules.iter().any(|m| m.id == id && m.enabled) {
                let settings = engine.settings.get(id)?;
                let key = saved_features::key(id);
                settings.change(key, serde_json::Value::Bool(on), true)?;
                engine.settings.wake_all();
                self.touch();
                return Ok(());
            }
        }
        self.change_module(id, Some(on))
    }
    fn change_module(&mut self, id: &str, requested: Option<bool>) -> Result<()> {
        self.stopped()?;
        let _lock = crate::desktop::lock(&self.root)?;
        let mut profile = Profile::load(&self.root)?;
        let loaded = profile.modules.iter().find(|m| m.id == id)
            .context("Module is not installed")?.enabled;
        let on = requested.unwrap_or_else(|| {
            let flags = saved_features::read(&self.module_settings_dir());
            !flags.get(id).map_or(loaded, |flag| flag.effective(loaded))
        });
        let before = profile.clone();
        if loaded != on && (on || !saved_features::live_switch(id)) {
            crate::desktop::toggle(&mut profile, id)?;
        } else {
            profile.ensure_startable()?;
        }
        saved_features::commit(&self.root, &profile, id, on)?;
        let name = |id: &str| self.details.get(id).map_or_else(|| id.to_owned(), |details| details.name.clone());
        // Turned off because it can't be on together with this one.
        let off: Vec<_> = before.modules.iter().zip(&profile.modules)
            .filter(|(before, now)| on && before.enabled && !now.enabled)
            .map(|(_, now)| name(&now.id))
            .collect();
        let name = name(id);
        self.replace_profile(profile);
        self.last_change = None;
        self.refresh_startup_blocker();
        self.touch();
        self.note(
            "INFO",
            format!("[mods] Updated {id}; dependency flags were preserved"),
        );
        if !off.is_empty() {
            self.note("INFO", format!("[mods] Turned off {}: it can't be on together with {name}", off.join(", ")));
        }
        Ok(())
    }
    pub fn remove_module(&mut self, id: &str) -> Result<()> {
        self.stopped()?;
        let _lock = crate::desktop::lock(&self.root)?;
        let mut profile = Profile::load(&self.root)?;
        let history = crate::desktop::remove(&self.root, &mut profile, id)?;
        crate::mod_store::removed(&self.root, &profile, id);
        self.replace_profile(profile);
        self.last_change = Some(history);
        self.refresh_startup_blocker();
        self.touch();
        self.note(
            "INFO",
            format!("[mods] Removed {id}. Its settings are kept in desktop-history"),
        );
        Ok(())
    }
    pub fn undo_remove(&mut self) -> Result<()> {
        self.stopped()?;
        let _lock = crate::desktop::lock(&self.root)?;
        let history = self.last_change.as_ref().context("No removal to undo")?;
        self.replace_profile(crate::desktop::undo_remove(&self.root, history)?);
        self.last_change = None;
        self.details = Arc::new(crate::desktop::catalog(&self.root, &self.profile.modules)?);
        self.refresh_startup_blocker();
        self.touch();
        self.note("INFO", "[mods] Restored the previous module and settings");
        Ok(())
    }
    /// The packs to download before [`Self::add_mod`], by ID.
    pub fn mod_downloads(&self, id: &str) -> Vec<String> {
        crate::mod_store::downloads_of(&self.root, &self.profile, id)
    }
    /// After a check for mod updates.
    pub fn refresh_mod_files(&mut self) {
        self.look_at_files();
        self.touch();
    }
    /// Adds a mod from this version, switched on, or puts the missing files of one in place.
    pub fn add_mod(&mut self, id: &str) -> Result<()> {
        self.stopped()?;
        let _lock = crate::desktop::lock(&self.root)?;
        let mut profile = Profile::load(&self.root)?;
        let known = profile.modules.len();
        let added = crate::mod_store::add(&self.root, &mut profile, id);
        let new = profile.modules.len() > known;
        // Also after an error: some files may be in place.
        self.replace_profile(profile);
        self.touch();
        let off = added?;
        self.details = Arc::new(crate::desktop::catalog(&self.root, &self.profile.modules)?);
        if new && id == crate::dynamic_day::ID {
            crate::dynamic_day::update_settings(&*self.dynamic_day_settings()?, day_on())?;
        }
        #[cfg(feature = "shinra-preview")]
        {
            *self.meter_cache.lock().unwrap() = None;
            self.meter_prefs_seq.fetch_add(1, Ordering::Release);
        }
        self.last_change = None;
        self.refresh_startup_blocker();
        let name = self.details.get(id).map_or(id, |detail| &detail.name);
        self.note("INFO", if let Some(why) = off {
            format!("[mods] Added {name}, but it is off: {why}")
        } else if new {
            format!("[mods] Added {name}. It is on.")
        } else {
            format!("[mods] The files for {name} are in place.")
        });
        Ok(())
    }
    /// After the files of a mod came: adds it, or puts them in place. `turn_on`: its switch was
    /// pressed before they were here.
    pub fn finish_mod(&mut self, id: &str, turn_on: bool) -> Result<()> {
        let placed = crate::mod_store::downloads(&self.root, &self.profile, id).is_empty();
        if self.engine.is_some() && placed && !turn_on && self.installed(id, id).is_ok() {
            // Started without waiting for it. It joins at the next connection.
            self.refresh_mod_files();
            return Ok(());
        }
        self.add_mod(id)?;
        match (turn_on, id) {
            (false, _) => Ok(()),
            // It only has a live switch.
            (true, crate::dynamic_day::ID) => self.update_dynamic_day(day_on()).map(|_| ()),
            (true, _) => self.set_module_enabled(id, true),
        }
    }
    /// Right after starting an installed copy: frees the space of files no mod uses.
    pub fn tidy_mod_files(&mut self) -> Result<()> {
        if self.engine.is_some() {
            return Ok(());
        }
        crate::mod_store::tidy(&self.root)
    }
    pub fn install_module(&mut self, source: &Path) -> Result<()> {
        self.stopped()?;
        let _lock = crate::desktop::lock(&self.root)?;
        let (id, detail) = crate::import::install_local_native(&self.root, source)?;
        self.replace_profile(Profile::load(&self.root)?);
        Arc::make_mut(&mut self.details).insert(id.clone(), detail);
        self.last_change = None;
        self.refresh_startup_blocker();
        self.touch();
        self.note(
            "INFO",
            format!("[mods] Installed compiled native port {id}"),
        );
        Ok(())
    }
    fn installed(&self, id: &str, name: &str) -> Result<()> {
        anyhow::ensure!(
            self.profile.modules.iter().any(|module| module.id == id),
            "{name} is not installed"
        );
        Ok(())
    }
    /// Change one mod's settings in place, so something being saved in game at the same
    /// moment is never lost.
    fn mutate_settings(
        &mut self,
        id: &str,
        note: &str,
        change: impl FnOnce(&mut Value) -> Result<()>,
    ) -> Result<Value> {
        if let Some(engine) = &self.engine {
            engine.settings.get(id)?.mutate(true, change)?;
            engine.settings.bump_mod_config(id);
        } else {
            let _lock = crate::desktop::lock(&self.root)?;
            let path = crate::desktop::settings_path(&self.root, id)?;
            crate::settings::Settings::load(&path, id)?.mutate(true, change)?;
        }
        self.note("INFO", note);
        self.read_settings(id)
    }
    fn dynamic_day_settings(&self) -> Result<std::sync::Arc<crate::settings::Settings>> {
        let id = "dynamic-day";
        self.installed(id, "Dynamic Day")?;
        if let Some(engine) = &self.engine {
            return engine.settings.get(id);
        }
        crate::settings::Settings::load(&crate::desktop::settings_path(&self.root, id)?, id)
    }
    pub fn read_dynamic_day(&self) -> Result<Value> {
        let saved = self.dynamic_day_settings()?.data();
        let mut data = crate::dynamic_day::defaults();
        for (key, value) in data.as_object_mut().unwrap() {
            if let Some(previous) = saved.get(key) { *value = previous.clone(); }
        }
        if !matches!(data["timeType"].as_str(), Some("local" | "static")) {
            data["timeType"] = serde_json::json!("local");
        }
        data["randomActive"] = serde_json::json!(self.engine.as_ref()
            .is_some_and(|engine| engine.settings.dynamic_day_random_active()));
        Ok(data)
    }
    pub fn update_dynamic_day(&mut self, changes: serde_json::Map<String, Value>) -> Result<Value> {
        self.installed("dynamic-day", "Dynamic Day")?;
        if let Some(engine) = &self.engine {
            engine.settings.update_dynamic_day(changes)?;
        } else {
            let _lock = crate::desktop::lock(&self.root)?;
            crate::dynamic_day::update_settings(&*self.dynamic_day_settings()?, changes)?;
        }
        self.touch();
        self.read_dynamic_day()
    }
    pub fn reroll_dynamic_day(&self) -> Result<()> {
        self.installed("dynamic-day", "Dynamic Day")?;
        let engine = self.engine.as_ref().context("Start Toolbox and join TERA first")?;
        let statuses = engine.snapshot();
        anyhow::ensure!(statuses.running_connections > 0, "Join TERA before rerolling");
        engine.settings.request_dynamic_day_roll()
    }
    /// Press a settings button of the Fps Utils menu.
    pub fn fps_action(&mut self, action: &crate::fps::menu::Action) -> Result<Value> {
        self.installed("fps-utils", "Fps Utils")?;
        self.mutate_settings("fps-utils", "[settings] Saved fps-utils", |cfg| {
            crate::fps::menu::apply(cfg, action)
        })
    }
    /// Change a setting the way the in-game Guide menu does.
    pub fn guide_action(&mut self, action: &crate::guide::menu::Action) -> Result<Value> {
        self.installed("tera-guide", "TERA Guide")?;
        self.mutate_settings("tera-guide", "[settings] Saved tera-guide", |cfg| {
            crate::guide::menu::apply(cfg, action)
        })
    }
    pub fn fps_names(&self) -> Result<crate::fps::menu::Names> {
        self.installed("fps-utils", "Fps Utils")?;
        crate::fps::menu::Names::load(&self.root)
    }
    /// Every running game that has Fps Utils on.
    pub fn fps_games(&self) -> Vec<crate::fps::menu::Game> {
        self.engine.as_ref().map(|engine| engine.settings.fps_games()).unwrap_or_default()
    }
    /// Run an Fps Utils chat command in one game.
    pub fn fps_command(&self, game: u64, command: &[&str]) -> Result<()> {
        let engine = self.engine.as_ref().context("Start Toolbox and join TERA first")?;
        engine.settings.fps_command(game, command)
    }
    /// Change one item on the Broker Watcher list.
    pub fn edit_watch(&mut self, id: u32, edit: &WatchEdit) -> Result<Value> {
        self.installed("broker-watcher", "Broker Watcher")?;
        self.mutate_settings("broker-watcher", "[settings] Saved broker-watcher: watched items", |raw| {
            crate::broker_watcher::store::edit_watch(raw, id, edit)
        })
    }
    /// Changes the settings of Translate Chat AI by its own rules.
    pub fn edit_translate_ai(
        &mut self,
        note: &str,
        change: impl FnOnce(&mut Value) -> Result<(), crate::translate_ai::services::Refused>,
    ) -> Result<Value> {
        use crate::translate_ai::{text::say, ID};
        self.installed(ID, "Translate Chat AI")?;
        self.mutate_settings(ID, &format!("[settings] Saved {ID}: {note}"), |raw| {
            change(raw).map_err(|(why, blanks)| {
                let blanks: Vec<&str> = blanks.iter().map(String::as_str).collect();
                let why = say("en", why, &blanks);
                anyhow::anyhow!("{}", why.strip_prefix("Error: ").unwrap_or(&why).trim_end_matches('.').to_owned())
            })
        })
    }
    /// Turns one of Skill Direction Warrior's options, like "leap.wasd", on or off.
    pub fn set_skill_direction(&mut self, option: &str, on: bool) -> Result<Value> {
        use crate::skill_direction::{set_option, ID};
        self.installed(ID, "Skill Direction Warrior")?;
        self.mutate_settings(ID, &format!("[settings] Saved {ID}: {option}"), |raw| set_option(raw, option, on))
    }
    /// Opens Broker Checker's window in every running game. False if there is none.
    pub fn open_broker_checker(&self) -> bool {
        let screens = self.mod_screens().brokers;
        screens.iter().for_each(|screen| screen.send(&crate::broker_checker::Order::Open));
        !screens.is_empty()
    }
    /// Translate Chat AI in a game, if it runs in one, and where it keeps its translations.
    pub fn translate_ai_desk(&self) -> (Option<Arc<toolbox_plugin::desk::Desk>>, PathBuf) {
        use crate::translate_ai::{cache, ID};
        let desk = self.engine.as_ref().and_then(|engine| engine.settings.desks.of(ID).pop());
        (desk, cache::file(&self.module_settings_dir()))
    }
    fn alert_folder(&self) -> PathBuf {
        crate::battle::config::folder(&self.module_settings_dir())
    }
    /// Changes one alert of Battle Notify. `class` is a file name. Returns all alerts.
    pub fn edit_alert(&mut self, class: &str, edit: crate::battle::config::Edit) -> Result<Value> {
        self.change_alerts(|folder| crate::battle::config::edit(folder, class, edit))
    }
    pub fn set_alert_style(&mut self, style: &str) -> Result<Value> {
        self.change_alerts(|folder| crate::battle::config::set_style(folder, style))
    }
    fn change_alerts(&mut self, change: impl FnOnce(&Path) -> Result<()>) -> Result<Value> {
        use crate::battle::config;
        self.installed(config::ID, "Battle Notify")?;
        let folder = self.alert_folder();
        // The running engine already owns the profile lock.
        let _lock = self.engine.is_none().then(|| crate::desktop::lock(&self.root)).transpose()?;
        change(&folder)?;
        if let Some(engine) = &self.engine {
            engine.settings.bump_mod_config(config::ID);
        }
        config::read_all(&folder)
    }
    pub fn take_mod_settings_request(&self) -> Option<String> {
        self.engine.as_ref()?.settings.take_window_request()
    }
    /// What a chat command does to open a settings page. Lets the window be tested without a game.
    #[doc(hidden)]
    pub fn ask_for_mod_settings(&self, id: &str) {
        if let Some(engine) = &self.engine {
            engine.settings.request_window(id);
        }
    }
    /// Editors whose edits apply live while Toolbox is running. The effect mods install
    /// their client-side package on game launch, so edits apply on the next TERA launch.
    pub fn mod_settings_apply_live(id: &str) -> bool {
        !Self::mod_settings_apply_on_game_start(id)
    }

    fn has_separate_mod_config(id: &str) -> bool {
        matches!(id, "auto-pot" | "lotus-cycle" | "macro-maker" | "ninja-skill-effects" | "priest-colors" | "ping-remover-legacy")
    }

    /// Mods that read their own config file again each time a game starts (Ninja Skill Effects builds
    /// its effect package from config.json then, Priest Colors picks one), so it can be edited while
    /// Toolbox runs.
    pub fn mod_settings_apply_on_game_start(id: &str) -> bool {
        matches!(id, crate::ninja_skill_effects::ID | crate::priest_colors::ID)
    }

    pub fn can_reload_module(&self, id: &str) -> bool {
        !matches!(
            id,
            "command" | "tera-game-state" | "ninja-skill-effects" | "priest-colors"
        ) && self
            .profile
            .modules
            .iter()
            .any(|m| m.id == id && (m.enabled || id == "dynamic-day"))
    }

    pub fn reload_module(&self, id: &str) -> Result<()> {
        let engine = self
            .engine
            .as_ref()
            .context("Start Toolbox before reloading a mod")?;
        let module = self
            .profile
            .modules
            .iter()
            .find(|m| m.id == id)
            .context("Module is not installed")?;
        anyhow::ensure!(
            module.enabled || id == "dynamic-day",
            "Enable this mod while Toolbox is stopped before reloading it"
        );
        anyhow::ensure!(
            !matches!(
                id,
                "command" | "tera-game-state" | "ninja-skill-effects" | "priest-colors"
            ),
            "{id} cannot be reloaded while Toolbox is running"
        );
        engine.settings.request_reload(id);
        self.note("INFO", format!("[mods] Reload requested for {id}"));
        Ok(())
    }

    pub(crate) fn read_separate_mod_config(path: &Path) -> Result<Value> {
        let raw = std::fs::read_to_string(path).context("Reading mod configuration")?;
        let doc: Value = serde_json::from_str(raw.trim_start_matches('\u{feff}'))
            .context("Parsing mod configuration")?;
        anyhow::ensure!(doc.is_object(), "Mod configuration must be a JSON object");
        Ok(doc)
    }

    pub fn read_boss_cards_collections(&self) -> Vec<crate::auto_boss_cards::CollectionOption> {
        crate::auto_boss_cards::read_collections(&self.root)
    }

    /// AutoPOT keeps its HP and MP potions in two files beside its options.
    pub fn read_potions(&self) -> Result<Value> {
        Ok(json!({
            "hp": crate::auto_pot::read_list(&self.root, true)?,
            "mp": crate::auto_pot::read_list(&self.root, false)?,
        }))
    }

    pub fn edit_potion(&mut self, hp: bool, id: u32, edit: PotionEdit) -> Result<Value> {
        let _lock = if self.engine.is_none() {
            Some(crate::desktop::lock(&self.root)?)
        } else {
            None
        };
        crate::auto_pot::edit_list(&self.root, hp, id, edit)?;
        if let Some(engine) = &self.engine {
            engine.settings.bump_mod_config("auto-pot");
        }
        self.note("INFO", "[settings] Saved auto-pot: potion list");
        self.read_potions()
    }

    pub fn read_settings(&self, id: &str) -> Result<Value> {
        anyhow::ensure!(
            self.profile.modules.iter().any(|module| module.id == id),
            "Module is not installed"
        );
        if id == crate::battle::config::ID {
            return crate::battle::config::read_all(&self.alert_folder());
        }
        let path = crate::desktop::settings_path(&self.root, id)?;
        if Self::has_separate_mod_config(id) {
            let mut data = Self::read_separate_mod_config(&path)?;
            if id == "macro-maker" {
                macro_settings::normalize_options(&mut data);
            } else if id == "ping-remover-legacy" {
                normalize_pr_options(&mut data);
            }
            return Ok(data);
        }
        if let Some(engine) = &self.engine {
            return Ok(engine.settings.get(id)?.data());
        }
        Ok(crate::settings::Settings::load(&path, id)?.data())
    }
    pub fn set_setting(&mut self, id: &str, key: &str, value: Value) -> Result<Value> {
        anyhow::ensure!(
            self.profile.modules.iter().any(|module| module.id == id),
            "Module is no longer installed; close this settings tab"
        );
        if Self::has_separate_mod_config(id) {
            let _lock = if self.engine.is_none() {
                Some(crate::desktop::lock(&self.root)?)
            } else {
                // The running engine already owns the profile lock.
                None
            };
            let path = crate::desktop::settings_path(&self.root, id)?;
            let mut config = Self::read_separate_mod_config(&path)?;
            if id == "macro-maker" {
                macro_settings::normalize_options(&mut config);
                if matches!(key, "repeaterOnlyInCombat" | "toggleRepeaterKeyEnabled") {
                    anyhow::ensure!(config["repeaterEnabled"] != false, "Enable Repeater first.");
                    if value == true {
                        let other = if key == "repeaterOnlyInCombat" { "toggleRepeaterKeyEnabled" } else { "repeaterOnlyInCombat" };
                        config[other] = json!(false);
                    }
                }
            } else if id == "ping-remover-legacy" {
                normalize_pr_options(&mut config);
            }
            if id == "ping-remover-legacy" && is_pr_nested_toggle(key) {
                set_pr_nested_toggle(&mut config, key, value)?;
            } else {
                let old = config.get(key).context("Unknown settings field")?;
                anyhow::ensure!(std::mem::discriminant(old) == std::mem::discriminant(&value), "Keep the field's existing JSON type");
                config[key] = value;
            }
            if id == "lotus-cycle" {
                crate::lotus_cycle::validate_config_value(config.clone())?;
            }
            crate::desktop::write_json(&path, &config)?;
            if let Some(engine) = &self.engine {
                engine.settings.bump_mod_config(id);
            }
        } else if let Some(engine) = &self.engine {
            // Validate the profile path just as for offline writes. While running,
            // share the existing store, rather than racing its open file state.
            crate::desktop::settings_path(&self.root, id)?;
            let settings = engine.settings.get(id)?;
            {
                let data = settings.data();
                let old = data.get(key).context("Unknown settings field")?;
                anyhow::ensure!(std::mem::discriminant(old) == std::mem::discriminant(&value), "Keep the field's existing JSON type");
                if id == crate::camera_control::ID {
                    crate::camera_control::set(&*settings, key, value)?;
                } else if id == "broker-watcher" {
                    settings.mutate(true, |raw| {
                        raw[key] = value.clone();
                        crate::broker_watcher::validate_settings_value(raw)
                    })?;
                } else if id == crate::aacoin::ID && key == "threshold" {
                    let threshold = crate::aacoin::parse_threshold_value(&value)
                        .context("Threshold must be a whole number from 1 to 2400.")?;
                    settings.change(key, json!(threshold), true)?;
                } else {
                    settings.change(key, value, true)?;
                }
            }
            engine.settings.bump_mod_config(id);
            if id == crate::edge_ui::ID {
                engine.settings.desks.of(id).iter().for_each(|desk| desk.bell.ring());
            }
        } else {
            self.stopped()?;
            let _lock = crate::desktop::lock(&self.root)?;
            let settings = crate::settings::Settings::load(
                &crate::desktop::settings_path(&self.root, id)?,
                id,
            )?;
            {
                let data = settings.data();
                let old = data.get(key).context("Unknown settings field")?;
                anyhow::ensure!(
                    std::mem::discriminant(old) == std::mem::discriminant(&value),
                    "Keep the field's existing JSON type"
                );
                if id == crate::camera_control::ID {
                    crate::camera_control::set(&*settings, key, value)?;
                } else if id == "broker-watcher" {
                    settings.mutate(true, |raw| {
                        raw[key] = value.clone();
                        crate::broker_watcher::validate_settings_value(raw)
                    })?;
                } else if id == crate::aacoin::ID && key == "threshold" {
                    let threshold = crate::aacoin::parse_threshold_value(&value)
                        .context("Threshold must be a whole number from 1 to 2400.")?;
                    settings.change(key, json!(threshold), true)?;
                } else {
                    settings.change(key, value, true)?;
                }
            }
        }
        if self.engine.is_some() && Self::mod_settings_apply_live(id) {
            self.note("INFO", format!("[settings] Applied live {id}: {key}"));
        } else {
            self.note("INFO", format!("[settings] Saved {id}: {key}"));
        }
        self.read_settings(id)
    }
}
fn normalize_pr_options(data: &mut Value) {
    if let Some(object) = data.as_object_mut() {
        for key in ["sorc_arcane_pulse", "lancer_hit_protection"] {
            if !object.get(key).is_some_and(Value::is_boolean) {
                object.insert(key.into(), json!(false));
            }
        }
    }
}
fn is_pr_nested_toggle(key: &str) -> bool {
    block_settings::skill_path(key).is_some() || matches!(
        key,
        "lancer_auto_block.enabled" | "zerk_auto_block.enabled" | "lancer_entry_precast.enabled"
    )
}
fn set_pr_nested_toggle(raw: &mut Value, key: &str, value: Value) -> Result<()> {
    if let Some((plugin, skill)) = block_settings::skill_path(key) {
        return block_settings::set(raw, plugin, skill, value);
    }
    let parent = key.strip_suffix(".enabled").context("Unknown settings field")?;
    let object = raw
        .get_mut(parent)
        .and_then(Value::as_object_mut)
        .context("Unknown settings field")?;
    let old = object.get("enabled").context("Unknown settings field")?;
    anyhow::ensure!(
        std::mem::discriminant(old) == std::mem::discriminant(&value),
        "Keep the field's existing JSON type"
    );
    object.insert("enabled".into(), value);
    Ok(())
}
fn sync_snapshot_logs(logs: &mut Logs, engine: &Snapshot) {
    for touched in logs.seen.values_mut() {
        *touched = false;
    }
    for (level, lines) in [("INFO", &engine.messages), ("ERR", &engine.errors)] {
        for line in lines {
            if let Some(touched) = logs.seen.get_mut(line) {
                *touched = true;
            } else {
                logs.seen.insert(line.clone(), true);
                push(logs, level, line.clone());
            }
        }
    }
    logs.seen.retain(|_, touched| *touched);
    if logs.seen.is_empty() && logs.seen.capacity() > 64 {
        logs.seen.shrink_to_fit();
    }
}

fn push(logs: &mut Logs, level: &str, message: String) {
    // Packet identity/opcode traces are diagnostics, not launcher status. Drop
    // them before the bounded queue so they cannot evict connection/mod events.
    let routine = matches!(level, "INFO" | "DEBUG" | "TRACE" | "LOG");
    let lower = message.to_ascii_lowercase();
    if routine
        && (lower.contains("[packet]")
            || lower.contains("[opcode]")
            || lower.contains("[opcodes]")
            || lower.contains("opcode="))
    {
        return;
    }
    append(logs, level, message);
}
fn push_console(logs: &mut Logs, line: crate::console::Line) {
    if line.level == crate::console::Level::Debug {
        // Explicit PR debug output is opt-in. Preserve repeats and bypass the
        // normal opcode filter without growing snapshot deduplication.
        append(logs, line.level.label(), line.message);
    } else {
        push(logs, line.level.label(), line.message);
    }
}
fn append(logs: &mut Logs, level: &str, message: String) {
    if logs.entries.len() == 1000 {
        logs.entries.pop_front();
    }
    logs.total += 1;
    logs.version = logs.version.wrapping_add(1);
    logs.entries.push_back(Arc::new(UiLog {
        level: level.into(),
        message,
        received_at: chrono::Local::now().time(),
    }));
    logs.published = None;
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn shared_launcher_metadata_refreshes_without_mutating_previous_views() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("profile");
        crate::profile::init_demo(&root).unwrap();
        let mut profile = Profile::load(&root).unwrap();
        profile.modules.push(Module {
            id: "afker".into(), enabled: true, implementation: "native-fixture".into(),
            source_hash: String::new(), settings_hash: String::new(), dependencies: vec![],
            conflicts: vec![], reason: String::new(), command_prefix: "AFKer".into(),
            reloadable: false,
        });
        crate::desktop::write_json(&root.join("profile.json"), &profile).unwrap();
        let mut ui = Controller::open(&root).unwrap();
        let (old, mut token) = ui.snapshot_with_token();
        ui.note("INFO", "fixture");
        let new = ui.poll_snapshot(&mut token).unwrap();
        assert!(Arc::ptr_eq(&old.modules, &new.modules));
        assert!(Arc::ptr_eq(&old.details, &new.details));
        assert!(Arc::ptr_eq(&new.loggers, &token.loggers));
        profile.modules[0].enabled = false;
        crate::desktop::write_json(&root.join("profile.json"), &profile).unwrap();
        ui.refresh().unwrap();
        let refreshed = ui.poll_snapshot(&mut token).unwrap();
        assert!(old.modules[0].enabled);
        assert!(!refreshed.modules[0].enabled);
        let json = serde_json::to_value(&refreshed).unwrap();
        assert_eq!(json["modules"], json!(profile.modules));
        assert_eq!(json["loggers"], json!([]));
        assert_eq!(json["details"], json!(&*refreshed.details));
    }
    #[test]
    fn news_rings_as_soon_as_the_window_has_something_new_to_show() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("profile");
        crate::profile::init_demo(&root).unwrap();
        let mut ui = Controller::open(&root).unwrap();
        let (changed, page) = (Arc::new(AtomicU64::new(0)), Arc::new(AtomicU64::new(0)));
        let counter = |count: &Arc<AtomicU64>| {
            let count = count.clone();
            Arc::new(move || { count.fetch_add(1, Ordering::SeqCst); })
        };
        ui.on_news(counter(&changed), counter(&page));
        let rang = |count: &AtomicU64| count.swap(0, Ordering::SeqCst) > 0;
        let (_, mut token) = ui.snapshot_with_token();
        assert!(ui.poll_snapshot(&mut token).is_none() && !rang(&changed), "Looking rings nothing");
        ui.note("INFO", "line");
        assert!(rang(&changed) && ui.poll_snapshot(&mut token).is_some());
        ui.clear_logs();
        assert!(rang(&changed) && ui.poll_snapshot(&mut token).is_some());
        ui.set_clean_start(false).unwrap();
        assert!(rang(&changed) && ui.poll_snapshot(&mut token).is_some());
        ui.start().unwrap();
        assert!(rang(&changed) && ui.poll_snapshot(&mut token).is_some());
        let generation = ui.engine.as_ref().unwrap().snapshot_generation();
        ui.engine.as_ref().unwrap().say("connected");
        assert!(rang(&changed) && ui.engine.as_ref().unwrap().snapshot_generation() != generation);
        assert!(ui.poll_snapshot(&mut token).is_some());
        assert!(!rang(&page));
        ui.ask_for_mod_settings("auto-pot");
        assert!(rang(&page) && !rang(&changed));
        assert_eq!(ui.take_mod_settings_request().as_deref(), Some("auto-pot"));
        ui.stop().unwrap();
        assert!(rang(&changed) && ui.poll_snapshot(&mut token).is_some());
        ui.start().unwrap();
        rang(&changed);
        ui.engine.as_ref().unwrap().say("again");
        assert!(rang(&changed), "The next engine rings too");
        ui.stop().unwrap();
    }
    #[test]
    fn launcher_snapshots_share_log_entries_and_keep_their_old_values() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("profile");
        crate::profile::init_demo(&root).unwrap();
        let c = Controller::open(&root).unwrap();
        c.note("INFO", "first");
        let a = c.snapshot();
        assert!(Arc::ptr_eq(&a.logs, &c.snapshot().logs));
        c.note("INFO", "second");
        let b = c.snapshot();
        assert!(!Arc::ptr_eq(&a.logs, &b.logs));
        assert!(Arc::ptr_eq(&a.logs[0], &b.logs[0]));
        assert_eq!(b.logs.len(), a.logs.len()+1);
        let serialized = serde_json::to_value(&b).unwrap();
        assert_eq!(serialized["logs"][b.logs.len()-1], json!({"level":"INFO","message":"second"}));
        c.clear_logs();
        assert!(c.snapshot().logs.is_empty());
        assert_eq!(a.logs.last().unwrap().message, "first");
        assert_eq!(b.logs.last().unwrap().message, "second");
    }
    #[test]
    fn snapshot_log_history_stays_bounded_and_clear_does_not_replay() {
        let mut logs = Logs::default();
        let mut engine = Snapshot {
            status: "Ready".into(),
            interface_address: None,
            active_connections: 0,
            running_connections: 0,
            listeners: 0,
            errors: vec![],
            messages: vec![],
        };
        for connection in 0..1200 {
            engine.messages = vec![
                "[engine] Listening".into(),
                format!("[interface] Client {connection} connected"),
                "[packet] S_TEST opcode=12".into(),
            ];
            sync_snapshot_logs(&mut logs, &engine);
            assert_eq!(logs.seen.len(), 3);
        }
        assert_eq!(logs.total, 1201);
        assert_eq!(logs.entries.len(), 1000);
        logs.entries.clear();
        sync_snapshot_logs(&mut logs, &engine);
        assert!(logs.entries.is_empty());
        engine.messages[1] = "[interface] Client reconnected".into();
        sync_snapshot_logs(&mut logs, &engine);
        assert_eq!(logs.entries.len(), 1);
    }
    #[test]
    fn manual_debug_is_visible_without_deduplication_or_unbounded_seen_entries() {
        let mut logs = Logs::default();
        push(&mut logs, "INFO", "[packet] S_TEST opcode=12".into());
        assert!(logs.entries.is_empty());
        for _ in 0..2000 {
            push_console(
                &mut logs,
                crate::console::Line {
                    level: crate::console::Level::Debug,
                    message: "[PR][S_TEST] opcode=12".into(),
                },
            );
        }
        assert_eq!(logs.entries.len(), 1000);
        assert_eq!(logs.total, 2000);
        assert!(logs.seen.is_empty());
        assert!(logs.entries.iter().all(|line| line.level == "DEBUG"));
        push_console(
            &mut logs,
            crate::console::Line {
                level: crate::console::Level::Error,
                message: "[PR] failure".into(),
            },
        );
        assert_eq!(logs.entries.back().unwrap().level, "ERR");
    }
    #[test]
    fn a_new_install_gets_the_default_look_and_a_saved_black_stays() {
        let shipped: Preferences =
            serde_json::from_str(include_str!("../../release/defaults/desktop-ui.json")).unwrap();
        assert_eq!((shipped.theme_color.as_str(), shipped.transparency), DEFAULT_LOOK);
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("native");
        crate::profile::init_demo(&root).unwrap();
        let file = root.join("desktop-ui.json");
        let look = || {
            let state = Controller::open(&root).unwrap().snapshot();
            (state.theme_color, state.transparency)
        };
        let _ = std::fs::remove_file(&file);
        assert_eq!(look(), (DEFAULT_LOOK.0.to_owned(), DEFAULT_LOOK.1));
        assert!(!file.exists(), "Opening must not save settings");
        for saved in [r##"{"themeColor":"#000000","transparency":37}"##, r##"{"themeColor":"#000000","transparency":0}"##] {
            std::fs::write(&file, saved).unwrap();
            assert_eq!(look().0, "#000000");
            assert_eq!(std::fs::read_to_string(&file).unwrap(), saved);
        }
    }
    #[test]
    fn launcher_preferences_survive_restart_and_clean_start_only_clears_visible_logs() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("native");
        crate::profile::init_demo(&root).unwrap();
        // Upgrade the old preview's one-field preferences without resetting it.
        std::fs::write(root.join("desktop-ui.json"), r#"{"transparency":17}"#).unwrap();
        let mut ui = Controller::open(&root).unwrap();
        assert_eq!(ui.snapshot().transparency, 17);
        assert!(!ui.snapshot().auto_updates_off);
        ui.set_auto_updates_off(true).unwrap();
        ui.set_appearance("#e0e5ef", 100).unwrap();
        assert!(ui.set_appearance("#nope00", 0).is_err());
        assert!(ui.set_appearance("#FFFFFF", 101).is_err());
        ui.set_clean_start(false).unwrap();
        ui.note("INFO", "keep this visible");
        ui.start().unwrap();
        assert!(ui
            .snapshot()
            .logs
            .iter()
            .any(|entry| entry.message == "keep this visible"));
        ui.stop().unwrap();
        ui.set_clean_start(true).unwrap();
        ui.note("INFO", "clear this visible line");
        ui.start().unwrap();
        assert!(!ui
            .snapshot()
            .logs
            .iter()
            .any(|entry| entry.message == "clear this visible line"));
        ui.stop().unwrap();
        drop(ui);
        let mut ui = Controller::open(&root).unwrap();
        let state = ui.snapshot();
        assert_eq!(state.theme_color, "#E0E5EF");
        assert_eq!(state.transparency, 100);
        assert!(state.clean_start);
        assert!(state.auto_updates_off);
        ui.set_auto_updates_off(false).unwrap();
        assert_eq!(ui.mod_filter(), ModFilter::All);
        assert_eq!(ui.store_filter(), StoreFilter::All);
        assert!(!ui.snapshot().minimize_on_close);
        assert!(!ui.snapshot().dark_mode);
        ui.set_mod_filter(ModFilter::Enabled).unwrap();
        ui.set_store_filter(StoreFilter::NotInstalled).unwrap();
        ui.set_minimize_on_close(true).unwrap();
        ui.set_dark_mode(true).unwrap();
        drop(ui);
        let ui = Controller::open(&root).unwrap();
        assert!(!ui.snapshot().auto_updates_off);
        assert!(ui.snapshot().minimize_on_close);
        assert!(ui.snapshot().dark_mode);
        assert_eq!(ui.mod_filter(), ModFilter::Enabled);
        assert_eq!(ui.store_filter(), StoreFilter::NotInstalled);
        drop(ui);
        // A filter this version doesn't know leaves the other preferences alone.
        std::fs::write(
            root.join("desktop-ui.json"),
            r#"{"transparency":17,"modFilter":"favorites","storeFilter":"popular"}"#,
        )
        .unwrap();
        let ui = Controller::open(&root).unwrap();
        assert_eq!(
            (ui.mod_filter(), ui.store_filter(), ui.snapshot().transparency),
            (ModFilter::All, StoreFilter::All, 17)
        );
        drop(ui);
        assert!(
            !root.join("logs").exists(),
            "Launcher logs must stay in memory"
        );
    }
    #[test]
    fn opcode_traces_do_not_hide_important_status_or_write_log_files() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("native");
        crate::profile::init_demo(&root).unwrap();
        let ui = Controller::open(&root).unwrap();
        for message in [
            "[process] Native game interface loaded in PID 42",
            "[proxy] Connected to server",
            "[mods] Loaded ping-remover",
            "[mods] Unloaded ping-remover",
        ] {
            ui.note("INFO", message);
        }
        for i in 0..1200 {
            ui.note(
                "INFO",
                format!("[route 0] [packet] S_LOGIN opcode={i} length=12"),
            );
            ui.note("DEBUG", format!("[opcodes] S_LOGIN -> {i}"));
        }
        ui.note("ERR", "Unknown opcode in the client protocol map");
        let logs = ui.snapshot().logs;
        assert_eq!(logs.len(), 6); // startup + four status lines + the error
        assert!(logs.iter().any(|entry| entry.message.contains("Connected")));
        assert!(logs.iter().any(|entry| entry.message.contains("Unloaded")));
        assert_eq!(logs.last().unwrap().level, "ERR");
        assert!(!root.join("logs").exists());
    }
    #[test]
    fn desktop_logs_are_bounded_and_generic_settings_preserve_envelopes_and_stop_guards() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("native");
        crate::profile::init_demo(&root).unwrap();
        let mut profile = Profile::load(&root).unwrap();
        profile.modules.push(Module {
            id: "afker".into(),
            enabled: true,
            implementation: "native-fixture".into(),
            source_hash: String::new(),
            settings_hash: String::new(),
            dependencies: vec![],
            conflicts: vec![],
            reason: String::new(),
            command_prefix: "AFKer".into(),
            reloadable: false,
        });
        crate::desktop::write_json(&root.join("profile.json"), &profile).unwrap();
        std::fs::create_dir_all(root.join("modules/afker")).unwrap();
        std::fs::write(root.join("modules/afker/config.json"),r#"{"version":81.3,"data":{"enabled":true,"logs":false,"custom":"keep"},"unknown":123}"#).unwrap();
        let mut ui = Controller::open(&root).unwrap();
        ui.set_setting("afker", "logs", json!(true)).unwrap();
        let saved: Value =
            serde_json::from_slice(&std::fs::read(root.join("modules/afker/config.json")).unwrap())
                .unwrap();
        assert_eq!(saved["unknown"], 123);
        assert_eq!(saved["data"]["custom"], "keep");
        assert_eq!(saved["data"]["logs"], true);
        ui.start().unwrap();
        assert!(ui.toggle_module("afker").is_err());
        ui.set_module_enabled("afker", false).unwrap();
        assert_eq!(ui.read_settings("afker").unwrap()["enabled"], false);
        assert!(!saved_features::read(&root.join("modules"))["afker"].effective(true));
        ui.set_module_enabled("afker", true).unwrap();
        assert!(saved_features::read(&root.join("modules"))["afker"].effective(true));
        assert!(ui.remove_module("afker").is_err());
        ui.set_setting("afker", "logs", json!(false)).unwrap();
        assert_eq!(ui.read_settings("afker").unwrap()["logs"], false);
        ui.stop().unwrap();
        assert_eq!(ui.read_settings("afker").unwrap()["logs"], false);
        for i in 0..1200 {
            ui.note("INFO", format!("fixture {i}"));
        }
        assert_eq!(ui.snapshot().logs.len(), 1000);
        ui.clear_logs();
        assert!(ui.snapshot().logs.is_empty());
    }
    #[test]
    fn my_mods_follows_the_emulator_that_was_swapped_in() {
        use crate::emulator_swapper::{ID, NGSP, PING_REMOVER};
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("native");
        crate::profile::init_demo(&root).unwrap();
        let mut profile = Profile::load(&root).unwrap();
        for (id, enabled) in [(PING_REMOVER, true), (NGSP, false), (ID, true)] {
            profile.modules.push(Module {
                id: id.into(), enabled, implementation: "native-fixture".into(),
                source_hash: String::new(), settings_hash: String::new(),
                dependencies: vec![], conflicts: vec![], reason: String::new(),
                command_prefix: id.into(), reloadable: true,
            });
        }
        let conflicts = |id: &str| if id == NGSP { vec![PING_REMOVER.to_owned()] } else { vec![] };
        for module in &mut profile.modules {
            module.conflicts = conflicts(&module.id);
        }
        crate::desktop::write_json(&root.join("profile.json"), &profile).unwrap();
        let before = profile.modules.clone();
        // The mod list on screen, and the one that is saved.
        let on = |ui: &Controller| {
            let shown = ui.snapshot().modules.iter().filter(|module| module.enabled).map(|module| module.id.clone()).collect::<Vec<_>>();
            let saved = Profile::load(&root).unwrap().modules;
            assert_eq!(saved[..], ui.snapshot().modules[..]);
            shown.into_iter().filter(|id| [PING_REMOVER, NGSP].contains(&id.as_str())).collect::<Vec<_>>()
        };
        let mut ui = Controller::open(&root).unwrap();
        ui.sync_emulator();
        ui.start().unwrap();
        ui.sync_emulator();
        assert_eq!(on(&ui), [PING_REMOVER], "Nothing was swapped yet");
        let swap = |ui: &Controller, emulator| ui.engine.as_ref().unwrap().settings.set_emulator(emulator);
        for emulator in [NGSP, PING_REMOVER, NGSP] {
            assert!(swap(&ui, emulator));
            let (_, mut seen) = ui.snapshot_with_token();
            ui.sync_emulator();
            assert!(ui.poll_snapshot(&mut seen).is_some(), "The window is told about it");
            assert_eq!(on(&ui), [emulator]);
            let file = root.join("profile.json");
            std::fs::remove_file(&file).unwrap();
            ui.sync_emulator();
            assert!(!file.exists(), "It is saved once for each swap");
            crate::desktop::write_json(&file, &ui.profile).unwrap();
        }
        // A swap right before Stop is kept as well, and Toolbox can start with it.
        assert!(swap(&ui, PING_REMOVER));
        ui.stop().unwrap();
        assert_eq!(on(&ui), [PING_REMOVER]);
        assert_eq!(ui.snapshot().modules[..], before[..], "Everything else in the list stays");
        ui.start().unwrap();
        assert!(swap(&ui, NGSP));
        ui.stop().unwrap();
        drop(ui);
        let mut ui = Controller::open(&root).unwrap();
        assert_eq!(on(&ui), [NGSP]);
        ui.start().unwrap();
        ui.stop().unwrap();
        assert_eq!(on(&ui), [NGSP]);
    }
    #[test]
    fn separate_mod_configs_preserve_fields_and_signal_live_updates_while_running() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("native");
        crate::profile::init_demo(&root).unwrap();
        let mut profile = Profile::load(&root).unwrap();
        let ids = ["auto-pot", "macro-maker", "ping-remover-legacy"];
        for id in ids {
            profile.modules.push(Module {
                id: id.into(), enabled: true, implementation: "native-fixture".into(),
                source_hash: String::new(), settings_hash: String::new(),
                dependencies: vec![], conflicts: vec![], reason: String::new(),
                command_prefix: id.into(), reloadable: false,
            });
            let file = crate::desktop::settings_path(&root, id).unwrap();
            crate::desktop::write_json(&file, &json!({"sample":false,"other":[1]})).unwrap();
        }
        profile.modules.push(Module {
            id: "ninja-skill-effects".into(), enabled: true, implementation: "native-fixture".into(),
            source_hash: String::new(), settings_hash: String::new(),
            dependencies: vec![], conflicts: vec![], reason: String::new(),
            command_prefix: "ninja".into(), reloadable: false,
        });
        profile.modules.push(Module {
            id: "command".into(), enabled: true, implementation: "native-fixture".into(),
            source_hash: String::new(), settings_hash: String::new(),
            dependencies: vec![], conflicts: vec![], reason: String::new(),
            command_prefix: "command".into(), reloadable: false,
        });
        crate::desktop::write_json(&root.join("profile.json"), &profile).unwrap();
        let mut ui = Controller::open(&root).unwrap();
        assert!(ui.reload_module("auto-pot").is_err());
        for id in ids {
            assert!(Controller::mod_settings_apply_live(id));
            assert!(ui.set_setting(id, "sample", json!(1)).is_err());
            assert!(ui.set_setting(id, "absent", json!(true)).is_err());
            let mut expected = json!({"sample":true,"other":[1]});
            if id == "macro-maker" {
                expected["repeaterEnabled"] = json!(true);
                expected["repeaterOnlyInCombat"] = json!(false);
                expected["toggleRepeaterKeyEnabled"] = json!(true);
            } else if id == "ping-remover-legacy" {
                expected["sorc_arcane_pulse"] = json!(false);
                expected["lancer_hit_protection"] = json!(false);
            }
            assert_eq!(ui.set_setting(id, "sample", json!(true)).unwrap(), expected);
        }
        let pr = "ping-remover-legacy";
        let pr_file = crate::desktop::settings_path(&root, pr).unwrap();
        assert_eq!(ui.read_settings(pr).unwrap()["sorc_arcane_pulse"], false);
        assert_eq!(
            ui.set_setting(pr, "sorc_arcane_pulse", json!(false)).unwrap()["sorc_arcane_pulse"],
            false
        );
        assert_eq!(
            ui.set_setting(pr, "sorc_arcane_pulse", json!(true)).unwrap()["sorc_arcane_pulse"],
            true
        );
        for on in [false, true] {
            let saved = ui.set_setting(pr, "lancer_hit_protection", json!(on)).unwrap();
            assert_eq!(saved["lancer_hit_protection"], on);
        }
        let block = "zerk_auto_block.skills.15-10";
        let mut config = ui.read_settings(pr).unwrap();
        config["zerk_auto_block"] = json!({"enabled":true,"skills":{"15-10":true,"15-11":true}});
        crate::desktop::write_json(&pr_file, &config).unwrap();
        ui.set_setting(pr, "zerk_auto_block.enabled", json!(false)).unwrap();
        assert!(ui.set_setting(pr, block, json!(false)).is_err());
        ui.set_setting(pr, "zerk_auto_block.enabled", json!(true)).unwrap();
        ui.set_setting(pr, block, json!(false)).unwrap();
        assert_eq!(ui.read_settings(pr).unwrap()["zerk_auto_block"]["skills"],
            json!({"15-10":false,"15-11":true}));
        let macros = root.join("modules/macro-maker/macros");
        let file = macros.join("Ninja.json");
        let original = json!({"enabled":true,"skills":{"1":false,"999":{"enabled":true,"key":"v","onCast":[{"action":"keyTap","key":"1"}]}}});
        crate::desktop::write_json(&file, &original).unwrap();
        crate::desktop::write_json(&macros.join("Hero.json"), &original).unwrap();
        assert_eq!(ui.macro_classes(), ["Ninja"]);
        assert!(ui.macro_fields("../Ninja").is_err());
        let fields = ui.macro_fields("Ninja").unwrap();
        assert_eq!(fields["macro.names"]["21"], "Boomerang Shuriken");
        assert_eq!(fields["macro.names"]["999"], "Skill 999");
        assert!(ui.set_macro_field("Ninja", "macro.repeat.1", json!(true)).is_err());
        assert!(ui.set_macro_field("Ninja", "macro.key.1", json!("invalid-key")).is_err());
        assert_eq!(Controller::read_separate_mod_config(&file).unwrap(), original);
        ui.set_setting("macro-maker", "repeaterEnabled", json!(false)).unwrap();
        assert!(ui.set_macro_field("Ninja", "macro.bind.1", json!("invalid-key")).is_err());
        assert_eq!(Controller::read_separate_mod_config(&file).unwrap(), original);
        let bound = ui.set_macro_field("Ninja", "macro.bind.1", json!("shift+q")).unwrap();
        assert_eq!(bound["macro.key.1"], "shift+q");
        assert_eq!(bound["macro.repeat.1"], true);
        ui.set_macro_field("Ninja", "macro.key.1", json!("shift+q")).unwrap();
        let fields = ui.set_macro_field("Ninja", "macro.repeat.1", json!(true)).unwrap();
        assert_eq!(fields["macro.repeat.1"], true);
        let saved = Controller::read_separate_mod_config(&file).unwrap();
        assert_eq!(saved["skills"]["1"]["enabled"], false);
        assert_eq!(saved["skills"]["1"]["repeaterOnly"], true);
        assert_eq!(saved["skills"]["999"], original["skills"]["999"]);
        assert_eq!(saved["skills"]["1"]["key"], "shift+q");
        assert!(!ui.read_settings("macro-maker").unwrap()["repeaterEnabled"].as_bool().unwrap());
        // A download ships with class macros off and no skills. The first saved macro must run.
        let lancer = macros.join("Lancer.json");
        crate::desktop::write_json(&lancer, &json!({"enabled":false,"toggleRepeaterKey":"\\","skills":{}})).unwrap();
        ui.set_macro_field("Lancer", "macro.bind.25", json!("3")).unwrap();
        let bound = ui.macro_fields("Lancer").unwrap();
        assert_eq!((&bound["macro.enabled"], &bound["macro.idle"]), (&json!(false), &json!(false)));
        let action = json!({"trigger":"onCast","action":"keyRepeat","key":"e","stopOnNextCast":true,"duration":"1000","interval":"1","delay":"1","skillSubId":""});
        let first = ui.set_macro_field("Lancer", "macro.actions.25", action.clone()).unwrap();
        assert_eq!((&first["macro.enabled"], &first["macro.idle"]), (&json!(true), &json!(false)));
        // Switched off on purpose, it stays off and the page says so.
        let off = ui.set_macro_field("Lancer", "macro.enabled", json!(false)).unwrap();
        assert_eq!(off["macro.idle"], true);
        let second = ui.set_macro_field("Lancer", "macro.actions.10", action).unwrap();
        assert_eq!((&second["macro.enabled"], &second["macro.idle"]), (&json!(false), &json!(true)));
        std::fs::remove_file(&lancer).unwrap();
        assert!(!Controller::mod_settings_apply_live("ninja-skill-effects"));
        assert!(!Controller::mod_settings_apply_live("priest-colors"));
        ui.start().unwrap();
        assert_eq!(ui.read_settings(pr).unwrap()["zerk_auto_block"]["skills"]["15-10"], false);
        let revision = ui.engine.as_ref().unwrap().settings.mod_config_revision(pr);
        ui.set_setting(pr, block, json!(true)).unwrap();
        assert_eq!(ui.engine.as_ref().unwrap().settings.mod_config_revision(pr), revision + 1);
        assert_eq!(ui.read_settings(pr).unwrap()["zerk_auto_block"]["skills"], config["zerk_auto_block"]["skills"]);
        let before = ui.engine.as_ref().unwrap().settings.mod_config_revision("macro-maker");
        ui.set_macro_field("Ninja", "macro.repeat.1", json!(false)).unwrap();
        assert_eq!(ui.engine.as_ref().unwrap().settings.mod_config_revision("macro-maker"), before + 1);
        for id in ids {
            assert_eq!(ui.read_settings(id).unwrap()["sample"], true);
            let before = ui.engine.as_ref().unwrap().settings.mod_config_revision(id);
            assert_eq!(ui.set_setting(id, "sample", json!(false)).unwrap()["sample"], false);
            assert_eq!(ui.engine.as_ref().unwrap().settings.mod_config_revision(id), before + 1);
            assert!(ui.can_reload_module(id));
            ui.reload_module(id).unwrap();
            assert_eq!(ui.engine.as_ref().unwrap().settings.reload_revision(id), 1);
        }
        assert!(!ui.can_reload_module("command"));
        assert!(ui.reload_module("command").is_err());
        assert!(!ui.can_reload_module("ninja-skill-effects"));
        assert!(ui.reload_module("ninja-skill-effects").is_err());
        ui.stop().unwrap();
        drop(ui);
        assert_eq!(Controller::open(&root).unwrap().read_settings(pr).unwrap()["zerk_auto_block"]["skills"],
            config["zerk_auto_block"]["skills"]);
    }
    const CAMERA: &str = "camera-control";
    fn demo_with_camera(root: &std::path::Path) {
        crate::profile::init_demo(root).unwrap();
        let mut profile = Profile::load(root).unwrap();
        let release: Profile = serde_json::from_str(include_str!("../../release/defaults/profile.json")).unwrap();
        profile.modules.extend(release.modules.into_iter().filter(|module| module.id == CAMERA));
        crate::desktop::write_json(&root.join("profile.json"), &profile).unwrap();
    }
    #[test]
    fn frontend_uses_native_engine_and_keeps_settings_between_starts() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("native");
        demo_with_camera(&root);
        let mut ui = Controller::open(&root).unwrap();
        ui.set_setting(CAMERA, "fovValue", json!(88)).unwrap();
        assert!(ui.set_setting(CAMERA, "fovValue", json!(500)).is_err());
        ui.start().unwrap();
        assert_eq!(ui.read_settings(CAMERA).unwrap()["fovValue"], 88);
        assert!(ui.set_setting(CAMERA, "fovValue", json!(500)).is_err());
        ui.set_setting(CAMERA, "fovEnabled", json!(true)).unwrap();
        let first = ui.snapshot().engine.unwrap();
        assert_eq!(first.status, "Ready");
        ui.engine.as_ref().unwrap().control(json!({"command":"camera","args":["fov","95"]})).unwrap();
        assert_eq!(ui.read_settings(CAMERA).unwrap()["fovValue"], 95.0);
        ui.stop().unwrap();
        ui.stop().unwrap();
        assert!(ui.snapshot().engine.is_none());
        assert_eq!(ui.read_settings(CAMERA).unwrap()["fovValue"], 95.0);
        ui.start().unwrap();
        assert_eq!(ui.read_settings(CAMERA).unwrap()["fovValue"], 95.0);
        ui.stop().unwrap();
        assert!(std::net::TcpStream::connect(first.interface_address.unwrap()).is_err());
    }
    #[test]
    fn poll_snapshot_skips_unchanged_and_detects_mutations() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("native");
        crate::profile::init_demo(&root).unwrap();
        let mut ui = Controller::open(&root).unwrap();
        let (initial, mut token) = ui.snapshot_with_token();
        assert!(initial.engine.is_none());
        // Idle polls with no mutations must return None.
        assert!(ui.poll_snapshot(&mut token).is_none());
        assert!(ui.poll_snapshot(&mut token).is_none());
        // Log mutation is detected.
        ui.note("INFO", "status line");
        let after_note = ui.poll_snapshot(&mut token).expect("note must trigger poll");
        assert!(after_note.logs.iter().any(|l| l.message == "status line"));
        assert!(ui.poll_snapshot(&mut token).is_none());
        // Clear logs is detected.
        ui.clear_logs();
        let after_clear = ui.poll_snapshot(&mut token).expect("clear_logs must trigger poll");
        assert!(after_clear.logs.is_empty());
        assert!(ui.poll_snapshot(&mut token).is_none());
        // Engine start & stop are both detected, and idle polls return None.
        ui.start().unwrap();
        let started = ui.poll_snapshot(&mut token).expect("start must trigger poll");
        assert_eq!(started.engine.as_ref().unwrap().status, "Ready");
        assert!(ui.poll_snapshot(&mut token).is_none());
        ui.stop().unwrap();
        let stopped = ui.poll_snapshot(&mut token).expect("stop must trigger poll");
        assert!(stopped.engine.is_none());
        assert!(ui.poll_snapshot(&mut token).is_none());
    }
    #[cfg(feature = "shinra-preview")]
    #[test]
    fn meter_preferences_with_seq_tracks_updates_and_refresh() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("native");
        crate::profile::init_demo(&root).unwrap();
        std::fs::create_dir_all(root.join("modules/shinra-meter-asura")).unwrap();
        let mut ui = Controller::open(&root).unwrap();
        let (p1, seq1) = ui.meter_preferences_shared_with_seq().unwrap();
        assert_eq!(seq1, ui.meter_prefs_seq());
        let mut next = (*p1).clone();
        next.scale = 1.35;
        ui.set_meter_preferences(0, next).unwrap();
        let (p2, seq2) = ui.meter_preferences_shared_with_seq().unwrap();
        assert_ne!(seq2, seq1);
        assert_eq!(seq2, ui.meter_prefs_seq());
        assert_eq!(p2.scale, 1.35);
        ui.refresh().unwrap();
        let (p3, seq3) = ui.meter_preferences_shared_with_seq().unwrap();
        assert_ne!(seq3, seq2);
        assert_eq!(p3.scale, 1.35);
    }
}
