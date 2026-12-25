//! Ninja's short transition buffer and redundant end-packet suppression.
use super::{
    host::{distance, id, number as n, options, Host},
    skills::resolve::Plan,
};
use anyhow::{Context, Result};
use serde_json::{json, Value};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc, Mutex,
};
use toolbox_plugin::Dispatch;
pub struct Decision {
    pub plan: Plan,
    pub result: Option<i32>,
    pub delay: f64,
}
pub struct Callbacks {
    pub evaluate: Arc<dyn Fn(&Host, &Value) -> Result<Decision> + Send + Sync>,
    pub release: Arc<
        dyn Fn(&Host, &mut Dispatch, &str, Value, Plan, Option<i32>, Option<Value>) -> Result<()>
            + Send
            + Sync,
    >,
}
#[derive(Clone)]
struct Pending {
    key: u64,
    name: String,
    event: Value,
    signature: Value,
    owner: Option<u32>,
    from: u32,
    source_time: f64,
    early: bool,
    deadline: f64,
    // Set only for the first Harmony Shuriken pressed during Heart: the
    // projected local end of Heart. That press waits for Heart's own natural
    // end and may carry a subsequent physical Leaves input. Other
    // transitions retain their latest-input policy.
    opening_at: Option<f64>,
    leaves: Option<Value>,
}
#[derive(Default)]
pub struct Stats {
    pub buffered: u64,
    pub released: u64,
    pub discarded: u64,
    pub reduced: u64,
}
#[derive(Default)]
struct State {
    next: u64,
    pending: Option<Pending>,
    timer: Option<u64>,
    hidden: Option<Value>,
    closed: bool,
    stats: Stats,
}
pub struct Transitions {
    state: Mutex<State>,
    has_pending: AtomicBool,
    callbacks: Callbacks,
}
fn signature(name: &str, event: &Value) -> Value {
    let mut signature = json!({"name":name});
    for key in ["skill", "continue", "press", "target", "targets"] {
        if let Some(value) = event.get(key) {
            signature[key] = value.clone();
        }
    }
    signature
}
fn excluded(skill: u32) -> bool {
    [2, 7, 10].contains(&(skill / 10000))
}
fn near(left: &Value, right: &Value) -> bool {
    [
        n(&left["x"]),
        n(&left["y"]),
        n(&left["z"]),
        n(&right["x"]),
        n(&right["y"]),
        n(&right["z"]),
    ]
    .into_iter()
    .all(f64::is_finite)
        && distance(left, right) < 17.5
        && (n(&left["z"]) - n(&right["z"])).abs() < 17.5
}
fn near_vec3(left: toolbox_core::Vec3, right: &Value) -> bool {
    let rx = n(&right["x"]);
    let ry = n(&right["y"]);
    let rz = n(&right["z"]);
    [left.x, left.y, left.z, rx, ry, rz]
        .into_iter()
        .all(f64::is_finite)
        && (left.x - rx).hypot(left.y - ry) < 17.5
        && (left.z - rz).abs() < 17.5
}
fn active(host: &Host, skill: u32) -> Result<bool> {
    if host.kernel.library.job() != 11 || !host.kernel.library.alive() {
        return Ok(false);
    }
    Ok(host.enabled(Some(skill))? && !host.kernel.core.action_snap().in_special_action)
}
fn confirmed(action: &super::state::ActionState, from: u32, time: f64) -> bool {
    action.server_stage_skill / 10000 == from / 10000 && action.server_stage_time >= time
}
/// When the current local stage finishes by itself, measured exactly as the
/// emulator measures it when it schedules that stage's end.
fn local_end(host: &Host, action: &super::state::ActionState) -> Result<Option<f64>> {
    let speed = action.speed_real;
    if !action.in_action || !(speed > 0.) || !action.last_stage_stage_time.is_finite() {
        return Ok(None);
    }
    let length = host.animation_length(
        action.last_stage_skill,
        action.last_stage_stage as usize,
        speed,
    )?;
    Ok((length.is_finite() && length > 0.).then(|| action.last_stage_stage_time + length))
}
const DEFAULT_MAX_WAIT_MS: f64 = 250.;
// Once Heart has passed its projected end without ending, look again at
// this interval. The natural end itself wakes the hold immediately.
const OPENING_RECHECK_MS: f64 = 5.;
// A Heart still running this long after its projected end is no longer
// the animation the press was held for. Drop the press instead.
const OPENING_GRACE_MS: f64 = 250.;
impl Transitions {
    pub fn install(
        host: &Host,
        dispatch: &mut Dispatch,
        callbacks: Callbacks,
    ) -> Result<Arc<Self>> {
        let actor = Arc::new(Self {
            state: Mutex::new(State::default()),
            has_pending: AtomicBool::new(false),
            callbacks,
        });
        let state = actor.clone();
        host.hook_ro_for_job(
            dispatch,
            11,
            "S_ACTION_END",
            options(1000000., Some(true), Some(false)),
            move |host, _, event, _| {
                let mut state = state.state.lock().unwrap();
                let Some(hidden) = &state.hidden else {
                    return Ok(None);
                };
                let difference = n(&event["w"]) - n(&hidden["w"]);
                if host.me(event, "gameId")
                    && event["id"] == hidden["id"]
                    && id(&event["skill"]) == id(&hidden["skill"])
                    && event["type"] == hidden["type"]
                    && near(&event["loc"], &hidden["loc"])
                    && n(&event["w"]).is_finite()
                    && n(&hidden["w"]).is_finite()
                    && difference.sin().atan2(difference.cos()).abs() < 0.01
                {
                    state.stats.reduced += 1;
                    return Ok(Some(false));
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
            11,
            "C_CANCEL_SKILL",
            options(-90., Some(false), Some(false)),
            move |host, _, _, _| {
                state.reset(host);
                Ok(None)
            },
        )?;
        let state = actor.clone();
        host.hook_ro_for_job(
            dispatch,
            11,
            "S_CREATURE_LIFE",
            options(-90., Some(false), Some(false)),
            move |host, _, event, _| {
                if host.me(event, "gameId") && event["alive"] == false {
                    state.reset(host);
                }
                Ok(None)
            },
        )?;
        for (name, stage) in [("S_ACTION_STAGE", true), ("S_ACTION_END", false)] {
            let state = actor.clone();
            host.hook_ro_for_job(
                dispatch,
                11,
                name,
                options(110., Some(true), Some(false)),
                move |host, _, event, _| {
                    if !host.me(event, "gameId") {
                        return Ok(None);
                    }
                    let (discard, wake) = {
                        let guard = state.state.lock().unwrap();
                        let Some(pending) = guard.pending.as_ref() else {
                            return Ok(None);
                        };
                        let own = Some(id(&event["id"])) == pending.owner;
                        if stage {
                            (!own, None)
                        } else if own && event["type"] != 0 {
                            (true, None)
                        } else {
                            // Heart's own natural end is the moment a held
                            // first Shuriken becomes castable on the client.
                            (false, (own && pending.opening_at.is_some()).then_some(pending.key))
                        }
                    };
                    if discard {
                        state.reset(host);
                    } else if let Some(key) = wake {
                        state.wake(host, key)?;
                    }
                    Ok(None)
                },
            )?;
        }
        let state = actor.clone();
        host.hook_ro_for_job(
            dispatch,
            11,
            "S_CANNOT_START_SKILL",
            options(-90., Some(false), Some(false)),
            move |host, _, event, _| {
                if state
                    .state
                    .lock()
                    .unwrap()
                    .pending
                    .as_ref()
                    .is_some_and(|pending| {
                        id(&event["skill"]) / 10000 == pending.from / 10000
                            && !(pending.opening_at.is_some()
                                && confirmed(
                                    &host.kernel.core.action_snap(),
                                    pending.from,
                                    pending.source_time,
                                ))
                    })
                {
                    state.reset(host);
                }
                Ok(None)
            },
        )?;
        let state = actor.clone();
        let host = host.clone();
        host.runtime.clone().on(
            &host.owner.clone(),
            "prediction.action.reaction",
            false,
            move |_, _, _| {
                state.reset(&host);
                Ok(())
            },
        )?;
        Ok(actor)
    }
    pub fn reset(&self, host: &Host) {
        let timer = {
            let mut state = self.state.lock().unwrap();
            if state.pending.take().is_some() {
                state.stats.discarded += 1;
            }
            self.has_pending.store(false, Ordering::Release);
            state.timer.take()
        };
        host.cancel(timer);
    }
    pub fn observe(&self, host: &Host, name: &str, event: &Value, fake: bool) -> Result<bool> {
        if !self.has_pending.load(Ordering::Acquire) {
            return Ok(false);
        }
        let skill = id(&event["skill"]);
        let keep = !fake
            && name == "C_START_SKILL"
            && event["continue"] != true
            && matches!(skill, 210100 | 30800)
            && active(host, skill)?
            && host.kernel.can_cast();
        let owner = host.kernel.core.action_snap().last_stage_id_opt();
        let different = {
            let mut state = self.state.lock().unwrap();
            let Some(pending) = state.pending.as_mut() else {
                return Ok(false);
            };
            if keep
                && pending.opening_at.is_some()
                && host.now() as f64 <= pending.deadline
                && owner == pending.owner
            {
                if skill == 30800 {
                    pending.leaves = Some(event.clone());
                } else {
                    pending.event = event.clone();
                }
                return Ok(true);
            }
            pending.signature != signature(name, event)
        };
        if different {
            self.reset(host);
        }
        Ok(false)
    }
    pub fn has_pending(&self) -> bool {
        self.has_pending.load(Ordering::Acquire)
    }
    pub fn stats(&self) -> Value {
        let state = self.state.lock().unwrap();
        json!({"buffered":state.stats.buffered,"released":state.stats.released,"discarded":state.stats.discarded,"reduced":state.stats.reduced})
    }
    pub fn buffered(&self) -> u64 {
        self.state.lock().unwrap().stats.buffered
    }
    /// Projected local end of Heart while a first Shuriken waits for it.
    pub fn holding_opening(&self) -> Option<f64> {
        if !self.has_pending() {
            return None;
        }
        self.state
            .lock()
            .unwrap()
            .pending
            .as_ref()
            .and_then(|pending| pending.opening_at)
    }
    pub fn capture(
        self: &Arc<Self>,
        host: &Host,
        name: &str,
        event: &Value,
        decision: &Decision,
    ) -> Result<bool> {
        if host.kernel.library.job() != 11 {
            return Ok(false);
        }
        let action = host.kernel.core.action_snap();
        let from = action.last_stage_skill;
        let requested = id(&event["skill"]);
        let plan = &decision.plan;
        let result = decision.result.unwrap_or(0);
        let resolved = plan.skill.unwrap_or(0);
        let opening = matches!(from, 150731 | 150732) && requested == 210100 && resolved == 210112;
        if self.state.lock().unwrap().closed
            || !active(host, requested)?
            || !action.in_action
            || from == 0
            || excluded(from)
            || excluded(requested)
            || requested / 10000 == 21 && !opening
            || plan.has("ninjaQA")
            || from / 10000 == requested / 10000
            || name != "C_START_SKILL"
            || crate::settings::truthy(&event["continue"])
            || plan.has("cancel")
            || plan.has("charge")
            || result < -2 && result != -5
        {
            return Ok(false);
        }
        let signature = signature(name, event);
        {
            let mut state = self.state.lock().unwrap();
            if let Some(pending) = state
                .pending
                .as_mut()
                .filter(|pending| pending.signature == signature)
            {
                pending.event = event.clone();
                return Ok(true);
            }
        }
        if opening {
            return self.hold_opening(host, name, event, decision, &action, signature);
        }
        let limit = DEFAULT_MAX_WAIT_MS;
        let source = host
            .kernel
            .tables
            .typed(from)
            .context("Missing transition source metadata")?;
        let pending = source.cancels.pending_start;
        let speed = action.speed_real;
        let until = if pending >= 0. && speed > 0. {
            pending / speed - (host.now() as f64 - action.last_stage_time)
        } else {
            f64::INFINITY
        };
        let early = result == -5
            && plan.has("failed")
            && source.chain(requested / 10000).is_some()
            && until > 0.
            && until <= limit;
        if plan.has("failed") && !early {
            return Ok(false);
        }
        if !(early || decision.delay > 0. && plan.time.is_some_and(|time| time < 0.))
            || decision.delay > limit
        {
            return Ok(false);
        }
        self.reset(host);
        let key = {
            let mut state = self.state.lock().unwrap();
            state.next = state
                .next
                .checked_add(1)
                .context("Transition owner exhausted")?;
            let key = state.next;
            state.pending = Some(Pending {
                key,
                name: name.into(),
                event: event.clone(),
                signature,
                owner: action.last_stage_id_opt(),
                from,
                source_time: action.last_stage_time,
                early,
                deadline: host.now() as f64 + limit,
                opening_at: None,
                leaves: None,
            });
            self.has_pending.store(true, Ordering::Release);
            state.stats.buffered += 1;
            key
        };
        self.schedule(
            host,
            key,
            if decision.delay > 0. {
                decision.delay.min(10.)
            } else {
                10.
            },
        )?;
        Ok(true)
    }
    /// Heart -> first Harmony Shuriken is never a server chain, and the
    /// server silently drops a Shuriken request that reaches it during
    /// Heart. Hold the physical press, however early, for the rest of
    /// Heart and release it on Heart's natural local end. From there the
    /// first-throw alignment starts the visual at once and lines the
    /// request up with the server's own Heart end.
    fn hold_opening(
        self: &Arc<Self>,
        host: &Host,
        name: &str,
        event: &Value,
        decision: &Decision,
        action: &super::state::ActionState,
        signature: Value,
    ) -> Result<bool> {
        let plan = &decision.plan;
        // -5 while Heart runs, or a "future" cast in Heart's last frames.
        let waiting = match decision.result {
            Some(-5) => plan.has("failed"),
            Some(-1) => plan.has("noAction"),
            _ => false,
        };
        if !waiting {
            return Ok(false);
        }
        let Some(end) = local_end(host, action)? else {
            return Ok(false);
        };
        self.reset(host);
        let key = {
            let mut state = self.state.lock().unwrap();
            state.next = state
                .next
                .checked_add(1)
                .context("Transition owner exhausted")?;
            let key = state.next;
            state.pending = Some(Pending {
                key,
                name: name.into(),
                event: event.clone(),
                signature,
                owner: action.last_stage_id_opt(),
                from: action.last_stage_skill,
                source_time: action.last_stage_time,
                // Keep holding while the plan is still -5 inside Heart.
                early: true,
                // The hold ends with Heart, not after a fixed input window.
                deadline: end + OPENING_GRACE_MS,
                opening_at: Some(end),
                leaves: None,
            });
            self.has_pending.store(true, Ordering::Release);
            state.stats.buffered += 1;
            key
        };
        self.schedule(host, key, end - host.now() as f64)?;
        Ok(true)
    }
    /// Re-check a held first Shuriken on this very tick.
    fn wake(self: &Arc<Self>, host: &Host, key: u64) -> Result<()> {
        let timer = self.state.lock().unwrap().timer.take();
        host.cancel(timer);
        let state = self.clone();
        let timer = host.timer(0., move |host, dispatch| state.poll(host, dispatch, key))?;
        self.state.lock().unwrap().timer = Some(timer);
        Ok(())
    }
    fn schedule(self: &Arc<Self>, host: &Host, key: u64, delay: f64) -> Result<()> {
        let state = self.clone();
        let timer = host.timer(delay.max(1.), move |host, dispatch| {
            state.poll(host, dispatch, key)
        })?;
        self.state.lock().unwrap().timer = Some(timer);
        Ok(())
    }
    fn poll(self: &Arc<Self>, host: &Host, dispatch: &mut Dispatch, key: u64) -> Result<()> {
        let pending = {
            let mut state = self.state.lock().unwrap();
            let Some(pending) = state
                .pending
                .as_ref()
                .filter(|pending| pending.key == key)
                .cloned()
            else {
                return Ok(());
            };
            state.timer = None;
            pending
        };
        let action = host.kernel.core.action_snap();
        let owner = action.last_stage_id_opt();
        let owns = owner == pending.owner
            && (action.in_action
                || action.last_end_id_opt() == pending.owner && action.last_end_type == 0);
        if self.state.lock().unwrap().closed
            || !active(host, id(&pending.event["skill"]))?
            || !host.kernel.can_cast()
            || !owns
        {
            self.reset(host);
            return Ok(());
        }
        let decision = (self.callbacks.evaluate)(host, &pending.event)?;
        let result = decision.result.unwrap_or(0);
        if result < -2 && !(pending.early && result == -5)
            || decision.plan.has("cancel")
            || decision.plan.has("charge")
        {
            self.reset(host);
            return Ok(());
        }
        if pending.opening_at.is_some() && decision.plan.skill != Some(210112) {
            self.reset(host);
            return Ok(());
        }
        let ready = if let Some(end) = pending.opening_at {
            if action.in_action {
                // Heart is still running on the client: no chain, keep waiting.
                let now = host.now() as f64;
                if now >= pending.deadline {
                    self.reset(host);
                    return Ok(());
                }
                return self.schedule(
                    host,
                    key,
                    if end > now {
                        end - now
                    } else {
                        OPENING_RECHECK_MS
                    },
                );
            }
            // `owns` has already seen Heart end naturally. Release now or never.
            if decision.plan.has("failed") || result < -2 {
                self.reset(host);
                return Ok(());
            }
            true
        } else {
            !decision.plan.has("failed")
                && decision.result.is_some_and(|result| result >= -2)
                && decision.delay <= 0.
        };
        if ready {
            {
                let mut state = self.state.lock().unwrap();
                state.pending = None;
                self.has_pending.store(false, Ordering::Release);
                state.stats.released += 1;
            }
            return (self.callbacks.release)(
                host,
                dispatch,
                &pending.name,
                pending.event,
                decision.plan,
                decision.result,
                pending.leaves,
            );
        }
        if host.now() as f64 >= pending.deadline {
            self.reset(host);
            return Ok(());
        }
        self.schedule(
            host,
            key,
            10f64
                .min(pending.deadline - host.now() as f64)
                .min(if decision.delay > 0. {
                    decision.delay
                } else {
                    10.
                })
                .max(1.),
        )
    }
    pub fn handoff(
        &self,
        host: &Host,
        dispatch: &mut Dispatch,
        event: &Value,
        plan: &Plan,
        delay: u64,
        end: impl FnOnce(&mut Dispatch) -> Result<()>,
        start: impl FnOnce(&mut Dispatch) -> Result<()>,
    ) -> Result<()> {
        if host.kernel.library.job() != 11 {
            end(dispatch)?;
            return start(dispatch);
        }
        let action = host.kernel.core.action_snap();
        let prev_skill = action.last_stage_skill;
        let skill = plan.skill.unwrap_or(0);
        let info = host.kernel.tables.typed(skill);
        let source = host.kernel.tables.typed(prev_skill);
        let eligible = !self.state.lock().unwrap().closed
            && active(host, skill)?
            && action.in_action
            && action.has_last_stage
            && !excluded(prev_skill)
            && !excluded(skill)
            && !plan.has("charge")
            && !plan.has("cancel")
            && delay == 0
            && plan.kind.is_some_and(|kind| [4, 6].contains(&kind))
            && source
                .as_ref()
                .is_some_and(|t| t.is_normal || t.is_connect)
            && info.as_ref().is_some_and(|t| {
                (t.is_normal || t.is_connect)
                    && (t.scalar_anim_length.is_some() || t.stage_count == 1)
            })
            && prev_skill / 10000 != skill / 10000
            && near_vec3(host.kernel.core.position_loc_w().0, &event["loc"]);
        if !eligible {
            end(dispatch)?;
            return start(dispatch);
        }
        self.state.lock().unwrap().hidden = Some(
            json!({"id":action.last_stage_id,"skill":prev_skill,"type":plan.kind,"loc":event["loc"],"w":event["w"]}),
        );
        let result = end(dispatch);
        self.state.lock().unwrap().hidden = None;
        result?;
        start(dispatch)
    }
    pub fn close(&self, host: &Host) {
        self.state.lock().unwrap().closed = true;
        self.reset(host);
        self.state.lock().unwrap().hidden = None;
    }
}
