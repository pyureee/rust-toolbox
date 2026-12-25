//! Local abnormality prediction, server reconciliation and attack-speed/category effects.
use super::host::{flat_u64, id, number as n, numeric_u32, options, Host};
use anyhow::{Context, Result};
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
};
use toolbox_plugin::Dispatch;

/// While it is there, the next Point Blank is the second cast.
const POINT_BLANK_SECOND_CAST: u32 = 10152000;
#[derive(Clone, Copy)]
struct StageConsume {
    local_action: u32,
    skill: u32,
    started: f64,
    until: f64,
    forced: bool,
}
#[derive(Default)]
struct State {
    begins: BTreeMap<u32, f64>,
    ends: BTreeMap<u32, f64>,
    timers: BTreeMap<u32, u64>,
    pending_begins: BTreeMap<u32, Vec<u32>>,
    pending_ends: BTreeMap<u32, Vec<u32>>,
    stage_consumes: BTreeMap<u32, StageConsume>,
    speculative_speed: Option<(u32, bool)>,
}
pub struct Abnormalities {
    state: Mutex<State>,
}
impl Abnormalities {
    pub fn install(host: &Host, dispatch: &mut Dispatch) -> Result<Arc<Self>> {
        let instance = Arc::new(Self {
            state: Mutex::new(State::default()),
        });
        let state = instance.clone();
        let stage_layout = host.flat_layout(dispatch, "S_ACTION_STAGE")?;
        let f_stage_gid = stage_layout.as_deref().and_then(|l| l.field("gameId"));
        let f_stage_skill = stage_layout.as_deref().and_then(|l| l.field("skill"));
        let f_stage_stage = stage_layout.as_deref().and_then(|l| l.field("stage"));
        let f_stage_id = stage_layout.as_deref().and_then(|l| l.field("id"));
        host.hook_lazy_ro(
            dispatch,
            "S_ACTION_STAGE",
            options(100., Some(true), Some(false)),
            move |host, dispatch, view, _| {
                let (game_id, skill, stage_num, local_action) = if let Some(r) = view.flat() {
                    let Some(gid) = f_stage_gid.and_then(|f| r.read_u64(f)) else {
                        return Ok(None);
                    };
                    if !host.kernel.library.is_me(gid) {
                        return Ok(None);
                    }
                    let stage_num = f_stage_stage.and_then(|f| r.read_u32(f)).unwrap_or(0);
                    let skill = f_stage_skill
                        .and_then(|f| r.read_skill(f).map(|s| s.id).or_else(|| r.read_u32(f)))
                        .unwrap_or(0);
                    let local_action = f_stage_id.and_then(|f| r.read_u32(f)).unwrap_or(0);
                    (gid, skill, stage_num, local_action)
                } else {
                    let fields = view.parsed(dispatch)?;
                    let Some(gid) = fields
                        .get("gameId")
                        .and_then(toolbox_core::FieldValue::as_u64)
                    else {
                        return Ok(None);
                    };
                    if !host.kernel.library.is_me(gid) {
                        return Ok(None);
                    }
                    let skill = match fields.get("skill") {
                        Some(
                            toolbox_core::FieldValue::SkillId(s)
                            | toolbox_core::FieldValue::SkillId32(s),
                        ) => s.id,
                        Some(v) => v.as_u64().unwrap_or(0) as u32,
                        None => 0,
                    };
                    let stage_num = fields
                        .get("stage")
                        .and_then(toolbox_core::FieldValue::as_u64)
                        .unwrap_or(0) as u32;
                    let local_action = fields
                        .get("id")
                        .and_then(toolbox_core::FieldValue::as_u64)
                        .unwrap_or(0) as u32;
                    (gid, skill, stage_num, local_action)
                };
                if !host.kernel.library.is_me(game_id)
                    || !host.enabled(Some(skill))?
                    || stage_num != 0
                {
                    return Ok(None);
                }
                let typed = host.kernel.tables.typed(skill);
                let ends = typed
                    .as_deref()
                    .map(|t| t.abnormality_consume_stage.as_ref())
                    .filter(|arr| !arr.is_empty());
                let begins = typed
                    .as_deref()
                    // A Fiery Rage animation is not evidence of the buff.
                    .filter(|_| host.kernel.library.job() != 3 || skill / 10000 != 8)
                    .map(|t| t.abnormality_apply.as_ref())
                    .filter(|arr| !arr.is_empty());
                if ends.is_none() && begins.is_none() {
                    let mut guard = state.state.lock().unwrap();
                    if !guard.pending_ends.is_empty() {
                        guard.pending_ends.remove(&skill);
                    }
                    if !guard.pending_begins.is_empty() {
                        guard.pending_begins.remove(&skill);
                    }
                    return Ok(None);
                }
                let action = host.kernel.core.action_snap();
                let (speed_fixed, speed_not_fixed) =
                    (action.speed_typed.fixed, action.speed_typed.not_fixed);
                drop(action);
                if let Some(ends) = ends {
                    let now = host.now() as f64;
                    let consume_until = now + host.kernel.packet_buffer(0.);
                    state
                        .state
                        .lock()
                        .unwrap()
                        .pending_ends
                        .entry(skill)
                        .or_default()
                        .clear();
                    for effect in ends {
                        let id = effect.id;
                        state.cancel(host, id);
                        let raw_delay = effect.delay;
                        let forced = effect.forced;
                        let also_applied =
                            begins.is_some_and(|arr| arr.iter().any(|apply| apply.id == id));
                        if host.kernel.library.job() != 9 && raw_delay == 0. && !also_applied {
                            state.state.lock().unwrap().stage_consumes.insert(
                                id,
                                StageConsume {
                                    local_action,
                                    skill,
                                    started: now,
                                    until: consume_until,
                                    forced,
                                },
                            );
                        }
                        if !host.kernel.effects.has_abnormality(id, false) {
                            continue;
                        }
                        state
                            .state
                            .lock()
                            .unwrap()
                            .pending_ends
                            .entry(skill)
                            .or_default()
                            .push(id);
                        let delay = raw_delay
                            / if effect.fixed {
                                speed_fixed
                            } else {
                                speed_not_fixed
                            };
                        if delay <= 2147483647. {
                            if delay == 0. {
                                if !forced {
                                    state.reconcile(host, id, true)?;
                                }
                                state.end(host, dispatch, id)?;
                            } else {
                                let timer_state = state.clone();
                                let timer = host.timer(delay, move |host, dispatch| {
                                    if !forced {
                                        timer_state.reconcile(host, id, true)?;
                                    }
                                    timer_state.end(host, dispatch, id)
                                })?;
                                state.state.lock().unwrap().timers.insert(id, timer);
                            }
                        }
                    }
                } else {
                    state.state.lock().unwrap().pending_ends.remove(&skill);
                }
                if let Some(begins) = begins {
                    let is_gunner = host.kernel.library.job() == 9;
                    state
                        .state
                        .lock()
                        .unwrap()
                        .pending_begins
                        .entry(skill)
                        .or_default()
                        .clear();
                    for effect in begins {
                        let id = effect.id;
                        if is_gunner {
                            if let Some(req_pass) = effect.required_passivity {
                                if !host.kernel.effects.has_passivity_id(req_pass) {
                                    continue;
                                }
                            }
                        }
                        let Some(data) =
                            host.kernel.record_shared("abnormality", &id.to_string())
                        else {
                            continue;
                        };
                        if is_gunner {
                            let target_level = n(&data["level"]);
                            let blocked_by_level = host
                                .kernel
                                .effects
                                .abnormalities_with_kind(&data["kind"])
                                .into_iter()
                                .any(|(_, active_level)| active_level > target_level);
                            if blocked_by_level {
                                continue;
                            }
                        }
                        let delay = effect.delay
                            / if effect.fixed {
                                speed_fixed
                            } else {
                                speed_not_fixed
                            };
                        state
                            .state
                            .lock()
                            .unwrap()
                            .pending_begins
                            .entry(skill)
                            .or_default()
                            .push(id);
                        state.cancel(host, id);
                        if delay <= 2147483647. {
                            let forced = effect.forced;
                            let duration = effect.duration;
                            let timer_delay = if is_gunner { delay + 10. } else { delay };
                            let timer_state = state.clone();
                            let timer = host.timer(timer_delay, move |host, dispatch| {
                                if !forced {
                                    timer_state.reconcile(host, id, false)?;
                                }
                                timer_state.start(host, dispatch, id, skill, duration)
                            })?;
                            state.state.lock().unwrap().timers.insert(id, timer);
                        }
                    }
                } else {
                    state.state.lock().unwrap().pending_begins.remove(&skill);
                }
                Ok(None)
            },
        )?;
        let state = instance.clone();
        let end_layout = host.flat_layout(dispatch, "S_ACTION_END")?;
        let f_end_gid = end_layout.as_deref().and_then(|l| l.field("gameId"));
        let f_end_skill = end_layout.as_deref().and_then(|l| l.field("skill"));
        let f_end_id = end_layout.as_deref().and_then(|l| l.field("id"));
        let f_end_type = end_layout.as_deref().and_then(|l| l.field("type"));
        host.hook_lazy_ro(
            dispatch,
            "S_ACTION_END",
            options(100., Some(true), Some(false)),
            move |host, dispatch, view, _| {
                let (skill, end_action, end_type) = if let Some(r) = view.flat() {
                    if !f_end_gid
                        .and_then(|f| r.read_u64(f))
                        .is_some_and(|gid| host.kernel.library.is_me(gid))
                    {
                        return Ok(None);
                    }
                    let skill = f_end_skill
                        .and_then(|f| r.read_skill(f).map(|s| s.id).or_else(|| r.read_u32(f)))
                        .unwrap_or(0);
                    let end_action = f_end_id.and_then(|f| r.read_u32(f)).unwrap_or(0);
                    (skill, end_action, f_end_type.and_then(|f| r.read_u32(f)))
                } else {
                    let fields = view.parsed(dispatch)?;
                    if !fields
                        .get("gameId")
                        .and_then(toolbox_core::FieldValue::as_u64)
                        .is_some_and(|gid| host.kernel.library.is_me(gid))
                    {
                        return Ok(None);
                    }
                    let skill = match fields.get("skill") {
                        Some(
                            toolbox_core::FieldValue::SkillId(s)
                            | toolbox_core::FieldValue::SkillId32(s),
                        ) => s.id,
                        Some(v) => v.as_u64().unwrap_or(0) as u32,
                        None => 0,
                    };
                    let end_action = fields
                        .get("id")
                        .and_then(toolbox_core::FieldValue::as_u64)
                        .unwrap_or(0) as u32;
                    let end_type = fields.get("type").and_then(toolbox_core::FieldValue::as_u64);
                    (skill, end_action, end_type.map(|end_type| end_type as u32))
                };
                if !host.enabled(Some(skill))? {
                    return Ok(None);
                }
                let pending = {
                    let mut state = state.state.lock().unwrap();
                    state
                        .stage_consumes
                        .retain(|_, consume| consume.local_action != end_action);
                    let pe = state.pending_ends.get(&skill);
                    let pb = state.pending_begins.get(&skill);
                    if pe.is_none_or(Vec::is_empty) && pb.is_none_or(Vec::is_empty) {
                        Vec::new()
                    } else {
                        pe.into_iter()
                            .flatten()
                            .chain(pb.into_iter().flatten())
                            .copied()
                            .collect::<Vec<_>>()
                    }
                };
                for id in pending {
                    state.cancel(host, id);
                }
                let typed = host.kernel.tables.typed(skill);
                let ends = typed
                    .as_deref()
                    .map(|t| t.abnormality_consume_end.as_ref())
                    .filter(|arr| !arr.is_empty());
                if let Some(ends) = ends {
                    let action = host.kernel.core.action_snap();
                    let speed_fixed = action.speed_typed.fixed;
                    let speed_not_fixed = action.speed_typed.not_fixed;
                    for effect in ends {
                        let id = effect.id;
                        // The tables end it with the first cast, but the server keeps it until its
                        // time is over or the second cast is used. Without it the game would send
                        // the first cast again.
                        if id == POINT_BLANK_SECOND_CAST
                            && end_type == Some(0)
                            && typed.as_deref().is_some_and(|t| t.abnormality_apply.iter().any(|a| a.id == id))
                        {
                            continue;
                        }
                        state.cancel(host, id);
                        if !host.kernel.effects.has_abnormality(id, false) {
                            continue;
                        }
                        let delay = effect.delay
                            / if effect.fixed {
                                speed_fixed
                            } else {
                                speed_not_fixed
                            };
                        if delay > 2147483647. {
                            continue;
                        }
                        let forced = effect.forced;
                        let no_timer = effect.no_timer;
                        let timer_state = state.clone();
                        let timer = host.timer(delay, move |host, dispatch| {
                            if !forced && host.kernel.library.job() != 9 {
                                timer_state.reconcile(host, id, true)?;
                            }
                            timer_state.end(host, dispatch, id)
                        })?;
                        if !no_timer {
                            state.state.lock().unwrap().timers.insert(id, timer);
                        }
                    }
                }
                Ok(None)
            },
        )?;
        for (name, refresh) in [
            ("S_ABNORMALITY_BEGIN", false),
            ("S_ABNORMALITY_REFRESH", true),
        ] {
            let state = instance.clone();
            host.hook_cow_me(
                dispatch,
                name,
                "target",
                options(-5., Some(false), Some(false)),
                move |host, dispatch, event, _| {
                    if !host.me(event, "target") || !host.enabled(None)? {
                        return Ok(None);
                    }
                    let id = id(&event["id"]);
                    let abnormality = host.kernel.effects.abnormality_entry(id, false);
                    let now = host.now() as f64;
                    if abnormality.is_none() && host.kernel.library.job() != 9 {
                        let pending_consume =
                            state.state.lock().unwrap().stage_consumes.get(&id).copied();
                        if let Some(consume) = pending_consume.filter(|c| now < c.until) {
                            let action = host.kernel.core.action_snap();
                            let active_local = action.in_action
                                && action.last_stage_id == consume.local_action
                                && action.last_stage_skill == consume.skill;
                            let server_confirmed = action.server_stage_skill == consume.skill
                                && action.server_stage_time >= consume.started;
                            if active_local && !server_confirmed {
                                state.cancel(host, id);
                                state
                                    .state
                                    .lock()
                                    .unwrap()
                                    .ends
                                    .insert(id, now + host.kernel.packet_buffer(0.));
                                if !consume.forced {
                                    state.reconcile_suppressed_begin(host, id)?;
                                }
                                return Ok(Some(false));
                            }
                        }
                    }
                    let duration = n(&event["duration"]);
                    let changed = abnormality.is_some_and(|a| {
                        a.stacks != n(&event["stacks"]) || duration != a.duration
                    });
                    if !changed
                        && state
                            .state
                            .lock()
                            .unwrap()
                            .begins
                            .get(&id)
                            .is_some_and(|until| *until > host.now() as f64)
                    {
                        return Ok(Some(false));
                    }
                    const INFINITE_DURATION: f64 = 2_147_483_647.;
                    state.cancel(host, id);
                    let infinite = duration >= INFINITE_DURATION;
                    let adjusted = if infinite {
                        duration
                    } else {
                        (duration - host.kernel.ping.values().0 - host.kernel.ping.values().1)
                            .max(0.)
                    };
                    if !infinite {
                        Arc::make_mut(event)["duration"] = json!(adjusted);
                        state.schedule_end(host, id, adjusted)?;
                    }
                    if abnormality.is_some() && !refresh {
                        host.send_ref(dispatch, "S_ABNORMALITY_REFRESH", event)?;
                        return Ok(Some(false));
                    }
                    if refresh && abnormality.is_none() {
                        state.send_reconciled(host, dispatch, "S_ABNORMALITY_BEGIN", id, event)?;
                        return Ok(Some(false));
                    }
                    Ok(if infinite { None } else { Some(true) })
                },
            )?;
        }
        let state = instance.clone();
        let ae_layout = host.flat_layout(dispatch, "S_ABNORMALITY_END")?;
        let f_ae_target = ae_layout.as_deref().and_then(|l| l.field("target"));
        let f_ae_id = ae_layout.as_deref().and_then(|l| l.field("id"));
        host.hook_lazy_ro(
            dispatch,
            "S_ABNORMALITY_END",
            options(-5., Some(false), Some(false)),
            move |host, dispatch, view, _| {
                let id = if let Some(r) = view.flat() {
                    if !f_ae_target
                        .and_then(|f| r.read_u64(f))
                        .is_some_and(|t| host.kernel.library.is_me(t))
                    {
                        return Ok(None);
                    }
                    f_ae_id.and_then(|f| r.read_u32(f)).unwrap_or(0)
                } else {
                    let fields = view.parsed(dispatch)?;
                    if !fields
                        .get("target")
                        .and_then(toolbox_core::FieldValue::as_u64)
                        .is_some_and(|t| host.kernel.library.is_me(t))
                    {
                        return Ok(None);
                    }
                    fields
                        .get("id")
                        .and_then(toolbox_core::FieldValue::as_u64)
                        .unwrap_or(0) as u32
                };
                if !host.enabled(None)? {
                    return Ok(None);
                }
                let now = host.now() as f64;
                if host.kernel.library.job() == 9 {
                    let (in_ends, in_begins) = {
                        let state = state.state.lock().unwrap();
                        (
                            state.ends.get(&id).is_some_and(|until| *until > now),
                            state.begins.get(&id).is_some_and(|until| *until > now),
                        )
                    };
                    if in_ends {
                        if host
                            .kernel
                            .effects
                            .abnormality_entry(id, false)
                            .is_some_and(|a| !a.fake)
                        {
                            return Ok(None);
                        }
                        return Ok(Some(false));
                    }
                    if in_begins {
                        return Ok(Some(false));
                    }
                    state.cancel(host, id);
                    return Ok(None);
                }
                let blocked = {
                    let state = state.state.lock().unwrap();
                    let blocked = [&state.ends, &state.begins]
                        .into_iter()
                        .any(|map| map.get(&id).is_some_and(|until| *until > now));
                    blocked
                };
                if blocked {
                    return Ok(Some(false));
                }
                state.cancel(host, id);
                Ok(None)
            },
        )?;
        let state = instance.clone();
        host.reset_hooks(dispatch, move |host, _| {
            state.clear(host);
            Ok(())
        })?;
        Ok(instance)
    }
    pub fn speculative_speed(&self, id: u32, applying: bool) -> bool {
        self.state.lock().unwrap().speculative_speed == Some((id, applying))
    }
    fn with_speculative_speed<T>(
        &self,
        id: u32,
        applying: bool,
        f: impl FnOnce() -> Result<T>,
    ) -> Result<T> {
        let previous = self
            .state
            .lock()
            .unwrap()
            .speculative_speed
            .replace((id, applying));
        let result = f();
        self.state.lock().unwrap().speculative_speed = previous;
        result
    }
    fn send_reconciled(
        &self,
        host: &Host,
        dispatch: &mut Dispatch,
        name: &str,
        _id: u32,
        event: &Value,
    ) -> Result<()> {
        let previous = self.state.lock().unwrap().speculative_speed.take();
        let result = host.send_ref(dispatch, name, event);
        self.state.lock().unwrap().speculative_speed = previous;
        result?;
        Ok(())
    }
    fn cancel(&self, host: &Host, id: u32) {
        let timer = self.state.lock().unwrap().timers.remove(&id);
        host.cancel(timer);
    }
    fn clear(&self, host: &Host) {
        let state = std::mem::take(&mut *self.state.lock().unwrap());
        for (_, timer) in state.timers {
            host.cancel(Some(timer));
        }
    }
    fn end(&self, host: &Host, dispatch: &mut Dispatch, id: u32) -> Result<()> {
        let raw_gid = host.kernel.library.game_id();
        let target = if raw_gid == u64::MAX { 0 } else { raw_gid };
        self.with_speculative_speed(id, false, || {
            if host
                .send_flat(dispatch, "S_ABNORMALITY_END", false, |k, ty| match k {
                    "target" => flat_u64(ty, target),
                    "id" => flat_u64(ty, u64::from(id)),
                    _ => None,
                })?
                .is_none()
            {
                host.send(
                    dispatch,
                    "S_ABNORMALITY_END",
                    json!({"target": target, "id": id}),
                )?;
            }
            Ok(())
        })?;
        self.state
            .lock()
            .unwrap()
            .ends
            .insert(id, host.now() as f64 + host.kernel.packet_buffer(0.));
        Ok(())
    }
    fn schedule_end(self: &Arc<Self>, host: &Host, id: u32, duration: f64) -> Result<()> {
        let state = self.clone();
        let timer = host.timer(duration, move |host, dispatch| {
            state.end(host, dispatch, id)
        })?;
        self.state.lock().unwrap().timers.insert(id, timer);
        Ok(())
    }
    fn start(
        self: &Arc<Self>,
        host: &Host,
        dispatch: &mut Dispatch,
        id: u32,
        skill: u32,
        duration: Option<f64>,
    ) -> Result<()> {
        if let Some(pending) = self.state.lock().unwrap().pending_begins.get_mut(&skill) {
            pending.retain(|pending| *pending != id);
        }
        let Some(data) = host.kernel.record_shared("abnormality", &id.to_string()) else {
            return Ok(());
        };
        let is_gunner = host.kernel.library.job() == 9;
        if is_gunner {
            let target_level = n(&data["level"]);
            for (active_id, active_level) in host
                .kernel
                .effects
                .abnormalities_with_kind(&data["kind"])
            {
                if active_id != id && active_level <= target_level {
                    self.end(host, dispatch, active_id)?;
                }
            }
        }
        let abnormality = host.kernel.effects.abnormality_entry(id, false);
        let duration = if let Some(d) = duration {
            d
        } else if is_gunner && crate::settings::truthy(&data["infinity"]) {
            2_147_483_647.
        } else if crate::settings::truthy(&data["time"]) {
            n(&data["time"])
        } else {
            0.
        };
        let stacks = abnormality
            .map(|a| a.stacks)
            .filter(|&s| s.is_finite() && s != 0.)
            .unwrap_or(1.);
        let payload = json!({
            "target": host.kernel.library.game_id(),
            "source": 0,
            "id": id,
            "duration": duration,
            "stacks": stacks
        });
        if abnormality.is_some() {
            host.send(dispatch, "S_ABNORMALITY_REFRESH", payload)?;
        } else {
            self.with_speculative_speed(id, true, || {
                host.send(dispatch, "S_ABNORMALITY_BEGIN", payload)?;
                Ok(())
            })?;
        }
        self.state
            .lock()
            .unwrap()
            .begins
            .insert(id, host.now() as f64 + host.kernel.packet_buffer(0.));
        self.cancel(host, id);
        if duration < 2_147_483_647. {
            self.schedule_end(host, id, duration)?;
        }
        Ok(())
    }
    fn reconcile(self: &Arc<Self>, host: &Host, id: u32, removed: bool) -> Result<()> {
        let server = host.kernel.effects.abnormality_entry(id, true);
        let local = host.kernel.effects.abnormality_entry(id, false);
        let started_at = host.now() as f64;
        let state = self.clone();
        host.timer(host.kernel.packet_buffer(100.),move|host,dispatch|{
            let next_server=host.kernel.effects.abnormality_entry(id,true);let next_local=host.kernel.effects.abnormality_entry(id,false);
            let server_changed=match(server,next_server){(None,Some(_))=>true,(Some(old),Some(new))=>new.time>old.time,_=>false};
            if !removed && server_changed || removed && server.is_some() && next_server.is_none() || removed && server.is_none() && next_server.is_none(){return Ok(());}
            if !removed && local.is_some() && next_local.is_none(){return Ok(());}
            if host.kernel.library.job() == 9 && !removed && !next_local.is_some_and(|a| a.time <= started_at) {return Ok(());}
            if !removed{
                state.cancel(host,id);state.state.lock().unwrap().begins.remove(&id);
                state.send_reconciled(host,dispatch,"S_ABNORMALITY_END",id,&json!({"target":host.kernel.library.game_id(),"id":id}))?;return Ok(());
            }
            let Some(local)=local else{return Ok(())};
            let data=next_server.filter(|server|server.time>local.time).unwrap_or(local);
            let stored = data.duration;
            let duration = if stored >= 2_147_483_647. {
                stored
            } else {
                (stored - (host.now() as f64 - data.time)).max(0.)
            };
            if duration == 0. {
                return Ok(());
            }
            state.cancel(host,id);state.state.lock().unwrap().ends.remove(&id);
            state.send_reconciled(host,dispatch,"S_ABNORMALITY_BEGIN",id,&json!({"target":host.kernel.library.game_id(),"source":0,"id":id,"duration":duration,"stacks":data.stacks}))?;Ok(())
        })?;
        Ok(())
    }
    fn reconcile_suppressed_begin(self: &Arc<Self>, host: &Host, id: u32) -> Result<()> {
        let state = self.clone();
        host.timer(host.kernel.packet_buffer(100.), move |host, dispatch| {
            let Some(next_server) = host.kernel.effects.abnormality_entry(id, true) else {
                return Ok(());
            };
            if host.kernel.effects.has_abnormality(id, false) {
                return Ok(());
            }
            let (ping, jitter) = host.kernel.ping.values();
            let duration = (next_server.duration
                - (host.now() as f64 - next_server.time)
                - ping
                - jitter)
                .max(0.);
            if duration == 0. {
                return Ok(());
            }
            state.cancel(host, id);
            state.state.lock().unwrap().ends.remove(&id);
            state.send_reconciled(
                host,
                dispatch,
                "S_ABNORMALITY_BEGIN",
                id,
                &json!({
                    "target": host.kernel.library.game_id(),
                    "source": 0,
                    "id": id,
                    "duration": duration,
                    "stacks": next_server.stacks
                }),
            )?;
            if duration <= 2147483647. {
                state.schedule_end(host, id, duration)?;
            }
            Ok(())
        })?;
        Ok(())
    }
}
struct SpeedChange {
    value: f64,
    abnormality: u32,
    applying: bool,
    timer: u64,
}
#[derive(Default)]
struct SpeedState {
    next: u64,
    pending: BTreeMap<u64, SpeedChange>,
    server_bonus: Option<f64>,
}
pub fn install_effects(
    host: &Host,
    dispatch: &mut Dispatch,
    abnormalities: &Arc<Abnormalities>,
) -> Result<()> {
    let state = Arc::new(Mutex::new(SpeedState::default()));
    let has_pending = Arc::new(AtomicBool::new(false));
    for name in [
        "S_ABNORMALITY_BEGIN",
        "S_ABNORMALITY_REFRESH",
        "S_ABNORMALITY_END",
    ] {
        let shared = state.clone();
        let has_pending = has_pending.clone();
        let layout = host.flat_layout(dispatch, name)?;
        let f_target = layout.as_deref().and_then(|l| l.field("target"));
        let f_id = layout.as_deref().and_then(|l| l.field("id"));
        host.hook_lazy_ro(
            dispatch,
            name,
            options(-100., Some(false), Some(false)),
            move |host, dispatch, view, _| {
                if !has_pending.load(Ordering::Acquire) {
                    return Ok(None);
                }
                let abnorm_id = if let Some(r) = view.flat() {
                    if !f_target
                        .and_then(|f| r.read_u64(f))
                        .is_some_and(|t| host.kernel.library.is_me(t))
                    {
                        return Ok(None);
                    }
                    f_id.and_then(|f| r.read_u32(f)).unwrap_or(0)
                } else {
                    let fields = view.parsed(dispatch)?;
                    if !fields
                        .get("target")
                        .and_then(toolbox_core::FieldValue::as_u64)
                        .is_some_and(|t| host.kernel.library.is_me(t))
                    {
                        return Ok(None);
                    }
                    fields
                        .get("id")
                        .and_then(toolbox_core::FieldValue::as_u64)
                        .unwrap_or(0) as u32
                };
                let mut restore = 0.;
                let timers: Vec<u64> = {
                    let mut guard = shared.lock().unwrap();
                    let keys: Vec<_> = guard
                        .pending
                        .iter()
                        .filter(|(_, entry)| entry.abnormality == abnorm_id)
                        .map(|(key, _)| *key)
                        .collect();
                    let mut timers = Vec::with_capacity(keys.len());
                    for key in keys {
                        if let Some(entry) = guard.pending.remove(&key) {
                            timers.push(entry.timer);
                            // A server refresh refutes an early local S_ABNORMALITY_END:
                            // restore the subtracted ASpd bonus immediately instead of
                            // waiting for rollback or spawning a fresh speculative timer.
                            if name == "S_ABNORMALITY_REFRESH" && !entry.applying {
                                restore -= entry.value;
                            }
                        }
                    }
                    if guard.pending.is_empty() {
                        has_pending.store(false, Ordering::Release);
                    }
                    timers
                };
                for timer in timers {
                    host.cancel(Some(timer));
                }
                if restore != 0. {
                    let player = host.kernel.library.player_shared();
                    let mut packet = player["previous_sPlayerStatUpdate"].clone();
                    packet["attackSpeedBonus"] = json!(n(&player["attackSpeedBonus"]) + restore);
                    host.send(dispatch, "S_PLAYER_STAT_UPDATE", packet)?;
                }
                Ok(None)
            },
        )?;
    }
    for (name, applying) in [("S_ABNORMALITY_BEGIN", true), ("S_ABNORMALITY_END", false)] {
        let shared = state.clone();
        let has_pending = has_pending.clone();
        let abnorms = abnormalities.clone();
        let layout = host.flat_layout(dispatch, name)?;
        let f_target = layout.as_deref().and_then(|l| l.field("target"));
        let f_id = layout.as_deref().and_then(|l| l.field("id"));
        let f_stacks = layout.as_deref().and_then(|l| l.field("stacks"));
        host.hook_lazy_ro(
            dispatch,
            name,
            options(100., Some(true), Some(false)),
            move |host, dispatch, view, _| {
                let (abnorm_id, event_stacks) = if let Some(r) = view.flat() {
                    if !f_target
                        .and_then(|f| r.read_u64(f))
                        .is_some_and(|t| host.kernel.library.is_me(t))
                    {
                        return Ok(None);
                    }
                    let id = f_id.and_then(|f| r.read_u32(f)).unwrap_or(0);
                    let stacks = f_stacks.and_then(|f| r.read_f64(f)).unwrap_or(f64::NAN);
                    (id, stacks)
                } else {
                    let fields = view.parsed(dispatch)?;
                    if !fields
                        .get("target")
                        .and_then(toolbox_core::FieldValue::as_u64)
                        .is_some_and(|t| host.kernel.library.is_me(t))
                    {
                        return Ok(None);
                    }
                    let id = fields
                        .get("id")
                        .and_then(toolbox_core::FieldValue::as_u64)
                        .unwrap_or(0) as u32;
                    let stacks = fields
                        .get("stacks")
                        .and_then(toolbox_core::FieldValue::as_u64)
                        .map(|v| v as f64)
                        .unwrap_or(f64::NAN);
                    (id, stacks)
                };
                if !host.enabled(None)? {
                    return Ok(None);
                }
                let Some(data) = ({
                    let mut buf = [0u8; 12];
                    let mut x = abnorm_id;
                    let mut i = buf.len();
                    if x == 0 {
                        i -= 1;
                        buf[i] = b'0';
                    } else {
                        while x > 0 {
                            i -= 1;
                            buf[i] = b'0' + (x % 10) as u8;
                            x /= 10;
                        }
                    }
                    let key = std::str::from_utf8(&buf[i..]).unwrap();
                    host.kernel.record_shared("abnormality", key)
                }) else {
                    return Ok(None);
                };
                let suppress_speed = !abnorms.speculative_speed(abnorm_id, applying);
                let stacks = if applying {
                    if event_stacks.is_finite() && event_stacks > 0. {
                        event_stacks
                    } else {
                        1.
                    }
                } else {
                    host.kernel
                        .effects
                        .abnormality_entry(abnorm_id, true)
                        .map(|a| a.stacks)
                        .filter(|s| s.is_finite() && *s > 0.)
                        .unwrap_or(1.)
                };
                for effect in data["AbnormalityEffect"].as_array().into_iter().flatten() {
                    let kind = numeric_u32(&effect["type"]).unwrap_or(0);
                    let method = numeric_u32(&effect["method"]).unwrap_or(0);
                    let job = host.kernel.library.job();
                    if kind == 210 && ![0, 9].contains(&job) {
                        continue;
                    }
                    if kind == 24 {
                        if suppress_speed {
                            continue;
                        }
                        let player = host.kernel.library.player_shared();
                        let value = match method {
                            2 => {
                                if job == 9 {
                                    n(&effect["value"])
                                } else {
                                    n(&effect["value"]) * stacks
                                }
                            }
                            3 => ((n(&effect["value"]) - 1.) * n(&player["attackSpeed"]) + 0.5)
                                .floor(),
                            _ => continue,
                        };
                        if value.is_nan() {
                            continue;
                        }
                        let value = value * if applying { 1. } else { -1. };
                        let key = {
                            let mut state = shared.lock().unwrap();
                            state.next =
                                state.next.checked_add(1).context("Speed owner exhausted")?;
                            state.next
                        };
                        let pending = shared.clone();
                        let hp = has_pending.clone();
                        // Match state.ends (ping + jitter + 100) so the rollback timer never
                        // fires jitter ms before the server's real S_ABNORMALITY_END arrives.
                        let timeout = host.kernel.packet_buffer(0.);
                        let timer = host.timer(timeout, move |host, dispatch| {
                            let Some(entry) = ({
                                let mut guard = pending.lock().unwrap();
                                let e = guard.pending.remove(&key);
                                if guard.pending.is_empty() {
                                    hp.store(false, Ordering::Release);
                                }
                                e
                            }) else {
                                return Ok(());
                            };
                            host.cancel(Some(entry.timer));
                            let player = host.kernel.library.player_shared();
                            let mut packet = player["previous_sPlayerStatUpdate"].clone();
                            packet["attackSpeedBonus"] =
                                json!(n(&player["attackSpeedBonus"]) - entry.value);
                            host.send(dispatch, "S_PLAYER_STAT_UPDATE", packet)?;
                            Ok(())
                        })?;
                        {
                            let mut guard = shared.lock().unwrap();
                            guard.pending.insert(
                                key,
                                SpeedChange {
                                    value,
                                    abnormality: abnorm_id,
                                    applying,
                                    timer,
                                },
                            );
                            has_pending.store(true, Ordering::Release);
                        }
                        let mut packet = player["previous_sPlayerStatUpdate"].clone();
                        packet["attackSpeedBonus"] = json!(n(&player["attackSpeedBonus"]) + value);
                        host.send(dispatch, "S_PLAYER_STAT_UPDATE", packet)?;
                    } else if (applying && kind == 209 && method == 3) || kind == 210 && method == 0
                    {
                        let enabled = if kind == 209 { true } else { !applying };
                        for category in data["bySkillCategory"]
                            .as_array()
                            .into_iter()
                            .flatten()
                            .filter(|category| crate::settings::truthy(category))
                        {
                            host.send(
                                dispatch,
                                "S_SKILL_CATEGORY",
                                json!({"category":category,"enabled":enabled}),
                            )?;
                        }
                    }
                }
                Ok(None)
            },
        )?;
    }
    let shared = state.clone();
    let hp_stat = has_pending.clone();
    host.hook_cow(
        dispatch,
        "S_PLAYER_STAT_UPDATE",
        options(-1050., Some(false), Some(false)),
        move |host, _, event, _| {
            let raw_bonus = n(&event["attackSpeedBonus"]);
            let (timers, adjusted) = {
                let mut guard = shared.lock().unwrap();
                let delta = guard.server_bonus.map(|prev| raw_bonus - prev);
                if raw_bonus.is_finite() {
                    guard.server_bonus = Some(raw_bonus);
                }
                if guard.pending.is_empty() {
                    return Ok(None);
                }
                let mut timers = Vec::new();
                // If the server's S_PLAYER_STAT_UPDATE already reflects a pending
                // predicted ASpd change (arriving ahead of S_ABNORMALITY_END/BEGIN),
                // reconcile it here instead of applying the same delta twice.
                if let Some(d) = delta.filter(|d| d.is_finite() && d.abs() > 1e-6) {
                    let total: f64 = guard.pending.values().map(|entry| entry.value).sum();
                    if (total - d).abs() < 1e-6 {
                        for (_, entry) in std::mem::take(&mut guard.pending) {
                            timers.push(entry.timer);
                        }
                    } else if let Some(matched_key) = guard
                        .pending
                        .iter()
                        .find(|(_, entry)| (entry.value - d).abs() < 1e-6)
                        .map(|(k, _)| *k)
                    {
                        if let Some(entry) = guard.pending.remove(&matched_key) {
                            timers.push(entry.timer);
                        }
                    }
                }
                if guard.pending.is_empty() {
                    hp_stat.store(false, Ordering::Release);
                }
                let remaining: f64 = guard.pending.values().map(|entry| entry.value).sum();
                (timers, remaining)
            };
            for timer in timers {
                host.cancel(Some(timer));
            }
            if adjusted == 0. {
                return Ok(None);
            }
            Arc::make_mut(event)["attackSpeedBonus"] = json!(raw_bonus + adjusted);
            Ok(Some(true))
        },
    )?;
    let shared = state.clone();
    host.reset_hooks(dispatch, move |host, _| {
        let timers: Vec<u64> = {
            let mut guard = shared.lock().unwrap();
            guard.server_bonus = None;
            has_pending.store(false, Ordering::Release);
            std::mem::take(&mut guard.pending)
                .into_values()
                .map(|entry| entry.timer)
                .collect()
        };
        for timer in timers {
            host.cancel(Some(timer));
        }
        Ok(())
    })?;
    Ok(())
}
