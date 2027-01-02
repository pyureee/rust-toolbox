//! Compiled skill request queue and animation/retry actor. Its helper graph
//! must be complete before hooks can be installed.
use super::{
    berserker_charge::Charge,
    history::History,
    host::{flat_skill, id, number as n, options, Host},
    lancer_hits::{Input, Mark},
    lancer_prediction::{Prediction, Stage},
    skills::{evaluate::Request, resolve::Plan},
    sorcerer_arcane_pulse::{self, Guard as SorcArcanePulse, Phase as SorcApPhase},
};
use anyhow::{Context, Result};
use serde_json::{json, Value};
use std::collections::VecDeque;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc, Mutex, OnceLock,
};
use toolbox_core::{FieldValue, FlatField, SkillId, Vec3};
use toolbox_plugin::{Dispatch, PacketView};
mod heart;
mod lancer;
mod replies;
pub struct Helpers {
    pub hits: Arc<super::lancer_hits::Actor>,
    pub qa: Arc<super::ninja_live::QuickAttack>,
    pub retry: Arc<super::ninja_live::Retry>,
    pub transitions: Arc<super::ninja_transitions::Transitions>,
    pub flatten: Arc<super::flatten::Flatten>,
    pub boomerang: Arc<super::boomerang::Guard>,
    pub lancer: Arc<super::lancer_entry::Entry>,
    pub zerk: Arc<super::entry::Entry>,
    pub lancer_auto: Arc<super::auto_block::AutoBlock>,
    pub zerk_auto: Arc<super::auto_block::AutoBlock>,
    pub log: Arc<super::log::Log>,
}
#[derive(Clone)]
pub struct CastRequest {
    pub input: Input,
    pub mark: Option<Mark>,
    pub zerk: Option<super::entry::Ticket>,
    pub lancer_block: Option<super::lancer_entry::BlockTicket>,
    pub lancer_entry: Option<super::lancer_entry::StartTicket>,
    pub guard_release: Option<u32>,
    pub chain_source: Option<u32>,
    pub charge_source: Option<u32>,
    pub release_owner: Option<u32>,
    pub sorc_pending: Option<u64>,
    pub sorc_release_owner: Option<u32>,
    pub auto: Option<super::auto_block::Ticket>,
    pub flatten: Option<u64>,
}
#[derive(Clone)]
struct Queued {
    key: u64,
    request: CastRequest,
    owner: u32,
    started: u64,
}
#[derive(Clone)]
struct Sample {
    delay: f64,
    jitter: f64,
    excess: Option<f64>,
}
#[derive(Clone, Copy)]
struct NinjaReconciledStage {
    game_id: u64,
    skill: u32,
    server_id: u32,
    local_id: u32,
    forwarded: bool,
}

