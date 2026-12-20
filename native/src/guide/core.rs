use super::{
    compiled,
    runtime::{Context, Heap, Host, V},
};
use crate::runtime::{Owner, Scope};
use anyhow::{Context as _, Result};
use indexmap::IndexMap;
use std::collections::{HashMap, HashSet};
use toolbox_core::{CowHookOutcome, HookOptions, RawHookOutcome};

pub(super) enum Task {
    Call(V, Vec<V>),
    Handler(V, V, V),
    Shape(V, String, Vec<V>),
}
pub(super) struct Hook {
    pub callback: V,
    pub zone: bool,
    #[cfg(test)]
    pub base: bool,
    #[cfg(test)]
    pub name: String,
    #[cfg(test)]
    pub order: f64,
}
pub(super) struct Core {
    pub zone: String,
    pub loaded: bool,
    pub skill_type: u8,
    pub generation: u64,
    pub zone_owner: Option<Owner>,
    pub classes: HashMap<String, V>,
    pub settings: V,
    pub commands: V,
    pub guide_data: V,
    pub handler_data: V,
    pub hooks: HashMap<u64, Hook>,
    pub hook_names: indexmap::IndexSet<String>,
    pub party_hook: bool,
    pub timers: HashMap<u64, Task>,
    pub language: String,
    pub pending_commands: Vec<String>,
    pub command_changed: bool,
    pub settings_flushed_rev: Option<u64>,
    pub event_depth: usize,
    pub gui_original:V,
    pub gui_last_page:usize,
    pub gui_nav:Option<(usize,usize)>,
    #[cfg(test)]
    pub test_packets: Vec<serde_json::Value>,
    #[cfg(test)]
    pub test_messages: Vec<String>,
}
impl Default for Core {
    fn default() -> Self {
        Self {
            zone: String::new(),
            loaded: false,
            skill_type: 0,
            generation: 0,
            zone_owner: None,
            classes: HashMap::new(),
            settings: V::Undefined,
            commands: V::Undefined,
            guide_data: V::Undefined,
            handler_data: V::Undefined,
            hooks: HashMap::new(),
            hook_names: indexmap::IndexSet::new(),
            party_hook: false,
            timers: HashMap::new(),
            language: "en".into(),
            pending_commands: vec![],
            command_changed: false,
            settings_flushed_rev: None,
            event_depth: 0,
            gui_original:V::Undefined,
            gui_last_page:1,
            gui_nav:None,
            #[cfg(test)]
            test_packets: vec![],
            #[cfg(test)]
            test_messages: vec![],
        }
    }
}
impl Core {
    pub fn roots(&self, roots: &mut Vec<V>) {
        roots.extend(self.classes.values().cloned());
        roots.extend([
            self.settings.clone(),
            self.commands.clone(),
            self.guide_data.clone(),
            self.handler_data.clone(),self.gui_original.clone(),
        ]);
        roots.extend(self.hooks.values().map(|h| h.callback.clone()));
        for task in self.timers.values() {
            match task {
                Task::Call(f, args) => {
                    roots.push(f.clone());
                    roots.extend(args.iter().cloned());
                }
                Task::Handler(a, e, k) => roots.extend([a.clone(), e.clone(), k.clone()]),
                Task::Shape(e, _, args) => {
                    roots.push(e.clone());
                    roots.extend(args.iter().cloned());
                }
            }
        }
    }
}
pub(super) const HANDLERS: &[(&str, &str)] = &[
    ("start_events", "start_events"),
    ("event", "start_events"),
    ("stop_timers", "stop_timers"),
    ("text", "text"),
    ("despawn", "despawn"),
    ("despawn_all", "despawn_all"),
    ("spawn", "spawn"),
    ("spawn_func", "spawn"),
    ("marker_add", "marker_add"),
    ("marker", "marker_add"),
    ("marker_remove", "marker_remove"),
    ("marker_remove_all", "marker_remove_all"),
    ("func", "func"),
    ("alias", "alias"),
];
pub(super) const HOOKS: &[(&str, u32, f64, &[&str])] = &[
    ("S_ACTION_STAGE", 9, 10000., &["s"]),
    ("S_ACTION_END", 5, 10000., &["e"]),
    (
        "S_ABNORMALITY_BEGIN",
        4,
        10000.,
        &["am", "ae", "ab", "ap", "af", "ar", "ad", "at"],
    ),
    (
        "S_ABNORMALITY_REFRESH",
        2,
        10000.,
        &["ae", "ab", "ar", "ad", "at"],
    ),
    ("S_ABNORMALITY_END", 1, -10000., &["ar", "ad", "at"]),
    ("S_BOSS_GAGE_INFO", 3, 10000., &["h"]),
    ("S_SPAWN_NPC", 11, 10000., &["ns"]),
    ("S_DESPAWN_NPC", 3, -10000., &["nd"]),
    ("S_DUNGEON_EVENT_MESSAGE", 2, 10000., &["dm"]),
    ("S_NPC_STATUS", 2, 10000., &["rb", "re"]),
    ("S_QUEST_BALLOON", 1, 10000., &["qb"]),
];
impl Context {
    pub fn reset_enabled(&mut self, host: &mut Host<'_>) -> Result<()> {
        self.clear_guide(host)?;
        self.set(
            self.core.settings.clone(),
            V::text("enabled"),
            V::Bool(false),
        )?;
        self.flush_settings(host)
    }
    pub fn initialize(&mut self, host: &mut Host<'_>) -> Result<()> {
        self.apply_settings_json(&host.settings.data_shared())?;
        self.ensure_dungeons()?;
        self.refresh_language(host)?;
        self.reset_handler_data();
        self.release_zone_cache();
        for name in ["functions", "send", "gui", "commands", "event_helpers"] {
            let class = self.require_module(host, &format!("core/{name}"))?;
            let object = self.call(host, class, vec![V::host("deps")], self.global)?;
            self.core.classes.insert(name.into(), object);
        }
        let events = self.core.classes["event_helpers"].clone();
        self.set(events.clone(), V::text("__deps"), V::host("deps"))?;
        self.set(events.clone(), V::text("emit"), V::host("guide.emit"))?;
        self.set(
            events.clone(),
            V::text("listenerCount"),
            V::host("guide.listenerCount"),
        )?;
        self.set(events, V::text("__context"), V::Undefined)?;
        let gui = self.core.classes["gui"].clone();
        self.core.gui_original=self.get(host,gui.clone(),V::text("show"))?;
        self.set(gui.clone(),V::text("show"),V::host("guide_gui_show"))?;
        let init = self.get(host, gui, V::text("init"))?;
        self.call(host, init, vec![], self.global)?;
        Ok(())
    }
    pub fn apply_settings_json(&mut self, value: &serde_json::Value) -> Result<()> {
        self.core.settings = self.from_json(value);
        // Preserve canonical JS property insertion order for `settings.debug`
        // regardless of serde_json's map ordering (BTreeMap vs IndexMap).
        let debug = self.own(&self.core.settings, "debug");
        if !debug.nullish() {
            const ORDER: &[&str] = &[
                "chat", "all", "s", "e", "am", "ae", "ab", "ar", "ad", "h", "ns", "nd", "rb", "re",
                "dm", "qb", "ap", "af", "at",
            ];
            let existing = self.json(&debug);
            if let Some(map) = existing.as_object() {
                let mut ordered = IndexMap::with_capacity(map.len());
                for &key in ORDER {
                    if let Some(value) = map.get(key) {
                        ordered.insert(key.to_owned(), self.from_json(value));
                    }
                }
                for (key, value) in map {
                    if !ordered.contains_key(key) {
                        ordered.insert(key.clone(), self.from_json(value));
                    }
                }
                let rebuilt = self.object(ordered);
                self.set(self.core.settings.clone(), V::text("debug"), rebuilt)?;
            }
        }
        Ok(())
    }
    pub fn sync_external_settings(&mut self, host: &mut Host<'_>) -> Result<()> {
        let old_enabled = self.own(&self.core.settings, "enabled").truthy();
        let old_lang = self.core.language.clone();
        let zone = self.core.zone.clone();
        let was_loaded = self.core.loaded;
        self.apply_settings_json(&host.settings.data_shared())?;
        self.ensure_dungeons()?;
        self.refresh_language(host)?;
        let new_enabled = self.own(&self.core.settings, "enabled").truthy();
        let new_lang = self.core.language.clone();
        if !new_enabled {
            if was_loaded || old_enabled {
                self.clear_guide(host)?;
            }
        } else if !zone.is_empty() && (!was_loaded || old_enabled != new_enabled || old_lang != new_lang) {
            if old_lang != new_lang && was_loaded {
                self.clear_guide(host)?;
            }
            self.load_guide(host, zone, false)?;
        }
        Ok(())
    }
    pub fn ensure_dungeons(&mut self) -> Result<()> {
        let mut dungeons = self.own(&self.core.settings, "dungeons");
        if dungeons.nullish() {
            dungeons = self.object(IndexMap::new());
            self.set(
                self.core.settings.clone(),
                V::text("dungeons"),
                dungeons.clone(),
            )?;
        }
        for (name, _, title) in compiled::MODULES
            .iter()
            .filter(|(name, _, _)| !name.starts_with("core/"))
        {
            if self.own(&dungeons, name).undefined() {
                let value = self.from_json(
                    &serde_json::json!({"name":title,"verbose":true,"spawnObject":true}),
                );
                self.set(dungeons.clone(), V::text(name), value)?;
            }
        }
        Ok(())
    }
    pub fn apply_names(&mut self, host: &mut Host<'_>, names: Vec<(String, String)>) -> Result<()> {
        let dungeons = self.own(&self.core.settings, "dungeons");
        for (id, name) in names {
            let row = self.own(&dungeons, &id);
            if !row.undefined() {
                self.set(row, V::text("name"), V::text(name))?;
            }
        }
        self.apply_dungeon_translations()?;
        self.flush_settings(host)
    }
    fn reset_handler_data(&mut self) {
        let markers = self.new_map();
        let spawns = self.new_map();
        self.core.handler_data = self.object(IndexMap::from([
            ("markers".into(), markers),
            ("spawns".into(), spawns),
        ]));
        let abnormals = self.new_map();
        let hp = self.object(IndexMap::new());
        let rage = self.object(IndexMap::new());
        self.core.guide_data = self.object(IndexMap::from([
            ("abnormals".into(), abnormals),
            ("mobsHp".into(), hp),
            ("mobsRage".into(), rage),
            ("ent".into(), V::Null),
        ]));
    }
    pub fn new_map(&mut self) -> V {
        self.allocate(Heap::Map(vec![]))
    }
    pub fn refresh_language(&mut self, host: &Host<'_>) -> Result<()> {
        let configured = self.own(&self.core.settings, "language").string();
        self.core.language =
            if configured == "auto" || configured == "undefined" || configured.is_empty() {
                host.language.clone()
            } else {
                configured
            };
        self.apply_dungeon_translations()
    }
    fn apply_dungeon_translations(&mut self)->Result<()> {
        let dungeons=self.own(&self.core.settings,"dungeons");
        for (id,translations) in super::data()["dungeonTranslations"].as_object().into_iter().flatten(){
            let row=self.own(&dungeons,id);if row.undefined(){continue;}
            if let Some(name)=translations.get(&self.core.language).or_else(||translations.get("en")).and_then(serde_json::Value::as_str){self.set(row,V::text("name"),V::text(name))?;}
        }Ok(())
    }
    pub fn settings_json(&self) -> serde_json::Value {
        self.json(&self.core.settings)
    }
    pub fn clear_guide(&mut self, host: &mut Host<'_>) -> Result<()> {
        if self.core.loaded {
            self.handler_direct(host, "stop_timers", V::Undefined, V::Null, V::Null)?;
            self.handler_direct(host, "despawn_all", V::Undefined, V::Null, V::Null)?;
            self.handler_direct(host, "marker_remove_all", V::Undefined, V::Null, V::Null)?;
        }
        self.stop_timers(host);
        if let Some(owner) = self.core.zone_owner.take() {
            host.runtime.clone().unload(&owner, host.dispatch);
        }
        self.core.hooks.retain(|_, h| !h.zone);
        self.core.hook_names.clear();
        self.core.party_hook = false;
        self.core.loaded = false;
        self.core.skill_type = 0;
        self.core.generation += 1;
        self.rules = V::Undefined;
        self.last_entity = V::Null;
        self.modules.retain(|name, _| name.starts_with("core/"));
        if let Some(events) = self.core.classes.get("event_helpers").cloned() {
            self.set(events, V::text("__context"), V::Undefined)?;
        }
        self.reset_handler_data();
        self.release_zone_cache();
        if let Some(engine) = host.engine.upgrade() {
            engine.speech.clear();
        }
        Ok(())
    }
    pub fn load_guide(&mut self, host: &mut Host<'_>, zone: String, force: bool) -> Result<()> {
        if self.core.loaded && self.core.zone == zone && !force {
            return Ok(());
        }
        self.clear_guide(host)?;
        self.core.zone = zone.clone();
        if !self.own(&self.core.settings, "enabled").truthy() {
            return Ok(());
        }
        if !compiled::MODULES.iter().any(|(name, _, _)| *name == zone) {
            return Ok(());
        }
        let child = host
            .runtime
            .clone()
            .load("tera-guide-zone", Scope::Network(self.core.generation))?;
        self.core.zone_owner = Some(child);
        self.core.loaded = true;
        let function = self.require_module(host, &zone)?;
        let rules = self.call(
            host,
            function,
            vec![
                V::host("dispatch"),
                V::host("handlers"),
                V::host("guide"),
                V::host("lang"),
            ],
            self.global,
        )?;
        anyhow::ensure!(
            matches!(self.node(&rules), Some(Heap::Object(_))),
            "Compiled guide {zone} returned invalid rules"
        );
        self.rules = rules;
        self.set(
            self.core.classes["event_helpers"].clone(),
            V::text("__context"),
            self.rules.clone(),
        )?;
        self.install_base_hooks(host)?;
        let send = self.core.classes["send"].clone();
        let welcome = self.get(host, send, V::text("welcomeMessage"))?;
        self.call(host, welcome, vec![V::Bool(force)], self.global)?;
        Ok(())
    }
    pub fn install_base_hooks(&mut self, host: &mut Host<'_>) -> Result<()> {
        let keys: HashSet<String> = self
            .keys_values(self.rules.clone())?
            .iter()
            .map(|v| v.string().split('-').next().unwrap_or("").to_string())
            .collect();
        let debug = self.own(&self.core.settings, "debug");
        for (_, _, _, prefixes) in HOOKS {
            for key in *prefixes {
                if self.own(&debug, key).undefined() {
                    self.set(debug.clone(), V::text(key), V::Bool(false))?;
                }
            }
        }
        let all = self.own(&debug, "all").truthy();
        for &(name, default_version, order, prefixes) in HOOKS {
            if self.core.hook_names.contains(name)
                || !prefixes
                    .iter()
                    .any(|key| keys.contains(*key) || all || self.own(&debug, key).truthy())
            {
                continue;
            }
            let module = self.require_module(host, &format!("core/hooks/{name}"))?;
            let function = self.own(&module, "callback");
            let args = vec![
                V::text(name),
                V::Num(if name == "S_ABNORMALITY_BEGIN" && host.patch > 106 {
                    5.
                } else if name == "S_SPAWN_NPC" && host.patch > 100 {
                    12.
                } else {
                    default_version as f64
                }),
                self.from_json(
                    &serde_json::json!({"order":order,"filter":{"fake":false,"modified":null}}),
                ),
                function,
            ];
            self.register_hook(host, args, true, true)?;
            self.core.hook_names.insert(name.into());
        }
        if !self.core.party_hook {
            let options = self.from_json(&serde_json::json!({"order":10000}));
            self.register_hook(
                host,
                vec![
                    V::text("S_PARTY_MARKER"),
                    V::Num(1.),
                    options,
                    V::host("party_marker_update"),
                ],
                true,
                false,
            )?;
            self.core.party_hook = true;
        }
        Ok(())
    }
    pub fn trigger_key(&mut self, host: &mut Host<'_>, key: &str, entity: V) -> Result<bool> {
        self.core.event_depth += 1;
        anyhow::ensure!(self.core.event_depth < 64, "Guide alias cycle at {key}");
        let rule = self.own(&self.rules, key);
        let result = match rule {
            V::Text(alias) => self.trigger_key(host, &alias, entity)?,
            V::Ref(_) => {
                for action in self.values(rule)? {
                    self.trigger_action(host, action, entity.clone(), V::text(key))?;
                }
                true
            }
            _ => false,
        };
        self.core.event_depth -= 1;
        Ok(result)
    }
    pub fn trigger_action(
        &mut self,
        host: &mut Host<'_>,
        action: V,
        entity: V,
        key: V,
    ) -> Result<V> {
        let kind = self.own(&action, "type").string();
        anyhow::ensure!(
            HANDLERS.iter().any(|(name, _)| *name == kind),
            "Invalid guide handler {kind}"
        );
        self.set(action.clone(), V::text("_key"), key.clone())?;
        let delay = self.own(&action, "delay").number();
        if delay.is_finite() && delay > 0. {
            Ok(V::Num(
                self.schedule_task(host, delay as u64, Task::Handler(action, entity, key))? as f64,
            ))
        } else {
            self.checked_handler(host, action, entity, key)?;
            Ok(V::Bool(false))
        }
    }
    pub fn checked_handler(
        &mut self,
        host: &mut Host<'_>,
        action: V,
        entity: V,
        key: V,
    ) -> Result<()> {
        let position = self.own(&action, "class_position");
        let functions = self.core.classes["functions"].clone();
        let check = self.get(host, functions, V::text("classPositionCheck"))?;
        if !self
            .call(host, check, vec![position], self.global)?
            .truthy()
        {
            return Ok(());
        }
        let condition = self.own(&action, "check_func");
        if self.is_function(&condition)
            && !self
                .call(
                    host,
                    condition,
                    vec![entity.clone(), action.clone()],
                    self.global,
                )?
                .truthy()
        {
            return Ok(());
        }
        let kind = self.own(&action, "type").string();
        self.handler_direct(host, &kind, action, entity, key)?;
        Ok(())
    }
    pub fn handler_direct(
        &mut self,
        host: &mut Host<'_>,
        name: &str,
        action: V,
        entity: V,
        key: V,
    ) -> Result<V> {
        let file = HANDLERS
            .iter()
            .find(|(kind, _)| *kind == name)
            .map(|(_, file)| *file)
            .context("Unknown compiled guide handler")?;
        let module = self.require_module(host, &format!("core/handlers/{file}"))?;
        let callback = self.own(&module, name);
        self.call(
            host,
            callback,
            vec![
                V::host("deps"),
                self.core.handler_data.clone(),
                action,
                entity,
                key,
            ],
            self.global,
        )
    }
    pub fn stop_timers(&mut self, host: &mut Host<'_>) {
        for (timer, _) in self.core.timers.drain() {
            host.runtime.clone().cancel_timer(timer);
        }
    }
    pub fn schedule_task(&mut self, host: &mut Host<'_>, delay: u64, task: Task) -> Result<u64> {
        let weak = host.engine.clone();
        let generation = self.core.generation;
        let token = ArcToken::default();
        let callback_token = token.clone();
        let timer = host.runtime.clone().timer(
            &host.owner,
            delay.min(i32::MAX as u64),
            None,
            move |_, dispatch, _| {
                if let Some(engine) = weak.upgrade() {
                    engine.run(dispatch, |ctx, host| {
                        let id = callback_token.load(std::sync::atomic::Ordering::Relaxed);
                        let task = ctx.core.timers.remove(&id);
                        if ctx.core.generation == generation {
                            if let Some(task) = task {
                                ctx.run_task(host, task)?;
                            }
                        }
                        Ok(V::Undefined)
                    })?;
                }
                Ok(())
            },
        )?;
        token.store(timer, std::sync::atomic::Ordering::Relaxed);
        self.core.timers.insert(timer, task);
        Ok(timer)
    }
    pub fn run_task(&mut self, host: &mut Host<'_>, task: Task) -> Result<()> {
        match task {
            Task::Call(function, args) => {
                self.call(host, function, args, self.global)?;
            }
            Task::Handler(action, entity, key) => {
                self.checked_handler(host, action, entity, key)?
            }
            Task::Shape(instance, name, args) => self.shape_now(host, instance, &name, args)?,
        };
        Ok(())
    }
    pub fn register_hook(
        &mut self,
        host: &mut Host<'_>,
        args: Vec<V>,
        zone: bool,
        base: bool,
    ) -> Result<V> {
        let name = args.first().context("Missing hook name")?.string();
        let version = args.get(1).context("Missing hook version")?.clone();
        let callback = args.last().context("Missing hook callback")?.clone();
        let options = if args.len() > 3 {
            self.json(&args[2])
        } else {
            serde_json::json!({})
        };
        let mut selected = HookOptions::default();
        selected.order = options["order"].as_f64().unwrap_or(0.);
        selected.once = options["once"].as_bool().unwrap_or(false);
        for (field, value) in [
            ("fake", &mut selected.filter.fake),
            ("silenced", &mut selected.filter.silenced),
            ("modified", &mut selected.filter.modified),
            ("incoming", &mut selected.filter.incoming),
        ] {
            if let Some(next) = options["filter"].get(field) {
                *value = next.as_bool();
            }
        }
        let owner = if zone {
            self.core
                .zone_owner
                .as_ref()
                .context("Guide zone owner missing")?
        } else {
            &host.owner
        };
        let weak = host.engine.clone();
        let handler = callback.clone();
        let packet_name = name.clone();
        let hook = if version.string() == "raw" {
            host.runtime.clone().hook_raw(
                owner,
                host.dispatch,
                &name,
                selected,
                move |dispatch, _, _, _, _, _| {
                    let Some(engine) = weak.upgrade() else {
                        return RawHookOutcome::Pass;
                    };
                    match engine.run(dispatch, |ctx, host| {
                        ctx.call(host, handler.clone(), vec![], ctx.global)
                    }) {
                        Ok(V::Bool(false)) => RawHookOutcome::Silenced,
                        Ok(_) => RawHookOutcome::Pass,
                        Err(error) => {
                            engine
                                .runtime
                                .record_error(format!("Guide {packet_name}: {error:#}"));
                            RawHookOutcome::Pass
                        }
                    }
                },
            )?
        } else {
            let version = if version.string() == "*" {
                host.dispatch.get_compiled_definition(&name, None)?.0
            } else {
                version.integer() as u32
            };
            host.runtime.clone().hook_parsed_cow(
                owner,
                host.dispatch,
                &name,
                version,
                selected,
                move |dispatch, fields, _, _| {
                    let Some(engine) = weak.upgrade() else {
                        return CowHookOutcome::Pass;
                    };
                    let mut updated = None;
                    let result = engine.run(dispatch, |ctx, host| {
                        let event = ctx.fields(fields);
                        let args = if base {
                            vec![V::host("deps"), V::host("guide"), event.clone()]
                        } else {
                            vec![event.clone()]
                        };
                        let result = ctx.call(host, handler.clone(), args, ctx.global)?;
                        if matches!(result, V::Bool(true)) {
                            updated = Some(crate::packet::event(
                                host.dispatch,
                                &packet_name,
                                version,
                                &ctx.json(&event),
                            )?);
                        }
                        Ok(result)
                    });
                    match result {
                        Ok(V::Bool(false)) => CowHookOutcome::Silenced,
                        Ok(V::Bool(true)) => match updated {
                            Some(fields) => CowHookOutcome::Modified(fields),
                            None => CowHookOutcome::Pass,
                        },
                        Ok(_) => CowHookOutcome::Pass,
                        Err(error) => {
                            engine
                                .runtime
                                .record_error(format!("Guide {packet_name}: {error:#}"));
                            CowHookOutcome::Pass
                        }
                    }
                },
            )?
        };
        self.core.hooks.insert(
            hook,
            Hook {
                callback,
                zone,
                #[cfg(test)]
                base,
                #[cfg(test)]
                name,
                #[cfg(test)]
                order: selected.order,
            },
        );
        Ok(V::Num(hook as f64))
    }
}
type ArcToken = std::sync::Arc<std::sync::atomic::AtomicU64>;
