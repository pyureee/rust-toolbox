//! Dynamic Day: native clock/timezone selection, aero data and owned timers.
use crate::{
    chat::Chat,
    ports::{Millis, Port, Services},
    runtime::{Owner, Runtime},
    settings::Settings,
};
use anyhow::{Context, Result};
use chrono::{DateTime, Local, Timelike};
use serde_json::{json, Value};
use std::{
    path::Path,
    sync::{Arc, Mutex},
};
use toolbox_core::{Dispatch, FieldValue, HookOptions};

const LOOKS: [&str; 8] = [
    "night",
    "night-weather",
    "morning",
    "morning-weather",
    "day",
    "day-weather",
    "evening",
    "evening-weather",
];

pub(crate) fn defaults() -> Value {
    json!({"enabled":false,"timeType":"local","staticTime":"night","useWeather":false,
        "updateTryDelay":1800000,"delayAtSpawn":3000,"transitionTime":5})
}

pub(crate) fn validate_setting(key: &str, value: &Value) -> Result<()> {
    let valid = match key {
        "enabled" | "useWeather" => value.is_boolean(),
        "timeType" => matches!(value.as_str(), Some("local" | "static")),
        "staticTime" => matches!(
            value.as_str(),
            Some(
                "night"
                    | "night-weather"
                    | "morning"
                    | "morning-weather"
                    | "day"
                    | "day-weather"
                    | "evening"
                    | "evening-weather"
            )
        ),
        "updateTryDelay" => value
            .as_u64()
            .is_some_and(|n| (1000..=86_400_000).contains(&n)),
        "delayAtSpawn" => value.as_u64().is_some_and(|n| n <= 60_000),
        "transitionTime" => value.as_f64().is_some_and(|n| (0.0..=60.0).contains(&n)),
        _ => false,
    };
    anyhow::ensure!(valid, "Invalid Dynamic Day setting: {key}");
    Ok(())
}

#[derive(Default)]
struct State {
    last_aero: Option<String>,
    last_part: Option<String>,
    applied_aero: Option<String>,
    server_aeros: Vec<String>,
    interval: Option<u64>,
    spawn_timer: Option<u64>,
    in_game: bool,
    spawned: bool,
    pending_refresh: bool,
    pending_roll: bool,
    awaiting_topo_fin: bool,
    pending_spawn_apply: bool,
}
struct Day {
    state: Mutex<State>,
    settings: Arc<Settings>,
    bank: Arc<crate::settings::Bank>,
    data: Value,
    clock: Millis,
    random: crate::random::Random,
    has_topo_fin: bool,
}
impl Day {
    fn part(&self) -> Result<String> {
        let settings = self.settings.data();
        if settings["timeType"] == "static" {
            return Ok(settings["staticTime"]
                .as_str()
                .context("Missing static day state")?
                .into());
        }
        let hour = local_hour((self.clock)())?;
        let part = match hour {
            0..=4 | 23 => "night",
            5..=10 => "morning",
            11..=16 => "day",
            _ => "evening",
        };
        Ok(format!(
            "{part}{}",
            if self.settings.enabled("useWeather") {
                "-weather"
            } else {
                ""
            }
        ))
    }
    fn generate(&self, dispatch: &mut Dispatch, force: bool) -> Result<()> {
        self.generate_look(dispatch, force, false)
    }

