//! The first Shuriken can arrive just as the client finishes Heart but
//! before the server finishes it. Predict the visual immediately. Only the
//! physical request at that boundary needs to be aligned with Heart. A press
//! made earlier, while Heart still runs, is held by ninja_transitions and
//! released here at Heart's local end.
use super::*;
use crate::prediction::state::ActionState;

// bs.txt and bs2.txt project the server end 28–30 ms past the local end
// after accounting for the observed Shuriken round trip, bs22.txt 19 ms.
// This is a boundary relative to the end, never an extra delay on every
// keypress.
const HEART_TAIL_MS: u64 = 35;
const REPLY_GRACE_MS: f64 = 20.;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Phase {
    Deferred,
    Sent,
    Recovery,
}

pub(super) struct FirstThrow {
    game_id: u64,
    heart_id: u32,
    heart_skill: u32,
    local_id: u32,
    started: u64,
    send_at: u64,
    input: Input,
    phase: Phase,
}

impl FirstThrow {
    pub(super) fn prepare(host: &Host, previous: &ActionState, input: &Input) -> Option<Box<Self>> {
        let now = host.now();
        if input.fake
            || input.name != "C_START_SKILL"
            || input.skill() != 210100
            || input.is_continue()
            || previous.in_action
            || !matches!(previous.last_stage_skill, 150731 | 150732)
            || previous.last_end_type != 0
            || previous.last_end_id_opt() != Some(previous.last_stage_id)
            || previous.server_in_action != Some(true)
            || previous.server_stage_id == 0
            || previous.server_stage_skill != previous.last_stage_skill
            || previous.server_stage_time < previous.last_stage_time
            || !previous.last_end_time.is_finite()
            || now as f64 - previous.last_end_time > host.kernel.packet_buffer(0.)
            || !host.kernel.effects.has_abnormality(10154480, true)
            || [10154350, 10154351, 10154352]
                .iter()
                .any(|&id| host.kernel.effects.has_abnormality(id, true))
        {
            return None;
        }
        let send_at = (previous.last_end_time as u64)
            .saturating_add(HEART_TAIL_MS)
            .clamp(now, now.saturating_add(HEART_TAIL_MS));
        Some(Box::new(Self {
            game_id: host.kernel.library.game_id(),
            heart_id: previous.server_stage_id,
            heart_skill: previous.server_stage_skill,
            local_id: 0,
            started: now,
            send_at,
            input: input.clone(),
            phase: if send_at > now {
                Phase::Deferred
            } else {
                Phase::Sent
            },
        }))
    }

    pub(super) fn deferred(&self) -> bool {
        self.phase == Phase::Deferred
    }
}

impl Emulator {
    pub(super) fn watch_first_throw(self: &Arc<Self>, mut first: Box<FirstThrow>) -> Result<()> {
        let current = self.host.kernel.core.action_snap();
        if !current.in_action || current.last_stage_skill != 210112 {
            return Ok(());
        }
        let owner = current.last_stage_id;
        first.local_id = owner;
        let delay = first
            .deferred()
            .then(|| first.send_at.saturating_sub(self.host.now()));
        self.state.lock().unwrap().first_throw = Some(first);
        if let Some(ms) = delay {
            self.schedule_throw(owner, Phase::Deferred, ms as f64)?;
        }
        Ok(())
    }

    fn schedule_throw(self: &Arc<Self>, owner: u32, phase: Phase, delay: f64) -> Result<()> {
        let actor = Arc::downgrade(self);
        self.host.timer(delay, move |_, dispatch| {
            if let Some(actor) = actor.upgrade() {
                actor.dispatch_throw(dispatch, owner, phase)?;
            }
            Ok(())
        })?;
        Ok(())
    }

