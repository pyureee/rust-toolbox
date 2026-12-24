use crate::{config, events, notify, state};
use toolbox_plugin::{
    chat::Chat,
    ports::{Millis, Port, Services},
    runtime::{Owner, Runtime},
};
use anyhow::{Context, Result};
use serde_json::{json, Value};
use std::{
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};
use toolbox_plugin::{Dispatch, HookFilter, HookOptions};
struct Engine {
    root: PathBuf,
    state: Mutex<state::State>,
    events: Mutex<Vec<Arc<events::Event>>>,
    styling: Mutex<notify::Styling>,
    runtime: Runtime,
    owner: Owner,
    clock: Millis,
    chat: Arc<Chat>,
    interval: Mutex<Option<u64>>,
    configs: Mutex<std::collections::HashMap<String, Value>>,
}
impl Engine {
    fn error(&self, error: anyhow::Error) {
        self.runtime
            .record_error(format!("Battle Notify: {error:#}"));
    }
    fn config(&self, name: &str) -> Result<Value> {
        if let Some(data) = self.configs.lock().unwrap().get(name) {
            return Ok(data.clone());
        }
        let value: Value = serde_json::from_slice(&std::fs::read(
            self.root.join("config").join(format!("{name}.json")),
        )?)?;
        self.configs
            .lock()
            .unwrap()
            .insert(name.into(), value.clone());
        Ok(value)
    }
    fn refresh(&self) -> Result<()> {
        self.events.lock().unwrap().clear();
        let class = self.state.lock().unwrap().class.clone();
        for name in [class.as_str(), "common"] {
            let data = self.config(name)?;
            let mut events = vec![];
            for event in events::list(Some(&data))
                .into_iter()
                .filter(|event| !event.is_null() && config::is_on(event))
            {
                match events::Event::compile(&event) {
                    Ok(event) => events.push(Arc::new(event)),
                    Err(error) => self.chat.log(&format!(
                        "[battle-notify] loadEvents error in {name}: {error:#}"
                    )),
                }
            }
            self.events.lock().unwrap().extend(events);
        }
        let styling = self.config("common_styling")?;
        if let Some(styling) = styling.as_str() {
            let warnings = self.styling.lock().unwrap().set(styling);
            for warning in warnings {
                self.chat.log(&warning);
            }
        }
        Ok(())
    }
    /// The files were changed from the settings page.
    fn reload(&self) -> Result<()> {
        self.configs.lock().unwrap().clear();
        if self.state.lock().unwrap().class == "Default.Class" {
            return Ok(());
        }
        *self.styling.lock().unwrap() = Default::default();
        self.refresh()?;
        // What happened before the change is not news.
        let now = (self.clock)();
        let mut state = self.state.lock().unwrap();
        for event in self.events.lock().unwrap().iter() {
            for target in event.targets(&mut state) {
                if let Some((_, key, matched)) = event.check(&mut state, target, now) {
                    event.last.lock().unwrap().insert(key, matched);
                }
            }
        }
        Ok(())
    }
    fn send(&self, dispatch: &mut Dispatch, message: &str) -> Result<()> {
        let styling = self.styling.lock().unwrap().clone();
        for warning in styling.send(dispatch, message)? {
            self.chat.log(&warning);
        }
        Ok(())
    }
    fn check(&self, dispatch: &mut Dispatch) -> Result<()> {
        let events = self.events.lock().unwrap().clone();
        for event in events {
            let targets = event.targets(&mut self.state.lock().unwrap());
            for target in targets {
                let notification =
                    event.check(&mut self.state.lock().unwrap(), target, (self.clock)());
                if let Some((message, key, matched)) = notification {
                    self.send(dispatch, &message)?;
                    event.last.lock().unwrap().insert(key, matched);
                }
            }
        }
        Ok(())
    }
    fn reset(&self, dispatch: &mut Dispatch, skill: u32) -> Result<()> {
        let events = self.events.lock().unwrap().clone();
        let template = self.state.lock().unwrap().template;
        for event in events {
            if !matches!(event.condition, events::Condition::Reset) {
                continue;
            }
            for id in &event.ids {
                if *id / 10000 == skill / 10000 {
                    let message =
                        event
                            .message
                            .replacen("{icon}", &state::skill_icon(template, *id), 1);
                    self.send(dispatch, &message)?;
                }
            }
        }
        Ok(())
    }
    fn login(self: &Arc<Self>) -> Result<()> {
        if let Some(timer) = self.interval.lock().unwrap().take() {
            self.runtime.clone().cancel_timer(timer);
        }
        let state = self.clone();
        let timer =
            self.runtime
                .clone()
                .timer(&self.owner, 500, Some(500), move |_, dispatch, _| {
                    state.check(dispatch)
                })?;
        *self.interval.lock().unwrap() = Some(timer);
        self.refresh()
    }
    fn stop(&self) {
        if let Some(timer) = self.interval.lock().unwrap().take() {
            self.runtime.clone().cancel_timer(timer);
        }
    }
}
pub fn install(
    root: &Path,
    runtime: &mut Runtime,
    owner: &Owner,
    dispatch: &mut Dispatch,
    chat: Arc<Chat>,
    clock: Millis,
    services: &Services,
) -> Result<Port> {
    let model = services
        .model
        .as_ref()
        .context("Battle Notify requires native game state")?;
    model.initialize(dispatch, "party")?;
    let engine = Arc::new(Engine {
        root: root.join("modules").join(config::ID),
        state: Mutex::new(Default::default()),
        events: Mutex::new(vec![]),
        styling: Mutex::new(Default::default()),
        runtime: runtime.clone(),
        owner: owner.clone(),
        clock,
        chat,
        interval: Mutex::new(None),
        configs: Mutex::new(Default::default()),
    });
    let major = dispatch.major_patch_version();
    // Registration order follows the abnormal, cooldown, entity, party managers.
    for (name, version) in [
        ("S_ABNORMALITY_BEGIN", if major <= 106 { 4 } else { 5 }),
        ("S_ABNORMALITY_REFRESH", 2),
        ("S_ABNORMALITY_END", 1),
        ("S_LOGIN", if major >= 86 { 14 } else { 13 }),
        ("S_START_COOLTIME_SKILL", 3),
        ("S_DECREASE_COOLTIME_SKILL", 3),
        ("S_START_COOLTIME_ITEM", 1),
        ("S_CREST_MESSAGE", 2),
        ("S_BOSS_GAGE_INFO", 3),
        ("S_EACH_SKILL_RESULT", if major >= 86 { 14 } else { 13 }),
        ("S_CREATURE_CHANGE_HP", 6),
        ("S_CREATURE_LIFE", 3),
        ("S_NPC_STATUS", 2),
        ("S_DESPAWN_NPC", 3),
        ("S_SPAWN_ME", 3),
        ("S_SPAWN_USER", 17),
        ("S_USER_STATUS", 3),
        ("S_LOAD_TOPO", 3),
        ("S_LOGOUT_PARTY_MEMBER", 1),
    ] {
        let state = engine.clone();
        let abnormal = name.starts_with("S_ABNORMALITY_");
        let opts = HookOptions {
            order: if abnormal { -10000.0 } else { 0.0 },
            filter: if abnormal {
                HookFilter {
                    fake: None,
                    silenced: None,
                    ..Default::default()
                }
            } else {
                Default::default()
            },
            once: false,
        };
        if matches!(
            name,
            "S_ABNORMALITY_BEGIN"
                | "S_ABNORMALITY_REFRESH"
                | "S_ABNORMALITY_END"
                | "S_EACH_SKILL_RESULT"
                | "S_CREATURE_CHANGE_HP"
                | "S_CREATURE_LIFE"
                | "S_NPC_STATUS"
                | "S_DESPAWN_NPC"
        ) {
            let layout = dispatch.flat_layout(name, Some(version)).ok().flatten();
            let f_target = layout.as_ref().and_then(|l| l.field("target"));
            let f_source = layout.as_ref().and_then(|l| l.field("source"));
            let f_id = layout.as_ref().and_then(|l| l.field("id"));
            let f_duration = layout.as_ref().and_then(|l| l.field("duration"));
            let f_stacks = layout.as_ref().and_then(|l| l.field("stacks"));
            let f_cur_hp = layout.as_ref().and_then(|l| l.field("curHp"));
            let f_max_hp = layout.as_ref().and_then(|l| l.field("maxHp"));
            let f_game_id = layout.as_ref().and_then(|l| l.field("gameId"));
            let f_alive = layout.as_ref().and_then(|l| l.field("alive"));
            let f_enraged = layout.as_ref().and_then(|l| l.field("enraged"));
            let f_enrage_time = layout
                .as_ref()
                .and_then(|l| l.field("remainingEnrageTime"));
            let f_type = layout.as_ref().and_then(|l| l.field("type"));
            runtime.hook_lazy_readonly(
                owner,
                dispatch,
                name,
                version,
                opts,
                move |dispatch, view, _, _| {
                    let now = (state.clock)();
                    let handled = if let Some(reader) = view.flat() {
                        match name {
                            "S_ABNORMALITY_BEGIN" | "S_ABNORMALITY_REFRESH" => {
                                if let (Some(ft), Some(fi), Some(fd), Some(fs)) =
                                    (f_target, f_id, f_duration, f_stacks)
                                {
                                    let duration = reader
                                        .read_i64(fd)
                                        .and_then(|v| u64::try_from(v).ok())
                                        .unwrap_or(0);
                                    let stacks = reader
                                        .read_i64(fs)
                                        .and_then(|v| u32::try_from(v).ok())
                                        .unwrap_or(0);
                                    state.state.lock().unwrap().abnormal_raw(
                                        name,
                                        reader.read_u64(ft).unwrap_or(0),
                                        reader.read_u32(fi).unwrap_or(0),
                                        duration,
                                        stacks,
                                        now,
                                    );
                                    Some(Ok(()))
                                } else {
                                    None
                                }
                            }
                            "S_ABNORMALITY_END" => {
                                if let (Some(ft), Some(fi)) = (f_target, f_id) {
                                    state.state.lock().unwrap().abnormal_raw(
                                        name,
                                        reader.read_u64(ft).unwrap_or(0),
                                        reader.read_u32(fi).unwrap_or(0),
                                        0,
                                        0,
                                        now,
                                    );
                                    Some(Ok(()))
                                } else {
                                    None
                                }
                            }
                            "S_EACH_SKILL_RESULT" => {
                                if let (Some(fs), Some(ft)) = (f_source, f_target) {
                                    state.state.lock().unwrap().skill_result_raw(
                                        reader.read_u64(fs).unwrap_or(0),
                                        reader.read_u64(ft).unwrap_or(0),
                                    );
                                    Some(Ok(()))
                                } else {
                                    None
                                }
                            }
                            "S_CREATURE_CHANGE_HP" => {
                                if let (Some(ft), Some(fc), Some(fm)) =
                                    (f_target, f_cur_hp, f_max_hp)
                                {
                                    let cur = reader
                                        .read_i64(fc)
                                        .and_then(|v| u64::try_from(v).ok())
                                        .unwrap_or(0);
                                    let max = reader
                                        .read_i64(fm)
                                        .and_then(|v| u64::try_from(v).ok())
                                        .unwrap_or(0);
                                    Some(state.state.lock().unwrap().change_hp_raw(
                                        reader.read_u64(ft).unwrap_or(0),
                                        cur,
                                        max,
                                    ))
                                } else {
                                    None
                                }
                            }
                            "S_CREATURE_LIFE" => {
                                if let (Some(fg), Some(fa)) = (f_game_id, f_alive) {
                                    state.state.lock().unwrap().creature_life_raw(
                                        reader.read_u64(fg).unwrap_or(0),
                                        reader.read_bool(fa).unwrap_or(false),
                                    );
                                    Some(Ok(()))
                                } else {
                                    None
                                }
                            }
                            "S_NPC_STATUS" => {
                                if let (Some(fg), Some(fe), Some(fr)) =
                                    (f_game_id, f_enraged, f_enrage_time)
                                {
                                    let remaining = reader
                                        .read_i64(fr)
                                        .and_then(|v| u64::try_from(v).ok())
                                        .unwrap_or(0);
                                    state.state.lock().unwrap().npc_status_raw(
                                        reader.read_u64(fg).unwrap_or(0),
                                        reader.read_bool(fe).unwrap_or(false),
                                        remaining,
                                        now,
                                    );
                                    Some(Ok(()))
                                } else {
                                    None
                                }
                            }
                            "S_DESPAWN_NPC" => {
                                if let (Some(fg), Some(ft)) = (f_game_id, f_type) {
                                    state.state.lock().unwrap().despawn_npc_raw(
                                        reader.read_u64(fg).unwrap_or(0),
                                        reader.read_u64(ft).unwrap_or(0),
                                    );
                                    Some(Ok(()))
                                } else {
                                    None
                                }
                            }
                            _ => None,
                        }
                    } else {
                        None
                    };
                    let result = match handled {
                        Some(result) => result,
                        None => view.parsed(dispatch).and_then(|event| {
                            let event = toolbox_plugin::game_model::shared_packet(dispatch, version, event);
                            state.state.lock().unwrap().packet(name, &event, now)
                        }),
                    };
                    if let Err(error) = result {
                        state.error(error);
                    }
                    None
                },
            )?;
            continue;
        }
        runtime.hook_parsed_readonly(
            owner,
            dispatch,
            name,
            version,
            opts,
            move |dispatch, event, _, _| {
                let event = if name == "S_SPAWN_USER" {
                    // Every player nearby sends this, with about a hundred fields.
                    Arc::new(toolbox_plugin::game_model::fields(event, state::SPAWN_USER_FIELDS))
                } else {
                    toolbox_plugin::game_model::shared_packet(dispatch, version, event)
                };
                let result = state
                    .state
                    .lock()
                    .unwrap()
                    .packet(name, &event, (state.clock)());
                if let Err(error) = result {
                    state.error(error);
                } else if name == "S_CREST_MESSAGE" && event["type"] == 6 {
                    if let Err(error) = state.reset(dispatch, state::id(&event["skill"]) as u32) {
                        state.error(error);
                    }
                }
                None
            },
        )?;
    }
    let state = engine.clone();
    runtime.hook_event(
        owner,
        dispatch,
        "S_LOGIN",
        HookOptions::default(),
        move |_, _| {
            if let Err(error) = state.login() {
                state.error(error);
            }
            None
        },
    )?;
    let state = engine.clone();
    runtime.hook_event(
        owner,
        dispatch,
        "S_RETURN_TO_LOBBY",
        HookOptions::default(),
        move |_, _| {
            state.stop();
            None
        },
    )?;
    let state = engine.clone();
    runtime.on(owner, "game.party.list", false, move |_, _, args| {
        state
            .state
            .lock()
            .unwrap()
            .party_list(args[0].as_array().context("Invalid native party list")?);
        Ok(())
    })?;
    let state = engine.clone();
    runtime.on(
        owner,
        "game.party.member_leave",
        false,
        move |_, _, args| {
            state
                .state
                .lock()
                .unwrap()
                .party
                .shift_remove(&(state::id(&args[0]["playerId"]) as u32));
            Ok(())
        },
    )?;
    let state = engine.clone();
    runtime.on(owner, "game.party.leave", false, move |_, _, _| {
        state.state.lock().unwrap().party.clear();
        Ok(())
    })?;
    let cleanup = engine.clone();
    let saved = engine.clone();
    let polled = engine.clone();
    let restored = engine;
    let bank = services.settings.clone();
    let last_rev = std::sync::atomic::AtomicU64::new(bank.mod_config_revision(config::ID));
    Ok(Port {
        owner: owner.clone(),
        settings: None,
        save: false,
        cleanup: Some(Arc::new(move || cleanup.stop())),
        poll: Some(Arc::new(move |_| {
            let rev = bank.mod_config_revision(config::ID);
            if last_rev.swap(rev, std::sync::atomic::Ordering::AcqRel) != rev {
                polled.reload()?;
            }
            Ok(())
        })),
        save_state: Some(Arc::new(move || {
            let st = saved.state.lock().unwrap();
            let party: serde_json::Map<String, Value> = st
                .party
                .iter()
                .map(|(k, v)| (k.to_string(), json!(v)))
                .collect();
            json!({
                "me": st.me,
                "name": st.name,
                "class": st.class,
                "template": st.template,
                "party": party,
            })
        })),
        restore_state: Some(Arc::new(move |value| {
            let should_refresh = {
                let mut st = restored.state.lock().unwrap();
                if let Some(me) = value["me"].as_u64() {
                    st.me = me;
                }
                if let Some(name) = value["name"].as_str() {
                    st.name = name.to_owned();
                }
                if let Some(class) = value["class"].as_str() {
                    st.class = class.to_owned();
                }
                if let Some(template) = value["template"].as_u64() {
                    st.template = template as u32;
                }
                if let Some(party) = value["party"].as_object() {
                    st.party = party
                        .iter()
                        .filter_map(|(k, v)| Some((k.parse::<u32>().ok()?, v.as_u64()?)))
                        .collect();
                }
                st.class != "Default.Class"
            };
            if should_refresh {
                let _ = restored.refresh();
            }
        })),
    })
}