    fn generate_look(&self, dispatch: &mut Dispatch, force: bool, random_once: bool) -> Result<()> {
        if self.settings.data_shared()["enabled"] != true {
            return Ok(());
        }
        let part = self.part()?;
        let (aero, awaiting_topo_fin) = {
            let mut state = self.state.lock().unwrap();
            // The one-shot timer owns the delayed spawn or server-clear restore.
            if !force
                && (!state.in_game
                    || state.awaiting_topo_fin
                    || !state.server_aeros.is_empty()
                    || state.spawn_timer.is_some()
                    || (state.last_part.as_deref() == Some(&part) && state.applied_aero.is_some()))
            {
                return Ok(());
            }
            let groups: &[&str] = if random_once {
                &LOOKS
            } else {
                &[part.as_str()]
            };
            let values: Vec<&str> = groups
                .iter()
                .filter_map(|key| self.data["enumAero"][*key].as_array())
                .flatten()
                .filter_map(Value::as_str)
                .filter(|aero| !aero.is_empty())
                .collect();
            anyhow::ensure!(!values.is_empty(), "Missing aero choices");
            let index =
                (((self.random)() * values.len() as f64).floor() as usize).min(values.len() - 1);
            let mut aero = values[index];
            let current = if random_once {
                state.applied_aero.as_deref()
            } else {
                state.last_aero.as_deref()
            };
            if force && current == Some(aero) {
                aero = values
                    .iter()
                    .copied()
                    .cycle()
                    .skip(index + 1)
                    .take(values.len() - 1)
                    .find(|candidate| *candidate != aero)
                    .unwrap_or(aero);
            }
            let aero = aero.to_owned();
            state.last_aero = Some(aero.clone());
            state.last_part = Some(part);
            (aero, state.awaiting_topo_fin)
        };
        if !awaiting_topo_fin {
            let blend = sanitize_blend(&self.settings.data()["transitionTime"], 5.0);
            self.apply(dispatch, aero, blend)?;
        }
        Ok(())
    }
    fn apply(&self, dispatch: &mut Dispatch, aero: String, blend: f32) -> Result<()> {
        let previous = {
            let state = self.state.lock().unwrap();
            if aero.is_empty()
                || state.awaiting_topo_fin
                || state.applied_aero.as_deref() == Some(aero.as_str())
            {
                return Ok(());
            }
            state.applied_aero.clone()
        };
        if let Some(previous) = previous {
            if !crate::packet::send(
                dispatch,
                "S_AERO",
                1,
                json!({"enabled":false,"blendTime":blend,"aeroSet":previous}),
            )? {
                return Ok(());
            }
            self.state.lock().unwrap().applied_aero = None;
        }
        if crate::packet::send(
            dispatch,
            "S_AERO",
            1,
            json!({"enabled":true,"blendTime":blend,"aeroSet":aero}),
        )? {
            let mut state = self.state.lock().unwrap();
            if !state.awaiting_topo_fin {
                state.applied_aero = Some(aero);
            }
        }
        Ok(())
    }
    fn start_interval(self: &Arc<Self>, runtime: &mut Runtime, owner: &Owner) -> Result<()> {
        let previous = self.state.lock().unwrap().interval.take();
        if let Some(id) = previous {
            runtime.cancel_timer(id);
        }
        let action = self.clone();
        let delay = delay(&self.settings, "updateTryDelay");
        let id = runtime.timer(owner, delay, Some(delay), move |_, dispatch, _| {
            if action.bank.dynamic_day_random_active() {
                return Ok(());
            }
            action.generate(dispatch, false)
        })?;
        self.state.lock().unwrap().interval = Some(id);
        Ok(())
    }
    fn refresh_appearance(&self, dispatch: &mut Dispatch) -> Result<()> {
        let (reroll, previous) = {
            let mut state = self.state.lock().unwrap();
            if (!state.pending_refresh && !state.pending_roll)
                || !state.in_game
                || !state.spawned
                || state.awaiting_topo_fin
                || state.spawn_timer.is_some()
                || !state.server_aeros.is_empty()
            {
                return Ok(());
            }
            let reroll = std::mem::take(&mut state.pending_roll);
            state.pending_refresh = false;
            (reroll, state.applied_aero.clone())
        };
        if self.settings.data_shared()["enabled"] == true {
            return self.generate_look(dispatch, reroll, reroll);
        }
        if let Some(previous) = previous {
            let blend = sanitize_blend(&self.settings.data_shared()["transitionTime"], 5.0);
            if crate::packet::send(
                dispatch,
                "S_AERO",
                1,
                json!({
                    "enabled":false,"blendTime":blend,"aeroSet":previous
                }),
            )? {
                self.state.lock().unwrap().applied_aero = None;
            }
        }
        Ok(())
    }
    fn reset_session(&self, runtime: &mut Runtime, in_game: bool) {
        let interval = self.state.lock().unwrap().interval.take();
        if let Some(id) = interval {
            runtime.cancel_timer(id);
        }
        self.cancel_spawn_timer(runtime);
        let mut state = self.state.lock().unwrap();
        state.in_game = in_game;
        state.spawned = false;
        state.pending_refresh = false;
        state.pending_roll = false;
        state.awaiting_topo_fin = false;
        state.pending_spawn_apply = false;
        state.applied_aero = None;
        state.server_aeros.clear();
    }
    fn cancel_spawn_timer(&self, runtime: &mut Runtime) {
        let timer = self.state.lock().unwrap().spawn_timer.take();
        if let Some(id) = timer {
            runtime.cancel_timer(id);
        }
    }
    fn schedule_spawn(self: &Arc<Self>, runtime: &mut Runtime, owner: &Owner, delay: u64) {
        self.cancel_spawn_timer(runtime);
        let action = self.clone();
        match runtime.timer(owner, delay, None, move |_, dispatch, _| {
            let aero = {
                let mut state = action.state.lock().unwrap();
                state.spawn_timer = None;
                if action.settings.data_shared()["enabled"] != true
                    || !state.in_game
                    || state.awaiting_topo_fin
                    || !state.server_aeros.is_empty()
                {
                    return Ok(());
                }
                state.last_aero.clone()
            };
            if let Some(aero) = aero {
                action.apply(dispatch, aero, 1.0)
            } else {
                action.generate(dispatch, false)
            }
        }) {
            Ok(id) => self.state.lock().unwrap().spawn_timer = Some(id),
            Err(error) => runtime.record_error(format!("{error:#}")),
        }
    }
}

