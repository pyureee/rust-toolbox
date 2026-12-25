//! Sorcerer Arcane Pulse full-charge guard.
//!
//! Keeps an early `C_PRESS_SKILL(press: false)` queued locally until the local
//! predicted Arcane Pulse charge reaches its final stage, then replays the
//! release locally without waiting for a server round trip.

use super::{
    host::Host,
    lancer_hits::Input,
    state::ActionState,
};
use serde_json::json;
use std::sync::Arc;

/// Sorcerer job ID (`templateId % 100 - 1 == 4`).
pub(super) const SORCERER: u32 = 4;

/// Returns `Some(final_stage)` if `skill` is a Sorcerer Arcane Pulse moving
/// charge skill (`4xx00`, `330100`, `330140`), explicitly excluding other
/// Sorcerer charge skills such as Mana Siphon (`19xx00`).
pub(super) fn final_stage(host: &Host, skill: u32) -> Option<u32> {
    if host.kernel.library.job() != SORCERER || !matches!(skill / 10000, 4 | 33) {
        return None;
    }
    let typed = host.kernel.tables.typed(skill)?;
    if !typed.is_moving_charge || typed.stage_count < 2 {
        return None;
    }
    Some((typed.stage_count - 1) as u32)
}

/// Whether `skill` belongs to the Sorcerer Arcane Pulse families (charge or
/// release variants, normal or Mana Boost / Apex).
#[inline]
pub(super) fn is_arcane_pulse_family(skill: u32) -> bool {
    matches!(skill / 10000, 4 | 33)
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Phase {
    /// Initial `C_PRESS_SKILL(press: true)` was accepted into PR's input queue
    /// and has not emitted local `S_ACTION_STAGE(stage: 0)` yet.
    Pending { token: u64 },
    /// Local Arcane Pulse charge action (`local_id`) is active and charging or
    /// holding at the final stage.
    Charging {
        local_id: u32,
        stage: u32,
        final_stage: u32,
        previous_server: u32,
        server_confirmed: bool,
    },
    /// Release has been triggered for `local_id` (either manually at final
    /// stage or via local replay upon reaching final stage); waiting for the
    /// charge action to transition into the granted attack or terminate.
    Releasing { local_id: u32 },
}

pub(super) struct Guard {
    pub skill: u32,
    pub phase: Phase,
    pub queued_release: Option<Input>,
}

impl Guard {
    pub fn pending(skill: u32, token: u64) -> Self {
        Self {
            skill,
            phase: Phase::Pending { token },
            queued_release: None,
        }
    }

    pub fn charging(
        skill: u32,
        local_id: u32,
        stage: u32,
        final_stage: u32,
        previous_server: u32,
        server_confirmed: bool,
    ) -> Self {
        Self {
            skill,
            phase: Phase::Charging {
                local_id,
                stage,
                final_stage,
                previous_server,
                server_confirmed,
            },
            queued_release: None,
        }
    }

    pub fn matches_pending(&self, token: u64) -> bool {
        matches!(self.phase, Phase::Pending { token: t } if t == token)
    }

    pub fn confirm_server_stage(&mut self, skill: u32, server_id: u32) {
        if self.skill != skill {
            return;
        }
        if let Phase::Charging {
            previous_server,
            server_confirmed,
            ..
        } = &mut self.phase
        {
            if server_id != 0 && server_id != *previous_server {
                *server_confirmed = true;
            }
        }
    }
}

/// Synchronizes `guard` against the live local `ActionState`.
///
/// If the internal guard state was lost while the local client is still
/// visibly performing a valid Arcane Pulse charge, this recovers a live
/// `Charging` guard directly from `action` so early-release queueing and
/// duplicate-packet blocking continue seamlessly.
pub(super) fn sync_or_recover(guard: &mut Option<Guard>, host: &Host, action: &ActionState) {
    let live = (action.in_action && !action.in_special_action)
        .then(|| {
            final_stage(host, action.last_stage_skill).map(|fs| {
                (
                    action.last_stage_skill,
                    action.last_stage_id,
                    action.last_stage_stage,
                    fs,
                )
            })
        })
        .flatten();

    match (guard.as_mut(), live) {
        (Some(g), Some((live_skill, live_id, live_stage, live_final))) => match &mut g.phase {
            Phase::Charging {
                local_id,
                stage,
                final_stage,
                ..
            } if *local_id == live_id => {
                *stage = live_stage;
                *final_stage = live_final;
            }
            Phase::Releasing { local_id } if *local_id == live_id => {}
            Phase::Pending { .. } if g.skill == live_skill => {
                let confirmed = live_server_confirmed(action, live_skill);
                g.phase = Phase::Charging {
                    local_id: live_id,
                    stage: live_stage,
                    final_stage: live_final,
                    previous_server: if confirmed { 0 } else { action.server_stage_id },
                    server_confirmed: confirmed,
                };
            }
            Phase::Pending { .. } => {
                // Pending cast has not replaced the currently running action yet.
            }
            _ => {
                let confirmed = live_server_confirmed(action, live_skill);
                *guard = Some(Guard::charging(
                    live_skill,
                    live_id,
                    live_stage,
                    live_final,
                    if confirmed { 0 } else { action.server_stage_id },
                    confirmed,
                ));
            }
        },
        (None, Some((live_skill, live_id, live_stage, live_final))) => {
            let confirmed = live_server_confirmed(action, live_skill);
            *guard = Some(Guard::charging(
                live_skill,
                live_id,
                live_stage,
                live_final,
                if confirmed { 0 } else { action.server_stage_id },
                confirmed,
            ));
        }
        (Some(g), None) => {
            if !matches!(g.phase, Phase::Pending { .. }) {
                *guard = None;
            }
        }
        (None, None) => {}
    }
}

fn live_server_confirmed(action: &ActionState, skill: u32) -> bool {
    action.has_server_stage
        && action.server_stage_id != 0
        && action.server_stage_skill == skill
        && action.server_stage_time >= action.last_stage_time
}

/// Refreshes a queued release packet's location and facing angle from PR's
/// tracked player position so moving/aiming during the charge is respected.
pub(super) fn refresh_position(host: &Host, input: &mut Input) {
    let pos = host.kernel.core.position_info();
    if !super::lancer_entry::has_loc(&pos["loc"]) {
        return;
    }
    let event = Arc::make_mut(input.materialize_event());
    event["loc"] = pos["loc"].clone();
    if let Some(w) = pos["w"].as_f64().filter(|w| w.is_finite()) {
        event["w"] = json!(w);
    }
    input.raw = None;
    input.wire_def = None;
}
