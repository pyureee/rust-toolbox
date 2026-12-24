//! Native equivalent of the optional EntrySkillChainer library. The original
//! Macro Maker entry point never constructs it, so it remains opt-in here too.
use toolbox_plugin::{
    ports::Millis,
    runtime::{Owner, Runtime},
};
use anyhow::{Context, Result};
use std::{
    collections::HashMap,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
};
use toolbox_plugin::{game_model::Packet, Dispatch, FieldValue as F, HookFilter, HookOptions, SkillId};
#[derive(Clone, Debug)]
pub struct SkillData {
    pub rear_cancel_time: f64,
    pub parent: Option<u32>,
}
pub struct Options {
    pub enabled: bool,
    pub offset: f64,
    pub entries: HashMap<u32, Vec<u32>>,
    pub skills: HashMap<u32, SkillData>,
    pub allowed: Arc<dyn Fn() -> bool + Send + Sync>,
}
impl Default for Options {
    fn default() -> Self {
        Self {
            enabled: true,
            offset: -20.0,
            entries: HashMap::from([
                (3, vec![50101, 50102, 181101, 181100, 11200]),
                (13, vec![181101, 181100, 210402, 210401, 100300]),
                (25, vec![181101, 181100, 210402, 210401, 100300]),
                (21, vec![]),
            ]),
            skills: [
                (11200, 0., None),
                (50101, 454., None),
                (50102, 454., None),
                (100300, 500., None),
                (181100, 190., Some(181100)),
                (181101, 200., Some(181100)),
                (210401, 400., None),
                (210402, 400., None),
            ]
            .into_iter()
            .map(|(id, rear_cancel_time, parent)| {
                (
                    id,
                    SkillData {
                        rear_cancel_time,
                        parent,
                    },
                )
            })
            .collect(),
            allowed: Arc::new(|| true),
        }
    }
}
#[derive(Clone)]
struct Pending {
    original: Packet,
    skill: u32,
    packet_skill: u32,
}
struct State {
    enabled: bool,
    offset: f64,
    game_id: Option<u64>,
    speed: f64,
    pending: Option<Pending>,
    confirmation: Option<u64>,
    continuation: Option<u64>,
    location: Option<F>,
    facing: Option<F>,
    cooldowns: HashMap<u32, f64>,
    closed: bool,
}
pub struct EntrySkillChainer {
    state: Mutex<State>,
    options: Options,
    runtime: Runtime,
    owner: Owner,
    clock: Millis,
    synthetic: AtomicBool,
    hooks: Mutex<Vec<u64>>,
}
fn number(value: Option<&F>) -> f64 {
    value
        .map(toolbox_plugin::game_model::value)
        .as_ref()
        .map(toolbox_plugin::js_number::number)
        .unwrap_or(f64::NAN)
}
fn skill(packet: &Packet) -> u32 {
    match packet.get("skill") {
        Some(F::SkillId(id) | F::SkillId32(id)) => id.id,
        _ => 0,
    }
}
fn game_id(packet: &Packet) -> Option<u64> {
    packet.get("gameId").and_then(|v| match v {
        F::UInt64(v) => Some(*v),
        _ => None,
    })
}
pub fn base_id(id: f64) -> u32 {
    if !id.is_finite() {
        0
    } else if id < 100.0 {
        id as u32
    } else if id < 10000.0 {
        (id / 100.0).floor() as u32
    } else {
        (id / 10000.0).floor() as u32
    }
}
impl EntrySkillChainer {
    pub fn install(
        runtime: &mut Runtime,
        owner: &Owner,
        dispatch: &mut Dispatch,
        clock: Millis,
        options: Options,
    ) -> Result<Arc<Self>> {
        let instance = Arc::new(Self {
            state: Mutex::new(State {
                enabled: options.enabled,
                offset: options.offset,
                game_id: None,
                speed: 1.0,
                pending: None,
                confirmation: None,
                continuation: None,
                location: None,
                facing: None,
                cooldowns: HashMap::new(),
                closed: false,
            }),
            options,
            runtime: runtime.clone(),
            owner: owner.clone(),
            clock,
            synthetic: AtomicBool::new(false),
            hooks: Mutex::new(vec![]),
        });
        let login = if dispatch.major_patch_version() >= 114 {
            15
        } else {
            14
        };
        for (name, version) in [
            ("S_LOGIN", login),
            ("C_PLAYER_LOCATION", 5),
            ("S_ACTION_STAGE", 9),
            ("S_START_COOLTIME_SKILL", 3),
            ("S_DECREASE_COOLTIME_SKILL", 3),
            ("C_START_SKILL", 7),
        ] {
            let state = instance.clone();
            let hook = runtime.hook_parsed_readonly(
                owner,
                dispatch,
                name,
                version,
                HookOptions {
                    order: if name == "C_START_SKILL" {
                        -1000000.0
                    } else {
                        0.0
                    },
                    filter: HookFilter {
                        fake: if name == "S_LOGIN" { Some(false) } else { None },
                        ..Default::default()
                    },
                    once: false,
                },
                move |dispatch, event, _, _| match state.packet(dispatch, name, event) {
                    Ok(true) => Some(false),
                    Ok(false) => None,
                    Err(error) => {
                        state
                            .runtime
                            .record_error(format!("Entry Skill Chainer: {error:#}"));
                        None
                    }
                },
            )?;
            instance.hooks.lock().unwrap().push(hook);
        }
        let state = instance.clone();
        let hook = runtime.hook_event(
            owner,
            dispatch,
            "S_RETURN_TO_LOBBY",
            HookOptions::default(),
            move |_, _| {
                let mut inner = state.state.lock().unwrap();
                inner.game_id = None;
                inner.cooldowns.clear();
                state.clear_locked(&mut inner);
                None
            },
        )?;
        instance.hooks.lock().unwrap().push(hook);
        Ok(instance)
    }
    fn clear_locked(&self, state: &mut State) {
        for id in [state.confirmation.take(), state.continuation.take()]
            .into_iter()
            .flatten()
        {
            self.runtime.clone().cancel_timer(id);
        }
        state.pending = None;
    }
    fn reset(&self, id: Option<u64>) {
        let mut state = self.state.lock().unwrap();
        state.game_id = id;
        state.speed = 1.;
        state.cooldowns.clear();
        self.clear_locked(&mut state);
    }
    pub fn set_enabled(&self, enabled: bool) {
        let mut state = self.state.lock().unwrap();
        state.enabled = enabled;
        if !enabled {
            self.clear_locked(&mut state);
        }
    }
    pub fn set_offset(&self, offset: f64) {
        self.state.lock().unwrap().offset = offset;
    }
    pub fn status(&self) -> serde_json::Value {
        let (enabled, offset) = {
            let state = self.state.lock().unwrap();
            (state.enabled, state.offset)
        };
        serde_json::json!({"enabled":enabled,"offset":offset,"active":(self.options.allowed)()})
    }
    pub fn destroy(&self, dispatch: &mut Dispatch) {
        let mut state = self.state.lock().unwrap();
        state.closed = true;
        self.clear_locked(&mut state);
        drop(state);
        for hook in self.hooks.lock().unwrap().drain(..) {
            dispatch.unhook(hook);
        }
    }
    fn cooldown_id(&self, id: u32) -> u32 {
        self.options
            .skills
            .get(&id)
            .and_then(|s| s.parent)
            .unwrap_or(id)
    }
    fn send(&self, dispatch: &mut Dispatch, packet: &Packet) -> Result<()> {
        struct Guard<'a>(&'a AtomicBool);
        impl Drop for Guard<'_> {
            fn drop(&mut self) {
                self.0.store(false, Ordering::Release);
            }
        }
        self.synthetic.store(true, Ordering::Release);
        let _guard = Guard(&self.synthetic);
        dispatch.write_message(true, "C_START_SKILL", Some(7), packet)?;
        Ok(())
    }
    fn packet(
        self: &Arc<Self>,
        dispatch: &mut Dispatch,
        name: &str,
        event: &Packet,
    ) -> Result<bool> {
        if self.state.lock().unwrap().closed {
            return Ok(false);
        }
        match name {
            "S_LOGIN" => self.reset(game_id(event)),
            "C_PLAYER_LOCATION" => {
                let mut state = self.state.lock().unwrap();
                if state.game_id.is_some_and(|id| id != 0)
                    && game_id(event).is_some_and(|id| id != 0 && Some(id) != state.game_id)
                {
                    return Ok(false);
                }
                state.location = event.get("loc").cloned();
                state.facing = event.get("w").cloned();
            }
            "S_START_COOLTIME_SKILL" | "S_DECREASE_COOLTIME_SKILL" => {
                let id = skill(event);
                let duration = number(event.get("cooldown"));
                if id != 0 && duration.is_finite() {
                    self.state.lock().unwrap().cooldowns.insert(
                        self.cooldown_id(id),
                        (self.clock)() as f64 + duration.max(0.),
                    );
                }
            }
            "S_ACTION_STAGE" => {
                let mut state = self.state.lock().unwrap();
                if state.game_id.is_some_and(|id| id != 0) && game_id(event) != state.game_id {
                    return Ok(false);
                }
                let speed = number(event.get("speed"));
                if speed.is_finite() && speed > 0. {
                    state.speed = speed;
                }
                if number(event.get("stage")) != 0.
                    || !state
                        .pending
                        .as_ref()
                        .is_some_and(|pending| pending.packet_skill == skill(event))
                {
                    return Ok(false);
                }
                let pending = state.pending.take().unwrap();
                if let Some(id) = state.confirmation.take() {
                    self.runtime.clone().cancel_timer(id);
                }
                let rear = self
                    .options
                    .skills
                    .get(&pending.skill)
                    .context("Missing entry-skill timing")?
                    .rear_cancel_time;
                let delay = ((rear / state.speed.max(0.01) + state.offset) + 0.5)
                    .floor()
                    .max(0.);
                let weak = Arc::downgrade(self);
                let timer = self.runtime.clone().timer(
                    &self.owner,
                    toolbox_plugin::js_number::timeout(delay),
                    None,
                    move |_, dispatch, _| {
                        if let Some(instance) = weak.upgrade() {
                            let mut original = pending.original.clone();
                            let mut state = instance.state.lock().unwrap();
                            state.continuation = None;
                            if state.closed {
                                return Ok(());
                            }
                            if let Some(location) = &state.location {
                                original.insert("loc".into(), location.clone());
                                if let Some(facing) = &state.facing {
                                    original.insert("w".into(), facing.clone());
                                }
                            }
                            drop(state);
                            if let Some(F::SkillId(id) | F::SkillId32(id)) =
                                original.get_mut("skill")
                            {
                                if id.id == 210401 {
                                    id.id = 210402;
                                }
                            }
                            instance.send(dispatch, &original)?;
                        }
                        Ok(())
                    },
                )?;
                state.continuation = Some(timer);
            }
            "C_START_SKILL" => {
                if self.synthetic.load(Ordering::Acquire) || (self.options.allowed)() == false {
                    return Ok(false);
                }
                let mut state = self.state.lock().unwrap();
                if !state.enabled {
                    return Ok(false);
                }
                if state.pending.is_some() || state.continuation.is_some() {
                    return Ok(true);
                }
                let Some(entries) = self.options.entries.get(&base_id(f64::from(skill(event))))
                else {
                    return Ok(false);
                };
                let Some(id) = entries
                    .iter()
                    .find(|id| {
                        !state
                            .cooldowns
                            .get(&self.cooldown_id(**id))
                            .is_some_and(|expiry| *expiry > (self.clock)() as f64)
                    })
                    .copied()
                else {
                    return Ok(false);
                };
                let packet_skill = if id == 181101 { 181100 } else { id };
                let mut packet = event.clone();
                packet.insert(
                    "skill".into(),
                    F::SkillId(SkillId {
                        npc: false,
                        kind: 1,
                        hunting_zone_id: 0,
                        id: packet_skill,
                        has_unk: false,
                        reserved: 0,
                    }),
                );
                state.pending = Some(Pending {
                    original: event.clone(),
                    skill: id,
                    packet_skill,
                });
                let weak = Arc::downgrade(self);
                state.confirmation = Some(self.runtime.clone().timer(
                    &self.owner,
                    1000,
                    None,
                    move |_, _, _| {
                        if let Some(instance) = weak.upgrade() {
                            let mut state = instance.state.lock().unwrap();
                            state.pending = None;
                            state.confirmation = None;
                        }
                        Ok(())
                    },
                )?);
                drop(state);
                self.send(dispatch, &packet)?;
                return Ok(true);
            }
            _ => {}
        }
        Ok(false)
    }
}
