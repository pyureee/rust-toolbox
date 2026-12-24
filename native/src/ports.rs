//! Handwritten native mod ports. JavaScript is a development reference only.
use crate::{
    chat::Chat,
    runtime::{Owner, Runtime, Scope},
    settings::Settings,
};
use anyhow::{ensure, Result};
use serde_json::Value;
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Mutex,
    },
};
use toolbox_core::{
    Dispatch, FieldValue, HookFilter, HookOptions, ParsedHookOutcome, RawHookOutcome,
};
pub type Millis = Arc<dyn Fn() -> u64 + Send + Sync>;
pub fn implemented(id: &str) -> bool {
    if cfg!(feature = "shinra-preview") && id == "shinra-meter-asura" {
        return true;
    }
    matches!(
        id,
        "camera-control"
            | "command"
            | "afker"
            | "auto-cutscene"
            | "no-more-motes"
            | "salt-remover"
            | "achievement-tracker"
            | "party-deaths-notifier"
            | "warrior-scythe-counter"
            | "warrior-edge-ui"
            | "preset-switch"
            | "emulator-swapper"
            | "tcc"
            | "tera-swear-words"
            | "tera-game-state"
            | "anti-bodyblock"
            | "backstabs-manager"
            | "nomoreinventorylag-master"
            | "no-more-delayed-buffs"
            | "anywhere"
            | "justspamf"
            | "barsetrum.js"
            | "auto-vanguard"
            | "auto-loot"
            | "auto-banker"
            | "instant-everything"
            | "auto-pot"
            | "auto-wine"
            | "true-everful-nostrum"
            | "tera-guide"
            | "tera-guide-core"
            | "auto-pet"
            | "generic-box-opener-item-user"
            | "auto-negotiate"
            | "itemcachelight"
            | "pinger.js"
            | "friendlist-fix"
            | "yarm"
            | "bugfix"
            | "dynamic-day"
            | "library"
            | "auto-boss-cards"
            | "resistance-tracker"
            | "broker-watcher"
            | "card-fusion"
            | "ping"
            | "external-interface"
            | "translate-chat"
            | "fps-utils"
            | "macro-maker"
            | "battle-notify"
            | "packet-logger"
            | "ping-remover-legacy"
            | "ngsp_100"
            | "lotus-cycle"
            | "ninja-skill-effects"
            | "priest-colors"
    )
}
pub fn revisions_shared() -> &'static Value {
    static REVISIONS: std::sync::OnceLock<Value> = std::sync::OnceLock::new();
    REVISIONS.get_or_init(|| {
        serde_json::from_str(include_str!("../assets/ported-mod-revisions.json"))
            .expect("Compiled revision data")
    })
}
pub fn revisions() -> Value {
    revisions_shared().clone()
}
pub fn revision_matches(info: &toolbox_core::ModInfo, files: &BTreeMap<String, String>) -> bool {
    let revisions = revisions_shared();
    let Some(revision) = revisions.get(&info.name) else {
        return false;
    };
    let Some(expected) = revision["files"].as_object() else {
        return false;
    };
    use sha2::Digest;
    let package = std::fs::read(std::path::Path::new(&info.path).join("package.json"))
        .ok()
        .map(|bytes| {
            format!(
                "{:x}",
                sha2::Sha256::digest(
                    String::from_utf8_lossy(&bytes)
                        .replace("\r\n", "\n")
                        .as_bytes()
                )
            )
        });
    package.as_deref() == revision["packageSha256"].as_str()
        && expected.len() == files.len()
        && expected.iter().all(|(name, hash)| {
            files
                .get(name)
                .is_some_and(|actual| Some(actual.as_str()) == hash.as_str())
        })
        && [
            "settingsVersion",
            "settingsFile",
            "settingsMigrator",
            "settingsAutoSave",
        ]
        .iter()
        .all(|key| info.options.get(*key) == revision["options"].get(*key))
}
fn label(id: &str) -> &str {
    match id {
        "afker" => "AFKer",
        "no-more-motes" => "nmm",
        "auto-cutscene" => "auto-cutscene",
        "salt-remover" => "Salt Remover",
        _ => id,
    }
}
fn integer(value: Option<&FieldValue>) -> Option<i64> {
    match value {
        Some(FieldValue::Int32(value)) => Some((*value).into()),
        Some(FieldValue::UInt32(value)) => Some((*value).into()),
        Some(FieldValue::UInt16(value)) => Some((*value).into()),
        Some(FieldValue::Byte(value)) => Some((*value).into()),
        _ => None,
    }
}
fn string(value: Option<&FieldValue>) -> Option<&str> {
    if let Some(FieldValue::String(value)) = value {
        Some(value)
    } else {
        None
    }
}
type Poll = Arc<dyn Fn(&mut Dispatch) -> Result<()> + Send + Sync>;
pub(crate) struct Port {
    pub(crate) owner: Owner,
    pub(crate) settings: Option<Arc<Settings>>,
    pub(crate) save: bool,
    pub(crate) cleanup: Option<Arc<dyn Fn() + Send + Sync>>,
    pub(crate) poll: Option<Poll>,
    pub(crate) save_state: Option<Arc<dyn Fn() -> Value + Send + Sync>>,
    pub(crate) restore_state: Option<Arc<dyn Fn(Value) + Send + Sync>>,
}
#[derive(Clone)]
pub struct Services {
    pub logger: Arc<crate::logger::registry::Registry>,
    pub wake: crate::transport::WakeSlot,
    pub ping: Arc<Mutex<Option<Arc<crate::ping::Ping>>>>,
    pub tcp_stats: Arc<Mutex<crate::tcp_stats::Sampler>>,
    pub library: Arc<Mutex<Option<Arc<crate::library_state::Library>>>>,
    pub publisher: String,
    pub game: Arc<crate::game::GameState>,
    pub model: Option<Arc<crate::game_model::Model>>,
    pub client: Option<crate::session::ClientServices>,
    pub settings: Arc<crate::settings::Bank>,
    pub random: crate::random::Random,
    pub labels: HashMap<String, String>,
    pub reloadable: HashSet<String>,
    /// Ping Remover predicts the Lancer's own blocks. A block that only the server
    /// reports then belongs to a block cancel.
    pub lancer_blocks_predicted: Arc<std::sync::atomic::AtomicBool>,
    pub pr_cache: Arc<Mutex<crate::prediction::app::SessionCache>>,
}
impl Services {
    /// The name a mod puts before its chat messages: the saved one, unless it is empty.
    pub(crate) fn label(&self, id: &str, fallback: &str) -> String {
        let saved = self.labels.get(id).filter(|label| !label.is_empty());
        saved.map_or(fallback, String::as_str).to_owned()
    }
}
pub struct Manager {
    runtime: Runtime,
    chat: Arc<Chat>,
    root: PathBuf,
    available: HashSet<String>,
    dependencies: HashMap<String, Vec<String>>,
    active: Mutex<indexmap::IndexMap<String, Port>>,
    /// The checks `tick` runs, in the order of `active`; rebuilt after `active` changes.
    polls: Mutex<Option<Arc<[(Owner, Poll)]>>>,
    mod_config_seq_seen: AtomicU64,
    macro_config_seen: AtomicU64,
    reload_seq_seen: AtomicU64,
    reload_seen: Mutex<HashMap<String, u64>>,
    clock: Millis,
    services: Services,
}
impl Manager {
    pub fn settings(&self, id: &str) -> Result<Value> {
        Ok(self.services.settings.get(id)?.data())
    }
    pub fn new(
        root: &Path,
        available: HashSet<String>,
        dependencies: HashMap<String, Vec<String>>,
        runtime: Runtime,
        chat: Arc<Chat>,
        clock: Millis,
        services: Services,
    ) -> Arc<Self> {
        let mod_config_seq_seen = AtomicU64::new(services.settings.mod_config_seq());
        let macro_config_seen = AtomicU64::new(services.settings.mod_config_revision("macro-maker"));
        let reload_seq_seen = AtomicU64::new(services.settings.reload_seq());
        let reload_seen = Mutex::new(services.settings.reload_revisions_snapshot());
        Arc::new(Self {
            root: root.to_owned(),
            available,
            dependencies,
            runtime,
            chat,
            clock,
            mod_config_seq_seen,
            macro_config_seen,
            reload_seq_seen,
            reload_seen,
            services,
            active: Mutex::new(indexmap::IndexMap::new()),
            polls: Mutex::new(None),
        })
    }
    pub fn load(&self, id: &str, dispatch: &mut Dispatch) -> Result<bool> {
        self.load_inner(id, dispatch, &mut vec![])
    }
    fn load_inner(
        &self,
        id: &str,
        dispatch: &mut Dispatch,
        stack: &mut Vec<String>,
    ) -> Result<bool> {
        let id = id.to_lowercase();
        ensure!(
            self.available.contains(&id),
            "Module is not installed in this native profile"
        );
        if self.active.lock().unwrap().contains_key(&id) {
            return Ok(true);
        }
        ensure!(
            !stack.contains(&id),
            "Native dependency cycle: {} -> {id}",
            stack.join(" -> ")
        );
        stack.push(id.clone());
        let dependencies = (|| -> Result<()> {
            for dependency in self.dependencies.get(&id).into_iter().flatten() {
                match dependency.as_str() {
                    "command" => {}
                    "tera-game-state" => ensure!(
                        self.services.model.is_some(),
                        "{id} requires native game state"
                    ),
                    "camera-control" => {}
                    _ => {
                        ensure!(
                            implemented(dependency),
                            "Dependency {dependency} has no compiled native implementation"
                        );
                        self.load_inner(dependency, dispatch, stack)?;
                    }
                }
            }
            Ok(())
        })();
        stack.pop();
        dependencies?;
        let mut runtime = self.runtime.clone();
        let owner = runtime.load(&id, Scope::Network(1))?;
        match install(
            &id,
            &self.root,
            &mut runtime,
            &owner,
            dispatch,
            self.chat.clone(),
            self.clock.clone(),
            &self.services,
        ) {
            Ok(port) => {
                self.active.lock().unwrap().insert(id, port);
                *self.polls.lock().unwrap() = None;
                Ok(true)
            }
            Err(error) => {
                runtime.unload(&owner, dispatch);
                Err(error)
            }
        }
    }
    pub fn unload(&self, id: &str, dispatch: &mut Dispatch) -> Result<bool> {
        let id = id.to_lowercase();
        let dependents: Vec<_> = self
            .active
            .lock()
            .unwrap()
            .keys()
            .filter(|name| {
                self.dependencies
                    .get(*name)
                    .is_some_and(|dependencies| dependencies.contains(&id))
            })
            .cloned()
            .collect();
        for dependent in dependents {
            self.unload(&dependent, dispatch)?;
        }
        let port = self.active.lock().unwrap().shift_remove(&id);
        *self.polls.lock().unwrap() = None;
        let Some(port) = port else { return Ok(false) };
        self.runtime.clone().emit(
            dispatch,
            &format!("toolbox.before_unload.{id}"),
            &Value::Null,
        );
        if let Some(cleanup) = port.cleanup {
            cleanup();
        }
        self.runtime.clone().unload(&port.owner, dispatch);
        if port.save {
            if let Some(settings) = port.settings {
                settings.save()?;
            }
        }
        Ok(true)
    }
    fn reload_order(&self, id: &str) -> (Vec<String>, Vec<String>) {
        let original_order: Vec<String> = self.active.lock().unwrap().keys().cloned().collect();
        let order = compute_reload_order(&original_order, &self.dependencies, id);
        (original_order, order)
    }

