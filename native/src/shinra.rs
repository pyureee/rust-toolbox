//! Opt-in native Shinra Meter runtime adapter.
use crate::{
    chat::Chat,
    ports::{Millis, Port, Services},
    runtime::{Owner, Runtime},
};
use anyhow::{Context, Result};
use serde::Serialize;
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Mutex, Weak,
    },
};
use toolbox_core::Dispatch;
use toolbox_meter::{
    aggregate::{Selection, Summary},
    catalog::Catalog,
    presence,
    protocol::{Session, State},
    settings::Settings,
    TICKS_PER_MILLISECOND, UNIX_EPOCH_TICKS,
};
pub type Preferences = Settings;
pub use toolbox_meter::chat;
pub use toolbox_meter::hud;
pub fn unix_epoch_ticks() -> i64 {
    UNIX_EPOCH_TICKS
}
pub use crate::shinra_files::{
    ExportKind, ExportTask, GlyphUploadTask, HistoryEntry, UploadTask,
};
pub use toolbox_meter::combat::DamageKind;
pub use toolbox_meter::catalog;
pub use toolbox_meter::events;
pub use toolbox_meter::presentation;
pub use toolbox_meter::report;
pub use toolbox_meter::{aggregate, entity};
pub use toolbox_meter::{copy, document};
pub use toolbox_meter::{graph, hotkeys, preferences};

fn system_ui_locale() -> &'static str {
    static LOCALE: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    LOCALE.get_or_init(|| {
        #[cfg(windows)]
        {
            use windows_sys::Win32::Globalization::{GetUserDefaultUILanguage, LCIDToLocaleName};
            let mut locale = [0u16; 85];
            let len = unsafe {
                LCIDToLocaleName(u32::from(GetUserDefaultUILanguage()), locale.as_mut_ptr(), locale.len() as i32, 0)
            };
            if len > 1 {
                return String::from_utf16_lossy(&locale[..len as usize - 1]);
            }
        }
        "en".into()
    })
}

#[derive(Clone, Debug, Default)]
pub struct SharedPreferences(pub Arc<Preferences>);
impl SharedPreferences {
    pub fn new(preferences: Preferences) -> Self {
        Self(Arc::new(preferences))
    }
    pub fn as_arc(&self) -> &Arc<Preferences> {
        &self.0
    }
    pub fn to_owned_preferences(&self) -> Preferences {
        (*self.0).clone()
    }
}
impl std::ops::Deref for SharedPreferences {
    type Target = Preferences;
    #[inline]
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}
impl PartialEq for SharedPreferences {
    #[inline]
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0) || *self.0 == *other.0
    }
}
impl PartialEq<Preferences> for SharedPreferences {
    #[inline]
    fn eq(&self, other: &Preferences) -> bool {
        *self.0 == *other
    }
}
impl PartialEq<SharedPreferences> for Preferences {
    #[inline]
    fn eq(&self, other: &SharedPreferences) -> bool {
        *self == *other.0
    }
}
impl Serialize for SharedPreferences {
    fn serialize<S: serde::Serializer>(
        &self,
        serializer: S,
    ) -> std::result::Result<S::Ok, S::Error> {
        self.0.serialize(serializer)
    }
}

pub struct PollBatch {
    pub keys: Vec<(u64, SessionPollKey)>,
    pub views: Option<Vec<View>>,
    pub pending_inspect: Vec<String>,
    pub notifications: Vec<events::Notify>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SessionPollKey {
    pub packet_count: u64,
    pub reset_seq: u64,
    pub mutation_seq: u64,
    pub current_boss: Option<u64>,
    pub prefs_seq: u64,
    pub has_live_boss_timers: bool,
}

#[derive(Clone, PartialEq, Serialize)]
pub struct View {
    pub id: u64,
    pub game_pid: u32,
    pub server_name: String,
    pub me_name: String,
    pub me_class: u8,
    pub me_level: u16,
    pub party_size: usize,
    pub bosses: Vec<hud::Boss>,
    pub paused: bool,
    pub awaiting_map: bool,
    pub overloaded: bool,
    pub enraged: bool,
    pub packets: u64,
    #[serde(serialize_with = "crate::frontend::serialize_arc")]
    pub summary: Arc<Summary>,
    pub errors: Vec<String>,
    pub missing: Vec<String>,
    pub current_boss: Option<u64>,
    pub boss_name: String,
    pub own_player: Option<toolbox_meter::entity::PlayerKey>,
    pub preferences: SharedPreferences,
    pub boss_area: String,
    #[serde(serialize_with = "crate::frontend::serialize_arc")]
    pub encounters: Arc<[EncounterView]>,
    pub is_raid: bool,
    pub reset_seq: u64,
    pub in_combat: bool,
}
#[derive(Clone, PartialEq, Eq, Serialize)]
pub struct EncounterView {
    pub id: u64,
    pub name: String,
    pub area: String,
}
#[derive(Clone, PartialEq, Eq)]
struct SummaryCacheKey {
    packet_count: u64,
    reset_seq: u64,
    mutation_seq: u64,
    current_boss: Option<u64>,
    selection: Selection,
    options: toolbox_meter::combat::Options,
}
#[derive(Default)]
pub struct Registry {
    next: AtomicU64,
    presence_config_seq: AtomicU64,
    prefs_seq: AtomicU64,
    evaluators: Mutex<BTreeMap<u64, (u8, events::Evaluator)>>,
    export_serial: Arc<Mutex<()>>,
    auto_uploads: Arc<crate::shinra_files::AutoUploads>,
    sessions: Mutex<BTreeMap<u64, Arc<Mutex<State>>>>,
    presence_seqs: Mutex<BTreeMap<u64, Arc<AtomicU64>>>,
    glyphs: Mutex<BTreeMap<u64, Arc<crate::game_model::Glyphs>>>,
    catalogs: Mutex<BTreeMap<PathBuf, Weak<Catalog>>>,
    preferences: Mutex<BTreeMap<u64, (PathBuf, Arc<Preferences>)>>,
    pids: Mutex<BTreeMap<u64, u32>>,
    summary_cache: Mutex<BTreeMap<u64, (SummaryCacheKey, Arc<Summary>, Arc<[EncounterView]>)>>,
}
impl Registry {
    /// Lightweight sequence number that changes whenever Discord presence inputs
    /// change, avoiding locking `State` when nothing has updated.
    pub fn presence_seq(&self) -> u64 {
        let mut seq = self.presence_config_seq.load(Ordering::Acquire);
        for counter in self.presence_seqs.lock().unwrap().values() {
            seq = seq.wrapping_add(counter.load(Ordering::Acquire));
        }
        seq
    }
    pub fn discord_activity(&self) -> Option<serde_json::Value> {
        // The BTreeMap keeps the oldest connected session selected. Opening,
        // closing or hiding a GUI window cannot change that selection.
        let candidates: Vec<(u64, Arc<Mutex<State>>)> = self
            .sessions
            .lock()
            .unwrap()
            .iter()
            .map(|(&id, state)| (id, state.clone()))
            .collect();
        let (id, state) = candidates.into_iter().find(|(_, state)| {
            let guard = state.lock().unwrap();
            !guard.closed && guard.presence.phase != presence::Phase::Disconnected
        })?;
        let settings = self
            .preferences
            .lock()
            .unwrap()
            .get(&id)
            .map(|(_, settings)| settings.clone())?;
        let activity = state
            .lock()
            .unwrap()
            .discord_activity(&settings.advanced, system_ui_locale());
        activity
    }

