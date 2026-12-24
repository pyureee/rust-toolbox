//! Native port of pyureee/auto-wine at aad3854c8bd3b2e91cc4c230e13c05514b3f2233.
//! One event-driven, owner-scoped timer; no worker, polling, or update service.
use toolbox_plugin::{
    chat::Chat,
    game::{GameState, State as GameStateKind},
    game_model::{Model, Packet},
    packet,
    ports::{Millis, Port, Services},
    runtime::{Owner, Runtime},
    settings::Settings,
};
use anyhow::{Context, Result};
use serde_json::{json, Value};
use std::{
    collections::{HashMap, HashSet},
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Arc, Mutex,
    },
};
use toolbox_plugin::{Dispatch, HookFilter, HookOptions};

const REFRESH_BEFORE_MS: u64 = 5_000;
const CONFIRMATION_WAIT_MS: u64 = 5_000;
const MAX_TIMEOUT_MS: u64 = i32::MAX as u64;

#[derive(Clone, Copy)]
struct Wine {
    name: &'static str,
    item: u64,
    buff: u32,
    slot: usize,
}
const PHYSICAL: Wine = Wine {
    name: "Physical Wine",
    item: 986420,
    buff: 70258,
    slot: 0,
};
const MAGIC: Wine = Wine {
    name: "Magic Wine",
    item: 986421,
    buff: 70259,
    slot: 1,
};
fn selected_wine(class: &str) -> Option<Wine> {
    match class {
        "warrior" | "berserker" | "glaiver" | "lancer" | "archer" | "slayer" | "fighter" => {
            Some(PHYSICAL)
        }
        "sorcerer" | "soulless" | "engineer" | "assassin" | "elementalist" | "priest" => {
            Some(MAGIC)
        }
        _ => None,
    }
}
fn wine_item(id: u64) -> Option<Wine> {
    [PHYSICAL, MAGIC].into_iter().find(|wine| wine.item == id)
}
fn number(fields: &Packet, key: &str) -> u64 {
    fields
        .get(key)
        .map(toolbox_plugin::game_model::value)
        .and_then(|v| v.as_u64())
        .unwrap_or(0)
}
#[derive(Default)]
struct State {
    wine: Option<Wine>,
    mystic: bool,
    boss_fight: bool,
    npc_states: HashMap<u64, u64>,
    boss_ids: HashSet<u64>,
    cooldowns: [u64; 2],
    timer: Option<u64>,
    next_check: Option<u64>,
    retry_at: u64,
    location: Option<Value>,
    heading: Value,
    waiting_inventory: bool,
    waiting_location: bool,
    loading: bool,
    destroyed: bool,
}
struct AutoWine {
    state: Mutex<State>,
    runtime: Runtime,
    owner: Owner,
    settings: Arc<Settings>,
    last_settings_rev: AtomicU64,
    needs_reconsider: AtomicBool,
    mystic_flag: AtomicBool,
    model: Arc<Model>,
    game: Arc<GameState>,
    clock: Millis,
    chat: Arc<Chat>,
    prefix: String,
}
impl AutoWine {
    fn stop_timer(&self) {
        let timer = {
            let mut state = self.state.lock().unwrap();
            state.next_check = None;
            state.waiting_inventory = false;
            state.waiting_location = false;
            state.timer.take()
        };
        if let Some(timer) = timer {
            self.runtime.clone().cancel_timer(timer);
        }
    }
    fn reset_bosses(state: &mut State) {
        state.npc_states.clear();
        state.boss_ids.clear();
        state.boss_fight = false;
    }
    fn refresh_class(&self) {
        let me = self.model.me.snapshot();
        let class = me["class"].as_str().unwrap_or("");
        let mystic = class == "elementalist";
        let mut state = self.state.lock().unwrap();
        state.wine = selected_wine(class);
        state.mystic = mystic;
        self.mystic_flag.store(mystic, Ordering::Release);
    }
    fn reset(&self) {
        self.stop_timer();
        self.refresh_class();
        let mut state = self.state.lock().unwrap();
        state.cooldowns = [0; 2];
        Self::reset_bosses(&mut state);
        state.retry_at = 0;
        state.location = None;
        state.heading = json!(0);
        state.loading = self.game.snapshot().loading;
    }
    fn begin_loading(&self) {
        self.stop_timer();
        let mut state = self.state.lock().unwrap();
        state.loading = true;
        Self::reset_bosses(&mut state);
        state.location = None;
    }
    fn close(&self) {
        self.stop_timer();
        let mut state = self.state.lock().unwrap();
        state.destroyed = true;
        Self::reset_bosses(&mut state);
    }
    fn schedule(self: &Arc<Self>, when: u64) -> Result<()> {
        let now = (self.clock)();
        let delay = when.saturating_sub(now).clamp(1, MAX_TIMEOUT_MS);
        let weak = Arc::downgrade(self);
        let timer =
            self.runtime
                .clone()
                .timer(&self.owner, delay, None, move |_, dispatch, _| {
                    if let Some(this) = weak.upgrade() {
                        {
                            let mut state = this.state.lock().unwrap();
                            state.timer = None;
                            state.next_check = None;
                        }
                        this.reconsider(dispatch)?;
                    }
                    Ok(())
                })?;
        let mut state = self.state.lock().unwrap();
        state.timer = Some(timer);
        state.next_check = Some(now.saturating_add(delay));
        Ok(())
    }
    fn reconsider(self: &Arc<Self>, dispatch: &mut Dispatch) -> Result<()> {
        self.stop_timer();
        let game = self.game.snapshot();
        let me = self.model.me.snapshot();
        let wine = {
            let state = self.state.lock().unwrap();
            if state.destroyed
                || !self.settings.enabled("enabled")
                || game.state != GameStateKind::Ingame
                || state.loading
                || game.loading
                || !(me["status"] == 1 || (state.mystic && state.boss_fight))
                || me["alive"] != true
                || toolbox_plugin::settings::truthy(&me["mountId"])
            {
                return Ok(());
            }
            let Some(wine) = state.wine else {
                return Ok(());
            };
            wine
        };
        let now = (self.clock)();
        if let Some((buff, _)) = self.model.me.abnormality(wine.buff) {
            let refresh = buff.until - i128::from(REFRESH_BEFORE_MS);
            if refresh > i128::from(now) {
                return self.schedule(u64::try_from(refresh).unwrap_or(u64::MAX));
            }
        }
        let available = {
            let state = self.state.lock().unwrap();
            state.retry_at.max(state.cooldowns[wine.slot])
        };
        if available > now {
            return self.schedule(available);
        }
        let item = self
            .model
            .inventory
            .bag_or_pocket_items()
            .into_iter()
            .find_map(|item| {
                let item = item.lock().unwrap();
                (item.fields["id"] == wine.item && item.fields["amount"].as_u64().unwrap_or(0) > 0)
                    .then(|| item.fields["dbid"].clone())
            });
        let Some(dbid) = item else {
            self.state.lock().unwrap().waiting_inventory = true;
            return Ok(());
        };
        let (location, heading) = {
            let mut state = self.state.lock().unwrap();
            let Some(location) = state.location.clone() else {
                state.waiting_location = true;
                return Ok(());
            };
            state.retry_at = now.saturating_add(CONFIRMATION_WAIT_MS);
            (location, state.heading.clone())
        };
        self.schedule(now.saturating_add(CONFIRMATION_WAIT_MS))?;
        packet::send(
            dispatch,
            "C_USE_ITEM",
            3,
            json!({
                "gameId":me["gameId"],"id":wine.item,"dbid":dbid,"target":0u64,"amount":1,
                "dest":{"x":0,"y":0,"z":0},"loc":location,"w":heading,
                "unk1":0,"unk2":0,"unk3":0,"unk4":true
            }),
        )
        .with_context(|| format!("Could not use {}", wine.name))
        .map(|_| ())
    }
    fn location_values(
        self: &Arc<Self>,
        dispatch: &mut Dispatch,
        loc: Option<Value>,
        heading: Value,
    ) -> Result<()> {
        let waiting = {
            let mut state = self.state.lock().unwrap();
            state.location = loc;
            state.heading = heading;
            state.waiting_location
        };
        if waiting {
            self.reconsider(dispatch)?;
        }
        Ok(())
    }
    fn location(self: &Arc<Self>, dispatch: &mut Dispatch, fields: &Packet) -> Result<()> {
        self.location_values(
            dispatch,
            fields.get("loc").map(toolbox_plugin::game_model::value),
            fields
                .get("w")
                .map(toolbox_plugin::game_model::value)
                .unwrap_or(json!(0)),
        )
    }
    fn update_bosses(self: &Arc<Self>, dispatch: &mut Dispatch) -> Result<()> {
        let changed = {
            let mut state = self.state.lock().unwrap();
            let active = state.mystic
                && state
                    .boss_ids
                    .iter()
                    .any(|id| state.npc_states.get(id) == Some(&2));
            let changed = state.boss_fight != active;
            state.boss_fight = active;
            changed
        };
        if changed {
            self.reconsider(dispatch)?;
        }
        Ok(())
    }
    fn observe(
        self: &Arc<Self>,
        name: &str,
        dispatch: &mut Dispatch,
        fields: &Packet,
    ) -> Result<()> {
        match name {
            "C_PLAYER_LOCATION" => return self.location(dispatch, fields),
            "S_SPAWN_ME" => {
                self.location(dispatch, fields)?;
                return self.reconsider(dispatch);
            }
            "S_INSTANT_MOVE" => {
                if self.model.me.is(number(fields, "gameId")) {
                    self.location(dispatch, fields)?;
                }
                return Ok(());
            }
            "C_USE_ITEM" => {
                if wine_item(number(fields, "id")).is_some() {
                    self.state.lock().unwrap().retry_at =
                        (self.clock)().saturating_add(CONFIRMATION_WAIT_MS);
                    self.reconsider(dispatch)?;
                }
                return Ok(());
            }
            "S_START_COOLTIME_ITEM" => {
                if let Some(wine) = wine_item(number(fields, "item")) {
                    let seconds = fields
                        .get("cooldown")
                        .map(toolbox_plugin::game_model::value)
                        .and_then(|v| v.as_f64())
                        .unwrap_or(0.)
                        .max(0.);
                    self.state.lock().unwrap().cooldowns[wine.slot] =
                        (self.clock)().saturating_add((seconds * 1000.) as u64);
                    self.reconsider(dispatch)?;
                }
                return Ok(());
            }
            "S_ABNORMALITY_BEGIN" | "S_ABNORMALITY_REFRESH" | "S_ABNORMALITY_END" => {
                if self.model.me.is(number(fields, "target"))
                    && [PHYSICAL.buff as u64, MAGIC.buff as u64].contains(&number(fields, "id"))
                {
                    self.reconsider(dispatch)?;
                }
                return Ok(());
            }
            _ => {}
        }
        if !self.state.lock().unwrap().mystic {
            return Ok(());
        }
        if name != "S_DESPAWN_NPC"
            && name != "S_CREATURE_LIFE"
            && self.game.snapshot().state != GameStateKind::Ingame
        {
            return Ok(());
        }
        {
            let mut state = self.state.lock().unwrap();
            let id = number(fields, "gameId");
            match name {
                "S_SPAWN_NPC" => {
                    let replaced = number(fields, "replaceId");
                    if replaced != 0 {
                        state.npc_states.remove(&replaced);
                        state.boss_ids.remove(&replaced);
                    }
                    state.npc_states.insert(id, number(fields, "status"));
                }
                "S_BOSS_GAGE_INFO" => {
                    let id = number(fields, "id");
                    if id == 0 {
                        return Ok(());
                    }
                    if number(fields, "curHp") == 0 {
                        state.npc_states.insert(id, 4);
                        state.boss_ids.remove(&id);
                    } else if number(fields, "maxHp") > 0 {
                        state.boss_ids.insert(id);
                    }
                }
                "S_NPC_STATUS" => {
                    state.npc_states.insert(id, number(fields, "status"));
                }
                "S_DESPAWN_NPC" => {
                    state.npc_states.remove(&id);
                    state.boss_ids.remove(&id);
                }
                "S_CREATURE_LIFE" => {
                    if fields.get("alive").map(toolbox_plugin::game_model::value) == Some(json!(true))
                        || !state.boss_ids.contains(&id)
                    {
                        return Ok(());
                    }
                    state.npc_states.insert(id, 4);
                }
                _ => return Ok(()),
            }
        }
        self.update_bosses(dispatch)
    }
    fn signal(self: &Arc<Self>, signal: &str, dispatch: &mut Dispatch) -> Result<()> {
        match signal {
            "game.enter_game" | "game.leave_game" => self.reset(),
            "game.enter_loading_screen" => self.begin_loading(),
            "game.leave_loading_screen" => {
                self.state.lock().unwrap().loading = false;
                self.reconsider(dispatch)?;
            }
            "game.me.die" | "game.me.mount" => self.stop_timer(),
            "game.me.change_template" => {
                self.refresh_class();
                Self::reset_bosses(&mut self.state.lock().unwrap());
                self.reconsider(dispatch)?;
            }
            "game.inventory.update" => {
                if self.state.lock().unwrap().waiting_inventory {
                    self.reconsider(dispatch)?;
                }
            }
            _ => self.reconsider(dispatch)?,
        }
        Ok(())
    }
    fn status(&self, dispatch: &mut Dispatch) -> Result<()> {
        let (wine, mystic, boss, next) = {
            let state = self.state.lock().unwrap();
            (state.wine, state.mystic, state.boss_fight, state.next_check)
        };
        let now = (self.clock)();
        let remaining = wine
            .and_then(|wine| self.model.me.abnormality(wine.buff))
            .map_or(0, |(_, remaining)| remaining.div_ceil(1000));
        let amount: u64 = self
            .model
            .inventory
            .bag_or_pocket_items()
            .into_iter()
            .map(|item| {
                let item = item.lock().unwrap();
                if wine.is_some_and(|wine| item.fields["id"] == wine.item) {
                    item.fields["amount"].as_u64().unwrap_or(0)
                } else {
                    0
                }
            })
            .sum();
        self.chat.message(dispatch,Some(&self.prefix),&format!(
            "Auto Wine: {} | {} | inventory: {amount} | wine buff: {remaining}s | combat: {} | boss fight: {} | next check: {}.",
            if self.settings.enabled("enabled") {"on"} else {"off"},wine.map_or("unknown class",|wine|wine.name),
            if self.model.me.in_combat() {"yes"} else {"no"},if mystic {if boss {"yes"} else {"no"}} else {"n/a"},
            next.map_or_else(||"none".into(),|at|format!("{}s",at.saturating_sub(now).div_ceil(1000)))
        ))
    }
}
fn install(
    _root: &std::path::Path,
    runtime: &mut Runtime,
    owner: &Owner,
    dispatch: &mut Dispatch,
    chat: Arc<Chat>,
    clock: Millis,
    services: &Services,
) -> Result<Port> {
    let model = services
        .model
        .clone()
        .context("Auto Wine requires native game state")?;
    model.initialize(dispatch, "inventory")?;
    model.initialize(dispatch, "me.abnormalities")?;
    let settings = services.settings.get("auto-wine")?;
    let initial_rev = settings.revision();
    let this = Arc::new(AutoWine {
        state: Mutex::new(State {
            loading: services.game.snapshot().loading,
            ..State::default()
        }),
        runtime: runtime.clone(),
        owner: owner.clone(),
        settings: settings.clone(),
        last_settings_rev: AtomicU64::new(initial_rev),
        needs_reconsider: AtomicBool::new(false),
        mystic_flag: AtomicBool::new(false),
        model,
        game: services.game.clone(),
        clock,
        chat,
        prefix: services
            .labels
            .get("auto-wine")
            .filter(|p| !p.is_empty())
            .cloned()
            .unwrap_or_else(|| "Auto Wine".into()),
    });
    this.refresh_class();
    let weak = Arc::downgrade(&this);
    runtime.hook_event(
        owner,
        dispatch,
        "S_LOAD_TOPO",
        HookOptions {
            order: -20000.,
            ..HookOptions::default()
        },
        move |_, _| {
            if let Some(this) = weak.upgrade() {
                this.begin_loading();
            }
            None
        },
    )?;
    for (name, version, observe) in [
        ("C_PLAYER_LOCATION", 5, true),
        ("S_SPAWN_ME", 3, true),
        ("S_INSTANT_MOVE", 3, true),
        ("C_USE_ITEM", 3, false),
        (
            "S_ABNORMALITY_BEGIN",
            if dispatch.major_patch_version() <= 106 {
                4
            } else {
                5
            },
            false,
        ),
        ("S_ABNORMALITY_REFRESH", 2, false),
        ("S_ABNORMALITY_END", 1, false),
        ("S_START_COOLTIME_ITEM", 1, false),
        ("S_SPAWN_NPC", 11, false),
        ("S_BOSS_GAGE_INFO", 3, false),
        ("S_NPC_STATUS", 2, false),
        ("S_DESPAWN_NPC", 3, false),
        ("S_CREATURE_LIFE", 3, false),
    ] {
        let weak = Arc::downgrade(&this);
        let mut options = HookOptions {
            order: if observe { 0. } else { 10000. },
            filter: HookFilter {
                fake: if observe { None } else { Some(false) },
                silenced: None,
                ..HookFilter::default()
            },
            once: false,
        };
        if name == "C_USE_ITEM" {
            options.filter = HookFilter {
                fake: Some(false),
                ..HookOptions::default().filter
            };
        }
        let layout = dispatch
            .flat_layout(name, Some(version))
            .ok()
            .flatten();
        let f_loc = layout.as_ref().and_then(|l| l.field("loc"));
        let f_w = layout.as_ref().and_then(|l| l.field("w"));
        let f_game_id = layout.as_ref().and_then(|l| l.field("gameId"));
        let f_id = layout.as_ref().and_then(|l| l.field("id"));
        let f_item = layout.as_ref().and_then(|l| l.field("item"));
        let f_target = layout.as_ref().and_then(|l| l.field("target"));
        let f_alive = layout.as_ref().and_then(|l| l.field("alive"));
        runtime.hook_lazy_readonly(
            owner,
            dispatch,
            name,
            version,
            options,
            move |dispatch, view, _, _| {
                let Some(this) = weak.upgrade() else {
                    return None;
                };
                let result = match name {
                    "C_PLAYER_LOCATION" => {
                        if let (Some(f_loc), Some(f_w), Some(reader)) = (f_loc, f_w, view.flat()) {
                            let loc = reader.read_field(f_loc).map(|v| toolbox_plugin::game_model::value(&v));
                            let heading = reader
                                .read_field(f_w)
                                .map(|v| toolbox_plugin::game_model::value(&v))
                                .unwrap_or(json!(0));
                            this.location_values(dispatch, loc, heading)
                        } else {
                            view.parsed(dispatch)
                                .and_then(|fields| this.observe(name, dispatch, fields))
                        }
                    }
                    "S_ABNORMALITY_BEGIN" | "S_ABNORMALITY_REFRESH" | "S_ABNORMALITY_END" => {
                        if let (Some(f_target), Some(f_id), Some(reader)) =
                            (f_target, f_id, view.flat())
                        {
                            let target = reader.read_u64(f_target).unwrap_or(0);
                            let id = reader.read_u64(f_id).unwrap_or(0);
                            if this.model.me.is(target)
                                && (id == u64::from(PHYSICAL.buff) || id == u64::from(MAGIC.buff))
                            {
                                this.reconsider(dispatch)
                            } else {
                                Ok(())
                            }
                        } else {
                            view.parsed(dispatch)
                                .and_then(|fields| this.observe(name, dispatch, fields))
                        }
                    }
                    "S_INSTANT_MOVE" => {
                        if let (Some(f_gid), Some(reader)) = (f_game_id, view.flat()) {
                            if !this.model.me.is(reader.read_u64(f_gid).unwrap_or(0)) {
                                return None;
                            }
                        }
                        view.parsed(dispatch)
                            .and_then(|fields| this.observe(name, dispatch, fields))
                    }
                    "C_USE_ITEM" => {
                        if let (Some(f_id), Some(reader)) = (f_id, view.flat()) {
                            if wine_item(reader.read_u64(f_id).unwrap_or(0)).is_none() {
                                return None;
                            }
                        }
                        view.parsed(dispatch)
                            .and_then(|fields| this.observe(name, dispatch, fields))
                    }
                    "S_START_COOLTIME_ITEM" => {
                        if let (Some(f_item), Some(reader)) = (f_item, view.flat()) {
                            if wine_item(reader.read_u64(f_item).unwrap_or(0)).is_none() {
                                return None;
                            }
                        }
                        view.parsed(dispatch)
                            .and_then(|fields| this.observe(name, dispatch, fields))
                    }
                    "S_SPAWN_NPC" | "S_BOSS_GAGE_INFO" | "S_NPC_STATUS" => {
                        if !this.mystic_flag.load(Ordering::Acquire) {
                            return None;
                        }
                        view.parsed(dispatch)
                            .and_then(|fields| this.observe(name, dispatch, fields))
                    }
                    "S_DESPAWN_NPC" => {
                        if !this.mystic_flag.load(Ordering::Acquire) {
                            return None;
                        }
                        if let (Some(f_gid), Some(reader)) = (f_game_id, view.flat()) {
                            let id = reader.read_u64(f_gid).unwrap_or(0);
                            {
                                let mut state = this.state.lock().unwrap();
                                state.npc_states.remove(&id);
                                state.boss_ids.remove(&id);
                            }
                            this.update_bosses(dispatch)
                        } else {
                            view.parsed(dispatch)
                                .and_then(|fields| this.observe(name, dispatch, fields))
                        }
                    }
                    "S_CREATURE_LIFE" => {
                        if !this.mystic_flag.load(Ordering::Acquire) {
                            return None;
                        }
                        if let (Some(f_gid), Some(f_alive), Some(reader)) =
                            (f_game_id, f_alive, view.flat())
                        {
                            let alive = reader.read_bool(f_alive).unwrap_or(false);
                            if alive {
                                return None;
                            }
                            let id = reader.read_u64(f_gid).unwrap_or(0);
                            {
                                let mut state = this.state.lock().unwrap();
                                if !state.boss_ids.contains(&id) {
                                    return None;
                                }
                                state.npc_states.insert(id, 4);
                            }
                            this.update_bosses(dispatch)
                        } else {
                            view.parsed(dispatch)
                                .and_then(|fields| this.observe(name, dispatch, fields))
                        }
                    }
                    _ => view
                        .parsed(dispatch)
                        .and_then(|fields| this.observe(name, dispatch, fields)),
                };
                if let Err(error) = result {
                    this.runtime.record_error(format!("Auto Wine: {error:#}"));
                }
                None
            },
        )?;
    }
    for signal in [
        "game.me.enter_combat",
        "game.me.leave_combat",
        "game.me.die",
        "game.me.resurrect",
        "game.me.mount",
        "game.me.dismount",
        "game.me.change_template",
        "game.enter_loading_screen",
        "game.leave_loading_screen",
        "game.enter_game",
        "game.leave_game",
        "game.inventory.update",
    ] {
        let weak = Arc::downgrade(&this);
        runtime.on(owner, signal, false, move |_, dispatch, _| {
            if let Some(this) = weak.upgrade() {
                this.signal(signal, dispatch)?;
            }
            Ok(())
        })?;
    }
    let weak = Arc::downgrade(&this);
    runtime.register_command(owner, &["wine", "autowine"], move |_, dispatch, args| {
        if let Some(this) = weak.upgrade() {
            match args.first().map(String::as_str) {
                None | Some("status") => this.status(dispatch)?,
                Some(command @ ("on" | "off")) => {
                    let enabled = command == "on";
                    this.settings.change("enabled", json!(enabled), true)?;
                    this.last_settings_rev
                        .store(this.settings.revision(), Ordering::Release);
                    this.reconsider(dispatch)?;
                    this.chat.message(
                        dispatch,
                        Some(&this.prefix),
                        if enabled {
                            "Auto Wine enabled."
                        } else {
                            "Auto Wine disabled."
                        },
                    )?;
                }
                _ => this.chat.message(
                    dispatch,
                    Some(&this.prefix),
                    "Usage: wine [on|off|status]",
                )?,
            }
        }
        Ok(Value::Null)
    })?;
    this.reconsider(dispatch)?;
    let cleanup = this.clone();
    let polled = this.clone();
    let saved = this.clone();
    let restored = this;
    Ok(Port {
        owner: owner.clone(),
        settings: Some(settings),
        save: true,
        cleanup: Some(Arc::new(move || cleanup.close())),
        poll: Some(Arc::new(move |dispatch| {
            let rev = polled.settings.revision();
            let rev_changed = polled.last_settings_rev.swap(rev, Ordering::AcqRel) != rev;
            let force = polled.needs_reconsider.swap(false, Ordering::AcqRel);
            if rev_changed || force {
                polled.reconsider(dispatch)?;
            }
            Ok(())
        })),
        save_state: Some(Arc::new(move || {
            let state = saved.state.lock().unwrap();
            let npc_states: serde_json::Map<String, Value> = state
                .npc_states
                .iter()
                .map(|(k, v)| (k.to_string(), json!(v)))
                .collect();
            let boss_ids: Vec<u64> = state.boss_ids.iter().copied().collect();
            json!({
                "location": state.location,
                "heading": state.heading,
                "cooldowns": state.cooldowns,
                "retry_at": state.retry_at,
                "npc_states": npc_states,
                "boss_ids": boss_ids,
                "boss_fight": state.boss_fight,
            })
        })),
        restore_state: Some(Arc::new(move |value| {
            let mut state = restored.state.lock().unwrap();
            if !value["location"].is_null() {
                state.location = Some(value["location"].clone());
            }
            if !value["heading"].is_null() {
                state.heading = value["heading"].clone();
            }
            if let Some(arr) = value["cooldowns"].as_array() {
                for (i, v) in arr.iter().take(2).enumerate() {
                    state.cooldowns[i] = v.as_u64().unwrap_or(0);
                }
            }
            state.retry_at = value["retry_at"].as_u64().unwrap_or(0);
            if let Some(map) = value["npc_states"].as_object() {
                state.npc_states = map
                    .iter()
                    .filter_map(|(k, v)| Some((k.parse::<u64>().ok()?, v.as_u64()?)))
                    .collect();
            }
            if let Some(arr) = value["boss_ids"].as_array() {
                state.boss_ids = arr.iter().filter_map(Value::as_u64).collect();
            }
            state.boss_fight = value["boss_fight"].as_bool().unwrap_or(false);
            restored.needs_reconsider.store(true, Ordering::Release);
        })),
    })
}
toolbox_plugin::export!("auto-wine", toolbox_plugin_auto_wine, install);

#[cfg(test)]
mod tests {
    use super::*;
    use toolbox_native::settings::Settings;
    #[test]
    fn old_wine_settings_keep_disabled_state_and_unknown_fields() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("config.json");
        for enabled in [json!(false), Value::Null] {
            std::fs::write(&path,serde_json::to_vec(&json!({"version":0,"customRoot":123,"data":{"enabled":enabled,"customData":"keep"}})).unwrap()).unwrap();
            let settings = Settings::load(&path, "auto-wine").unwrap();
            assert_eq!(settings.enabled("enabled"), enabled != false);
            settings.save().unwrap();
            let saved: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
            assert_eq!(saved["version"], json!(1.0));
            assert_eq!(saved["customRoot"], 123);
            assert_eq!(saved["data"]["customData"], "keep");
        }
    }
}