    pub(super) fn heart_ended(
        self: &Arc<Self>,
        dispatch: &mut Dispatch,
        event: &Value,
    ) -> Result<()> {
        let skill = id(&event["skill"]);
        if !matches!(skill, 150731 | 150732) {
            return Ok(());
        }
        let (owner, sent) = {
            let mut state = self.state.lock().unwrap();
            let Some(first) = state.first_throw.as_mut() else {
                return Ok(());
            };
            if first.heart_id != id(&event["id"]) || first.heart_skill != skill {
                return Ok(());
            }
            if event["type"] != 0 {
                state.first_throw = None;
                return Ok(());
            }
            match first.phase {
                Phase::Recovery => return Ok(()),
                Phase::Deferred => (first.local_id, None),
                Phase::Sent => {
                    first.phase = Phase::Recovery;
                    (first.local_id, Some(first.send_at))
                }
            }
        };
        // A real natural end arriving before our timer is already sufficient.
        // Taking the deferred request makes the original timer a no-op.
        let Some(sent) = sent else {
            return self.dispatch_throw(dispatch, owner, Phase::Deferred);
        };
        let (ping, jitter) = self.host.kernel.ping.values();
        let age = self.host.now().saturating_sub(sent) as f64;
        self.schedule_throw(
            owner,
            Phase::Recovery,
            (ping + jitter - age).max(0.) + REPLY_GRACE_MS,
        )
    }

    fn dispatch_throw(&self, dispatch: &mut Dispatch, owner: u32, phase: Phase) -> Result<()> {
        let mut first = {
            let mut state = self.state.lock().unwrap();
            if !state
                .first_throw
                .as_ref()
                .is_some_and(|f| f.local_id == owner && f.phase == phase)
            {
                return Ok(());
            }
            state.first_throw.take().unwrap()
        };
        let host = &self.host;
        let k = &host.kernel;
        let action = k.core.action_snap();
        let now = host.now();
        let ended = action.server_in_action == Some(false)
            && action.server_end_type == 0
            && action.server_end_skill == first.heart_skill
            && id(&action.server_end_value()["id"]) == first.heart_id;
        if self.closed.load(Ordering::Acquire)
            || k.library.job() != 11
            || k.library.game_id() != first.game_id
            || !k.library.alive()
            || !k.can_cast()
            || !host.enabled(Some(210100))?
            || !host.enabled(Some(210112))?
            || now.saturating_sub(first.started) as f64 > k.packet_buffer(0.) + HEART_TAIL_MS as f64
            || !action.in_action
            || action.in_special_action
            || action.last_stage_id != owner
            || action.last_stage_skill != 210112
            || action.server_stage_id != first.heart_id
            || action.server_stage_skill != first.heart_skill
            || !(ended || phase == Phase::Deferred && action.server_in_action == Some(true))
            || !k.effects.has_abnormality(10154480, true)
            || [10154350, 10154351, 10154352]
                .iter()
                .any(|&b| k.effects.has_abnormality(b, true))
            || [21, 210100, 210112].iter().any(|&s| {
                k.core.cooldown_snap(s, true).is_some_and(|cd| {
                    (phase == Phase::Recovery && cd.time >= first.started as f64)
                        || cd.time + cd.cooldown > now as f64
                })
            })
        {
            return Ok(());
        }
        // Recheck the original tier without re-resolving through the local
        // 10154350 that the visual just applied.
        let plan = Plan::new(210112).flag("noAction", true);
        let legal = host.evaluate(|e| e.can_cast_plan(&plan, first.input.request()))?;
        if legal != Some(-1) || k.core.is_on_cooldown(210100, None)? {
            return Ok(());
        }
        let Some(data) = k.tables.typed(210112) else {
            return Ok(());
        };
        if !action.speed_real.is_finite()
            || action.speed_real <= 0.
            || data.cancels.pending_start < 0.
        {
            return Ok(());
        }
        let ready =
            now.saturating_add((data.cancels.pending_start / action.speed_real).ceil() as u64);
        self.send_raw_input(dispatch, &first.input)?;
        if k.settings.debug() {
            let kind = if phase == Phase::Recovery {
                "retry"
            } else {
                "aligned"
            };
            self.helpers()?.log.debug(
                host,
                "SHURIKEN",
                vec![json!(format!(
                    "first throw {kind} after Heart, localId:{owner} elapsed:{}ms",
                    now.saturating_sub(first.started)
                ))],
            );
        }
        let mut state = self.state.lock().unwrap();
        state.first_leaves_at = Some((owner, ready));
        if phase == Phase::Deferred && !ended {
            first.send_at = now;
            first.phase = Phase::Sent;
            state.first_throw = Some(first);
        }
        Ok(())
    }

    pub(super) fn first_leaves_at(&self, local: u32) -> Option<u64> {
        self.state
            .lock()
            .unwrap()
            .first_leaves_at
            .filter(|(owner, _)| *owner == local)
            .map(|(_, time)| time)
    }
}
