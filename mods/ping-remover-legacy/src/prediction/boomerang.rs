//! Ninja Avalanche/second-Boomerang confirmation and bounded recovery.
use super::{
    host::{id, number as n, options, Host},
    skills::{evaluate::Request, resolve::Plan},
};
use anyhow::{Context, Result};
use serde_json::Value;
use std::sync::{Arc, Mutex};
use toolbox_plugin::Dispatch;
#[derive(Clone)]
struct Cast {
    key: u64,
    name: String,
    event: Value,
    skill: u32,
    started: u64,
    source_skill: u32,
    source_time: f64,
    source_server: Option<u32>,
    retry_delay: f64,
    next_retry: f64,
    retries: u32,
    previous_server: Option<u32>,
    previous_final: Option<u64>,
    earliest: f64,
    deadline: f64,
    local: u32,
    predicted: bool,
    retried: bool,
}
#[derive(Default)]
struct State {
    next: u64,
    current: Option<Cast>,
    timer: Option<u64>,
    expiry: Option<u64>,
    last_diagnostic: Option<u64>,
}
pub struct Callbacks {
    pub resend: Arc<
        dyn Fn(&Host, &mut Dispatch, &str, Value, Option<Plan>, Option<i32>) -> Result<()>
            + Send
            + Sync,
    >,
    pub diagnostic: Arc<dyn Fn(&Host, &mut Dispatch, &str) -> Result<()> + Send + Sync>,
}
pub struct Guard {
    state: Mutex<State>,
    callbacks: Callbacks,
}
fn avalanche(skill: u32) -> bool {
    skill / 10000 == 8 && [51, 52].contains(&(skill % 100))
}
fn source_stage(cast: &mut Cast, stage: &Value) -> bool {
    let skill = id(&stage["skill"]);
    if !avalanche(skill)
        || skill / 100 != cast.source_skill / 100
        || stage.get("id").is_none()
        || !(n(&stage["_time"]) >= cast.source_time)
    {
        return false;
    }
    let id = id(&stage["id"]);
    if cast.source_server.is_none() {
        cast.source_server = Some(id);
    }
    cast.source_server == Some(id)
}
fn cooldown(host: &Host, skill: u32, server: bool) -> f64 {
    host.kernel
        .core
        .cooldown_data(skill, server)
        .map(|data| {
            let data = data.lock().unwrap();
            let value = |key| {
                data.get(key)
                    .filter(|v| crate::settings::truthy(v))
                    .map(n)
                    .unwrap_or(0.)
            };
            value("time") + value("cooldown")
        })
        .unwrap_or(0.)
}
impl Guard {
    pub fn install(
        host: &Host,
        dispatch: &mut Dispatch,
        callbacks: Callbacks,
    ) -> Result<Arc<Self>> {
        let actor = Arc::new(Self {
            state: Mutex::new(State::default()),
            callbacks,
        });
        for name in [
            "S_ACTION_STAGE",
            "S_ACTION_END",
            "S_ABNORMALITY_BEGIN",
            "S_ABNORMALITY_REFRESH",
            "S_ABNORMALITY_END",
            "S_START_COOLTIME_SKILL",
            "S_DECREASE_COOLTIME_SKILL",
        ] {
            let state = actor.clone();
            host.hook_lazy_ro(
                dispatch,
                name,
                options(110., Some(false), None),
                move |host, dispatch, _, _| {
                    if host.kernel.library.job() == 11 && state.state.lock().unwrap().current.is_some() {
                        state.check(host, dispatch)?;
                    }
                    Ok(None)
                },
            )?;
        }
        let state = actor.clone();
        host.hook_ro_for_job(
            dispatch,
            11,
            "S_ACTION_STAGE",
            options(110., Some(true), Some(false)),
            move |host, dispatch, event, _| {
                if !host.me(event, "gameId") {
                    return Ok(None);
                }
                let cast = state.current();
                if let Some(cast) = cast {
                    if !cast.predicted && id(&event["skill"]) == cast.skill {
                        if let Some(current) = state
                            .state
                            .lock()
                            .unwrap()
                            .current
                            .as_mut()
                            .filter(|current| current.key == cast.key)
                        {
                            current.local = id(&event["id"]);
                            current.predicted = true;
                        }
                    } else if id(&event["id"]) != cast.local {
                        state.reset(host, dispatch, host.now() as f64 >= cast.earliest)?;
                    }
                }
                Ok(None)
            },
        )?;
        for name in [
            "S_ACTION_END",
            "S_START_COOLTIME_SKILL",
            "S_DECREASE_COOLTIME_SKILL",
        ] {
            let state = actor.clone();
            host.hook_lazy_ro(
                dispatch,
                name,
                options(110., Some(true), Some(false)),
                move |host, dispatch, _, _| {
                    if host.kernel.library.job() == 11 && state.state.lock().unwrap().current.is_some() {
                        state.check(host, dispatch)?;
                    }
                    Ok(None)
                },
            )?;
        }
        let state = actor.clone();
        host.reset_hooks(dispatch, move |host, dispatch| {
            state.reset(host, dispatch, false)
        })?;
        let state = actor.clone();
        host.hook_ro_for_job(
            dispatch,
            11,
            "S_CREATURE_LIFE",
            options(0., None, Some(false)),
            move |host, dispatch, event, _| {
                if host.me(event, "gameId") && event["alive"] == false {
                    state.reset(host, dispatch, false)?;
                }
                Ok(None)
            },
        )?;
        let state = actor.clone();
        host.hook_ro_for_job(
            dispatch,
            11,
            "C_CANCEL_SKILL",
            options(0., Some(false), Some(false)),
            move |host, dispatch, event, _| {
                if state.current().is_some_and(|cast| {
                    [cast.skill, id(&cast.event["skill"])].contains(&id(&event["skill"]))
                        || !cast.predicted && id(&event["skill"]) == cast.source_skill
                }) {
                    state.reset(host, dispatch, false)?;
                }
                Ok(None)
            },
        )?;
        let state = actor.clone();
        host.hook_ro_me_for_job(
            dispatch,
            11,
            "S_EACH_SKILL_RESULT",
            "target",
            options(0., Some(false), Some(false)),
            move |host, dispatch, event, _| {
                if crate::settings::truthy(&event["reaction"]["enable"])
                    && !host.me(event, "source")
                {
                    state.reset(host, dispatch, false)?;
                }
                Ok(None)
            },
        )?;
        Ok(actor)
    }
    fn current(&self) -> Option<Cast> {
        self.state.lock().unwrap().current.clone()
    }
    fn confirmed(host: &Host, cast: &Cast) -> bool {
        let action = host.kernel.core.action_snap();
        let buff = host.kernel.effects.abnormality_identity(10154351, true);
        (action.server_stage_id_opt() != cast.previous_server
            && action.server_stage_skill == cast.skill
            && action.server_stage_time >= cast.started as f64)
            || buff.is_some() && buff != cast.previous_final
    }
    pub fn reset(&self, host: &Host, dispatch: &mut Dispatch, diagnostic: bool) -> Result<()> {
        let (timer, expiry, save) = {
            let mut state = self.state.lock().unwrap();
            let present = state.current.take().is_some();
            let save = present
                && diagnostic
                && state
                    .last_diagnostic
                    .is_none_or(|time| host.now().saturating_sub(time) >= 1000);
            if save {
                state.last_diagnostic = Some(host.now());
            }
            (state.timer.take(), state.expiry.take(), save)
        };
        host.cancel(timer);
        host.cancel(expiry);
        if save {
            (self.callbacks.diagnostic)(host, dispatch, "boomerang-last-failure")?;
        }
        Ok(())
    }
    pub fn can_recover(
        &self,
        host: &Host,
        name: &str,
        event: &Value,
        plan: &Plan,
        result: Option<i32>,
    ) -> Result<bool> {
        if host.kernel.library.job() != 11
            || name != "C_START_SKILL"
            || id(&event["skill"]) != 210100
            || crate::settings::truthy(&event["continue"])
            || !plan
                .skill
                .is_some_and(|skill| [210111, 210113].contains(&skill))
            || result.is_some_and(|result| result < -2 && ![-5, -12].contains(&result))
        {
            return Ok(false);
        }
        let action = host.kernel.core.action_snap();
        let source = action.last_stage_skill;
        if !avalanche(source) {
            return Ok(false);
        }
        if result.is_some_and(|result| result < -2) && action.in_action {
            let remaining = host
                .evaluate(|e| e.animation_all(source, action.speed_real, None))?
                - (host.now() as f64 - action.last_stage_time);
            if remaining > (host.kernel.ping.values().1 + 50.).clamp(50., 250.) {
                return Ok(false);
            }
        }
        Ok(true)
    }
    pub fn capture(
        &self,
        host: &Host,
        dispatch: &mut Dispatch,
        name: &str,
        event: &Value,
        plan: &Plan,
        result: Option<i32>,
    ) -> Result<Option<u64>> {
        if !self.can_recover(host, name, event, plan, result)? {
            return Ok(None);
        }
        let action = host.kernel.core.action_shared();
        let source = &action["lastStage"];
        let skill = plan.skill.context("Missing Boomerang variant")?;
        {
            let mut state = self.state.lock().unwrap();
            if let Some(cast) = state.current.as_mut().filter(|cast| {
                !cast.predicted && cast.local == id(&source["id"]) && cast.skill == skill
            }) {
                cast.event = event.clone();
                return Ok(Some(cast.key));
            }
        }
        self.reset(host, dispatch, false)?;
        let (ping, jitter) = host.kernel.ping.values();
        let delay = ((ping + jitter) / 4.).ceil().clamp(20., 50.);
        let now = host.now();
        let mut state = self.state.lock().unwrap();
        state.next = state
            .next
            .checked_add(1)
            .context("Boomerang ownership exhausted")?;
        let key = state.next;
        let mut cast = Cast {
            key,
            name: name.into(),
            event: event.clone(),
            skill,
            started: now,
            source_skill: id(&source["skill"]),
            source_time: n(&source["_time"]),
            source_server: None,
            retry_delay: delay,
            next_retry: now as f64 + delay,
            retries: 0,
            previous_server: action["serverStage"]["id"].as_u64().map(|id| id as u32),
            previous_final: host.kernel.effects.abnormality_identity(10154351, true),
            earliest: now as f64 + (ping + jitter + 20.).max(20.),
            deadline: now as f64 + host.kernel.packet_buffer(350.).clamp(500., 1500.),
            local: id(&source["id"]),
            predicted: false,
            retried: false,
        };
        source_stage(&mut cast, &action["serverStage"]);
        state.current = Some(cast);
        Ok(Some(key))
    }
    fn schedule(self: &Arc<Self>, host: &Host, key: u64, delay: f64, expiry: bool) -> Result<()> {
        let actor = self.clone();
        let timer = host.timer(delay, move |host, dispatch| {
            if expiry {
                actor.state.lock().unwrap().expiry = None;
            } else {
                actor.state.lock().unwrap().timer = None;
            }
            if actor.current().is_some_and(|cast| cast.key == key) {
                actor.check(host, dispatch)?;
            }
            Ok(())
        })?;
        let mut state = self.state.lock().unwrap();
        if expiry {
            host.cancel(state.expiry.replace(timer));
        } else {
            host.cancel(state.timer.replace(timer));
        }
        Ok(())
    }
    pub fn start(
        self: &Arc<Self>,
        host: &Host,
        dispatch: &mut Dispatch,
        key: Option<u64>,
    ) -> Result<bool> {
        let Some(cast) = key.and_then(|key| self.current().filter(|cast| cast.key == key)) else {
            return Ok(false);
        };
        if self.state.lock().unwrap().expiry.is_none() {
            self.schedule(host, cast.key, cast.deadline - host.now() as f64, true)?;
        }
        self.check(host, dispatch)?;
        Ok(true)
    }
    pub fn handle_input(
        self: &Arc<Self>,
        host: &Host,
        dispatch: &mut Dispatch,
        name: &str,
        event: &Value,
    ) -> Result<bool> {
        if host.kernel.library.job() != 11 {
            return Ok(false);
        }
        let Some(cast) = self.current() else {
            return Ok(false);
        };
        if Self::confirmed(host, &cast) {
            self.reset(host, dispatch, false)?;
            return Ok(false);
        }
        if name != cast.name
            || id(&event["skill"]) != id(&cast.event["skill"])
            || crate::settings::truthy(&event["continue"])
        {
            self.reset(host, dispatch, false)?;
            return Ok(false);
        }
        if host.kernel.core.action_snap().last_stage_id != cast.local {
            return Ok(false);
        }
        if let Some(current) = self
            .state
            .lock()
            .unwrap()
            .current
            .as_mut()
            .filter(|current| current.key == cast.key)
        {
            current.event = event.clone();
        }
        self.check(host, dispatch)?;
        Ok(true)
    }
    fn check(self: &Arc<Self>, host: &Host, dispatch: &mut Dispatch) -> Result<()> {
        host.cancel(self.state.lock().unwrap().timer.take());
        let Some(mut cast) = self.current() else {
            return Ok(());
        };
        if Self::confirmed(host, &cast) {
            return self.reset(host, dispatch, false);
        }
        if host.now() as f64 >= cast.deadline {
            return self.reset(host, dispatch, true);
        }
        let action = host.kernel.core.action_shared();
        let player = host.kernel.library.player_shared();
        if id(&player["job"]) != 11
            || player["alive"] == false
            || !host.enabled(Some(id(&cast.event["skill"])))?
            || !host.kernel.can_cast()
            || id(&action["lastStage"]["id"]) != cast.local
            || action["inSpecialAction"] == true
        {
            return self.reset(
                host,
                dispatch,
                id(&action["lastStage"]["id"]) != cast.local && host.now() as f64 >= cast.earliest,
            );
        }
        if cast.retried {
            return Ok(());
        }
        let stage = &action["serverStage"];
        let end = &action["serverEnd"];
        let matches = source_stage(&mut cast, stage);
        if let Some(current) = self
            .state
            .lock()
            .unwrap()
            .current
            .as_mut()
            .filter(|current| current.key == cast.key)
        {
            current.source_server = cast.source_server;
        }
        if stage.is_object()
            && stage["id"].as_u64().map(|id| id as u32) != cast.previous_server
            && !matches
            && n(&stage["_time"]) >= cast.started as f64
        {
            return self.reset(host, dispatch, true);
        }
        let ended = action["serverInAction"] != true
            && matches
            && end["id"] == stage["id"]
            && id(&end["skill"]) == id(&stage["skill"])
            && n(&end["_time"]) >= n(&stage["_time"]);
        if ended && ![0, 4, 6].contains(&id(&end["type"])) {
            return self.reset(host, dispatch, false);
        }
        let retry = cast.retries < 4 && (ended || action["serverInAction"] == true && matches);
        if !ended && !retry {
            return Ok(());
        }
        let remaining = (if retry {
            cast.next_retry
        } else {
            cast.earliest
        })
        .max(if !retry && ended {
            n(&end["_time"]) + 20.
        } else {
            0.
        })
        .max(cooldown(host, cast.skill, true))
        .max(cooldown(host, cast.skill, false))
            - host.now() as f64;
        if remaining > 0. {
            if (host.now() as f64) + remaining < cast.deadline {
                self.schedule(host, cast.key, remaining, false)?;
            }
            return Ok(());
        }
        if host
            .kernel
            .effects
            .abnormality_data(10154350, true)
            .is_none()
            || host
                .kernel
                .effects
                .abnormality_data(10154351, true)
                .is_some()
        {
            return Ok(());
        }
        let request = Request {
            by_grant: cast.event["continue"] == true,
            press: cast.event["press"].as_bool(),
            original: Some(id(&cast.event["skill"])),
        };
        let plan = if cast.predicted {
            Plan::new(cast.skill).flag("noAction", true)
        } else {
            host.evaluate(|e| e.new_skill(id(&cast.event["skill"]), request))?
        };
        let result = host.evaluate(|e| e.can_cast(&plan.value(), request))?;
        if plan.skill != Some(cast.skill) {
            return self.reset(host, dispatch, true);
        }
        let future = plan.has("future") && plan.time.is_some_and(|time| time < 0.);
        if result.is_some_and(|result| result < -2) || future {
            if result.is_some_and(|result| [-5, -12].contains(&result)) || future {
                self.schedule(host, cast.key, cast.retry_delay, false)?;
            } else {
                self.reset(host, dispatch, true)?;
            }
            return Ok(());
        }
        if !retry {
            cast.retried = true;
            cast.deadline = host.now() as f64 + host.kernel.packet_buffer(150.).clamp(150., 1000.);
        } else {
            cast.retries += 1;
            cast.next_retry = host.now() as f64 + cast.retry_delay;
            let (ping, jitter) = host.kernel.ping.values();
            cast.earliest = host.now() as f64 + (ping + jitter + 20.).max(20.);
        }
        if let Some(current) = self
            .state
            .lock()
            .unwrap()
            .current
            .as_mut()
            .filter(|current| current.key == cast.key)
        {
            *current = cast.clone();
        }
        if !retry {
            self.schedule(host, cast.key, cast.deadline - host.now() as f64, true)?;
        } else {
            self.schedule(
                host,
                cast.key,
                if cast.retries < 4 {
                    cast.retry_delay
                } else {
                    cast.earliest - host.now() as f64
                },
                false,
            )?;
        }
        (self.callbacks.resend)(
            host,
            dispatch,
            &cast.name,
            cast.event.clone(),
            if cast.predicted { None } else { Some(plan) },
            result,
        )
    }
}
