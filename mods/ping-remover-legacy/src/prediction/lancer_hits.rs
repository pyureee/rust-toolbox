//! Lancer final-hit ownership and latest-input queue, with owned packet hooks.
use serde_json::Value;
use std::borrow::Cow;
use std::sync::{Arc, Mutex, OnceLock};
use toolbox_core::CompiledDefinition;
fn null_value_arc() -> Arc<Value> {
    static NULL: OnceLock<Arc<Value>> = OnceLock::new();
    NULL.get_or_init(|| Arc::new(Value::Null)).clone()
}
#[derive(Clone, Debug)]
pub struct Token {
    pub skill: u32,
    pub owner: u32,
    pub deadline: u64,
    pub committed: bool,
    pub cancelled: bool,
}
pub type Ticket = Arc<Mutex<Token>>;
#[derive(Clone, Debug)]
pub struct Input {
    pub serial: u64,
    pub name: Cow<'static, str>,
    pub event: Arc<Value>,
    pub raw: Option<Arc<[u8]>>,
    pub wire_def: Option<Arc<CompiledDefinition>>,
    pub skill_id: u32,
    pub press: Option<bool>,
    pub cont: bool,
    pub unkn3: bool,
    pub fake: bool,
    pub hotkey: bool,
}
impl Input {
    #[inline]
    pub fn skill(&self) -> u32 {
        if self.wire_def.is_some() && self.event.is_null() {
            return self.skill_id;
        }
        self.event["skill"]
            .as_u64()
            .or_else(|| self.event["skill"]["id"].as_u64())
            .map(|v| v as u32)
            .unwrap_or(self.skill_id)
    }
    #[inline]
    pub fn release(&self) -> bool {
        if self.wire_def.is_some() && self.event.is_null() {
            return self.press == Some(false);
        }
        self.event["press"] == false
    }
    #[inline]
    pub fn press_opt(&self) -> Option<bool> {
        if self.wire_def.is_some() && self.event.is_null() {
            return self.press;
        }
        self.event["press"].as_bool()
    }
    #[inline]
    pub fn is_continue(&self) -> bool {
        if self.wire_def.is_some() && self.event.is_null() {
            return self.cont;
        }
        self.event["continue"] == true
    }
    #[inline]
    pub fn is_unkn3(&self) -> bool {
        if self.wire_def.is_some() && self.event.is_null() {
            return self.unkn3;
        }
        crate::settings::truthy(&self.event["unkn3"])
    }
    #[inline]
    pub fn request(&self) -> super::skills::evaluate::Request {
        super::skills::evaluate::Request {
            by_grant: self.is_continue(),
            press: self.press_opt(),
            original: Some(self.skill()),
        }
    }
    pub fn materialize_event(&mut self) -> &mut Arc<Value> {
        if self.event.is_null() {
            if let (Some(def), Some(bytes)) = (&self.wire_def, &self.raw) {
                let parsed = def.parse(bytes).unwrap_or_default();
                self.event = Arc::new(Value::Object(crate::game_model::packet(&parsed)));
            }
        }
        &mut self.event
    }
    pub fn event_cow(&self) -> Cow<'_, Value> {
        if self.event.is_null() {
            if let (Some(def), Some(bytes)) = (&self.wire_def, &self.raw) {
                let parsed = def.parse(bytes).unwrap_or_default();
                return Cow::Owned(Value::Object(crate::game_model::packet(&parsed)));
            }
        }
        Cow::Borrowed(self.event.as_ref())
    }
}
pub struct View {
    pub now: u64,
    pub job: u32,
    pub alive: bool,
    pub special: bool,
    pub can_cast: bool,
    pub in_action: bool,
    pub owner: u32,
    pub skill: u32,
    pub supported: bool,
    pub last_hit: Option<f64>,
    pub speed: f64,
    pub started: f64,
    pub position: Option<Value>,
    pub divine_block: bool,
}
impl View {
    pub fn active(&self) -> bool {
        self.job == 1 && self.alive && !self.special && self.can_cast
    }
    pub fn remaining(&self) -> f64 {
        if !self.active()
            || !self.in_action
            || ![3, 13].contains(&(self.skill / 10000))
            || !self.supported
        {
            return 0.;
        }
        let Some(last) = self.last_hit.filter(|last| *last >= 0.) else {
            return f64::INFINITY;
        };
        if !(self.speed > 0.) || !self.speed.is_finite() || !self.started.is_finite() {
            return f64::INFINITY;
        }
        (self.started + last / self.speed + 10. - self.now as f64).max(0.)
    }
}
/// How long a press made during the lock stays queued: the whole lock, plus a
/// margin for the server correcting the attack speed.
fn hold_ms(remaining: f64) -> u64 {
    if remaining.is_finite() {
        250 + remaining.ceil() as u64
    } else {
        250
    }
}
#[derive(Clone)]
struct Pending {
    input: Input,
    ticket: Ticket,
    owner: u32,
}
#[derive(Clone)]
pub struct Emission {
    pub ticket: Ticket,
    pub name: String,
    pub skill: u32,
}
#[derive(Clone)]
pub struct Mark {
    pub ticket: Option<Ticket>,
    pub bypass: bool,
}
pub enum Poll {
    Idle,
    Wait(f64),
    Cancelled {
        cancel_entry: bool,
    },
    Replay {
        input: Input,
        ticket: Ticket,
        entry: bool,
    },
}
pub struct Guard {
    pending: Option<Pending>,
    active: Option<Ticket>,
    pub emitting: Option<Emission>,
    closed: bool,
}
impl Default for Guard {
    fn default() -> Self {
        Self {
            pending: None,
            active: None,
            emitting: None,
            closed: false,
        }
    }
}
impl Guard {
    pub fn valid(&self, ticket: Option<&Ticket>, view: &View) -> bool {
        ticket.is_none_or(|ticket| {
            let token = ticket.lock().unwrap();
            !self.closed
                && !token.cancelled
                && (token.committed || view.active() && view.now < token.deadline)
        })
    }
    pub fn clear(&mut self) {
        if let Some(ticket) = &self.active {
            let mut token = ticket.lock().unwrap();
            if !token.committed {
                token.cancelled = true;
            }
        }
        self.pending = None;
        self.active = None;
    }
    pub fn close(&mut self) {
        self.closed = true;
        self.clear();
        self.emitting = None;
    }
    pub fn pending(&self) -> bool {
        self.pending.is_some()
    }
    pub fn queued(&self) -> Option<Input> {
        self.pending.as_ref().map(|pending| pending.input.clone())
    }
    /// Transfer an accepted input from its waiting window to the entry
    /// operation's own bounded acknowledgement timer.
    pub fn handoff(&mut self, ticket: &Ticket) {
        ticket.lock().unwrap().committed = true;
        if self
            .active
            .as_ref()
            .is_some_and(|active| Arc::ptr_eq(active, ticket))
        {
            self.active = None;
            self.pending = None;
        }
    }
    pub fn active_ticket(&self) -> Option<Ticket> {
        self.active.clone()
    }
    pub fn remaining(&self, view: &View) -> f64 {
        if self.closed {
            0.
        } else {
            view.remaining()
        }
    }
    pub fn allowed(input: &Input, view: &View) -> bool {
        let base = input.skill() / 10000;
        if [8, 26, 29, 30].contains(&base) {
            return true;
        }
        base == 2 && (input.release() || !input.fake || view.divine_block)
    }
    fn capture(&mut self, input: Input, view: &View, ticket: Option<Ticket>) -> bool {
        if input.fake {
            if let Some(pending) = &self.pending {
                let same = ticket
                    .as_ref()
                    .is_some_and(|ticket| Arc::ptr_eq(ticket, &pending.ticket));
                if !pending.input.fake && !same {
                    return false;
                }
            }
        }
        if ticket
            .as_ref()
            .zip(self.active.as_ref())
            .is_some_and(|(a, b)| Arc::ptr_eq(a, b))
        {
            self.active = None;
        }
        self.clear();
        let ticket = ticket.unwrap_or_else(|| {
            Arc::new(Mutex::new(Token {
                skill: input.skill(),
                owner: view.owner,
                deadline: view.now.saturating_add(hold_ms(view.remaining())),
                committed: false,
                cancelled: false,
            }))
        });
        if !self.valid(Some(&ticket), view) {
            return false;
        }
        self.active = Some(ticket.clone());
        self.pending = Some(Pending {
            input,
            ticket,
            owner: view.owner,
        });
        false
    }
    /// Returns (drop input, cancel queued entry). The physical input hook runs
    /// before entry automation, preserving defensive interrupts and fresh aim.
    pub fn before_input(&mut self, input: Input, view: &View) -> (bool, bool) {
        if self.closed || !view.active() {
            self.clear();
            return (false, false);
        }
        if Self::allowed(&input, view) {
            self.clear();
            return (false, true);
        }
        // Repeaters send another ordinary start for the still-active skill.
        // Preserve a different buffered follow-up and its original deadline.
        if view.in_action
            && input.name == "C_START_SKILL"
            && input.event["continue"] != true
            && input.skill() / 10000 == view.skill / 10000
            && self.pending.as_ref().is_some_and(|p| {
                p.owner == view.owner
                    && p.input.skill() / 10000 != view.skill / 10000
                    && self.valid(Some(&p.ticket), view)
            })
        {
            return (true, false);
        }
        if view.remaining() <= 0. {
            let queued = self.active.is_some();
            self.clear();
            return (false, queued);
        }
        if input.name == "C_PRESS_SKILL" && input.release() {
            self.clear();
            return (true, false);
        }
        self.capture(input, view, None);
        (true, true)
    }
    pub fn before_request(&mut self, input: Input, view: &View) -> (bool, Option<Mark>, bool) {
        if self.closed || !view.active() {
            return (false, None, false);
        }
        let owned = if input.fake {
            self.emitting
                .as_ref()
                .filter(|tag| tag.name == input.name && tag.skill == input.skill())
                .map(|tag| tag.ticket.clone())
        } else {
            None
        };
        let bypass = Self::allowed(&input, view);
        let mark = Mark {
            ticket: owned.clone(),
            bypass,
        };
        if !self.valid(owned.as_ref(), view) {
            return (true, Some(mark), false);
        }
        if bypass {
            let cancel = !input.release() && !view.divine_block;
            if !input.release() {
                self.clear();
            }
            return (false, Some(mark), cancel);
        }
        if input.fake && input.skill() / 10000 == 2 && self.pending.is_some() {
            return (true, Some(mark), false);
        }
        if !input.fake || view.remaining() <= 0. {
            return (false, Some(mark), false);
        }
        if input.skill() / 10000 == 2 || input.release() {
            return (true, Some(mark), false);
        }
        self.capture(input, view, owned);
        (true, Some(mark), true)
    }
    pub fn defer_execution(
        &mut self,
        input: Input,
        mark: Option<&Mark>,
        view: &View,
    ) -> (bool, bool) {
        if self.closed || !view.active() || mark.is_some_and(|mark| mark.bypass) {
            return (false, false);
        }
        if input.skill() / 10000 == 2 && self.pending.is_some() {
            return (true, false);
        }
        if view.remaining() <= 0. {
            return (false, false);
        }
        if input.skill() / 10000 != 2 && !input.release() {
            self.capture(input, view, mark.and_then(|mark| mark.ticket.clone()));
            return (true, true);
        }
        (true, false)
    }
    pub fn wait(&self, view: &View, remaining: f64) -> f64 {
        let deadline = self
            .active
            .as_ref()
            .map(|ticket| ticket.lock().unwrap().deadline)
            .unwrap_or(view.now);
        remaining
            .min(10.)
            .min(deadline.saturating_sub(view.now) as f64)
            .max(1.)
    }
    pub fn poll(
        &mut self,
        view: &View,
        target_supported: bool,
        entry_input: bool,
        ordinary_castable: bool,
    ) -> Poll {
        let Some(ticket) = self.active.clone() else {
            return Poll::Idle;
        };
        if !self.valid(Some(&ticket), view) {
            self.clear();
            return Poll::Cancelled { cancel_entry: true };
        }
        let Some(pending) = self.pending.clone() else {
            return Poll::Wait(self.wait(view, 10.));
        };
        if view.owner != pending.owner || !view.in_action {
            self.clear();
            return Poll::Cancelled {
                cancel_entry: false,
            };
        }
        if !target_supported {
            self.clear();
            return Poll::Cancelled {
                cancel_entry: false,
            };
        }
        let remaining = view.remaining();
        if remaining > 0. {
            return Poll::Wait(self.wait(view, remaining));
        }
        let Some(position) = &view.position else {
            self.clear();
            return Poll::Cancelled {
                cancel_entry: false,
            };
        };
        let mut input = pending.input;
        let old = input.event.get("loc").cloned();
        if let Some(old) = old {
            input.raw = None;
            let event_mut = Arc::make_mut(&mut input.event);
            event_mut["loc"] = position.clone();
            let dest = event_mut.get("dest").cloned();
            if let Some(mut destination) = dest.filter(|value| {
                ["x", "y", "z"]
                    .iter()
                    .any(|axis| crate::settings::truthy(&value[*axis]))
            }) {
                for axis in ["x", "y", "z"] {
                    let value = crate::js_number::number(&destination[axis])
                        + crate::js_number::number(&position[axis])
                        - crate::js_number::number(&old[axis]);
                    destination[axis] = serde_json::json!(value);
                }
                event_mut["dest"] = destination;
            }
        }
        if !entry_input && !ordinary_castable {
            return Poll::Wait(self.wait(view, 10.));
        }
        self.pending = None;
        Poll::Replay {
            input,
            ticket,
            entry: entry_input,
        }
    }
    pub fn after_replay(&self, ticket: &Ticket, view: &View) -> Option<f64> {
        if self
            .active
            .as_ref()
            .is_some_and(|active| Arc::ptr_eq(active, ticket))
            && !ticket.lock().unwrap().committed
        {
            Some(self.wait(view, 10.))
        } else {
            None
        }
    }
    pub fn commit(&mut self, input: &Input, mark: Option<&Mark>) {
        let Some(ticket) = mark.and_then(|mark| mark.ticket.as_ref()) else {
            return;
        };
        {
            let mut token = ticket.lock().unwrap();
            if input.skill() / 10000 != token.skill / 10000 {
                return;
            }
            token.committed = true;
        }
        if self
            .active
            .as_ref()
            .is_some_and(|active| Arc::ptr_eq(active, ticket))
        {
            self.active = None;
            self.pending = None;
        }
    }
}