    fn take_pending_inspect(&self, id: u64) -> Vec<String> {
        let Some(state) = self.sessions.lock().unwrap().get(&id).cloned() else {
            return Vec::new();
        };
        let mut guard = state.lock().unwrap();
        if guard.pending_inspect.is_empty() {
            return Vec::new();
        }
        guard.pending_inspect.drain(..).collect()
    }
    pub fn prepare_glyph_uploads(&self, id: u64) -> Result<Vec<GlyphUploadTask>> {
        let (_, settings) = self
            .preferences
            .lock()
            .unwrap()
            .get(&id)
            .cloned()
            .context("Meter session is closed")?;
        let state = self
            .sessions
            .lock()
            .unwrap()
            .get(&id)
            .cloned()
            .context("Meter session is closed")?;
        let glyphs = self.glyphs.lock().unwrap().get(&id).cloned();
        let known = glyphs
            .map(|glyphs| {
                glyphs
                    .known()
                    .into_iter()
                    .map(|(glyph_id, enabled)| (glyph_id.to_string(), enabled))
                    .collect::<BTreeMap<String, bool>>()
            })
            .unwrap_or_default();
        let payload = {
            let state = state.lock().unwrap();
            let me = state
                .meter
                .me
                .and_then(|me| state.meter.entities.get(me))
                .filter(|entity| !entity.name.is_empty())
                .context("Log in to a character before uploading glyphs")?;
            let (player_id, player_class) = match me.kind {
                entity::Kind::Player { key, class, .. } => {
                    (key.player, presentation::class_name(class))
                }
                _ => anyhow::bail!("Log in to a character before uploading glyphs"),
            };
            serde_json::json!({
                "glyphs": known,
                "playerClass": player_class,
                "playerId": player_id,
                "playerName": me.name,
                "playerServer": state.server_name,
            })
        };
        let tasks = settings
            .advanced
            .servers
            .iter()
            .filter(|server| server.enabled && !server.glyph_url.trim().is_empty())
            .map(|server| GlyphUploadTask {
                server: server.clone(),
                payload: payload.clone(),
                serial: self.export_serial.clone(),
            })
            .collect::<Vec<_>>();
        anyhow::ensure!(
            !tasks.is_empty(),
            "Enable an upload server with a glyph URL in meter settings first"
        );
        Ok(tasks)
    }
    pub fn chat(&self, id: u64) -> Result<Vec<chat::Message>> {
        Ok(self.chat_if_changed(id, None)?.unwrap_or_default())
    }
    pub(crate) fn chat_if_changed(
        &self, id: u64, previous: Option<(usize, Option<u64>)>,
    ) -> Result<Option<Vec<chat::Message>>> {
        let state = self
            .sessions
            .lock()
            .unwrap()
            .get(&id)
            .cloned()
            .context("Meter session is closed")?;
        let state = state.lock().unwrap();
        // Observe the change token and copy lines while holding the same lock.
        // Eviction can keep the length unchanged, so include the tail sequence.
        let key = (state.chats.len(), state.chats.back().map(|line| line.sequence));
        Ok((previous != Some(key)).then(|| state.chats.iter().cloned().collect()))
    }
    pub fn prepare_uploads(&self, id: u64) -> Result<Vec<UploadTask>> {
        let (path, settings) = self
            .preferences
            .lock()
            .unwrap()
            .get(&id)
            .cloned()
            .context("Meter session is closed")?;
        let state = self
            .sessions
            .lock()
            .unwrap()
            .get(&id)
            .cloned()
            .context("Meter session is closed")?;
        let history = path.parent().unwrap().join("history.json");
        let fight = state.lock().unwrap().document()?;
        let tasks = upload_tasks(fight, &upload_servers(&settings), &history, &self.export_serial);
        anyhow::ensure!(
            !tasks.is_empty(),
            "Enable an upload server in meter settings first"
        );
        Ok(tasks)
    }
    fn auto_upload_handler(
        &self,
        path: &Path,
        settings: &Preferences,
    ) -> Option<toolbox_meter::protocol::BossKilled> {
        let servers = upload_servers(settings);
        if servers.is_empty() {
            return None;
        }
        let history = path.parent()?.join("history.json");
        let serial = self.export_serial.clone();
        let worker = self.auto_uploads.clone();
        Some(Arc::new(move |state, target| {
            // Capture the killed target before another packet or GUI reset can
            // clear its combat data, independently of the selected encounter.
            let Ok(fight) = document::snapshot(
                &state.meter,
                &state.catalog,
                target,
                &document::ContextData {
                    server_name: state.server_name.clone(),
                    ..Default::default()
                },
            ) else {
                return Ok(());
            };
            worker.submit(upload_tasks(fight, &servers, &history, &serial))
        }))
    }
    pub fn reload_rules(&self) {
        self.evaluators.lock().unwrap().clear();
    }
    fn notifications(&self, id: u64, focused: bool) -> Result<Vec<events::Notify>> {
        let state = self
            .sessions
            .lock()
            .unwrap()
            .get(&id)
            .cloned()
            .context("Meter session is closed")?;
        let class = {
            // Also without news from the game: some alerts only wait for time to pass.
            let guard = state.lock().unwrap();
            guard
                .meter
                .me
                .and_then(|id| guard.meter.entities.get(id))
                .and_then(|entity| match entity.kind {
                    entity::Kind::Player { class, .. } => Some(class),
                    _ => None,
                })
                .unwrap_or(0)
        };
        let (path, settings) = self
            .preferences
            .lock()
            .unwrap()
            .get(&id)
            .cloned()
            .context("Meter session is closed")?;
        let needs_build = self
            .evaluators
            .lock()
            .unwrap()
            .get(&id)
            .is_none_or(|(previous, _)| *previous != class);
        let mut built = if needs_build {
            let root = path.parent().unwrap().join("resources/config/events");
            let mut rules = Vec::new();
            for name in std::iter::once("common".to_owned())
                .chain((class != 0).then(|| presentation::class_name(class).to_ascii_lowercase()))
            {
                let file = root.join(format!("events-{name}.xml"));
                if file.exists() {
                    // A mistake in one file must not silence the alerts of the other.
                    match std::fs::read_to_string(&file)
                        .map_err(anyhow::Error::from)
                        .and_then(|text| events::Rules::parse(&text))
                    {
                        Ok(read) => rules.extend(read.rules),
                        Err(error) => state.lock().unwrap().errors.push(format!(
                            "Alert rules events-{name}.xml: {error:#}"
                        )),
                    }
                }
            }
            Some(events::Evaluator::new(events::Rules { rules }))
        } else {
            None
        };
        let mut state = state.lock().unwrap();
        let mut evaluators = self.evaluators.lock().unwrap();
        if evaluators
            .get(&id)
            .is_none_or(|(previous, _)| *previous != class)
        {
            if let Some(evaluator) = built.take() {
                evaluators.insert(id, (class, evaluator));
            } else {
                return Ok(Vec::new());
            }
        }
        let now =
            UNIX_EPOCH_TICKS + (chrono::Utc::now().timestamp_millis() * TICKS_PER_MILLISECOND);
        let result = state.notifications(
            &mut evaluators.get_mut(&id).unwrap().1,
            now,
            focused,
            settings.advanced.notifications,
            settings.advanced.disable_party_event,
            settings.advanced.show_afk_events_ingame,
        );
        Ok(result)
    }
    pub fn prepare_export(&self, id: u64, kind: ExportKind) -> Result<ExportTask> {
        let (path, settings) = self
            .preferences
            .lock()
            .unwrap()
            .get(&id)
            .cloned()
            .context("Meter session is closed")?;
        let state = self
            .sessions
            .lock()
            .unwrap()
            .get(&id)
            .cloned()
            .context("Meter session is closed")?;
        let fight = state.lock().unwrap().document()?;
        let module = path.parent().context("Meter module directory missing")?;
        Ok(ExportTask {
            fight,
            settings: (*settings).clone(),
            resources: module.join("resources"),
            history: module.join("history.json"),
            kind,
            serial: self.export_serial.clone(),
        })
    }
    pub fn copy(
        &self,
        id: u64,
        index: usize,
        measure: impl Fn(&str) -> f64,
    ) -> Result<copy::Output> {
        let settings = self
            .preferences
            .lock()
            .unwrap()
            .get(&id)
            .map(|(_, settings)| settings.clone())
            .context("Meter session is closed")?;
        let preset = settings
            .hotkeys
            .copies
            .get(index)
            .context("Copy preset is unavailable")?;
        let state = self
            .sessions
            .lock()
            .unwrap()
            .get(&id)
            .cloned()
            .context("Meter session is closed")?;
        let state = state.lock().unwrap();
        Ok(state.copy_text(
            selection(&state, &settings),
            preset,
            settings.advanced.aggro_timer,
            settings.advanced.format_paste,
            measure,
        ))
    }
    pub fn contains(&self, id: u64) -> bool {
        self.sessions.lock().unwrap().contains_key(&id)
    }
    pub fn is_empty(&self) -> bool {
        self.sessions.lock().unwrap().is_empty()
    }
    pub fn encounter_report(&self, id: u64) -> Result<report::EncounterReport> {
        let (sid, state) = {
            let sessions = self.sessions.lock().unwrap();
            if id != 0 {
                sessions
                    .get(&id)
                    .map(|s| (id, s.clone()))
                    .context("Meter session is closed")?
            } else {
                sessions
                    .iter()
                    .next()
                    .map(|(&sid, s)| (sid, s.clone()))
                    .context("Meter session is closed")?
            }
        };
        let preferences = self
            .preferences
            .lock()
            .unwrap()
            .get(&sid)
            .map(|(_, settings)| settings.clone())
            .unwrap_or_else(|| Arc::new(Preferences::default()));
        let state = state.lock().unwrap();
        state
            .encounter_report(selection(&state, &preferences))
            .context("Select a boss encounter first")
    }
    pub fn player_report_with_key(
        &self,
        id: u64,
        server: u32,
        player: u32,
    ) -> Result<(report::PlayerReport, SessionPollKey)> {
        let state = self
            .sessions
            .lock()
            .unwrap()
            .get(&id)
            .cloned()
            .context("Meter session is closed")?;
        let prefs_seq = self.prefs_seq.load(Ordering::Acquire);
        let preferences = self
            .preferences
            .lock()
            .unwrap()
            .get(&id)
            .map(|(_, settings)| settings.clone())
            .unwrap_or_else(|| Arc::new(Preferences::default()));
        let state = state.lock().unwrap();
        let key = Self::poll_key_from_state(&state, prefs_seq);
        let report = state
            .player_report(
                entity::PlayerKey { server, player },
                selection(&state, &preferences),
            )
            .context("Player has no records in this encounter")?;
        Ok((report, key))
    }
    pub fn player_logs(
        &self,
        id: u64,
        server: u32,
        player: u32,
        received: bool,
        offset: usize,
        limit: usize,
        mask: u8,
    ) -> Result<Vec<report::LogRow>> {
        let state = self
            .sessions
            .lock()
            .unwrap()
            .get(&id)
            .cloned()
            .context("Meter session is closed")?;
        let preferences = self
            .preferences
            .lock()
            .unwrap()
            .get(&id)
            .map(|(_, settings)| settings.clone())
            .unwrap_or_else(|| Arc::new(Preferences::default()));
        let state = state.lock().unwrap();
        Ok(state.player_logs(
            entity::PlayerKey { server, player },
            selection(&state, &preferences),
            received,
            offset,
            limit,
            mask,
        ))
    }
    fn catalog(&self, root: &Path, region: &str) -> Result<Arc<Catalog>> {
        let key = root.join(region);
        let mut caches = self.catalogs.lock().unwrap();
        if let Some(value) = caches.get(&key).and_then(Weak::upgrade) {
            return Ok(value);
        }
        let value = Arc::new(Catalog::load_region(root, region)?);
        #[cfg(feature="memory-profile")]
        crate::memory_profile::register(&value);
        caches.insert(key, Arc::downgrade(&value));
        Ok(value)
    }
    fn poll_key_from_state(state: &State, prefs_seq: u64) -> SessionPollKey {
        SessionPollKey {
            packet_count: state.packet_count,
            reset_seq: state.reset_seq,
            mutation_seq: state.meter.mutation_seq,
            current_boss: state.meter.current_boss,
            prefs_seq,
            has_live_boss_timers: state.has_live_hud_timers(),
        }
    }
    pub fn session_poll_key(&self, id: u64) -> Option<SessionPollKey> {
        let state = self.sessions.lock().unwrap().get(&id).cloned()?;
        let prefs_seq = self.prefs_seq.load(Ordering::Acquire);
        let state = state.lock().unwrap();
        Some(Self::poll_key_from_state(&state, prefs_seq))
    }
    pub fn poll_batch(
        &self,
        prev_keys: &[(u64, SessionPollKey)],
        foreground_pid: u32,
    ) -> PollBatch {
        let sessions: Vec<_> = self
            .sessions
            .lock()
            .unwrap()
            .iter()
            .map(|(id, state)| (*id, state.clone()))
            .collect();
        if sessions.is_empty() {
            return PollBatch {
                keys: Vec::new(),
                views: (!prev_keys.is_empty()).then(Vec::new),
                pending_inspect: Vec::new(),
                notifications: Vec::new(),
            };
        }
        let prefs_seq = self.prefs_seq.load(Ordering::Acquire);
        let mut keys = Vec::with_capacity(sessions.len());
        let mut any_live_timers = false;
        for (id, state) in &sessions {
            let guard = state.lock().unwrap();
            let key = Self::poll_key_from_state(&guard, prefs_seq);
            any_live_timers |= key.has_live_boss_timers;
            keys.push((*id, key));
        }
        let views = (any_live_timers || keys.as_slice() != prev_keys).then(|| {
            let now_ticks =
                UNIX_EPOCH_TICKS + chrono::Utc::now().timestamp_millis() * TICKS_PER_MILLISECOND;
            sessions
                .iter()
                .map(|(id, state)| self.snapshot_session_with_key(*id, state, now_ticks).0)
                .collect()
        });
        let first_id = sessions[0].0;
        let pending_inspect = self.take_pending_inspect(first_id);
        let first_pid = self
            .pids
            .lock()
            .unwrap()
            .get(&first_id)
            .copied()
            .unwrap_or(0);
        let notifications = self
            .notifications(first_id, foreground_pid == first_pid)
            .unwrap_or_default();
        PollBatch {
            keys,
            views,
            pending_inspect,
            notifications,
        }
    }
    pub fn snapshot_one_with_key(&self, id: u64) -> Option<(View, SessionPollKey)> {
        let state = self.sessions.lock().unwrap().get(&id).cloned()?;
        let now_ticks =
            UNIX_EPOCH_TICKS + chrono::Utc::now().timestamp_millis() * TICKS_PER_MILLISECOND;
        Some(self.snapshot_session_with_key(id, &state, now_ticks))
    }
    pub fn snapshot_one(&self, id: u64) -> Option<View> {
        self.snapshot_one_with_key(id).map(|(view, _)| view)
    }
    pub fn snapshot(&self) -> Vec<View> {
        let sessions: Vec<_> = self
            .sessions
            .lock()
            .unwrap()
            .iter()
            .map(|(id, state)| (*id, state.clone()))
            .collect();
        if sessions.is_empty() {
            return Vec::new();
        }
        let now_ticks =
            UNIX_EPOCH_TICKS + chrono::Utc::now().timestamp_millis() * TICKS_PER_MILLISECOND;
        sessions
            .into_iter()
            .map(|(id, state)| self.snapshot_session_with_key(id, &state, now_ticks).0)
            .collect()
    }
    fn snapshot_session_with_key(
        &self,
        id: u64,
        state: &Arc<Mutex<State>>,
        now_ticks: i64,
    ) -> (View, SessionPollKey) {
        let prefs_seq = self.prefs_seq.load(Ordering::Acquire);
        let preferences = SharedPreferences(
            self.preferences
                .lock()
                .unwrap()
                .get(&id)
                .map(|(_, settings)| settings.clone())
                .unwrap_or_else(|| Arc::new(Preferences::default())),
        );
        let game_pid = self.pids.lock().unwrap().get(&id).copied().unwrap_or(0);
        let state = state.lock().unwrap();
        let poll_key = Self::poll_key_from_state(&state, prefs_seq);
        let selection = selection(&state, &preferences);
        let cache_key = SummaryCacheKey {
            packet_count: state.packet_count,
            reset_seq: state.reset_seq,
            mutation_seq: state.meter.mutation_seq,
            current_boss: state.meter.current_boss,
            selection,
            options: state.meter.options.clone(),
        };
        let cached = {
            let cache = self.summary_cache.lock().unwrap();
            cache
                .get(&id)
                .filter(|(key, _, _)| *key == cache_key)
                .map(|(_, summary, encounters)| (summary.clone(), encounters.clone()))
        };
        let (summary, encounters) = if let Some(hit) = cached {
            hit
        } else {
            let mut summary = state.meter.ui_summary(selection);
            // Asura's compact window enumerates PlayerDamageInformation,
            // not actors who only healed, received damage or cast a skill.
            summary.players.retain(|player| player.damage.hits > 0);
            let summary = Arc::new(summary);
            let encounters: Arc<[EncounterView]> = state
                .meter
                .entities
                .all()
                .filter(|entity| entity.is_boss() && state.meter.has_hits_on(entity.id))
                .map(|entity| EncounterView {
                    id: entity.id,
                    name: entity.name.clone(),
                    area: state.npc_area(entity.id),
                })
                .collect();
            self.summary_cache.lock().unwrap().insert(
                id,
                (cache_key, summary.clone(), encounters.clone()),
            );
            (summary, encounters)
        };
        let me_name = state
            .meter
            .me
            .and_then(|id| state.meter.entities.get(id))
            .map(|entity| entity.name.clone())
            .unwrap_or_default();
        let bosses = state.hud(now_ticks);
        let active_boss = state
            .meter
            .current_boss
            .and_then(|id| {
                state
                    .active_fight_bosses
                    .contains(&id)
                    .then(|| bosses.iter().find(|boss| boss.id == id))
                    .flatten()
            })
            .or_else(|| {
                bosses
                    .iter()
                    .find(|boss| state.active_fight_bosses.contains(&boss.id) && boss.hp > 0)
            });
        let in_combat = active_boss.is_some();
        let location_tuple = state
            .location
            .or_else(|| state.catalog.location_for_continent(state.current_zone));
        let server_name = {
            let trimmed = state
                .server_name
                .strip_suffix(" (ExitLag)")
                .unwrap_or(&state.server_name)
                .trim();
            if !trimmed.is_empty() {
                trimmed.to_string()
            } else {
                state
                    .catalog
                    .servers
                    .get(&state.server)
                    .cloned()
                    .unwrap_or_default()
            }
        };
        let is_raid = state.is_raid;
        let reset_seq = state.reset_seq;
        let party_size = state
            .party
            .len()
            .max(
                state
                    .meter
                    .entities
                    .all()
                    .filter(|entity| entity.is_party() && entity.alive)
                    .count(),
            )
            .max(1);
        let view = View {
            id,
            server_name,
            me_name,
            me_class: state
                .meter
                .me
                .and_then(|id| state.meter.entities.get(id))
                .and_then(|entity| match entity.kind {
                    entity::Kind::Player { class, .. } => Some(class),
                    _ => None,
                })
                .unwrap_or(0),
            me_level: state
                .meter
                .me
                .and_then(|id| state.meter.entities.get(id))
                .map_or(0, |entity| entity.level),
            party_size,
            bosses,
            game_pid,
            paused: state.user_paused,
            awaiting_map: state.meter.paused && !state.user_paused,
            overloaded: state.overloaded,
            enraged: state
                .meter
                .current_boss
                .and_then(|target| state.meter.buffs.get(&(target, 8888888)))
                .is_some_and(|timeline| {
                    summary.begin.zip(summary.end).is_some_and(|(begin, end)| {
                        timeline.active_at_end(begin, end)
                    })
                }),
            packets: state.packet_count,
            own_player: state
                .meter
                .me
                .and_then(|id| state.meter.entities.get(id))
                .and_then(|entity| entity.player()),
            preferences,
            encounters,
            boss_area: state
                .meter
                .current_boss
                .map(|id| {
                    let area = state.npc_area(id);
                    if !area.is_empty() {
                        area
                    } else {
                        location_tuple
                            .and_then(|loc| state.catalog.section_name(loc))
                            .unwrap_or_default()
                            .to_string()
                    }
                })
                .unwrap_or_else(|| "Total damage".into()),
            summary,
            errors: state.errors.clone(),
            missing: state.missing.clone(),
            current_boss: state.meter.current_boss,
            boss_name: state
                .meter
                .current_boss
                .and_then(|id| state.meter.entities.get(id))
                .map(|entity| entity.name.clone())
                .unwrap_or_else(|| "Total encounter".into()),
            is_raid,
            reset_seq,
            in_combat,
        };
        (view, poll_key)
    }
    pub fn action(&self, id: u64, action: &str) -> Result<()> {
        let state = self
            .sessions
            .lock()
            .unwrap()
            .get(&id)
            .cloned()
            .context("Meter session is closed")?;
        let mut state = state.lock().unwrap();
        match action {
            "pause" => {
                state.user_paused = true;
                state.set_paused(true);
            }
            "resume" => state.user_paused = false,
            "reset" => state.reset(),
            "reset-current" => state.reset_current(),
            _ if action.starts_with("target:") => {
                let id: u64 = action[7..].parse()?;
                anyhow::ensure!(
                    id == 0
                        || state
                            .meter
                            .entities
                            .get(id)
                            .is_some_and(|entity| entity.is_boss()),
                    "Unknown encounter"
                );
                state.meter.current_boss = (id != 0).then_some(id);
            }
            _ => anyhow::bail!("Unknown meter action"),
        };
        Ok(())
    }
    pub fn configure(&self, id: u64, settings: Preferences) -> Result<()> {
        self.configure_live(id, settings, true)
    }
    pub fn configure_live(&self, id: u64, settings: Preferences, save: bool) -> Result<()> {
        settings.validate()?;
        let targets: Vec<(u64, Arc<Mutex<State>>)> = {
            let sessions = self.sessions.lock().unwrap();
            if id != 0 {
                if let Some(state) = sessions.get(&id) {
                    vec![(id, state.clone())]
                } else {
                    sessions.iter().map(|(&sid, s)| (sid, s.clone())).collect()
                }
            } else {
                sessions.iter().map(|(&sid, s)| (sid, s.clone())).collect()
            }
        };
        anyhow::ensure!(!targets.is_empty(), "Meter session is closed");
        let mut prefs = self.preferences.lock().unwrap();
        let save_path = prefs
            .get(&id)
            .or_else(|| prefs.values().next())
            .map(|(path, _)| path.clone())
            .context("Meter configuration is unavailable")?;
        if save {
            crate::desktop::write_json(&save_path, &settings)?;
        }
        let shared_settings = Arc::new(settings);
        for (sid, state) in targets {
            let path = prefs
                .get(&sid)
                .map(|(path, _)| path.clone())
                .unwrap_or_else(|| save_path.clone());
            {
                let mut state = state.lock().unwrap();
                state.meter.options = shared_settings.combat.clone();
                state.gauge_only = shared_settings.detect_bosses_by_gauge;
                state.ignore_packets_threshold =
                    shared_settings.advanced.ignore_packets_threshold;
                state.auto_disable_chat_when_overloaded =
                    shared_settings.advanced.auto_disable_chat_when_overloaded;
                state.copy_inspect = shared_settings.advanced.copy_inspect;
                state.presence.show_party = shared_settings.advanced.rich_party;
                state.on_boss_killed = self.auto_upload_handler(&path, &shared_settings);
                apply_worker_priority(state.worker_handle, shared_settings.advanced.low_priority);
            }
            prefs.insert(sid, (path, shared_settings.clone()));
        }
        self.prefs_seq.fetch_add(1, Ordering::Release);
        self.presence_config_seq.fetch_add(1, Ordering::Release);
        Ok(())
    }
}
fn upload_servers(settings: &Preferences) -> Vec<preferences::Server> {
    settings.advanced.servers.iter()
        .filter(|server| server.enabled && !server.upload_url.trim().is_empty())
        .cloned()
        .collect()
}

fn upload_tasks(
    fight: document::Fight,
    servers: &[preferences::Server],
    history: &Path,
    serial: &Arc<Mutex<()>>,
) -> Vec<UploadTask> {
    let fight = Arc::new(fight);
    servers.iter().cloned().map(|server| UploadTask {
        fight: fight.clone(),
        server,
        history: history.to_owned(),
        serial: serial.clone(),
    }).collect()
}
fn selection(state: &State, preferences: &Preferences) -> Selection {
    state.meter.current_boss.map_or(Selection::All, |id| {
        if preferences.appearance.show_adds {
            Selection::TimedTarget(id)
        } else {
            Selection::Target(id)
        }
    })
}
fn apply_worker_priority(handle: Option<usize>, low_priority: bool) {
    #[cfg(windows)]
    if let Some(raw) = handle.filter(|raw| *raw != 0) {
        unsafe {
            use windows_sys::Win32::System::Threading::{
                SetThreadPriority, THREAD_PRIORITY_BELOW_NORMAL, THREAD_PRIORITY_NORMAL,
            };
            SetThreadPriority(
                raw as _,
                if low_priority {
                    THREAD_PRIORITY_BELOW_NORMAL
                } else {
                    THREAD_PRIORITY_NORMAL
                },
            );
        }
    }
    #[cfg(not(windows))]
    let _ = (handle, low_priority);
}
pub(crate) fn install(
    root: &Path,
    runtime: &mut Runtime,
    owner: &Owner,
    dispatch: &mut Dispatch,
    chat: Arc<Chat>,
    clock: Millis,
    services: &Services,
) -> Result<Port> {
    let module = root.join("modules/shinra-meter-asura");
    let settings_path = module.join("config.json");
    let settings = if settings_path.exists() {
        Settings::load(&settings_path)?
    } else {
        let original = module.join("resources/config/window.xml");
        if original.exists() {
            Settings::import_window_xml(&std::fs::read_to_string(original)?)?
        } else {
            Settings::default()
        }
    };
    // Preview label files are explicit local assets. No runtime downloads.
    let region = if settings.language == "Auto" {
        "EU-EN"
    } else {
        &settings.language
    };
    let registry = services.logger.meter.clone();
    let catalog = registry.catalog(&module.join("resources/data"), region)?;
    let poll_catalog = catalog.clone();
    let time = clock.clone();
    let session = Session::install_with_tag(
        dispatch,
        catalog,
        services
            .client
            .as_ref()
            .and_then(|client| client.server_id.as_u64())
            .unwrap_or(0) as u32,
        settings.combat.clone(),
        Arc::new(move || {
            UNIX_EPOCH_TICKS.saturating_add(
                (time)().min(i64::MAX as u64 / TICKS_PER_MILLISECOND as u64) as i64
                    * TICKS_PER_MILLISECOND,
            )
        }),
        owner.hook_tag().into(),
    )?;
    let state = session.state.clone();
    #[cfg(feature = "memory-profile")]
    crate::memory_profile::register(&state);
    {
        let mut state = state.lock().unwrap();
        state.server_name = services
            .client
            .as_ref()
            .map(|client| client.server_name.clone())
            .unwrap_or_default();
        state.gauge_only = settings.detect_bosses_by_gauge;
        state.ignore_packets_threshold = settings.advanced.ignore_packets_threshold;
        state.auto_disable_chat_when_overloaded =
            settings.advanced.auto_disable_chat_when_overloaded;
        state.copy_inspect = settings.advanced.copy_inspect;
        state.presence.show_party = settings.advanced.rich_party;
        state.on_boss_killed = registry.auto_upload_handler(&settings_path, &settings);
        apply_worker_priority(state.worker_handle, settings.advanced.low_priority);
    }
    let connected = Arc::downgrade(&state);
    runtime.on(owner, "toolbox.connection.connected", false, move |_, _, _| {
        if let Some(state) = connected.upgrade() {
            let mut guard = state.lock().unwrap();
            guard.presence.connected();
            guard.presence_seq.fetch_add(1, Ordering::Release);
        }
        Ok(())
    })?;
    let id = registry.next.fetch_add(1, Ordering::Relaxed) + 1;
    if let Some(model) = &services.model {
        let _ = model.initialize(dispatch, "glyphs");
        registry
            .glyphs
            .lock()
            .unwrap()
            .insert(id, model.glyphs.clone());
    }
    registry.pids.lock().unwrap().insert(
        id,
        services.client.as_ref().map_or(0, |client| client.game_pid),
    );
    let session_presence_seq = state.lock().unwrap().presence_seq.clone();
    registry
        .presence_seqs
        .lock()
        .unwrap()
        .insert(id, session_presence_seq);
    let shared_settings = Arc::new(settings);
    registry.sessions.lock().unwrap().insert(id, state.clone());
    registry
        .preferences
        .lock()
        .unwrap()
        .insert(id, (settings_path.clone(), shared_settings.clone()));
    registry.prefs_seq.fetch_add(1, Ordering::Release);
    registry.presence_config_seq.fetch_add(1, Ordering::Release);
    chat.log("[Shinra] Native preview attached. Full feature parity is still in progress.");
    let commands = registry.clone();
    runtime.register_command(owner, &["shinra", "meter"], move |_, _, args| {
        if let Some(action) = args
            .first()
            .filter(|action| matches!(action.as_str(), "pause" | "resume" | "reset"))
        {
            commands.action(id, action)?;
        }
        Ok(serde_json::to_value(commands.snapshot())?)
    })?;
    let cleanup_registry = registry.clone();
    let cleanup_state = state.clone();
    let poll_registry = registry.clone();
    let poll_state = state.clone();
    let poll_has_ended = state.lock().unwrap().has_ended_bosses.clone();
    let poll_module = module.clone();
    let poll_observer = session.observer();
    let time = clock;
    // Hooks carry the Runtime Owner tag and are removed by ordinary unload.
    // No external meter process or CLR is retained by this port.
    Ok(Port {
        owner: owner.clone(),
        settings: None,
        save: false,
        cleanup: Some(Arc::new(move || {
            let settings = cleanup_registry
                .preferences
                .lock()
                .unwrap()
                .remove(&id)
                .map(|(_, settings)| settings)
                .unwrap_or_else(|| shared_settings.clone());
            settings_save(&settings_path, &settings, &cleanup_state);
            {
                let mut guard = cleanup_state.lock().unwrap();
                guard.closed = true;
                guard.presence_seq.fetch_add(1, Ordering::Release);
            }
            cleanup_registry.sessions.lock().unwrap().remove(&id);
            cleanup_registry.presence_seqs.lock().unwrap().remove(&id);
            cleanup_registry.glyphs.lock().unwrap().remove(&id);
            cleanup_registry.pids.lock().unwrap().remove(&id);
            cleanup_registry.summary_cache.lock().unwrap().remove(&id);
            cleanup_registry.prefs_seq.fetch_add(1, Ordering::Release);
            cleanup_registry
                .presence_config_seq
                .fetch_add(1, Ordering::Release);
        })),
        poll: Some(Arc::new(move |_| {
            let ticks = UNIX_EPOCH_TICKS.saturating_add(
                (time)().min(i64::MAX as u64 / TICKS_PER_MILLISECOND as u64) as i64
                    * TICKS_PER_MILLISECOND,
            );
            poll_observer.tick(ticks);
            if !poll_has_ended.swap(false, Ordering::AcqRel) {
                return Ok(());
            }
            let ended: Vec<u64> = poll_state
                .lock()
                .unwrap()
                .ended_bosses
                .drain(..)
                .collect();
            if !ended.is_empty() {
                let settings = poll_registry
                    .preferences
                    .lock()
                    .unwrap()
                    .get(&id)
                    .map(|(_, settings)| settings.clone());
                if let Some(settings) = settings {
                    let mut kinds = Vec::new();
                    if settings.advanced.export_excel {
                        kinds.push(ExportKind::Excel);
                    }
                    if settings.advanced.export_json {
                        kinds.push(ExportKind::Json);
                    }
                    if settings.advanced.export_packet_logs {
                        kinds.push(ExportKind::Packets);
                    }
                    if !kinds.is_empty() {
                        let mut fights = Vec::new();
                        {
                            let state = poll_state.lock().unwrap();
                            for boss_id in ended {
                                if let Ok(fight) = toolbox_meter::document::snapshot(
                                    &state.meter,
                                    &poll_catalog,
                                    boss_id,
                                    &toolbox_meter::document::ContextData {
                                        server_name: state.server_name.clone(),
                                        ..Default::default()
                                    },
                                ) {
                                    fights.push(fight);
                                }
                            }
                        }
                        if !fights.is_empty() {
                            let resources = poll_module.join("resources");
                            let history = poll_module.join("history.json");
                            let serial = poll_registry.export_serial.clone();
                            std::thread::spawn(move || {
                                for fight in fights {
                                    for &kind in &kinds {
                                        let _ = (ExportTask {
                                            fight: fight.clone(),
                                            settings: (*settings).clone(),
                                            resources: resources.clone(),
                                            history: history.clone(),
                                            kind,
                                            serial: serial.clone(),
                                        })
                                        .execute();
                                    }
                                }
                            });
                        }
                    }
                }
            }
            Ok(())
        })),
        save_state: None,
        restore_state: None,
    })
}
fn settings_save(path: &Path, initial: &Settings, state: &Arc<Mutex<State>>) {
    let mut saved = initial.clone();
    saved.combat = state.lock().unwrap().meter.options.clone();
    let _ = crate::desktop::write_json(path, &saved);
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn preview_module_attaches_owned_hooks_and_releases_registry_on_session_drop() {
        use crate::{
            camera::CameraStore,
            profile::{Module, Profile},
            session::ModSession,
            transport::ConnectionHandler,
        };
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("profile");
        crate::profile::init_demo(&root).unwrap();
        let mut profile = Profile::load(&root).unwrap();
        profile.camera_enabled = false;
        profile.protocol_version = 376012;
        profile.minor_patch_version = 2;
        profile.modules.push(Module {
            id: "shinra-meter-asura".into(),
            enabled: true,
            implementation: "native-preview".into(),
            source_hash: String::new(),
            settings_hash: String::new(),
            dependencies: vec![],
            conflicts: vec![],
            reason: "Explicit native preview test".into(),
            command_prefix: "shinra".into(),
            reloadable: false,
        });
        profile.ensure_startable().unwrap();
        let data = root.join("modules/shinra-meter-asura/resources/data");
        std::fs::create_dir_all(data.join("monsters")).unwrap();
        std::fs::create_dir_all(data.join("skills")).unwrap();
        std::fs::write(data.join("monsters/monsters-EU-EN.xml"),"<Zones><Zone id=\"1\" name=\"Fixture\"><Monster id=\"1\" name=\"Boss\" isBoss=\"true\" hp=\"1000\"/></Zone></Zones>").unwrap();
        std::fs::write(
            data.join("skills/skills-EU-EN.tsv"),
            "10100\tCommon\tCommon\tLancer\tFixture skill\tFalse\t\ticon\n",
        )
        .unwrap();
        let Some(source) = crate::test_env::reference_dir() else {
            return;
        };
        let catalog =
            Arc::new(toolbox_core::ProtocolCatalog::load(&source.join("data"), "pc", 100).unwrap());
        let connection = toolbox_core::ProxyConnection::new(
            catalog,
            Arc::new(toolbox_core::PaddingTable::default()),
            376012,
            100,
            2,
            "pc",
            false,
        );
        let mut session = ModSession::new(
            &root,
            &profile,
            connection,
            CameraStore::load(&root.join("camera-control.json")).unwrap(),
            Arc::new(|_| Ok(())),
            "eme",
            "live",
        )
        .unwrap();
        let registry = session.logger.meter.clone();
        assert_eq!(registry.snapshot().len(), 1);
        assert!(registry.discord_activity().is_none(), "allocated sessions must wait for upstream connect");
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let socket = std::net::TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        let _peer = listener.accept().unwrap();
        session.connected(&socket).unwrap();
        let lobby = registry.discord_activity().unwrap();
        assert_eq!(lobby["assets"]["large_image"], "tera_default");
        assert!(lobby.get("timestamps").is_none());
        assert!(session
            .active_modules()
            .contains(&"shinra-meter-asura".into()));
        let id = registry.snapshot()[0].id;
        let mut changed = registry.snapshot()[0].preferences.to_owned_preferences();
        changed.scale = 1.4;
        changed.appearance.main_opacity = 0.72;
        changed.appearance.tank_metrics[2] = presentation::Metric::Deaths;
        changed.advanced.notifications = false;
        registry.configure(id, changed).unwrap();
        assert!(registry.discord_activity().is_some(), "alerts and the Discord status are separate switches");
        let mut changed = registry.snapshot()[0].preferences.to_owned_preferences();
        changed.advanced.rich_presence = false;
        registry.configure(id, changed).unwrap();
        assert!(registry.discord_activity().is_none(), "live preferences must clear a connected session");
        let mut changed = registry.snapshot()[0].preferences.to_owned_preferences();
        changed.advanced.notifications = true;
        changed.advanced.rich_presence = true;
        registry.configure(id, changed).unwrap();
        assert!(registry.discord_activity().is_some());
        registry.action(id, "pause").unwrap();
        assert!(registry.snapshot()[0].paused);
        registry.action(id, "resume").unwrap();
        assert!(registry.snapshot()[0].awaiting_map);
        assert!(!registry.snapshot()[0].paused);
        let mut invalid = registry.snapshot()[0].preferences.to_owned_preferences();
        invalid.scale = 0.;
        assert!(registry.configure(id, invalid).is_err());
        drop(session);
        assert!(registry.snapshot().is_empty());
        assert!(registry.discord_activity().is_none());
        let saved = Settings::load(&root.join("modules/shinra-meter-asura/config.json")).unwrap();
        assert!(!saved.legacy.contains_key("autoupdate"));
        assert_eq!(saved.scale, 1.4);
        assert_eq!(saved.appearance.main_opacity, 0.72);
        assert_eq!(
            saved.appearance.tank_metrics[2],
            presentation::Metric::Deaths
        );
    }

    #[test]
    fn default_allowed_areas_inspect_and_glyph_upload_tasks() {
        use crate::{
            camera::CameraStore,
            profile::{Module, Profile},
            session::ModSession,
        };
        let areas = crate::shinra_files::default_allowed_areas();
        assert!(areas
            .as_array()
            .is_some_and(|rows| rows.iter().any(|row| row["AreaId"] == 950)));

        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("profile");
        crate::profile::init_demo(&root).unwrap();
        let mut profile = Profile::load(&root).unwrap();
        profile.camera_enabled = false;
        profile.protocol_version = 376012;
        profile.minor_patch_version = 2;
        profile.modules.push(Module {
            id: "shinra-meter-asura".into(),
            enabled: true,
            implementation: "native-preview".into(),
            source_hash: String::new(),
            settings_hash: String::new(),
            dependencies: vec![],
            conflicts: vec![],
            reason: "Glyph/inspect test".into(),
            command_prefix: "shinra".into(),
            reloadable: false,
        });
        profile.ensure_startable().unwrap();
        let data = root.join("modules/shinra-meter-asura/resources/data");
        std::fs::create_dir_all(data.join("monsters")).unwrap();
        std::fs::create_dir_all(data.join("skills")).unwrap();
        std::fs::write(data.join("monsters/monsters-EU-EN.xml"), "<Zones/>").unwrap();
        std::fs::write(data.join("skills/skills-EU-EN.tsv"), "").unwrap();
        let Some(source) = crate::test_env::reference_dir() else {
            return;
        };
        let catalog =
            Arc::new(toolbox_core::ProtocolCatalog::load(&source.join("data"), "pc", 100).unwrap());
        let connection = toolbox_core::ProxyConnection::new(
            catalog,
            Arc::new(toolbox_core::PaddingTable::default()),
            376012,
            100,
            2,
            "pc",
            false,
        );
        let session = ModSession::new(
            &root,
            &profile,
            connection,
            CameraStore::load(&root.join("camera-control.json")).unwrap(),
            Arc::new(|_| Ok(())),
            "eme",
            "live",
        )
        .unwrap();
        let registry = session.logger.meter.clone();
        let id = registry.snapshot()[0].id;
        assert!(registry.prepare_glyph_uploads(id).is_err());

        let state = registry.sessions.lock().unwrap().get(&id).cloned().unwrap();
        {
            let mut guard = state.lock().unwrap();
            guard.pending_inspect.push_back("AllyPlayer".into());
            guard.meter.spawn(entity::Entity::new(
                10,
                "Hero",
                entity::Kind::Player {
                    key: entity::PlayerKey {
                        server: 1,
                        player: 42,
                    },
                    class: 2,
                    party: true,
                },
            ));
            guard.meter.me = Some(10);
        }
        assert_eq!(registry.take_pending_inspect(id), vec!["AllyPlayer"]);
        assert!(registry.take_pending_inspect(id).is_empty());

        let mut prefs = registry.snapshot()[0].preferences.to_owned_preferences();
        prefs.advanced.servers.push(preferences::Server {
            enabled: true,
            glyph_url: "https://example.invalid/glyph".into(),
            ..Default::default()
        });
        registry.configure(id, prefs).unwrap();
        let tasks = registry.prepare_glyph_uploads(id).unwrap();
        assert!(!tasks.is_empty());
        assert_eq!(tasks[0].payload["playerName"], "Hero");
        assert_eq!(tasks[0].payload["playerId"], 42);
        assert_eq!(tasks[0].payload["playerClass"], "Lancer");
        drop(session);
    }

    #[test]
    fn finished_boss_upload_uses_frozen_timer_and_survives_reset() {
        use crate::{
            camera::CameraStore,
            profile::{Module, Profile},
            session::ModSession,
        };
        use std::{
            io::{BufRead, BufReader, Read, Write},
            net::TcpListener,
            time::{Duration, Instant},
        };
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("profile");
        crate::profile::init_demo(&root).unwrap();
        let mut profile = Profile::load(&root).unwrap();
        profile.camera_enabled = false;
        profile.protocol_version = 376012;
        profile.minor_patch_version = 2;
        profile.modules.push(Module {
            id: "shinra-meter-asura".into(),
            enabled: true,
            implementation: "native-preview".into(),
            source_hash: String::new(),
            settings_hash: String::new(),
            dependencies: vec![],
            conflicts: vec![],
            reason: "Frozen meter timer test".into(),
            command_prefix: "shinra".into(),
            reloadable: false,
        });
        profile.ensure_startable().unwrap();
        let data = root.join("modules/shinra-meter-asura/resources/data");
        std::fs::create_dir_all(data.join("monsters")).unwrap();
        std::fs::create_dir_all(data.join("skills")).unwrap();
        std::fs::write(
            data.join("monsters/monsters-EU-EN.xml"),
            "<Zones><Zone id=\"100\" name=\"Arena\"><Monster id=\"1\" name=\"Boss\" isBoss=\"true\" hp=\"10000\"/></Zone></Zones>",
        )
        .unwrap();
        std::fs::write(
            data.join("skills/skills-EU-EN.tsv"),
            "10100\tCommon\tCommon\tLancer\tHit\tFalse\t\ticon\n",
        )
        .unwrap();
        let Some(source) = crate::test_env::reference_dir() else {
            return;
        };
        let catalog =
            Arc::new(toolbox_core::ProtocolCatalog::load(&source.join("data"), "pc", 100).unwrap());
        let connection = toolbox_core::ProxyConnection::new(
            catalog,
            Arc::new(toolbox_core::PaddingTable::default()),
            376012,
            100,
            2,
            "pc",
            false,
        );
        let session = ModSession::new(
            &root,
            &profile,
            connection,
            CameraStore::load(&root.join("camera-control.json")).unwrap(),
            Arc::new(|_| Ok(())),
            "eme",
            "live",
        )
        .unwrap();
        let registry = session.logger.meter.clone();
        let id = registry.snapshot()[0].id;
        let mut prefs = registry.snapshot()[0].preferences.to_owned_preferences();
        prefs.advanced.aggro_timer = true;
        registry.configure(id, prefs).unwrap();

        let state = registry.sessions.lock().unwrap().get(&id).cloned().unwrap();
        {
            let mut guard = state.lock().unwrap();
            guard.meter.spawn(entity::Entity::new(
                1,
                "Hero",
                entity::Kind::Player {
                    key: entity::PlayerKey {
                        server: 1,
                        player: 42,
                    },
                    class: 1,
                    party: true,
                },
            ));
            let mut boss = entity::Entity::new(
                10,
                "Boss",
                entity::Kind::Npc {
                    zone: 100,
                    template: 1,
                    boss: true,
                },
            );
            boss.hp = 8000;
            boss.max_hp = 10000;
            boss.alive = true;
            guard.meter.spawn(boss);
            guard.active_fight_bosses.insert(10);
            guard.fight_started = Some(1_700_000_000);
            guard.meter.me = Some(1);
            // Aggro happened at t = 5s, damage occurred at t = 10s and t = 25s.
            guard.meter.npc_status(10, 1, 50_000_000);
            guard.meter.npc_status(10, 0, 100_000_000);
            guard
                .meter
                .skill_hit(toolbox_meter::combat::SkillHit {
                    time: 100_000_000,
                    source: 1,
                    owner: 0,
                    target: 10,
                    amount: 1000,
                    skill: 10100,
                    flags: 1,
                    critical: false,
                })
                .unwrap();
            guard
                .meter
                .skill_hit(toolbox_meter::combat::SkillHit {
                    time: 250_000_000,
                    source: 1,
                    owner: 0,
                    target: 10,
                    amount: 2000,
                    skill: 10100,
                    flags: 1,
                    critical: false,
                })
                .unwrap();
        }

        let view = &registry.snapshot()[0];
        assert_eq!(view.summary.begin, Some(100_000_000));
        assert_eq!(view.summary.end, Some(250_000_000));
        assert_eq!(view.summary.interval(), 150_000_000); // frozen at 15s, not wall-clock time

        let report = registry.encounter_report(id).unwrap();
        assert_eq!(report.begin, 100_000_000);
        assert_eq!(report.end, 250_000_000);

        let server = TcpListener::bind("127.0.0.1:0").unwrap();
        server.set_nonblocking(true).unwrap();
        let endpoint = format!("http://{}", server.local_addr().unwrap());
        let mock = std::thread::spawn(move || {
            for (method, path, response) in [
                ("GET", "/whitelist", r#"[{"AreaId":100,"BossIds":[1]}]"#),
                ("GET", "/api/shinra/servertime", "{}"),
                ("POST", "/upload", r#"{"id":"https://example.test/report"}"#),
            ] {
                let deadline = Instant::now() + Duration::from_secs(5);
                let mut socket = loop {
                    match server.accept() {
                        Ok((socket, _)) => break socket,
                        Err(error) if error.kind() == std::io::ErrorKind::WouldBlock
                            && Instant::now() < deadline =>
                        {
                            std::thread::sleep(Duration::from_millis(5));
                        }
                        Err(error) => panic!("Waiting on {method} {path}: {error}"),
                    }
                };
                socket.set_nonblocking(false).unwrap();
                socket.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
                let mut request = BufReader::new(&mut socket);
                let mut line = String::new();
                request.read_line(&mut line).unwrap();
                assert!(line.starts_with(&format!("{method} {path} ")));
                let mut length = 0;
                loop {
                    line.clear();
                    assert_ne!(request.read_line(&mut line).unwrap(), 0);
                    if line == "\r\n" {
                        break;
                    }
                    if let Some(value) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                        length = value.trim().parse().unwrap();
                    }
                }
                if method == "POST" {
                    let mut body = vec![0; length];
                    request.read_exact(&mut body).unwrap();
                    let payload: serde_json::Value = serde_json::from_slice(&body).unwrap();
                    assert_eq!(payload["areaId"], "100");
                    assert_eq!(payload["bossId"], "1");
                    assert_eq!(payload["fightDuration"], "15");
                }
                write!(socket, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{response}", response.len()).unwrap();
            }
        });

        let mut prefs = registry.snapshot()[0].preferences.to_owned_preferences();
        prefs.advanced.servers = vec![
            preferences::Server {
                upload_url: format!("{endpoint}/upload"),
                allowed_area_url: format!("{endpoint}/whitelist"),
                enabled: true,
                ..Default::default()
            },
            preferences::Server {
                upload_url: format!("{endpoint}/disabled"),
                ..Default::default()
            },
        ];
        registry.configure(id, prefs).unwrap();
        {
            use toolbox_core::FieldValue as F;
            let mut guard = state.lock().unwrap();
            guard.meter.current_boss = None;
            // The final gauge update can mark the NPC dead before the despawn.
            guard.meter.entities.get_mut(10).unwrap().alive = false;
            let death = BTreeMap::from([
                ("gameId".into(), F::UInt64(10)),
                ("type".into(), F::UInt32(5)),
            ]);
            guard.apply("S_DESPAWN_NPC", &death, 260_000_000).unwrap();
            guard.apply("S_DESPAWN_NPC", &death, 270_000_000).unwrap();
            assert_eq!(guard.ended_bosses.len(), 1);
            guard.reset();
        }
        mock.join().unwrap();
        let history = root.join("modules/shinra-meter-asura/history.json");
        let timeout = Instant::now() + Duration::from_secs(3);
        loop {
            if let Ok(bytes) = std::fs::read(&history) {
                let rows: Vec<HistoryEntry> = serde_json::from_slice(&bytes).unwrap();
                assert_eq!(rows.len(), 1);
                assert_eq!(rows[0].status, "Uploaded");
                assert_eq!(rows[0].path, "https://example.test/report");
                break;
            }
            assert!(Instant::now() < timeout, "Upload history was not written");
            std::thread::sleep(Duration::from_millis(5));
        }
        drop(session);
    }

    #[test]
    fn atomic_snapshot_and_report_keys_match_state_and_detect_subsequent_mutations() {
        use crate::{
            camera::CameraStore,
            profile::{Module, Profile},
            session::ModSession,
        };
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("profile");
        crate::profile::init_demo(&root).unwrap();
        let mut profile = Profile::load(&root).unwrap();
        profile.camera_enabled = false;
        profile.protocol_version = 376012;
        profile.minor_patch_version = 2;
        profile.modules.push(Module {
            id: "shinra-meter-asura".into(),
            enabled: true,
            implementation: "native-preview".into(),
            source_hash: String::new(),
            settings_hash: String::new(),
            dependencies: vec![],
            conflicts: vec![],
            reason: "Atomic poll key test".into(),
            command_prefix: "shinra".into(),
            reloadable: false,
        });
        profile.ensure_startable().unwrap();
        let data = root.join("modules/shinra-meter-asura/resources/data");
        std::fs::create_dir_all(data.join("monsters")).unwrap();
        std::fs::create_dir_all(data.join("skills")).unwrap();
        std::fs::write(
            data.join("monsters/monsters-EU-EN.xml"),
            "<Zones><Zone id=\"100\" name=\"Arena\"><Monster id=\"1\" name=\"Boss\" isBoss=\"true\" hp=\"10000\"/></Zone></Zones>",
        )
        .unwrap();
        std::fs::write(
            data.join("skills/skills-EU-EN.tsv"),
            "10100\tCommon\tCommon\tLancer\tHit\tFalse\t\ticon\n",
        )
        .unwrap();
        let Some(source) = crate::test_env::reference_dir() else {
            return;
        };
        let catalog =
            Arc::new(toolbox_core::ProtocolCatalog::load(&source.join("data"), "pc", 100).unwrap());
        let connection = toolbox_core::ProxyConnection::new(
            catalog,
            Arc::new(toolbox_core::PaddingTable::default()),
            376012,
            100,
            2,
            "pc",
            false,
        );
        let session = ModSession::new(
            &root,
            &profile,
            connection,
            CameraStore::load(&root.join("camera-control.json")).unwrap(),
            Arc::new(|_| Ok(())),
            "eme",
            "live",
        )
        .unwrap();
        let registry = session.logger.meter.clone();
        let id = registry.snapshot()[0].id;
        let state = registry.sessions.lock().unwrap().get(&id).cloned().unwrap();
        {
            let mut guard = state.lock().unwrap();
            guard.meter.spawn(entity::Entity::new(
                1,
                "Hero",
                entity::Kind::Player {
                    key: entity::PlayerKey {
                        server: 1,
                        player: 42,
                    },
                    class: 2,
                    party: true,
                },
            ));
            let mut boss = entity::Entity::new(
                10,
                "Boss",
                entity::Kind::Npc {
                    zone: 100,
                    template: 1,
                    boss: true,
                },
            );
            boss.hp = 9000;
            boss.max_hp = 10000;
            boss.alive = true;
            guard.meter.spawn(boss);
            guard.meter.me = Some(1);
            guard
                .meter
                .skill_hit(toolbox_meter::combat::SkillHit {
                    time: 100_000_000,
                    source: 1,
                    owner: 0,
                    target: 10,
                    amount: 1000,
                    skill: 10100,
                    flags: 1,
                    critical: false,
                })
                .unwrap();
        }
        let (view1, key1) = registry.snapshot_one_with_key(id).unwrap();
        assert_eq!(key1.packet_count, view1.packets);
        assert_eq!(key1.reset_seq, view1.reset_seq);
        assert_eq!(key1.current_boss, view1.current_boss);
        assert_eq!(Some(key1), registry.session_poll_key(id));
        assert_eq!(view1.summary.total_damage, 1000);
        let (unchanged, _) = registry.snapshot_one_with_key(id).unwrap();
        assert!(Arc::ptr_eq(&view1.summary, &unchanged.summary));
        assert!(Arc::ptr_eq(&view1.encounters, &unchanged.encounters));
        let serialized = serde_json::to_value(&unchanged).unwrap();
        assert_eq!(serialized["summary"], serde_json::to_value(&*unchanged.summary).unwrap());
        assert_eq!(serialized["encounters"], serde_json::to_value(&*unchanged.encounters).unwrap());

        let line = |sequence| chat::Message {
            sequence, time: 100, sender: "Fixture".into(), text: format!("Line {sequence}"), channel: 1
        };
        assert!(registry.chat_if_changed(id, Some((0, None))).unwrap().is_none());
        state.lock().unwrap().chats.push_back(line(1));
        assert_eq!(registry.chat(id).unwrap()[0].sequence, 1);
        let current = Some((1, Some(1)));
        assert!(registry.chat_if_changed(id, current).unwrap().is_none());
        {
            let mut state = state.lock().unwrap();
            state.chats.pop_front();
            state.chats.push_back(line(2));
        }
        assert_eq!(registry.chat_if_changed(id, current).unwrap().unwrap()[0].sequence, 2);
        state.lock().unwrap().chats.clear();
        assert!(registry.chat_if_changed(id, current).unwrap().unwrap().is_empty());

        let (report1, rkey1) = registry.player_report_with_key(id, 1, 42).unwrap();
        assert_eq!(rkey1, key1);
        assert_eq!(report1.player.damage.amount, 1000);

        // Subsequent combat hit must strictly change the poll key.
        {
            let mut guard = state.lock().unwrap();
            guard
                .meter
                .skill_hit(toolbox_meter::combat::SkillHit {
                    time: 120_000_000,
                    source: 1,
                    owner: 0,
                    target: 10,
                    amount: 2500,
                    skill: 10100,
                    flags: 1,
                    critical: true,
                })
                .unwrap();
        }
        let (view2, key2) = registry.snapshot_one_with_key(id).unwrap();
        assert_ne!(key2, key1);
        assert_eq!(view2.summary.total_damage, 3500);
        assert!(!Arc::ptr_eq(&view1.summary, &view2.summary));
        assert_eq!(view1.summary.total_damage, 1000);
        let (report2, rkey2) = registry.player_report_with_key(id, 1, 42).unwrap();
        assert_eq!(rkey2, key2);
        assert_eq!(report2.player.damage.amount, 3500);

        // Preference change must strictly change prefs_seq in the atomic key.
        let mut prefs = view2.preferences.to_owned_preferences();
        prefs.scale = 1.25;
        registry.configure(id, prefs).unwrap();
        let (view3, key3) = registry.snapshot_one_with_key(id).unwrap();
        assert_ne!(key3.prefs_seq, key2.prefs_seq);
        assert_eq!(view3.preferences.scale, 1.25);

        // A missing buff is noticed while nothing else happens in the game.
        let rules = events::Rules::parse(
            r#"<events><abnormality active="true" out_of_combat="true" rewarn_timeout_seconds="25" trigger="MissingDuringFight" target="Self"><abnormalities><abnormality>4830</abnormality></abnormalities><actions><notify><balloon title_text="Potion" body_text="Missing"/></notify></actions></abnormality></events>"#,
        )
        .unwrap();
        let class = {
            let guard = state.lock().unwrap();
            assert!(guard.signals.is_empty());
            match guard.meter.me.and_then(|id| guard.meter.entities.get(id)).unwrap().kind {
                entity::Kind::Player { class, .. } => class,
                _ => 0,
            }
        };
        let folder = root.join("modules/shinra-meter-asura/resources/config/events");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("events-common.xml"), "<events").unwrap();
        registry.evaluators.lock().unwrap().clear();
        assert!(registry.notifications(id, true).unwrap().is_empty());
        assert!(state.lock().unwrap().errors.iter().any(|error| error.starts_with("Alert rules events-common.xml")));
        registry.evaluators.lock().unwrap().insert(id, (class, events::Evaluator::new(rules)));
        state.lock().unwrap().meter.in_combat = Some(false);
        assert!(registry.notifications(id, true).unwrap().is_empty(), "Not outside combat");
        state.lock().unwrap().meter.in_combat = Some(true);
        assert_eq!(registry.notifications(id, true).unwrap()[0].title, "Potion");
        assert!(registry.notifications(id, true).unwrap().is_empty(), "It waits before it warns again");

        // Reset must strictly change reset_seq and invalidate prior keys.
        registry.action(id, "reset").unwrap();
        let (_, key4) = registry.snapshot_one_with_key(id).unwrap();
        assert_ne!(key4.reset_seq, key3.reset_seq);
        assert!(registry.player_report_with_key(id, 1, 42).is_err());

        drop(session);
    }
}