fn sanitize_blend(value: &Value, fallback: f32) -> f32 {
    value
        .as_f64()
        .or_else(|| {
            let text = value.as_str()?.trim();
            (!text.is_empty()).then(|| crate::js_number::number_string(text))
        })
        .filter(|value| value.is_finite() && *value >= 0.0)
        .map_or(fallback, |value| (value.min(60.0) as f32) + 0.0)
}

fn sanitize_blend_f32(value: f32, fallback: f32) -> f32 {
    if value.is_finite() && value >= 0.0 {
        value.min(60.0) + 0.0
    } else {
        fallback
    }
}

fn local_hour(timestamp: u64) -> Result<u32> {
    let utc = DateTime::from_timestamp_millis(i64::try_from(timestamp)?)
        .context("Clock is out of range")?;
    Ok(utc.with_timezone(&Local).hour())
}
fn delay(settings: &Settings, key: &str) -> u64 {
    crate::js_number::timeout(crate::js_number::number(&settings.data()[key]))
}
pub(crate) fn install(
    root: &Path,
    runtime: &mut Runtime,
    owner: &Owner,
    dispatch: &mut Dispatch,
    chat: Arc<Chat>,
    clock: Millis,
    services: &Services,
) -> Result<Port> {
    let settings = services.settings.get("dynamic-day")?;
    let data: Value = serde_json::from_slice(&std::fs::read(
        root.join("modules/dynamic-day/data/aero.json"),
    )?)?;
    let day = Arc::new(Day {
        state: Mutex::new(State::default()),
        settings: settings.clone(),
        bank: services.settings.clone(),
        data,
        clock,
        random: services.random.clone(),
        has_topo_fin: dispatch.opcode_for_name("C_LOAD_TOPO_FIN").is_some(),
    });
    let owned = owner.clone();
    let rt = runtime.clone();
    let state = day.clone();
    runtime.hook_event(
        owner,
        dispatch,
        "S_LOGIN",
        HookOptions::default(),
        move |_, _| {
            let mut rt = rt.clone();
            state.reset_session(&mut rt, true);
            if let Err(error) = state.start_interval(&mut rt, &owned) {
                rt.record_error(format!("{error:#}"));
            }
            None
        },
    )?;
    for name in ["S_RETURN_TO_LOBBY", "S_EXIT"] {
        if name == "S_EXIT" && dispatch.opcode_for_name(name).is_none() {
            continue;
        }
        let state = day.clone();
        let rt = runtime.clone();
        runtime.hook_event(
            owner,
            dispatch,
            name,
            HookOptions::default(),
            move |_, _| {
                state.reset_session(&mut rt.clone(), false);
                None
            },
        )?;
    }
    if dispatch.opcode_for_name("S_LOAD_TOPO").is_some() {
        let state = day.clone();
        let rt = runtime.clone();
        runtime.hook_parsed_readonly(
            owner,
            dispatch,
            "S_LOAD_TOPO",
            3,
            HookOptions::default(),
            move |_, event, _, _| {
                state.cancel_spawn_timer(&mut rt.clone());
                if !matches!(event.get("quick"), Some(FieldValue::Bool(true))) {
                    let mut current = state.state.lock().unwrap();
                    current.in_game = false;
                    current.spawned = false;
                    current.applied_aero = None;
                    current.server_aeros.clear();
                    current.pending_spawn_apply = false;
                    current.awaiting_topo_fin = state.has_topo_fin;
                }
                None
            },
        )?;
    }
    if day.has_topo_fin {
        let state = day.clone();
        let rt = runtime.clone();
        let owned = owner.clone();
        runtime.hook_event(
            owner,
            dispatch,
            "C_LOAD_TOPO_FIN",
            HookOptions::default(),
            move |_, _| {
                let pending = {
                    let mut current = state.state.lock().unwrap();
                    current.awaiting_topo_fin = false;
                    std::mem::take(&mut current.pending_spawn_apply)
                };
                if pending {
                    state.schedule_spawn(
                        &mut rt.clone(),
                        &owned,
                        delay(&state.settings, "delayAtSpawn"),
                    );
                }
                None
            },
        )?;
    }
    let state = day.clone();
    let rt = runtime.clone();
    let owned = owner.clone();
    runtime.hook_event(
        owner,
        dispatch,
        "S_SPAWN_ME",
        HookOptions::default(),
        move |_, _| {
            let waiting = {
                let mut current = state.state.lock().unwrap();
                current.in_game = true;
                current.spawned = true;
                current.pending_spawn_apply = current.awaiting_topo_fin;
                current.awaiting_topo_fin
            };
            if waiting {
                state.cancel_spawn_timer(&mut rt.clone());
            } else {
                state.schedule_spawn(
                    &mut rt.clone(),
                    &owned,
                    delay(&state.settings, "delayAtSpawn"),
                );
            }
            None
        },
    )?;
    let state = day.clone();
    let rt = runtime.clone();
    let owned = owner.clone();
    runtime.hook_parsed_readonly(
        owner,
        dispatch,
        "S_AERO",
        1,
        HookOptions::default(),
        move |_, event, _, _| {
            let (
                Some(FieldValue::Bool(enabled)),
                Some(FieldValue::Float(blend_time)),
                Some(FieldValue::String(aero_set)),
            ) = (
                event.get("enabled"),
                event.get("blendTime"),
                event.get("aeroSet"),
            )
            else {
                return None;
            };
            if *enabled {
                state.cancel_spawn_timer(&mut rt.clone());
                let mut current = state.state.lock().unwrap();
                if !aero_set.is_empty() && !current.server_aeros.contains(aero_set) {
                    current.server_aeros.push(aero_set.clone());
                }
            } else {
                let restore = {
                    let mut current = state.state.lock().unwrap();
                    if aero_set.is_empty() {
                        current.server_aeros.clear();
                        current.applied_aero = None;
                    } else {
                        current.server_aeros.retain(|active| active != aero_set);
                        if current.applied_aero.as_ref() == Some(aero_set) {
                            current.applied_aero = None;
                        }
                    }
                    current.in_game
                        && !current.awaiting_topo_fin
                        && current.server_aeros.is_empty()
                        && current.applied_aero.is_none()
                };
                if restore {
                    let blend = sanitize_blend_f32(*blend_time, 1.0);
                    let settle_delay = ((blend * 1000.0).ceil() as u64 + 250).clamp(500, 10_000);
                    state.schedule_spawn(&mut rt.clone(), &owned, settle_delay);
                }
            }
            None
        },
    )?;
    let prefix = services
        .labels
        .get("dynamic-day")
        .filter(|s| !s.is_empty())
        .cloned()
        .unwrap_or_else(|| {
            crate::ports::revisions_shared()["dynamic-day"]["label"]
                .as_str()
                .unwrap_or("dynamic-day")
                .into()
        });
    let bank = services.settings.clone();
    let poll_rt = runtime.clone();
    let poll_owner = owner.clone();
    let poll_day = day.clone();
    let observed = Mutex::new((
        bank.dynamic_day_revision
            .load(std::sync::atomic::Ordering::Acquire),
        settings.data_shared(),
        0_u64,
    ));
    let poll = Arc::new(move |dispatch: &mut Dispatch| {
        let revision = bank
            .dynamic_day_revision
            .load(std::sync::atomic::Ordering::Acquire);
        let roll = bank
            .dynamic_day_roll
            .load(std::sync::atomic::Ordering::Acquire);
        let (visual_changed, period_changed, spawn_changed, reroll) = {
            let mut last = observed.lock().unwrap();
            if last.0 == revision && last.2 == roll {
                return poll_day.refresh_appearance(dispatch);
            }
            let next = poll_day.settings.data_shared();
            let changes = (
                (last.2 & 1 != 0 && roll & 1 == 0)
                    || last.1["enabled"] != next["enabled"]
                    || last.1["timeType"] != next["timeType"]
                    || if next["timeType"] == "static" {
                        last.1["staticTime"] != next["staticTime"]
                    } else {
                        last.1["useWeather"] != next["useWeather"]
                    },
                last.1["updateTryDelay"] != next["updateTryDelay"],
                last.1["delayAtSpawn"] != next["delayAtSpawn"],
                last.2 != roll && roll & 1 != 0,
            );
            *last = (revision, next, roll);
            changes
        };
        let (has_interval, pending_spawn) = {
            let state = poll_day.state.lock().unwrap();
            (
                state.interval.is_some(),
                state.spawn_timer.is_some()
                    && state.in_game
                    && !state.awaiting_topo_fin
                    && state.server_aeros.is_empty(),
            )
        };
        if period_changed && has_interval {
            poll_day.start_interval(&mut poll_rt.clone(), &poll_owner)?;
        }
        if spawn_changed && pending_spawn {
            poll_day.schedule_spawn(
                &mut poll_rt.clone(),
                &poll_owner,
                delay(&poll_day.settings, "delayAtSpawn"),
            );
        }
        if visual_changed || reroll {
            let mut state = poll_day.state.lock().unwrap();
            if visual_changed {
                state.last_part = None;
                state.last_aero = None;
                state.pending_refresh = true;
            }
            state.pending_roll = (state.pending_roll || reroll) && roll & 1 != 0;
        }
        poll_day.refresh_appearance(dispatch)
    });
    let commands = services.settings.clone();
    runtime.register_command(owner, &["dn"], move |_, dispatch, args| {
        let selector = args.first().map(|arg| arg.to_lowercase());
        let message = match selector.as_deref() {
            Some(action @ ("on" | "off")) => {
                commands.update_dynamic_day(serde_json::Map::from_iter([
                    ("enabled".into(), json!(action == "on")),
                ]))?;
                Some(format!("Dynamic Day {action}"))
            }
            Some("type") => {
                if !args
                    .get(1)
                    .is_some_and(|value| matches!(value.as_str(), "local" | "server" | "static"))
                {
                    Some("Invalid time type parameter!".into())
                } else {
                    settings.change("timeType", json!(args[1]), false)?;
                    Some(format!("Time type changed to \"{}\"", args[1]))
                }
            }
            Some("day") => {
                if settings.data()["timeType"] != "static" {
                    Some(
                        "You can't manually change current status - time type is not static".into(),
                    )
                } else if !args.get(1).is_some_and(|value| {
                    matches!(
                        value.as_str(),
                        "night"
                            | "night-weather"
                            | "morning"
                            | "morning-weather"
                            | "day"
                            | "day-weather"
                            | "evening"
                            | "evening-weather"
                    )
                }) {
                    Some("Invalid day type parameter!".into())
                } else {
                    settings.change("staticTime", json!(args[1]), false)?;
                    day.generate(dispatch, true)?;
                    None
                }
            }
            Some("weather") => Some(format!(
                "Apply weather: {}",
                settings.toggle("useWeather", false)?
            )),
            Some("roll") => {
                chat.message(
                    dispatch,
                    Some(&prefix),
                    "Applying different aero based on day time",
                )?;
                day.generate(dispatch, true)?;
                None
            }
            _ => {
                chat.message(dispatch, None, "Invalid command!")?;
                None
            }
        };
        if let Some(message) = message {
            chat.message(dispatch, Some(&prefix), &message)?;
        }
        Ok(Value::Null)
    })?;
    Ok(Port {
        owner: owner.clone(),
        settings: Some(services.settings.get("dynamic-day")?),
        save: true,
        cleanup: None,
        poll: Some(poll),
        save_state: None,
        restore_state: None,
    })
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_blends_fall_back_or_clamp_before_float_conversion() {
        for invalid in [
            Value::Null,
            json!(true),
            json!(""),
            json!("not a number"),
            json!("NaN"),
            json!("Infinity"),
            json!(-1e-100),
        ] {
            assert_eq!(sanitize_blend(&invalid, 5.0), 5.0, "{invalid}");
        }
        for (value, expected) in [
            (json!(0), 0.0),
            (json!(-0.0), 0.0),
            (json!("-0.0"), 0.0),
            (json!("2.5"), 2.5),
            (json!(1e100), 60.0),
        ] {
            let blend = sanitize_blend(&value, 5.0);
            assert_eq!(blend, expected, "{value}");
            assert!(blend.is_sign_positive(), "{value}");
        }
    }

    #[test]
    fn server_blends_fall_back_or_clamp() {
        for invalid in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, -1.0] {
            assert_eq!(sanitize_blend_f32(invalid, 1.0), 1.0);
        }
        for (value, expected) in [(0.0, 0.0), (-0.0_f32, 0.0), (2.5, 2.5), (f32::MAX, 60.0)] {
            let blend = sanitize_blend_f32(value, 1.0);
            assert_eq!(blend, expected);
            assert!(blend.is_sign_positive());
        }
    }

    #[test]
    fn dynamic_uses_the_machine_local_hour() {
        use chrono::TimeZone;

        for (month, expected_hour) in [(1, 13), (7, 14)] {
            let local = Local
                .with_ymd_and_hms(2024, month, 15, expected_hour, 30, 0)
                .single()
                .unwrap();
            assert_eq!(local_hour(local.timestamp_millis() as u64).unwrap(), expected_hour);
        }
        assert!(local_hour(u64::MAX).is_err());
    }
}