    fn restore_active_order(&self, original_order: &[String]) {
        let mut active = self.active.lock().unwrap();
        let mut target = 0usize;
        for name in original_order {
            if let Some(current) = active.get_index_of(name) {
                if current != target {
                    active.move_index(current, target);
                }
                target += 1;
            }
        }
        drop(active);
        *self.polls.lock().unwrap() = None;
    }

    pub fn control(
        &self,
        action: &str,
        name: &str,
        dispatch: &mut Dispatch,
    ) -> Result<bool> {
        match action {
            "load" => self.load(name, dispatch),
            "unload" => self.unload(name, dispatch),
            "reload" => {
                let id = name.to_lowercase();
                if matches!(
                    id.as_str(),
                    "command" | "tera-game-state" | "camera-control" | "ninja-skill-effects" | "priest-colors"
                ) {
                    return Ok(false);
                }
                if !self.active.lock().unwrap().contains_key(&id) {
                    return Ok(false);
                }
                let (original_order, order) = self.reload_order(&id);
                let mut saved_states: HashMap<String, Value> = HashMap::new();
                for mod_id in &order {
                    self.runtime.clone().emit(
                        dispatch,
                        &format!("toolbox.before_reload.{mod_id}"),
                        &Value::Null,
                    );
                    let saver = self
                        .active
                        .lock()
                        .unwrap()
                        .get(mod_id)
                        .and_then(|port| port.save_state.clone());
                    if let Some(save) = saver {
                        saved_states.insert(mod_id.clone(), save());
                    }
                }
                for mod_id in order.iter().rev() {
                    if let Err(error) = self.unload(mod_id, dispatch) {
                        self.chat.log(&format!("[mods] Reload unload failed for {mod_id}: {error:#}"));
                        self.restore_active_order(&original_order);
                        return Err(error);
                    }
                }
                let mut loaded = false;
                for mod_id in &order {
                    let result = self.load(mod_id, dispatch);
                    match result {
                        Ok(ok) => {
                            if mod_id == &id {
                                loaded = ok;
                            }
                            if let Some(saved) = saved_states.remove(mod_id) {
                                let restore = self
                                    .active
                                    .lock()
                                    .unwrap()
                                    .get(mod_id)
                                    .and_then(|port| port.restore_state.clone());
                                if let Some(restore) = restore {
                                    restore(saved);
                                }
                            }
                            self.runtime.clone().emit(
                                dispatch,
                                &format!("toolbox.after_reload.{mod_id}"),
                                &Value::Null,
                            );
                        }
                        Err(error) => {
                            self.chat.log(&format!("[mods] Reload failed for {mod_id}: {error:#}"));
                            self.restore_active_order(&original_order);
                            return Err(error);
                        }
                    }
                }
                self.restore_active_order(&original_order);
                if order.len() > 1 {
                    let deps = order[1..].join(", ");
                    self.chat.log(&format!("[mods] Reloaded {id} (with dependents: {deps})"));
                } else {
                    self.chat.log(&format!("[mods] Reloaded {id}"));
                }
                Ok(loaded)
            }
            _ => Ok(false),
        }
    }
    pub fn shutdown(&self, dispatch: &mut Dispatch) -> Result<()> {
        let names: Vec<_> = self.active.lock().unwrap().keys().cloned().collect();
        for name in names {
            self.unload(&name, dispatch)?;
        }
        Ok(())
    }
    pub fn tick(&self, dispatch: &mut Dispatch) {
        self.chat.sync_settings(dispatch);
        let reload_seq = self.services.settings.reload_seq();
        if self.reload_seq_seen.load(Ordering::Acquire) != reload_seq {
            self.reload_seq_seen.store(reload_seq, Ordering::Release);
            let snapshot = self.services.settings.reload_revisions_snapshot();
            let pending: Vec<String> = {
                let mut seen = self.reload_seen.lock().unwrap();
                let mut changed = Vec::new();
                for (id, rev) in snapshot {
                    if seen.get(&id).copied().unwrap_or(0) != rev {
                        seen.insert(id.clone(), rev);
                        changed.push(id);
                    }
                }
                changed.sort();
                changed
            };
            for id in pending {
                match self.control("reload", &id, dispatch) {
                    Ok(true) | Ok(false) => {}
                    Err(error) => {
                        let message = format!("[mods] Reload failed for {id}: {error:#}");
                        self.chat.log(&message);
                        self.runtime.record_error(message);
                    }
                }
            }
        }
        let config_seq = self.services.settings.mod_config_seq();
        if self.mod_config_seq_seen.load(Ordering::Acquire) != config_seq {
            self.mod_config_seq_seen.store(config_seq, Ordering::Release);
            let macro_rev = self.services.settings.mod_config_revision("macro-maker");
            if self.macro_config_seen.load(Ordering::Acquire) != macro_rev {
                self.macro_config_seen.store(macro_rev, Ordering::Release);
                if let Err(error) = self.control("reload", "macro-maker", dispatch) {
                    let message = format!("Macro Maker settings reload failed: {error:#}");
                    self.chat.log(&message);
                    self.runtime.record_error(message);
                }
            }
        }
        for (_, callback) in self.polls().iter().filter(|(owner, _)| owner.is_active()) {
            if let Err(error) = callback(dispatch) {
                self.runtime.record_error(format!("{error:#}"));
            }
        }
    }
    fn polls(&self) -> Arc<[(Owner, Poll)]> {
        let mut polls = self.polls.lock().unwrap();
        polls
            .get_or_insert_with(|| {
                let active = self.active.lock().unwrap();
                let polled = |port: &Port| Some((port.owner.clone(), port.poll.clone()?));
                active.values().filter_map(polled).collect()
            })
            .clone()
    }
    pub fn active(&self) -> Vec<String> {
        let mut names: Vec<_> = self.active.lock().unwrap().keys().cloned().collect();
        names.sort();
        names
    }
}
fn install(
    id: &str,
    root: &Path,
    runtime: &mut Runtime,
    owner: &Owner,
    dispatch: &mut Dispatch,
    chat: Arc<Chat>,
    clock: Millis,
    services: &Services,
) -> Result<Port> {
    #[cfg(feature = "shinra-preview")]
    if id == "shinra-meter-asura" {
        return crate::shinra::install(root, runtime, owner, dispatch, chat, clock, services);
    }
    if !matches!(
        id,
        "afker" | "auto-cutscene" | "no-more-motes" | "salt-remover" | "tera-swear-words"
    ) {
        return crate::extra_ports::install(
            id, root, runtime, owner, dispatch, chat, clock, services,
        );
    }
    let prefix = services.label(id, label(id));
    let settings = if id == "tera-swear-words" {
        None
    } else {
        Some(services.settings.get(id)?)
    };
    let mut cleanup = None;
    match id {
        "afker" => {
            let settings = settings.as_ref().unwrap().clone();
            let moved = Arc::new(Mutex::new(Some(clock())));
            let updated = moved.clone();
            let time = clock.clone();
            let loc_type = dispatch
                .flat_layout("C_PLAYER_LOCATION", Some(5))
                .ok()
                .flatten()
                .and_then(|layout| layout.field("type"));
            runtime.hook_lazy_readonly(
                owner,
                dispatch,
                "C_PLAYER_LOCATION",
                5,
                HookOptions::default(),
                move |dispatch, view, _, _| {
                    let matched = match (loc_type, view.flat()) {
                        (Some(field), Some(reader)) => {
                            matches!(reader.read_u32(field), Some(0 | 1 | 5 | 6))
                        }
                        _ => view.parsed(dispatch).ok().is_some_and(|event| {
                            matches!(integer(event.get("type")), Some(0 | 1 | 5 | 6))
                        }),
                    };
                    if matched {
                        *updated.lock().unwrap() = Some(time());
                    }
                    None
                },
            )?;
            let moved_ref = moved.clone();
            let enabled = settings.clone();
            runtime.hook_raw(
                owner,
                dispatch,
                "C_RETURN_TO_LOBBY",
                HookOptions::default(),
                move |_, _, _, _, _, _| {
                    let last = moved_ref.lock().unwrap().unwrap_or(0);
                    if enabled.enabled("enabled") && clock().saturating_sub(last) >= 3_600_000 {
                        RawHookOutcome::Silenced
                    } else {
                        RawHookOutcome::Pass
                    }
                },
            )?;
            runtime.register_command(owner, &["afker"], move |_, dispatch, _| {
                let enabled = settings.toggle("enabled", true)?;
                chat.message(
                    dispatch,
                    Some(&prefix),
                    if enabled { "Enabled" } else { "Disabled" },
                )?;
                Ok(Value::Null)
            })?;
            cleanup = Some(Arc::new(move || {
                *moved.lock().unwrap() = None;
            }) as Arc<dyn Fn() + Send + Sync>);
        }
        "auto-cutscene" => {
            let settings = settings.as_ref().unwrap().clone();
            let gate = settings.clone();
            runtime.hook_parsed(
                owner,
                dispatch,
                "S_PLAY_MOVIE",
                1,
                HookOptions::default(),
                move |dispatch, event, _, _| {
                    if !gate.enabled("enable") {
                        return ParsedHookOutcome::Pass;
                    }
                    let mut reply = event.clone();
                    reply.insert("unk".into(), FieldValue::Byte(1));
                    let _ = dispatch.write_message(true, "C_END_MOVIE", Some(1), &reply);
                    ParsedHookOutcome::Silenced
                },
            )?;
            runtime.register_command(owner, &["skip"], move |_, dispatch, args| {
                if args.is_empty() {
                    let enabled = settings.toggle("enable", true)?;
                    chat.message(
                        dispatch,
                        Some(&prefix),
                        if enabled { ": Enabled" } else { ": Disabled" },
                    )?;
                }
                Ok(Value::Null)
            })?;
        }
        "no-more-motes" => {
            let settings = settings.as_ref().unwrap().clone();
            let gate = settings.clone();
            runtime.hook_parsed(
                owner,
                dispatch,
                "S_SPAWN_DROPITEM",
                9,
                HookOptions::default(),
                move |_, event, _, _| {
                    let id = integer(event.get("item"));
                    if gate.enabled("enabled")
                        && (matches!(id, Some(8001 | 8002))
                            || (gate.enabled("mysticMode")
                                && id.is_some_and(|id| (8008..=8023).contains(&id))))
                    {
                        ParsedHookOutcome::Silenced
                    } else {
                        ParsedHookOutcome::Pass
                    }
                },
            )?;
            runtime.register_command(owner, &["nmm"], move |_, dispatch, args| {
                if args.first().is_none_or(String::is_empty) {
                    let enabled = settings.toggle("enabled", true)?;
                    chat.message(
                        dispatch,
                        Some(&prefix),
                        if enabled { " enabled" } else { " disabled" },
                    )?;
                }
                if args.first().is_some_and(|value| value == "mystic") {
                    let enabled = settings.toggle("mysticMode", false)?;
                    chat.message(
                        dispatch,
                        Some(&prefix),
                        if enabled {
                            "Mystic Mode enabled"
                        } else {
                            "Mystic Mode disabled"
                        },
                    )?;
                }
                Ok(Value::Null)
            })?;
        }
        "salt-remover" => {
            let settings = settings.as_ref().unwrap().clone();
            let gate = settings.clone();
            let options = HookOptions {
                order: 999999999.0,
                filter: HookFilter {
                    fake: None,
                    ..Default::default()
                },
                once: false,
            };
            runtime.hook_parsed(
                owner,
                dispatch,
                "S_SYSTEM_MESSAGE",
                1,
                options,
                move |dispatch, event, _, _| {
                    if gate.enabled("enabled") {
                        if let Some(message) = string(event.get("message")) {
                            if dispatch
                                .parse_system_message(message)
                                .is_ok_and(|message| SALT_MESSAGES.contains(&message.id.as_str()))
                            {
                                return ParsedHookOutcome::Silenced;
                            }
                        }
                    }
                    ParsedHookOutcome::Pass
                },
            )?;
            let gate = settings.clone();
            runtime.hook_raw(
                owner,
                dispatch,
                "S_ABNORMALITY_FAIL",
                options,
                move |_, _, _, _, _, _| {
                    if gate.enabled("enabled") {
                        RawHookOutcome::Silenced
                    } else {
                        RawHookOutcome::Pass
                    }
                },
            )?;
            let gate = settings.clone();
            runtime.hook_parsed(
                owner,
                dispatch,
                "S_CREST_MESSAGE",
                2,
                options,
                move |_, event, _, _| {
                    if integer(event.get("type")) == Some(6) && gate.enabled("enabled") {
                        ParsedHookOutcome::Silenced
                    } else {
                        ParsedHookOutcome::Pass
                    }
                },
            )?;
            runtime.register_command(owner, &["salt"], move |_, dispatch, args| {
                if args.is_empty() {
                    let enabled = settings.toggle("enabled", true)?;
                    chat.message(
                        dispatch,
                        Some(&prefix),
                        if enabled {
                            "Salt remover enabled"
                        } else {
                            "Salt remover disabled"
                        },
                    )?;
                }
                Ok(Value::Null)
            })?;
        }
        "tera-swear-words" => {
            for (name, version) in [
                ("S_CHAT", 3),
                ("S_WHISPER", 3),
                ("S_PRIVATE_CHAT", 1),
                ("C_CHAT", 1),
                ("C_WHISPER", 1),
            ] {
                runtime.hook_parsed(
                    owner,
                    dispatch,
                    name,
                    version,
                    HookOptions {
                        order: 100.0,
                        ..Default::default()
                    },
                    |_, event, _, _| {
                        if let Some(FieldValue::String(message)) = event.get_mut("message") {
                            *message = unfilter(message);
                        }
                        ParsedHookOutcome::Modified
                    },
                )?;
            }
        }
        _ => anyhow::bail!("No native port for {id}"),
    }
    Ok(Port {
        owner: owner.clone(),
        settings,
        save: matches!(id, "afker" | "no-more-motes"),
        cleanup,
        poll: None,
        save_state: None,
        restore_state: None,
    })
}
pub fn unfilter(message: &str) -> String {
    let mut output = String::new();
    let mut remaining = message;
    while let Some(start) = remaining.find("<FONT>") {
        output.push_str(&remaining[..start]);
        let tail = &remaining[start + 6..];
        let Some(end) = tail.find("</FONT>") else {
            output.push_str(&remaining[start..]);
            return output;
        };
        let content = &tail[..end];
        if content
            .chars()
            .any(|c| matches!(c, '\n' | '\r' | '\u{2028}' | '\u{2029}'))
        {
            output.push_str("<FONT>");
            remaining = tail;
            continue;
        }
        output.push_str("<FONT></FONT>");
        output.push_str(content);
        remaining = &tail[end + 7..];
    }
    output.push_str(remaining);
    output
}
const SALT_MESSAGES: &[&str] = &[
    "SMT_GACHA_REWARD",
    "SMT_MAX_ENCHANT_SUCCEED",
    "SMT_PREMIUMCOMPOSE_REWARD",
    "SMT_SKILL_FAIL_CATEGORY",
    "SMT_ITEM_USED",
    "SMT_ITEM_DELETED",
    "SMT_CONVERT_EVENT_SEED_SUCCESS",
    "SMT_CONVERT_EVENT_SEED_FAIL",
    "SMT_ENCHANT_FAILED",
    "SMT_BATTLE_PARTY_DIE",
    "SMT_BATTLE_PARTY_RESURRECT",
    "SMT_CANNOT_TAKE_EQUIPMENT_EXP",
    "SMT_BAN_PARTY_PARTYPLAYER_BF_FAIL",
    "SMT_HUNTINGZONE_EVENT_ANNOUNCE",
    "SMT_GOLDENBELL_MESSAGE",
    "SMT_FISHING_REWARD",
    "SMT_GQUEST_NORMAL_ACCEPT",
    "SMT_GQUEST_NORMAL_COMPLETE",
    "SMT_GQUEST_NORMAL_FAIL_OVERTIME",
    "SMT_GQUEST_NORMAL_END_NOTICE",
    "SMT_GQUEST_NORMAL_CARRYOUT",
    "SMT_GQUEST_OCCUPY_ACCEPT",
    "SMT_GQUEST_OCCUPY_COMPLETE",
    "SMT_GQUEST_OCCUPY_FAIL_OVERTIME",
    "SMT_GQUEST_NORMAL_CANCEL",
    "SMT_GQUEST_FAIL_ACCEPT",
];

