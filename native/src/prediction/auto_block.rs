//! Lancer and Berserker packet-driven auto block, with source action ownership.
use super::host::{id, options, Host};
use anyhow::{Context, Result};
use serde_json::{json, Value};

pub(crate) fn skill_enabled(entry: &Value) -> bool {
    entry.get("enabled").map_or_else(|| crate::settings::truthy(entry), crate::settings::truthy)
}

pub(crate) fn set_skill_enabled(entry: &mut Value, enabled: bool) {
    // Rule objects also hold cooldown prerequisites. Keep them across toggles.
    if entry.is_object() {
        entry["enabled"] = json!(enabled);
    } else {
        *entry = json!(enabled);
    }
}
use std::{
    collections::BTreeSet,
    fmt::Write as _,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
};
use toolbox_core::{Dispatch, FieldValue};
struct KeyBuf {
    buf: [u8; 24],
    len: usize,
}
impl KeyBuf {
    fn new() -> Self {
        Self {
            buf: [0; 24],
            len: 0,
        }
    }
    fn as_str(&self) -> &str {
        std::str::from_utf8(&self.buf[..self.len]).unwrap()
    }
}
impl std::fmt::Write for KeyBuf {
    fn write_str(&mut self, s: &str) -> std::fmt::Result {
        let b = s.as_bytes();
        self.buf[self.len..self.len + b.len()].copy_from_slice(b);
        self.len += b.len();
        Ok(())
    }
}
pub enum Kind {
    Lancer {
        suppress: Arc<dyn Fn(&Value) -> Result<bool> + Send + Sync>,
        activated: Arc<dyn Fn(u32) -> Result<()> + Send + Sync>,
    },
    Berserker,
}
#[derive(Clone)]
pub struct Tap {
    packet: Value,
    source: u32,
    action: Option<u32>,
    released: bool,
    cancelled: bool,
}
pub type Ticket = Arc<Mutex<Tap>>;
#[derive(Default)]
struct State {
    timers: BTreeSet<u64>,
    pending: BTreeSet<u32>,
    tap: Option<Ticket>,
    issuing: Option<Ticket>,
    closed: bool,
}
pub struct AutoBlock {
    kind: Kind,
    state: Mutex<State>,
    has_tap: AtomicBool,
    has_pending: AtomicBool,
    is_issuing: AtomicBool,
}
struct IssuingGuard<'a>(&'a AutoBlock, Option<Ticket>);
impl Drop for IssuingGuard<'_> {
    fn drop(&mut self) {
        let mut guard = self.0.state.lock().unwrap();
        guard.issuing = self.1.take();
        self.0
            .is_issuing
            .store(guard.issuing.is_some(), Ordering::Release);
    }
}
impl AutoBlock {
    fn job(&self) -> u32 {
        match self.kind {
            Kind::Lancer { .. } => 1,
            Kind::Berserker => 3,
        }
    }
    fn key(&self) -> &'static str {
        match self.kind {
            Kind::Lancer { .. } => "lancer_auto_block",
            Kind::Berserker => "zerk_auto_block",
        }
    }
    pub fn install(host: &Host, dispatch: &mut Dispatch, kind: Kind) -> Result<Arc<Self>> {
        let actor = Arc::new(Self {
            kind,
            state: Mutex::new(State::default()),
            has_tap: AtomicBool::new(false),
            has_pending: AtomicBool::new(false),
            is_issuing: AtomicBool::new(false),
        });
        host.kernel.settings.mutate(|settings|{
            let key=actor.key();if !settings.get(key).is_some_and(crate::settings::truthy) || !crate::settings::truthy(&settings[key]["skills"]){
                settings[key]=if actor.job()==1{json!({"enabled":true,"skills":{"18-1":{"needsCooldown":[3,13,21]},"13":{"needsCooldown":[21,25]},"21":{"needsCooldown":[13,25]},"4":true,"12":true,"3":true,"25":{"needsCooldown":[28]},"28":true,"10":{"needsCooldown":[13,21]},"7":true,"17":true,"30":true,"9":true,"23":true,"24":true,"27":true,"1":true,"8":{"needsCooldown":[13]}}})}
                else{json!({"enabled":true,"skills":{"1-0":true,"4":true,"6":true,"15-10":true,"15-11":true,"15-12":true,"15-13":true,"15-14":true,"18":true,"24-0":true,"24-10":true,"24-11":true,"24-12":true,"24-13":true,"26":true,"31-1":true,"37":true}})};
            }
            if actor.job()==3{if settings[key]["skills"].get("37").is_none(){settings[key]["skills"]["37"]=json!(true);}if settings[key].get("enabled").is_none(){settings[key]["enabled"]=json!(true);}}
        });
        let job = actor.job();
        let state = actor.clone();
        let st_layout = host.flat_layout(dispatch, "S_ACTION_STAGE")?;
        let f_st_gid = st_layout.as_deref().and_then(|l| l.field("gameId"));
        let f_st_id = st_layout.as_deref().and_then(|l| l.field("id"));
        let f_st_skill = st_layout.as_deref().and_then(|l| l.field("skill"));
        let f_st_stage = st_layout.as_deref().and_then(|l| l.field("stage"));
        host.hook_lazy_ro(
            dispatch,
            "S_ACTION_STAGE",
            options(100., Some(true), Some(false)),
            move |host, dispatch, view, _| {
                if host.kernel.library.job() != job {
                    return Ok(None);
                }
                if let Some(r) = view.flat() {
                    if !f_st_gid
                        .and_then(|f| r.read_u64(f))
                        .is_some_and(|g| host.kernel.library.is_me(g))
                    {
                        return Ok(None);
                    }
                    let action_id = f_st_id.and_then(|f| r.read_u32(f)).unwrap_or(0);
                    let skill = f_st_skill
                        .and_then(|f| r.read_skill(f).map(|s| s.id).or_else(|| r.read_u32(f)))
                        .unwrap_or(0);
                    let stage_num = f_st_stage.and_then(|f| r.read_u32(f)).unwrap_or(0);
                    state.stage_fast(host, dispatch, action_id, skill, stage_num, |dispatch| {
                        let ver = view.version();
                        let fields = view.parsed(dispatch)?;
                        Ok(crate::game_model::shared_packet(dispatch, ver, fields))
                    })?;
                    return Ok(None);
                }
                let ver = view.version();
                let fields = view.parsed(dispatch)?;
                let event = crate::game_model::shared_packet(dispatch, ver, fields);
                state.stage(host, dispatch, &event)?;
                Ok(None)
            },
        )?;
        for name in [
            "C_START_SKILL",
            "C_PRESS_SKILL",
            "C_START_TARGETED_SKILL",
            "C_START_COMBO_INSTANT_SKILL",
            "C_START_INSTANCE_SKILL",
            "C_START_INSTANCE_SKILL_EX",
            "C_CANCEL_SKILL",
        ] {
            let state = actor.clone();
            let layout = host.flat_layout(dispatch, name)?;
            let f_skill = layout.as_deref().and_then(|l| l.field("skill"));
            let f_press = layout.as_deref().and_then(|l| l.field("press"));
            let f_cont = layout.as_deref().and_then(|l| l.field("continue"));
            host.hook_lazy_ro(
                dispatch,
                name,
                options(-25., None, Some(false)),
                move |host, dispatch, view, fake| {
                    if host.kernel.library.job() != job
                        || state.is_issuing.load(Ordering::Acquire)
                    {
                        return Ok(None);
                    }
                    let (skill, press_opt, cont) = if name == "C_CANCEL_SKILL" {
                        let ver = view.version();
                        let fields = view.parsed(dispatch)?;
                        let event = crate::game_model::shared_packet(dispatch, ver, fields);
                        if !super::lancer_entry::valid_cancel(host, &event)? {
                            return Ok(None);
                        }
                        if state.job() == 3 {
                            state.cancel(host);
                        }
                        (
                            id(&event["skill"]),
                            event["press"].as_bool(),
                            event["continue"] == true,
                        )
                    } else if let Some(r) = view.flat() {
                        let skill = f_skill
                            .and_then(|f| r.read_skill(f).map(|s| s.id).or_else(|| r.read_u32(f)))
                            .unwrap_or(0);
                        let press_opt = f_press.and_then(|f| r.read_bool(f));
                        let cont = f_cont.and_then(|f| r.read_bool(f)).unwrap_or(false);
                        (skill, press_opt, cont)
                    } else {
                        let fields = view.parsed(dispatch)?;
                        let skill = match fields.get("skill") {
                            Some(FieldValue::SkillId(s) | FieldValue::SkillId32(s)) => s.id,
                            Some(v) => v.as_u64().unwrap_or(0) as u32,
                            None => 0,
                        };
                        let press_opt = match fields.get("press") {
                            Some(FieldValue::Bool(b)) => Some(*b),
                            _ => None,
                        };
                        let cont = matches!(fields.get("continue"), Some(FieldValue::Bool(true)));
                        (skill, press_opt, cont)
                    };
                    let guard_skill = name == "C_PRESS_SKILL" && skill / 10000 == 2;
                    let held = !fake && guard_skill && press_opt == Some(true);
                    if held {
                        // A pending automatic tap must never release a manual hold.
                        state.cancel(host);
                    }
                    if state.job() == 3 && !fake {
                        let action = host.kernel.core.action_snap();
                        if action.in_action
                            && name == "C_START_SKILL"
                            && !cont
                            && skill / 10000 == 4
                            && action.last_stage_skill / 10000 == 4
                        {
                            // A repeated Flatten key does not replace its own
                            // already-started animation or pending guard.
                            return Ok(None);
                        }
                        state.cancel(host);
                    }
                    if !state.has_tap.load(Ordering::Acquire) {
                        return Ok(None);
                    }
                    if guard_skill {
                        if !fake && press_opt == Some(false) {
                            let mut guard = state.state.lock().unwrap();
                            if let Some(tap) = guard.tap.take() {
                                tap.lock().unwrap().cancelled = true;
                            }
                            state.has_tap.store(false, Ordering::Release);
                            return Ok(None);
                        }
                        if fake {
                            let mut guard = state.state.lock().unwrap();
                            if guard
                                .tap
                                .as_ref()
                                .is_some_and(|record| record.lock().unwrap().action.is_none())
                            {
                                if let Some(tap) = guard.tap.take() {
                                    tap.lock().unwrap().cancelled = true;
                                }
                                state.has_tap.store(false, Ordering::Release);
                            }
                            return Ok(None);
                        }
                    }
                    let pending_unstarted = !held
                        && name != "C_CANCEL_SKILL"
                        && state
                            .state
                            .lock()
                            .unwrap()
                            .tap
                            .as_ref()
                            .is_some_and(|record| record.lock().unwrap().action.is_none());
                    let can_interrupt = if pending_unstarted {
                        let req = super::skills::evaluate::Request {
                            by_grant: cont,
                            press: press_opt,
                            original: Some(skill),
                        };
                        host.evaluate(|e| Ok(!e.new_skill(skill, req)?.has("failed")))?
                    } else {
                        true
                    };
                    let mut flush = None;
                    {
                        let action = host.kernel.core.action_snap();
                        let mut guard = state.state.lock().unwrap();
                        let same_source_retry = fake
                            && action.in_action
                            && skill / 10000 == action.last_stage_skill / 10000
                            && guard
                                .tap
                                .as_ref()
                                .is_some_and(|r| r.lock().unwrap().source == action.last_stage_id);
                        let should_cancel = if held {
                            guard.tap.is_some()
                        } else {
                            !same_source_retry
                                && can_interrupt
                                && guard
                                    .tap
                                    .as_ref()
                                    .is_some_and(|record| record.lock().unwrap().action.is_none())
                        };
                        if should_cancel {
                            if let Some(tap) = guard.tap.take() {
                                tap.lock().unwrap().cancelled = true;
                            }
                            state.has_tap.store(false, Ordering::Release);
                        } else if name != "C_CANCEL_SKILL"
                            && !guard_skill
                            && !host
                                .kernel
                                .tables
                                .typed(skill)
                                .is_some_and(|t| t.only_after_defence_success || t.is_notimeline)
                        {
                            if let Some(tap) = guard.tap.clone() {
                                let mut record = tap.lock().unwrap();
                                if !record.cancelled
                                    && !record.released
                                    && action.in_action
                                    && Some(action.last_stage_id) == record.action
                                {
                                    record.released = true;
                                    flush = Some(tap.clone());
                                }
                            }
                        }
                    }
                    if let Some(tap) = flush {
                        // Queue the pending auto-block release ahead of this follow-up skill
                        // so the next cast cannot execute first and strand block on the server.
                        state.send_tap(host, dispatch, tap, false)?;
                    }
                    Ok(None)
                },
            )?;
        }
        let state = actor.clone();
        let ae_layout = host.flat_layout(dispatch, "S_ACTION_END")?;
        let f_ae_gid = ae_layout.as_deref().and_then(|l| l.field("gameId"));
        let f_ae_id = ae_layout.as_deref().and_then(|l| l.field("id"));
        host.hook_lazy_ro(
            dispatch,
            "S_ACTION_END",
            options(100., None, Some(false)),
            move |host, dispatch, view, _| {
                if host.kernel.library.job() != job
                    || (!state.has_tap.load(Ordering::Acquire)
                        && !state.has_pending.load(Ordering::Acquire))
                {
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
                if state.has_tap.load(Ordering::Acquire) {
                    let mut guard = state.state.lock().unwrap();
                    if guard
                        .tap
                        .as_ref()
                        .is_some_and(|t| t.lock().unwrap().action == Some(end_id))
                    {
                        guard.tap = None;
                        state.has_tap.store(false, Ordering::Release);
                    }
                }
                if state.has_pending.load(Ordering::Acquire)
                    && state.state.lock().unwrap().pending.contains(&end_id)
                {
                    state.cancel(host);
                }
                Ok(None)
            },
        )?;
        let state = actor.clone();
        host.reset_hooks(dispatch, move |host, _| {
            state.cancel(host);
            Ok(())
        })?;
        let state = actor.clone();
        host.hook_ro_for_job(
            dispatch,
            job,
            "S_CREATURE_LIFE",
            options(100., None, Some(false)),
            move |host, _, event, _| {
                if host.me(event, "gameId") && event["alive"] == false {
                    state.cancel(host);
                }
                Ok(None)
            },
        )?;
        for name in if actor.job() == 1 {
            vec!["lancerblock"]
        } else {
            vec!["zerkblock", "zerk ab"]
        } {
            let state = Arc::downgrade(&actor);
            let weak = host.downgrade();
            host.kernel.commands.add(
                name,
                Arc::new(move |dispatch, args| {
                    let host = weak.upgrade()?;
                    let actor = state.upgrade().context("Auto block is closed")?;
                    if actor.job() == 3 {
                        actor.cancel(&host);
                    }
                    let skill = args
                        .first()
                        .map(String::as_str)
                        .filter(|arg| !arg.is_empty());
                    let mut message = String::new();
                    let mut cancel = false;
                    host.kernel.settings.mutate(|settings| {
                        let config = &mut settings[actor.key()];
                        if name == "zerk ab" {
                            config["enabled"] = json!(!crate::settings::truthy(&config["enabled"]));
                            message = format!(
                                "Zerk Auto Block: {}",
                                if crate::settings::truthy(&config["enabled"]) {
                                    "ON"
                                } else {
                                    "OFF"
                                }
                            );
                        } else if let Some(skill) = skill {
                            if config["skills"].get(skill).is_none() {
                                message = format!("Unknown skill: {skill}");
                            } else {
                                let entry = &mut config["skills"][skill];
                                let enabled = !skill_enabled(entry);
                                set_skill_enabled(entry, enabled);
                                message = format!(
                                    "Auto blocking for {skill} has been turned {}",
                                    if enabled { "on" } else { "off" }
                                );
                            }
                        } else {
                            let enabled = !crate::settings::truthy(&config["enabled"]);
                            config["enabled"] = json!(enabled);
                            cancel = !enabled;
                            message = format!(
                                "Auto block has been turned {}",
                                if enabled { "on" } else { "off" }
                            );
                        }
                    });
                    if cancel {
                        actor.cancel(&host);
                    }
                    host.kernel.commands.message(dispatch, &message)
                }),
            );
        }
        Ok(actor)
    }
    pub fn capture(&self, event: &Value) -> Option<Ticket> {
        if self.is_issuing.load(Ordering::Acquire) && id(&event["skill"]) / 10000 == 2 {
            self.state.lock().unwrap().issuing.clone()
        } else {
            None
        }
    }
    pub fn capture_skill(&self, skill: u32) -> Option<Ticket> {
        if self.is_issuing.load(Ordering::Acquire) && skill / 10000 == 2 {
            self.state.lock().unwrap().issuing.clone()
        } else {
            None
        }
    }
    pub fn owns_action(&self, action_id: u32) -> bool {
        if !self.has_tap.load(Ordering::Acquire) {
            return false;
        }
        self.state.lock().unwrap().tap.as_ref().is_some_and(|tap| {
            let record = tap.lock().unwrap();
            !record.cancelled && record.action == Some(action_id)
        })
    }
    pub fn mark_released(&self, ticket: Option<&Ticket>) {
        let Some(ticket) = ticket else {
            return;
        };
        {
            let mut record = ticket.lock().unwrap();
            record.released = true;
            record.cancelled = true;
        }
        let mut state = self.state.lock().unwrap();
        if state
            .tap
            .as_ref()
            .is_some_and(|current| Arc::ptr_eq(current, ticket))
        {
            state.tap = None;
            self.has_tap.store(false, Ordering::Release);
        }
    }
    pub fn stale(&self, host: &Host, ticket: Option<&Ticket>, press: bool) -> Result<bool> {
        let Some(ticket) = ticket else {
            return Ok(false);
        };
        let record = ticket.lock().unwrap().clone();
        if record.cancelled || !host.kernel.library.alive() || host.kernel.library.job() != self.job() {
            return Ok(true);
        }
        let action = host.kernel.core.action_snap();
        if !action.in_action {
            return Ok(true);
        }
        Ok(if press {
            if action.last_stage_id != record.source
                || !self.can_tap_skill(host, action.last_stage_skill, || {
                    Ok(action.last_stage_value())
                })?
            {
                return Ok(true);
            }
            !self
                .state
                .lock()
                .unwrap()
                .tap
                .as_ref()
                .is_some_and(|current| Arc::ptr_eq(current, ticket))
        } else {
            Some(action.last_stage_id) != record.action
        })
    }
    // An entry/real input can take ownership between stage zero, the rear
    // cancel timer and the deferred press. Recheck at both boundaries.
    fn can_tap_skill<'a>(
        &self,
        host: &Host,
        skill: u32,
        stage: impl FnOnce() -> Result<&'a Value>,
    ) -> Result<bool> {
        if !host.enabled(Some(skill))? {
            return Ok(false);
        }
        let settings = host.kernel.settings.shared();
        let config = &settings[self.key()];
        let skills = &config["skills"];
        if !crate::settings::truthy(&config["enabled"]) {
            return Ok(false);
        }
        let base = skill / 10000;
        let mut sub_key = KeyBuf::new();
        let _ = write!(sub_key, "{base}-{}", skill % 100);
        let sub = skills.get(sub_key.as_str());
        let target = if let Some(s) = sub {
            s
        } else {
            let mut base_key = KeyBuf::new();
            let _ = write!(base_key, "{base}");
            skills.get(base_key.as_str()).unwrap_or(&Value::Null)
        };
        let Kind::Lancer { suppress, .. } = &self.kind else {
            return Ok(skill_enabled(target)
                && host.enabled(Some(20230))?
                && host.kernel.can_cast()
                && !host.kernel.effects.has_abnormality(401701, false)
                && (base != 15 || host.kernel.core.is_on_cooldown(18, None)?)
                && (base != 37 || !host.kernel.effects.has_abnormality(401705, false)));
        };
        Ok(skill_enabled(target)
            && target["needsCooldown"].as_array().is_none_or(|list| {
                list.iter()
                    .all(|s| host.kernel.core.is_on_cooldown_base(id(s)))
            })
            && host.enabled(Some(20200))?
            && host.kernel.can_cast()
            && !suppress(stage()?)?)
    }
    pub fn pending(&self, id: u32) -> bool {
        self.has_pending.load(Ordering::Acquire)
            && self.state.lock().unwrap().pending.contains(&id)
    }
    pub fn cancel(&self, host: &Host) {
        if !self.has_pending.load(Ordering::Acquire) && !self.has_tap.load(Ordering::Acquire) {
            return;
        }
        let timers = {
            let mut state = self.state.lock().unwrap();
            state.pending.clear();
            self.has_pending.store(false, Ordering::Release);
            if state
                .tap
                .as_ref()
                .is_some_and(|tap| tap.lock().unwrap().action.is_none())
            {
                if let Some(tap) = state.tap.take() {
                    tap.lock().unwrap().cancelled = true;
                }
                self.has_tap.store(false, Ordering::Release);
            }
            std::mem::take(&mut state.timers)
        };
        for timer in timers {
            host.cancel(Some(timer));
        }
    }
    fn later(
        self: &Arc<Self>,
        host: &Host,
        delay: f64,
        callback: impl Fn(&Arc<Self>, &Host, &mut Dispatch) -> Result<()> + Send + Sync + 'static,
    ) -> Result<()> {
        let actor = self.clone();
        let id = Arc::new(Mutex::new(None));
        let issued = id.clone();
        let timer = host.timer(delay, move |host, dispatch| {
            if let Some(id) = *issued.lock().unwrap() {
                actor.state.lock().unwrap().timers.remove(&id);
            }
            if actor.state.lock().unwrap().closed {
                return Ok(());
            }
            callback(&actor, host, dispatch)
        })?;
        *id.lock().unwrap() = Some(timer);
        self.state.lock().unwrap().timers.insert(timer);
        Ok(())
    }
    pub fn with_issuing<R>(&self, ticket: Option<&Ticket>, f: impl FnOnce() -> R) -> R {
        let Some(ticket) = ticket else {
            return f();
        };
        let previous = self.state.lock().unwrap().issuing.replace(ticket.clone());
        self.is_issuing.store(true, Ordering::Release);
        let _guard = IssuingGuard(self, previous);
        f()
    }
    fn send_tap(
        &self,
        host: &Host,
        dispatch: &mut Dispatch,
        ticket: Ticket,
        press: bool,
    ) -> Result<()> {
        let mut packet = ticket.lock().unwrap().packet.clone();
        packet["press"] = json!(press);
        self.with_issuing(Some(&ticket), || {
            host.send(dispatch, "C_PRESS_SKILL", packet)
        })?;
        Ok(())
    }
    fn wait_ms(&self, host: &Host, skill: u32, speed: f64) -> Option<f64> {
        let typed = host.kernel.tables.typed(skill)?;
        let rear = typed.cancels.rear_start;
        if rear == -1.
            || self.job() == 3 && typed.is_moving_charge
            || !(speed > 0.)
            || !speed.is_finite()
        {
            return None;
        }
        let last = typed.last_hit.unwrap_or(0.);
        Some((rear / speed + 10.).max(last / speed + 10.))
    }
    fn fire_tap(&self, host: &Host, dispatch: &mut Dispatch, action_id: u32) -> Result<()> {
        {
            let mut state = self.state.lock().unwrap();
            if !state.pending.remove(&action_id) {
                return Ok(());
            }
            if state.pending.is_empty() {
                self.has_pending.store(false, Ordering::Release);
            }
        }
        let action = host.kernel.core.action_snap();
        if host.kernel.library.job() != self.job()
            || !host.kernel.library.alive()
            || !action.in_action
            || action.last_stage_id != action_id
            || !self.can_tap_skill(host, action.last_stage_skill, || {
                Ok(action.last_stage_value())
            })?
        {
            return Ok(());
        }
        let guard = if self.job() == 3 { 20230 } else { 20200 };
        let (pos_loc, pos_w) = host.kernel.core.position_loc_w();
        let loc_v = if pos_loc.x.is_finite() && pos_loc.y.is_finite() && pos_loc.z.is_finite() {
            Some(pos_loc)
        } else {
            action
                .last_stage_loc
                .filter(|v| v.x.is_finite() && v.y.is_finite() && v.z.is_finite())
        };
        let loc = match loc_v {
            Some(v) => json!({"x": v.x, "y": v.y, "z": v.z}),
            None => json!({"x": pos_loc.x, "y": pos_loc.y, "z": pos_loc.z}),
        };
        let w = if pos_w.is_finite() {
            json!(pos_w)
        } else if action.last_stage_w.is_finite() {
            json!(action.last_stage_w)
        } else {
            json!(pos_w)
        };
        let record = Arc::new(Mutex::new(Tap {
            packet: json!({"skill":guard,"press":true,"loc":loc,"w":w}),
            source: action_id,
            action: None,
            released: false,
            cancelled: false,
        }));
        {
            let mut state = self.state.lock().unwrap();
            if let Some(old) = state.tap.replace(record.clone()) {
                old.lock().unwrap().cancelled = true;
            }
            self.has_tap.store(true, Ordering::Release);
        }
        self.send_tap(host, dispatch, record, true)?;
        if let Kind::Lancer { activated, .. } = &self.kind {
            activated(action_id)?;
        }
        Ok(())
    }
    fn schedule_tap(self: &Arc<Self>, host: &Host, action_id: u32, wait: f64) -> Result<()> {
        if wait > 0. {
            self.later(host, wait, move |actor, host, _| {
                if !actor.pending(action_id) {
                    return Ok(());
                }
                actor.later(host, host.kernel.ping.values().1, move |actor, host, dispatch| {
                    actor.fire_tap(host, dispatch, action_id)
                })
            })
        } else {
            let jitter = host.kernel.ping.values().1;
            let delay = if jitter.is_finite() {
                (jitter + wait).max(0.)
            } else {
                0.
            };
            self.later(host, delay, move |actor, host, dispatch| {
                actor.fire_tap(host, dispatch, action_id)
            })
        }
    }
    pub fn resync(self: &Arc<Self>, host: &Host, action_id: u32) -> Result<()> {
        let action = host.kernel.core.action_snap();
        if !action.in_action
            || action.last_stage_id != action_id
            || !action.last_stage_time.is_finite()
        {
            return Ok(());
        }
        let Some(total) = self.wait_ms(host, action.last_stage_skill, action.speed_real) else {
            return Ok(());
        };
        let timers = {
            let mut state = self.state.lock().unwrap();
            if state.closed || !state.pending.contains(&action_id) {
                return Ok(());
            }
            std::mem::take(&mut state.timers)
        };
        for timer in timers {
            host.cancel(Some(timer));
        }
        let remaining = action.last_stage_time + total - host.now() as f64;
        self.schedule_tap(host, action_id, remaining)
    }
    fn stage(self: &Arc<Self>, host: &Host, dispatch: &mut Dispatch, event: &Value) -> Result<()> {
        if !host.me(event, "gameId") {
            return Ok(());
        }
        let action_id = id(&event["id"]);
        let skill = id(&event["skill"]);
        let stage_num = id(&event["stage"]);
        self.stage_fast(host, dispatch, action_id, skill, stage_num, |_| {
            Ok(Arc::new(event.clone()))
        })
    }
    fn stage_fast(
        self: &Arc<Self>,
        host: &Host,
        dispatch: &mut Dispatch,
        action_id: u32,
        skill: u32,
        stage_num: u32,
        materialize: impl FnOnce(&mut Dispatch) -> Result<Arc<Value>>,
    ) -> Result<()> {
        if stage_num == 0 && self.has_tap.load(Ordering::Acquire) {
            let tap = self.state.lock().unwrap().tap.clone();
            if let Some(tap) = tap {
                let record = tap.lock().unwrap().clone();
                if skill / 10000 == 2 && record.action.is_none() {
                    tap.lock().unwrap().action = Some(action_id);
                    if self.job() == 3 {
                        // Only an actual Axe Block stage can own its release.
                        // Keep ownership until the release runs, so a physical
                        // hold can still cancel it during PR's input delay.
                        tap.lock().unwrap().released = true;
                        self.send_tap(host, dispatch, tap, false)?;
                        return Ok(());
                    }
                    let actor = self.clone();
                    host.timer(1., move |host, dispatch| {
                        if actor.state.lock().unwrap().closed {
                            return Ok(());
                        }
                        let (send, clear) = {
                            let mut record = tap.lock().unwrap();
                            let action = host.kernel.core.action_snap();
                            let active =
                                action.in_action && Some(action.last_stage_id) == record.action;
                            if !record.cancelled && !record.released && active {
                                record.released = true;
                                (true, false)
                            } else {
                                (false, record.cancelled || !active)
                            }
                        };
                        if send {
                            actor.send_tap(host, dispatch, tap.clone(), false)?;
                        } else if clear {
                            let mut state = actor.state.lock().unwrap();
                            if state
                                .tap
                                .as_ref()
                                .is_some_and(|current| Arc::ptr_eq(current, &tap))
                            {
                                state.tap = None;
                                actor.has_tap.store(false, Ordering::Release);
                            }
                        }
                        Ok(())
                    })?;
                    return Ok(());
                }
                if action_id != record.source && Some(action_id) != record.action {
                    tap.lock().unwrap().cancelled = true;
                    self.state.lock().unwrap().tap = None;
                    self.has_tap.store(false, Ordering::Release);
                }
            }
        }
        if self.has_pending.load(Ordering::Acquire) {
            let cancel = {
                let state = self.state.lock().unwrap();
                !state.pending.is_empty() && !state.pending.contains(&action_id)
            };
            if cancel {
                self.cancel(host);
            }
        }
        if stage_num != 0 {
            return Ok(());
        }
        let mut materialized: Option<Arc<Value>> = None;
        if host.kernel.library.job() != self.job()
            || !host.kernel.library.alive()
            || self.pending(action_id)
            || !self.can_tap_skill(host, skill, || {
                let v = materialize(dispatch)?;
                Ok(materialized.insert(v))
            })?
        {
            return Ok(());
        }
        let speed = host.kernel.core.action_snap().speed_real;
        let Some(wait) = self.wait_ms(host, skill, speed) else {
            return Ok(());
        };
        {
            let mut state = self.state.lock().unwrap();
            state.pending.insert(action_id);
            self.has_pending.store(true, Ordering::Release);
        }
        self.schedule_tap(host, action_id, wait)?;
        Ok(())
    }
    pub fn close(&self, host: &Host) {
        self.cancel(host);
        let mut state = self.state.lock().unwrap();
        state.closed = true;
        if let Some(tap) = state.tap.take() {
            tap.lock().unwrap().cancelled = true;
        }
        self.has_tap.store(false, Ordering::Release);
        self.has_pending.store(false, Ordering::Release);
        self.is_issuing.store(false, Ordering::Release);
        for name in if self.job() == 1 {
            vec!["lancerblock"]
        } else {
            vec!["zerkblock", "zerk ab"]
        } {
            host.kernel.commands.remove(name);
        }
    }
}
