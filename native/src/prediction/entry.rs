//! Berserker entry sequences. Natural chains are
//! evaluated first; generated requests retain their own cancellable ticket.
use super::{
    host::{id, number as n, options, Host},
    skills::{evaluate::Request, resolve::Plan},
};
use anyhow::{Context, Result};
use serde_json::{json, Value};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc, Mutex,
};
use toolbox_core::{Dispatch, FieldValue};
#[derive(Clone, Copy, PartialEq)]
pub enum Kind {
    Berserker,
}
#[derive(Clone, Copy, PartialEq)]
enum Phase {
    Entry,
    Main,
}
#[derive(Clone)]
struct Cast {
    key: u64,
    main: u32,
    event: Value,
    phase: Phase,
    deadline: f64,
    previous_server: Option<u32>,
    local: Option<u32>,
    server: Option<u32>,
    main_action: Option<u32>,
    confirmed: bool,
    server_speed: f64,
}
#[derive(Clone)]
pub struct Ticket {
    key: u64,
    main: u32,
}
#[derive(Default)]
struct State {
    next: u64,
    pending: Option<Cast>,
    timer: Option<u64>,
    emitting: Option<(Ticket, u32)>,
    closed: bool,
}
pub struct Entry {
    auto_block: Option<Arc<super::auto_block::AutoBlock>>,
    state: Mutex<State>,
    has_pending: AtomicBool,
    has_emitting: AtomicBool,
}
fn request(original: u32) -> Request {
    Request {
        by_grant: false,
        press: None,
        original: Some(original),
    }
}
fn budget(host: &Host) -> f64 {
    let (ping, jitter) = host.kernel.ping.values();
    (4. * (if ping.is_nan() { 0. } else { ping } + if jitter.is_nan() { 0. } else { jitter })
        + 500.)
        .clamp(1000., 3000.)
}
impl Entry {
    fn base(&self) -> u32 {
        25
    }
    fn job(&self) -> u32 {
        3
    }
    fn enabled(&self, host: &Host, skill: u32) -> Result<bool> {
        if self.state.lock().unwrap().closed
            || host.kernel.library.job() != self.job()
            || !host.kernel.library.alive()
        {
            return Ok(false);
        }
        Ok(host.enabled(Some(skill))?
            && host.kernel.can_cast()
            && !host.kernel.core.action_snap().in_special_action)
    }
    fn resolve(&self, host: &Host, skill: u32) -> Result<Plan> {
        host.evaluate(|evaluate| evaluate.new_skill(skill, request(skill)))
    }
    fn castable(&self, host: &Host, skill: u32, plan: Option<&Plan>) -> Result<bool> {
        if host.kernel.core.is_on_cooldown(skill, Some(skill))?
            || host.kernel.core.is_on_cooldown_base(skill / 10000)
        {
            return Ok(false);
        }
        let computed;
        let plan = if let Some(plan) = plan {
            plan
        } else {
            computed = self.resolve(host, skill)?;
            &computed
        };
        Ok(!plan.has("failed")
            && host
                .evaluate(|evaluate| evaluate.can_cast_plan(plan, request(skill)))?
                .is_some_and(|code| code >= -2))
    }
    fn owns(&self, host: &Host, cast: &Cast) -> bool {
        let action = host.kernel.core.action_snap();
        action.in_action
            && action.last_stage_id_opt() == cast.local
            && action.last_stage_skill / 10000 == self.base()
    }
    fn learned(&self, host: &Host) -> u32 {
        let learned = host.kernel.core.skill_list_shared();
        let base = self.base();
        let check = |skill: u32| -> Option<u32> {
            if skill / 10000 != base || skill % 100 != 0 || !host.kernel.tables.contains(skill) {
                return None;
            }
            Some(skill)
        };
        if let Some(skills) = learned["skills"].as_object() {
            skills
                .keys()
                .filter_map(|key| key.parse::<u32>().ok())
                .filter_map(check)
                .max()
                .unwrap_or(0)
        } else {
            host.kernel
                .tables
                .ids()
                .into_iter()
                .filter_map(check)
                .max()
                .unwrap_or(0)
        }
    }
    fn native_chain(&self, host: &Host, target: u32) -> Result<bool> {
        let action = host.kernel.core.action_snap();
        let from = action.last_stage_skill;
        if !(action.in_action && from / 10000 == 25) {
            return Ok(false);
        }
        let speed = action.speed_real;
        let data = host.kernel.tables.info(from);
        let end = data
            .as_ref()
            .map(|data| n(&data["cancels"]["pendingEndTime"]))
            .unwrap_or(f64::NAN);
        let length = host.evaluate(|e| e.animation_all(from, speed, None))?;
        let limit = if end >= 0. && speed > 0. {
            length.min(end / speed)
        } else {
            length
        };
        let elapsed = host.now() as f64 - action.last_stage_time;
        let valid = action.in_action
            && limit.is_finite()
            && limit > 0.
            && elapsed.is_finite()
            && elapsed >= 0.
            && elapsed < limit;
        Ok(valid && {
            let next = self.resolve(host, target)?;
            next.has("chain")
                && next
                    .skill
                    .is_some_and(|skill| skill / 10000 == 4 && [30, 31].contains(&(skill % 100)))
        })
    }
    pub fn install(
        host: &Host,
        dispatch: &mut Dispatch,
        _kind: Kind,
        auto_block: Option<Arc<super::auto_block::AutoBlock>>,
    ) -> Result<Arc<Self>> {
        let actor = Arc::new(Self {
            auto_block,
            state: Mutex::new(State::default()),
            has_pending: AtomicBool::new(false),
            has_emitting: AtomicBool::new(false),
        });
        let job = actor.job();
        let state = actor.clone();
        let cs_layout = host.flat_layout(dispatch, "C_START_SKILL")?;
        let f_cs_skill = cs_layout.as_deref().and_then(|l| l.field("skill"));
        let f_cs_cont = cs_layout.as_deref().and_then(|l| l.field("continue"));
        let f_cs_w = cs_layout.as_deref().and_then(|l| l.field("w"));
        host.hook_lazy_ro(
            dispatch,
            "C_START_SKILL",
            options(-15., Some(false), Some(false)),
            move |host, dispatch, view, _| {
                if host.kernel.library.job() != job {
                    return Ok(None);
                }
                if let Some(r) = view.flat() {
                    let requested = f_cs_skill
                        .and_then(|f| r.read_skill(f).map(|s| s.id).or_else(|| r.read_u32(f)))
                        .unwrap_or(0);
                    let matches = requested / 10000 == 4 && requested % 100 == 0;
                    let cont = f_cs_cont.and_then(|f| r.read_bool(f)).unwrap_or(false);
                    let w_finite = f_cs_w
                        .and_then(|f| r.read_f64(f))
                        .is_some_and(f64::is_finite);
                    if !matches || cont || !w_finite {
                        if state.has_pending.load(Ordering::Acquire) {
                            state.cancel(host, dispatch)?;
                        }
                        return Ok(None);
                    }
                }
                let ver = view.version();
                let fields = view.parsed(dispatch)?;
                let event = crate::game_model::shared_packet(dispatch, ver, fields);
                state.input(host, dispatch, &event)
            },
        )?;
        for name in [
            "C_PRESS_SKILL",
            "C_CANCEL_SKILL",
            "C_START_TARGETED_SKILL",
            "C_START_COMBO_INSTANT_SKILL",
            "C_START_INSTANCE_SKILL",
            "C_START_INSTANCE_SKILL_EX",
        ] {
            let state = actor.clone();
            host.hook_lazy_ro(
                dispatch,
                name,
                options(-15., Some(false), Some(false)),
                move |host, dispatch, view, _| {
                    if host.kernel.library.job() != job
                        || !state.has_pending.load(Ordering::Acquire)
                    {
                        return Ok(None);
                    }
                    if name == "C_CANCEL_SKILL" {
                        let ver = view.version();
                        let fields = view.parsed(dispatch)?;
                        let event = crate::game_model::shared_packet(dispatch, ver, fields);
                        if !super::lancer_entry::valid_cancel(host, &event)? {
                            return Ok(None);
                        }
                    }
                    state.cancel(host, dispatch)?;
                    Ok(None)
                },
            )?;
        }
        let state = actor.clone();
        host.hook_lazy_ro(
            dispatch,
            "S_ACTION_STAGE",
            options(110., Some(true), Some(false)),
            move |host, dispatch, view, _| {
                if host.kernel.library.job() != job || !state.has_pending.load(Ordering::Acquire) {
                    return Ok(None);
                }
                let ver = view.version();
                let fields = view.parsed(dispatch)?;
                let event = crate::game_model::shared_packet(dispatch, ver, fields);
                state.local_stage(host, dispatch, &event)?;
                Ok(None)
            },
        )?;
        let state = actor.clone();
        host.hook_lazy_ro(
            dispatch,
            "S_ACTION_STAGE",
            options(-90., Some(false), None),
            move |host, dispatch, view, _| {
                if host.kernel.library.job() != job || !state.has_pending.load(Ordering::Acquire) {
                    return Ok(None);
                }
                let ver = view.version();
                let fields = view.parsed(dispatch)?;
                let event = crate::game_model::shared_packet(dispatch, ver, fields);
                state.server_stage(host, dispatch, &event)?;
                Ok(None)
            },
        )?;
        let state = actor.clone();
        let ae_layout = host.flat_layout(dispatch, "S_ACTION_END")?;
        let f_ae_gid = ae_layout.as_deref().and_then(|l| l.field("gameId"));
        let f_ae_id = ae_layout.as_deref().and_then(|l| l.field("id"));
        host.hook_lazy_ro(
            dispatch,
            "S_ACTION_END",
            options(110., None, None),
            move |host, dispatch, view, fake| {
                if host.kernel.library.job() != job || !state.has_pending.load(Ordering::Acquire) {
                    return Ok(None);
                }
                let end_id = if let Some(r) = view.flat() {
                    if !f_ae_gid
                        .and_then(|f| r.read_u64(f))
                        .is_some_and(|g| host.kernel.library.is_me(g))
                    {
                        return Ok(None);
                    }
                    f_ae_id.and_then(|f| r.read_u32(f)).unwrap_or(0)
                } else {
                    let fields = view.parsed(dispatch)?;
                    if !fields
                        .get("gameId")
                        .and_then(FieldValue::as_u64)
                        .is_some_and(|g| host.kernel.library.is_me(g))
                    {
                        return Ok(None);
                    }
                    fields.get("id").and_then(FieldValue::as_u64).unwrap_or(0) as u32
                };
                let cast = state.state.lock().unwrap().pending.clone();
                if cast.is_some_and(|cast| {
                    cast.phase == Phase::Entry
                        && (fake && cast.local == Some(end_id)
                            || !fake && cast.server == Some(end_id))
                        || cast.phase == Phase::Main && fake && cast.main_action == Some(end_id)
                }) {
                    state.cancel(host, dispatch)?;
                }
                Ok(None)
            },
        )?;
        let state = actor.clone();
        host.hook_lazy_ro(
            dispatch,
            "S_CANNOT_START_SKILL",
            options(-90., None, None),
            move |host, dispatch, view, fake| {
                if host.kernel.library.job() != job
                    || !state.has_pending.load(Ordering::Acquire)
                    || !fake
                {
                    return Ok(None);
                }
                let ver = view.version();
                let fields = view.parsed(dispatch)?;
                let event = crate::game_model::shared_packet(dispatch, ver, fields);
                if state
                    .state
                    .lock()
                    .unwrap()
                    .pending
                    .as_ref()
                    .is_some_and(|cast| {
                        [state.base(), cast.main / 10000].contains(&(id(&event["skill"]) / 10000))
                    })
                {
                    state.cancel(host, dispatch)?;
                }
                Ok(None)
            },
        )?;
        let state = actor.clone();
        host.reset_hooks(dispatch, move |host, dispatch| {
            state.cancel(host, dispatch)?;
            Ok(())
        })?;
        let state = actor.clone();
        host.hook_ro_for_job(
            dispatch,
            job,
            "S_CREATURE_LIFE",
            options(0., None, Some(false)),
            move |host, dispatch, event, _| {
                if host.me(event, "gameId") && event["alive"] == false {
                    state.cancel(host, dispatch)?;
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
            move |_, dispatch, _| state.cancel(&handle, dispatch),
        )?;
        Ok(actor)
    }
    fn input(
        self: &Arc<Self>,
        host: &Host,
        dispatch: &mut Dispatch,
        event: &Value,
    ) -> Result<Option<bool>> {
        let requested = id(&event["skill"]);
        let main = requested;
        if requested / 10000 != 4
            || requested % 100 != 0
            || crate::settings::truthy(&event["continue"])
            || !n(&event["w"]).is_finite()
            || !self.enabled(host, requested)?
        {
            self.cancel(host, dispatch)?;
            return Ok(None);
        }
        {
            let mut state = self.state.lock().unwrap();
            if let Some(cast) = state.pending.as_mut().filter(|cast| cast.main == main) {
                cast.event = event.clone();
                return Ok(Some(false));
            }
        }
        self.cancel(host, dispatch)?;
        let action = host.kernel.core.action_snap();
        let current = action.last_stage_skill;
        if self.native_chain(host, main)? || action.in_action && current / 10000 == main / 10000 {
            return Ok(None);
        }
        // The key can arrive before Raze's pending window. Keep the current
        // Raze as source instead of ending it or checking its cooldown again.
        let reuse_raze = action.in_action
            && current / 10000 == 25
            && host
                .kernel
                .tables
                .typed(current)
                .is_some_and(|s| s.chain(4).is_some());
        let entry = if reuse_raze {
            current
        } else {
            self.learned(host)
        };
        if entry == 0
            || !self.enabled(host, entry)?
            || !self.castable(host, main, Some(&Plan::new(main).flag("noAction", true)))?
        {
            return Ok(None);
        }
        let transient_guard = action.in_action
            && current / 10000 == 2
            && self
                .auto_block
                .as_ref()
                .is_some_and(|ab| ab.owns_action(action.last_stage_id));
        let entry_plan = if reuse_raze || !action.in_action || transient_guard {
            Plan::new(entry).flag("noAction", true)
        } else {
            self.resolve(host, entry)?
        };
        if !reuse_raze && !self.castable(host, entry, Some(&entry_plan))? {
            return Ok(None);
        }
        let action = host.kernel.core.action_snap();
        let key = {
            let mut state = self.state.lock().unwrap();
            state.next = state
                .next
                .checked_add(1)
                .context("Entry request ID exhausted")?;
            let key = state.next;
            state.pending = Some(Cast {
                key,
                main,
                event: event.clone(),
                phase: Phase::Entry,
                deadline: host.now() as f64 + budget(host),
                previous_server: action.server_stage_id_opt(),
                local: reuse_raze.then_some(action.last_stage_id),
                server: None,
                main_action: None,
                confirmed: false,
                server_speed: f64::NAN,
            });
            self.has_pending.store(true, Ordering::Release);
            key
        };
        if reuse_raze {
            self.transition(host, dispatch, key)?;
        } else {
            // A synchronous local stage replaces the watchdog with its
            // transition timer. Never overwrite that timer after send.
            self.later(host, key, 0, budget(host))?;
            self.send(host, dispatch, key, entry)?;
        }
        Ok(Some(false))
    }
    fn current(&self, key: u64) -> Option<Cast> {
        self.state
            .lock()
            .unwrap()
            .pending
            .as_ref()
            .filter(|cast| cast.key == key)
            .cloned()
    }
    fn send(&self, host: &Host, dispatch: &mut Dispatch, key: u64, skill: u32) -> Result<()> {
        let Some(cast) = self.current(key) else {
            return Ok(());
        };
        let mut event = cast.event.clone();
        event["skill"]["id"] = json!(skill);
        event["continue"] = json!(false);
        let (pos_loc, _) = host.kernel.core.position_loc_w();
        if pos_loc.x.is_finite() && pos_loc.y.is_finite() && pos_loc.z.is_finite() {
            event["loc"] = json!({"x": pos_loc.x, "y": pos_loc.y, "z": pos_loc.z});
        }
        self.state.lock().unwrap().emitting = Some((
            Ticket {
                key,
                main: cast.main,
            },
            skill,
        ));
        self.has_emitting.store(true, Ordering::Release);
        let result = host.send(dispatch, "C_START_SKILL", event);
        self.state.lock().unwrap().emitting = None;
        self.has_emitting.store(false, Ordering::Release);
        result?;
        Ok(())
    }
    fn later(self: &Arc<Self>, host: &Host, key: u64, task: u8, delay: f64) -> Result<()> {
        host.cancel(self.state.lock().unwrap().timer.take());
        let actor = self.clone();
        let timer = host.timer(delay.max(1.), move |host, dispatch| {
            actor.state.lock().unwrap().timer = None;
            if actor.current(key).is_none() {
                return Ok(());
            }
            match task {
                0 => actor.cancel(host, dispatch),
                _ => actor.transition(host, dispatch, key),
            }
        })?;
        self.state.lock().unwrap().timer = Some(timer);
        Ok(())
    }
    fn transition(self: &Arc<Self>, host: &Host, dispatch: &mut Dispatch, key: u64) -> Result<()> {
        let Some(cast) = self.current(key) else {
            return Ok(());
        };
        if !self.enabled(host, cast.main)?
            || host.now() as f64 > cast.deadline
            || !self.owns(host, &cast)
        {
            return self.cancel(host, dispatch);
        }
        let action = host.kernel.core.action_snap();
        let skill = action.last_stage_skill;
        let rear = host
            .kernel
            .tables
            .typed(skill)
            .map(|t| t.cancels.pending_start)
            .unwrap_or(f64::NAN);
        let speed = action.speed_real;
        if !(speed > 0.) || !(rear >= 0.) {
            return self.cancel(host, dispatch);
        }
        // Raze's pending window starts with the cast. A late acknowledgement
        // can correct the speed, but its arrival is not a new start time.
        let safe_speed =
            if cast.confirmed && cast.server_speed.is_finite() && cast.server_speed > 0. {
                speed.min(cast.server_speed)
            } else {
                speed
            };
        let ready = action.last_stage_time + rear / safe_speed;
        if (host.now() as f64) < ready {
            return self.later(host, key, 2, (ready - host.now() as f64).min(10.));
        }
        let plan = self.resolve(host, cast.main)?;
        if !plan.has("chain")
            || !plan.skill.is_some_and(|skill| {
                skill / 10000 == cast.main / 10000 && [30, 31].contains(&(skill % 100))
            })
            || !self.castable(host, cast.main, Some(&plan))?
        {
            return self.later(host, key, 2, 10.);
        }
        if let Some(cast) = self
            .state
            .lock()
            .unwrap()
            .pending
            .as_mut()
            .filter(|cast| cast.key == key)
        {
            cast.phase = Phase::Main;
            cast.deadline = host.now() as f64 + budget(host);
        }
        self.send(host, dispatch, key, cast.main)?;
        if self.current(key).is_some() {
            self.later(host, key, 0, budget(host))?;
        }
        Ok(())
    }
    fn local_stage(
        self: &Arc<Self>,
        host: &Host,
        dispatch: &mut Dispatch,
        event: &Value,
    ) -> Result<()> {
        if !host.me(event, "gameId") {
            return Ok(());
        }
        let cast = self.state.lock().unwrap().pending.clone();
        let Some(cast) = cast else { return Ok(()) };
        let skill = id(&event["skill"]);
        let local = id(&event["id"]);
        if cast.phase == Phase::Main {
            if skill / 10000 == cast.main / 10000 {
                if let Some(cast) = self.state.lock().unwrap().pending.as_mut() {
                    cast.main_action = Some(local);
                }
            } else {
                self.cancel(host, dispatch)?;
            }
            return Ok(());
        }
        if skill / 10000 != self.base() || cast.local.is_some_and(|old| old != local) {
            return self.cancel(host, dispatch);
        }
        if let Some(cast) = self.state.lock().unwrap().pending.as_mut() {
            cast.local = Some(local);
        }
        if event["stage"] == 0 {
            self.later(host, cast.key, 2, 1.)?;
        }
        Ok(())
    }
    fn server_stage(
        self: &Arc<Self>,
        host: &Host,
        _dispatch: &mut Dispatch,
        event: &Value,
    ) -> Result<()> {
        let cast = self.state.lock().unwrap().pending.clone();
        let Some(cast) = cast else { return Ok(()) };
        if cast.phase != Phase::Entry
            || !host.me(event, "gameId")
            || Some(id(&event["id"])) == cast.previous_server
            || id(&event["skill"]) / 10000 != self.base()
            || event["stage"] != 0
        {
            return Ok(());
        }
        if let Some(cast) = self
            .state
            .lock()
            .unwrap()
            .pending
            .as_mut()
            .filter(|pending| pending.key == cast.key)
        {
            cast.confirmed = true;
            cast.server = Some(id(&event["id"]));
            cast.server_speed = n(&event["speed"]);
        }
        self.later(host, cast.key, 2, 1.)?;
        Ok(())
    }
    pub fn capture_request(
        &self,
        _host: &Host,
        name: &str,
        event: &Value,
        fake: bool,
    ) -> Result<Option<Ticket>> {
        if !fake || name != "C_START_SKILL" || !self.has_emitting.load(Ordering::Acquire) {
            return Ok(None);
        }
        let emitting = self.state.lock().unwrap().emitting.clone();
        Ok(emitting
            .filter(|(_, skill)| *skill == id(&event["skill"]))
            .map(|(ticket, _)| ticket))
    }
    pub fn capture_request_skill(
        &self,
        name: &str,
        skill: u32,
        fake: bool,
    ) -> Option<Ticket> {
        if !fake || name != "C_START_SKILL" || !self.has_emitting.load(Ordering::Acquire) {
            return None;
        }
        let emitting = self.state.lock().unwrap().emitting.clone();
        emitting
            .filter(|(_, s)| *s == skill)
            .map(|(ticket, _)| ticket)
    }
    pub fn valid(&self, host: &Host, ticket: &Ticket) -> Result<bool> {
        Ok(self.current(ticket.key).is_some() && self.enabled(host, ticket.main)?)
    }
    pub fn cancel(&self, host: &Host, _dispatch: &mut Dispatch) -> Result<()> {
        if !self.has_pending.load(Ordering::Acquire) {
            return Ok(());
        }
        let mut state = self.state.lock().unwrap();
        host.cancel(state.timer.take());
        self.has_pending.store(false, Ordering::Release);
        state.pending = None;
        Ok(())
    }
    pub fn close(&self, host: &Host, dispatch: &mut Dispatch) -> Result<()> {
        self.state.lock().unwrap().closed = true;
        self.cancel(host, dispatch)
    }
}