use super::{
    host::{id, options, Host},
    skills::evaluate::Request,
};
use anyhow::Result;
use std::sync::atomic::{AtomicU64, Ordering};
use toolbox_plugin::Dispatch;
pub struct Callbacks {
    pub cancel_entry: Arc<dyn Fn(&Host, &mut Dispatch) -> Result<()> + Send + Sync>,
    pub handles: Arc<dyn Fn(&Host, u32) -> Result<bool> + Send + Sync>,
    pub resume: Arc<dyn Fn(&Host, &mut Dispatch, Input, Ticket) -> Result<bool> + Send + Sync>,
    pub owns: Arc<dyn Fn(&Ticket) -> Result<bool> + Send + Sync>,
    pub divine: Arc<dyn Fn() -> Result<bool> + Send + Sync>,
    pub cooldown: Arc<dyn Fn(&Host, u32) -> Result<f64> + Send + Sync>,
}
pub struct Actor {
    guard: Mutex<Guard>,
    timer: Mutex<Option<u64>>,
    serial: AtomicU64,
    callbacks: Callbacks,
}
impl Actor {
    pub fn install(
        host: &Host,
        dispatch: &mut Dispatch,
        callbacks: Callbacks,
    ) -> Result<Arc<Self>> {
        let actor = Arc::new(Self {
            guard: Mutex::new(Guard::default()),
            timer: Mutex::new(None),
            serial: AtomicU64::new(0),
            callbacks,
        });
        for name in [
            "C_START_SKILL",
            "C_PRESS_SKILL",
            "C_START_TARGETED_SKILL",
            "C_START_COMBO_INSTANT_SKILL",
            "C_START_INSTANCE_SKILL",
            "C_START_INSTANCE_SKILL_EX",
            "C_NOTIMELINE_SKILL",
        ] {
            let state = actor.clone();
            host.hook_ro_for_job(
                dispatch,
                1,
                name,
                options(-16., Some(false), Some(false)),
                move |host, dispatch, event, _| {
                    let input = state.input(name, event.clone(), false, false);
                    let blocked = state.before_input(host, dispatch, input)?;
                    Ok(if blocked { Some(false) } else { None })
                },
            )?;
        }
        let state = actor.clone();
        host.hook_ro_for_job(
            dispatch,
            1,
            "C_CANCEL_SKILL",
            options(-16., Some(false), Some(false)),
            move |host, dispatch, event, _| {
                if !super::lancer_entry::valid_cancel(host, event)? {
                    return Ok(None);
                }
                if state.remaining(host)? > 0. {
                    return Ok(Some(false));
                }
                state.clear(host, dispatch)?;
                Ok(None)
            },
        )?;
        let state = actor.clone();
        host.reset_hooks(dispatch, move |host, dispatch| state.clear(host, dispatch))?;
        let state = actor.clone();
        host.hook_ro_for_job(
            dispatch,
            1,
            "S_CREATURE_LIFE",
            options(-90., None, Some(false)),
            move |host, dispatch, event, _| {
                if host.me(event, "gameId") && event["alive"] == false {
                    state.clear(host, dispatch)?;
                }
                Ok(None)
            },
        )?;
        for (name, stage) in [("S_ACTION_STAGE", true), ("S_ACTION_END", false)] {
            let state = actor.clone();
            host.hook_ro_for_job(
                dispatch,
                1,
                name,
                options(109., Some(true), Some(false)),
                move |host, dispatch, event, _| {
                    if host.me(event, "gameId") {
                        let ticket = state.guard.lock().unwrap().active_ticket();
                        if let Some(ticket) = ticket {
                            let owner = ticket.lock().unwrap().owner;
                            let changed = if stage {
                                id(&event["id"]) != owner
                            } else {
                                id(&event["id"]) == owner
                            };
                            if changed && !(state.callbacks.owns)(&ticket)? {
                                state.clear(host, dispatch)?;
                            }
                        }
                    }
                    Ok(None)
                },
            )?;
        }
        let state = actor.clone();
        let handle = host.clone();
        host.runtime.clone().on(
            &host.owner,
            "prediction.action.reaction",
            false,
            move |_, dispatch, _| state.clear(&handle, dispatch),
        )?;
        Ok(actor)
    }
    pub fn input(&self, name: &str, event: Value, fake: bool, hotkey: bool) -> Input {
        let skill_id = event["skill"]
            .as_u64()
            .or_else(|| event["skill"]["id"].as_u64())
            .unwrap_or(0) as u32;
        let press = event["press"].as_bool();
        let cont = event["continue"] == true;
        let unkn3 = crate::settings::truthy(&event["unkn3"]);
        Input {
            serial: self.serial.fetch_add(1, Ordering::AcqRel),
            name: Cow::Owned(name.into()),
            event: Arc::new(event),
            raw: None,
            wire_def: None,
            skill_id,
            press,
            cont,
            unkn3,
            fake,
            hotkey,
        }
    }
    pub fn input_shared(
        &self,
        name: &'static str,
        event: Arc<Value>,
        raw: Option<Arc<[u8]>>,
        fake: bool,
        hotkey: bool,
    ) -> Input {
        let skill_id = event["skill"]
            .as_u64()
            .or_else(|| event["skill"]["id"].as_u64())
            .unwrap_or(0) as u32;
        let press = event["press"].as_bool();
        let cont = event["continue"] == true;
        let unkn3 = crate::settings::truthy(&event["unkn3"]);
        Input {
            serial: self.serial.fetch_add(1, Ordering::AcqRel),
            name: Cow::Borrowed(name),
            event,
            raw,
            wire_def: None,
            skill_id,
            press,
            cont,
            unkn3,
            fake,
            hotkey,
        }
    }
    #[allow(clippy::too_many_arguments)]
    pub fn input_wire(
        &self,
        name: &'static str,
        wire_def: Arc<CompiledDefinition>,
        raw: Arc<[u8]>,
        skill_id: u32,
        press: Option<bool>,
        cont: bool,
        unkn3: bool,
        fake: bool,
    ) -> Input {
        Input {
            serial: self.serial.fetch_add(1, Ordering::AcqRel),
            name: Cow::Borrowed(name),
            event: null_value_arc(),
            raw: Some(raw),
            wire_def: Some(wire_def),
            skill_id,
            press,
            cont,
            unkn3,
            fake,
            hotkey: false,
        }
    }
    fn view(&self, host: &Host) -> Result<View> {
        self.view_inner(host, true)
    }
    fn view_inner(&self, host: &Host, include_position: bool) -> Result<View> {
        let job = host.kernel.library.job();
        let action = host.kernel.core.action_snap();
        let skill = action.last_stage_skill;
        let position = if include_position {
            let (loc, _) = host.kernel.core.position_loc_w();
            Some(serde_json::json!({"x": loc.x, "y": loc.y, "z": loc.z}))
        } else {
            None
        };
        Ok(View {
            now: host.now(),
            job,
            alive: host.kernel.library.alive(),
            special: action.in_special_action,
            can_cast: host.kernel.can_cast(),
            in_action: action.in_action,
            owner: action.last_stage_id,
            skill,
            supported: host.enabled(Some(skill))?,
            last_hit: host
                .kernel
                .tables
                .typed(skill)
                .and_then(|data| data.last_hit),
            speed: action.speed_real,
            started: action.last_stage_time,
            position,
            divine_block: (self.callbacks.divine)()?,
        })
    }
    pub fn remaining(&self, host: &Host) -> Result<f64> {
        if host.kernel.library.job() != 1 {
            return Ok(0.);
        }
        Ok(self
            .guard
            .lock()
            .unwrap()
            .remaining(&self.view_inner(host, false)?))
    }
    pub fn has_input(&self) -> bool {
        self.guard.lock().unwrap().active_ticket().is_some()
    }
    fn prune(&self, host: &Host) {
        if self.guard.lock().unwrap().active_ticket().is_none() {
            host.cancel(self.timer.lock().unwrap().take());
        }
    }
    pub fn before_input(
        self: &Arc<Self>,
        host: &Host,
        dispatch: &mut Dispatch,
        input: Input,
    ) -> Result<bool> {
        let view = self.view_inner(host, false)?;
        let (block, cancel) = self.guard.lock().unwrap().before_input(input, &view);
        if cancel {
            (self.callbacks.cancel_entry)(host, dispatch)?;
        }
        if self.guard.lock().unwrap().active_ticket().is_some() {
            self.schedule(
                host,
                self.guard.lock().unwrap().wait(&view, view.remaining()),
            )?;
        } else {
            self.prune(host);
        }
        Ok(block)
    }
    pub fn before_request(
        self: &Arc<Self>,
        host: &Host,
        dispatch: &mut Dispatch,
        input: Input,
    ) -> Result<(bool, Option<Mark>)> {
        if host.kernel.library.job() != 1 {
            return Ok((false, None));
        }
        let view = self.view_inner(host, false)?;
        let (block, mark, cancel) = self.guard.lock().unwrap().before_request(input, &view);
        if cancel {
            (self.callbacks.cancel_entry)(host, dispatch)?;
        }
        if self.guard.lock().unwrap().active_ticket().is_some() {
            let wait = self.guard.lock().unwrap().wait(&view, view.remaining());
            self.schedule(host, wait)?;
        } else {
            self.prune(host);
        }
        Ok((block, mark))
    }
    pub fn before_request_raw(
        self: &Arc<Self>,
        host: &Host,
        dispatch: &mut Dispatch,
        name: &str,
        event: &Value,
        fake: bool,
    ) -> Result<(bool, Option<Mark>)> {
        if host.kernel.library.job() != 1 {
            return Ok((false, None));
        }
        let input = self.input(name, event.clone(), fake, false);
        self.before_request(host, dispatch, input)
    }
    pub fn defer(
        self: &Arc<Self>,
        host: &Host,
        dispatch: &mut Dispatch,
        input: Input,
        mark: Option<&Mark>,
    ) -> Result<bool> {
        if host.kernel.library.job() != 1 || mark.is_some_and(|mark| mark.bypass) {
            return Ok(false);
        }
        let view = self.view_inner(host, false)?;
        let (block, cancel) = self
            .guard
            .lock()
            .unwrap()
            .defer_execution(input, mark, &view);
        if cancel {
            (self.callbacks.cancel_entry)(host, dispatch)?;
        }
        if self.guard.lock().unwrap().active_ticket().is_some() {
            let wait = self.guard.lock().unwrap().wait(&view, view.remaining());
            self.schedule(host, wait)?;
        } else {
            self.prune(host);
        }
        Ok(block)
    }
    pub fn defer_ref(
        self: &Arc<Self>,
        host: &Host,
        dispatch: &mut Dispatch,
        input: &Input,
        mark: Option<&Mark>,
    ) -> Result<bool> {
        if host.kernel.library.job() != 1 || mark.is_some_and(|mark| mark.bypass) {
            return Ok(false);
        }
        self.defer(host, dispatch, input.clone(), mark)
    }
    pub fn valid(&self, host: &Host, ticket: Option<&Ticket>) -> Result<bool> {
        if ticket.is_none() {
            return Ok(true);
        }
        Ok(self
            .guard
            .lock()
            .unwrap()
            .valid(ticket, &self.view_inner(host, false)?))
    }
    pub fn with_request<T>(
        &self,
        host: &Host,
        ticket: Ticket,
        name: &str,
        event: &Value,
        callback: impl FnOnce() -> Result<T>,
    ) -> Result<Option<T>> {
        if !self.valid(host, Some(&ticket))? {
            return Ok(None);
        }
        let previous = {
            let mut guard = self.guard.lock().unwrap();
            guard.emitting.replace(Emission {
                ticket,
                name: name.into(),
                skill: id(&event["skill"]),
            })
        };
        let result = callback();
        self.guard.lock().unwrap().emitting = previous;
        result.map(Some)
    }
    pub fn commit(&self, host: &Host, input: &Input, mark: Option<&Mark>) {
        if mark.is_none() {
            return;
        }
        self.guard.lock().unwrap().commit(input, mark);
        self.prune(host);
    }
    pub fn handoff(&self, host: &Host, ticket: &Ticket) {
        self.guard.lock().unwrap().handoff(ticket);
        self.prune(host);
    }
    pub fn resync(self: &Arc<Self>, host: &Host) -> Result<()> {
        if !self.has_input() {
            return Ok(());
        }
        let view = self.view_inner(host, false)?;
        let wait = self.guard.lock().unwrap().wait(&view, view.remaining());
        self.schedule(host, wait)
    }
    fn schedule(self: &Arc<Self>, host: &Host, wait: f64) -> Result<()> {
        host.cancel(self.timer.lock().unwrap().take());
        let actor = self.clone();
        let timer = host.timer(wait, move |host, dispatch| {
            actor.timer.lock().unwrap().take();
            actor.poll(host, dispatch)
        })?;
        *self.timer.lock().unwrap() = Some(timer);
        Ok(())
    }
    fn poll(self: &Arc<Self>, host: &Host, dispatch: &mut Dispatch) -> Result<()> {
        let queued = self.guard.lock().unwrap().queued();
        let view = self.view(host)?;
        let supported = if let Some(input) = &queued {
            host.enabled(Some(input.skill()))?
        } else {
            true
        };
        let entry = if let Some(input) = &queued {
            input.name == "C_START_SKILL"
                && input.event["continue"] != true
                && (self.callbacks.handles)(host, input.skill())?
        } else {
            false
        };
        let ordinary =
            if let Some(input) = queued.as_ref().filter(|_| !entry && view.remaining() <= 0.) {
                host.evaluate(|e| {
                    let request = Request {
                        by_grant: input.event["continue"] == true,
                        press: input.event["press"].as_bool(),
                        original: Some(input.skill()),
                    };
                    let plan = e.new_skill(input.skill(), request)?;
                    Ok(!plan.has("failed")
                        && e.can_cast_plan(&plan, request)?
                            .is_some_and(|result| result >= -2))
                })?
            } else {
                true
            };
        if let Some(input) = queued.as_ref().filter(|_| !ordinary) {
            // Keep a press that is only a moment early. One that cannot run in
            // time must not hold back the auto block.
            let left = {
                let guard = self.guard.lock().unwrap();
                guard.active.as_ref().map_or(0, |ticket| {
                    ticket.lock().unwrap().deadline.saturating_sub(view.now)
                })
            };
            if (self.callbacks.cooldown)(host, input.skill())? > left as f64 {
                self.drop_queued(host);
                return Ok(());
            }
        }
        let result = self
            .guard
            .lock()
            .unwrap()
            .poll(&view, supported, entry, ordinary);
        match result {
            Poll::Idle => {}
            Poll::Wait(wait) => self.schedule(host, wait)?,
            Poll::Cancelled { cancel_entry } => {
                self.prune(host);
                if cancel_entry {
                    (self.callbacks.cancel_entry)(host, dispatch)?;
                }
            }
            Poll::Replay {
                input,
                ticket,
                entry,
            } => {
                let handled = entry
                    && (self.callbacks.resume)(host, dispatch, input.clone(), ticket.clone())?;
                if !handled {
                    self.with_request(host, ticket.clone(), &input.name, &input.event, || {
                        host.send_ref(dispatch, &input.name, &input.event)?;
                        Ok(())
                    })?;
                    if entry && (self.callbacks.cooldown)(host, input.skill())? > 0. {
                        // It failed on its cooldown, nothing follows from it.
                        self.drop_queued(host);
                        return Ok(());
                    }
                }
                let wait = self
                    .guard
                    .lock()
                    .unwrap()
                    .after_replay(&ticket, &self.view(host)?);
                if let Some(wait) = wait {
                    self.schedule(host, wait)?;
                }
            }
        }
        Ok(())
    }
    fn drop_queued(&self, host: &Host) {
        self.guard.lock().unwrap().clear();
        self.prune(host);
    }
    pub fn clear(&self, host: &Host, dispatch: &mut Dispatch) -> Result<()> {
        self.guard.lock().unwrap().clear();
        host.cancel(self.timer.lock().unwrap().take());
        (self.callbacks.cancel_entry)(host, dispatch)
    }
    pub fn close(&self, host: &Host, dispatch: &mut Dispatch) -> Result<()> {
        self.guard.lock().unwrap().close();
        host.cancel(self.timer.lock().unwrap().take());
        (self.callbacks.cancel_entry)(host, dispatch)
    }
}
