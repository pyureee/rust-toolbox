//! Owned live adapters for the source-compared Ninja state machines.
use super::{
    host::{id, number as n, options, Host},
    ninja_qa::{self, Actor, Tick, View},
    skills::resolve::Plan,
};
use super::{ninja_retry as retry, skills::evaluate::Request};
use anyhow::Result;
use serde_json::{json, Value};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use toolbox_plugin::Dispatch;
pub struct Callbacks {
    pub send: Arc<dyn Fn(&Host, &mut Dispatch, &str, Value) -> Result<()> + Send + Sync>,
    pub stop: Arc<dyn Fn(&Host, &mut Dispatch, ninja_qa::Cast) -> Result<()> + Send + Sync>,
    pub reconcile:
        Arc<dyn Fn(&Host, &mut Dispatch, ninja_qa::Cast, Value) -> Result<()> + Send + Sync>,
}
pub struct QuickAttack {
    actor: Mutex<Actor>,
    timer: Mutex<Option<u64>>,
    callbacks: Callbacks,
}
fn enabled(host: &Host, skill: u32) -> Result<bool> {
    if host.kernel.library.job() != 11 || !host.kernel.library.alive() {
        return Ok(false);
    }
    host.enabled(Some(skill))
}
/// Whether Chakra Thrust (19) would cut the running skill before the server lets it. The server
/// ignores it then, and only a few repeats follow. Until that time it waits like any other skill.
fn too_early(host: &Host, skill: u32) -> bool {
    let action = host.kernel.core.action_snap();
    let source = host.kernel.tables.typed(action.last_stage_skill);
    let Some(source) = source.filter(|_| skill / 10000 == 19 && action.in_action) else {
        return false;
    };
    let elapsed = (host.now() as f64 - action.last_stage_time) * action.speed_real;
    if source.chain(19).is_some() {
        !source.cancels.pending(elapsed)
    } else {
        !source.cancels.rear(elapsed)
    }
}
impl QuickAttack {
    fn view(host: &Host, skill: u32) -> Result<View> {
        let action = host.kernel.core.action_snap();
        let (ping, jitter) = host.kernel.ping.values();
        let cooldown = host
            .kernel
            .core
            .cooldown_data(skill / 10000, true)
            .map(|cooldown| {
                let data = cooldown.lock().unwrap();
                (n(&data["time"]), n(&data["cooldown"]))
            });
        Ok(View {
            now: host.now(),
            enabled: enabled(host, skill)?,
            can_cast: host.kernel.can_cast(),
            special: action.in_special_action,
            in_action: action.in_action,
            local_id: action.last_stage_id_opt(),
            location: action.last_stage_loc.map(|v| json!({"x": v.x, "y": v.y, "z": v.z})),
            server_id: action.server_stage_id_opt(),
            ping,
            jitter,
            cooldown,
        })
    }
    pub fn install(
        host: &Host,
        dispatch: &mut Dispatch,
        callbacks: Callbacks,
    ) -> Result<Arc<Self>> {
        let state = Arc::new(Self {
            actor: Mutex::new(Actor::default()),
            timer: Mutex::new(None),
            callbacks,
        });
        let actor = state.clone();
        host.hook_ro_for_job(
            dispatch,
            11,
            "S_ACTION_STAGE",
            options(-90., Some(false), None),
            move |host, dispatch, event, _| {
                if !host.me(event, "gameId") || event["stage"] != 0 {
                    return Ok(None);
                }
                let cast = actor.actor.lock().unwrap().server_stage(
                    id(&event["skill"]),
                    id(&event["id"]),
                    id(&event["stage"]),
                    &event["loc"],
                    &Self::view(host, id(&event["skill"]))?,
                );
                if actor
                    .actor
                    .lock()
                    .unwrap()
                    .current
                    .as_ref()
                    .is_none_or(|cast| cast.confirmed)
                {
                    host.cancel(actor.timer.lock().unwrap().take());
                }
                if let Some(cast) = cast {
                    (actor.callbacks.reconcile)(host, dispatch, cast, event.clone())?;
                }
                Ok(None)
            },
        )?;
        for (name, stage) in [("S_ACTION_STAGE", true), ("S_ACTION_END", false)] {
            let actor = state.clone();
            host.hook_ro_for_job(
                dispatch,
                11,
                name,
                options(110., Some(true), Some(false)),
                move |host, _, event, _| {
                    if host.me(event, "gameId") {
                        {
                            let mut state = actor.actor.lock().unwrap();
                            if stage {
                                state.local_stage(id(&event["id"]));
                            } else {
                                state.local_end(id(&event["id"]));
                            }
                        }
                        actor.prune(host);
                    }
                    Ok(None)
                },
            )?;
        }
        let actor = state.clone();
        host.hook_ro_for_job(
            dispatch,
            11,
            "S_CONNECT_SKILL_ARROW",
            options(-15., Some(false), Some(false)),
            move |host, _, event, _| {
                Ok(
                    if actor.actor.lock().unwrap().suppress_arrow(
                        id(&event["skill"]),
                        &Self::view(host, id(&event["skill"]))?,
                    ) {
                        Some(false)
                    } else {
                        None
                    },
                )
            },
        )?;
        let actor = state.clone();
        host.hook_ro_for_job(
            dispatch,
            11,
            "S_CANNOT_START_SKILL",
            options(-15., Some(false), Some(false)),
            move |host, _, event, _| {
                let current = actor
                    .actor
                    .lock()
                    .unwrap()
                    .current
                    .as_ref()
                    .map(|cast| cast.skill);
                let Some(skill) = current else {
                    return Ok(None);
                };
                Ok(
                    if actor
                        .actor
                        .lock()
                        .unwrap()
                        .suppress_failure(id(&event["skill"]), &Self::view(host, skill)?)
                    {
                        Some(false)
                    } else {
                        None
                    },
                )
            },
        )?;
        let actor = state.clone();
        host.hook_cow_for_job(
            dispatch,
            11,
            "C_HIT_USER_PROJECTILE",
            options(-10., Some(false), Some(false)),
            move |host, _, event, _| {
                let skill = actor
                    .actor
                    .lock()
                    .unwrap()
                    .confirmed_start
                    .as_ref()
                    .map(|(skill, _)| *skill);
                let Some(skill) = skill else { return Ok(None) };
                let origin = actor
                    .actor
                    .lock()
                    .unwrap()
                    .projectile_origin(enabled(host, skill)?);
                if let Some(origin) = origin {
                    Arc::make_mut(event)["loc"] = origin;
                    return Ok(Some(true));
                }
                Ok(None)
            },
        )?;
        for name in ["S_SPAWN_PROJECTILE", "S_START_USER_PROJECTILE"] {
            let actor = state.clone();
            host.hook_cow_for_job(
                dispatch,
                11,
                name,
                options(-10., Some(false), Some(false)),
                move |host, _, event, _| {
                    let skill = actor
                        .actor
                        .lock()
                        .unwrap()
                        .confirmed_start
                        .as_ref()
                        .map(|(skill, _)| *skill);
                    let Some(skill) = skill.filter(|skill| skill / 10000 == 22) else {
                        return Ok(None);
                    };
                    if !enabled(host, skill)?
                        || id(&event["skill"]) / 10000 != 22
                        || event.get("gameId").is_some() && !host.me(event, "gameId")
                    {
                        return Ok(None);
                    }
                    let (speed, projectile_speed) = ninja_qa::projectile(
                        id(&event["skill"]),
                        host.kernel.ping.values().0,
                        event.get("speed").map(n),
                        event.get("projectileSpeed").map(n),
                    );
                    let mutable = Arc::make_mut(event);
                    if let Some(speed) = speed {
                        mutable["speed"] = json!(speed);
                    }
                    if let Some(speed) = projectile_speed {
                        mutable["projectileSpeed"] = json!(speed);
                    }
                    Ok(Some(true))
                },
            )?;
        }
        let actor = state.clone();
        host.hook_ro_for_job(
            dispatch,
            11,
            "C_CANCEL_SKILL",
            options(-90., Some(false), Some(false)),
            move |host, _, event, _| {
                actor.actor.lock().unwrap().cancel(id(&event["skill"]));
                actor.prune(host);
                Ok(None)
            },
        )?;
        let actor = state.clone();
        host.hook_ro_for_job(
            dispatch,
            11,
            "S_CREATURE_LIFE",
            options(-90., Some(false), Some(false)),
            move |host, _, event, _| {
                if host.me(event, "gameId") && event["alive"] == false {
                    actor.reset(host, true);
                }
                Ok(None)
            },
        )?;
        let actor = state.clone();
        host.reset_hooks(dispatch, move |host, _| {
            actor.reset(host, true);
            Ok(())
        })?;
        let actor = state.clone();
        let host = host.clone();
        host.runtime.clone().on(
            &host.owner.clone(),
            "prediction.action.reaction",
            false,
            move |_, _, _| {
                actor.reset(&host, false);
                Ok(())
            },
        )?;
        Ok(state)
    }
    fn prune(&self, host: &Host) {
        if self.actor.lock().unwrap().current.is_none() {
            host.cancel(self.timer.lock().unwrap().take());
        }
    }
    pub fn resolve(&self, host: &Host, skill: u32) -> Result<Option<Plan>> {
        if host.kernel.library.job() != 11 {
            return Ok(None);
        }
        if !enabled(host, skill)? {
            return Ok(None);
        }
        if too_early(host, skill) {
            return Ok(None);
        }
        let action = host.kernel.core.action_snap();
        let support = host.evaluate(|evaluate| {
            Ok([
                skill,
                skill - skill % 100 + 30,
                220120,
                220130,
                220150,
                220160,
            ]
            .into_iter()
            .map(|skill| (skill, evaluate.supported(skill)))
            .collect::<std::collections::BTreeMap<_, _>>())
        })?;
        Ok(ninja_qa::resolve(
            &host.kernel.tables,
            true,
            action.in_action,
            action.in_special_action,
            action.last_stage_skill,
            skill,
            host.kernel.effects.has_abnormality(10154482, false),
            |skill| support[&skill],
        ))
    }
    pub fn handles(&self, host: &Host, skill: u32) -> Result<bool> {
        if host.kernel.library.job() != 11
            || !ninja_qa::supported(skill)
            || too_early(host, skill)
        {
            return Ok(false);
        }
        enabled(host, skill)
    }
    pub fn animation_length(
        &self,
        host: &Host,
        skill: u32,
        stage: u32,
        duration: f64,
        speed: f64,
    ) -> Result<f64> {
        if host.kernel.library.job() != 11 {
            return Ok(duration);
        }
        Ok(ninja_qa::animation_length(
            enabled(host, skill)?,
            skill,
            stage,
            duration,
            speed,
        ))
    }
    pub fn prepare(
        &self,
        host: &Host,
        name: &str,
        event: &Value,
        plan: &Plan,
        result: Option<i32>,
    ) -> Result<Option<u64>> {
        if host.kernel.library.job() != 11 {
            return Ok(None);
        }
        let Some(skill) = plan.skill else {
            return Ok(None);
        };
        let key = self.actor.lock().unwrap().prepare(
            name,
            event,
            plan,
            result,
            &Self::view(host, skill)?,
        );
        if key.is_some() {
            host.cancel(self.timer.lock().unwrap().take());
        }
        Ok(key)
    }
    pub fn direct(&self, host: &Host, dispatch: &mut Dispatch, key: Option<u64>) -> Result<bool> {
        let event = key.and_then(|key| self.actor.lock().unwrap().direct(key, host.now()));
        let Some((name, event)) = event else {
            return Ok(false);
        };
        (self.callbacks.send)(host, dispatch, &name, event)?;
        Ok(true)
    }
    pub fn start(self: &Arc<Self>, host: &Host, key: Option<u64>) -> Result<bool> {
        let Some((key, skill)) = key.and_then(|key| {
            self.actor
                .lock()
                .unwrap()
                .current
                .as_ref()
                .filter(|cast| cast.key == key)
                .map(|cast| (key, cast.skill))
        }) else {
            return Ok(false);
        };
        if !self
            .actor
            .lock()
            .unwrap()
            .start(key, &Self::view(host, skill)?)
        {
            return Ok(false);
        }
        self.schedule(host, key, 10)?;
        Ok(true)
    }
    pub fn before_input(&self, host: &Host, event: &Value) -> Result<bool> {
        let current = self
            .actor
            .lock()
            .unwrap()
            .current
            .as_ref()
            .map(|cast| cast.skill);
        let Some(skill) = current else {
            return Ok(false);
        };
        Ok(self.actor.lock().unwrap().before_input(
            id(&event["skill"]),
            crate::settings::truthy(&event["continue"]),
            &Self::view(host, skill)?,
        ))
    }
    fn schedule(self: &Arc<Self>, host: &Host, key: u64, delay: u64) -> Result<()> {
        host.cancel(self.timer.lock().unwrap().take());
        let actor = self.clone();
        let timer = host.timer(delay as f64, move |host, dispatch| {
            actor.timer.lock().unwrap().take();
            let skill = actor
                .actor
                .lock()
                .unwrap()
                .current
                .as_ref()
                .filter(|cast| cast.key == key)
                .map(|cast| cast.skill);
            let Some(skill) = skill else { return Ok(()) };
            let tick = actor.actor.lock().unwrap().tick(&Self::view(host, skill)?);
            match tick {
                Tick::Idle => {}
                Tick::Wait(delay) => actor.schedule(host, key, delay)?,
                Tick::Stop(cast) => (actor.callbacks.stop)(host, dispatch, cast)?,
                Tick::Send {
                    packet,
                    events,
                    delay,
                } => {
                    for event in events {
                        (actor.callbacks.send)(host, dispatch, &packet, event)?;
                    }
                    actor.schedule(host, key, delay)?;
                }
            }
            Ok(())
        })?;
        *self.timer.lock().unwrap() = Some(timer);
        Ok(())
    }
    /// Whether the cast shown as `local` is still being sent again.
    pub fn repeats(&self, local: u32) -> bool {
        self.actor.lock().unwrap().repeats(local)
    }
    pub fn reset(&self, host: &Host, session: bool) {
        host.cancel(self.timer.lock().unwrap().take());
        let mut actor = self.actor.lock().unwrap();
        if session {
            actor.session_reset()
        } else {
            actor.reset()
        }
    }
    pub fn close(&self, host: &Host) {
        host.cancel(self.timer.lock().unwrap().take());
        self.actor.lock().unwrap().close();
    }
}