fn compute_reload_order(
    original_order: &[String],
    dependencies: &HashMap<String, Vec<String>>,
    target: &str,
) -> Vec<String> {
    let position: HashMap<&str, usize> = original_order
        .iter()
        .enumerate()
        .map(|(i, name)| (name.as_str(), i))
        .collect();
    let mut affected: HashSet<String> = HashSet::from([target.to_owned()]);
    loop {
        let before = affected.len();
        for name in original_order {
            if affected.contains(name) {
                continue;
            }
            if dependencies.get(name).is_some_and(|deps| {
                deps.iter().any(|dep| affected.contains(&dep.to_lowercase()))
            }) {
                affected.insert(name.clone());
            }
        }
        if affected.len() == before {
            break;
        }
    }
    let mut indegree: HashMap<String, usize> = HashMap::new();
    for name in &affected {
        let count = dependencies
            .get(name)
            .into_iter()
            .flatten()
            .map(|dep| dep.to_lowercase())
            .filter(|dep| dep != name && affected.contains(dep))
            .collect::<HashSet<_>>()
            .len();
        indegree.insert(name.clone(), count);
    }
    let mut order = Vec::with_capacity(affected.len());
    let mut remaining = affected;
    while !remaining.is_empty() {
        let next = remaining
            .iter()
            .filter(|name| indegree.get(*name).copied().unwrap_or(0) == 0)
            .min_by_key(|name| position.get(name.as_str()).copied().unwrap_or(usize::MAX))
            .cloned();
        let Some(next) = next else {
            let mut rest: Vec<_> = remaining.into_iter().collect();
            rest.sort_by_key(|name| position.get(name.as_str()).copied().unwrap_or(usize::MAX));
            order.extend(rest);
            break;
        };
        remaining.remove(&next);
        for other in &remaining {
            if dependencies
                .get(other)
                .is_some_and(|deps| deps.iter().any(|dep| dep.eq_ignore_ascii_case(&next)))
            {
                if let Some(count) = indegree.get_mut(other) {
                    *count = count.saturating_sub(1);
                }
            }
        }
        order.push(next);
    }
    order
}

