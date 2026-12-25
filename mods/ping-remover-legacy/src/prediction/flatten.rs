//! Late Raze-to-Flatten chain with bounded confirmation and normal fallback.
use super::{
    host::{id, number as n, options, Host},
    skills::evaluate::Request,
};
use anyhow::{Context, Result};
use serde_json::{json, Value};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc, Mutex,
};
use toolbox_core::FieldValue;
use toolbox_plugin::Dispatch;
#[derive(Clone)]
pub struct Attempt {
    pub key: u64,
    pub original: Value,
    pub original_id: u32,
    pub normal: u32,
    pub fast: u32,
    pub active: u32,
    pub previous_server: Option<u32>,
    pub packet: String,
    pub wait: f64,
    pub fallback: bool,
    pub started: u64,
    pub bind: bool,
    pub local: Option<u32>,
}
#[derive(Clone)]
struct Raze {
    id: u32,
    skill: u32,
    started: u64,
    ended: Option<u64>,
}
struct State {
    next: u64,
    recent: Option<Raze>,
    current: Option<Attempt>,
    timer: Option<u64>,
    internal: bool,
    confirmed_speed: Option<Value>,
}
pub struct Callbacks {
    pub stop: Arc<dyn Fn(&Host, &mut Dispatch, Attempt) -> Result<()> + Send + Sync>,
    pub fallback: Arc<dyn Fn(&Host, &mut Dispatch, Attempt) -> Result<()> + Send + Sync>,
    pub confirm: Arc<dyn Fn(&Host, &mut Dispatch, Attempt, Value) -> Result<()> + Send + Sync>,
    pub diagnostic: Arc<dyn Fn(&Host, &mut Dispatch, &str) -> Result<()> + Send + Sync>,
}
pub struct Flatten {
    state: Mutex<State>,
    has_current: AtomicBool,
    has_recent: AtomicBool,
    has_confirmed: AtomicBool,
    callbacks: Callbacks,
}
fn request(skill: u32) -> Request {
    Request {
        by_grant: false,
        press: None,
        original: Some(skill),
    }
}
fn minimum(a: f64, b: f64) -> f64 {
    if a.is_nan() || b.is_nan() {
        f64::NAN
    } else {
        a.min(b)
    }
}
fn server_cooldown(host: &Host) -> bool {
    host.kernel.core.cooldown_data(4, true).is_some_and(|data| {
        let data = data.lock().unwrap();
        n(&data["time"]) + n(&data["cooldown"]) > host.now() as f64
    })
}
impl Flatten {
    pub fn install(
        host: &Host,
        dispatch: &mut Dispatch,
        callbacks: Callbacks,
    ) -> Result<Arc<Self>> {
        let actor = Arc::new(Self {
            state: Mutex::new(State {
                next: 0,
                recent: None,
                current: None,
                timer: None,
                internal: false,
                confirmed_speed: None,
            }),
            has_current: AtomicBool::new(false),
            has_recent: AtomicBool::new(false),
            has_confirmed: AtomicBool::new(false),
            callbacks,
        });
        let st_layout = host.flat_layout(dispatch, "S_ACTION_STAGE")?;
        let f_st_gid = st_layout.as_deref().and_then(|l| l.field("gameId"));
        let f_st_stage = st_layout.as_deref().and_then(|l| l.field("stage"));
        let f_st_skill = st_layout.as_deref().and_then(|l| l.field("skill"));
        let f_st_id = st_layout.as_deref().and_then(|l| l.field("id"));
        let ae_layout = host.flat_layout(dispatch, "S_ACTION_END")?;
        let f_ae_gid = ae_layout.as_deref().and_then(|l| l.field("gameId"));
        let f_ae_id = ae_layout.as_deref().and_then(|l| l.field("id"));
        let f_ae_type = ae_layout.as_deref().and_then(|l| l.field("type"));
        let state = actor.clone();
        host.hook_lazy_ro(
            dispatch,
            "S_ACTION_STAGE",
            options(96., Some(true), Some(false)),
            move |host, dispatch, view, _| {
                if host.kernel.library.job() != 3 || !state.has_confirmed.load(Ordering::Acquire) {
                    return Ok(None);
                }
                let confirmed = state.state.lock().unwrap().confirmed_speed.clone();
                let skill_id = if let Some(r) = view.flat() {
                    if !f_st_gid
                        .and_then(|f| r.read_u64(f))
                        .is_some_and(|g| host.kernel.library.is_me(g))
                    {
                        return Ok(None);
                    }
                    f_st_skill
                        .and_then(|f| r.read_skill(f).map(|s| s.id).or_else(|| r.read_u32(f)))
                        .unwrap_or(0)
                } else {
                    let fields = view.parsed(dispatch)?;
                    if !fields
                        .get("gameId")
                        .and_then(FieldValue::as_u64)
                        .is_some_and(|g| host.kernel.library.is_me(g))
                    {
                        return Ok(None);
                    }
                    match fields.get("skill") {
                        Some(FieldValue::SkillId(s) | FieldValue::SkillId32(s)) => s.id,
                        Some(v) => v.as_u64().unwrap_or(0) as u32,
                        None => 0,
                    }
                };
                let Some(confirmed) = confirmed
                    .filter(|confirmed| id(&confirmed["skill"]) == skill_id && n(&confirmed["speed"]) > 0.)
                else {
                    return Ok(None);
                };
                let speed = n(&confirmed["speed"]);
                host.kernel.core.set_action_speed_typed(
                    super::skills::evaluate::Speed {
                        real: speed,
                        stage: speed,
                        projectile: n(&confirmed["projectileSpeed"]),
                        fixed: speed / host.kernel.library.aspd(),
                        not_fixed: speed,
                    },
                );
                Ok(None)
            },
        )?;
        let state = actor.clone();
        host.hook_lazy_ro(
            dispatch,
            "S_ACTION_STAGE",
            options(110., Some(true), Some(false)),
            move |host, dispatch, view, _| {
                if host.kernel.library.job() != 3 {
                    return Ok(None);
                }
                let (stage_num, skill, action_id) = if let Some(r) = view.flat() {
                    if !f_st_gid
                        .and_then(|f| r.read_u64(f))
                        .is_some_and(|g| host.kernel.library.is_me(g))
                    {
                        return Ok(None);
                    }
                    (
                        f_st_stage.and_then(|f| r.read_u32(f)).unwrap_or(0),
                        f_st_skill
                            .and_then(|f| r.read_skill(f).map(|s| s.id).or_else(|| r.read_u32(f)))
                            .unwrap_or(0),
                        f_st_id.and_then(|f| r.read_u32(f)).unwrap_or(0),
                    )
                } else {
                    let fields = view.parsed(dispatch)?;
                    if !fields
                        .get("gameId")
                        .and_then(FieldValue::as_u64)
                        .is_some_and(|g| host.kernel.library.is_me(g))
                    {
                        return Ok(None);
                    }
                    (
                        fields.get("stage").and_then(FieldValue::as_u64).unwrap_or(0) as u32,
                        match fields.get("skill") {
                            Some(FieldValue::SkillId(s) | FieldValue::SkillId32(s)) => s.id,
                            Some(v) => v.as_u64().unwrap_or(0) as u32,
                            None => 0,
                        },
                        fields.get("id").and_then(FieldValue::as_u64).unwrap_or(0) as u32,
                    )
                };
                if stage_num != 0 {
                    return Ok(None);
                }
                if skill / 10000 != 25
                    && !state.has_current.load(Ordering::Acquire)
                    && !state.has_recent.load(Ordering::Acquire)
                {
                    return Ok(None);
                }
                let reset = {
                    let mut guard = state.state.lock().unwrap();
                    let reset = guard
                        .current
                        .as_ref()
                        .is_some_and(|attempt| !attempt.bind || skill != attempt.active);
                    if !reset {
                        if let Some(attempt) = guard.current.as_mut() {
                            attempt.local = Some(action_id);
                            attempt.bind = false;
                        }
                    }
                    guard.recent = if host.kernel.library.job() == 3 && skill / 10000 == 25 {
                        state.has_recent.store(true, Ordering::Release);
                        Some(Raze {
                            id: action_id,
                            skill,
                            started: host.now(),
                            ended: None,
                        })
                    } else {
                        state.has_recent.store(false, Ordering::Release);
                        None
                    };
                    reset
                };
                if reset {
                    state.reset(host);
                }
                Ok(None)
            },
        )?;
        let state = actor.clone();
        host.hook_lazy_ro(
            dispatch,
            "S_ACTION_END",
            options(110., Some(true), Some(false)),
            move |host, dispatch, view, _| {
                if host.kernel.library.job() != 3
                    || (!state.has_recent.load(Ordering::Acquire)
                        && !state.has_current.load(Ordering::Acquire))
                {
                    return Ok(None);
                }
                let (end_id, end_type) = if let Some(r) = view.flat() {
                    if !f_ae_gid
                        .and_then(|f| r.read_u64(f))
                        .is_some_and(|g| host.kernel.library.is_me(g))
                    {
                        return Ok(None);
                    }
                    (
                        f_ae_id.and_then(|f| r.read_u32(f)).unwrap_or(0),
                        f_ae_type.and_then(|f| r.read_i32(f)).unwrap_or(0),
                    )
                } else {
                    let fields = view.parsed(dispatch)?;
                    if !fields
                        .get("gameId")
                        .and_then(FieldValue::as_u64)
                        .is_some_and(|g| host.kernel.library.is_me(g))
                    {
                        return Ok(None);
                    }
                    (
                        fields.get("id").and_then(FieldValue::as_u64).unwrap_or(0) as u32,
                        fields.get("type").and_then(FieldValue::as_u64).unwrap_or(0) as i32,
                    )
                };
                let reset = {
                    let mut guard = state.state.lock().unwrap();
                    if let Some(recent) = guard
                        .recent
                        .as_mut()
                        .filter(|recent| recent.id == end_id)
                    {
                        if end_type == 0 {
                            recent.ended = Some(host.now());
                        } else {
                            guard.recent = None;
                            state.has_recent.store(false, Ordering::Release);
                        }
                    }
                    !guard.internal
                        && guard.current.as_ref().is_some_and(|attempt| {
                            attempt.local == Some(end_id) && end_type != 0
                        })
                };
                if reset {
                    state.reset(host);
                }
                Ok(None)
            },
        )?;
        let state = actor.clone();
        host.hook_lazy_ro(
            dispatch,
            "S_ACTION_STAGE",
            options(-90., Some(false), None),
            move |host, dispatch, view, _| {
                if host.kernel.library.job() != 3 || !state.has_current.load(Ordering::Acquire) {
                    return Ok(None);
                }
                let ver = view.version();
                let fields = view.parsed(dispatch)?;
                let event = crate::game_model::shared_packet(dispatch, ver, fields);
                let attempt = state.current();
                let Some(attempt) = attempt.filter(|attempt| {
                    host.me(&event, "gameId")
                        && event["stage"] == 0
                        && Some(id(&event["id"])) != attempt.previous_server
                }) else {
                    return Ok(None);
                };
                if id(&event["skill"]) / 10000 != 4 {
                    state.reset(host);
                    return Ok(None);
                }
                let action = host.kernel.core.action_snap();
                let owns = attempt.local == action.last_stage_id_opt();
                let mismatch = id(&event["skill"]) != action.last_stage_skill
                    || n(&event["speed"]) != action.last_stage_speed;
                state.reset(host);
                if owns && mismatch {
                    {
                        state.state.lock().unwrap().confirmed_speed = Some((*event).clone());
                        state.has_confirmed.store(true, Ordering::Release);
                    }
                    let result = (state.callbacks.confirm)(
                        host,
                        dispatch,
                        attempt.clone(),
                        (*event).clone(),
                    );
                    {
                        state.state.lock().unwrap().confirmed_speed = None;
                        state.has_confirmed.store(false, Ordering::Release);
                    }
                    result?;
                }
                if id(&event["skill"]) != attempt.fast {
                    (state.callbacks.diagnostic)(host, dispatch, "flatten-last-result")?;
                }
                Ok(None)
            },
        )?;
        let state = actor.clone();
        host.hook_ro_for_job(
            dispatch,
            3,
            "S_CANNOT_START_SKILL",
            options(-10., Some(false), Some(false)),
            move |host, dispatch, event, _| {
                let Some(attempt) = state.current() else {
                    return Ok(None);
                };
                let skill = id(&event["skill"]);
                let rejected = if attempt.fallback {
                    [attempt.active, attempt.original_id, attempt.original_id]
                } else {
                    [attempt.fast, attempt.original_id, attempt.normal]
                };
                if !rejected.contains(&skill) {
                    return Ok(None);
                }
                if !attempt.fallback {
                    state.recover(host, dispatch, attempt.key)?;
                    return Ok(Some(false));
                }
                state.reset(host);
                (state.callbacks.stop)(host, dispatch, attempt)?;
                Ok(None)
            },
        )?;
        let state = actor.clone();
        host.hook_ro_for_job(
            dispatch,
            3,
            "C_CANCEL_SKILL",
            options(-90., Some(false), Some(false)),
            move |host, _, event, _| {
                if id(&event["skill"]) / 10000 == 4 {
                    state.reset(host);
                }
                Ok(None)
            },
        )?;
        let state = actor.clone();
        host.reset_hooks(dispatch, move |host, _| {
            state.reset(host);
            Ok(())
        })?;
        let state = actor.clone();
        host.hook_ro_for_job(
            dispatch,
            3,
            "S_CREATURE_LIFE",
            options(-90., None, Some(false)),
            move |host, _, event, _| {
                if host.me(event, "gameId") && event["alive"] == false {
                    state.reset(host);
                }
                Ok(None)
            },
        )?;
        let state = actor.clone();
        let handle = host.clone();
        host.runtime.clone().on(
            &host.owner,
            "prediction.action.reaction",
            false,
            move |_, _, _| {
                state.reset(&handle);
                Ok(())
            },
        )?;
        Ok(actor)
    }
    pub fn active(&self) -> bool {
        self.has_current.load(Ordering::Acquire) || self.has_recent.load(Ordering::Acquire)
    }
    pub fn reset(&self, host: &Host) {
        if !self.active() {
            return;
        }
        let timer = {
            let mut state = self.state.lock().unwrap();
            state.current = None;
            state.recent = None;
            self.has_current.store(false, Ordering::Release);
            self.has_recent.store(false, Ordering::Release);
            state.timer.take()
        };
        host.cancel(timer);
    }
    fn current(&self) -> Option<Attempt> {
        if !self.has_current.load(Ordering::Acquire) {
            return None;
        }
        self.state.lock().unwrap().current.clone()
    }
    pub fn set_active(&self, key: u64, skill: u32) {
        if let Some(attempt) = self
            .state
            .lock()
            .unwrap()
            .current
            .as_mut()
            .filter(|attempt| attempt.key == key)
        {
            attempt.active = skill;
        }
    }
    fn valid_base(&self, host: &Host) -> Result<bool> {
        if host.kernel.library.job() != 3 || !host.kernel.library.alive() {
            return Ok(false);
        }
        Ok(host.enabled(None)? && host.kernel.can_cast())
    }
    pub fn valid(&self, host: &Host, key: Option<u64>) -> Result<bool> {
        Ok(key.is_none()
            || self
                .current()
                .is_some_and(|attempt| Some(attempt.key) == key)
                && self.valid_base(host)?)
    }
    pub fn prepare(
        &self,
        host: &Host,
        name: &str,
        event: &mut Arc<Value>,
        fake: bool,
    ) -> Result<(bool, Option<u64>)> {
        if fake {
            return Ok((true, None));
        }
        let skill = id(&event["skill"]);
        if let Some(attempt) = self.current() {
            if name == "C_START_SKILL"
                && skill / 10000 == 4
                && self.valid(host, Some(attempt.key))?
            {
                return Ok((false, None));
            }
            self.reset(host);
        }
        if host.kernel.library.job() != 3 {
            return Ok((true, None));
        }
        let source = {
            let mut guard = self.state.lock().unwrap();
            let src = guard.recent.take();
            self.has_recent.store(false, Ordering::Release);
            src
        };
        if source.is_none()
            || name != "C_START_SKILL"
            || skill / 10000 != 4
            || ![0, 1].contains(&(skill % 100))
            || event["continue"] == true
            || !self.valid_base(host)?
            || host.kernel.core.action_snap().in_action
            || server_cooldown(host)
        {
            return Ok((true, None));
        }
        let source = source.unwrap();
        let action = host.kernel.core.action_snap();
        let Some(ended) = source.ended else {
            return Ok((true, None));
        };
        if host.now() < ended
            || host.now() - ended > 120
            || action.last_end_id_opt() != Some(source.id)
            || action.last_end_type != 0
            || action.last_stage_id_opt() != Some(source.id)
            || action.server_in_action != Some(true)
            || action.server_stage_skill != source.skill
            || action.server_stage_time < source.started as f64
        {
            return Ok((true, None));
        }
        let normal = host.evaluate(|e| e.new_skill(skill, request(skill)))?;
        if !normal.has("noAction")
            || host
                .evaluate(|e| e.can_cast_plan(&normal, request(skill)))?
                .is_some_and(|result| result < -2)
        {
            return Ok((true, None));
        }
        let Some(normal_data) = normal.skill.and_then(|id| host.kernel.tables.info(id)) else {
            return Ok((true, None));
        };
        let chain = host.kernel.tables.info(source.skill);
        let fast = chain
            .as_ref()
            .and_then(|data| data["chains"]["4"].as_array())
            .into_iter()
            .flatten()
            .find_map(|sub| {
                normal_data["connectSkills"]
                    .get(format!("4-{}", id(sub)))
                    .map(|level| 40000 + id(level) * 100 + id(sub))
            });
        let Some(fast) = fast.filter(|fast| host.kernel.tables.contains(*fast)) else {
            return Ok((true, None));
        };
        if !host.enabled(Some(fast))? {
            return Ok((true, None));
        }
        let plan = host.evaluate(|e| e.new_skill(fast, request(fast)))?;
        if plan.skill != Some(fast)
            || !plan.has("noAction")
            || host
                .evaluate(|e| e.can_cast_plan(&plan, request(fast)))?
                .is_some_and(|result| result < -2)
        {
            return Ok((true, None));
        }
        let data = host
            .kernel
            .tables
            .info(fast)
            .context("Missing fast Flatten metadata")?;
        let speed = host.evaluate(|e| e.speed(fast))?;
        let (ping, jitter) = host.kernel.ping.values();
        let wait = (if ping.is_nan() { 0. } else { ping }
            + if jitter.is_nan() { 0. } else { jitter }
            + 50.)
            .max(100.);
        let scalar = |value: Option<&Value>| {
            value
                .filter(|value| !value.is_null())
                .map(n)
                .unwrap_or(f64::INFINITY)
        };
        let mut effect = minimum(
            minimum(
                scalar(data["cooldown"].get("delay")),
                scalar(data.get("lastHit")),
            ),
            scalar(data["cancels"].get("rearStartTime")),
        ) / speed.real;
        for consume in data["abnormalityConsume"]["stage"]
            .as_array()
            .into_iter()
            .flatten()
        {
            if host
                .kernel
                .effects
                .abnormality_data(id(&consume["id"]), false)
                .is_some()
            {
                effect = minimum(
                    effect,
                    n(&consume["delay"])
                        / if crate::settings::truthy(&consume["fixed"]) {
                            speed.fixed
                        } else {
                            speed.not_fixed
                        },
                );
            }
        }
        for apply in data["abnormalityApply"].as_array().into_iter().flatten() {
            effect = minimum(
                effect,
                n(&apply["delay"])
                    / if crate::settings::truthy(&apply["fixed"]) {
                        speed.fixed
                    } else {
                        speed.not_fixed
                    },
            );
        }
        if !(speed.real > 0. && wait + 20. < effect) {
            return Ok((true, None));
        }
        let mut state = self.state.lock().unwrap();
        state.next = state
            .next
            .checked_add(1)
            .context("Flatten request ID exhausted")?;
        let key = state.next;
        state.current = Some(Attempt {
            key,
            original: (**event).clone(),
            original_id: skill,
            normal: normal.skill.context("Missing normal Flatten")?,
            fast,
            active: fast,
            previous_server: action.server_stage_id_opt(),
            packet: name.into(),
            wait,
            fallback: false,
            started: host.now(),
            bind: true,
            local: None,
        });
        self.has_current.store(true, Ordering::Release);
        Arc::make_mut(event)["skill"]["id"] = json!(fast);
        Ok((true, Some(key)))
    }
    pub fn start(self: &Arc<Self>, host: &Host, key: Option<u64>) -> Result<bool> {
        let Some(key) = key else { return Ok(false) };
        if let Some(attempt) = self.current().filter(|attempt| attempt.key == key) {
            host.cancel(self.state.lock().unwrap().timer.take());
            let state = self.clone();
            // A late reply is not a rejection. Only an explicit server refusal
            // can request the normal fallback, never a predicted RTT timeout.
            let timer = host.timer(
                attempt.wait.max(host.kernel.packet_buffer(250.)),
                move |host, dispatch| {
                    if let Some(attempt) = state.current().filter(|a| a.key == key) {
                        state.reset(host);
                        if !server_cooldown(host) {
                            (state.callbacks.stop)(host, dispatch, attempt)?;
                        }
                    }
                    Ok(())
                },
            )?;
            self.state.lock().unwrap().timer = Some(timer);
        }
        Ok(true)
    }
    pub fn abandon(&self, host: &Host, key: Option<u64>) {
        if self
            .current()
            .is_some_and(|attempt| Some(attempt.key) == key)
        {
            self.reset(host);
        }
    }
    fn recover(self: &Arc<Self>, host: &Host, dispatch: &mut Dispatch, key: u64) -> Result<()> {
        let Some(mut attempt) = self.current().filter(|attempt| attempt.key == key) else {
            return Ok(());
        };
        host.cancel(self.state.lock().unwrap().timer.take());
        let action = host.kernel.core.action_snap();
        if !self.valid(host, Some(key))?
            || attempt.local.is_none()
            || attempt.local != action.last_stage_id_opt()
            || server_cooldown(host)
        {
            self.reset(host);
            return Ok(());
        }
        if attempt.fallback {
            self.reset(host);
            (self.callbacks.stop)(host, dispatch, attempt)?;
            (self.callbacks.diagnostic)(host, dispatch, "flatten-last-result")?;
            return Ok(());
        }
        attempt.fallback = true;
        attempt.active = attempt.normal;
        attempt.bind = true;
        {
            let mut state = self.state.lock().unwrap();
            state.current = Some(attempt.clone());
            state.internal = true;
        }
        let result = (self.callbacks.fallback)(host, dispatch, attempt);
        self.state.lock().unwrap().internal = false;
        result?;
        (self.callbacks.diagnostic)(host, dispatch, "flatten-last-result")?;
        Ok(())
    }
}