#[derive(Clone, Copy)]
struct UnpredictedLeaves {
    game_id: u64,
    deadline: u64,
    last_stage_id: u32,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum EarlyLeavesPhase {
    Held,
    Relayed,
}

#[derive(Clone)]
struct EarlyLeaves {
    key: u64,
    game_id: u64,
    owner_local_id: u32,
    owner_server_id: Option<u32>,
    owner_skill: u32,
    request: CastRequest,
    deadline: u64,
    phase: EarlyLeavesPhase,
    pair_time: Option<f64>,
}

#[derive(Clone)]
struct GeneratedGuard {
    action: u32,
    packet: Value,
    auto: Option<super::auto_block::Ticket>,
    divine: bool,
    end_type: i32,
}

#[derive(Clone)]
struct SlayerOhs {
    local_id: u32,
    skill: u32,
    input: Input,
    previous_server_id: u32,
    needs_conversion: bool,
    convert_sent: bool,
    confirmed_server_id: Option<u32>,
    rescued_server_id: Option<u32>,
}

struct State {
    generation: u64,
    predictions: Prediction,
    lancer: lancer::Lancer,
    charge: Option<Charge>,
    held_charge: Option<replies::HeldCharge>,
    sorc_ap: Option<SorcArcanePulse>,
    slayer_ohs: Option<SlayerOhs>,
    slayer_ohs_convert_timer: Option<u64>,
    slayer_ohs_rescue_timer: Option<u64>,
    last_slayer_ohs_input: Option<(u64, Input)>,
    last_rescued_slow_ohs_server_id: Option<u32>,
    ninja_reconciled_stages: VecDeque<NinjaReconciledStage>,
    unpredicted_leaves: Option<UnpredictedLeaves>,
    early_leaves: Option<EarlyLeaves>,
    early_leaves_timer: Option<u64>,
    harmony_begin: Option<f64>,
    harmony_game_id: u64,
    rejected_leaves_pair: Option<f64>,
    first_throw: Option<Box<heart::FirstThrow>>,
    first_leaves_at: Option<(u32, u64)>,
    expected_skill: Option<u32>,
    expected_end: Option<i32>,
    arrived: f64,
    estimate: f64,
    count: u32,
    // Identical wire fields can represent an automatic press or a manual one.
    signature: Option<(Value, bool)>,
    generated_guard: Option<GeneratedGuard>,
    animation: Option<u64>,
    end_location: Option<Value>,
    connect_until: f64,
    grant_until: f64,
    skip_adjust: bool,
    increment: bool,
    deferred: Option<CastRequest>,
    queued: Option<Queued>,
    next: u64,
    samples: History<Sample>,
}
pub struct Emulator {
    pub host: Host,
    helpers: OnceLock<Helpers>,
    state: Mutex<State>,
    sending: AtomicBool,
    closed: AtomicBool,
    has_deferred: AtomicBool,
    has_queued: AtomicBool,
    has_early_leaves: AtomicBool,
    has_guard: AtomicBool,
    has_owed: AtomicBool,
    has_sorc_ap: AtomicBool,
}
struct Sending<'a>(&'a AtomicBool, bool);
impl Drop for Sending<'_> {
    fn drop(&mut self) {
        self.0.store(self.1, Ordering::Release);
    }
}
/// Clears a `Phase::Pending { token }` Sorcerer Arcane Pulse guard if the
/// cast exits early (rejected, invalid, or disabled) before starting locally.
struct SorcPendingClaim<'a> {
    actor: &'a Emulator,
    token: Option<u64>,
}
impl<'a> SorcPendingClaim<'a> {
    fn new(actor: &'a Emulator, token: Option<u64>) -> Self {
        Self { actor, token }
    }
    fn disarm(&mut self) {
        self.token = None;
    }
}
impl Drop for SorcPendingClaim<'_> {
    fn drop(&mut self) {
        if let Some(token) = self.token {
            let mut state = self.actor.state.lock().unwrap();
            if state
                .sorc_ap
                .as_ref()
                .is_some_and(|g| g.matches_pending(token))
            {
                state.sorc_ap = None;
                self.actor.has_sorc_ap.store(false, Ordering::Release);
            }
        }
    }
}
/// The server gives the buffs of Windsong up to 35 ms after it starts, and it may only start on the
/// first repeat 20 ms later. The next skill must not stop it before that, or only the cooldown is left.
const WINDSONG_BUFF: f64 = 60.;
// Cyclone (including its granted spins) uses the original PR charge,
// deferred input and retry paths. Other Berserker skills retain ownership.
pub(super) fn tracks_replies(job: u32, skill: u32) -> bool {
    job == 1 || (job == 3 && skill / 10000 != 10)
}
fn request(event: &Value) -> Request {
    Request {
        by_grant: event["continue"] == true,
        press: event["press"].as_bool(),
        original: Some(id(&event["skill"])),
    }
}
fn end_type_for_current(action: &super::state::ActionState, default: i32) -> i32 {
    if action.last_stage_is_stun {
        25
    } else {
        default
    }
}
fn point(value: &Value) -> Vec3 {
    Vec3 {
        x: n(&value["x"]),
        y: n(&value["y"]),
        z: n(&value["z"]),
    }
}
fn signature(name: &str, event: &Value) -> Value {
    let mut value = json!({"name":name});
    value
        .as_object_mut()
        .unwrap()
        .extend(event.as_object().cloned().unwrap_or_default());
    for key in ["w", "loc", "dest"] {
        if value.get(key).is_some_and(crate::settings::truthy) {
            value.as_object_mut().unwrap().remove(key);
        }
    }
    value
}
fn is_harmony_shuriken(skill: u32) -> bool {
    [210112, 210113, 210116, 210118].contains(&skill)
}
fn same_harmony_shuriken_tier(a: u32, b: u32) -> bool {
    (matches!(a, 210112 | 210116) && matches!(b, 210112 | 210116))
        || (matches!(a, 210113 | 210118) && matches!(b, 210113 | 210118))
}
fn is_leaves_input(skill: u32) -> bool {
    [30800, 30830, 30840].contains(&skill)
}
impl Emulator {
    pub fn new(host: Host) -> Result<Arc<Self>> {
        Ok(Arc::new(Self {
            host,
            helpers: OnceLock::new(),
            state: Mutex::new(State {
                generation: 0,
                predictions: Prediction::default(),
                lancer: lancer::Lancer::default(),
                charge: None,
                held_charge: None,
                sorc_ap: None,
                slayer_ohs: None,
                slayer_ohs_convert_timer: None,
                slayer_ohs_rescue_timer: None,
                last_slayer_ohs_input: None,
                last_rescued_slow_ohs_server_id: None,
                ninja_reconciled_stages: VecDeque::new(),
                unpredicted_leaves: None,
                early_leaves: None,
                early_leaves_timer: None,
                harmony_begin: None,
                harmony_game_id: 0,
                rejected_leaves_pair: None,
                first_throw: None,
                first_leaves_at: None,
                expected_skill: None,
                expected_end: None,
                arrived: 0.,
                estimate: 0.,
                count: 0,
                signature: None,
                generated_guard: None,
                animation: None,
                end_location: None,
                connect_until: 0.,
                grant_until: 0.,
                skip_adjust: false,
                increment: false,
                deferred: None,
                queued: None,
                next: 0,
                samples: History::new(2000)?,
            }),
            sending: AtomicBool::new(false),
            closed: AtomicBool::new(false),
            has_deferred: AtomicBool::new(false),
            has_queued: AtomicBool::new(false),
            has_early_leaves: AtomicBool::new(false),
            has_guard: AtomicBool::new(false),
            has_owed: AtomicBool::new(false),
            has_sorc_ap: AtomicBool::new(false),
        }))
    }
    pub fn bind(&self, helpers: Helpers) -> Result<()> {
        self.helpers
            .set(helpers)
            .map_err(|_| anyhow::anyhow!("Prediction helpers already bound"))
    }
    fn helpers(&self) -> Result<&Helpers> {
        self.helpers
            .get()
            .context("Prediction helper graph is incomplete")
    }
    pub(super) fn helpers_for_graph(&self) -> Result<&Helpers> {
        self.helpers()
    }
    pub fn stop_animation(&self) {
        let timer = self.state.lock().unwrap().animation.take();
        self.host.cancel(timer);
    }
    fn timer_animation(
        self: &Arc<Self>,
        skill: u32,
        continuation: bool,
        stage: Option<u32>,
        delay: f64,
    ) -> Result<()> {
        self.stop_animation();
        let gen = self.state.lock().unwrap().generation;
        let actor = self.clone();
        let timer = self.host.timer(delay, move |_, dispatch| {
            if actor.state.lock().unwrap().generation != gen {
                return Ok(());
            }
            actor.advance(dispatch, skill, continuation, stage)
        })?;
        self.state.lock().unwrap().animation = Some(timer);
        Ok(())
    }
    pub fn advance(
        self: &Arc<Self>,
        dispatch: &mut Dispatch,
        skill: u32,
        continuation: bool,
        stage: Option<u32>,
    ) -> Result<()> {
        self.stop_animation();
        if self.closed.load(Ordering::Acquire) {
            return Ok(());
        }
        if continuation {
            let action = self.host.kernel.core.action_snap();
            if !action.has_last_stage
                || u64::from(action.last_stage_id) != self.host.kernel.tables.counter()
                || !action.in_action
            {
                return Ok(());
            }
            let typed = self.host.kernel.tables.typed(skill);
            let count = typed.as_ref().map(|t| t.stage_count).unwrap_or(0);
            let current = action.last_stage_stage;
            if count.saturating_sub(1) <= current as usize || !self.host.enabled(Some(skill))? {
                if count.saturating_sub(1) <= current as usize
                    && typed.as_ref().is_some_and(|data| data.is_moving_charge)
                {
                    return Ok(());
                }
                let kind = if typed.as_ref().is_some_and(|data| data.is_dash) {
                    39
                } else {
                    0
                };
                let location = self.state.lock().unwrap().end_location.take();
                self.state.lock().unwrap().expected_end = Some(kind);
                let end_skill = action.last_stage_skill;
                drop(action);
                return self.host.end(
                    dispatch,
                    end_skill,
                    kind,
                    location.as_ref().map(point),
                    location.is_some(),
                );
            }
            drop(action);
        }
        let core = self.host.kernel.core.clone();
        self.host.evaluate(|e| {
            e.send_stage_typed(
                dispatch,
                &self.host.kernel.packets,
                skill,
                continuation,
                stage,
                |effects| core.set_action_effects_typed(effects),
            )
        })?;
        self.state.lock().unwrap().end_location = None;
        let action = self.host.kernel.core.action_snap();
        let stage = action.last_stage_stage;
        let speed = action.speed_real;
        let length = self.host.animation_length(skill, stage as usize, speed)?;
        let length = self
            .helpers()?
            .qa
            .animation_length(&self.host, skill, stage, length, speed)?;
        if self.host.kernel.settings.flag("debug") {
            self.helpers()?.log.debug(
                &self.host,
                "EMULATION",
                vec![json!(format!(
                    "Length for skill: {skill}({stage}) is {length}"
                ))],
            );
        }
        if length != -1. {
            self.timer_animation(skill, true, None, length)?;
        }
        self.after_local_stage(dispatch, skill, continuation, &action)?;
        Ok(())
    }
    pub fn clear_sorc_arcane_pulse(&self) {
        if self.has_sorc_ap.swap(false, Ordering::AcqRel) {
            self.state.lock().unwrap().sorc_ap = None;
        }
    }
    fn set_sorc_ap(&self, state: &mut State, guard: Option<SorcArcanePulse>) {
        self.has_sorc_ap.store(guard.is_some(), Ordering::Release);
        state.sorc_ap = guard;
    }
    fn after_local_stage(
        self: &Arc<Self>,
        dispatch: &mut Dispatch,
        skill: u32,
        continuation: bool,
        action: &super::state::ActionState,
    ) -> Result<()> {
        if self.host.kernel.library.job() != sorcerer_arcane_pulse::SORCERER {
            return Ok(());
        }
        if !self.host.kernel.settings.sorc_arcane_pulse() {
            self.clear_sorc_arcane_pulse();
            return Ok(());
        }
        let Some(final_stage) = sorcerer_arcane_pulse::final_stage(&self.host, skill) else {
            self.clear_sorc_arcane_pulse();
            return Ok(());
        };
        if !action.in_action || action.in_special_action || action.last_stage_skill != skill {
            return Ok(());
        }
        let local_id = action.last_stage_id;
        let current_stage = action.last_stage_stage;
        let replay = {
            let mut state = self.state.lock().unwrap();
            // Instant-charge start (effect type 327): PR already scheduled its
            // own S_GRANT_SKILL timer at 25ms, so mark Releasing and drop any
            // queued release to prevent a duplicate grant.
            if !continuation && current_stage >= final_stage {
                self.set_sorc_ap(
                    &mut state,
                    Some(SorcArcanePulse {
                        skill,
                        phase: SorcApPhase::Releasing { local_id },
                        queued_release: None,
                    }),
                );
                None
            } else {
                match state.sorc_ap.as_mut() {
                    Some(g)
                        if matches!(g.phase, SorcApPhase::Pending { .. }) && g.skill == skill =>
                    {
                        g.phase = SorcApPhase::Charging {
                            local_id,
                            stage: current_stage,
                            final_stage,
                            previous_server: action.server_stage_id,
                            server_confirmed: false,
                        };
                    }
                    Some(g)
                        if matches!(g.phase, SorcApPhase::Charging { local_id: id, .. } if id == local_id) =>
                    {
                        if let SorcApPhase::Charging {
                            stage,
                            final_stage: fs,
                            ..
                        } = &mut g.phase
                        {
                            *stage = current_stage;
                            *fs = final_stage;
                        }
                    }
                    Some(g)
                        if matches!(g.phase, SorcApPhase::Releasing { local_id: id } if id == local_id) =>
                    {}
                    _ => {
                        self.set_sorc_ap(
                            &mut state,
                            Some(SorcArcanePulse::charging(
                                skill,
                                local_id,
                                current_stage,
                                final_stage,
                                action.server_stage_id,
                                false,
                            )),
                        );
                    }
                }
                if let Some(g) = state.sorc_ap.as_mut() {
                    if matches!(g.phase, SorcApPhase::Charging { local_id: id, stage, final_stage: fs, .. } if id == local_id && stage >= fs)
                        && g.queued_release.is_some()
                    {
                        let release = g.queued_release.take();
                        g.phase = SorcApPhase::Releasing { local_id };
                        release
                    } else {
                        None
                    }
                } else {
                    None
                }
            }
        };
        if let Some(release_input) = replay {
            self.replay_sorc_arcane_pulse_release(dispatch, local_id, release_input)?;
        }
        Ok(())
    }
    fn replay_sorc_arcane_pulse_release(
        self: &Arc<Self>,
        dispatch: &mut Dispatch,
        owner: u32,
        mut input: Input,
    ) -> Result<()> {
        if self.closed.load(Ordering::Acquire)
            || !self.host.kernel.library.alive()
            || !self.host.kernel.can_cast()
            || !self.host.enabled(Some(input.skill()))?
        {
            self.clear_sorc_arcane_pulse();
            return Ok(());
        }
        let action = self.host.kernel.core.action_snap();
        if !action.in_action || action.last_stage_id != owner {
            self.clear_sorc_arcane_pulse();
            return Ok(());
        }
        sorcerer_arcane_pulse::refresh_position(&self.host, &mut input);
        let cast = CastRequest {
            input,
            mark: None,
            zerk: None,
            lancer_block: None,
            lancer_entry: None,
            guard_release: None,
            chain_source: None,
            charge_source: None,
            release_owner: None,
            sorc_pending: None,
            sorc_release_owner: Some(owner),
            auto: None,
            flatten: None,
        };
        let req = cast.input.request();
        let req_skill = cast.input.skill();
        let (plan, result, skill_delay) = self.host.evaluate(|e| {
            let plan = e.new_skill(req_skill, req)?;
            if plan.has("notFound") {
                return Ok((plan, None, 0));
            }
            let result = e.can_cast_plan(&plan, req)?;
            let skill_delay = e.skill_delay(plan.skill.unwrap_or(0), req)?;
            Ok((plan, result, skill_delay))
        })?;
        if plan.has("notFound") || plan.has("failed") || !result.is_some_and(|r| r >= -2) {
            self.clear_sorc_arcane_pulse();
            return Ok(());
        }
        let (skip, count) = {
            let mut state = self.state.lock().unwrap();
            state.expected_skill = plan.skill;
            if plan.kind.is_some() {
                state.expected_end = plan.kind;
            }
            let skip = state.skip_adjust;
            state.skip_adjust = false;
            (skip, state.count)
        };
        let mut delay = self.delay_from(&plan, skill_delay, skip, false);
        let now = self.host.now() as f64;
        {
            let mut state = self.state.lock().unwrap();
            if state.estimate >= now {
                delay = (now + delay).max(state.estimate + (now - state.arrived)) - now;
            }
            state.arrived = now;
            state.estimate = now + delay;
        }
        if delay == 0. && count == 0 {
            return self.execute_inner(dispatch, cast, plan, result, false, true);
        }
        let gen = {
            let mut state = self.state.lock().unwrap();
            state.count = state.count.checked_add(1).context("Cast queue exhausted")?;
            state.generation
        };
        let actor = self.clone();
        self.host.timer(delay, move |_, dispatch| {
            {
                let mut state = actor.state.lock().unwrap();
                if state.generation != gen {
                    return Ok(());
                }
                state.count = state.count.saturating_sub(1);
                if state.count == 0 {
                    state.signature = None;
                }
            }
            actor.execute(dispatch, cast.clone(), plan.clone(), result, false)
        })?;
        Ok(())
    }
    fn stage_speed_is_real(&self, skill: u32) -> bool {
        self.host.kernel.tables.typed(skill).is_some_and(|t| {
            !t.is_moving_charge && !t.lockon && !(t.fixed_speed && t.is_moving_speed_kind)
        })
    }
    fn sync_server_speed(
        self: &Arc<Self>,
        event: &Value,
        resync_animation: bool,
    ) -> Result<()> {
        let skill = id(&event["skill"]);
        let server_speed = n(&event["speed"]);
        if !server_speed.is_finite()
            || !(server_speed > 0.)
            || !self.stage_speed_is_real(skill)
        {
            return Ok(());
        }
        let action = self.host.kernel.core.action_snap();
        if !action.in_action
            || action.last_stage_skill != skill
            || action.last_stage_skill_type != 1
            || !super::lancer_prediction::speed_differs(Some(action.speed_real), Some(server_speed))
        {
            return Ok(());
        }
        let projectile = {
            let ps = n(&event["projectileSpeed"]);
            if ps.is_finite() && ps > 0. {
                ps
            } else {
                server_speed
            }
        };
        let aspd = self.host.kernel.library.aspd();
        let aspd = if aspd.is_finite() && aspd > 0. {
            aspd
        } else {
            1.
        };
        let fixed_skill = self
            .host
            .kernel
            .tables
            .typed(skill)
            .is_some_and(|t| t.fixed_speed);
        let (fixed, not_fixed) = if fixed_skill {
            (server_speed, server_speed * aspd)
        } else {
            (server_speed / aspd, server_speed)
        };
        self.host
            .kernel
            .core
            .set_action_speed_typed(super::skills::evaluate::Speed {
                real: server_speed,
                stage: server_speed,
                projectile,
                fixed,
                not_fixed,
            });
        self.resync_timers(server_speed, resync_animation)
    }
    /// Restart what runs on the clock of the current action.
    fn resync_timers(self: &Arc<Self>, speed: f64, resync_animation: bool) -> Result<()> {
        let action = self.host.kernel.core.action_snap();
        let skill = action.last_stage_skill;
        let job = self.host.kernel.library.job();
        if matches!(job, 1 | 3) {
            let h = self.helpers()?;
            self.auto_block(h)
                .resync(&self.host, action.last_stage_id)?;
            if job == 1 {
                h.hits.resync(&self.host)?;
            }
        }
        if resync_animation && self.state.lock().unwrap().animation.is_some() {
            let stage = action.last_stage_stage as usize;
            let current_len = self.host.animation_length(skill, stage, speed)?;
            if current_len != -1. && current_len.is_finite() {
                let total = if stage == 0 {
                    current_len
                } else {
                    self.host
                        .evaluate(|e| e.animation_all(skill, speed, Some(stage + 1)))?
                };
                if total.is_finite() && action.last_stage_time.is_finite() {
                    let elapsed = self.host.now() as f64 - action.last_stage_time;
                    let remaining = (total - elapsed).max(1.);
                    self.timer_animation(skill, true, None, remaining)?;
                }
            }
        }
        Ok(())
    }
    pub fn adopt(self: &Arc<Self>, dispatch: &mut Dispatch, event: Value) -> Result<()> {
        self.stop_animation();
        let action = self.host.kernel.core.action_snap();
        if action.in_action {
            let end_type = end_type_for_current(&action, 6);
            self.host
                .end(dispatch, action.last_stage_skill, end_type, None, false)?;
        }
        let skill = id(&event["skill"]);
        self.state.lock().unwrap().expected_skill = Some(skill);
        let mut event = event;
        event["id"] = json!(self.host.kernel.tables.next_counter()?);
        self.host.send_ref(dispatch, "S_ACTION_STAGE", &event)?;
        self.state.lock().unwrap().end_location = None;
        self.sync_server_speed(&event, false)?;
        let speed = self.host.kernel.core.action_snap().speed_real;
        let stage = id(&event["stage"]);
        let length = self.host.animation_length(skill, stage as usize, speed)?;
        let length = self
            .helpers()?
            .qa
            .animation_length(&self.host, skill, stage, length, speed)?;
        if length != -1. {
            self.timer_animation(skill, true, None, length)?;
        }
        let action = self.host.kernel.core.action_snap();
        self.after_local_stage(dispatch, skill, false, &action)?;
        Ok(())
    }
    pub fn stop_owned(&self, dispatch: &mut Dispatch, local: Option<u32>) -> Result<bool> {
        let action = self.host.kernel.core.action_snap();
        if local.is_none() || action.last_stage_id_opt() != local {
            return Ok(false);
        }
        self.stop_animation();
        if action.in_action {
            self.host
                .end(dispatch, action.last_stage_skill, 6, None, false)?;
        }
        Ok(true)
    }
    pub fn flatten_fallback(
        self: &Arc<Self>,
        dispatch: &mut Dispatch,
        attempt: super::flatten::Attempt,
    ) -> Result<()> {
        if !self.stop_owned(dispatch, attempt.local)? {
            return Ok(());
        }
        let req = Request {
            by_grant: false,
            press: None,
            original: Some(attempt.original_id),
        };
        let (plan, result) = self.host.evaluate(|e| {
            let plan = e.new_skill(attempt.original_id, req)?;
            let result = e.can_cast_plan(&plan, req)?;
            Ok((plan, result))
        })?;
        if let Some(skill) = plan.skill {
            self.helpers()?.flatten.set_active(attempt.key, skill);
        }
        self.state.lock().unwrap().expected_skill = plan.skill;
        let mut cast = self.bare(&attempt.packet, attempt.original)?;
        cast.flatten = Some(attempt.key);
        self.execute(dispatch, cast, plan, result, true)
    }
    pub fn flatten_confirm(
        self: &Arc<Self>,
        dispatch: &mut Dispatch,
        attempt: super::flatten::Attempt,
        event: Value,
    ) -> Result<()> {
        if !self.stop_owned(dispatch, attempt.local)? {
            return Ok(());
        }
        self.state.lock().unwrap().expected_end = Some(0);
        self.adopt(dispatch, event)
    }
    pub fn transition_release(
        self: &Arc<Self>,
        dispatch: &mut Dispatch,
        name: &str,
        event: Value,
        plan: Plan,
        result: Option<i32>,
        leaves: Option<Value>,
    ) -> Result<()> {
        self.state.lock().unwrap().expected_skill = plan.skill;
        if let Some(kind) = plan.kind {
            self.state.lock().unwrap().expected_end = Some(kind);
        }
        self.host.kernel.core.cache_packet(name, event.clone());
        let mut cast = self.bare(name, event)?;
        // Only Heart's held first Shuriken releases a Boomerang press here,
        // and that is the player's own key press. Keep it a real input so
        // the first throw still lines its request up with Heart's server end.
        if cast.input.skill() == 210100 {
            cast.input.fake = false;
            if self.host.kernel.settings.debug() {
                self.helpers()?.log.debug(
                    &self.host,
                    "SHURIKEN",
                    vec![json!("first throw released at Heart's local end")],
                );
            }
        }
        self.execute(dispatch, cast, plan, result, false)?;
        if let Some(event) = leaves {
            let action = self.host.kernel.core.action_snap();
            if action.in_action
                && action.last_stage_skill == 210112
                && self.host.enabled(Some(30800))?
                && self.host.enabled(Some(30840))?
            {
                let mut cast = self.bare("C_START_SKILL", event)?;
                cast.input.fake = false;
                self.capture_early_leaves(cast)?;
            }
        }
        Ok(())
    }
    pub fn boomerang_resend(
        self: &Arc<Self>,
        dispatch: &mut Dispatch,
        name: &str,
        event: Value,
        plan: Option<Plan>,
        result: Option<i32>,
    ) -> Result<()> {
        if let Some(plan) = plan {
            self.state.lock().unwrap().expected_skill = plan.skill;
            self.execute(dispatch, self.bare(name, event)?, plan, result, true)
        } else {
            self.send_raw(dispatch, name, event)
        }
    }
    fn auto_block<'a>(&self, h: &'a Helpers) -> &'a Arc<super::auto_block::AutoBlock> {
        if self.host.kernel.library.job() == 3 {
            &h.zerk_auto
        } else {
            &h.lancer_auto
        }
    }
    /// Release an active generated guard (Berserker auto-block) before executing
    /// a non-block follow-up skill so the skill never runs ahead of the block
    /// release and strands block on the server.
    fn flush_generated_guard(
        &self,
        dispatch: &mut Dispatch,
        cast: &mut CastRequest,
    ) -> Result<bool> {
        if !self.has_guard.load(Ordering::Acquire)
            || !matches!(self.host.kernel.library.job(), 1 | 3)
        {
            return Ok(false);
        }
        let req_skill = cast.input.skill();
        if req_skill / 10000 == 2 || cast.input.name == "C_NOTIMELINE_SKILL" {
            return Ok(false);
        }
        if self
            .host
            .kernel
            .tables
            .typed(req_skill)
            .is_some_and(|t| t.only_after_defence_success || t.is_notimeline)
        {
            return Ok(false);
        }
        let action = self.host.kernel.core.action_snap();
        let guard = {
            let mut state = self.state.lock().unwrap();
            let active = state.generated_guard.as_ref().is_some_and(|g| {
                !g.divine && action.in_action && action.last_stage_id == g.action
            });
            if active {
                self.has_guard.store(false, Ordering::Release);
                state.generated_guard.take()
            } else {
                None
            }
        };
        let Some(guard) = guard else {
            return Ok(false);
        };
        if cast.chain_source == Some(guard.action) {
            cast.chain_source = None;
        }
        let h = self.helpers()?;
        self.auto_block(h).mark_released(guard.auto.as_ref());
        let mut release = guard.packet;
        release["press"] = json!(false);
        self.send_raw_ref(dispatch, "C_PRESS_SKILL", &release)?;
        self.stop_animation();
        self.host
            .end(dispatch, action.last_stage_skill, guard.end_type, None, false)?;
        Ok(true)
    }
    fn release_disabled(&self, dispatch: &mut Dispatch, cast: &CastRequest) -> Result<()> {
        if self.has_deferred.swap(false, Ordering::AcqRel) {
            self.state.lock().unwrap().deferred = None;
        }
        if cast.input.fake || !cast.input.release() {
            return Ok(());
        }
        self.send_raw_input(dispatch, &cast.input)?;
        let job = self.host.kernel.library.job();
        if matches!(job, 1 | 3)
            && cast.input.name == "C_PRESS_SKILL"
            && cast.input.skill() / 10000 == 2
        {
            let released_auto = {
                let mut state = self.state.lock().unwrap();
                let auto = state.generated_guard.as_ref().and_then(|g| g.auto.clone());
                state.generated_guard = None;
                self.has_guard.store(false, Ordering::Release);
                auto
            };
            let h = self.helpers()?;
            let ab = self.auto_block(h);
            ab.mark_released(released_auto.as_ref());
            ab.mark_released(cast.auto.as_ref());
        }
        Ok(())
    }
    pub fn execute(
        self: &Arc<Self>,
        dispatch: &mut Dispatch,
        cast: CastRequest,
        initial: Plan,
        result: Option<i32>,
        recovery: bool,
    ) -> Result<()> {
        self.execute_inner(dispatch, cast, initial, result, recovery, false)
    }
    fn execute_inner(
        self: &Arc<Self>,
        dispatch: &mut Dispatch,
        mut cast: CastRequest,
        initial: Plan,
        result: Option<i32>,
        recovery: bool,
        fresh: bool,
    ) -> Result<()> {
        let mut sorc_claim = SorcPendingClaim::new(self, cast.sorc_pending);
        if self.invalid(&cast)? {
            return Ok(());
        }
        if !self.host.enabled(Some(cast.input.skill()))? {
            return self.release_disabled(dispatch, &cast);
        }
        // Pressed while the first one was still waiting to be cast.
        if super::plugins::refuses_impact_bomb(&self.host, cast.input.skill(), cast.input.request().by_grant) {
            return self.cannot_input(dispatch, &cast.input);
        }
        let gen = self.state.lock().unwrap().generation;
        let h = self.helpers()?;
        if h.hits
            .defer_ref(&self.host, dispatch, &cast.input, cast.mark.as_ref())?
            || !h.flatten.valid(&self.host, cast.flatten)?
        {
            return Ok(());
        }
        self.clean_deferred()?;
        let deferred = if self.has_deferred.swap(false, Ordering::AcqRel) {
            self.state.lock().unwrap().deferred.take()
        } else {
            None
        };
        let had_deferred = deferred.is_some();
        if let Some(deferred) = deferred {
            self.send_raw_input(dispatch, &deferred.input)?;
        }
        let flushed_guard = self.flush_generated_guard(dispatch, &mut cast)?;
        let increment = {
            let mut state = self.state.lock().unwrap();
            let value = state.increment;
            state.increment = false;
            value
        };
        if fresh && !had_deferred && !flushed_guard && !increment {
            sorc_claim.disarm();
            return self.execute_ready_inner(
                dispatch,
                cast,
                initial,
                result,
                recovery,
                Some(result),
                true,
            );
        }
        let mut plan = self.data_req(cast.input.skill(), cast.input.request())?;
        if increment {
            if let Some(skill) = plan.skill.as_mut() {
                *skill = skill.checked_add(1).context("Granted skill ID exhausted")?;
            }
        }
        let ohs_pushed_back = self.host.kernel.library.job() == 2
            && plan.has("easyOhs")
            && plan.time.is_some_and(|time| time < 0.);
        if flushed_guard
            || ohs_pushed_back
            || plan.kind != initial.kind
            || plan.skill != initial.skill
            || plan.has("failed") != initial.has("failed")
        {
            if !flushed_guard
                && plan.has("failed") != initial.has("failed")
                && plan.time.is_some_and(|time| time < 0.)
            {
                if cast.auto.is_some() && cast.input.press_opt() == Some(true) {
                    return Ok(());
                }
                self.cannot_input(dispatch, &cast.input)?;
                self.send_raw_input(dispatch, &cast.input)?;
                if self.host.kernel.library.job() == 11 && is_leaves_input(cast.input.skill()) {
                    let last_stage_id = self.host.kernel.core.action_snap().last_stage_id;
                    self.record_unpredicted_leaves(last_stage_id);
                }
                return Ok(());
            }
            let delay = self.delay_req(&plan, cast.input.request(), self.lancer_prompt(&cast))?;
            if delay > 0. {
                if flushed_guard {
                    let now = self.host.now() as f64;
                    let mut state = self.state.lock().unwrap();
                    state.arrived = now;
                    state.estimate = state.estimate.max(now + delay);
                }
                sorc_claim.disarm();
                let actor = self.clone();
                self.host.timer(delay, move |_, dispatch| {
                    if actor.state.lock().unwrap().generation != gen {
                        return Ok(());
                    }
                    actor.execute_ready(dispatch, cast.clone(), plan.clone(), result, recovery)
                })?;
                return Ok(());
            }
        }
        sorc_claim.disarm();
        self.execute_ready_inner(dispatch, cast, plan, result, recovery, None, true)
    }
    fn execute_ready(
        self: &Arc<Self>,
        dispatch: &mut Dispatch,
        cast: CastRequest,
        plan: Plan,
        initial_result: Option<i32>,
        recovery: bool,
    ) -> Result<()> {
        self.execute_ready_inner(dispatch, cast, plan, initial_result, recovery, None, false)
    }
    #[allow(clippy::too_many_arguments)]
    fn execute_ready_inner(
        self: &Arc<Self>,
        dispatch: &mut Dispatch,
        mut cast: CastRequest,
        mut plan: Plan,
        _initial_result: Option<i32>,
        recovery: bool,
        fresh_result: Option<Option<i32>>,
        prechecked: bool,
    ) -> Result<()> {
        let mut sorc_claim = SorcPendingClaim::new(self, cast.sorc_pending);
        let h = self.helpers()?;
        if !prechecked {
            if self.invalid(&cast)? {
                return Ok(());
            }
            if !self.host.enabled(Some(cast.input.skill()))? {
                return self.release_disabled(dispatch, &cast);
            }
            if super::plugins::refuses_impact_bomb(&self.host, cast.input.skill(), cast.input.request().by_grant) {
                return self.cannot_input(dispatch, &cast.input);
            }
            if !h.flatten.valid(&self.host, cast.flatten)?
                || h.hits
                    .defer_ref(&self.host, dispatch, &cast.input, cast.mark.as_ref())?
            {
                return Ok(());
            }
        }
        let gen = self.state.lock().unwrap().generation;
        let mut fresh_result = fresh_result;
        if !prechecked && self.flush_generated_guard(dispatch, &mut cast)? {
            fresh_result = None;
            plan = self.data_req(cast.input.skill(), cast.input.request())?;
            let delay = self.delay_req(&plan, cast.input.request(), self.lancer_prompt(&cast))?;
            if delay > 0. {
                let now = self.host.now() as f64;
                {
                    let mut state = self.state.lock().unwrap();
                    state.arrived = now;
                    state.estimate = state.estimate.max(now + delay);
                }
                sorc_claim.disarm();
                let actor = self.clone();
                self.host.timer(delay, move |_, dispatch| {
                    if actor.state.lock().unwrap().generation != gen {
                        return Ok(());
                    }
                    actor.execute_ready(
                        dispatch,
                        cast.clone(),
                        plan.clone(),
                        _initial_result,
                        recovery,
                    )
                })?;
                return Ok(());
            }
        }
        let skill = plan.skill.unwrap_or(0);
        let job = self.host.kernel.library.job();
        let zerk = job == 3;
        let charge_press = zerk
            && tracks_replies(job, cast.input.skill())
            && cast.input.name == "C_PRESS_SKILL"
            && self
                .host
                .kernel
                .tables
                .typed(cast.input.skill())
                .is_some_and(|s| s.is_moving_charge);
        if zerk && matches!(skill / 10000, 4 | 8) && !recovery {
            let action = self.host.kernel.core.action_snap();
            if action.in_action && action.last_stage_skill / 10000 == skill / 10000 {
                return Ok(());
            }
        }
        if cast.zerk.is_some()
            && cast.input.skill() / 10000 == 4
            && (!plan.has("chain") || !matches!(skill % 100, 30 | 31))
        {
            h.zerk.cancel(&self.host, dispatch)?;
            return Ok(());
        }
        if cast
            .lancer_entry
            .is_some_and(|ticket| !ticket.matches(skill))
        {
            return Ok(());
        }
        let result = match fresh_result {
            Some(res) => res,
            None => self
                .host
                .evaluate(|e| e.can_cast_plan(&plan, cast.input.request()))?,
        };
        let (boomerang, ninja, retry) = if job == 11 {
            let event_val = cast.input.event_cow();
            let boomerang = if recovery {
                None
            } else {
                h.boomerang.capture(
                    &self.host,
                    dispatch,
                    &cast.input.name,
                    &event_val,
                    &plan,
                    result,
                )?
            };
            let ninja = h
                .qa
                .prepare(&self.host, &cast.input.name, &event_val, &plan, result)?;
            let retry = h
                .retry
                .capture(&self.host, &cast.input.name, &event_val, &plan, result)?;
            (boomerang, ninja, retry)
        } else {
            (None, None, None)
        };
        if result.is_some_and(|result| result >= -4) {
            h.hits.commit(&self.host, &cast.input, cast.mark.as_ref());
        }
        if cast.auto.is_some()
            && cast.input.press_opt() == Some(true)
            && result.is_some_and(|result| result <= -4)
        {
            return Ok(());
        }
        if job == 11
            && !recovery
            && !cast.input.fake
            && cast.input.name == "C_START_SKILL"
            && cast.input.skill() == 30800
            && !cast.input.is_continue()
            && skill == 30840
            && !plan.has("failed")
            && result == Some(-12)
        {
            if self.handle_early_or_conflicting_leaves(dispatch, &cast, &plan)? {
                return Ok(());
            }
        }
        let should_send = !result.is_some_and(|result| [-11, -3737, -17, -999].contains(&result));
        let first_throw = if job == 11
            && skill == 210112
            && !recovery
            && result == Some(-1)
            && plan.has("noAction")
        {
            heart::FirstThrow::prepare(
                &self.host,
                &self.host.kernel.core.action_snap(),
                &cast.input,
            )
        } else {
            None
        };
        // Keep the predicted stage on the original input tick. Only defer
        // the outbound request during the local/server Heart end overlap.
        let held = self.holds_chain(&cast);
        let sent_to_server =
            should_send && !held && !first_throw.as_ref().is_some_and(|first| first.deferred());
        let mut block = None;
        if sent_to_server {
            if job == 1 {
                block = self.block_before(dispatch, &cast, result.is_some_and(|r| r >= -2))?;
            }
            self.auto_block(h)
                .with_issuing(cast.auto.as_ref(), || {
                    self.send_raw_input(dispatch, &cast.input)
                })?;
            if matches!(job, 1 | 3)
                && cast.input.name == "C_PRESS_SKILL"
                && cast.input.skill() / 10000 == 2
                && cast.input.release()
            {
                let released_auto = {
                    let mut state = self.state.lock().unwrap();
                    let auto = state.generated_guard.as_ref().and_then(|g| g.auto.clone());
                    state.generated_guard = None;
                    self.has_guard.store(false, Ordering::Release);
                    auto
                };
                let ab = self.auto_block(h);
                ab.mark_released(released_auto.as_ref());
                ab.mark_released(cast.auto.as_ref());
            }
            if (tracks_replies(job, skill) && cast.input.name == "C_START_SKILL"
                || replies::follows(&self.host, job, skill)
                    && cast.input.name.starts_with("C_START_"))
                && cast.flatten.is_none()
                && result.is_some_and(|r| r < -4)
            {
                let action = self.host.kernel.core.action_snap();
                let playing = action.last_stage_skill / 10000;
                if !action.in_action
                    || ![cast.input.skill() / 10000, skill / 10000].contains(&playing)
                {
                    self.state.lock().unwrap().predictions.missed(
                        cast.input.skill(),
                        skill,
                        action.last_stage_id,
                        action.server_stage_id,
                        self.host
                            .now()
                            .saturating_add(self.host.kernel.packet_buffer(250.) as u64),
                    );
                }
            }
        }
        if self.host.animation_length(skill, 0, 1.)? == 0. {
            return Ok(());
        }
        if result.is_some_and(|result| result < -4) {
            if job == 11 && sent_to_server && is_leaves_input(cast.input.skill()) {
                let last_stage_id = self.host.kernel.core.action_snap().last_stage_id;
                self.record_unpredicted_leaves(last_stage_id);
            }
            h.flatten.abandon(&self.host, cast.flatten);
            h.boomerang.start(&self.host, dispatch, boomerang)?;
            self.cannot_input(dispatch, &cast.input)?;
            return Ok(());
        }
        if result == Some(-4) {
            return Ok(());
        }
        let action = self.host.kernel.core.action_snap();
        let typed = self.host.kernel.tables.typed(skill);
        let moving = typed.as_ref().is_some_and(|data| {
            data.is_moving_charge
                && self.host.kernel.effects.has_category_type_value(
                    &data.categories,
                    327.,
                    None,
                    None,
                )
        });
        let stage = if moving {
            typed
                .as_ref()
                .map(|t| t.stage_count)
                .unwrap_or(0)
                .saturating_sub(1) as u32
        } else {
            0
        };
        if plan.has("cancel") {
            let end_skill = action.last_stage_skill;
            drop(action);
            return self.host.end(
                dispatch,
                end_skill,
                plan.kind.unwrap_or(0),
                None,
                false,
            );
        }
        let sent_arrow = if job == 9 {
            let orig_skill = cast.input.skill();
            if !cast.input.is_continue()
                && !(plan.has("abn") && !plan.has("chain"))
                && self
                    .host
                    .kernel
                    .tables
                    .typed(orig_skill)
                    .and_then(|t| t.arrow_chain)
                    .is_some()
            {
                self.host.evaluate(|e| {
                    e.send_arrow_asura(
                        dispatch,
                        &self.host.kernel.packets,
                        skill,
                        false,
                        orig_skill,
                        &plan,
                    )
                })?
            } else {
                false
            }
        } else if !h.qa.direct(&self.host, dispatch, ninja)?
            && !cast.input.is_continue()
            && typed.as_ref().and_then(|t| t.arrow_chain).is_some()
        {
            self.host.evaluate(|e| {
                e.send_arrow(dispatch, &self.host.kernel.packets, skill, false)
            })?
        } else {
            false
        };
        if sent_arrow {
            if boomerang.is_some() {
                h.boomerang.reset(&self.host, dispatch, false)?;
            }
            self.state.lock().unwrap().connect_until =
                self.host.now() as f64 + self.host.kernel.packet_buffer(0.);
            if action.in_action && plan.kind.is_some_and(|kind| kind != 0) {
                let end_skill = action.last_stage_skill;
                drop(action);
                self.host.end(
                    dispatch,
                    end_skill,
                    plan.kind.unwrap(),
                    None,
                    false,
                )?;
            }
            if job == 11 && sent_to_server && is_leaves_input(cast.input.skill()) {
                let last_stage_id = self.host.kernel.core.action_snap().last_stage_id;
                self.record_unpredicted_leaves(last_stage_id);
            }
            return Ok(());
        }
        // A normal release has already gone out once. The generic deferred
        // packet would send it again on the next input, even on a new hold.
        if charge_press
            && plan.has("charge")
            && !moving
            && cast.input.release()
            && typed.as_ref().is_some_and(|t| !t.is_moving_charge)
            && action.in_action
            && action.last_stage_skill == cast.input.skill()
        {
            let owner = action.last_stage_id;
            drop(action);
            return self.release_charge(dispatch, owner, skill);
        }
        if (plan.has("charge") || moving) && !cast.input.is_continue() && !(charge_press && moving)
        {
            let actor = self.clone();
            let deferred = cast.clone();
            let plan_kind = plan.kind;
            self.host
                .timer(if moving { 25. } else { 0. }, move |host, dispatch| {
                    if actor.state.lock().unwrap().generation != gen
                        || !host.enabled(Some(skill))?
                        || actor.invalid(&deferred)?
                    {
                        return Ok(());
                    }
                    {
                        let mut state = actor.state.lock().unwrap();
                        if deferred.input.is_unkn3() {
                            state.increment = true;
                        }
                        state.grant_until = host.now() as f64 + host.kernel.packet_buffer(0.);
                    }
                    if job == 9 {
                        let current = host.kernel.core.action_snap();
                        if current.in_action {
                            let end_skill = current.last_stage_skill;
                            drop(current);
                            host.end(
                                dispatch,
                                end_skill,
                                plan_kind.filter(|&k| k != 0).unwrap_or(44),
                                None,
                                false,
                            )?;
                        }
                    }
                    let granted = if moving {
                        host.evaluate(|e| Ok(e.charge_skill(skill, stage as usize)))?
                            .context("Moving charge has no granted variant")?
                    } else {
                        skill
                    };
                    host.send(dispatch, "S_GRANT_SKILL", json!({"skill":granted}))?;
                    let mut state = actor.state.lock().unwrap();
                    state.deferred = Some(deferred.clone());
                    actor.has_deferred.store(true, Ordering::Release);
                    if moving {
                        state.skip_adjust = true;
                    }
                    Ok(())
                })?;
            if !moving {
                return Ok(());
            }
        }
        let prev_in_action = action.in_action;
        let prev_last_stage_id = action.last_stage_id;
        let prev_last_stage_skill = action.last_stage_skill;
        let prev_server_stage_id = action.server_stage_id;
        let confirmed_first_leaves = job == 11
            && skill == 30840
            && matches!(prev_last_stage_skill, 210112 | 210116)
            && self.first_leaves_ready(&action);
        drop(action);
        let old_moving_charge = self
            .host
            .kernel
            .tables
            .typed(prev_last_stage_skill)
            .is_some_and(|data| data.is_moving_charge);
        let stage_delay = self.host.action_stage_delay(skill);
        let tracked = tracks_replies(job, skill) && cast.flatten.is_none();
        if zerk && !tracked && skill / 10000 == 10 {
            self.state.lock().unwrap().charge = None;
        }
        let parent = if tracked && prev_in_action && plan.has("chain") {
            Some(prev_last_stage_id)
        } else {
            None
        };
        let end_cb = |dispatch: &mut Dispatch| -> Result<()> {
            let action = self.host.kernel.core.action_snap();
            if action.in_action && plan.kind.is_some_and(|kind| kind != 0) && !old_moving_charge {
                let end_type = end_type_for_current(
                    &action,
                    if moving { 6 } else { plan.kind.unwrap() },
                );
                let end_skill = action.last_stage_skill;
                drop(action);
                self.host.end(dispatch, end_skill, end_type, None, false)?;
            }
            Ok(())
        };
        let start_cb = |dispatch: &mut Dispatch| -> Result<()> {
            if stage_delay != 0 {
                self.timer_animation(skill, false, Some(stage), stage_delay as f64)
            } else {
                self.advance(dispatch, skill, false, Some(stage))
            }
        };
        if job == 11 {
            let event_val = cast.input.event_cow();
            h.transitions.handoff(
                &self.host,
                dispatch,
                &event_val,
                &plan,
                stage_delay,
                end_cb,
                start_cb,
            )?;
            if let Some(first) = first_throw {
                self.watch_first_throw(first)?;
            }
            if skill == 30840 {
                self.state.lock().unwrap().unpredicted_leaves = None;
            } else if sent_to_server && is_leaves_input(cast.input.skill()) {
                let last_stage_id = self.host.kernel.core.action_snap().last_stage_id;
                self.record_unpredicted_leaves(last_stage_id);
            }
        } else {
            end_cb(dispatch)?;
            start_cb(dispatch)?;
        }
        if stage_delay != 0 {
            sorc_claim.disarm();
        }
        if sent_to_server && !cast.input.release() {
            self.remember_charge(
                cast.input.skill(),
                skill,
                prev_last_stage_id,
                prev_server_stage_id,
            );
        }
        let parent = parent.or_else(|| {
            (prev_in_action && plan.has("chain")).then_some(prev_last_stage_id)
        });
        if sent_to_server && replies::follows(&self.host, job, skill) {
            let request = cast.input.skill();
            let held = cast.input.name == "C_PRESS_SKILL";
            let sent = self.host.now();
            if stage_delay == 0 {
                self.remember_cast(
                    sent, request, skill, prev_last_stage_id, parent, prev_server_stage_id, held,
                );
            } else {
                // Headlong Rush appears a moment after it is sent.
                let actor = self.clone();
                self.host.timer(stage_delay as f64 + 1., move |_, _| {
                    if actor.state.lock().unwrap().generation == gen {
                        actor.remember_cast(
                            sent, request, skill, prev_last_stage_id, parent, prev_server_stage_id,
                            held,
                        );
                    }
                    Ok(())
                })?;
            }
        }
        // These stages are emitted synchronously. Bind the actual new ID,
        // never the preceding action or a request that produced no stage.
        if tracked {
            let next = self.host.kernel.core.action_snap();
            if next.in_action
                && next.last_stage_skill == skill
                && next.last_stage_id != prev_last_stage_id
            {
                if charge_press && typed.as_ref().is_some_and(|t| t.is_moving_charge) {
                    let owner = next.last_stage_id;
                    self.state.lock().unwrap().charge =
                        Some(Charge::new(skill, owner, prev_server_stage_id));
                    if moving {
                        let actor = self.clone();
                        self.host.timer(25., move |host, dispatch| {
                            if actor.closed.load(Ordering::Acquire)
                                || actor.state.lock().unwrap().generation != gen
                                || !host.kernel.library.alive()
                                || !host.kernel.can_cast()
                            {
                                return Ok(());
                            }
                            let granted = host
                                .evaluate(|e| Ok(e.charge_skill(skill, stage as usize)))?
                                .context("Moving charge has no granted variant")?;
                            actor.release_charge(dispatch, owner, granted)
                        })?;
                    }
                    return Ok(());
                }
                let mut state = self.state.lock().unwrap();
                if matches!(job, 1 | 3) {
                    let end_type = if typed.as_ref().is_some_and(|t| t.type_id == 46) {
                        51
                    } else {
                        10
                    };
                    let gg = (skill / 10000 == 2
                        && (cast.lancer_block.is_some() || cast.auto.is_some()))
                        .then(|| GeneratedGuard {
                            action: next.last_stage_id,
                            packet: cast.input.event_cow().into_owned(),
                            auto: cast.auto.clone(),
                            divine: cast.lancer_block.is_some(),
                            end_type,
                        });
                    self.has_guard.store(gg.is_some(), Ordering::Release);
                    state.generated_guard = gg;
                }
                if zerk {
                    if let Some(c) = state
                        .charge
                        .as_mut()
                        .filter(|c| Some(c.local) == cast.charge_source)
                    {
                        c.attack = Some(next.last_stage_id);
                    } else {
                        state.charge = None;
                    }
                }
                let predicted_speed = self
                    .stage_speed_is_real(skill)
                    .then_some(next.speed_real)
                    .filter(|s| s.is_finite() && *s > 0.);
                state.predictions.record(
                    self.host.now(),
                    cast.input.skill(),
                    skill,
                    next.last_stage_id,
                    predicted_speed,
                    parent,
                    prev_server_stage_id,
                );
            }
        }
        let mut slayer_ohs_easy = false;
        if job == 2 {
            if skill / 10000 == 8 && skill % 100 == 30 {
                let next = self.host.kernel.core.action_snap();
                if next.in_action
                    && next.last_stage_skill == skill
                    && next.last_stage_id != prev_last_stage_id
                {
                    let local_id = next.last_stage_id;
                    let needs_conversion = plan.has("easyOhs")
                        && sent_to_server
                        && self.host.kernel.settings.easy_ohs();
                    slayer_ohs_easy = needs_conversion;
                    let (old_convert, old_rescue) = {
                        let mut state = self.state.lock().unwrap();
                        state.slayer_ohs = Some(SlayerOhs {
                            local_id,
                            skill,
                            input: cast.input.clone(),
                            previous_server_id: prev_server_stage_id,
                            needs_conversion,
                            convert_sent: false,
                            confirmed_server_id: None,
                            rescued_server_id: None,
                        });
                        (
                            state.slayer_ohs_convert_timer.take(),
                            state.slayer_ohs_rescue_timer.take(),
                        )
                    };
                    self.host.cancel(old_convert);
                    self.host.cancel(old_rescue);
                    if needs_conversion {
                        self.schedule_slayer_ohs_convert(local_id, cast.input.clone(), gen)?;
                    }
                }
            } else {
                self.clear_slayer_ohs();
            }
        }
        if h.qa.start(&self.host, ninja)?
            || h.flatten.start(&self.host, cast.flatten)?
            || recovery
            // Never turn one confirmed Shuriken opening into a volley of
            // ordinary Leaves retries (ihissue.txt, lines 1-16).
            || confirmed_first_leaves
            || h.boomerang.start(&self.host, dispatch, boomerang)?
            || h.retry.start(&self.host, retry)?
            // Flatten after its Raze is repeated like any other: the server ignores one that
            // comes a moment before the chain opens, and doesn't say so.
            || cast.zerk.is_some() && skill / 10000 != 4
            || zerk
                && (matches!(skill / 10000, 2 | 8) || cast.charge_source.is_some() || charge_press)
        {
            return Ok(());
        }
        let (mut count, mut delay, future) = self.host.retry_params(skill);
        if slayer_ohs_easy {
            delay = delay.min(15);
            count = count.max(5);
        }
        let action = self.host.kernel.core.action_snap();
        if job == 1
            && tracked
            && cast.input.name != "C_PRESS_SKILL"
            && (block.is_some() || self.lancer_prompt(&cast))
        {
            if action.in_action && action.last_stage_id != prev_last_stage_id {
                self.persist(cast, action.last_stage_id, block, !held)?;
            }
            return Ok(());
        }
        let server_id = action.server_stage_id_opt();
        let local_id = action.last_stage_id_opt();
        drop(action);
        self.retry_generic(
            cast,
            count,
            delay,
            future,
            server_id,
            local_id,
            self.host.now(),
            gen,
        )
    }
    fn retry_generic(
        self: &Arc<Self>,
        cast: CastRequest,
        left: u32,
        delay: u64,
        allow_future: bool,
        server: Option<u32>,
        local: Option<u32>,
        started: u64,
        gen: u64,
    ) -> Result<()> {
        if left == 0 {
            return Ok(());
        }
        let actor = self.clone();
        self.host.timer(delay as f64, move |host, dispatch| {
            if actor.closed.load(Ordering::Acquire)
                || actor.state.lock().unwrap().generation != gen
                || !host.kernel.library.alive()
                || !host.kernel.can_cast()
                || !host.enabled(Some(cast.input.skill()))?
            {
                return Ok(());
            }
            let action = host.kernel.core.action_snap();
            if action.server_stage_id_opt() != server
                && action.server_stage_time - started as f64 >= host.kernel.ping.values().0
            {
                return Ok(());
            }
            if action.last_stage_id_opt() != local {
                return Ok(());
            }
            let slayer_ohs_needs_convert = if host.kernel.library.job() == 2
                && cast.input.skill() / 10000 == 8
            {
                let state = actor.state.lock().unwrap();
                if let Some(ohs) = state
                    .slayer_ohs
                    .as_ref()
                    .filter(|ohs| Some(ohs.local_id) == local)
                {
                    if ohs.confirmed_server_id.is_some() {
                        return Ok(());
                    }
                    ohs.needs_conversion
                } else {
                    false
                }
            } else {
                false
            };
            if replies::follows(host, host.kernel.library.job(), cast.input.skill())
                && action
                    .last_stage_id_opt()
                    .is_some_and(|local| actor.state.lock().unwrap().predictions.accepted(local))
            {
                return Ok(());
            }
            if tracks_replies(host.kernel.library.job(), cast.input.skill())
                && (!action.in_action
                    || !host.enabled(Some(cast.input.skill()))?
                    || !actor
                        .state
                        .lock()
                        .unwrap()
                        .predictions
                        .pending(action.last_stage_id))
            {
                return Ok(());
            }
            let req = cast.input.request();
            let (plan, result) = host.evaluate(|e| {
                let plan = e.new_skill(cast.input.skill(), req)?;
                let result = e.can_cast_plan(&plan, req)?;
                Ok((plan, result))
            })?;
            if !allow_future
                && result.is_some_and(|result| result >= -2)
                && !(plan.has("future") && plan.time.is_some_and(|time| time <= -25.))
            {
                return Ok(());
            }
            actor.send_raw_input(dispatch, &cast.input)?;
            if slayer_ohs_needs_convert
                && host.kernel.settings.easy_ohs()
                && host.kernel.effects.has_abnormality(301604, false)
            {
                if let Some(local_id) = local {
                    actor.schedule_slayer_ohs_convert(local_id, cast.input.clone(), gen)?;
                }
            }
            actor.retry_generic(
                cast.clone(),
                left - 1,
                delay,
                allow_future,
                server,
                local,
                started,
                gen,
            )
        })?;
        Ok(())
    }
    fn release_charge(
        self: &Arc<Self>,
        dispatch: &mut Dispatch,
        owner: u32,
        skill: u32,
    ) -> Result<()> {
        let action = self.host.kernel.core.action_snap();
        if !action.in_action || action.last_stage_id != owner || !self.host.enabled(Some(skill))? {
            return Ok(());
        }
        let predict = {
            let mut state = self.state.lock().unwrap();
            let Some(c) = state
                .charge
                .as_mut()
                .filter(|c| c.local == owner && !c.released)
            else {
                return Ok(());
            };
            c.release(skill)
        };
        if predict {
            self.host
                .send(dispatch, "S_GRANT_SKILL", json!({"skill":skill}))?;
        }
        // This watchdog does not hold up input. It removes only an unanswered
        // release, never a newer charge or a server-accepted attack.
        let gen = self.state.lock().unwrap().generation;
        let actor = self.clone();
        self.host.timer(
            self.host.kernel.packet_buffer(250.),
            move |host, dispatch| {
                if actor.closed.load(Ordering::Acquire)
                    || actor.state.lock().unwrap().generation != gen
                {
                    return Ok(());
                }
                let action = host.kernel.core.action_snap();
                let stop = {
                    let mut state = actor.state.lock().unwrap();
                    let stale = state.charge.as_ref().is_some_and(|c| {
                        c.local == owner && c.owns(action.last_stage_id) && c.unanswered()
                    });
                    if stale {
                        state.predictions.retire(action.last_stage_id);
                        state.charge = None;
                    }
                    stale
                };
                if stop && action.in_action {
                    actor.stop_owned(dispatch, Some(action.last_stage_id))?;
                }
                Ok(())
            },
        )?;
        Ok(())
    }
    fn server_stage(
        self: &Arc<Self>,
        host: &Host,
        dispatch: &mut Dispatch,
        event: &Value,
    ) -> Result<Option<bool>> {
        if !host.me(event, "gameId") || !host.enabled(None)? {
            return Ok(None);
        }
        let action = host.kernel.core.action_snap();
        let skill = id(&event["skill"]);
        if event["skill"]["type"] == 2 || !host.enabled(Some(skill))? {
            if event["skill"]["type"] == 2 {
                self.reset_requests();
                let job = host.kernel.library.job();
                if job == 1 {
                    let h = self.helpers()?;
                    h.lancer.cancel(host, dispatch)?;
                    h.hits.clear(host, dispatch)?;
                    h.lancer_auto.cancel(host);
                } else if job == 3 {
                    let h = self.helpers()?;
                    h.zerk.cancel(host, dispatch)?;
                    h.zerk_auto.cancel(host);
                }
            }
            if action.in_action {
                self.stop_animation();
                if action.last_stage_id != id(&event["id"])
                    && !action.in_special_action
                    && action.last_stage_skill_type != 2
                    && host.enabled(Some(action.last_stage_skill))?
                {
                    host.end(
                        dispatch,
                        action.last_stage_skill,
                        60,
                        Some(point(&event["loc"])),
                        false,
                    )?;
                }
            }
            return Ok(None);
        }
        let job = host.kernel.library.job();
        if job == sorcerer_arcane_pulse::SORCERER
            && self.has_sorc_ap.load(Ordering::Acquire)
            && event["skill"]["type"] == 1
        {
            if let Some(g) = self.state.lock().unwrap().sorc_ap.as_mut() {
                g.confirm_server_stage(skill, id(&event["id"]));
            }
        }
        if event["skill"]["type"] == 1 {
            self.charge_started(skill, id(&event["id"]));
        }
        if job == 3 && tracks_replies(job, skill) && event["skill"]["type"] == 1 {
            if let Some(c) = self
                .state
                .lock()
                .unwrap()
                .charge
                .as_mut()
                .filter(|c| c.owns(action.last_stage_id))
            {
                c.stage(skill, id(&event["id"]));
            }
            if host
                .kernel
                .tables
                .typed(skill)
                .is_some_and(|s| s.is_moving_charge)
            {
                return Ok(Some(false));
            }
        }
        // Intercept transient/stuck server slow OHS (8xx00) while 301604 and easy_ohs
        // are active BEFORE generic reply matching, so it never invalidates/adopts over
        // the predicted fast 8xx30 stage waiting for its confirmation 1ms later.
        if job == 2
            && event["stage"] == 0
            && event["skill"]["type"] == 1
            && skill / 10000 == 8
            && skill % 100 == 0
            && self.handle_slayer_slow_ohs(host, event, &action)?
        {
            return Ok(Some(false));
        }
        let follows = replies::follows(host, job, skill);
        if (follows || tracks_replies(job, skill))
            && event["stage"] == 0
            && event["skill"]["type"] == 1
        {
            let server = id(&event["id"]);
            let server_speed = self
                .stage_speed_is_real(skill)
                .then(|| n(&event["speed"]))
                .filter(|s| s.is_finite() && *s > 0.);
            let reply = self.reply(host, follows, skill, server, &action, server_speed);
            match reply {
                Stage::Predicted => {
                    if action.in_action && action.last_stage_skill_type == 2 {
                        let end_type = end_type_for_current(&action, 9);
                        host.end(
                            dispatch,
                            action.last_stage_skill,
                            end_type,
                            Some(point(&event["loc"])),
                            false,
                        )?;
                        self.adopt(dispatch, event.clone())?;
                        let local = host.kernel.core.action_snap().last_stage_id;
                        self.state
                            .lock()
                            .unwrap()
                            .predictions
                            .adopted(server, local, server_speed);
                    }
                    self.sync_server_start(server)?;
                    if job == 2 && skill / 10000 == 8 && skill % 100 == 30 {
                        self.handle_slayer_ohs_confirm(host, event, &action)?;
                    }
                    return Ok(Some(false));
                }
                Stage::Speed => {
                    self.sync_server_start(server)?;
                    self.sync_server_speed(event, true)?;
                    if job == 2 && skill / 10000 == 8 && skill % 100 == 30 {
                        self.handle_slayer_ohs_confirm(host, event, &action)?;
                    }
                    return Ok(Some(false));
                }
                Stage::Correct => {
                    // Replace only the affected chain, without sending another
                    // request. Adoption restarts the right hit and block timers.
                    if job == 1 {
                        self.helpers()?.hits.clear(host, dispatch)?;
                    } else if job == 3 {
                        self.helpers()?.zerk.cancel(host, dispatch)?;
                    } else if job == 2 && skill / 10000 == 8 && skill % 100 == 30 {
                        self.clear_slayer_ohs();
                    }
                    self.adopt(dispatch, event.clone())?;
                    let local = host.kernel.core.action_snap().last_stage_id;
                    self.state
                        .lock()
                        .unwrap()
                        .predictions
                        .adopted(server, local, server_speed);
                    return Ok(Some(false));
                }
                Stage::Unknown => {}
            }
        }
        // A supported animation is normally hidden because prediction already showed it.
        // For acknowledged final Shuriken (210150/210151) or unpredicted Harmonious
        // Leaves (30840), forward the server visual once without interrupting newer skills.
        if host.kernel.library.job() == 11 && [210150, 210151, 30840].contains(&skill) {
            let game_id = host.kernel.library.game_id();
            let server_id = id(&event["id"]);
            let stage = id(&event["stage"]);
            if skill == 30840 && self.has_early_leaves.load(Ordering::Acquire) {
                // Server accepted Harmonious Leaves; clear pending wait and never resend.
                let (accepted_pending, timer) = {
                    let mut state = self.state.lock().unwrap();
                    let pending = state.early_leaves.take();
                    self.has_early_leaves.store(false, Ordering::Release);
                    (pending, state.early_leaves_timer.take())
                };
                self.host.cancel(timer);
                if let Some(pending) = accepted_pending {
                    self.log_leaves_decision(
                        "accepted",
                        pending.request.input.skill(),
                        30840,
                        pending.owner_local_id,
                        pending.owner_server_id.or(Some(server_id)),
                    );
                }
            }
            let known = self
                .state
                .lock()
                .unwrap()
                .ninja_reconciled_stages
                .iter()
                .find(|entry| {
                    entry.game_id == game_id
                        && entry.skill == skill
                        && entry.server_id == server_id
                })
                .copied();
            if let Some(entry) = known {
                let is_next_stage = entry.forwarded
                    && action.in_action
                    && action.last_stage_id == entry.local_id
                    && action.last_stage_skill == skill
                    && stage > action.last_stage_stage;
                return Ok(if is_next_stage { None } else { Some(false) });
            }
            if event["stage"].as_u64() == Some(0) && server_id != 0 && event["skill"]["type"] == 1 {
                let predicted = action.last_stage_skill == skill
                    && (action.in_action
                        || (action.last_end_id == action.last_stage_id
                            && host.now() as f64 - action.last_end_time
                                <= host.kernel.packet_buffer(0.)));
                let should_forward = if skill == 30840 {
                    let pending = {
                        let mut state = self.state.lock().unwrap();
                        state
                            .unpredicted_leaves
                            .take()
                            .filter(|p| p.game_id == game_id && host.now() <= p.deadline)
                    };
                    !predicted
                        && pending.is_some_and(|p| {
                            action.last_stage_id == p.last_stage_id
                                || action.last_stage_id == server_id
                        })
                } else {
                    !predicted
                };
                if should_forward {
                    self.stop_animation();
                    if action.in_action && action.last_stage_id != server_id {
                        let end_type = if action.last_stage_is_stun {
                            25
                        } else if action.in_special_action
                            || action.last_stage_skill_type == 2
                            || !host.enabled(Some(action.last_stage_skill))?
                        {
                            9
                        } else {
                            6
                        };
                        host.end(
                            dispatch,
                            action.last_stage_skill,
                            end_type,
                            Some(point(&event["loc"])),
                            false,
                        )?;
                    }
                }
                let mut state = self.state.lock().unwrap();
                if state.ninja_reconciled_stages.len() >= 16 {
                    state.ninja_reconciled_stages.pop_front();
                }
                state.ninja_reconciled_stages.push_back(NinjaReconciledStage {
                    game_id,
                    skill,
                    server_id,
                    local_id: if should_forward {
                        server_id
                    } else {
                        action.last_stage_id
                    },
                    forwarded: should_forward,
                });
                return Ok(if should_forward { None } else { Some(false) });
            }
        }
        if event["stage"] == 0
            && action.in_action
            && (action.in_special_action
                || action.last_stage_skill_type == 2
                || !host.enabled(Some(action.last_stage_skill))?)
        {
            let end_type = if action.last_stage_is_stun { 25 } else { 9 };
            host.end(
                dispatch,
                action.last_stage_skill,
                end_type,
                Some(point(&event["loc"])),
                false,
            )?;
            self.adopt(dispatch, event.clone())?;
            return Ok(Some(false));
        }
        if job == 2
            && event["stage"] == 0
            && event["skill"]["type"] == 1
            && skill / 10000 == 8
            && skill % 100 == 30
            && self.handle_slayer_ohs_confirm(host, event, &action)?
        {
            return Ok(Some(false));
        }
        if host.kernel.library.job() != 9
            && event["stage"] == 0
            && action.server_end_type == 4
            && !host.evaluate(|e| Ok(e.is_chain(action.server_end_skill, skill)))?
            && (action.last_end_type != 4 || action.last_stage_skill != skill)
            && action.server_end_skill != skill
            && action.last_stage_skill != skill
        {
            host.end(
                dispatch,
                action.last_stage_skill,
                4,
                Some(point(&event["loc"])),
                false,
            )?;
            self.advance(dispatch, skill, false, None)?;
        }
        Ok(Some(false))
    }
    fn reply(
        &self,
        host: &Host,
        follows: bool,
        skill: u32,
        server: u32,
        action: &super::state::ActionState,
        speed: Option<f64>,
    ) -> Stage {
        let (local, in_action) = (action.last_stage_id, action.in_action);
        let predictions = &mut self.state.lock().unwrap().predictions;
        if follows {
            predictions.stage_in_order(host.now(), skill, server, local, in_action, speed, &|shown| {
                replies::looks_same(host, shown, skill)
            })
        } else {
            predictions.stage(host.now(), skill, server, local, in_action, speed)
        }
    }
    fn server_end(
        &self,
        host: &Host,
        dispatch: &mut Dispatch,
        event: &Value,
    ) -> Result<Option<bool>> {
        if !host.me(event, "gameId") {
            return Ok(None);
        }
        let action = host.kernel.core.action_snap();
        let skill = id(&event["skill"]);
        if (tracks_replies(host.kernel.library.job(), skill)
            || replies::follows(host, host.kernel.library.job(), skill))
            && event["skill"]["type"] == 1
            && host.enabled(Some(skill))?
        {
            let server = id(&event["id"]);
            if host.kernel.library.job() == 3
                && host
                    .kernel
                    .tables
                    .typed(skill)
                    .is_some_and(|s| s.is_moving_charge)
            {
                let stop = {
                    let mut state = self.state.lock().unwrap();
                    let ended = state.charge.as_ref().is_some_and(|c| {
                        c.server == Some(server) && c.local == action.last_stage_id && !c.released
                    });
                    if ended {
                        state.charge = None;
                    }
                    ended
                };
                if stop {
                    self.stop_owned(dispatch, Some(action.last_stage_id))?;
                }
                return Ok(Some(false));
            }
            let owner = self.state.lock().unwrap().predictions.end(server);
            if owner.is_some_and(|local| !action.in_action || local != action.last_stage_id)
                || action.server_in_action == Some(true)
                    && action.server_stage_id != id(&event["id"])
            {
                return Ok(Some(false));
            }
        }
        if host.kernel.library.job() == 11 && [210150, 210151, 30840].contains(&skill) {
            let game_id = host.kernel.library.game_id();
            let server_id = id(&event["id"]);
            let known = self
                .state
                .lock()
                .unwrap()
                .ninja_reconciled_stages
                .iter()
                .find(|entry| {
                    entry.game_id == game_id
                        && entry.skill == skill
                        && entry.server_id == server_id
                })
                .copied();
            if let Some(entry) = known {
                if !action.in_action
                    || action.last_stage_id != entry.local_id
                    || action.last_stage_skill != skill
                {
                    return Ok(Some(false));
                }
                if entry.forwarded {
                    return Ok(None);
                }
            }
        }
        if !action.in_action {
            return Ok(None);
        }
        if event["skill"]["type"] == 2 {
            if host.enabled(None)? && action.last_stage_id != id(&event["id"]) {
                return Ok(Some(false));
            }
            return Ok(None);
        }
        if !host.enabled(Some(skill))? {
            return Ok(None);
        }
        if action.server_in_action == Some(true) && action.server_stage_id != id(&event["id"]) {
            return Ok(Some(false));
        }
        let kind = id(&event["type"]);
        if ![0, 1, 2, 3, 4, 5, 6, 10, 11, 34, 36, 51].contains(&kind)
            && !action.in_special_action
            && action.last_stage_skill_type != 2
            && host.enabled(Some(action.last_stage_skill))?
            && (kind as i32 != action.last_end_type
                || host.now() as f64 - action.last_end_time > host.kernel.packet_buffer(0.))
            && !(kind == 39 && action.in_action && skill != action.last_stage_skill)
        {
            host.end(
                dispatch,
                action.last_stage_skill,
                kind as i32,
                Some(point(&event["loc"])),
                kind != 28,
            )?;
        }
        let action = host.kernel.core.action_snap();
        let last_end_time = if action.last_end_time.is_finite() {
            action.last_end_time
        } else {
            0.
        };
        if host.now() as f64 - last_end_time
            <= host.kernel.packet_buffer(0.)
            && !action.in_action
            && !host
                .kernel
                .tables
                .typed(skill)
                .is_some_and(|data| data.is_moving_skill)
            && action.last_end_loc.is_some_and(|end_loc| {
                let p = point(&event["loc"]);
                (p.x - end_loc.x).hypot(p.y - end_loc.y) > 100.
            })
        {
            host.instant(dispatch, Some(event["loc"].clone()), event["w"].as_f64())?;
        }
        Ok(Some(false))
    }
    pub fn close(&self) {
        self.closed.store(true, Ordering::Release);
        self.reset_session();
        self.host.kernel.commands.remove("tracker");
    }
    pub fn send_raw(&self, dispatch: &mut Dispatch, name: &str, event: Value) -> Result<()> {
        self.send_raw_ref(dispatch, name, &event)
    }
    pub fn send_raw_ref(&self, dispatch: &mut Dispatch, name: &str, event: &Value) -> Result<()> {
        let previous = self.sending.swap(true, Ordering::AcqRel);
        let _guard = Sending(&self.sending, previous);
        self.host.send_ref(dispatch, name, event)?;
        Ok(())
    }
    fn send_raw_input(&self, dispatch: &mut Dispatch, input: &super::lancer_hits::Input) -> Result<()> {
        let previous = self.sending.swap(true, Ordering::AcqRel);
        let _guard = Sending(&self.sending, previous);
        if let Some(raw) = &input.raw {
            dispatch.write_raw_packet(true, raw.to_vec())?;
        } else {
            self.host.send_ref(dispatch, &input.name, &input.event)?;
        }
        Ok(())
    }
    pub fn bare(&self, name: &str, event: Value) -> Result<CastRequest> {
        Ok(CastRequest {
            input: self.helpers()?.hits.input(name, event, true, false),
            mark: None,
            zerk: None,
            lancer_block: None,
            lancer_entry: None,
            guard_release: None,
            chain_source: None,
            charge_source: None,
            release_owner: None,
            sorc_pending: None,
            sorc_release_owner: None,
            auto: None,
            flatten: None,
        })
    }
    pub fn data(&self, event: &Value) -> Result<Plan> {
        self.data_req(id(&event["skill"]), request(event))
    }
    fn data_req(&self, skill: u32, req: Request) -> Result<Plan> {
        let helpers = self.helpers()?;
        let mut plan = if let Some(plan) = helpers.qa.resolve(&self.host, skill)? {
            plan
        } else {
            self.host.evaluate(|e| e.new_skill(skill, req))?
        };
        if !plan.has("failed")
            && plan
                .skill
                .is_some_and(|skill| super::ninja_qa::supported(skill))
            && helpers.qa.handles(&self.host, plan.skill.unwrap())?
        {
            plan.flags.insert("ninjaQA", true);
        }
        Ok(plan)
    }
    pub fn evaluate(&self, event: &Value) -> Result<super::ninja_transitions::Decision> {
        let helpers = self.helpers()?;
        let req = request(event);
        let skill = id(&event["skill"]);
        let qa_plan = helpers.qa.resolve(&self.host, skill)?;
        let (plan, result, skill_delay) = self.host.evaluate(|e| {
            let mut plan = if let Some(plan) = qa_plan {
                plan
            } else {
                e.new_skill(skill, req)?
            };
            if !plan.has("failed")
                && plan
                    .skill
                    .is_some_and(|skill| super::ninja_qa::supported(skill))
                && helpers.qa.handles(&self.host, plan.skill.unwrap())?
            {
                plan.flags.insert("ninjaQA", true);
            }
            let result = e.can_cast_plan(&plan, req)?;
            let skill_delay = if plan.has("ninjaQA") {
                0
            } else {
                e.skill_delay(plan.skill.unwrap_or(0), req)?
            };
            Ok((plan, result, skill_delay))
        })?;
        let delay = self.delay_from(&plan, skill_delay, false, false);
        Ok(super::ninja_transitions::Decision {
            plan,
            result,
            delay,
        })
    }
    fn delay_req(&self, plan: &Plan, req: Request, prompt: bool) -> Result<f64> {
        if plan.has("ninjaQA") {
            return Ok(0.);
        }
        let skill_delay = self
            .host
            .evaluate(|e| e.skill_delay(plan.skill.unwrap_or(0), req))?;
        Ok(self.delay_from(plan, skill_delay, false, prompt))
    }
    /// `prompt` casts are repeated until answered, so they need no jitter margin.
    fn delay_from(&self, plan: &Plan, skill_delay: u64, skip: bool, prompt: bool) -> f64 {
        if plan.has("ninjaQA") {
            return 0.;
        }
        let margin = if prompt {
            0.
        } else {
            self.host.kernel.ping.values().1
        };
        let mut delay = margin
            + self.host.kernel.settings.delay()
            + skill_delay as f64;
        if !skip {
            if let Some(time) = plan.time.filter(|time| *time != 0. && !time.is_nan()) {
                delay -= time;
            }
        }
        let action = self.host.kernel.core.action_snap();
        if !action.in_action {
            let elapsed = self.host.now() as f64 - action.last_end_time;
            delay -= if elapsed.is_nan() { 0. } else { elapsed };
        } else if self.host.kernel.library.job() == 5
            && action.last_stage_skill / 10000 == 35
            && !plan.has("failed")
        {
            delay = delay.max(WINDSONG_BUFF - (self.host.now() as f64 - action.last_stage_time) + margin);
        }
        let delay = if prompt {
            delay.ceil()
        } else {
            (delay + 2.).floor()
        };
        if delay < 0. {
            0.
        } else {
            delay
        }
    }
    pub fn invalid(&self, cast: &CastRequest) -> Result<bool> {
        if self.closed.load(Ordering::Acquire)
            || !self.host.kernel.library.alive()
            || !self.host.kernel.can_cast()
        {
            return Ok(true);
        }
        let h = self.helpers()?;
        if let Some(owner) = cast.guard_release {
            let action = self.host.kernel.core.action_snap();
            if !action.in_action
                || action.last_stage_id != owner
                || self
                    .state
                    .lock()
                    .unwrap()
                    .generated_guard
                    .as_ref()
                    .is_none_or(|g| g.action != owner)
            {
                return Ok(true);
            }
        }
        if let Some(owner) = cast.release_owner {
            let action = self.host.kernel.core.action_snap();
            if !action.in_action
                || action.last_stage_id != owner
                || !self
                    .state
                    .lock()
                    .unwrap()
                    .charge
                    .as_ref()
                    .is_some_and(|c| c.local == owner && !c.released)
            {
                return Ok(true);
            }
        }
        if let Some(owner) = cast.sorc_release_owner {
            let action = self.host.kernel.core.action_snap();
            if !action.in_action || action.last_stage_id != owner {
                return Ok(true);
            }
        }
        if let Some(source) = cast.charge_source {
            let action = self.host.kernel.core.action_snap();
            if !action.in_action
                || action.last_stage_id != source
                || !self
                    .state
                    .lock()
                    .unwrap()
                    .charge
                    .as_ref()
                    .is_some_and(|c| c.local == source && c.allows(cast.input.skill()))
            {
                return Ok(true);
            }
        }
        if let Some(source) = cast.chain_source {
            let action = self.host.kernel.core.action_snap();
            if ((cast.lancer_entry.is_some() || cast.zerk.is_some())
                && (!action.in_action || action.last_stage_id != source))
                || self.state.lock().unwrap().predictions.invalid(source)
            {
                return Ok(true);
            }
        }
        if cast
            .lancer_entry
            .is_some_and(|ticket| !h.lancer.owns_start(ticket))
        {
            return Ok(true);
        }
        if let Some(ticket) = &cast.zerk {
            if !h.zerk.valid(&self.host, ticket)? {
                return Ok(true);
            }
        }
        Ok(!h.hits.valid(
            &self.host,
            cast.mark.as_ref().and_then(|mark| mark.ticket.as_ref()),
        )? || h
            .lancer
            .stale_block(cast.lancer_block.as_ref())
            || (if self.host.kernel.library.job() == 3 {
                &h.zerk_auto
            } else {
                &h.lancer_auto
            })
            .stale(
                &self.host,
                cast.auto.as_ref(),
                cast.input.press_opt() == Some(true),
            )?)
    }
    fn clean_deferred(&self) -> Result<()> {
        if !self.has_deferred.load(Ordering::Acquire) {
            return Ok(());
        }
        let deferred = self.state.lock().unwrap().deferred.clone();
        if deferred
            .as_ref()
            .map(|cast| self.invalid(cast))
            .transpose()?
            .unwrap_or(false)
        {
            let mut state = self.state.lock().unwrap();
            state.deferred = None;
            self.has_deferred.store(false, Ordering::Release);
            state.skip_adjust = false;
            state.grant_until = 0.;
        }
        Ok(())
    }
    pub fn install(self: &Arc<Self>, dispatch: &mut Dispatch) -> Result<()> {
        self.helpers()?;
        self.install_lancer(dispatch)?;
        for job in [1, 3] {
            let actor = self.clone();
            self.host.hook_ro_for_job(
                dispatch,
                job,
                "S_CANNOT_START_SKILL",
                options(-95., Some(false), None),
                move |host, dispatch, event, _| {
                    let skill = id(&event["skill"]);
                    if tracks_replies(job, skill) && host.enabled(Some(skill))? {
                        if job == 1 && actor.lancer_refused(dispatch, skill)? {
                            return Ok(Some(false));
                        }
                        let action = host.kernel.core.action_snap();
                        let mut state = actor.state.lock().unwrap();
                        let affected = if job == 3
                            && host
                                .kernel
                                .tables
                                .typed(skill)
                                .is_some_and(|s| s.is_moving_charge)
                        {
                            let rejected = state.charge.as_ref().is_some_and(|c| {
                                c.skill == skill && c.owns(action.last_stage_id) && c.rejected()
                            });
                            if rejected {
                                state.predictions.retire(action.last_stage_id);
                                state.charge = None;
                            }
                            rejected
                        } else {
                            state
                                .predictions
                                .reject(host.now(), skill, action.last_stage_id)
                        };
                        drop(state);
                        if affected && action.in_action {
                            if job == 1 {
                                actor.helpers()?.hits.clear(host, dispatch)?;
                            } else {
                                actor.helpers()?.zerk.cancel(host, dispatch)?;
                            }
                            actor.stop_owned(dispatch, Some(action.last_stage_id))?;
                        }
                    }
                    Ok(None)
                },
            )?;
        }
        let actor = self.clone();
        self.host.hook_ro(
            dispatch,
            "S_CANNOT_START_SKILL",
            options(-95., Some(false), None),
            move |host, _, event, _| {
                let skill = id(&event["skill"]);
                if replies::follows(host, host.kernel.library.job(), skill)
                    && host.enabled(Some(skill))?
                {
                    actor.refused(skill)?;
                } else {
                    actor.charge_refused(skill)?;
                }
                Ok(None)
            },
        )?;
        let actor = self.clone();
        self.host.hook_ro_for_job(
            dispatch,
            sorcerer_arcane_pulse::SORCERER,
            "S_CANNOT_START_SKILL",
            options(-95., Some(false), None),
            move |_host, dispatch, event, _| {
                if !actor.has_sorc_ap.load(Ordering::Acquire) {
                    return Ok(None);
                }
                let skill = id(&event["skill"]);
                if !sorcerer_arcane_pulse::is_arcane_pulse_family(skill) {
                    return Ok(None);
                }
                let stop_local = {
                    let mut state = actor.state.lock().unwrap();
                    let Some(g) = state.sorc_ap.as_ref() else {
                        actor.has_sorc_ap.store(false, Ordering::Release);
                        return Ok(None);
                    };
                    match g.phase {
                        SorcApPhase::Pending { .. } if g.skill == skill => {
                            actor.set_sorc_ap(&mut state, None);
                            None
                        }
                        SorcApPhase::Charging {
                            local_id,
                            server_confirmed: false,
                            ..
                        } if g.skill == skill => {
                            actor.set_sorc_ap(&mut state, None);
                            Some(local_id)
                        }
                        SorcApPhase::Releasing { .. } => {
                            actor.set_sorc_ap(&mut state, None);
                            None
                        }
                        _ => None,
                    }
                };
                if let Some(local_id) = stop_local {
                    actor.stop_owned(dispatch, Some(local_id))?;
                }
                Ok(None)
            },
        )?;
        self.host.hook_ro_for_job(
            dispatch,
            5,
            "S_ACTION_STAGE",
            options(-95., Some(false), None),
            move |host, _, event, _| {
                if id(&event["skill"]) / 10000 == 34 && host.me(event, "gameId") {
                    host.kernel.effects.wind_walk.started(host.now());
                }
                Ok(None)
            },
        )?;
        let actor = self.clone();
        self.host.hook_ro_for_job(
            dispatch,
            5,
            "S_CANNOT_START_SKILL",
            options(-95., Some(false), None),
            move |host, dispatch, event, _| {
                if id(&event["skill"]) / 10000 == 34 && host.kernel.effects.wind_walk.refused(host.now()) {
                    let action = host.kernel.core.action_snap();
                    if action.in_action && action.last_stage_skill / 10000 == 34 {
                        actor.stop_owned(dispatch, Some(action.last_stage_id))?;
                    }
                }
                Ok(None)
            },
        )?;
        let actor = self.clone();
        self.host.hook_ro_for_job(
            dispatch,
            11,
            "S_CANNOT_START_SKILL",
            options(-95., Some(false), None),
            move |host, _, event, _| {
                let skill = id(&event["skill"]);
                if skill / 10000 == 21 {
                    actor.state.lock().unwrap().first_throw = None;
                }
                if !is_leaves_input(skill) {
                    return Ok(None);
                }
                let game_id = host.kernel.library.game_id();
                let (rejected_pending, timer) = {
                    let mut state = actor.state.lock().unwrap();
                    let is_relayed = state.early_leaves.as_ref().is_some_and(|pending| {
                        pending.game_id == game_id && pending.phase == EarlyLeavesPhase::Relayed
                    });
                    if is_relayed {
                        let pending = state.early_leaves.take().unwrap();
                        actor.has_early_leaves.store(false, Ordering::Release);
                        if let Some(pt) = pending.pair_time {
                            state.rejected_leaves_pair =
                                Some(state.rejected_leaves_pair.map_or(pt, |prev| prev.max(pt)));
                        }
                        if state.unpredicted_leaves.is_some_and(|u| {
                            u.game_id == game_id && u.last_stage_id == pending.owner_local_id
                        }) {
                            state.unpredicted_leaves = None;
                        }
                        (Some(pending), state.early_leaves_timer.take())
                    } else {
                        (None, None)
                    }
                };
                host.cancel(timer);
                if let Some(pending) = rejected_pending {
                    actor.log_leaves_decision(
                        "rejected",
                        skill,
                        30840,
                        pending.owner_local_id,
                        pending.owner_server_id,
                    );
                }
                Ok(None)
            },
        )?;
        let actor = self.clone();
        self.host.hook_ro_for_job(
            dispatch,
            3,
            "S_GRANT_SKILL",
            options(-6., Some(false), Some(false)),
            move |host, dispatch, event, _| {
                let skill = id(&event["skill"]);
                if !host.enabled(Some(skill))? {
                    return Ok(None);
                }
                let action = host.kernel.core.action_snap();
                let mut state = actor.state.lock().unwrap();
                let Some(c) = state.charge.as_mut().filter(|c| c.matches(skill)) else {
                    return Ok(None);
                };
                if !action.in_action
                    || !c.owns(action.last_stage_id)
                    || (!c.released && c.server.is_none())
                {
                    return Ok(Some(false));
                }
                if c.grant(skill) {
                    return Ok(Some(false));
                }
                // If a different variant was already started, give the real
                // grant back to the client and retire only the wrong visual.
                let wrong = c.attack.take();
                if let Some(local) = wrong {
                    state.predictions.retire(local);
                    state.predictions.missed(
                        skill,
                        skill,
                        local,
                        action.server_stage_id,
                        host.now()
                            .saturating_add(host.kernel.packet_buffer(250.) as u64),
                    );
                    state.charge = None;
                }
                drop(state);
                if let Some(local) = wrong {
                    actor.stop_owned(dispatch, Some(local))?;
                }
                Ok(None)
            },
        )?;
        for name in [
            "C_START_SKILL",
            "C_START_TARGETED_SKILL",
            "C_START_COMBO_INSTANT_SKILL",
            "C_START_INSTANCE_SKILL",
            "C_START_INSTANCE_SKILL_EX",
            "C_PRESS_SKILL",
            "C_NOTIMELINE_SKILL",
        ] {
            let actor = self.clone();
            let layout = self.host.flat_layout(dispatch, name)?;
            let f_skill = layout.as_deref().and_then(|l| l.field("skill"));
            let f_press = layout.as_deref().and_then(|l| l.field("press"));
            let f_cont = layout.as_deref().and_then(|l| l.field("continue"));
            let f_unkn3 = layout.as_deref().and_then(|l| l.field("unkn3"));
            self.host.hook_lazy_ro(
                dispatch,
                name,
                options(-5., None, Some(false)),
                move |_, dispatch, view, fake| {
                    actor.start_input_view(
                        dispatch, name, view, fake, f_skill, f_press, f_cont, f_unkn3,
                    )
                },
            )?;
        }
        let actor = self.clone();
        self.host.hook_ro(
            dispatch,
            "C_CANCEL_SKILL",
            options(-5., Some(false), Some(false)),
            move |host, dispatch, event, _| {
                if [210100, 210111, 210113].contains(&id(&event["skill"])) {
                    actor.state.lock().unwrap().queued = None;
                    actor.has_queued.store(false, Ordering::Release);
                }
                if host.kernel.library.job() == 11 {
                    actor.state.lock().unwrap().first_throw = None;
                }
                if actor.has_early_leaves.load(Ordering::Acquire) {
                    actor.cancel_early_leaves(None, false, "cancelled")?;
                }
                if !host.enabled(Some(id(&event["skill"])))? {
                    return Ok(None);
                }
                let action = host.kernel.core.action_snap();
                let skill = action.last_stage_skill;
                if skill == 0
                    || host.evaluate(|e| Ok(e.cancel_with_type(skill, id(&event["type"]))))?
                        != Some(true)
                {
                    return Ok(None);
                }
                let kind = if host.kernel.library.job() == 5 && skill / 10000 == 7 {
                    25
                } else {
                    id(&event["type"]) as i32
                };
                host.end(dispatch, skill, kind, None, false)?;
                let gen = {
                    let mut state = actor.state.lock().unwrap();
                    state.expected_end = Some(id(&event["type"]) as i32);
                    state.generation
                };
                let event = event.clone();
                let cancel_actor = actor.clone();
                host.timer(host.kernel.ping.values().1, move |host, dispatch| {
                    if cancel_actor.closed.load(Ordering::Acquire)
                        || cancel_actor.state.lock().unwrap().generation != gen
                        || !host.kernel.library.alive()
                    {
                        return Ok(());
                    }
                    host.send_ref(dispatch, "C_CANCEL_SKILL", &event)?;
                    Ok(())
                })?;
                Ok(Some(false))
            },
        )?;
        let actor = self.clone();
        let st_layout = self.host.flat_layout(dispatch, "S_ACTION_STAGE")?;
        let f_st_gid = st_layout.as_deref().and_then(|l| l.field("gameId"));
        let f_st_skill = st_layout.as_deref().and_then(|l| l.field("skill"));
        let f_st_stage = st_layout.as_deref().and_then(|l| l.field("stage"));
        let f_st_id = st_layout.as_deref().and_then(|l| l.field("id"));
        let f_st_speed = st_layout.as_deref().and_then(|l| l.field("speed"));
        self.host.hook_lazy_ro(
            dispatch,
            "S_ACTION_STAGE",
            options(-5., Some(false), Some(false)),
            move |host, dispatch, view, _| {
                if let Some(r) = view.flat_header() {
                    if !f_st_gid
                        .and_then(|f| r.read_u64(f))
                        .is_some_and(|g| host.kernel.library.is_me(g))
                    {
                        return Ok(None);
                    }
                    if !host.enabled(None)? {
                        return Ok(None);
                    }
                    let skill_raw = f_st_skill.and_then(|f| r.read_skill(f));
                    let skill = skill_raw
                        .map(|s| s.id)
                        .or_else(|| f_st_skill.and_then(|f| r.read_u32(f)))
                        .unwrap_or(0);
                    let skill_type = skill_raw.map(|s| s.kind).unwrap_or(0);
                    let stage = f_st_stage.and_then(|f| r.read_u32(f)).unwrap_or(0);
                    let server_id = f_st_id.and_then(|f| r.read_u32(f)).unwrap_or(0);
                    let job = host.kernel.library.job();
                    if skill_type == 1 && host.enabled(Some(skill))? {
                        let action = host.kernel.core.action_snap();
                        if job == sorcerer_arcane_pulse::SORCERER
                            && actor.has_sorc_ap.load(Ordering::Acquire)
                        {
                            if let Some(g) = actor.state.lock().unwrap().sorc_ap.as_mut() {
                                g.confirm_server_stage(skill, server_id);
                            }
                        }
                        actor.charge_started(skill, server_id);
                        if job == 3 && tracks_replies(job, skill) {
                            if let Some(c) = actor
                                .state
                                .lock()
                                .unwrap()
                                .charge
                                .as_mut()
                                .filter(|c| c.owns(action.last_stage_id))
                            {
                                c.stage(skill, server_id);
                            }
                            if host
                                .kernel
                                .tables
                                .typed(skill)
                                .is_some_and(|s| s.is_moving_charge)
                            {
                                return Ok(Some(false));
                            }
                        }
                        let is_slayer_ohs = job == 2
                            && stage == 0
                            && skill / 10000 == 8
                            && matches!(skill % 100, 0 | 30);
                        if !is_slayer_ohs {
                            let follows = replies::follows(host, job, skill);
                            if (follows || tracks_replies(job, skill)) && stage == 0 {
                                let server_speed = actor
                                    .stage_speed_is_real(skill)
                                    .then(|| {
                                        f_st_speed.and_then(|f| r.read_f64(f)).unwrap_or(f64::NAN)
                                    })
                                    .filter(|s| s.is_finite() && *s > 0.);
                                let reply = actor
                                    .reply(host, follows, skill, server_id, &action, server_speed);
                                match reply {
                                    Stage::Predicted
                                        if !(action.in_action
                                            && action.last_stage_skill_type == 2) =>
                                    {
                                        actor.sync_server_start(server_id)?;
                                        return Ok(Some(false));
                                    }
                                    Stage::Predicted => {
                                        let ver = view.version();
                                        let fields = view.parsed(dispatch)?;
                                        let event = crate::game_model::shared_packet(
                                            dispatch, ver, fields,
                                        );
                                        let end_type = end_type_for_current(&action, 9);
                                        host.end(
                                            dispatch,
                                            action.last_stage_skill,
                                            end_type,
                                            Some(point(&event["loc"])),
                                            false,
                                        )?;
                                        actor.adopt(dispatch, (*event).clone())?;
                                        let local =
                                            host.kernel.core.action_snap().last_stage_id;
                                        actor.state.lock().unwrap().predictions.adopted(
                                            server_id,
                                            local,
                                            server_speed,
                                        );
                                        return Ok(Some(false));
                                    }
                                    Stage::Speed => {
                                        let ver = view.version();
                                        let fields = view.parsed(dispatch)?;
                                        let event = crate::game_model::shared_packet(
                                            dispatch, ver, fields,
                                        );
                                        actor.sync_server_start(server_id)?;
                                        actor.sync_server_speed(&event, true)?;
                                        return Ok(Some(false));
                                    }
                                    Stage::Correct => {
                                        let ver = view.version();
                                        let fields = view.parsed(dispatch)?;
                                        let event = crate::game_model::shared_packet(
                                            dispatch, ver, fields,
                                        );
                                        if job == 1 {
                                            actor.helpers()?.hits.clear(host, dispatch)?;
                                        } else if job == 3 {
                                            actor.helpers()?.zerk.cancel(host, dispatch)?;
                                        }
                                        actor.adopt(dispatch, (*event).clone())?;
                                        let local =
                                            host.kernel.core.action_snap().last_stage_id;
                                        actor.state.lock().unwrap().predictions.adopted(
                                            server_id,
                                            local,
                                            server_speed,
                                        );
                                        return Ok(Some(false));
                                    }
                                    Stage::Unknown => {}
                                }
                            }
                            // Fast path for non-tracked predicted classes when no adoption/chain-end applies.
                            let is_ninja_reconciled =
                                job == 11 && [210150, 210151, 30840].contains(&skill);
                            let needs_adopt = stage == 0
                                && action.in_action
                                && (action.in_special_action
                                    || action.last_stage_skill_type == 2
                                    || !host.enabled(Some(action.last_stage_skill))?);
                            let needs_end4 = job != 9 && stage == 0 && action.server_end_type == 4;
                            if !is_ninja_reconciled && !needs_adopt && !needs_end4 {
                                return Ok(Some(false));
                            }
                        }
                    }
                }
                let ver = view.version();
                let fields = view.parsed(dispatch)?;
                if !fields
                    .get("gameId")
                    .and_then(FieldValue::as_u64)
                    .is_some_and(|g| host.kernel.library.is_me(g))
                {
                    return Ok(None);
                }
                let event = crate::game_model::shared_packet(dispatch, ver, fields);
                actor.server_stage(host, dispatch, &event)
            },
        )?;
        let actor = self.clone();
        let ae_layout = self.host.flat_layout(dispatch, "S_ACTION_END")?;
        let f_ae_gid = ae_layout.as_deref().and_then(|l| l.field("gameId"));
        let f_ae_skill = ae_layout.as_deref().and_then(|l| l.field("skill"));
        let f_ae_id = ae_layout.as_deref().and_then(|l| l.field("id"));
        let f_ae_type = ae_layout.as_deref().and_then(|l| l.field("type"));
        let f_ae_loc = ae_layout.as_deref().and_then(|l| l.field("loc"));
        let f_ae_w = ae_layout.as_deref().and_then(|l| l.field("w"));
        self.host.hook_lazy_ro(
            dispatch,
            "S_ACTION_END",
            options(-5., Some(false), Some(false)),
            move |host, dispatch, view, _| {
                if let Some(r) = view.flat_header() {
                    if !f_ae_gid
                        .and_then(|f| r.read_u64(f))
                        .is_some_and(|g| host.kernel.library.is_me(g))
                    {
                        return Ok(None);
                    }
                    let skill_raw = f_ae_skill.and_then(|f| r.read_skill(f));
                    let skill = skill_raw
                        .map(|s| s.id)
                        .or_else(|| f_ae_skill.and_then(|f| r.read_u32(f)))
                        .unwrap_or(0);
                    let skill_type = skill_raw.map(|s| s.kind).unwrap_or(0);
                    let server = f_ae_id.and_then(|f| r.read_u32(f)).unwrap_or(0);
                    let kind = f_ae_type.and_then(|f| r.read_u32(f)).unwrap_or(0);
                    let loc = f_ae_loc.and_then(|f| r.read_vec3(f));
                    let w = f_ae_w.and_then(|f| r.read_f64(f));
                    return actor.server_end_fast(
                        host, dispatch, skill, skill_type, server, kind, loc, w,
                    );
                }
                let ver = view.version();
                let fields = view.parsed(dispatch)?;
                if !fields
                    .get("gameId")
                    .and_then(FieldValue::as_u64)
                    .is_some_and(|g| host.kernel.library.is_me(g))
                {
                    return Ok(None);
                }
                let event = crate::game_model::shared_packet(dispatch, ver, fields);
                actor.server_end(host, dispatch, &event)
            },
        )?;
        for (name, connect) in [("S_CONNECT_SKILL_ARROW", true), ("S_GRANT_SKILL", false)] {
            let actor = self.clone();
            let host = self.host.clone();
            self.host.runtime.clone().hook_event(
                &self.host.owner,
                dispatch,
                name,
                options(-5., Some(false), Some(false)),
                move |_, _| {
                    let state = actor.state.lock().unwrap();
                    if !connect && host.kernel.library.job() == 3 && state.charge.is_some() {
                        return None;
                    }
                    if (if connect {
                        state.connect_until
                    } else {
                        state.grant_until
                    }) > host.now() as f64
                    {
                        Some(false)
                    } else {
                        None
                    }
                },
            )?;
        }
        let actor = self.clone();
        self.host.hook_ro_me(
            dispatch,
            "S_USER_STATUS",
            "gameId",
            options(-100., Some(false), Some(false)),
            move |host, _, event, _| {
                if !host.kernel.library.in_combat() && event["status"] == 1 {
                    actor.state.lock().unwrap().samples.clear();
                }
                Ok(None)
            },
        )?;
        let actor = self.clone();
        self.host.hook_ro_me(
            dispatch,
            "S_INSTANT_MOVE",
            "gameId",
            options(-100., Some(false), Some(false)),
            move |host, _, event, _| {
                if host.me(event, "gameId") {
                    let cached = host.kernel.core.last_instant_shared();
                    if host.now() as f64 - cached["_time"].as_f64().unwrap_or(0.)
                        <= host.kernel.packet_buffer(250.)
                        && super::host::distance(&event["loc"], &cached["loc"]) < 35.
                    {
                        return Ok(None);
                    }
                    actor.state.lock().unwrap().end_location = Some(event["loc"].clone());
                }
                Ok(None)
            },
        )?;
        let actor = self.clone();
        self.host.hook_ro_me(
            dispatch,
            "S_CREATURE_LIFE",
            "gameId",
            options(100., None, Some(false)),
            move |host, dispatch, event, _| {
                if !host.me(event, "gameId") || event["alive"] == true {
                    return Ok(None);
                }
                actor.reset_requests();
                let action = host.kernel.core.action_snap();
                if host.enabled(None)? && action.in_action {
                    host.end(
                        dispatch,
                        action.last_stage_skill,
                        699,
                        Some(point(&event["loc"])),
                        false,
                    )?;
                }
                Ok(None)
            },
        )?;
        let actor = self.clone();
        self.host.hook_ro_me(
            dispatch,
            "S_DEFEND_SUCCESS",
            "gameId",
            options(100., Some(false), Some(false)),
            move |host, dispatch, event, _| {
                if !host.me(event, "gameId") {
                    return Ok(None);
                }
                let last = host.kernel.core.last_latest_shared();
                let skill = id(&last["skill"]);
                let action = host.kernel.core.action_snap();
                if action.in_action && action.last_stage_skill / 10000 == skill / 10000 {
                    return Ok(None);
                }
                if !host
                    .kernel
                    .tables
                    .typed(skill)
                    .is_some_and(|data| data.only_after_defence_success)
                    || n(&last["_time"]) + host.kernel.ping.values().0 / 2.
                        <= host.now() as f64 - host.kernel.ping.values().0 / 2.
                {
                    return Ok(None);
                }
                let name = last["_name"]
                    .as_str()
                    .context("Defensive request has no name")?
                    .to_owned();
                actor.execute(
                    dispatch,
                    actor.bare(&name, (*last).clone())?,
                    Plan {
                        skill: None,
                        time: None,
                        kind: None,
                        code: None,
                        flags: Default::default(),
                    },
                    None,
                    false,
                )?;
                Ok(None)
            },
        )?;
        let actor = self.clone();
        self.host.reset_hooks(dispatch, move |_, _| {
            actor.reset_session();
            Ok(())
        })?;
        let actor = self.clone();
        self.host.hook_lazy_ro(
            dispatch,
            "S_ACTION_STAGE",
            options(100., Some(true), Some(false)),
            move |host, dispatch, view, _| {
                if !actor.has_queued.load(Ordering::Acquire)
                    && !actor.has_early_leaves.load(Ordering::Acquire)
                {
                    return Ok(None);
                }
                let action_id = if let Some(r) = view.flat_header() {
                    if !f_st_gid
                        .and_then(|f| r.read_u64(f))
                        .is_some_and(|g| host.kernel.library.is_me(g))
                    {
                        return Ok(None);
                    }
                    f_st_id.and_then(|f| r.read_u32(f)).unwrap_or(0)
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
                let cancel_timer = {
                    let mut state = actor.state.lock().unwrap();
                    if state
                        .queued
                        .as_ref()
                        .is_some_and(|queued| queued.owner != action_id)
                    {
                        state.queued = None;
                        actor.has_queued.store(false, Ordering::Release);
                    }
                    if state
                        .early_leaves
                        .as_ref()
                        .is_some_and(|pending| pending.owner_local_id != action_id)
                    {
                        state.early_leaves = None;
                        actor.has_early_leaves.store(false, Ordering::Release);
                        state.early_leaves_timer.take()
                    } else {
                        None
                    }
                };
                host.cancel(cancel_timer);
                Ok(None)
            },
        )?;
        let actor = self.clone();
        self.host.hook_ro_for_job(
            dispatch,
            11,
            "S_ACTION_STAGE",
            options(110., Some(false), None),
            move |host, dispatch, event, _| {
                if !host.me(event, "gameId") {
                    return Ok(None);
                }
                actor.state.lock().unwrap().first_throw = None;
                if !actor.has_early_leaves.load(Ordering::Acquire) {
                    return Ok(None);
                }
                let skill = id(&event["skill"]);
                let server_id = id(&event["id"]);
                let action = host.kernel.core.action_snap();
                let (cancel_timer, check_release) = {
                    let mut state = actor.state.lock().unwrap();
                    let Some(pending) = state.early_leaves.as_mut() else {
                        actor.has_early_leaves.store(false, Ordering::Release);
                        return Ok(None);
                    };
                    if same_harmony_shuriken_tier(skill, pending.owner_skill)
                        && action.last_stage_id == pending.owner_local_id
                    {
                        if server_id != 0 {
                            pending.owner_server_id = Some(server_id);
                        }
                        (None, pending.phase == EarlyLeavesPhase::Held)
                    } else if skill != 30840 {
                        state.early_leaves = None;
                        actor.has_early_leaves.store(false, Ordering::Release);
                        (state.early_leaves_timer.take(), false)
                    } else {
                        (None, false)
                    }
                };
                host.cancel(cancel_timer);
                if check_release {
                    actor.try_release_early_leaves(dispatch)?;
                }
                Ok(None)
            },
        )?;
        let actor = self.clone();
        self.host.hook_lazy_ro(
            dispatch,
            "S_ACTION_END",
            options(100., None, Some(false)),
            move |host, dispatch, view, _| {
                if !actor.has_sorc_ap.load(Ordering::Acquire)
                    || host.kernel.library.job() != sorcerer_arcane_pulse::SORCERER
                {
                    return Ok(None);
                }
                let end_id = if let Some(r) = view.flat_header() {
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
                let action = host.kernel.core.action_snap();
                let mut state = actor.state.lock().unwrap();
                let clear = state.sorc_ap.as_ref().is_some_and(|g| match g.phase {
                    SorcApPhase::Pending { .. } => false,
                    SorcApPhase::Charging { local_id, .. }
                    | SorcApPhase::Releasing { local_id } => {
                        end_id == local_id
                            || !action.in_action
                            || action.last_stage_id != local_id
                    }
                });
                if clear {
                    actor.set_sorc_ap(&mut state, None);
                }
                Ok(None)
            },
        )?;
        let actor = self.clone();
        self.host.hook_ro_for_job(
            dispatch,
            11,
            "S_ACTION_END",
            options(100., None, None),
            move |host, dispatch, event, fake| {
                if !host.me(event, "gameId") {
                    return Ok(None);
                }
                if !fake {
                    actor.heart_ended(dispatch, event)?;
                }
                if !actor.has_early_leaves.load(Ordering::Acquire) {
                    return Ok(None);
                }
                let end_id = id(&event["id"]);
                let end_type = id(&event["type"]);
                let cancel_timer = {
                    let mut state = actor.state.lock().unwrap();
                    if state.early_leaves.as_ref().is_some_and(|pending| {
                        end_type != 0
                            && (pending.owner_local_id == end_id
                                || pending.owner_server_id == Some(end_id))
                    }) {
                        state.early_leaves = None;
                        actor.has_early_leaves.store(false, Ordering::Release);
                        state.early_leaves_timer.take()
                    } else {
                        None
                    }
                };
                host.cancel(cancel_timer);
                Ok(None)
            },
        )?;
        for name in ["S_ABNORMALITY_BEGIN", "S_ABNORMALITY_REFRESH"] {
            let actor = self.clone();
            self.host.hook_ro_me_for_job(
                dispatch,
                11,
                name,
                "target",
                options(110., Some(false), None),
                move |host, dispatch, event, _| {
                    let abnorm_id = id(&event["id"]);
                    if abnorm_id == 10154480 {
                        if let Some(entry) =
                            host.kernel.effects.abnormality_entry(10154480, true)
                        {
                            let mut state = actor.state.lock().unwrap();
                            state.harmony_begin = Some(entry.time);
                            state.harmony_game_id = host.kernel.library.game_id();
                        }
                    } else if abnorm_id == 10154352
                        && actor.has_early_leaves.load(Ordering::Acquire)
                    {
                        actor.try_release_early_leaves(dispatch)?;
                    }
                    Ok(None)
                },
            )?;
        }
        for name in [
            "S_DECREASE_COOLTIME_SKILL",
            "S_START_COOLTIME_SKILL",
            "S_CREST_MESSAGE",
        ] {
            let actor = self.clone();
            self.host.hook_ro_for_job(
                dispatch,
                11,
                name,
                options(110., Some(false), None),
                move |_, dispatch, event, _| {
                    if !actor.has_early_leaves.load(Ordering::Acquire) {
                        return Ok(None);
                    }
                    if name == "S_CREST_MESSAGE" && id(&event["type"]) != 6 {
                        return Ok(None);
                    }
                    actor.try_release_early_leaves(dispatch)?;
                    Ok(None)
                },
            )?;
        }
        let actor = self.clone();
        self.host.runtime.clone().on(
            &self.host.owner,
            "prediction.action.reaction",
            false,
            move |_, dispatch, reaction| {
                actor.reset_requests();
                let action = actor.host.kernel.core.action_snap();
                if reaction["push"] != true
                    && reaction["animSeq"]
                        .as_array()
                        .is_some_and(|seq| !seq.is_empty())
                    && action.in_action
                {
                    let end_type = end_type_for_current(&action, 9);
                    actor.host.end(
                        dispatch,
                        action.last_stage_skill,
                        end_type,
                        Some(point(&reaction["loc"])),
                        true,
                    )?;
                }
                Ok(())
            },
        )?;
        let actor = Arc::downgrade(self);
        self.host.kernel.commands.add("tracker",Arc::new(move|dispatch,_|{
            let actor=actor.upgrade().context("Prediction tracker is closed")?;let state=actor.state.lock().unwrap();let count=state.samples.len();let mut delay=0.;let mut jitter=0.;let mut chain=0.;let mut chains=0;
            for sample in state.samples.iter(){delay+=sample.delay;jitter+=sample.jitter;if let Some(excess)=sample.excess{chains+=1;chain+=excess.max(0.);}}
            let average=|sum:f64,count:usize|if count==0{0.}else{(sum/count as f64*100.).floor()/100.};let message=format!("\nAfter {count} skills.\nAverage jitter: {}\nAverage delay: {}\nAverage chain delay: {}",crate::js_number::display(average(jitter,count)),crate::js_number::display(average(delay,count)),crate::js_number::display(average(chain,chains)));drop(state);actor.host.kernel.commands.message(dispatch,&message)
        }));
        Ok(())
    }
    fn reset_requests(&self) {
        self.stop_animation();
        let (early_timer, ohs_convert_timer, ohs_rescue_timer) = {
            let mut state = self.state.lock().unwrap();
            state.generation = state.generation.wrapping_add(1);
            state.first_throw = None;
            state.first_leaves_at = None;
            state.queued = None;
            state.early_leaves = None;
            state.unpredicted_leaves = None;
            state.deferred = None;
            state.predictions = Prediction::default();
            state.lancer = lancer::Lancer::default();
            state.charge = None;
            state.sorc_ap = None;
            state.slayer_ohs = None;
            state.last_slayer_ohs_input = None;
            state.last_rescued_slow_ohs_server_id = None;
            state.generated_guard = None;
            self.has_queued.store(false, Ordering::Release);
            self.has_early_leaves.store(false, Ordering::Release);
            self.has_deferred.store(false, Ordering::Release);
            self.has_guard.store(false, Ordering::Release);
            self.has_owed.store(false, Ordering::Release);
            self.has_sorc_ap.store(false, Ordering::Release);
            state.count = 0;
            state.signature = None;
            state.arrived = 0.;
            state.estimate = 0.;
            state.expected_skill = None;
            state.expected_end = None;
            state.end_location = None;
            state.connect_until = 0.;
            state.grant_until = 0.;
            state.skip_adjust = false;
            state.increment = false;
            (
                state.early_leaves_timer.take(),
                state.slayer_ohs_convert_timer.take(),
                state.slayer_ohs_rescue_timer.take(),
            )
        };
        self.host.cancel(early_timer);
        self.host.cancel(ohs_convert_timer);
        self.host.cancel(ohs_rescue_timer);
    }
    fn clear_slayer_ohs(&self) {
        let (convert_timer, rescue_timer) = {
            let mut state = self.state.lock().unwrap();
            state.slayer_ohs = None;
            (
                state.slayer_ohs_convert_timer.take(),
                state.slayer_ohs_rescue_timer.take(),
            )
        };
        self.host.cancel(convert_timer);
        self.host.cancel(rescue_timer);
    }
    fn schedule_slayer_ohs_convert(
        self: &Arc<Self>,
        local_id: u32,
        input: Input,
        gen: u64,
    ) -> Result<()> {
        let actor = self.clone();
        let timer = self.host.timer(1., move |host, dispatch| {
            if actor.closed.load(Ordering::Acquire)
                || host.kernel.library.job() != 2
                || !host.kernel.library.alive()
                || !host.kernel.can_cast()
                || !host.kernel.settings.easy_ohs()
                || !host.enabled(Some(input.skill()))?
                || !host.kernel.effects.has_abnormality(301604, false)
            {
                return Ok(());
            }
            let action = host.kernel.core.action_snap();
            if !action.in_action || action.last_stage_id != local_id {
                return Ok(());
            }
            let should_send = {
                let mut state = actor.state.lock().unwrap();
                if state.generation != gen {
                    false
                } else if let Some(ohs) = state
                    .slayer_ohs
                    .as_mut()
                    .filter(|ohs| ohs.local_id == local_id && ohs.confirmed_server_id.is_none())
                {
                    ohs.convert_sent = true;
                    state.slayer_ohs_convert_timer = None;
                    true
                } else {
                    false
                }
            };
            if should_send {
                actor.send_raw_input(dispatch, &input)?;
            }
            Ok(())
        })?;
        let cancel = {
            let mut state = self.state.lock().unwrap();
            if state.generation == gen
                && state
                    .slayer_ohs
                    .as_ref()
                    .is_some_and(|ohs| ohs.local_id == local_id && ohs.confirmed_server_id.is_none())
            {
                state.slayer_ohs_convert_timer.replace(timer)
            } else {
                Some(timer)
            }
        };
        self.host.cancel(cancel);
        Ok(())
    }
    fn handle_slayer_ohs_confirm(
        self: &Arc<Self>,
        host: &Host,
        event: &Value,
        action: &super::state::ActionState,
    ) -> Result<bool> {
        let skill = id(&event["skill"]);
        let server_id = id(&event["id"]);
        let (matched, convert_timer, rescue_timer) = {
            let mut state = self.state.lock().unwrap();
            if let Some(ohs) = state.slayer_ohs.as_mut().filter(|ohs| {
                action.in_action
                    && action.last_stage_id == ohs.local_id
                    && action.last_stage_skill == skill
                    && ohs.skill == skill
                    && server_id != 0
                    && server_id != ohs.previous_server_id
                    && ohs.confirmed_server_id.is_none()
            }) {
                ohs.confirmed_server_id = Some(server_id);
                (
                    true,
                    state.slayer_ohs_convert_timer.take(),
                    state.slayer_ohs_rescue_timer.take(),
                )
            } else if action.in_action && action.last_stage_skill == skill {
                (false, None, state.slayer_ohs_rescue_timer.take())
            } else {
                (false, None, None)
            }
        };
        self.host.cancel(convert_timer);
        self.host.cancel(rescue_timer);
        if matched {
            self.sync_server_speed(event, true)?;
            if let Some(ping) = host.kernel.ping.typical() {
                let lag = host.now() as f64 - action.last_stage_time - ping;
                if lag > 10.
                    && host
                        .kernel
                        .core
                        .delay_action_start(action.last_stage_id, lag.min(300.) as u64)
                {
                    let speed = host.kernel.core.action_snap().speed_real;
                    self.resync_timers(speed, true)?;
                }
            }
            return Ok(true);
        }
        Ok(action.in_action && action.last_stage_skill == skill)
    }
    fn handle_slayer_slow_ohs(
        self: &Arc<Self>,
        host: &Host,
        event: &Value,
        action: &super::state::ActionState,
    ) -> Result<bool> {
        let skill = id(&event["skill"]);
        if !host.kernel.settings.easy_ohs()
            || !host.enabled(Some(skill))?
            || !(host.kernel.effects.has_abnormality(301604, true)
                || host.kernel.effects.has_abnormality(301604, false))
        {
            return Ok(false);
        }
        let server_id = id(&event["id"]);
        let now = host.now();
        let (plan, gen) = {
            let mut state = self.state.lock().unwrap();
            let gen = state.generation;
            let convert_in_flight = state.slayer_ohs_convert_timer.is_some();
            if let Some(ohs) = state.slayer_ohs.as_mut().filter(|ohs| {
                action.in_action
                    && action.last_stage_id == ohs.local_id
                    && action.last_stage_skill / 10000 == 8
                    && ohs.confirmed_server_id.is_none()
            }) {
                if server_id != 0 && ohs.rescued_server_id == Some(server_id) {
                    return Ok(true);
                }
                ohs.rescued_server_id = (server_id != 0).then_some(server_id);
                let delay = if ohs.convert_sent || convert_in_flight {
                    8.
                } else {
                    1.
                };
                (Some((ohs.input.clone(), delay, Some(ohs.local_id))), gen)
            } else if let Some((_, saved)) = state
                .last_slayer_ohs_input
                .as_ref()
                .filter(|(ts, _)| now.saturating_sub(*ts) <= 1000)
                .cloned()
            {
                if server_id != 0 && state.last_rescued_slow_ohs_server_id == Some(server_id) {
                    return Ok(true);
                }
                state.last_rescued_slow_ohs_server_id = (server_id != 0).then_some(server_id);
                (Some((saved, 1., None)), gen)
            } else {
                (None, gen)
            }
        };
        let Some((input, delay, expected_local)) = plan else {
            return Ok(true);
        };
        let actor = self.clone();
        let timer = self.host.timer(delay, move |host, dispatch| {
            if actor.closed.load(Ordering::Acquire)
                || host.kernel.library.job() != 2
                || !host.kernel.library.alive()
                || !host.kernel.can_cast()
                || !host.kernel.settings.easy_ohs()
                || !host.enabled(Some(input.skill()))?
                || !(host.kernel.effects.has_abnormality(301604, true)
                    || host.kernel.effects.has_abnormality(301604, false))
            {
                return Ok(());
            }
            let action = host.kernel.core.action_snap();
            if server_id != 0
                && (action.server_stage_id != server_id || action.server_in_action == Some(false))
            {
                return Ok(());
            }
            let should_send = {
                let mut state = actor.state.lock().unwrap();
                if state.generation != gen {
                    false
                } else if let Some(local_id) = expected_local {
                    let ok = state.slayer_ohs.as_ref().is_some_and(|ohs| {
                        ohs.local_id == local_id && ohs.confirmed_server_id.is_none()
                    });
                    if ok {
                        state.slayer_ohs_rescue_timer = None;
                    }
                    ok
                } else {
                    state.slayer_ohs_rescue_timer = None;
                    true
                }
            };
            if should_send {
                if host.kernel.settings.debug() {
                    if let Ok(h) = actor.helpers() {
                        h.log
                            .debug(host, "EASY-OHS", vec![json!("rescued server slow OHS")]);
                    }
                }
                actor.send_raw_input(dispatch, &input)?;
            }
            Ok(())
        })?;
        let cancel = {
            let mut state = self.state.lock().unwrap();
            if state.generation == gen {
                state.slayer_ohs_rescue_timer.replace(timer)
            } else {
                Some(timer)
            }
        };
        self.host.cancel(cancel);
        Ok(true)
    }
    fn reset_session(&self) {
        self.reset_requests();
        let mut state = self.state.lock().unwrap();
        state.ninja_reconciled_stages.clear();
        state.harmony_begin = None;
        state.harmony_game_id = 0;
        state.rejected_leaves_pair = None;
        state.samples.clear();
    }
    #[allow(clippy::too_many_arguments)]
    fn server_end_fast(
        &self,
        host: &Host,
        dispatch: &mut Dispatch,
        skill: u32,
        skill_type: u8,
        server: u32,
        kind: u32,
        loc: Option<Vec3>,
        w: Option<f64>,
    ) -> Result<Option<bool>> {
        let action = host.kernel.core.action_snap();
        if (tracks_replies(host.kernel.library.job(), skill)
            || replies::follows(host, host.kernel.library.job(), skill))
            && skill_type == 1
            && host.enabled(Some(skill))?
        {
            if host.kernel.library.job() == 3
                && host
                    .kernel
                    .tables
                    .typed(skill)
                    .is_some_and(|s| s.is_moving_charge)
            {
                let stop = {
                    let mut state = self.state.lock().unwrap();
                    let ended = state.charge.as_ref().is_some_and(|c| {
                        c.server == Some(server) && c.local == action.last_stage_id && !c.released
                    });
                    if ended {
                        state.charge = None;
                    }
                    ended
                };
                if stop {
                    self.stop_owned(dispatch, Some(action.last_stage_id))?;
                }
                return Ok(Some(false));
            }
            let owner = self.state.lock().unwrap().predictions.end(server);
            if owner.is_some_and(|local| !action.in_action || local != action.last_stage_id)
                || action.server_in_action == Some(true) && action.server_stage_id != server
            {
                return Ok(Some(false));
            }
        }
        if host.kernel.library.job() == 11 && [210150, 210151, 30840].contains(&skill) {
            let game_id = host.kernel.library.game_id();
            let known = self
                .state
                .lock()
                .unwrap()
                .ninja_reconciled_stages
                .iter()
                .find(|entry| {
                    entry.game_id == game_id && entry.skill == skill && entry.server_id == server
                })
                .copied();
            if let Some(entry) = known {
                if !action.in_action
                    || action.last_stage_id != entry.local_id
                    || action.last_stage_skill != skill
                {
                    return Ok(Some(false));
                }
                if entry.forwarded {
                    return Ok(None);
                }
            }
        }
        if !action.in_action {
            return Ok(None);
        }
        if skill_type == 2 {
            if host.enabled(None)? && action.last_stage_id != server {
                return Ok(Some(false));
            }
            return Ok(None);
        }
        if !host.enabled(Some(skill))? {
            return Ok(None);
        }
        if action.server_in_action == Some(true) && action.server_stage_id != server {
            return Ok(Some(false));
        }
        if ![0, 1, 2, 3, 4, 5, 6, 10, 11, 34, 36, 51].contains(&kind)
            && !action.in_special_action
            && action.last_stage_skill_type != 2
            && host.enabled(Some(action.last_stage_skill))?
            && (kind as i32 != action.last_end_type
                || host.now() as f64 - action.last_end_time > host.kernel.packet_buffer(0.))
            && !(kind == 39 && action.in_action && skill != action.last_stage_skill)
        {
            host.end(
                dispatch,
                action.last_stage_skill,
                kind as i32,
                loc,
                kind != 28,
            )?;
        }
        let action = host.kernel.core.action_snap();
        let last_end_time = if action.last_end_time.is_finite() {
            action.last_end_time
        } else {
            0.
        };
        if host.now() as f64 - last_end_time <= host.kernel.packet_buffer(0.)
            && !action.in_action
            && !host
                .kernel
                .tables
                .typed(skill)
                .is_some_and(|data| data.is_moving_skill)
            && loc
                .zip(action.last_end_loc)
                .is_some_and(|(p, end_loc)| (p.x - end_loc.x).hypot(p.y - end_loc.y) > 100.)
        {
            host.instant(
                dispatch,
                loc.map(|v| json!({"x": v.x, "y": v.y, "z": v.z})),
                w,
            )?;
        }
        Ok(Some(false))
    }
    #[allow(clippy::too_many_arguments)]
    fn start_input_view(
        self: &Arc<Self>,
        dispatch: &mut Dispatch,
        name: &'static str,
        view: &mut PacketView<'_>,
        fake: bool,
        f_skill: Option<FlatField>,
        f_press: Option<FlatField>,
        f_cont: Option<FlatField>,
        f_unkn3: Option<FlatField>,
    ) -> Result<Option<bool>> {
        if self.sending.load(Ordering::Acquire) || self.closed.load(Ordering::Acquire) {
            return Ok(None);
        }
        let h = self.helpers()?;
        let wire_def = self.host.kernel.defs.get(dispatch, name, view.version()).ok();
        let mut input = if let (Some(r), Some(def)) = (view.flat_header(), wire_def) {
            let skill_id = f_skill
                .and_then(|f| r.read_skill(f).map(|s| s.id).or_else(|| r.read_u32(f)))
                .unwrap_or(0);
            let press = f_press.and_then(|f| r.read_bool(f));
            let cont = f_cont.and_then(|f| r.read_bool(f)).unwrap_or(false);
            let unkn3 = f_unkn3.is_some_and(|f| {
                r.read_bool(f)
                    .unwrap_or_else(|| r.read_u64(f).is_some_and(|v| v != 0))
            });
            let bytes = view.shared_bytes();
            h.hits
                .input_wire(name, def, bytes, skill_id, press, cont, unkn3, fake)
        } else {
            let ver = view.version();
            let fields = view.parsed(dispatch)?;
            let shared = crate::game_model::shared_packet(dispatch, ver, fields);
            h.hits.input_shared(name, shared, None, fake, false)
        };
        let job = self.host.kernel.library.job();
        let req_skill_init = input.skill();
        let press_opt = input.press_opt();
        let cont = input.is_continue();
        if job == 2 && !fake && name == "C_START_SKILL" && req_skill_init / 10000 == 8 {
            self.state.lock().unwrap().last_slayer_ohs_input =
                Some((self.host.now(), input.clone()));
        }
        if job == 11
            && !fake
            && (name != "C_START_SKILL" || cont || !matches!(req_skill_init, 210100 | 30800))
        {
            self.state.lock().unwrap().first_throw = None;
        }
        let guard = matches!(job, 1 | 3) && name == "C_PRESS_SKILL" && req_skill_init / 10000 == 2;
        let manual_down = guard && !fake && press_opt == Some(true);
        let mut guard_release = None;
        if guard && self.has_guard.load(Ordering::Acquire) {
            let action = self.host.kernel.core.action_snap();
            let mut state = self.state.lock().unwrap();
            if action.in_action
                && action.last_stage_skill / 10000 == 2
                && state
                    .generated_guard
                    .as_ref()
                    .is_some_and(|g| g.action == action.last_stage_id)
            {
                if manual_down {
                    // The guard is already down. Take it over and invalidate
                    // the generated key-up, without sending a second key-down.
                    state.generated_guard = None;
                    self.has_guard.store(false, Ordering::Release);
                    return Ok(Some(false));
                }
                if fake && press_opt == Some(false) {
                    guard_release = Some(action.last_stage_id);
                }
            }
        }
        let (block, mark) = if job == 1 {
            let ev = input.materialize_event();
            h.hits
                .before_request_raw(&self.host, dispatch, name, ev, fake)?
        } else {
            (false, None)
        };
        if block {
            return Ok(Some(false));
        }
        let zerk = h.zerk.capture_request_skill(name, req_skill_init, fake);
        self.clean_deferred()?;
        let lancer_block = if fake && job == 1 {
            h.lancer.capture_block(input.materialize_event())
        } else {
            None
        };
        let auto = if fake && job == 3 {
            h.zerk_auto.capture_skill(req_skill_init)
        } else if fake {
            h.lancer_auto.capture_skill(req_skill_init)
        } else {
            None
        };
        if guard
            && fake
            && press_opt == Some(false)
            && guard_release.is_none()
            && auto.is_some()
        {
            let action = self.host.kernel.core.action_snap();
            if action.in_action && action.last_stage_skill / 10000 == 2 {
                guard_release = Some(action.last_stage_id);
            }
        }
        if h.transitions.has_pending()
            && h.transitions
                .observe(&self.host, name, input.materialize_event(), fake)?
        {
            return Ok(Some(false));
        }
        if job == 11 {
            let ev = input.materialize_event();
            if h.qa.before_input(&self.host, ev)?
                || h.boomerang.handle_input(&self.host, dispatch, name, ev)?
            {
                return Ok(Some(false));
            }
            if !fake
                && name == "C_START_SKILL"
                && req_skill_init == 210100
                && !cont
                && self.host.enabled(Some(req_skill_init))?
            {
                let action = self.host.kernel.core.action_snap();
                // Key repeat can straddle the moment tier one becomes local.
                // Its synthetic 10154350 must not spend a second Shuriken
                // or displace the Leaves already queued behind the first.
                if action.in_action
                    && matches!(action.last_stage_skill, 210112 | 210116)
                    && (self.has_early_leaves.load(Ordering::Acquire)
                        || !self.first_leaves_ready(&action)
                        || !self
                            .host
                            .kernel
                            .core
                            .cooldown_snap(210100, true)
                            .is_some_and(|cd| cd.is_reset && cd.time >= action.server_stage_time))
                {
                    return Ok(Some(false));
                }
            }
        }
        if self.has_early_leaves.load(Ordering::Acquire) {
            let pending = self.state.lock().unwrap().early_leaves.clone();
            if let Some(pending) = pending {
                let now = self.host.now();
                if !fake
                    && job == 11
                    && name == "C_START_SKILL"
                    && req_skill_init == 30800
                    && !cont
                    && now <= pending.deadline
                    && self.host.enabled(Some(req_skill_init))?
                    && self.host.kernel.library.alive()
                    && self.host.kernel.can_cast()
                    && self.owns_early_leaves(&pending)
                {
                    match pending.phase {
                        EarlyLeavesPhase::Held => {
                            if let Some(current) = self
                                .state
                                .lock()
                                .unwrap()
                                .early_leaves
                                .as_mut()
                                .filter(|e| e.key == pending.key && e.phase == EarlyLeavesPhase::Held)
                            {
                                current.request.input = input;
                            }
                            self.log_leaves_decision(
                                "merged_held",
                                req_skill_init,
                                30840,
                                pending.owner_local_id,
                                pending.owner_server_id,
                            );
                            self.try_release_early_leaves(dispatch)?;
                        }
                        EarlyLeavesPhase::Relayed => {
                            self.log_leaves_decision(
                                "merged_relayed",
                                req_skill_init,
                                30840,
                                pending.owner_local_id,
                                pending.owner_server_id,
                            );
                        }
                    }
                    return Ok(Some(false));
                }
                self.cancel_early_leaves(None, false, "cancelled")?;
            }
        }
        if self.has_queued.load(Ordering::Acquire) {
            let queued = self.state.lock().unwrap().queued.clone();
            if let Some(queued) = queued {
                if name != "C_START_SKILL"
                    || req_skill_init != 210100
                    || cont
                    || !self.owns_queued(&queued)
                {
                    self.state.lock().unwrap().queued = None;
                    self.has_queued.store(false, Ordering::Release);
                }
            }
        }
        if !self.host.enabled(Some(req_skill_init))?
            || !self.host.kernel.library.alive()
            || !self.host.kernel.can_cast()
        {
            return Ok(None);
        }
        if job == 11 && !fake && name == "C_START_SKILL" && is_leaves_input(req_skill_init) {
            let action = self.host.kernel.core.action_snap();
            // A held key can otherwise produce code 666, end the accepted
            // 30840 at its first cancel window and start ordinary Leaves.
            if action.in_action
                && action.last_stage_skill == 30840
                && !action.in_special_action
                && self.host.enabled(Some(30840))?
            {
                return Ok(Some(false));
            }
        }
        let mut charge_source = None;
        let mut release_owner = None;
        let mut sorc_release_owner = None;
        let sorc_ap_charge = job == sorcerer_arcane_pulse::SORCERER
            && name == "C_PRESS_SKILL"
            && self.host.kernel.settings.sorc_arcane_pulse()
            && sorcerer_arcane_pulse::final_stage(&self.host, req_skill_init).is_some();
        if sorc_ap_charge {
            let action = self.host.kernel.core.action_snap();
            let mut state = self.state.lock().unwrap();
            sorcerer_arcane_pulse::sync_or_recover(&mut state.sorc_ap, &self.host, &action);
            self.has_sorc_ap
                .store(state.sorc_ap.is_some(), Ordering::Release);
            if let Some(g) = state.sorc_ap.as_mut() {
                match press_opt {
                    Some(true) => {
                        // Duplicate press while charging/releasing Arcane Pulse.
                        return Ok(Some(false));
                    }
                    Some(false)
                        if g.skill == req_skill_init
                            || g.skill / 10000 == req_skill_init / 10000 =>
                    {
                        match g.phase {
                            SorcApPhase::Pending { .. } => {
                                g.queued_release = Some(input);
                                return Ok(Some(false));
                            }
                            SorcApPhase::Charging {
                                stage, final_stage, ..
                            } if stage < final_stage => {
                                g.queued_release = Some(input);
                                return Ok(Some(false));
                            }
                            SorcApPhase::Charging { local_id, .. } => {
                                g.queued_release = None;
                                g.phase = SorcApPhase::Releasing { local_id };
                                sorc_release_owner = Some(local_id);
                            }
                            SorcApPhase::Releasing { .. } => {
                                return Ok(Some(false));
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
        if job == 3 && name == "C_PRESS_SKILL" {
            let action = self.host.kernel.core.action_snap();
            let state = self.state.lock().unwrap();
            if let Some(c) = state.charge.as_ref().filter(|c| {
                c.skill == req_skill_init && action.in_action && c.local == action.last_stage_id
            }) {
                if press_opt == Some(false) {
                    if c.released {
                        return Ok(Some(false));
                    }
                    release_owner = Some(c.local);
                } else if !c.released {
                    return Ok(Some(false));
                }
            }
        }
        if job == 3 && name == "C_START_SKILL" && cont {
            // Sub-IDs 10..=13 are moving-charge release stages; 15xx14 is the
            // overcharged chain attack from Thunder Strike / Cyclone (no charge).
            if (10..=13).contains(&(req_skill_init % 100)) {
                let action = self.host.kernel.core.action_snap();
                let state = self.state.lock().unwrap();
                if let Some(c) = state
                    .charge
                    .as_ref()
                    .filter(|c| c.matches(req_skill_init))
                {
                    if !c.allows(req_skill_init)
                        || !action.in_action
                        || action.last_stage_id != c.local
                    {
                        return Ok(Some(false));
                    }
                    charge_source = Some(c.local);
                } else if matches!(req_skill_init / 10000, 3 | 15) {
                    // No local charge owns this continuation. Do not animate it as
                    // a fresh cast (particularly after an interrupt or a reset).
                    return Ok(None);
                }
            }
        }
        let lancer_entry = if fake
            && job == 1
            && matches!(name, "C_START_SKILL" | "C_START_TARGETED_SKILL")
        {
            h.lancer.capture_start(input.materialize_event())
        } else {
            None
        };
        let mut cast = CastRequest {
            input,
            mark,
            zerk,
            lancer_block,
            guard_release,
            lancer_entry,
            chain_source: None,
            charge_source,
            release_owner,
            sorc_pending: None,
            sorc_release_owner,
            auto,
            flatten: None,
        };
        let (allow, flatten) = if h.flatten.active() {
            h.flatten
                .prepare(&self.host, name, cast.input.materialize_event(), fake)?
        } else {
            (true, None)
        };
        if !allow {
            return Ok(Some(false));
        }
        if flatten.is_some() {
            cast.input.skill_id = id(&cast.input.event["skill"]);
            cast.input.raw = None;
            cast.input.wire_def = None;
        }
        cast.flatten = flatten;
        if self.has_queued.load(Ordering::Acquire) {
            self.queue_boomerang(cast)?;
            return Ok(Some(false));
        }
        let req = cast.input.request();
        let req_skill = cast.input.skill();
        let qa_plan = if job == 11 {
            h.qa.resolve(&self.host, req_skill)?
        } else {
            None
        };
        let boomerang_candidate = job == 11 && req_skill == 210100 && !cast.input.is_continue();
        let (plan, result, queue_boomerang, skill_delay) = self.host.evaluate(|e| {
            let mut plan = if let Some(plan) = qa_plan {
                plan
            } else {
                e.new_skill(req_skill, req)?
            };
            if job == 11
                && !plan.has("failed")
                && plan
                    .skill
                    .is_some_and(|skill| super::ninja_qa::supported(skill))
                && h.qa.handles(&self.host, plan.skill.unwrap())?
            {
                plan.flags.insert("ninjaQA", true);
            }
            if plan.has("notFound") {
                return Ok((plan, None, false, 0));
            }
            let result = e.can_cast_plan(&plan, req)?;
            let will_queue = boomerang_candidate
                && plan
                    .skill
                    .is_some_and(|skill| [210150, 210151].contains(&skill))
                && [210111, 210113].contains(&e.current())
                && self.host.kernel.effects.has_abnormality(10154351, false)
                && !self.host.kernel.effects.has_abnormality(10154351, true);
            if will_queue || plan.has("ninjaQA") {
                return Ok((plan, result, will_queue, 0));
            }
            let skill_delay = e.skill_delay(plan.skill.unwrap_or(0), req)?;
            Ok((plan, result, false, skill_delay))
        })?;
        if plan.has("notFound") {
            return Ok(None);
        }
        if tracks_replies(job, req_skill) && plan.has("chain") {
            let action = self.host.kernel.core.action_snap();
            let transient_guard = matches!(job, 1 | 3)
                && self.has_guard.load(Ordering::Acquire)
                && action.in_action
                && self
                    .state
                    .lock()
                    .unwrap()
                    .generated_guard
                    .as_ref()
                    .is_some_and(|g| !g.divine && g.action == action.last_stage_id);
            if !transient_guard {
                cast.chain_source = action.in_action.then_some(action.last_stage_id);
            }
        }
        if queue_boomerang {
            self.queue_boomerang(cast)?;
            return Ok(Some(false));
        }
        if job == 11
            && !fake
            && name == "C_START_SKILL"
            && req_skill == 30800
            && !cont
            && self.host.enabled(Some(30840))?
            && result.is_some_and(|r| r >= -2 || r == -5)
        {
            let action = self.host.kernel.core.action_snap();
            let recovering = self
                .first_leaves_at(action.last_stage_id)
                .is_some_and(|at| self.host.now() < at);
            if (action.in_action
                || (recovering
                    && action.last_end_type == 0
                    && action.last_end_id == action.last_stage_id))
                && matches!(action.last_stage_skill, 210112 | 210116)
                && !action.in_special_action
                && !self.first_leaves_ready(&action)
            {
                self.capture_early_leaves(cast)?;
                return Ok(Some(false));
            }
        }
        let (skip, count) = {
            let mut state = self.state.lock().unwrap();
            state.expected_skill = plan.skill;
            if plan.kind.is_some() {
                state.expected_end = plan.kind;
            }
            let skip = state.skip_adjust;
            state.skip_adjust = false;
            (skip, state.count)
        };
        let mut delay = self.delay_from(&plan, skill_delay, skip, self.lancer_prompt(&cast));
        let buffered = h.transitions.buffered();
        if count == 0
            && job == 11
            && !(fake && req_skill == 210100)
            && h.transitions.capture(
                &self.host,
                name,
                cast.input.materialize_event(),
                &super::ninja_transitions::Decision {
                    plan: plan.clone(),
                    result,
                    delay,
                },
            )?
        {
            if self.host.kernel.settings.debug() && h.transitions.buffered() != buffered {
                if let Some(end) = h.transitions.holding_opening() {
                    h.log.debug(
                        &self.host,
                        "SHURIKEN",
                        vec![json!(format!(
                            "first throw held until Heart ends in {}ms",
                            (end - self.host.now() as f64).max(0.).ceil()
                        ))],
                    );
                }
            }
            return Ok(Some(false));
        }
        if delay > 100. && plan.has("failed") {
            if job == 11
                && h.boomerang.can_recover(
                    &self.host,
                    name,
                    cast.input.materialize_event(),
                    &plan,
                    result,
                )?
            {
                self.execute(dispatch, cast, plan, result, false)?;
            } else {
                self.cannot_input(dispatch, &cast.input)?;
            }
            return Ok(Some(false));
        }
        let generated_guard = guard
            && fake
            && (cast.lancer_block.is_some()
                || cast.auto.is_some()
                || cast.guard_release.is_some());
        let sig = if count != 0 {
            let sig = (
                signature(name, cast.input.materialize_event()),
                generated_guard,
            );
            if self.state.lock().unwrap().signature.as_ref() == Some(&sig) {
                self.cannot_input(dispatch, &cast.input)?;
                return Ok(Some(false));
            }
            Some(sig)
        } else {
            None
        };
        let now = self.host.now() as f64;
        {
            let mut state = self.state.lock().unwrap();
            let taking_over =
                guard && !fake && count != 0 && state.signature.as_ref().is_some_and(|s| s.1);
            if state.estimate >= now && !taking_over {
                delay = (now + delay).max(state.estimate + (now - state.arrived)) - now;
            }
            state.arrived = now;
            state.estimate = now + delay;
            state.samples.push(Sample {
                delay,
                jitter: self.host.kernel.ping.values().1,
                excess: plan.time,
            });
        }
        if self.host.kernel.settings.debug() {
            h.log.debug(
                &self.host,
                "SKILL_UPDATE",
                vec![
                    json!(format!("{req_skill} ->")),
                    plan.value(),
                    json!(format!("== {result:?} delay:{delay}")),
                ],
            );
        }
        let pending_sorc_ap = if sorc_ap_charge
            && press_opt == Some(true)
            && !plan.has("failed")
            && !plan.has("charge")
            && plan
                .skill
                .is_some_and(|s| sorcerer_arcane_pulse::final_stage(&self.host, s).is_some())
        {
            let target_skill = plan.skill.unwrap();
            let mut state = self.state.lock().unwrap();
            state.next = state
                .next
                .checked_add(1)
                .context("Sorcerer Arcane Pulse token exhausted")?;
            let token = state.next;
            cast.sorc_pending = Some(token);
            Some((target_skill, token))
        } else {
            None
        };
        if delay == 0. && count == 0 {
            if let Some((target_skill, token)) = pending_sorc_ap {
                let mut state = self.state.lock().unwrap();
                self.set_sorc_ap(
                    &mut state,
                    Some(SorcArcanePulse::pending(target_skill, token)),
                );
            }
            self.execute_inner(dispatch, cast, plan, result, false, true)?;
            return Ok(Some(false));
        }
        let sig = sig.unwrap_or_else(|| {
            (
                signature(name, cast.input.materialize_event()),
                generated_guard,
            )
        });
        let gen = {
            let mut state = self.state.lock().unwrap();
            state.count = state.count.checked_add(1).context("Cast queue exhausted")?;
            state.signature = Some(sig);
            if let Some((target_skill, token)) = pending_sorc_ap {
                self.set_sorc_ap(
                    &mut state,
                    Some(SorcArcanePulse::pending(target_skill, token)),
                );
            }
            state.generation
        };
        let actor = self.clone();
        self.host.timer(delay, move |_, dispatch| {
            {
                let mut state = actor.state.lock().unwrap();
                if state.generation != gen {
                    return Ok(());
                }
                state.count = state.count.saturating_sub(1);
                if state.count == 0 {
                    state.signature = None;
                }
            }
            actor.execute(dispatch, cast.clone(), plan.clone(), result, false)
        })?;
        Ok(Some(false))
    }
    fn cannot_input(&self, dispatch: &mut Dispatch, input: &Input) -> Result<()> {
        let skill_id = input.skill();
        let skill = SkillId {
            npc: false,
            kind: 1,
            hunting_zone_id: 0,
            id: skill_id,
            has_unk: false,
            reserved: 0,
        };
        if self
            .host
            .send_flat(dispatch, "S_CANNOT_START_SKILL", false, |k, ty| match k {
                "skill" => flat_skill(ty, skill),
                _ => None,
            })?
            .is_none()
        {
            self.host.send(
                dispatch,
                "S_CANNOT_START_SKILL",
                json!({"skill": input.event_cow()["skill"]}),
            )?;
        }
        Ok(())
    }
    fn record_unpredicted_leaves(&self, last_stage_id: u32) {
        let now = self.host.now();
        let window = self.host.kernel.packet_buffer(350.).clamp(500., 1500.) as u64;
        self.state.lock().unwrap().unpredicted_leaves = Some(UnpredictedLeaves {
            game_id: self.host.kernel.library.game_id(),
            deadline: now.saturating_add(window),
            last_stage_id,
        });
    }
    fn log_leaves_decision(
        &self,
        decision: &str,
        req: u32,
        resolved: u32,
        local_id: u32,
        server_id: Option<u32>,
    ) {
        if !self.host.kernel.settings.debug() {
            return;
        }
        let Ok(h) = self.helpers() else {
            return;
        };
        let now = self.host.now() as f64;
        let fmt_cd = |skill_id: u32| -> String {
            match self.host.kernel.core.cooldown_snap(skill_id, false) {
                Some(snap) => {
                    let rem = (snap.time + snap.cooldown - now).max(0.0).round() as u64;
                    let origin = if snap.fake { "fake" } else { "real" };
                    format!("{rem}({origin}:{})", snap.source.as_str())
                }
                None => "none".to_owned(),
            }
        };
        let srv = server_id
            .map(|id| id.to_string())
            .unwrap_or_else(|| "none".to_owned());
        h.log.debug(
            &self.host,
            "LEAVES_HARMONY",
            vec![json!(format!(
                "decision:{decision} req:{req} resolved:{resolved} localId:{local_id} serverId:{srv} cd30800:{} cd30830:{} cd30840:{}",
                fmt_cd(30800),
                fmt_cd(30830),
                fmt_cd(30840),
            ))],
        );
    }
    fn matching_server_shuriken_id(action: &super::state::ActionState) -> Option<u32> {
        if action.has_server_stage
            && action.server_stage_id != 0
            && same_harmony_shuriken_tier(action.server_stage_skill, action.last_stage_skill)
            && action.server_stage_time >= action.last_stage_time
        {
            Some(action.server_stage_id)
        } else {
            None
        }
    }
    // The local Shuriken stage immediately creates a speculative 10154352.
    // It must not authorize ordinary 30800 requests on the wire before the
    // server has started this tier and the Shuriken can actually chain.
    fn first_leaves_ready(&self, action: &super::state::ActionState) -> bool {
        Self::matching_server_shuriken_id(action).is_some()
            && self
                .first_leaves_at(action.last_stage_id)
                .is_none_or(|at| self.host.now() >= at)
            && self
                .host
                .kernel
                .effects
                .abnormality_entry(10154352, true)
                .is_some_and(|m| m.time >= action.last_stage_time)
            && self.host.kernel.effects.has_abnormality(10154352, false)
            && (!action.in_action
                || self
                    .host
                    .kernel
                    .tables
                    .typed(action.last_stage_skill)
                    .is_some_and(|s| {
                        s.cancels.pending(
                            (self.host.now() as f64 - action.last_stage_time) * action.speed_real,
                        )
                    }))
    }
    fn active_harmony_start(&self) -> Option<f64> {
        let game_id = self.host.kernel.library.game_id();
        if let Some(entry) = self.host.kernel.effects.abnormality_entry(10154480, true) {
            let mut state = self.state.lock().unwrap();
            state.harmony_begin = Some(entry.time);
            state.harmony_game_id = game_id;
            return Some(entry.time);
        }
        let cached = {
            let state = self.state.lock().unwrap();
            (state.harmony_game_id == game_id)
                .then_some(state.harmony_begin)
                .flatten()
        };
        let still_chaining = self.host.kernel.effects.has_abnormality(10154352, true)
            && (self.host.kernel.effects.has_abnormality(10154350, true)
                || self.host.kernel.effects.has_abnormality(10154351, true));
        if still_chaining {
            cached
        } else {
            None
        }
    }
    fn conflicting_leaves_pair_time(&self) -> Option<f64> {
        let harmony_start = self.active_harmony_start()?;
        let core = &self.host.kernel.core;
        let now = self.host.now() as f64;
        let base = core.cooldown_snap(30800, true)?;
        if !base.is_reset || base.cooldown > 0.0 || base.time < harmony_start {
            return None;
        }
        let local_harm = core.cooldown_snap(30840, false);
        let server_harm = core.cooldown_snap(30840, true);
        let server_harm_active = server_harm.is_some_and(|s| !s.is_reset && s.time + s.cooldown > now);
        let prev_30840 = match (local_harm, server_harm) {
            (Some(l), Some(s)) if !s.is_reset => Some(l.time.max(s.time)),
            (Some(l), _) if !l.is_reset => Some(l.time),
            (_, Some(s)) if !s.is_reset => Some(s.time),
            _ => None,
        }?;
        let chain = core.cooldown_snap(30830, true);
        let pair_max = if let Some(chain) = chain.filter(|c| c.is_reset && c.cooldown <= 0.0) {
            if (base.time - chain.time).abs() > 50.0 {
                return None;
            }
            let pair_min = base.time.min(chain.time);
            if pair_min < harmony_start || pair_min <= prev_30840 {
                return None;
            }
            base.time.max(chain.time)
        } else {
            // Defense-in-depth for an unconfirmed fake-only 30840 cooldown:
            // if the server never put 30840 on cooldown (only 30800 was cast and
            // later reset to 0), do not block on a stale fake 30840 entry.
            let fake_only = local_harm.is_some_and(|l| l.fake && !l.is_reset) && !server_harm_active;
            let chain_cooling = chain.is_some_and(|c| !c.is_reset && c.time + c.cooldown > now);
            if !fake_only || chain_cooling || base.time <= prev_30840 {
                return None;
            }
            base.time
        };
        let rejected = self.state.lock().unwrap().rejected_leaves_pair;
        if rejected.is_some_and(|rej| pair_max <= rej) {
            return None;
        }
        Some(pair_max)
    }
    fn can_relay_conflicting_leaves(
        &self,
        cast: &CastRequest,
        plan: &Plan,
    ) -> Result<Option<(u32, u32, u32, f64)>> {
        let Some(pair_max) = self.conflicting_leaves_pair_time() else {
            return Ok(None);
        };
        let action = self.host.kernel.core.action_snap();
        if !action.has_last_stage
            || self
                .first_leaves_at(action.last_stage_id)
                .is_some_and(|at| self.host.now() < at)
            || action.in_special_action
            || !is_harmony_shuriken(action.last_stage_skill)
        {
            return Ok(None);
        }
        let source = action.last_stage_skill;
        let Some(server_id) = Self::matching_server_shuriken_id(&action) else {
            return Ok(None);
        };
        let server_aborted = action.server_in_action == Some(false) && action.server_end_type != 0;
        if server_aborted {
            return Ok(None);
        }
        let now = self.host.now();
        let legal_window = if action.in_action {
            let speed = if action.speed_real > 0.0 && action.speed_real.is_finite() {
                action.speed_real
            } else {
                1.0
            };
            let elapsed = (now as f64 - action.last_stage_time) * speed;
            self.host
                .kernel
                .tables
                .typed(source)
                .is_some_and(|s| s.cancels.pending(elapsed))
        } else {
            action.last_end_type == 0
                && (action.last_end_id == action.last_stage_id
                    || action.last_end_id == server_id)
        };
        if !legal_window {
            return Ok(None);
        }
        let has_current_marker = self.host.kernel.effects.has_abnormality(10154352, false)
            && self
                .host
                .kernel
                .effects
                .abnormality_entry(10154352, true)
                .is_some_and(|m| m.time >= action.server_stage_time);
        if !has_current_marker {
            return Ok(None);
        }
        let non_cd = self
            .host
            .evaluate(|e| e.can_cast_plan_ignoring_cooldown(plan, cast.input.request()))?;
        if !non_cd.is_some_and(|r| r >= -2) {
            return Ok(None);
        }
        Ok(Some((action.last_stage_id, server_id, source, pair_max)))
    }
    fn owns_early_leaves(&self, pending: &EarlyLeaves) -> bool {
        let game_id = self.host.kernel.library.game_id();
        if pending.game_id != game_id {
            return false;
        }
        let action = self.host.kernel.core.action_snap();
        if !action.has_last_stage
            || action.last_stage_id != pending.owner_local_id
            || action.last_stage_skill != pending.owner_skill
            || action.in_special_action
        {
            return false;
        }
        let server_id = pending
            .owner_server_id
            .or_else(|| Self::matching_server_shuriken_id(&action));
        if server_id.is_some_and(|sid| {
            action.server_in_action == Some(false)
                && action.server_stage_id == sid
                && action.server_end_type != 0
        }) {
            return false;
        }
        action.in_action
            || (action.last_end_type == 0
                && (action.last_end_id == pending.owner_local_id
                    || server_id.is_some_and(|sid| action.last_end_id == sid)))
    }
    fn can_capture_early_leaves(&self) -> Result<bool> {
        let action = self.host.kernel.core.action_snap();
        if !action.has_last_stage
            || action.in_special_action
            || !is_harmony_shuriken(action.last_stage_skill)
        {
            return Ok(false);
        }
        let server_id = Self::matching_server_shuriken_id(&action);
        if server_id.is_some()
            && action.server_in_action == Some(false)
            && action.server_end_type != 0
        {
            return Ok(false);
        }
        let now = self.host.now();
        let end_id_matches = action.last_end_id == action.last_stage_id
            || server_id.is_some_and(|sid| action.last_end_id == sid);
        let owned = action.in_action
            || (end_id_matches
                && action.last_end_type == 0
                && (now as f64 - action.last_end_time) <= self.host.kernel.packet_buffer(150.));
        if !owned {
            return Ok(false);
        }
        self.host.kernel.core.is_on_cooldown(30840, Some(30800))
    }
    fn handle_early_or_conflicting_leaves(
        self: &Arc<Self>,
        dispatch: &mut Dispatch,
        cast: &CastRequest,
        plan: &Plan,
    ) -> Result<bool> {
        if self.has_early_leaves.load(Ordering::Acquire) {
            let existing = self.state.lock().unwrap().early_leaves.clone();
            if let Some(pending) = existing {
                if self.host.now() <= pending.deadline && self.owns_early_leaves(&pending) {
                    match pending.phase {
                        EarlyLeavesPhase::Relayed => {
                            self.log_leaves_decision(
                                "merged_relayed",
                                cast.input.skill(),
                                30840,
                                pending.owner_local_id,
                                pending.owner_server_id,
                            );
                            return Ok(true);
                        }
                        EarlyLeavesPhase::Held => {
                            if let Some(current) = self
                                .state
                                .lock()
                                .unwrap()
                                .early_leaves
                                .as_mut()
                                .filter(|e| e.key == pending.key && e.phase == EarlyLeavesPhase::Held)
                            {
                                current.request = cast.clone();
                            }
                            self.log_leaves_decision(
                                "merged_held",
                                cast.input.skill(),
                                30840,
                                pending.owner_local_id,
                                pending.owner_server_id,
                            );
                            self.try_release_early_leaves(dispatch)?;
                            return Ok(true);
                        }
                    }
                }
            }
        }
        let non_cd = self
            .host
            .evaluate(|e| e.can_cast_plan_ignoring_cooldown(plan, cast.input.request()))?;
        if !non_cd.is_some_and(|r| r >= -2) {
            if self.can_capture_early_leaves()? {
                let action = self.host.kernel.core.action_snap();
                self.log_leaves_decision(
                    "blocked_legality",
                    cast.input.skill(),
                    30840,
                    action.last_stage_id,
                    Self::matching_server_shuriken_id(&action),
                );
                self.cannot_input(dispatch, &cast.input)?;
                return Ok(true);
            }
            return Ok(false);
        }
        if let Some((local_id, server_id, source, pair_max)) =
            self.can_relay_conflicting_leaves(cast, plan)?
        {
            self.relay_conflicting_leaves(
                dispatch,
                cast.clone(),
                local_id,
                server_id,
                source,
                pair_max,
            )?;
            return Ok(true);
        }
        if self.can_capture_early_leaves()? {
            self.capture_early_leaves(cast.clone())?;
            return Ok(true);
        }
        Ok(false)
    }
    fn relay_conflicting_leaves(
        self: &Arc<Self>,
        dispatch: &mut Dispatch,
        cast: CastRequest,
        owner_local_id: u32,
        owner_server_id: u32,
        owner_skill: u32,
        pair_max: f64,
    ) -> Result<()> {
        let now = self.host.now();
        let window = self.host.kernel.packet_buffer(350.).clamp(500., 1500.) as u64;
        let deadline = now.saturating_add(window);
        let game_id = self.host.kernel.library.game_id();
        let (key, old_timer) = {
            let mut state = self.state.lock().unwrap();
            state.next = state
                .next
                .checked_add(1)
                .context("Early Leaves queue exhausted")?;
            let key = state.next;
            state.early_leaves = Some(EarlyLeaves {
                key,
                game_id,
                owner_local_id,
                owner_server_id: Some(owner_server_id),
                owner_skill,
                request: cast.clone(),
                deadline,
                phase: EarlyLeavesPhase::Relayed,
                pair_time: Some(pair_max),
            });
            self.has_early_leaves.store(true, Ordering::Release);
            (key, state.early_leaves_timer.take())
        };
        self.host.cancel(old_timer);
        self.send_raw_input(dispatch, &cast.input)?;
        self.record_unpredicted_leaves(owner_local_id);
        self.log_leaves_decision(
            "sent_conflict",
            cast.input.skill(),
            30840,
            owner_local_id,
            Some(owner_server_id),
        );
        self.schedule_early_leaves(key, deadline.saturating_sub(now).max(1) as f64)
    }
    fn cancel_early_leaves(
        &self,
        dispatch: Option<&mut Dispatch>,
        emit_cannot: bool,
        reason: &str,
    ) -> Result<()> {
        let (pending, timer) = {
            let mut state = self.state.lock().unwrap();
            self.has_early_leaves.store(false, Ordering::Release);
            (state.early_leaves.take(), state.early_leaves_timer.take())
        };
        self.host.cancel(timer);
        if let Some(pending) = pending {
            self.log_leaves_decision(
                reason,
                pending.request.input.skill(),
                30840,
                pending.owner_local_id,
                pending.owner_server_id,
            );
            if emit_cannot
                && pending.phase == EarlyLeavesPhase::Held
                && !self.closed.load(Ordering::Acquire)
                && self.host.kernel.library.alive()
                && self.host.enabled(Some(pending.request.input.skill()))?
            {
                if let Some(dispatch) = dispatch {
                    self.cannot_input(dispatch, &pending.request.input)?;
                }
            }
        }
        Ok(())
    }
    fn held_wake_delay(&self, owner_skill: u32, now: u64, deadline: u64) -> f64 {
        let mut wake = deadline.saturating_sub(now).max(1) as f64;
        if let Some(snap) = self.host.kernel.core.cooldown_snap(30840, false) {
            let end = snap.time + snap.cooldown;
            if end.is_finite() && end > now as f64 && end < deadline as f64 {
                wake = wake.min((end - now as f64).ceil().max(1.0));
            }
        }
        if matches!(owner_skill, 210112 | 210116) || self.conflicting_leaves_pair_time().is_some() {
            let action = self.host.kernel.core.action_snap();
            if let Some(at) = self
                .first_leaves_at(action.last_stage_id)
                .filter(|&at| at > now)
            {
                wake = wake.min((at - now) as f64);
            }
            if action.in_action && action.last_stage_skill == owner_skill {
                let speed = if action.speed_real > 0.0 && action.speed_real.is_finite() {
                    action.speed_real
                } else {
                    1.0
                };
                if let Some(typed) = self.host.kernel.tables.typed(owner_skill) {
                    let start = typed.cancels.pending_start;
                    if start >= 0.0 {
                        let ready_at = action.last_stage_time + start / speed;
                        if ready_at.is_finite()
                            && ready_at > now as f64
                            && ready_at < deadline as f64
                        {
                            wake = wake.min((ready_at - now as f64).ceil().max(1.0));
                        }
                    }
                }
            }
        }
        wake
    }
    fn capture_early_leaves(self: &Arc<Self>, cast: CastRequest) -> Result<()> {
        let action = self.host.kernel.core.action_snap();
        let owner_local_id = action.last_stage_id;
        let owner_server_id = Self::matching_server_shuriken_id(&action);
        let owner_skill = action.last_stage_skill;
        let game_id = self.host.kernel.library.game_id();
        let now = self.host.now();
        let deadline = now.saturating_add(
            self.host.kernel.packet_buffer(350.).clamp(500., 1200.) as u64,
        );
        let (key, old_timer) = {
            let mut state = self.state.lock().unwrap();
            if let Some(existing) = state.early_leaves.as_mut().filter(|e| {
                e.game_id == game_id
                    && e.owner_local_id == owner_local_id
                    && e.phase == EarlyLeavesPhase::Held
            }) {
                existing.request = cast.clone();
                if existing.owner_server_id.is_none() {
                    existing.owner_server_id = owner_server_id;
                }
                drop(state);
                self.log_leaves_decision(
                    "merged_held",
                    cast.input.skill(),
                    30840,
                    owner_local_id,
                    owner_server_id,
                );
                return Ok(());
            }
            state.next = state
                .next
                .checked_add(1)
                .context("Early Leaves queue exhausted")?;
            let key = state.next;
            state.early_leaves = Some(EarlyLeaves {
                key,
                game_id,
                owner_local_id,
                owner_server_id,
                owner_skill,
                request: cast.clone(),
                deadline,
                phase: EarlyLeavesPhase::Held,
                pair_time: None,
            });
            self.has_early_leaves.store(true, Ordering::Release);
            (key, state.early_leaves_timer.take())
        };
        self.host.cancel(old_timer);
        self.log_leaves_decision(
            "held",
            cast.input.skill(),
            30840,
            owner_local_id,
            owner_server_id,
        );
        let wake_delay = self.held_wake_delay(owner_skill, now, deadline);
        self.schedule_early_leaves(key, wake_delay)
    }
    fn schedule_early_leaves(self: &Arc<Self>, key: u64, delay: f64) -> Result<()> {
        let actor = self.clone();
        let timer = self.host.timer(delay.max(1.), move |_, dispatch| {
            let matches = {
                let mut state = actor.state.lock().unwrap();
                let ok = state.early_leaves.as_ref().is_some_and(|e| e.key == key);
                if ok {
                    state.early_leaves_timer = None;
                }
                ok
            };
            if matches {
                actor.try_release_early_leaves(dispatch)?;
            }
            Ok(())
        })?;
        let old = {
            let mut state = self.state.lock().unwrap();
            if state.early_leaves.as_ref().is_some_and(|e| e.key == key) {
                state.early_leaves_timer.replace(timer)
            } else {
                Some(timer)
            }
        };
        self.host.cancel(old);
        Ok(())
    }
    fn try_release_early_leaves(self: &Arc<Self>, dispatch: &mut Dispatch) -> Result<()> {
        if !self.has_early_leaves.load(Ordering::Acquire) {
            return Ok(());
        }
        let Some(pending) = self.state.lock().unwrap().early_leaves.clone() else {
            self.has_early_leaves.store(false, Ordering::Release);
            return Ok(());
        };
        let now = self.host.now();
        let req_skill = pending.request.input.skill();
        if pending.phase == EarlyLeavesPhase::Relayed {
            if now >= pending.deadline {
                return self.cancel_early_leaves(None, false, "expired_relayed");
            }
            if self.closed.load(Ordering::Acquire)
                || self.host.kernel.library.job() != 11
                || !self.host.kernel.library.alive()
                || !self.host.enabled(Some(req_skill))?
                || !self.owns_early_leaves(&pending)
            {
                return self.cancel_early_leaves(None, false, "cancelled");
            }
            let needs_timer = self.state.lock().unwrap().early_leaves_timer.is_none();
            if needs_timer {
                let remaining = pending.deadline.saturating_sub(now).max(1) as f64;
                self.schedule_early_leaves(pending.key, remaining)?;
            }
            return Ok(());
        }
        if self.closed.load(Ordering::Acquire)
            || self.host.kernel.library.job() != 11
            || !self.host.kernel.library.alive()
            || !self.host.kernel.can_cast()
            || !self.host.enabled(Some(req_skill))?
            || !self.owns_early_leaves(&pending)
        {
            return self.cancel_early_leaves(Some(dispatch), true, "cancelled");
        }
        if self.host.kernel.core.is_on_cooldown(30840, Some(req_skill))? {
            let req = pending.request.input.request();
            let plan = self.host.evaluate(|e| e.new_skill(req_skill, req))?;
            if plan.skill == Some(30840) && !plan.has("failed") {
                if let Some((local_id, server_id, source, pair_max)) =
                    self.can_relay_conflicting_leaves(&pending.request, &plan)?
                {
                    let window = self.host.kernel.packet_buffer(350.).clamp(500., 1500.) as u64;
                    let deadline = now.saturating_add(window);
                    let transition = {
                        let mut state = self.state.lock().unwrap();
                        if let Some(current) = state.early_leaves.as_mut().filter(|e| {
                            e.key == pending.key && e.phase == EarlyLeavesPhase::Held
                        }) {
                            current.phase = EarlyLeavesPhase::Relayed;
                            current.owner_local_id = local_id;
                            current.owner_server_id = Some(server_id);
                            current.owner_skill = source;
                            current.deadline = deadline;
                            current.pair_time = Some(pair_max);
                            Some((
                                current.request.clone(),
                                current.key,
                                state.early_leaves_timer.take(),
                            ))
                        } else {
                            None
                        }
                    };
                    if let Some((request, key, old_timer)) = transition {
                        self.host.cancel(old_timer);
                        self.send_raw_input(dispatch, &request.input)?;
                        self.record_unpredicted_leaves(local_id);
                        self.log_leaves_decision(
                            "sent_conflict",
                            request.input.skill(),
                            30840,
                            local_id,
                            Some(server_id),
                        );
                        self.schedule_early_leaves(
                            key,
                            deadline.saturating_sub(now).max(1) as f64,
                        )?;
                    }
                    return Ok(());
                }
            }
            if now >= pending.deadline {
                return self.cancel_early_leaves(Some(dispatch), true, "expired_held");
            }
            let needs_timer = self.state.lock().unwrap().early_leaves_timer.is_none();
            if needs_timer {
                let wake_delay = self.held_wake_delay(pending.owner_skill, now, pending.deadline);
                self.schedule_early_leaves(pending.key, wake_delay)?;
            }
            return Ok(());
        }
        if matches!(pending.owner_skill, 210112 | 210116)
            && !self.first_leaves_ready(&self.host.kernel.core.action_snap())
        {
            if now >= pending.deadline {
                return self.cancel_early_leaves(Some(dispatch), true, "expired_first_shuriken");
            }
            if self.state.lock().unwrap().early_leaves_timer.is_none() {
                let wake = self.held_wake_delay(pending.owner_skill, now, pending.deadline);
                self.schedule_early_leaves(pending.key, wake)?;
            }
            return Ok(());
        }
        let req = pending.request.input.request();
        let (plan, result) = self.host.evaluate(|e| {
            let plan = e.new_skill(req_skill, req)?;
            let result = e.can_cast_plan(&plan, req)?;
            Ok((plan, result))
        })?;
        if plan.skill != Some(30840) || plan.has("failed") || !result.is_some_and(|r| r >= -2) {
            return self.cancel_early_leaves(Some(dispatch), true, "cancelled");
        }
        let (taken, timer) = {
            let mut state = self.state.lock().unwrap();
            if !state
                .early_leaves
                .as_ref()
                .is_some_and(|e| e.key == pending.key && e.phase == EarlyLeavesPhase::Held)
            {
                return Ok(());
            }
            let taken = state.early_leaves.take().unwrap();
            self.has_early_leaves.store(false, Ordering::Release);
            state.expected_skill = plan.skill;
            if let Some(kind) = plan.kind {
                state.expected_end = Some(kind);
            }
            (taken, state.early_leaves_timer.take())
        };
        self.host.cancel(timer);
        self.log_leaves_decision(
            "sent_predicted",
            taken.request.input.skill(),
            30840,
            taken.owner_local_id,
            taken.owner_server_id,
        );
        self.execute(dispatch, taken.request, plan, result, false)
    }
    fn owns_queued(&self, queued: &Queued) -> bool {
        let action = self.host.kernel.core.action_snap();
        action.last_stage_id == queued.owner
            && !action.in_special_action
            && (action.in_action || action.last_end_id == queued.owner && action.last_end_type == 0)
    }
    fn queue_boomerang(self: &Arc<Self>, cast: CastRequest) -> Result<()> {
        {
            let mut state = self.state.lock().unwrap();
            if let Some(queued) = state.queued.as_mut() {
                queued.request = cast;
                return Ok(());
            }
        }
        let owner = self.host.kernel.core.action_snap().last_stage_id;
        let key = {
            let mut state = self.state.lock().unwrap();
            state.next = state
                .next
                .checked_add(1)
                .context("Boomerang queue exhausted")?;
            let key = state.next;
            state.queued = Some(Queued {
                key,
                request: cast,
                owner,
                started: self.host.now(),
            });
            self.has_queued.store(true, Ordering::Release);
            key
        };
        self.poll_boomerang(key)
    }
    fn poll_boomerang(self: &Arc<Self>, key: u64) -> Result<()> {
        // Polling starts on the next actor turn; it never blocks packet dispatch.
        let actor = self.clone();
        self.host.timer(5., move |_, dispatch| {
            let queued = actor.state.lock().unwrap().queued.clone();
            let Some(queued) = queued.filter(|queued| queued.key == key) else {
                return Ok(());
            };
            let host = &actor.host;
            let req_skill = queued.request.input.skill();
            if host.kernel.library.job() != 11
                || !host.kernel.library.alive()
                || !host.enabled(Some(req_skill))?
                || !host.kernel.can_cast()
                || !actor.owns_queued(&queued)
            {
                actor.state.lock().unwrap().queued = None;
                actor.has_queued.store(false, Ordering::Release);
                return Ok(());
            }
            if host.now() as f64
                >= queued.started as f64 + host.kernel.packet_buffer(100.).max(350.)
            {
                actor.state.lock().unwrap().queued = None;
                actor.has_queued.store(false, Ordering::Release);
                actor
                    .helpers()?
                    .log
                    .diagnostic(host, dispatch, "boomerang-last-failure")?;
                return Ok(());
            }
            if let Some(buff) = host
                .kernel
                .effects
                .abnormality_data(10154351, true)
                .filter(|buff| host.now() as f64 - n(&buff["time"]) >= 5.)
            {
                let _ = buff;
                let req = queued.request.input.request();
                let (plan, result) = host.evaluate(|e| {
                    let plan = e.new_skill(req_skill, req)?;
                    let result = e.can_cast_plan(&plan, req)?;
                    Ok((plan, result))
                })?;
                let cooling = [21, req_skill, plan.skill.unwrap_or(0)]
                    .into_iter()
                    .any(|id| {
                        host.kernel
                            .core
                            .cooldown_data(id, true)
                            .is_some_and(|data| {
                                let data = data.lock().unwrap();
                                n(&data["time"]) + n(&data["cooldown"]) > host.now() as f64
                            })
                    });
                if plan
                    .skill
                    .is_some_and(|skill| [210150, 210151].contains(&skill))
                    && result.is_some_and(|result| result >= -2)
                    && !cooling
                    && !(plan.has("future") && plan.time.is_some_and(|time| time < 0.))
                {
                    actor.state.lock().unwrap().queued = None;
                    actor.has_queued.store(false, Ordering::Release);
                    return actor.execute(dispatch, queued.request, plan, result, false);
                }
                if result.is_some_and(|result| result < -2 && ![-5, -12].contains(&result)) {
                    actor.state.lock().unwrap().queued = None;
                    actor.has_queued.store(false, Ordering::Release);
                    return Ok(());
                }
            }
            actor.poll_boomerang(key)
        })?;
        Ok(())
    }
}