pub struct Retry {
    actor: Mutex<retry::Actor>,
    timer: Mutex<Option<u64>>,
    generation: AtomicU64,
    closed: AtomicBool,
    send: Arc<dyn Fn(&Host, &mut Dispatch, &str, Value) -> Result<()> + Send + Sync>,
}
impl Retry {
    fn with_view<T>(
        &self,
        host: &Host,
        skill: u32,
        callback: impl FnOnce(&retry::View<'_>) -> Result<T>,
    ) -> Result<T> {
        let action = host.kernel.core.action_snap();
        let (ping, jitter) = host.kernel.ping.values();
        let samples = host.kernel.ping.samples();
        let cooldown = host
            .kernel
            .core
            .cooldown_data(skill / 10000, true)
            .map(|data| {
                let data = data.lock().unwrap();
                (n(&data["time"]), n(&data["cooldown"]))
            });
        let active = retry::enabled(
            skill,
            host.kernel.library.job(),
            host.kernel.library.alive(),
            host.enabled(Some(skill))?,
            self.closed.load(Ordering::Acquire),
        );
        callback(&retry::View {
            now: host.now(),
            active,
            can_cast: host.kernel.can_cast(),
            in_action: action.in_action,
            special: action.in_special_action,
            local_id: action.last_stage_id_opt(),
            local_skill: action.last_stage_skill,
            local_time: action.last_stage_time,
            speed: action.speed_real,
            server_id: action.server_stage_id_opt(),
            server_skill: action.server_stage_skill,
            server_time: action.server_stage_time,
            server_speed: action.server_stage_speed,
            ping,
            jitter,
            samples: Some(&samples),
            cooldown,
        })
    }
    pub fn install(
        host: &Host,
        dispatch: &mut Dispatch,
        send: Arc<dyn Fn(&Host, &mut Dispatch, &str, Value) -> Result<()> + Send + Sync>,
    ) -> Result<Arc<Self>> {
        let state = Arc::new(Self {
            actor: Mutex::new(retry::Actor::default()),
            timer: Mutex::new(None),
            generation: AtomicU64::new(0),
            closed: AtomicBool::new(false),
            send,
        });
        let actor = state.clone();
        host.hook_ro_for_job(
            dispatch,
            11,
            "C_START_SKILL",
            options(1000000., None, Some(false)),
            move |host, _, _, _| {
                actor.actor.lock().unwrap().observe_send(host.now());
                Ok(None)
            },
        )?;
        let actor = state.clone();
        host.hook_ro_for_job(
            dispatch,
            11,
            "S_ACTION_STAGE",
            options(-90., Some(false), None),
            move |host, _, event, _| {
                if host.me(event, "gameId") {
                    actor.actor.lock().unwrap().server_stage(
                        host.now(),
                        id(&event["skill"]),
                        id(&event["id"]),
                        id(&event["stage"]),
                        n(&event["speed"]),
                    );
                    actor.prune(host);
                }
                Ok(None)
            },
        )?;
        for (name, stage) in [("S_ACTION_STAGE", true), ("S_ACTION_END", false)] {
            let actor = state.clone();
            host.hook_ro_for_job(
                dispatch,
                11,
                name,
                options(110., Some(true), Some(false)),
                move |host, _, event, _| {
                    if host.me(event, "gameId") {
                        {
                            let mut state = actor.actor.lock().unwrap();
                            if stage {
                                state.local_stage(id(&event["id"]));
                            } else {
                                state.local_end(id(&event["id"]));
                            }
                        }
                        actor.prune(host);
                    }
                    Ok(None)
                },
            )?;
        }
        let actor = state.clone();
        host.hook_ro_for_job(
            dispatch,
            11,
            "S_CANNOT_START_SKILL",
            options(-15., Some(false), Some(false)),
            move |host, _, event, _| {
                let skill = actor
                    .actor
                    .lock()
                    .unwrap()
                    .current
                    .as_ref()
                    .map(|cast| cast.skill);
                let Some(skill) = skill else { return Ok(None) };
                actor.with_view(host, skill, |view| {
                    Ok(
                        if actor
                            .actor
                            .lock()
                            .unwrap()
                            .suppress_failure(id(&event["skill"]), view)
                        {
                            Some(false)
                        } else {
                            None
                        },
                    )
                })
            },
        )?;
        let actor = state.clone();
        host.hook_ro_for_job(
            dispatch,
            11,
            "C_START_SKILL",
            options(-90., Some(false), Some(false)),
            move |host, _, event, _| {
                actor.actor.lock().unwrap().real_input(id(&event["skill"]));
                actor.prune(host);
                Ok(None)
            },
        )?;
        let actor = state.clone();
        host.hook_ro_for_job(
            dispatch,
            11,
            "C_CANCEL_SKILL",
            options(-90., Some(false), Some(false)),
            move |host, _, _, _| {
                actor.reset(host, false);
                Ok(None)
            },
        )?;
        let actor = state.clone();
        host.hook_ro_for_job(
            dispatch,
            11,
            "S_CREATURE_LIFE",
            options(-90., Some(false), Some(false)),
            move |host, _, event, _| {
                if host.me(event, "gameId") && event["alive"] == false {
                    actor.reset(host, false);
                }
                Ok(None)
            },
        )?;
        let actor = state.clone();
        host.reset_hooks(dispatch, move |host, _| {
            actor.reset(host, true);
            Ok(())
        })?;
        let actor = state.clone();
        let host = host.clone();
        host.runtime.clone().on(
            &host.owner.clone(),
            "prediction.action.reaction",
            false,
            move |_, _, _| {
                actor.reset(&host, false);
                Ok(())
            },
        )?;
        Ok(state)
    }
    pub fn capture(
        &self,
        host: &Host,
        name: &str,
        event: &Value,
        plan: &Plan,
        result: Option<i32>,
    ) -> Result<Option<retry::Cast>> {
        if host.kernel.library.job() != 11 {
            return Ok(None);
        }
        let Some(skill) = plan.skill else {
            return Ok(None);
        };
        let Some(info) = host.kernel.tables.info(skill) else {
            return Ok(None);
        };
        let length = host.evaluate(|evaluate| evaluate.animation_length(skill, 0, 1.))?;
        self.with_view(host, skill, |view| {
            Ok(retry::Actor::capture(
                name,
                event,
                skill,
                retry::policy(
                    skill,
                    view.active,
                    info["type"].as_str().unwrap_or(""),
                    length,
                ),
                result,
                plan.has("cancel"),
                plan.has("charge"),
                view,
            ))
        })
    }
    pub fn start(self: &Arc<Self>, host: &Host, cast: Option<retry::Cast>) -> Result<bool> {
        let Some(cast) = cast else { return Ok(false) };
        let skill = cast.skill;
        if !self.with_view(host, skill, |view| Ok(view.active))? {
            return Ok(false);
        }
        host.cancel(self.timer.lock().unwrap().take());
        self.generation.fetch_add(1, Ordering::AcqRel);
        let started = self.with_view(host, skill, |view| {
            Ok(self.actor.lock().unwrap().start(Some(cast), view))
        })?;
        if self.actor.lock().unwrap().current.is_some() {
            self.schedule(host)?;
        }
        Ok(started)
    }
    fn schedule(self: &Arc<Self>, host: &Host) -> Result<()> {
        let actor = self.clone();
        let generation = self.generation.load(Ordering::Acquire);
        let timer = host.timer(10., move |host, dispatch| {
            actor.timer.lock().unwrap().take();
            if actor.generation.load(Ordering::Acquire) != generation {
                return Ok(());
            }
            let cast = actor.actor.lock().unwrap().current.clone();
            let Some(cast) = cast else { return Ok(()) };
            let result = host.evaluate(|evaluate| {
                evaluate.can_cast(
                    &Plan::new(cast.skill).flag("noAction", true).value(),
                    Request {
                        by_grant: cast.event["continue"] == true,
                        press: cast.event["press"].as_bool(),
                        original: Some(id(&cast.event["skill"])),
                    },
                )
            })?;
            let tick = actor.with_view(host, cast.skill, |view| {
                Ok(actor.actor.lock().unwrap().tick(view, result))
            })?;
            if let retry::Tick::Send { packet, events } = tick {
                for event in events {
                    (actor.send)(host, dispatch, &packet, event)?;
                }
            }
            if actor.generation.load(Ordering::Acquire) == generation
                && actor.actor.lock().unwrap().current.is_some()
            {
                actor.schedule(host)?;
            }
            Ok(())
        })?;
        *self.timer.lock().unwrap() = Some(timer);
        Ok(())
    }
    fn prune(&self, host: &Host) {
        if self.actor.lock().unwrap().current.is_none() {
            host.cancel(self.timer.lock().unwrap().take());
            self.generation.fetch_add(1, Ordering::AcqRel);
        }
    }
    /// Whether the cast shown as `local` is still being sent again.
    pub fn repeats(&self, local: u32) -> bool {
        self.actor.lock().unwrap().repeats(local)
    }
    pub fn reset(&self, host: &Host, session: bool) {
        self.generation.fetch_add(1, Ordering::AcqRel);
        host.cancel(self.timer.lock().unwrap().take());
        let mut state = self.actor.lock().unwrap();
        if session {
            state.session_reset();
        } else {
            state.reset();
        }
    }
    pub fn stats(&self) -> Value {
        self.actor.lock().unwrap().stats.value()
    }
    pub fn close(&self, host: &Host) {
        self.closed.store(true, Ordering::Release);
        self.reset(host, true);
        self.actor.lock().unwrap().close();
    }
}
