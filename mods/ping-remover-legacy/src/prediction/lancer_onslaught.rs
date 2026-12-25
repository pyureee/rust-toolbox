//! Keeps the server from running a blocked Onslaught to its full distance.
//!
//! The game reports a blocked position with C_NOTIFY_LOCATION_IN_ACTION, then
//! stays quiet until it has moved another step. When Onslaught cancels a skill
//! that is still moving, that report leaves during the wind-up, possibly before
//! the server has even accepted the cast. If the character is then stuck, the
//! server never hears about it and travels the whole distance on its own.
//!
//! The report is repeated once, just after the forward movement starts, which
//! is when the game sends it in an ordinary blocked Onslaught. The moment comes
//! from the start of the cast. Waiting for the server's reply instead would land
//! at a different point of the movement for every ping.
use super::{
    host::{id, options, Host},
    skills::metadata::TypedAnimStep,
};
use anyhow::Result;
use serde_json::Value;
use std::sync::{Arc, Mutex};
use toolbox_plugin::Dispatch;

/// Movement after which the game reports its position again.
const REPORT_STEP: f64 = 20.;
/// One slow client frame, so a real report always goes first.
const FRAME_MS: f64 = 35.;

struct Report {
    action: u32,
    event: Value,
    timer: Option<u64>,
}
type State = Arc<Mutex<Option<Report>>>;

/// Milliseconds from the start of the cast to the first forward movement, and
/// to the point where a character that is not stuck has reported again.
fn window(steps: &[TypedAnimStep], speed: f64) -> Option<(f64, f64)> {
    if !speed.is_finite() || speed <= 0. {
        return None;
    }
    let moving = steps.iter().position(|step| step.distance > 0.)?;
    let wind_up: f64 = steps[..moving].iter().map(|s| f64::from(s.duration)).sum();
    if wind_up <= 0. {
        return None;
    }
    let step = &steps[moving];
    let travel = REPORT_STEP * f64::from(step.duration) / step.distance;
    Some((wind_up / speed, (wind_up + travel) / speed + FRAME_MS))
}

struct Running {
    action: u32,
    /// The game has not started the forward movement yet.
    winding_up: bool,
    /// Milliseconds until the report is repeated.
    remaining: f64,
}

/// The running Onslaught. Speed and start are read each time: the server may
/// correct the speed, and a cast it accepted late has its start moved by the
/// delay that ping does not explain. The game itself keeps its first start.
fn running(host: &Host) -> Result<Option<Running>> {
    let action = host.kernel.core.action_snap();
    let skill = action.last_stage_skill;
    if host.kernel.library.job() != 1
        || skill / 10000 != 3
        || !action.in_action
        || action.in_special_action
        || !host.kernel.library.alive()
        || !host.enabled(Some(skill))?
    {
        return Ok(None);
    }
    let Some(data) = host.kernel.tables.typed(skill) else {
        return Ok(None);
    };
    let now = host.now() as f64;
    Ok(data
        .anim_seq
        .first()
        .and_then(|steps| window(steps, action.speed_real))
        .map(|(moves, due)| Running {
            action: action.last_stage_id,
            winding_up: now - action.last_stage_stage_time < moves,
            remaining: action.last_stage_time + due - now,
        }))
}

fn clear(host: &Host, state: &State) {
    let report = state.lock().unwrap().take();
    if let Some(report) = report {
        host.cancel(report.timer);
    }
}

fn arm(host: &Host, state: &State, action: u32, delay: f64) -> Result<()> {
    let shared = state.clone();
    let timer = host.timer(delay.max(1.), move |host, dispatch| {
        repeat(host, dispatch, &shared, action)
    })?;
    if let Some(report) = state.lock().unwrap().as_mut() {
        report.timer = Some(timer);
    }
    Ok(())
}

fn repeat(host: &Host, dispatch: &mut Dispatch, state: &State, action: u32) -> Result<()> {
    if !state.lock().unwrap().as_ref().is_some_and(|r| r.action == action) {
        return Ok(());
    }
    let Some(cast) = running(host)?.filter(|cast| cast.action == action) else {
        clear(host, state);
        return Ok(());
    };
    if cast.remaining >= 1. {
        // The start or the speed was corrected in the meantime.
        return arm(host, state, action, cast.remaining);
    }
    let report = state.lock().unwrap().take();
    if let Some(report) = report {
        host.send_ref(dispatch, "C_NOTIFY_LOCATION_IN_ACTION", &report.event)?;
    }
    Ok(())
}

pub fn install(host: &Host, dispatch: &mut Dispatch) -> Result<()> {
    let state = State::default();
    let shared = state.clone();
    // After anti-desync, which may drop or adjust the report.
    host.hook_ro(
        dispatch,
        "C_NOTIFY_LOCATION_IN_ACTION",
        options(90., Some(false), Some(false)),
        move |host, _, event, _| {
            // Any newer report replaces the kept one.
            clear(host, &shared);
            let Some(cast) = running(host)? else {
                return Ok(None);
            };
            if id(&event["skill"]) / 10000 != 3 || !cast.winding_up {
                return Ok(None);
            }
            *shared.lock().unwrap() = Some(Report {
                action: cast.action,
                event: event.clone(),
                timer: None,
            });
            arm(host, &shared, cast.action, cast.remaining)?;
            Ok(None)
        },
    )?;
    // The server moved the character: the kept position is out of date.
    let shared = state.clone();
    host.hook_ro_me(
        dispatch,
        "S_INSTANT_MOVE",
        "gameId",
        options(90., None, Some(false)),
        move |host, _, event, _| {
            if host.me(event, "gameId") {
                clear(host, &shared);
            }
            Ok(None)
        },
    )?;
    host.reset_hooks(dispatch, move |host, _| {
        clear(host, &state);
        Ok(())
    })
}

#[cfg(test)]
#[path = "lancer_onslaught_tests.rs"]
mod tests;