#[cfg(test)]
mod reload_tests {
    use super::*;

    #[test]
    fn topological_reload_order_puts_dependencies_before_transitive_dependents() {
        let original: Vec<String> = [
            "library",
            "ping-remover-legacy",
            "ping",
            "macro-maker",
            "tera-guide-core",
            "tera-guide",
            "unrelated",
        ]
        .into_iter()
        .map(str::to_owned)
        .collect();
        let dependencies: HashMap<String, Vec<String>> = [
            ("ping", &["library"][..]),
            ("macro-maker", &["library"][..]),
            ("tera-guide-core", &["library"][..]),
            ("tera-guide", &["tera-guide-core"][..]),
            ("ping-remover-legacy", &["library", "ping", "tera-game-state"][..]),
        ]
        .into_iter()
        .map(|(id, deps)| (id.to_owned(), deps.iter().map(|d| (*d).to_owned()).collect()))
        .collect();
        let order = compute_reload_order(&original, &dependencies, "library");
        let idx = |name: &str| order.iter().position(|n| n == name).unwrap();
        assert_eq!(order[0], "library");
        assert!(!order.contains(&"unrelated".into()));
        assert!(idx("ping") < idx("ping-remover-legacy"));
        assert!(idx("tera-guide-core") < idx("tera-guide"));
        assert_eq!(order.len(), 6);
        let ping_order = compute_reload_order(&original, &dependencies, "ping");
        assert_eq!(ping_order, vec!["ping", "ping-remover-legacy"]);
    }
}
