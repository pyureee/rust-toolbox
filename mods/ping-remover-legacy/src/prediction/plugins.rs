//! Compiled packet plugins. Construction remains separate from whole-mod
//! registration until the emulation actor and class plugins are complete.
use super::host::{apply_distance, distance, id, number as n, numeric_u32, options, Host};
use anyhow::Result;
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex},
};
use toolbox_core::{FieldValue, FlatField, FlatHeaderReader, FlatLayout, Vec3};
use toolbox_plugin::{CowHookOutcome, Dispatch, PacketView};
fn skill(event: &Value) -> u32 {
    id(&event["skill"])
}
fn info(host: &Host, skill: u32, key: &str) -> Value {
    host.kernel
        .tables
        .info(skill)
        .and_then(|data| data.get(key).cloned())
        .unwrap_or(Value::Null)
}
fn cooldown(host: &Host, skill: u32, server: bool) -> Value {
    host.kernel
        .core
        .cooldown_data(skill, server)
        .map(|value| value.lock().unwrap().clone())
        .unwrap_or(Value::Null)
}
pub fn install_stateless(host: &Host, dispatch: &mut Dispatch) -> Result<()> {
    let esr_layout = host.flat_layout(dispatch, "S_EACH_SKILL_RESULT")?;
    let f_esr_target = esr_layout.as_deref().and_then(|l| l.field("target"));
    let f_esr_armor = esr_layout.as_deref().and_then(|l| l.field("superArmorId"));
    host.hook_lazy_cow(
        dispatch,
        "S_EACH_SKILL_RESULT",
        options(-5., None, Some(false)),
        move |host, dispatch, view, _| {
            if !host.kernel.settings.block() {
                return Ok(CowHookOutcome::Pass);
            }
            if let Some(r) = view.flat_header() {
                if !f_esr_target
                    .and_then(|f| r.read_u64(f))
                    .is_some_and(|t| host.kernel.library.is_me(t))
                    || f_esr_armor
                        .and_then(|f| r.read_u64(f))
                        .is_none_or(|v| v == 0)
                {
                    return Ok(CowHookOutcome::Pass);
                }
            }
            let fields = view.parsed(dispatch)?;
            if !fields
                .get("target")
                .and_then(FieldValue::as_u64)
                .is_some_and(|t| host.kernel.library.is_me(t))
                || fields
                    .get("superArmorId")
                    .and_then(FieldValue::as_u64)
                    .is_none_or(|v| v == 0)
                || !host.enabled(None)?
            {
                return Ok(CowHookOutcome::Pass);
            }
            let mut updated = fields.clone();
            if let Some(field) = updated.get_mut("superArmorId") {
                *field = match field {
                    FieldValue::UInt32(_) => FieldValue::UInt32(0),
                    FieldValue::Int32(_) => FieldValue::Int32(0),
                    FieldValue::UInt64(_) => FieldValue::UInt64(0),
                    FieldValue::Int64(_) => FieldValue::Int64(0),
                    _ => FieldValue::UInt32(0),
                };
            }
            Ok(CowHookOutcome::Modified(updated))
        },
    )?;
    let grace = Arc::new(Mutex::new(0.));
    let state = grace.clone();
    let stage_layout = host.flat_layout(dispatch, "S_ACTION_STAGE")?;
    let f_stage_gid = stage_layout.as_deref().and_then(|l| l.field("gameId"));
    let f_stage_skill = stage_layout.as_deref().and_then(|l| l.field("skill"));
    host.hook_lazy_ro(
        dispatch,
        "S_ACTION_STAGE",
        options(100., None, Some(false)),
        move |host, dispatch, view, _| {
            let skill_id = if let Some(r) = view.flat_header() {
                if !f_stage_gid
                    .and_then(|f| r.read_u64(f))
                    .is_some_and(|g| host.kernel.library.is_me(g))
                {
                    return Ok(None);
                }
                f_stage_skill
                    .and_then(|f| r.read_skill(f).map(|s| s.id).or_else(|| r.read_u32(f)))
                    .unwrap_or(0)
            } else {
                let fields = view.parsed(dispatch)?;
                if !fields
                    .get("gameId")
                    .and_then(FieldValue::as_u64)
                    .is_some_and(|g| host.kernel.library.is_me(g))
                {
                    return Ok(None);
                }
                match fields.get("skill") {
                    Some(FieldValue::SkillId(s) | FieldValue::SkillId32(s)) => s.id,
                    Some(v) => v.as_u64().unwrap_or(0) as u32,
                    None => 0,
                }
            };
            if host.enabled(Some(skill_id))?
                && host
                    .kernel
                    .tables
                    .typed(skill_id)
                    .is_some_and(|data| data.is_catch_back_or_short_tel)
            {
                *state.lock().unwrap() = host.now() as f64 + host.kernel.packet_buffer(100.);
            }
            Ok(None)
        },
    )?;
    let reset_grace = grace.clone();
    host.reset_hooks(dispatch, move |_, _| {
        *reset_grace.lock().unwrap() = 0.;
        Ok(())
    })?;
    host.hook_ro(
        dispatch,
        "S_CANNOT_START_SKILL",
        options(-5., None, Some(false)),
        move |host, _, event, fake| {
            if !host.enabled(Some(skill(event)))? {
                return Ok(None);
            }
            let mut grace = grace.lock().unwrap();
            if *grace > host.now() as f64 {
                return Ok(Some(false));
            }
            if fake {
                *grace = host.now() as f64 + host.kernel.packet_buffer(0.);
            }
            Ok(None)
        },
    )?;
    host.hook_ro(
        dispatch,
        "S_SYSTEM_MESSAGE",
        options(-5., None, Some(false)),
        |host, dispatch, event, _| {
            if !host.enabled(None)? {
                return Ok(None);
            }
            let message = dispatch.parse_system_message(event["message"].as_str().unwrap_or(""))?;
            match message.id.as_str() {
                "SMT_SKILL_FAIL_CATEGORY" => {
                    let action = host.kernel.core.action_snap();
                    let elapsed = host.now() as f64 - action.last_end_time;
                    if action.in_action
                        || (if elapsed.is_nan() { 0. } else { elapsed })
                            <= host.kernel.packet_buffer(0.)
                    {
                        return Ok(Some(false));
                    }
                }
                "SMT_BATTLE_SKILL_FAIL_LOW_STAMINA" => {
                    let key = match host.kernel.library.job() {
                        9 => Some("SMT_BATTLE_SKILL_FAIL_LOW_ARCANE"),
                        10 => Some("SMT_BATTLE_SKILL_FAIL_LOW_FURY"),
                        11 => Some("SMT_BATTLE_SKILL_FAIL_LOW_CHAKRA"),
                        12 => Some("SMT_BATTLE_SKILL_FAIL_LOW_MOON_LIGHT"),
                        _ => None,
                    };
                    if let Some(key) = key {
                        let message = dispatch.build_system_message(key, &BTreeMap::new())?;
                        host.send(dispatch, "S_SYSTEM_MESSAGE", json!({"message":message}))?;
                        return Ok(Some(false));
                    }
                }
                _ => {}
            }
            Ok(None)
        },
    )?;
    Ok(())
}
pub fn install_anti_desync(host: &Host, dispatch: &mut Dispatch) -> Result<()> {
    let tolerance = Arc::new(Mutex::new(-1.5));
    let state = tolerance.clone();
    let command = Arc::downgrade(&host.kernel.commands);
    host.kernel.commands.add(
        "desync",
        Arc::new(move |dispatch, args| {
            let command = command
                .upgrade()
                .ok_or_else(|| anyhow::anyhow!("Prediction commands closed"))?;
            let value = args
                .first()
                .map(|value| crate::js_number::number_string(value))
                .unwrap_or(f64::NAN);
            if !value.is_finite() {
                return command.message(dispatch, "Need to provide a valid value.");
            }
            *state.lock().unwrap() = -value;
            command.message(
                dispatch,
                &format!("Value set to {}", crate::js_number::display(value)),
            )
        }),
    );
    for name in [
        "C_START_SKILL",
        "C_START_TARGETED_SKILL",
        "C_START_COMBO_INSTANT_SKILL",
        "C_START_INSTANCE_SKILL",
        "C_START_INSTANCE_SKILL_EX",
        "C_PRESS_SKILL",
    ] {
        let layout = host.flat_layout(dispatch, name)?;
        let f_skill = layout.as_deref().and_then(|l| l.field("skill"));
        let f_loc = layout.as_deref().and_then(|l| l.field("loc"));
        host.hook_lazy_cow(
            dispatch,
            name,
            options(-10., Some(false), Some(false)),
            move |host, dispatch, view, _| {
                if let Some(r) = view.flat_header() {
                    let skill_id = f_skill
                        .and_then(|f| r.read_skill(f).map(|s| s.id).or_else(|| r.read_u32(f)))
                        .unwrap_or(0);
                    let loc = f_loc.and_then(|f| r.read_vec3(f));
                    if !host.enabled(Some(skill_id))? || !needs_correction_vec3(host, loc)? {
                        return Ok(CowHookOutcome::Pass);
                    }
                    let fields = view.parsed(dispatch)?;
                    let pos = server_position(host)?;
                    let mut updated = fields.clone();
                    updated.insert(
                        "loc".into(),
                        FieldValue::Vec3(Vec3 {
                            x: n(&pos["x"]),
                            y: n(&pos["y"]),
                            z: n(&pos["z"]),
                        }),
                    );
                    return Ok(CowHookOutcome::Modified(updated));
                }
                let fields = view.parsed(dispatch)?;
                let skill_id = match fields.get("skill") {
                    Some(FieldValue::SkillId(s) | FieldValue::SkillId32(s)) => s.id,
                    Some(v) => v.as_u64().unwrap_or(0) as u32,
                    None => 0,
                };
                let loc = match fields.get("loc") {
                    Some(FieldValue::Vec3(v) | FieldValue::Vec3fa(v)) => Some(*v),
                    _ => None,
                };
                if host.enabled(Some(skill_id))? && needs_correction_vec3(host, loc)? {
                    let pos = server_position(host)?;
                    let mut updated = fields.clone();
                    updated.insert(
                        "loc".into(),
                        FieldValue::Vec3(Vec3 {
                            x: n(&pos["x"]),
                            y: n(&pos["y"]),
                            z: n(&pos["z"]),
                        }),
                    );
                    return Ok(CowHookOutcome::Modified(updated));
                }
                Ok(CowHookOutcome::Pass)
            },
        )?;
    }
    let pl_layout = host.flat_layout(dispatch, "C_PLAYER_LOCATION")?;
    let f_pl_loc = pl_layout.as_deref().and_then(|l| l.field("loc"));
    host.hook_lazy_ro(
        dispatch,
        "C_PLAYER_LOCATION",
        options(-5., Some(false), Some(false)),
        move |host, dispatch, view, _| {
            if !host.enabled(None)? {
                return Ok(None);
            }
            let loc = if let Some(r) = view.flat_header() {
                f_pl_loc.and_then(|f| r.read_vec3(f))
            } else {
                let fields = view.parsed(dispatch)?;
                match fields.get("loc") {
                    Some(FieldValue::Vec3(v) | FieldValue::Vec3fa(v)) => Some(*v),
                    _ => None,
                }
            };
            Ok(if needs_correction_vec3(host, loc)? {
                Some(false)
            } else {
                None
            })
        },
    )?;
    let ae_layout = host.flat_layout(dispatch, "S_ACTION_END")?;
    let f_ae_gid = ae_layout.as_deref().and_then(|l| l.field("gameId"));
    let f_ae_skill = ae_layout.as_deref().and_then(|l| l.field("skill"));
    let f_ae_loc = ae_layout.as_deref().and_then(|l| l.field("loc"));
    host.hook_lazy_cow(
        dispatch,
        "S_ACTION_END",
        options(-10., Some(true), Some(false)),
        move |host, dispatch, view, _| {
            if let Some(r) = view.flat_header() {
                if !f_ae_gid
                    .and_then(|f| r.read_u64(f))
                    .is_some_and(|g| host.kernel.library.is_me(g))
                {
                    return Ok(CowHookOutcome::Pass);
                }
                let skill_id = f_ae_skill
                    .and_then(|f| r.read_skill(f).map(|s| s.id).or_else(|| r.read_u32(f)))
                    .unwrap_or(0);
                let loc = f_ae_loc.and_then(|f| r.read_vec3(f));
                if !host.enabled(Some(skill_id))?
                    || !needs_correction_vec3(host, loc)?
                    || [21, 22].contains(&host.kernel.tables.type_id(skill_id))
                {
                    return Ok(CowHookOutcome::Pass);
                }
            }
            let version = view.version();
            let fields = view.parsed(dispatch)?;
            if !fields
                .get("gameId")
                .and_then(FieldValue::as_u64)
                .is_some_and(|g| host.kernel.library.is_me(g))
            {
                return Ok(CowHookOutcome::Pass);
            }
            let skill_id = match fields.get("skill") {
                Some(FieldValue::SkillId(s) | FieldValue::SkillId32(s)) => s.id,
                Some(v) => v.as_u64().unwrap_or(0) as u32,
                None => 0,
            };
            let loc = match fields.get("loc") {
                Some(FieldValue::Vec3(v) | FieldValue::Vec3fa(v)) => Some(*v),
                _ => None,
            };
            if host.enabled(Some(skill_id))?
                && needs_correction_vec3(host, loc)?
                && ![21, 22].contains(&host.kernel.tables.type_id(skill_id))
            {
                let mut shared = crate::game_model::shared_packet(dispatch, version, fields);
                let mutable = Arc::make_mut(&mut shared);
                let pos = server_position(host)?;
                mutable["loc"] = pos.clone();
                let mut updated = fields.clone();
                updated.insert(
                    "loc".into(),
                    FieldValue::Vec3(Vec3 {
                        x: n(&pos["x"]),
                        y: n(&pos["y"]),
                        z: n(&pos["z"]),
                    }),
                );
                host.send_ref(dispatch, "S_INSTANT_MOVE", mutable)?;
                return Ok(CowHookOutcome::Modified(updated));
            }
            Ok(CowHookOutcome::Pass)
        },
    )?;
    host.hook_cow(
        dispatch,
        "C_NOTIFY_LOCATION_IN_ACTION",
        options(-5., Some(false), Some(false)),
        move |host, _, event, _| {
            if !host.enabled(Some(skill(event)))? {
                return Ok(None);
            }
            if needs_correction(host, &event["loc"])? {
                return Ok(Some(false));
            }
            if host.kernel.library.job() == 2 && skill(event) / 10000 == 17 {
                return Ok(None);
            }
            let loc = apply_distance(&event["loc"], n(&event["w"]), *tolerance.lock().unwrap());
            Arc::make_mut(event)["loc"] = loc;
            Ok(Some(true))
        },
    )?;
    Ok(())
}
fn server_position(host: &Host) -> Result<Value> {
    let action = host.kernel.core.action_snap();
    let stage = action.server_stage_value();
    let mut location = stage["loc"].clone();
    let heading = n(&stage["w"])
        + host.evaluate(|evaluate| {
            Ok(evaluate.direction_modifier(skill(stage), id(&stage["stage"]) as usize))
        })?;
    for entry in stage["animSeq"].as_array().into_iter().flatten() {
        location = apply_distance(&location, heading, n(&entry["distance"]));
    }
    Ok(location)
}
/// The server hasn't started the skill on screen yet. Its position is from the skill before, so
/// how far that one goes says nothing about this one. Once the skill was refused or its answer is
/// overdue, the server doesn't follow any more and the player has to stay with it.
fn server_is_behind(host: &Host, action: &super::state::ActionState) -> bool {
    (action.server_stage_skill / 10000 != action.last_stage_skill / 10000
        || action.server_stage_time < action.last_stage_time)
        && action.in_action
        && host.now() as f64 - action.last_stage_time
            <= host.answer_time(action.last_stage_skill)
}
fn needs_correction_vec3(host: &Host, location: Option<Vec3>) -> Result<bool> {
    let action = host.kernel.core.action_snap();
    let Some(last_loc) = action.last_stage_loc else {
        return Ok(false);
    };
    if action.server_in_action != Some(true)
        || !action.server_stage_has_anim_seq
        || host.now() as f64 - action.server_stage_time > 2500.
        || host.kernel.tables.type_id(action.last_stage_skill) == 42
        || server_is_behind(host, &action)
        || !host.enabled(action.has_server_stage.then_some(action.server_stage_skill))?
    {
        return Ok(false);
    }
    let loc_val = match location {
        Some(v) => json!({"x": v.x, "y": v.y, "z": v.z}),
        None => Value::Null,
    };
    let stage = action.server_stage_value();
    let last_val = json!({"x": last_loc.x, "y": last_loc.y, "z": last_loc.z});
    Ok(distance(&last_val, &loc_val) > distance(&stage["loc"], &server_position(host)?))
}
fn needs_correction(host: &Host, location: &Value) -> Result<bool> {
    let action = host.kernel.core.action_snap();
    let Some(last_loc) = action.last_stage_loc else {
        return Ok(false);
    };
    if action.server_in_action != Some(true)
        || !action.server_stage_has_anim_seq
        || host.now() as f64 - action.server_stage_time > 2500.
        || host.kernel.tables.type_id(action.last_stage_skill) == 42
        || server_is_behind(host, &action)
        || !host.enabled(action.has_server_stage.then_some(action.server_stage_skill))?
    {
        return Ok(false);
    }
    let stage = action.server_stage_value();
    let last_val = json!({"x": last_loc.x, "y": last_loc.y, "z": last_loc.z});
    Ok(distance(&last_val, location) > distance(&stage["loc"], &server_position(host)?))
}
#[derive(Default)]
struct ItemState {
    timer: Option<u64>,
    status: u32,
    game_id: u64,
}
pub fn install_items(host: &Host, dispatch: &mut Dispatch) -> Result<()> {
    let state = Arc::new(Mutex::new(ItemState::default()));
    let shared = state.clone();
    host.hook_ro_me(
        dispatch,
        "S_USER_STATUS",
        "gameId",
        options(100., Some(false), Some(false)),
        move |host, _, event, _| {
            if !host.me(event, "gameId") {
                return Ok(None);
            }
            let status = id(&event["status"]);
            let game_id = host.kernel.library.game_id();
            let previous = {
                let mut items = shared.lock().unwrap();
                items.status = status;
                items.game_id = game_id;
                items.timer.take()
            };
            if let Some(timer) = previous {
                host.runtime.clone().cancel_timer(timer);
            }
            if status == 2 {
                let weak = host.downgrade();
                let items = shared.clone();
                let timer_id =
                    host.runtime
                        .clone()
                        .timer(&host.owner, 300, Some(300), move |_, _, _| {
                            let Ok(host) = weak.upgrade() else {
                                return Ok(());
                            };
                            let active = {
                                let items = items.lock().unwrap();
                                items.status == 2 && items.game_id == game_id
                            };
                            if !active
                                || !host.kernel.library.is_me(game_id)
                                || host.kernel.library.in_combat()
                                || !host.kernel.library.alive()
                            {
                                return Ok(());
                            }
                            let party = host.kernel.library.group("party");
                            if !party
                                .as_object()
                                .into_iter()
                                .flatten()
                                .any(|(_, member)| member["status"] == 1)
                            {
                                host.kernel.core.decrease_cooldowns(300.);
                            }
                            Ok(())
                        })?;
                shared.lock().unwrap().timer = Some(timer_id);
            }
            Ok(None)
        },
    )?;
    host.reset_hooks(dispatch, move |host, _| {
        let previous = {
            let mut items = state.lock().unwrap();
            items.status = 0;
            items.game_id = 0;
            items.timer.take()
        };
        if let Some(timer) = previous {
            host.runtime.clone().cancel_timer(timer);
        }
        Ok(())
    })?;
    Ok(())
}
#[derive(Default)]
struct Lockons {
    /// What the game has been told is locked.
    targets: Vec<Value>,
    /// What the server refused. Only the server answers for these any more.
    refused: Vec<Value>,
    /// Everything the running skill asked for.
    asked: Vec<Value>,
    action: u32,
}
pub fn install_lockons(host: &Host, dispatch: &mut Dispatch) -> Result<()> {
    let state = Arc::new(Mutex::new(Lockons::default()));
    let answers = state.clone();
    host.hook_ro(
        dispatch,
        "S_CAN_LOCKON_TARGET",
        options(-5., Some(false), Some(false)),
        move |host, _, event, _| {
            if !host.enabled(Some(skill(event)))? {
                return Ok(None);
            }
            let action = host.kernel.core.action_snap().last_stage_id;
            let target = &event["target"];
            let mut state = answers.lock().unwrap();
            if action != state.action || !state.asked.contains(target) {
                // About a skill that is over.
                return Ok(Some(false));
            }
            let locked = state.targets.contains(target);
            let refused = state.refused.contains(target);
            if event["success"] == true {
                if !locked {
                    state.refused.retain(|other| other != target);
                    state.targets.push(target.clone());
                    return Ok(None);
                }
            } else if locked || refused {
                state.targets.retain(|other| other != target);
                if !refused {
                    state.refused.push(target.clone());
                }
                return Ok(None);
            }
            // The game knows this already.
            Ok(Some(false))
        },
    )?;
    let reset_lockons = state.clone();
    host.reset_hooks(dispatch, move |_, _| {
        *reset_lockons.lock().unwrap() = Lockons::default();
        Ok(())
    })?;
    host.hook_ro(
        dispatch,
        "C_CAN_LOCKON_TARGET",
        options(-5., None, Some(false)),
        move |host, dispatch, event, _| {
            if !host.enabled(Some(skill(event)))? {
                return Ok(None);
            }
            let action = host.kernel.core.action_snap();
            let target = event["target"].clone();
            {
                let mut state = state.lock().unwrap();
                if action.last_stage_id != state.action {
                    *state = Lockons { action: action.last_stage_id, ..Default::default() };
                }
                if !state.asked.contains(&target) {
                    state.asked.push(target.clone());
                }
                if state.targets.contains(&target) || state.refused.contains(&target) {
                    return Ok(None);
                }
            }
            let data = info(host, skill(event), "lockon");
            let player = host
                .kernel
                .library
                .group("players")
                .get(target.to_string())
                .is_some();
            let mob = host
                .kernel
                .library
                .group("mobs")
                .get(target.to_string())
                .is_some();
            let party = target.as_u64().is_some_and(|id| {
                host.kernel
                    .library
                    .group("party")
                    .get(id.to_string())
                    .is_some()
            });
            let mut eligible = !crate::settings::truthy(&data) && player;
            let mut maximum = if crate::settings::truthy(&data) {
                0.
            } else {
                50.
            };
            for entry in data.as_array().into_iter().flatten() {
                for (key, value) in entry.as_object().into_iter().flatten() {
                    maximum += n(value);
                    eligible |= match key.as_str() {
                        "enemyOrPvp" => player || mob,
                        "allyExceptMe" => player,
                        "raidExceptMe" | "raid" => party,
                        _ => {
                            host.runtime
                                .record_error(format!("PR lockon: unknown target kind {key}"));
                            false
                        }
                    };
                }
            }
            if crate::settings::truthy(&data) {
                maximum += if action.has_effects {
                    action.effects_typed.lockon
                } else {
                    n(&action.effects["lockon"])
                };
            }
            if eligible {
                let mut state = state.lock().unwrap();
                if state.targets.len() as f64 >= maximum {
                    return Ok(None);
                }
                state.targets.push(target);
            }
            let mut reply = event.clone();
            reply["success"] = json!(eligible);
            host.send(dispatch, "S_CAN_LOCKON_TARGET", reply)?;
            // Source callback mutates only the synthetic reply, not the request.
            Ok(None)
        },
    )?;
    Ok(())
}
/// Disabled to match `ping-remover-asura/libs/plugins/projectiles.js` (immediate `return;`).
pub fn install_projectiles(_host: &Host, _dispatch: &mut Dispatch) -> Result<()> {
    Ok(())
}

/// Applies `fast_pb.js` abnormality timing overrides for Gunner Point Blank (`40801/40802/40830`).
pub fn apply_fast_pb_speed(host: &Host) -> Result<()> {
    if host.kernel.library.job() != 9 {
        return Ok(());
    }
    let pb = host.kernel.settings.pb();
    for skill_id in [40801u32, 40802, 40830] {
        if !host.kernel.tables.contains(skill_id) {
            continue;
        }
        host.kernel.tables.edit(skill_id, |skill| {
            if let Some(entries) = skill["abnormalityApply"].as_array_mut() {
                for entry in entries {
                    let abnorm_id = id(&entry["id"]);
                    if [10152000, 10152001].contains(&abnorm_id) {
                        entry["fixed"] = json!(false);
                        entry["delay"] = json!(pb);
                    }
                }
            }
            Ok(())
        })?;
    }
    Ok(())
}

/// Ports `ping-remover-asura/libs/plugins/fast_pb.js` (`pr pb <210..420>`).
pub fn install_fast_pb(host: &Host, _dispatch: &mut Dispatch) -> Result<()> {
    let weak = host.downgrade();
    host.kernel.commands.add(
        "pb",
        Arc::new(move |dispatch, args| {
            let host = weak.upgrade()?;
            let speed = args
                .first()
                .map(|arg| crate::js_number::number_string(arg))
                .unwrap_or(f64::NAN);
            if !speed.is_finite() {
                return host
                    .kernel
                    .commands
                    .message(dispatch, "Please enter a number to specify speed");
            }
            if !(210.0..=420.0).contains(&speed) {
                return host
                    .kernel
                    .commands
                    .message(dispatch, "PB speed should be between [210, 420]");
            }
            host.kernel.settings.mutate(|settings| {
                settings["pb"] = json!(speed);
            });
            apply_fast_pb_speed(&host)?;
            host.kernel.commands.message(
                dispatch,
                &format!(
                    "PB speed has been set to {}ms",
                    crate::js_number::display(speed)
                ),
            )
        }),
    );
    let weak = host.downgrade();
    host.runtime.clone().on(
        &host.owner,
        "prediction.skills.loaded",
        false,
        move |_, _, _| {
            let Ok(host) = weak.upgrade() else {
                return Ok(());
            };
            apply_fast_pb_speed(&host)
        },
    )?;
    apply_fast_pb_speed(host)
}

/// Tracks Gunner crystal, gear, and etching passivities (`effects.js` lines 276–326)
/// strictly when `job == 9`.
pub fn install_gunner_gear_passivities(host: &Host, dispatch: &mut Dispatch) -> Result<()> {
    host.hook_ro_for_job(
        dispatch,
        9,
        "S_ITEMLIST",
        options(96., None, Some(false)),
        |host, dispatch, event, _| {
            let is_equipment = id(&event["container"]) == 14;
            if is_equipment {
                host.kernel.effects.clear_gunner_etchings();
            }
            host.kernel.effects.sync_gunner_gear_passivities();
            if is_equipment
                && dispatch.opcode_for_name("C_SHOW_ITEM_TOOLTIP_EX").is_some()
            {
                if let Ok(ver) = dispatch.latest_version("C_SHOW_ITEM_TOOLTIP_EX") {
                    let player = host.kernel.library.player_shared();
                    for item in event["items"].as_array().into_iter().flatten() {
                        if [1, 4].contains(&id(&item["slot"]))
                            && crate::settings::truthy(&item["hasEtching"])
                        {
                            let req = json!({
                                "type": 21,
                                "dbid": item["dbid"],
                                "extraValue": 0,
                                "compareWith": 0,
                                "owner": {
                                    "serverId": player["serverId"],
                                    "playerId": player["playerId"],
                                    "name": player["name"],
                                },
                            });
                            let _ = crate::packet::send_ref(
                                dispatch,
                                "C_SHOW_ITEM_TOOLTIP_EX",
                                ver,
                                &req,
                            );
                        }
                    }
                }
            }
            Ok(None)
        },
    )?;
    if dispatch.opcode_for_name("S_SHOW_ITEM_TOOLTIP").is_some() {
        if let Ok(ver) = dispatch.latest_version("S_SHOW_ITEM_TOOLTIP") {
            let host_clone = host.clone();
            host.runtime.clone().hook_parsed_readonly(
                &host.owner,
                dispatch,
                "S_SHOW_ITEM_TOOLTIP",
                ver,
                options(95., None, Some(false)),
                move |_, fields, _, _| {
                    if host_clone.kernel.library.job() != 9 {
                        return None;
                    }
                    let mut ids = [0u32; 3];
                    let mut len = 0usize;
                    for key in ["etching1", "etching2", "etching3"] {
                        if let Some(val) = fields
                            .get(key)
                            .and_then(FieldValue::as_u64)
                            .map(|v| v as u32)
                            .filter(|&v| v != 0)
                        {
                            ids[len] = val;
                            len += 1;
                        }
                    }
                    if len > 0 {
                        host_clone.kernel.effects.record_gunner_etchings(&ids[..len]);
                    }
                    None
                },
            )?;
        }
    }
    Ok(())
}
#[derive(Default)]
struct Recall {
    action: Option<u32>,
    deferred: Option<Value>,
}
pub fn install_recall(host: &Host, dispatch: &mut Dispatch) -> Result<()> {
    let state = Arc::new(Mutex::new(Recall::default()));
    for name in ["S_ACTION_STAGE", "S_ACTION_END"] {
        let shared = state.clone();
        host.hook_cow_for_job(
            dispatch,
            9,
            name,
            options(-10., Some(false), Some(false)),
            move |host, dispatch, event, _| {
                if !recall_supported(host)?
                    || !host.me(event, "gameId")
                    || skill(event) as i64 - i64::from(host.kernel.library.template_id()) * 100 != 8
                {
                    return Ok(None);
                }
                let enabled = host.enabled(None)?;
                let action_id = id(&event["id"]);
                if name == "S_ACTION_STAGE" {
                    if !enabled {
                        shared.lock().unwrap().deferred = None;
                        return Ok(None);
                    }
                    Arc::make_mut(event)["skill"] = json!(210300);
                    let mut state = shared.lock().unwrap();
                    state.action = Some(action_id);
                    state.deferred = None;
                    return Ok(Some(true));
                }
                let deferred = {
                    let mut state = shared.lock().unwrap();
                    if state.action == Some(action_id) {
                        state.action = None;
                        state.deferred.take()
                    } else {
                        None
                    }
                };
                if !enabled {
                    return Ok(None);
                }
                Arc::make_mut(event)["skill"] = json!(210300);
                if let Some(deferred) = deferred.filter(|_| host.kernel.library.alive()) {
                    let name = deferred["_name"]
                        .as_str()
                        .unwrap_or("C_START_INSTANCE_SKILL_EX");
                    host.send_ref(dispatch, name, &deferred)?;
                }
                Ok(Some(true))
            },
        )?;
    }
    for name in [
        "C_START_SKILL",
        "C_START_TARGETED_SKILL",
        "C_START_COMBO_INSTANT_SKILL",
        "C_START_INSTANCE_SKILL",
        "C_START_INSTANCE_SKILL_EX",
        "C_PRESS_SKILL",
    ] {
        let shared = state.clone();
        host.hook_ro_for_job(
            dispatch,
            9,
            name,
            options(-10., Some(false), Some(false)),
            move |host, dispatch, _, _| {
                if !host.enabled(None)? {
                    shared.lock().unwrap().deferred = None;
                    return Ok(None);
                }
                if !recall_supported(host)? || shared.lock().unwrap().action.is_none() {
                    return Ok(None);
                }
                let last = host.kernel.core.last_latest_shared();
                host.send(
                    dispatch,
                    "S_CANNOT_START_SKILL",
                    json!({"skill":last["skill"]}),
                )?;
                if name == "C_START_INSTANCE_SKILL_EX" {
                    shared.lock().unwrap().deferred = Some((*last).clone());
                }
                Ok(Some(false))
            },
        )?;
    }
    let shared = state.clone();
    host.hook_ro_for_job(
        dispatch,
        9,
        "S_CREATURE_LIFE",
        options(100., None, Some(false)),
        move |host, _, event, _| {
            if host.me(event, "gameId") && event["alive"] == false {
                *shared.lock().unwrap() = Recall::default();
            }
            Ok(None)
        },
    )?;
    host.reset_hooks(dispatch, move |_, _| {
        *state.lock().unwrap() = Recall::default();
        Ok(())
    })?;
    Ok(())
}
fn recall_supported(host: &Host) -> Result<bool> {
    Ok(host.kernel.library.job() == 9 && host.evaluate(|evaluate| Ok(evaluate.supported(210300)))?)
}

pub(super) fn install_easy_ohs(
    host: &Host,
    dispatch: &mut Dispatch,
    log: Arc<super::log::Log>,
) -> Result<()> {
    const SLAYER: u32 = 2;
    const OVERHAND_STRIKE: u32 = 8;
    const BASE_SUBSKILL: u32 = 0;
    const FAST_OVERHAND_STRIKE: u32 = 301604;
    const RESEND_DELAY_MS: f64 = 1.;

    host.kernel.settings.mutate(|settings| {
        if settings.get("easy_ohs").is_none() {
            settings["easy_ohs"] = json!(true);
        }
    });

    let last_ohs: Arc<Mutex<Option<(String, Arc<Value>, u64)>>> = Arc::new(Mutex::new(None));
    let capture = last_ohs.clone();
    host.hook_ro_for_job(
        dispatch,
        SLAYER,
        "C_START_SKILL",
        options(-100., Some(false), Some(false)),
        move |host, _, event, _| {
            if skill(event) / 10000 == OVERHAND_STRIKE {
                *capture.lock().unwrap() = Some((
                    "C_START_SKILL".to_owned(),
                    Arc::new(event.clone()),
                    host.now(),
                ));
            }
            Ok(None)
        },
    )?;
    for name in ["S_LOGIN", "S_RETURN_TO_LOBBY"] {
        let clear = last_ohs.clone();
        host.runtime.clone().hook_event(
            &host.owner,
            dispatch,
            name,
            options(0., None, Some(false)),
            move |_, _| {
                *clear.lock().unwrap() = None;
                None
            },
        )?;
    }

    host.hook_ro_for_job(
        dispatch,
        SLAYER,
        "S_ACTION_STAGE",
        options(100., Some(true), Some(false)),
        move |host, _, event, _| {
            let stage_skill = skill(event);
            if !host.me(event, "gameId")
                || id(&event["stage"]) != 0
                || stage_skill / 10000 != OVERHAND_STRIKE
                || stage_skill % 100 != BASE_SUBSKILL
                || !host.kernel.settings.easy_ohs()
                || !host.enabled(Some(stage_skill))?
                || !host.kernel.effects.has_abnormality(FAST_OVERHAND_STRIKE, false)
            {
                return Ok(None);
            }

            let stage_id = id(&event["id"]);
            let triggered_at = host.now() as f64;
            log.debug(host, "EASY-OHS", vec![json!("fixing fast OHS")]);
            let player = host.kernel.library.game_id();
            let saved = last_ohs.clone();
            host.timer(RESEND_DELAY_MS, move |host, dispatch| {
                if host.kernel.library.job() != SLAYER
                    || !host.kernel.library.is_me(player)
                    || !host.kernel.settings.easy_ohs()
                    || !host.enabled(Some(stage_skill))?
                    || !host.kernel.effects.has_abnormality(FAST_OVERHAND_STRIKE, false)
                {
                    return Ok(());
                }
                let action = host.kernel.core.action_snap();
                if !action.in_action
                    || action.last_stage_id != stage_id
                    || action.last_stage_skill != stage_skill
                {
                    return Ok(());
                }
                // Abort if the player pressed a different skill after this stage triggered.
                let latest = host.kernel.core.last_latest_shared();
                let latest_skill = skill(&latest);
                let latest_time = n(&latest["_time"]);
                if latest_skill != 0
                    && latest_skill / 10000 != OVERHAND_STRIKE
                    && latest_time.is_finite()
                    && latest_time >= triggered_at
                {
                    return Ok(());
                }
                let packet = saved
                    .lock()
                    .unwrap()
                    .clone()
                    .filter(|(_, _, ts)| host.now().saturating_sub(*ts) <= 1000);
                if let Some((name, event, _)) = packet {
                    host.send_ref(dispatch, &name, &event)?;
                }
                Ok(())
            })?;
            Ok(None)
        },
    )
}

/// The cooldowns the server gave in this fight. The skill tables only have the ones without gear,
/// glyphs and buffs, so the first use waits for the server and the next ones show its number at once.
#[derive(Default)]
struct Fight {
    gear: u64,
    /// When each skill was used, until the server answers.
    used: BTreeMap<u32, f64>,
    /// By skill and the buffs that change its cooldown.
    known: BTreeMap<(u32, Vec<u32>), Known>,
    /// The server answers for every version of the used skill at once, in any order.
    answer: Option<Answer>,
    /// Answers for versions, which can come before the one for the used skill.
    versions: Vec<(u32, f64, f64)>,
}
struct Known {
    /// Without the buffs, so that one more stack of a buff does not make it unknown.
    full: f64,
    /// The server gave something else last time, so wait until it says the same twice.
    changed: bool,
    skills: Vec<u32>,
}
struct Answer {
    key: (u32, Vec<u32>),
    cooldown: f64,
    time: f64,
}
impl Fight {
    /// Different gear means different cooldowns.
    fn wear(&mut self, gear: u64) {
        if self.gear != gear {
            self.gear = gear;
            self.known.clear();
        }
    }
    fn learn(&mut self, skill: u32, (buffs, left): (Vec<u32>, f64), cooldown: f64, now: f64) {
        let full = cooldown / left;
        let key = (skill, buffs);
        let changed = self.known.get(&key).is_some_and(|known| (known.full - full).abs() > full * 0.02);
        let mut skills = vec![skill];
        for &(version, same, time) in &self.versions {
            if version / 10000 == skill / 10000 && same == cooldown && now - time <= 20. && !skills.contains(&version) {
                skills.push(version);
            }
        }
        self.known.insert(key.clone(), Known { full, changed, skills });
        self.answer = Some(Answer { key, cooldown, time: now });
    }
    fn learn_version(&mut self, skill: u32, cooldown: f64, now: f64) {
        self.versions.retain(|(_, _, time)| now - time <= 20.);
        self.versions.push((skill, cooldown, now));
        let Some(answer) = self.answer.as_ref().filter(|answer| {
            answer.key.0 / 10000 == skill / 10000 && answer.cooldown == cooldown && now - answer.time <= 20.
        }) else {
            return;
        };
        if let Some(known) = self.known.get_mut(&answer.key).filter(|known| !known.skills.contains(&skill)) {
            known.skills.push(skill);
        }
    }
    /// What the server will most likely give and for which skills, or nothing if that was not seen yet.
    fn expect(&self, skill: u32, (buffs, left): (Vec<u32>, f64)) -> Option<(f64, Vec<u32>)> {
        let known = self.known.get(&(skill, buffs)).filter(|known| !known.changed)?;
        Some(((known.full * left).round(), known.skills.clone()))
    }
}
/// How much later or earlier than shown the server may say a cooldown ends before the icon is corrected.
const SAME_COOLDOWN: std::ops::RangeInclusive<f64> = -50.0..=100.0;

struct PredictedCooldown {
    skill: u32,
    owner: Option<std::sync::Weak<Mutex<super::state::CachedValue>>>,
}
struct PendingReset {
    linked: Vec<PredictedCooldown>,
    /// The ones the game shows, and when they end.
    shown: Vec<(u32, f64)>,
    source: u32,
    timestamp: f64,
    timer: Option<u64>,
}
#[derive(Default)]
struct Cooldowns {
    timer: Option<u64>,
    gunner_timers: BTreeMap<u32, u64>,
    next: u64,
    pending: BTreeMap<u64, PendingReset>,
    /// A predicted cooldown is being sent now that the game must not show.
    predicting: bool,
    fight: Fight,
    /// Remembered cooldowns that the game already shows, and when they end.
    shown: BTreeMap<u32, f64>,
    /// When the server last put a skill, or a version of it, on cooldown.
    started: BTreeMap<u32, f64>,
}
/// Whether the server already gave the cooldown of a skill used at `used`. Thunderbolt gets a shorter
/// one right after it, which must not be mistaken for a reduction from before the cast.
fn server_answered(host: &Host, state: &Mutex<Cooldowns>, skill: u32, used: f64) -> bool {
    state.lock().unwrap().started.get(&(skill / 10000)).is_some_and(|time| *time > used)
        || host.kernel.core.cooldown_snap(skill / 10000, true).is_some_and(|cd| {
            cd.time > used && cd.source != super::state::CooldownSource::Decrease
        })
}
pub fn install_cooldown(host: &Host, dispatch: &mut Dispatch) -> Result<()> {
    let state = Arc::new(Mutex::new(Cooldowns::default()));
    for name in ["S_DECREASE_COOLTIME_SKILL", "S_START_COOLTIME_SKILL"] {
        let state = state.clone();
        host.hook_cow(
            dispatch,
            name,
            options(-5., Some(false), Some(false)),
            move |host, _, event, _| {
                let skill = skill(event);
                let cooldown = n(&event["cooldown"]);
                if name == "S_START_COOLTIME_SKILL" && cooldown > 0. {
                    let now = host.now() as f64;
                    let used = {
                        let mut state = state.lock().unwrap();
                        state.started.insert(skill / 10000, now);
                        state.fight.used.remove(&skill)
                    };
                    if used.is_some_and(|used| now - used < 10_000.) {
                        let buffs = cooldown_buffs(host, skill, true);
                        let gear = host.kernel.effects.gear_key();
                        let fight = &mut state.lock().unwrap().fight;
                        fight.wear(gear);
                        fight.learn(skill, buffs, cooldown, now);
                    } else {
                        state.lock().unwrap().fight.learn_version(skill, cooldown, now);
                    }
                }
                if !host.enabled(Some(skill))? {
                    return Ok(None);
                }
                let adjust = cooldown_adjust(host);
                let mutable = Arc::make_mut(event);
                for key in ["cooldown", "nextStackCooldown"] {
                    mutable[key] = json!((n(&mutable[key]) - adjust).max(0.));
                }
                Ok(Some(true))
            },
        )?;
    }
    // The game starts the icon over for every cooldown it is told, so it is told once: at once if the
    // number is known from earlier in this fight, and by the server if not. Everyone here who follows
    // cooldowns still gets all of them.
    for name in ["S_START_COOLTIME_SKILL", "S_DECREASE_COOLTIME_SKILL"] {
        let predicting = state.clone();
        host.hook_ro(
            dispatch,
            name,
            options(1000., Some(true), Some(false)),
            move |_, _, _, _| Ok(predicting.lock().unwrap().predicting.then_some(false)),
        )?;
        let shown = state.clone();
        host.hook_ro(
            dispatch,
            name,
            options(1000., Some(false), Some(false)),
            move |host, _, event, _| {
                let skill = skill(event);
                let Some(end) = shown.lock().unwrap().shown.get(&skill).copied() else {
                    return Ok(None);
                };
                // Nothing was taken off a version of the skill that is not in the list of skills.
                let extra = if host.enabled(Some(skill))? { 0. } else { cooldown_adjust(host) };
                let later = host.now() as f64 + n(&event["cooldown"]) - extra - end;
                // Presses are refused until the number of the server is over, so the icon has to end with it.
                let same = if is_impact_bomb(host, skill) { -5.0..=5.0 } else { SAME_COOLDOWN };
                if name == "S_START_COOLTIME_SKILL" && same.contains(&later) {
                    return Ok(Some(false));
                }
                shown.lock().unwrap().shown.remove(&skill);
                Ok(None)
            },
        )?;
    }
    // Until the server answers, the game does not know about a cooldown that it was not told. It would
    // send a second press, and that could start the next version of the skill (Impact Bomb twice).
    for name in [
        "C_START_SKILL",
        "C_START_TARGETED_SKILL",
        "C_START_COMBO_INSTANT_SKILL",
        "C_START_INSTANCE_SKILL",
        "C_START_INSTANCE_SKILL_EX",
        "C_PRESS_SKILL",
        "C_NOTIMELINE_SKILL",
    ] {
        let fields = PressFields::of(host.flat_layout(dispatch, name)?.as_deref());
        host.hook_lazy_ro(
            dispatch,
            name,
            options(-110., Some(false), Some(false)),
            move |host, dispatch, view, _| {
                let (skill, continued, released) = match view.flat_header() {
                    Some(reader) => fields.read(&reader),
                    None => press_of(event_of(dispatch, view)?.as_ref()),
                };
                let refuse = if is_impact_bomb(host, skill) {
                    refuses_impact_bomb(host, skill, continued)
                } else {
                    !continued && awaits_server_cooldown(host, skill)
                };
                if released || !refuse || !host.enabled(Some(skill))? {
                    return Ok(None);
                }
                let event = event_of(dispatch, view)?;
                host.send(dispatch, "S_CANNOT_START_SKILL", json!({"skill": event["skill"]}))?;
                Ok(Some(false))
            },
        )?;
    }
    let fight = state.clone();
    host.hook_ro(
        dispatch,
        "S_USER_STATUS",
        options(0., Some(false), None),
        move |host, _, event, _| {
            if host.me(event, "gameId") && event["status"] != 1 {
                fight.lock().unwrap().fight = Fight::default();
            }
            Ok(None)
        },
    )?;
    let crest_state = state.clone();
    host.hook_ro(
        dispatch,
        "S_CREST_MESSAGE",
        options(-100., None, Some(false)),
        move |host, dispatch, event, _| {
            if event["type"] == 6 && host.enabled(None)? {
                let skill_id = skill(event);
                if host.kernel.library.job() == 9 {
                    let timer = crest_state.lock().unwrap().gunner_timers.remove(&skill_id);
                    host.cancel(timer);
                }
                if host.kernel.core.is_on_cooldown(skill_id, None)? {
                    host.send(
                        dispatch,
                        "S_DECREASE_COOLTIME_SKILL",
                        json!({"skill":event["skill"],"cooldown":0}),
                    )?;
                }
                let now = host.now() as f64;
                let shown_linked: Vec<u32> = {
                    let shown = &crest_state.lock().unwrap().shown;
                    linked_skills(host, skill_id)
                        .into_iter()
                        .filter(|&linked| {
                            linked != skill_id
                                && (shown.contains_key(&linked)
                                    || host
                                        .kernel
                                        .core
                                        .cooldown_snap(linked, true)
                                        .is_some_and(|cd| cd.time + cd.cooldown > now))
                        })
                        .collect()
                };
                for linked in shown_linked {
                    if host.kernel.core.is_on_cooldown(linked, None)? {
                        host.send(
                            dispatch,
                            "S_DECREASE_COOLTIME_SKILL",
                            json!({"skill":linked,"cooldown":0}),
                        )?;
                    }
                }
            }
            Ok(None)
        },
    )?;
    let shared = state.clone();
    let stage_layout = host.flat_layout(dispatch, "S_ACTION_STAGE")?;
    let f_stage_gid = stage_layout.as_deref().and_then(|l| l.field("gameId"));
    let f_stage_stage = stage_layout.as_deref().and_then(|l| l.field("stage"));
    let f_stage_skill = stage_layout.as_deref().and_then(|l| l.field("skill"));
    let f_stage_id = stage_layout.as_deref().and_then(|l| l.field("id"));
    host.hook_lazy_ro(
        dispatch,
        "S_ACTION_STAGE",
        options(100., Some(true), Some(false)),
        move |host, dispatch, view, _| {
            let (stage_num, skill, local) = if let Some(r) = view.flat_header() {
                if !f_stage_gid
                    .and_then(|f| r.read_u64(f))
                    .is_some_and(|g| host.kernel.library.is_me(g))
                {
                    return Ok(None);
                }
                let stage_num = f_stage_stage.and_then(|f| r.read_u32(f)).unwrap_or(0);
                let skill = f_stage_skill
                    .and_then(|f| r.read_skill(f).map(|s| s.id).or_else(|| r.read_u32(f)))
                    .unwrap_or(0);
                let local = f_stage_id.and_then(|f| r.read_u32(f)).unwrap_or(0);
                (stage_num, skill, local)
            } else {
                let fields = view.parsed(dispatch)?;
                if !fields
                    .get("gameId")
                    .and_then(FieldValue::as_u64)
                    .is_some_and(|g| host.kernel.library.is_me(g))
                {
                    return Ok(None);
                }
                let stage_num = fields
                    .get("stage")
                    .and_then(FieldValue::as_u64)
                    .unwrap_or(0) as u32;
                let skill = match fields.get("skill") {
                    Some(FieldValue::SkillId(s) | FieldValue::SkillId32(s)) => s.id,
                    Some(v) => v.as_u64().unwrap_or(0) as u32,
                    None => 0,
                };
                let local = fields.get("id").and_then(FieldValue::as_u64).unwrap_or(0) as u32;
                (stage_num, skill, local)
            };
            if stage_num != 0 || !host.enabled(None)? {
                return Ok(None);
            }
            if host.kernel.library.job() == 9 {
                let prev = shared.lock().unwrap().gunner_timers.remove(&skill);
                host.cancel(prev);
                if !host.enabled(Some(skill))? {
                    return Ok(None);
                }
                let Some(typed) = host.kernel.tables.typed(skill) else {
                    return Ok(None);
                };
                if typed.cooldown_cooltime.is_none() {
                    return Ok(None);
                }
                shared.lock().unwrap().fight.used.insert(skill, host.now() as f64);
                let applied = host.kernel.effects.applied_typed(skill)?;
                let action = host.kernel.core.action_snap();
                let delay = typed.cooldown_delay / action.speed_real;
                let (ping, jitter) = host.kernel.ping.values();
                if applied.reset && ping + jitter >= delay {
                    return Ok(None);
                }
                let adjusted_action_time =
                    host.now() as f64 - host.action_stage_delay(skill) as f64;
                let state = shared.clone();
                let timer = host.timer(delay, move |host, dispatch| {
                    if server_answered(host, &state, skill, adjusted_action_time) {
                        return Ok(());
                    }
                    let action = host.kernel.core.action_snap();
                    if !action.in_action
                        || action.last_stage_id != local
                        || host
                            .kernel
                            .tables
                            .typed(skill)
                            .is_some_and(|t| t.is_moving_defence)
                    {
                        return Ok(());
                    }
                    emulate_gunner_cooldown_with_fallback(
                        host,
                        dispatch,
                        &state,
                        skill,
                        adjusted_action_time,
                        Some(applied),
                    )
                })?;
                shared.lock().unwrap().gunner_timers.insert(skill, timer);
                return Ok(None);
            }
            host.cancel(shared.lock().unwrap().timer.take());
            if !host.enabled(Some(skill))?
                || (host.kernel.library.job() == 3 && skill / 10000 == 8)
                || (host.kernel.library.job() == 2
                    && skill / 10000 == 8
                    && (host.kernel.effects.has_abnormality(300805, false)
                        || host.kernel.effects.has_abnormality(300801, false)))
            {
                return Ok(None);
            }
            let Some(typed) = host.kernel.tables.typed(skill) else {
                return Ok(None);
            };
            let Some(cooltime) = typed.cooldown_cooltime else {
                return Ok(None);
            };
            shared.lock().unwrap().fight.used.insert(skill, host.now() as f64);
            let action = host.kernel.core.action_snap();
            let timestamp = host.now() as f64 - host.action_stage_delay(skill) as f64;
            let delay = typed.cooldown_delay / action.speed_real;
            let state = shared.clone();
            if is_impact_bomb(host, skill) {
                let key = start_cooldown(host, dispatch, &state, skill, cooltime, timestamp, delay)?;
                host.timer(delay, move |host, dispatch| {
                    let action = host.kernel.core.action_snap();
                    if !action.in_action || action.last_stage_id != local {
                        finish_reset(host, dispatch, &state, key)?;
                    }
                    Ok(())
                })?;
                return Ok(None);
            }
            let timer = host.timer(delay, move |host, dispatch| {
                if server_answered(host, &state, skill, timestamp) {
                    return Ok(());
                }
                let action = host.kernel.core.action_snap();
                if !action.in_action
                    || action.last_stage_id != local
                    || host
                        .kernel
                        .tables
                        .typed(skill)
                        .is_some_and(|t| t.is_moving_defence)
                {
                    return Ok(());
                }
                start_cooldown(host, dispatch, &state, skill, cooltime, timestamp, 0.)?;
                Ok(())
            })?;
            shared.lock().unwrap().timer = Some(timer);
            Ok(None)
        },
    )?;
    let pending = state.clone();
    let weak = host.downgrade();
    host.runtime.clone().on(
        &host.owner.clone(),
        "prediction.cooldown.reset",
        false,
        move |_, dispatch, value| {
            let Ok(host) = weak.upgrade() else {
                return Ok(());
            };
            let reset_skill = id(&value[0]);
            let keys: Vec<_> = pending
                .lock()
                .unwrap()
                .pending
                .iter()
                .filter(|(_, entry)| entry.linked.iter().any(|item| item.skill == reset_skill))
                .map(|(key, _)| *key)
                .collect();
            for key in keys {
                finish_reset(&host, dispatch, &pending, key)?;
            }
            Ok(())
        },
    )?;
    // Asura abnormality_effects.js type 261 method 2: trigger category cooldowns
    // at order 90 (READ_DESTINATION_FAKE_PRE_CLASS, before Effects removes the entry).
    let abnorm_cd_state = state.clone();
    host.hook_ro_for_job(
        dispatch,
        9,
        "S_ABNORMALITY_END",
        options(90., Some(true), Some(false)),
        move |host, dispatch, event, _| {
            if !host.me(event, "target") || !host.enabled(None)? {
                return Ok(None);
            }
            let abnorm_id = id(&event["id"]);
            let Some(data) = host
                .kernel
                .record_shared("abnormality", &abnorm_id.to_string())
            else {
                return Ok(None);
            };
            let has_type_261_m2 = data["AbnormalityEffect"]
                .as_array()
                .into_iter()
                .flatten()
                .any(|e| {
                    numeric_u32(&e["type"]) == Some(261) && numeric_u32(&e["method"]) == Some(2)
                });
            if !has_type_261_m2 {
                return Ok(None);
            }
            let Some(active) = host.kernel.effects.abnormality_entry(abnorm_id, false) else {
                return Ok(None);
            };
            let elapsed = host.now() as f64 - active.time;
            let raw_dur = n(&data["time"]);
            // The game is told a shorter time than the server gives, because of the ping.
            let expected = if active.duration.is_finite()
                && active.duration >= 0.
                && active.duration < raw_dur
            {
                active.duration
            } else {
                raw_dur
            };
            if elapsed + 5. < expected {
                return Ok(None);
            }
            let skills = host.kernel.core.skill_list_shared();
            let numeric_skills: Vec<u32> = skills["skills"]
                .as_object()
                .into_iter()
                .flatten()
                .filter_map(|(k, _)| k.parse::<u32>().ok())
                .collect();
            for effect in data["AbnormalityEffect"].as_array().into_iter().flatten() {
                if numeric_u32(&effect["type"]) != Some(261) {
                    continue;
                }
                let Some(target_category) = numeric_u32(&effect["value"]) else {
                    continue;
                };
                for &skill_id in &numeric_skills {
                    if !host
                        .kernel
                        .tables
                        .typed(skill_id)
                        .is_some_and(|t| t.categories.contains(&target_category))
                    {
                        continue;
                    }
                    let mut already_on_cd = false;
                    for linked_id in gunner_linked_skills(host, skill_id) {
                        if host.kernel.core.is_on_cooldown(linked_id, None)? {
                            already_on_cd = true;
                            break;
                        }
                    }
                    if already_on_cd {
                        continue;
                    }
                    emulate_gunner_cooldown_with_fallback(
                        host,
                        dispatch,
                        &abnorm_cd_state,
                        skill_id,
                        host.now() as f64,
                        None,
                    )?;
                }
            }
            Ok(None)
        },
    )?;
    for name in ["S_LOGIN", "S_RETURN_TO_LOBBY"] {
        let clear = state.clone();
        let weak = host.downgrade();
        host.runtime.clone().hook_event(
            &host.owner,
            dispatch,
            name,
            options(0., None, Some(false)),
            move |_, _| {
                if let Ok(host) = weak.upgrade() {
                    let (timer, gunner_timers, pending_timers) = {
                        let mut state = clear.lock().unwrap();
                        let timer = state.timer.take();
                        let gunner_timers: Vec<_> =
                            std::mem::take(&mut state.gunner_timers).into_values().collect();
                        let pending_timers: Vec<_> = state
                            .pending
                            .values_mut()
                            .filter_map(|entry| entry.timer.take())
                            .collect();
                        state.pending.clear();
                        state.fight = Fight::default();
                        state.shown.clear();
                        state.started.clear();
                        (timer, gunner_timers, pending_timers)
                    };
                    host.cancel(timer);
                    for timer in gunner_timers {
                        host.cancel(Some(timer));
                    }
                    for timer in pending_timers {
                        host.cancel(Some(timer));
                    }
                }
                None
            },
        )?;
    }
    Ok(())
}
fn event_of(dispatch: &mut Dispatch, view: &mut PacketView<'_>) -> Result<Arc<Value>> {
    let version = view.version();
    let fields = view.parsed(dispatch)?;
    Ok(crate::game_model::shared_packet(dispatch, version, fields))
}
/// The skill of a press, whether it continues a cast, and whether the key was let go.
fn press_of(event: &Value) -> (u32, bool, bool) {
    (skill(event), event["continue"] == true, event["press"] == false)
}
/// Reads the same as `press_of` without unpacking the packet, as almost no press is refused.
#[derive(Clone, Copy)]
struct PressFields {
    skill: Option<FlatField>,
    continued: Option<FlatField>,
    press: Option<FlatField>,
}
impl PressFields {
    fn of(layout: Option<&FlatLayout>) -> Self {
        let field = |key| layout.and_then(|layout| layout.field(key));
        Self { skill: field("skill"), continued: field("continue"), press: field("press") }
    }
    fn read(&self, reader: &FlatHeaderReader<'_>) -> (u32, bool, bool) {
        let flag = |field: Option<FlatField>| field.and_then(|field| reader.read_bool(field));
        let skill = self.skill.and_then(|field| {
            reader.read_skill(field).map(|skill| skill.id).or_else(|| reader.read_u32(field))
        });
        (skill.unwrap_or(0), flag(self.continued) == Some(true), flag(self.press) == Some(false))
    }
}
fn cooldown_buffs(host: &Host, skill: u32, server: bool) -> (Vec<u32>, f64) {
    let typed = host.kernel.tables.typed(skill);
    host.kernel.effects.cooldown_buffs(typed.as_deref().map_or(&[], |typed| &typed.categories), server)
}
/// What is taken off a cooldown from the server, for the way back to it.
fn cooldown_adjust(host: &Host) -> f64 {
    let (ping, jitter) = host.kernel.ping.values();
    let offset = if host.kernel.library.job() == 9 { 15. } else { 5. };
    (ping - jitter - offset).max(0.)
}
/// The server casts it again even on cooldown (53200, then 53230), and the game presses it again before
/// it handled the answer of the server. So this one skill goes on cooldown as soon as it is cast.
fn is_impact_bomb(host: &Host, skill: u32) -> bool {
    host.kernel.library.job() == 11 && skill / 10000 == 5
}
/// Whether a press would cast it twice. If the server `granted` it without having put it on cooldown,
/// the server chained the first press itself, so this one is still the first cast.
pub(super) fn refuses_impact_bomb(host: &Host, skill: u32, granted: bool) -> bool {
    is_impact_bomb(host, skill)
        && host.kernel.core.is_on_cooldown_base(skill / 10000)
        && (!granted
            || host.kernel.core.cooldown_snap(skill / 10000, true).is_some_and(|cooldown| {
                cooldown.time + cooldown.cooldown > host.now() as f64
            }))
}
/// The skill was just used and the server did not say yet how long its cooldown is.
fn awaits_server_cooldown(host: &Host, skill: u32) -> bool {
    host.kernel.core.cooldown_snap(skill, false).is_some_and(|cooldown| {
        cooldown.fake
            && (host.now() as f64) < cooldown.time + cooldown.cooldown.min(host.kernel.packet_buffer(0.))
    })
}
/// Changes a cooldown for everyone here. The game only gets it if it is `shown`.
fn send_predicted(
    host: &Host,
    dispatch: &mut Dispatch,
    state: &Mutex<Cooldowns>,
    name: &str,
    skill: u32,
    cooldown: f64,
    shown: bool,
) -> Result<()> {
    state.lock().unwrap().predicting = !shown;
    let sent = host.send(dispatch, name, json!({"skill": skill, "cooldown": cooldown}));
    state.lock().unwrap().predicting = false;
    sent.map(drop)
}
/// Puts the skills on cooldown until the server answers, and shows it if the number is known.
fn predict_cooldown(
    host: &Host,
    dispatch: &mut Dispatch,
    state: &Mutex<Cooldowns>,
    used: u32,
    mut skills: Vec<u32>,
    mut cooldown: f64,
    early: f64,
) -> Result<(Vec<PredictedCooldown>, Vec<(u32, f64)>)> {
    let mut known = Vec::new();
    // The tables use 1 for skills whose cooldown only the server can tell.
    if cooldown > 1. {
        let buffs = cooldown_buffs(host, used, false);
        let gear = host.kernel.effects.gear_key();
        let fight = &mut state.lock().unwrap().fight;
        fight.wear(gear);
        if let Some((real, versions)) = fight.expect(used, buffs) {
            // The answer comes one ping later and ends then, too.
            let ping = host.kernel.ping.values().0;
            let way = ping - cooldown_adjust(host);
            cooldown = real + if way.is_finite() { way.round() } else { 0. };
            known = versions;
        }
    }
    cooldown += early.round();
    if known.is_empty() && is_impact_bomb(host, used) {
        known.push(used);
    }
    skills.extend(&known);
    let mut seen = std::collections::BTreeSet::new();
    skills.retain(|&skill| seen.insert(skill));
    let (mut linked, mut shown) = (Vec::new(), Vec::new());
    for skill in skills {
        let show = known.contains(&skill);
        if show {
            let end = host.now() as f64 + cooldown;
            state.lock().unwrap().shown.insert(skill, end);
            shown.push((skill, end));
        }
        send_predicted(host, dispatch, state, "S_START_COOLTIME_SKILL", skill, cooldown, show)?;
        let owner = host
            .kernel
            .core
            .cooldown_data(skill, false)
            .map(|entry| Arc::downgrade(&entry));
        linked.push(PredictedCooldown { skill, owner });
    }
    Ok((linked, shown))
}
/// Predicts the cooldown and takes it away again if the server does not answer in time.
/// It starts `early` ms before the one of the server.
fn start_cooldown(
    host: &Host,
    dispatch: &mut Dispatch,
    state: &Arc<Mutex<Cooldowns>>,
    skill: u32,
    cooldown: f64,
    timestamp: f64,
    early: f64,
) -> Result<u64> {
    let skills = if host.kernel.library.job() == 9 {
        gunner_linked_skills(host, skill)
    } else {
        linked_skills(host, skill)
    };
    let (linked, shown) = predict_cooldown(host, dispatch, state, skill, skills, cooldown, early)?;
    let key = {
        let mut state = state.lock().unwrap();
        state.next = state
            .next
            .checked_add(1)
            .ok_or_else(|| anyhow::anyhow!("Cooldown owner exhausted"))?;
        let key = state.next;
        state.pending.insert(
            key,
            PendingReset {
                linked,
                shown,
                source: skill / 10000,
                timestamp,
                timer: None,
            },
        );
        key
    };
    // A second Impact Bomb must not get through because an answer is a bit late.
    let late = if is_impact_bomb(host, skill) { 300. } else { 0. };
    let pending = state.clone();
    let timer = host.timer(early + host.kernel.packet_buffer(late), move |host, dispatch| {
        finish_reset(host, dispatch, &pending, key)
    })?;
    if let Some(entry) = state.lock().unwrap().pending.get_mut(&key) {
        entry.timer = Some(timer);
    }
    Ok(key)
}
fn gunner_linked_skills(host: &Host, skill: u32) -> Vec<u32> {
    let mut linked = vec![skill];
    let Some(typed) = host.kernel.tables.typed(skill) else {
        return linked;
    };
    let level = (skill / 100) % 100;
    for &(base, sub) in typed.apply_cooldown.iter() {
        linked.push(base * 10000 + level * 100 + sub);
    }
    linked
}
fn emulate_gunner_cooldown_with_fallback(
    host: &Host,
    dispatch: &mut Dispatch,
    state: &Arc<Mutex<Cooldowns>>,
    skill: u32,
    action_time: f64,
    applied_effects: Option<super::effects::AppliedEffects>,
) -> Result<()> {
    let applied = match applied_effects {
        Some(a) => a,
        None => host.kernel.effects.applied_typed(skill)?,
    };
    let Some(typed) = host.kernel.tables.typed(skill) else {
        return Ok(());
    };
    let mut base_cooldown = typed.cooldown_base.unwrap_or(f64::NAN);
    let base_skill_id = (skill / 100) * 100;
    if let Some(base_typed) = host.kernel.tables.typed(base_skill_id) {
        if base_typed.type_id == 40 {
            if let Some(cd) = base_typed.cooldown_base {
                base_cooldown = cd;
            }
        }
    }
    if !base_cooldown.is_finite() {
        return Ok(());
    }
    let final_cooldown = (base_cooldown
        * (1. - applied.passive_cooldown_rate).max(0.1)
        * (1. - applied.abnorm_cooldown_rate).max(0.1))
    .round();
    start_cooldown(host, dispatch, state, skill, final_cooldown, action_time, 0.)?;
    Ok(())
}
fn linked_skills(host: &Host, skill: u32) -> Vec<u32> {
    let apply = info(host, skill, "applyCooldown");
    if !crate::settings::truthy(&apply) {
        return vec![skill];
    }
    let skills = host.kernel.core.skill_list_shared();
    let mut linked = vec![];
    for pair in apply
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
    {
        let mut parts = pair.split('-');
        let base = parts
            .next()
            .map(crate::js_number::number_string)
            .unwrap_or(f64::NAN);
        let sub = parts
            .next()
            .map(crate::js_number::number_string)
            .unwrap_or(f64::NAN);
        for level in skills["skills"][pair].as_array().into_iter().flatten() {
            linked.push((base * 10000. + n(level) * 100. + sub) as u32);
        }
    }
    if !linked.contains(&skill) {
        linked.push(skill);
    }
    linked
}
fn has_newer_server_cooldown(host: &Host, skill: u32, timestamp: f64) -> bool {
    if host.kernel.library.job() == 11 && skill == 30840 {
        let cd = cooldown(host, 30840, true);
        return cd.is_object() && cd["cooldown"] != 0 && n(&cd["time"]) > timestamp;
    }
    [skill, skill / 10000].into_iter().any(|id| {
        let cd = cooldown(host, id, true);
        cd.is_object() && cd["cooldown"] != 0 && n(&cd["time"]) > timestamp
    })
}
fn finish_reset(
    host: &Host,
    dispatch: &mut Dispatch,
    state: &Mutex<Cooldowns>,
    key: u64,
) -> Result<()> {
    let (mut entry, shown) = {
        let mut state = state.lock().unwrap();
        let Some(entry) = state.pending.remove(&key) else {
            return Ok(());
        };
        let mut unconfirmed = Vec::new();
        for &(skill, end) in &entry.shown {
            if state.shown.get(&skill) == Some(&end) {
                state.shown.remove(&skill);
                let answered = host.kernel.core.cooldown_snap(skill, true);
                if !answered.is_some_and(|answer| answer.time > entry.timestamp) {
                    unconfirmed.push(skill);
                }
            }
        }
        (entry, unconfirmed)
    };
    host.cancel(entry.timer);
    // Harmonious Leaves (30840) receives its own exact S_START_COOLTIME_SKILL
    // when the server actually casts it. A real cooldown for ordinary Leaves
    // (30800/30830) updates family 3 and must not mask an unconfirmed fake 30840.
    let exact_only = host.kernel.library.job() == 11
        && entry.linked.iter().any(|item| item.skill == 30840);
    let mut told = ("S_DECREASE_COOLTIME_SKILL", 0.);
    if !exact_only {
        let source_cd = cooldown(host, entry.source, true);
        if source_cd.is_object()
            && source_cd["cooldown"] != 0
            && n(&source_cd["time"]) > entry.timestamp
        {
            // Its versions share one cooldown, so taking one away could free the one that was used.
            if is_impact_bomb(host, entry.source * 10000) {
                let end = n(&source_cd["time"]) + n(&source_cd["cooldown"]);
                told = ("S_START_COOLTIME_SKILL", (end - host.now() as f64).max(0.));
            }
            // Only what the game shows without the server having confirmed it has to go.
            entry.linked.retain(|item| shown.contains(&item.skill));
        }
    }
    for item in entry.linked {
        let show = shown.contains(&item.skill);
        if !show && has_newer_server_cooldown(host, item.skill, entry.timestamp) {
            continue;
        }
        let still_owned = item
            .owner
            .as_ref()
            .and_then(std::sync::Weak::upgrade)
            .zip(host.kernel.core.cooldown_data(item.skill, false))
            .is_some_and(|(expected, current)| Arc::ptr_eq(&expected, &current));
        if !still_owned {
            continue;
        }
        send_predicted(host, dispatch, state, told.0, item.skill, told.1, show)?;
    }
    Ok(())
}

#[derive(Default)]
struct Crowd {
    timer: Option<u64>,
    reaction: Option<u32>,
    end: Option<u32>,
    callback: Option<Value>,
}
fn is_stun_abnormality(host: &Host, abnorm_id: u32) -> bool {
    if [10152220, 10152221, 905649].contains(&abnorm_id) {
        return false;
    }
    host.kernel
        .record_shared("abnormality", &abnorm_id.to_string())
        .is_some_and(|abnormality| {
            abnormality["AbnormalityEffect"]
                .as_array()
                .into_iter()
                .flatten()
                .any(|effect| id(&effect["type"]) == 211)
        })
}
fn active_stun_remaining(host: &Host) -> Option<f64> {
    let now = host.now() as f64;
    let mut longest: Option<f64> = None;
    for abnorm_id in host.kernel.effects.active_sorted() {
        if !is_stun_abnormality(host, abnorm_id) {
            continue;
        }
        let Some(entry) = host.kernel.effects.abnormality_data(abnorm_id, false) else {
            continue;
        };
        let duration = n(&entry["duration"]);
        if !duration.is_finite() {
            continue;
        }
        let elapsed = (now - n(&entry["time"])).max(0.);
        let remaining = (duration - elapsed).max(1.);
        longest = Some(longest.map_or(remaining, |current| current.max(remaining)));
    }
    longest
}
pub(super) fn is_stun_stage(event: &Value) -> bool {
    event["skill"]["type"] == 2 && event["animSeq"][0]["duration"] == 88888888
}
fn is_cleanse_target_stage(host: &Host, event: &Value) -> bool {
    event["skill"]["type"] == 2
        && (is_stun_stage(event) || !host.kernel.is_knockdown(id(&event["skill"])))
}
fn is_stun_reaction_stage(host: &Host, event: &Value) -> bool {
    event["skill"]["type"] == 2
        && (is_stun_stage(event)
            || (active_stun_remaining(host).is_some()
                && !host.kernel.is_knockdown(id(&event["skill"]))))
}
fn send_stun_end(host: &Host, dispatch: &mut Dispatch, mut stage: Value) -> Result<()> {
    let pos = host.kernel.core.position_info();
    if super::lancer_entry::has_loc(&pos["loc"]) {
        stage["loc"] = pos["loc"].clone();
    }
    if !crate::settings::truthy(&stage["gameId"]) {
        stage["gameId"] = json!(host.kernel.library.game_id());
    }
    if !crate::settings::truthy(&stage["templateId"]) {
        stage["templateId"] = json!(host.kernel.library.template_id());
    }
    stage["type"] = json!(25);
    host.send(dispatch, "S_ACTION_END", stage)?;
    Ok(())
}
pub fn install_crowd_control(host: &Host, dispatch: &mut Dispatch) -> Result<()> {
    let state = Arc::new(Mutex::new(Crowd::default()));
    let shared = state.clone();
    let ae_layout = host.flat_layout(dispatch, "S_ACTION_END")?;
    let f_ae_gid = ae_layout.as_deref().and_then(|l| l.field("gameId"));
    let f_ae_id = ae_layout.as_deref().and_then(|l| l.field("id"));
    let f_ae_type = ae_layout.as_deref().and_then(|l| l.field("type"));
    let f_ae_skill = ae_layout.as_deref().and_then(|l| l.field("skill"));
    host.hook_lazy_ro(
        dispatch,
        "S_ACTION_END",
        options(-10., Some(false), Some(false)),
        move |host, dispatch, view, _| {
            let (event_id, event_type) = if let Some(r) = view.flat_header() {
                if !f_ae_gid
                    .and_then(|f| r.read_u64(f))
                    .is_some_and(|g| host.kernel.library.is_me(g))
                {
                    return Ok(None);
                }
                (
                    f_ae_id.and_then(|f| r.read_u32(f)).unwrap_or(0),
                    f_ae_type.and_then(|f| r.read_i32(f)).unwrap_or(i32::MIN),
                )
            } else {
                let fields = view.parsed(dispatch)?;
                if !fields
                    .get("gameId")
                    .and_then(FieldValue::as_u64)
                    .is_some_and(|g| host.kernel.library.is_me(g))
                {
                    return Ok(None);
                }
                (
                    fields.get("id").and_then(FieldValue::as_u64).unwrap_or(0) as u32,
                    fields
                        .get("type")
                        .and_then(FieldValue::as_u64)
                        .map(|v| v as i32)
                        .unwrap_or(i32::MIN),
                )
            };
            let ended = {
                let mut state = shared.lock().unwrap();
                if state.reaction == Some(event_id) {
                    host.cancel(state.timer.take());
                    state.callback = None;
                    state.reaction = None;
                }
                state.end == Some(event_id)
            };
            if ended
                || (event_type == 9
                    && host
                        .kernel
                        .tables
                        .type_id(host.kernel.core.action_snap().last_stage_skill)
                        == 27)
            {
                return Ok(Some(false));
            }
            Ok(None)
        },
    )?;
    let shared = state.clone();
    host.hook_lazy_ro(
        dispatch,
        "S_ACTION_END",
        options(-10., Some(true), Some(false)),
        move |host, dispatch, view, _| {
            let (skill_type, event_id, event_type) = if let Some(r) = view.flat_header() {
                if !f_ae_gid
                    .and_then(|f| r.read_u64(f))
                    .is_some_and(|g| host.kernel.library.is_me(g))
                {
                    return Ok(None);
                }
                let st = f_ae_skill
                    .and_then(|f| r.read_skill(f))
                    .map(|s| s.kind)
                    .unwrap_or(0);
                if st != 2 {
                    return Ok(None);
                }
                (
                    st,
                    f_ae_id.and_then(|f| r.read_u32(f)).unwrap_or(0),
                    f_ae_type.and_then(|f| r.read_u32(f)).unwrap_or(0),
                )
            } else {
                let fields = view.parsed(dispatch)?;
                if !fields
                    .get("gameId")
                    .and_then(FieldValue::as_u64)
                    .is_some_and(|g| host.kernel.library.is_me(g))
                {
                    return Ok(None);
                }
                let st = match fields.get("skill") {
                    Some(FieldValue::SkillId(s) | FieldValue::SkillId32(s)) => s.kind,
                    _ => 0,
                };
                if st != 2 {
                    return Ok(None);
                }
                (
                    st,
                    fields.get("id").and_then(FieldValue::as_u64).unwrap_or(0) as u32,
                    fields.get("type").and_then(FieldValue::as_u64).unwrap_or(0) as u32,
                )
            };
            if skill_type != 2 {
                return Ok(None);
            }
            let mut state = shared.lock().unwrap();
            if state.reaction == Some(event_id) {
                // Never let a non-25 fake end (e.g. type 6/9) suppress the real
                // server S_ACTION_END(type=25) for an active stun reaction.
                if state.callback.is_some() && event_type != 25 {
                    return Ok(None);
                }
                host.cancel(state.timer.take());
                state.callback = None;
                state.reaction = None;
                state.end = Some(event_id);
            }
            Ok(None)
        },
    )?;
    let shared = state.clone();
    host.reset_hooks(dispatch, move |host, _| {
        let mut state = shared.lock().unwrap();
        host.cancel(state.timer.take());
        *state = Crowd::default();
        Ok(())
    })?;
    let shared = state.clone();
    let esr_layout = host.flat_layout(dispatch, "S_EACH_SKILL_RESULT")?;
    let f_esr_react = esr_layout.as_deref().and_then(|l| l.field("reaction.enable"));
    let f_esr_source = esr_layout.as_deref().and_then(|l| l.field("source"));
    let f_esr_target = esr_layout.as_deref().and_then(|l| l.field("target"));
    host.hook_lazy_ro(
        dispatch,
        "S_EACH_SKILL_RESULT",
        options(-5., None, Some(false)),
        move |host, dispatch, view, _| {
            if let Some(r) = view.flat_header() {
                if !f_esr_react.and_then(|f| r.read_bool(f)).unwrap_or(false)
                    || f_esr_source
                        .and_then(|f| r.read_u64(f))
                        .is_some_and(|s| host.kernel.library.is_me(s))
                    || !f_esr_target
                        .and_then(|f| r.read_u64(f))
                        .is_some_and(|t| host.kernel.library.is_me(t))
                {
                    return Ok(None);
                }
            }
            let version = view.version();
            let fields = view.parsed(dispatch)?;
            if !fields
                .get("reaction")
                .and_then(FieldValue::as_object)
                .and_then(|r| r.get("enable"))
                .is_some_and(|v| matches!(v, FieldValue::Bool(true)))
                || fields
                    .get("source")
                    .and_then(FieldValue::as_u64)
                    .is_some_and(|s| host.kernel.library.is_me(s))
                || !fields
                    .get("target")
                    .and_then(FieldValue::as_u64)
                    .is_some_and(|t| host.kernel.library.is_me(t))
                || !host.enabled(None)?
            {
                return Ok(None);
            }
            let event = crate::game_model::shared_packet(dispatch, version, fields);
            {
                let mut state = shared.lock().unwrap();
                host.cancel(state.timer.take());
                state.callback = None;
            }
            let action = host.kernel.core.action_snap();
            let duration: f64 = event["reaction"]["animSeq"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|step| n(&step["duration"]))
                .sum();
            if duration > 0. {
                if action.in_action && host.kernel.tables.type_id(action.last_stage_skill) == 27 {
                    return Ok(Some(false));
                }
                let mut reaction = event["reaction"].clone();
                let reaction_id = id(&reaction["id"]);
                if is_stun_stage(&reaction) {
                    reaction["gameId"] = json!(host.kernel.library.game_id());
                    reaction["templateId"] = json!(host.kernel.library.template_id());
                    {
                        let mut crowd = shared.lock().unwrap();
                        crowd.reaction = Some(reaction_id);
                        crowd.callback = Some(reaction);
                    }
                    if let Some(remaining) = active_stun_remaining(host) {
                        schedule_crowd(host, &shared, remaining)?;
                    }
                } else {
                    shared.lock().unwrap().reaction = Some(reaction_id);
                    let state = shared.clone();
                    let timer = host.timer(
                        duration - host.kernel.ping.values().0,
                        move |host, dispatch| {
                            state.lock().unwrap().timer = None;
                            let action = host.kernel.core.action_snap();
                            if !action.in_action
                                || !action.in_special_action
                                || action.last_stage_id != reaction_id
                            {
                                return Ok(());
                            }
                            let mut reply = json!({"type":0});
                            reply
                                .as_object_mut()
                                .unwrap()
                                .extend(reaction.as_object().cloned().unwrap_or_default());
                            reply["gameId"] = json!(host.kernel.library.game_id());
                            reply["templateId"] = json!(host.kernel.library.template_id());
                            let pos = host.kernel.core.position_info();
                            if super::lancer_entry::has_loc(&pos["loc"]) {
                                reply["loc"] = pos["loc"].clone();
                            }
                            host.send(dispatch, "S_ACTION_END", reply)?;
                            let mut crowd = state.lock().unwrap();
                            crowd.reaction = None;
                            crowd.end = Some(reaction_id);
                            Ok(())
                        },
                    )?;
                    shared.lock().unwrap().timer = Some(timer);
                }
            }
            if action.in_action {
                let end_type = if action.last_stage_is_stun {
                    25
                } else {
                    0
                };
                let mut reply = json!({"type": end_type});
                reply
                    .as_object_mut()
                    .unwrap()
                    .extend(action.last_stage_value().as_object().cloned().unwrap_or_default());
                reply["type"] = json!(end_type);
                let pos = host.kernel.core.position_info();
                if super::lancer_entry::has_loc(&pos["loc"]) {
                    reply["loc"] = pos["loc"].clone();
                }
                host.send(dispatch, "S_ACTION_END", reply)?;
            }
            Ok(None)
        },
    )?;
    let shared = state.clone();
    let stage_layout = host.flat_layout(dispatch, "S_ACTION_STAGE")?;
    let f_st_gid = stage_layout.as_deref().and_then(|l| l.field("gameId"));
    let f_st_skill = stage_layout.as_deref().and_then(|l| l.field("skill"));
    host.hook_lazy_ro(
        dispatch,
        "S_ACTION_STAGE",
        options(100., None, Some(false)),
        move |host, dispatch, view, _| {
            if let Some(r) = view.flat_header() {
                if !f_st_gid
                    .and_then(|f| r.read_u64(f))
                    .is_some_and(|g| host.kernel.library.is_me(g))
                {
                    return Ok(None);
                }
                let st = f_st_skill
                    .and_then(|f| r.read_skill(f))
                    .map(|s| s.kind)
                    .unwrap_or(0);
                if st != 2 {
                    return Ok(None);
                }
            }
            let version = view.version();
            let fields = view.parsed(dispatch)?;
            if !fields
                .get("gameId")
                .and_then(FieldValue::as_u64)
                .is_some_and(|g| host.kernel.library.is_me(g))
            {
                return Ok(None);
            }
            let event = crate::game_model::shared_packet(dispatch, version, fields);
            if !is_stun_reaction_stage(host, &event) || !host.enabled(None)? {
                return Ok(None);
            }
            host.cancel(shared.lock().unwrap().timer.take());
            {
                let mut state = shared.lock().unwrap();
                state.reaction = Some(id(&event["id"]));
                state.callback = Some((*event).clone());
            }
            if let Some(remaining) = active_stun_remaining(host) {
                schedule_crowd(host, &shared, remaining)?;
            }
            Ok(None)
        },
    )?;
    for name in ["S_ABNORMALITY_BEGIN", "S_ABNORMALITY_REFRESH"] {
        let shared = state.clone();
        let layout = host.flat_layout(dispatch, name)?;
        let f_target = layout.as_deref().and_then(|l| l.field("target"));
        let f_id = layout.as_deref().and_then(|l| l.field("id"));
        let f_dur = layout.as_deref().and_then(|l| l.field("duration"));
        host.hook_lazy_ro(
            dispatch,
            name,
            options(100., None, Some(false)),
            move |host, dispatch, view, _| {
                let (abnorm_id, duration) = if let Some(r) = view.flat_header() {
                    if !f_target
                        .and_then(|f| r.read_u64(f))
                        .is_some_and(|t| host.kernel.library.is_me(t))
                    {
                        return Ok(None);
                    }
                    (
                        f_id.and_then(|f| r.read_u32(f)).unwrap_or(0),
                        f_dur.and_then(|f| r.read_f64(f)).unwrap_or(f64::NAN),
                    )
                } else {
                    let fields = view.parsed(dispatch)?;
                    if !fields
                        .get("target")
                        .and_then(FieldValue::as_u64)
                        .is_some_and(|t| host.kernel.library.is_me(t))
                    {
                        return Ok(None);
                    }
                    (
                        fields.get("id").and_then(FieldValue::as_u64).unwrap_or(0) as u32,
                        fields
                            .get("duration")
                            .and_then(FieldValue::as_u64)
                            .map(|v| v as f64)
                            .unwrap_or(f64::NAN),
                    )
                };
                if !host.kernel.core.action_snap().in_action || !host.enabled(None)? {
                    return Ok(None);
                }
                let Some(abnormality) = host
                    .kernel
                    .record_shared("abnormality", &abnorm_id.to_string())
                else {
                    return Ok(None);
                };
                for effect in abnormality["AbnormalityEffect"]
                    .as_array()
                    .into_iter()
                    .flatten()
                {
                    match id(&effect["type"]) {
                        211 if ![10152220, 10152221, 905649].contains(&abnorm_id) => {
                            let has_callback = {
                                let mut crowd = shared.lock().unwrap();
                                host.cancel(crowd.timer.take());
                                if crowd.callback.is_none() {
                                    let action = host.kernel.core.action_snap();
                                    if action.in_action
                                        && is_cleanse_target_stage(host, action.last_stage_value())
                                    {
                                        crowd.reaction = Some(action.last_stage_id);
                                        crowd.callback = Some(action.last_stage_value().clone());
                                    }
                                }
                                crowd.callback.is_some()
                            };
                            if has_callback {
                                let remaining = active_stun_remaining(host).unwrap_or(duration);
                                schedule_crowd(host, &shared, remaining)?;
                            }
                        }
                        232 => {
                            let action = host.kernel.core.action_snap();
                            let mut reply = json!({"type":16});
                            reply.as_object_mut().unwrap().extend(
                                action.last_stage_value().as_object().cloned().unwrap_or_default(),
                            );
                            reply["type"] = json!(16);
                            reply["loc"] = host.kernel.core.position_info()["loc"].clone();
                            host.send(dispatch, "S_ACTION_END", reply)?;
                        }
                        _ => {}
                    }
                }
                Ok(None)
            },
        )?;
    }
    let shared = state.clone();
    let ae_ab_layout = host.flat_layout(dispatch, "S_ABNORMALITY_END")?;
    let f_ae_ab_target = ae_ab_layout.as_deref().and_then(|l| l.field("target"));
    let f_ae_ab_id = ae_ab_layout.as_deref().and_then(|l| l.field("id"));
    host.hook_lazy_ro(
        dispatch,
        "S_ABNORMALITY_END",
        options(100., None, Some(false)),
        move |host, dispatch, view, _| {
            let abnorm_id = if let Some(r) = view.flat_header() {
                if !f_ae_ab_target
                    .and_then(|f| r.read_u64(f))
                    .is_some_and(|t| host.kernel.library.is_me(t))
                {
                    return Ok(None);
                }
                f_ae_ab_id.and_then(|f| r.read_u32(f)).unwrap_or(0)
            } else {
                let fields = view.parsed(dispatch)?;
                if !fields
                    .get("target")
                    .and_then(FieldValue::as_u64)
                    .is_some_and(|t| host.kernel.library.is_me(t))
                {
                    return Ok(None);
                }
                fields.get("id").and_then(FieldValue::as_u64).unwrap_or(0) as u32
            };
            if !host.enabled(None)? {
                return Ok(None);
            }
            if !is_stun_abnormality(host, abnorm_id) || active_stun_remaining(host).is_some() {
                return Ok(None);
            }
            let pending = {
                let mut crowd = shared.lock().unwrap();
                host.cancel(crowd.timer.take());
                crowd.callback.take()
            };
            let action = host.kernel.core.action_snap();
            let stage = match pending {
                Some(stage) if action.in_action && action.last_stage_id == id(&stage["id"]) => {
                    Some(stage)
                }
                _ if action.in_action
                    && is_cleanse_target_stage(host, action.last_stage_value()) =>
                {
                    Some(action.last_stage_value().clone())
                }
                _ => None,
            };
            if let Some(stage) = stage {
                let event_id = id(&stage["id"]);
                send_stun_end(host, dispatch, stage)?;
                let mut crowd = shared.lock().unwrap();
                crowd.reaction = None;
                crowd.end = Some(event_id);
            }
            Ok(None)
        },
    )?;
    Ok(())
}
fn schedule_crowd(host: &Host, state: &Arc<Mutex<Crowd>>, duration: f64) -> Result<()> {
    let shared = state.clone();
    let timer = host.timer(duration, move |host, dispatch| {
        let Some(event) = ({
            let mut crowd = shared.lock().unwrap();
            crowd.timer = None;
            crowd.callback.take()
        }) else {
            return Ok(());
        };
        let event_id = id(&event["id"]);
        let action = host.kernel.core.action_snap();
        if !action.in_action || action.last_stage_id != event_id {
            return Ok(());
        }
        send_stun_end(host, dispatch, event)?;
        let mut crowd = shared.lock().unwrap();
        crowd.reaction = None;
        crowd.end = Some(event_id);
        Ok(())
    })?;
    state.lock().unwrap().timer = Some(timer);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::prediction::test_support::Rig;

    fn easy_ohs_rig(job: u32) -> Option<Rig> {
        let mut rig = Rig::new(job)?;
        rig.host
            .kernel
            .tables
            .replace(
                json!({
                    "80100": {"type":"normal","animLength":[500]},
                    "80130": {"type":"normal","animLength":[500]},
                }),
                json!({}),
            )
            .unwrap();
        let log = super::super::log::Log::install(&rig.root(), &rig.host, &mut rig.dispatch)
            .unwrap();
        install_easy_ohs(&rig.host, &mut rig.dispatch, log).unwrap();
        Some(rig)
    }

    #[test]
    fn easy_ohs_resends_ohs_after_one_millisecond_and_never_duplicates_other_skills() {
        let Some(mut rig) = easy_ohs_rig(2) else { return; };
        rig.packet(
            "S_ABNORMALITY_BEGIN",
            json!({"target":111,"source":111,"id":301604,"duration":3000,"stacks":1}),
            true,
        );
        let ohs = rig
            .packet("C_START_SKILL", json!({"skill":80100}), false)
            .unwrap();
        rig.packet(
            "S_ACTION_STAGE",
            json!({"gameId":111,"id":7,"skill":80100,"stage":0,"speed":1}),
            true,
        );
        rig.advance(0);
        assert!(rig.dispatch.emitted_packets.is_empty());

        rig.advance(1);
        let packets = &rig.dispatch.emitted_packets;
        assert_eq!(packets.len(), 1);
        assert!(packets[0].outgoing && packets[0].fake);
        assert_eq!(packets[0].data, ohs);
        rig.advance(20);
        assert_eq!(rig.dispatch.emitted_packets.len(), 1);

        // If the player presses a non-OHS skill before the 1ms fallback fires,
        // easy_ohs must abort instead of duplicating the non-OHS skill.
        rig.dispatch.emitted_packets.clear();
        rig.packet(
            "S_ACTION_STAGE",
            json!({"gameId":111,"id":8,"skill":80100,"stage":0,"speed":1}),
            true,
        );
        rig.packet(
            "C_START_TARGETED_SKILL",
            json!({"skill":270100,"target":222,"loc":{"x":10,"y":20,"z":30}}),
            false,
        );
        rig.advance(21);
        assert!(rig.dispatch.emitted_packets.is_empty());
    }

    #[test]
    fn easy_ohs_ignores_unqualified_stages_and_cancels_on_unload() {
        for job in [0, 2] {
            let Some(mut rig) = easy_ohs_rig(job) else { return; };
            let stage = json!({"gameId":111,"id":7,"skill":80100,"stage":0,"speed":1});
            rig.packet("C_START_SKILL", json!({"skill":80100}), false);
            rig.packet("S_ACTION_STAGE", stage.clone(), true);
            rig.advance(1);
            assert!(rig.dispatch.emitted_packets.is_empty());

            rig.packet(
                "S_ABNORMALITY_BEGIN",
                json!({"target":111,"source":111,"id":301604,"duration":3000,"stacks":1}),
                false,
            );
            rig.packet("S_ACTION_STAGE", stage.clone(), false);
            let mut foreign = stage.clone();
            foreign["gameId"] = json!(222);
            rig.packet("S_ACTION_STAGE", foreign, true);
            let mut variant = stage.clone();
            variant["skill"] = json!(80130);
            rig.packet("S_ACTION_STAGE", variant, true);
            rig.advance(2);
            assert!(rig.dispatch.emitted_packets.is_empty());

            rig.packet("S_ACTION_STAGE", stage.clone(), true);
            if job == 2 {
                rig.native_runtime.clone().unload(&rig.host.owner, &mut rig.dispatch);
            }
            rig.advance(3);
            assert!(rig.dispatch.emitted_packets.is_empty());
        }
    }

    #[test]
    fn easy_ohs_respects_setting_toggle_before_trigger_and_before_resend() {
        let Some(mut rig) = easy_ohs_rig(2) else { return; };
        assert_eq!(rig.host.kernel.settings.data()["easy_ohs"], true);
        rig.packet(
            "S_ABNORMALITY_BEGIN",
            json!({"target":111,"source":111,"id":301604,"duration":3000,"stacks":1}),
            true,
        );
        rig.packet("C_START_SKILL", json!({"skill":80100}), false);
        let stage = json!({"gameId":111,"id":7,"skill":80100,"stage":0,"speed":1});

        rig.host
            .kernel
            .settings
            .mutate(|s| s["easy_ohs"] = json!(false));
        rig.packet("S_ACTION_STAGE", stage.clone(), true);
        rig.advance(2);
        assert!(rig.dispatch.emitted_packets.is_empty());

        rig.host
            .kernel
            .settings
            .mutate(|s| s["easy_ohs"] = json!(true));
        rig.packet("S_ACTION_STAGE", stage, true);
        rig.host
            .kernel
            .settings
            .mutate(|s| s["easy_ohs"] = json!(false));
        rig.advance(2);
        assert!(rig.dispatch.emitted_packets.is_empty());
    }

    #[test]
    fn item_interval_adjusts_each_aliased_cooldown_once_and_stops_on_status_change() {
        let Some(mut rig) = Rig::new(0) else { return; };
        install_items(&rig.host, &mut rig.dispatch).unwrap();
        rig.packet(
            "S_START_COOLTIME_SKILL",
            json!({"skill":10100,"cooldown":1000}),
            false,
        );
        rig.packet("S_USER_STATUS", json!({"gameId":111,"status":2}), false);
        rig.advance(300);
        assert_eq!(n(&cooldown(&rig.host, 10100, true)["cooldown"]), 700.);
        assert_eq!(n(&cooldown(&rig.host, 1, false)["cooldown"]), 700.);
        rig.packet("S_USER_STATUS", json!({"gameId":111,"status":1}), false);
        rig.advance(600);
        assert_eq!(n(&cooldown(&rig.host, 10100, true)["cooldown"]), 700.);
    }
    fn decode(rig: &mut Rig, name: &str, bytes: &[u8]) -> Value {
        let version = rig.host.kernel.packets.get(name, None).unwrap();
        let (_, definition) = rig
            .dispatch
            .get_compiled_definition(name, Some(version))
            .unwrap();
        Value::Object(crate::game_model::packet(&definition.parse(bytes).unwrap()))
    }
    #[test]
    fn owned_packet_plugins_adjust_cooldown_predict_lockon_and_remove_reaction_armor() {
        let Some(mut rig) = Rig::new(0) else { return; };
        install_stateless(&rig.host, &mut rig.dispatch).unwrap();
        install_cooldown(&rig.host, &mut rig.dispatch).unwrap();
        install_lockons(&rig.host, &mut rig.dispatch).unwrap();
        let bytes = rig
            .packet(
                "S_START_COOLTIME_SKILL",
                json!({"skill":10100,"cooldown":1000,"nextStackCooldown":20}),
                false,
            )
            .unwrap();
        let event = decode(&mut rig, "S_START_COOLTIME_SKILL", &bytes);
        assert_eq!(n(&event["cooldown"]), 965.);
        // Protocol 100's v3 packet has no stack-cooldown field.
        assert!(event.get("nextStackCooldown").is_none());
        rig.host
            .kernel
            .settings
            .mutate(|settings| settings["block"] = json!(true));
        let bytes = rig
            .packet(
                "S_EACH_SKILL_RESULT",
                json!({"source":222,"target":111,"superArmorId":19}),
                false,
            )
            .unwrap();
        assert_eq!(
            n(&decode(&mut rig, "S_EACH_SKILL_RESULT", &bytes)["superArmorId"]),
            0.
        );
        rig.packet(
            "S_SPAWN_USER",
            json!({"gameId":222,"templateId":10102,"name":"Ally","loc":{"x":1,"y":2,"z":3}}),
            false,
        );
        rig.dispatch.emitted_packets.clear();
        rig.packet(
            "C_CAN_LOCKON_TARGET",
            json!({"skill":10100,"target":222}),
            false,
        );
        let outputs = std::mem::take(&mut rig.dispatch.emitted_packets);
        assert_eq!(outputs.len(), 1);
        let reply = decode(&mut rig, "S_CAN_LOCKON_TARGET", &outputs[0].data);
        assert_eq!(reply["success"], true);
        rig.packet(
            "C_CAN_LOCKON_TARGET",
            json!({"skill":10100,"target":222}),
            false,
        );
        assert!(rig.dispatch.emitted_packets.is_empty());
        assert!(rig.native_runtime.errors().is_empty());
    }
    #[test]
    fn predicted_cooldown_is_reconciled_without_a_server_ack_and_unload_cancels_callbacks() {
        let Some(mut rig) = Rig::new(0) else { return; };
        install_cooldown(&rig.host, &mut rig.dispatch).unwrap();
        rig.host
            .kernel
            .tables
            .edit(10100, |entry| {
                entry["cooldown"] = json!({"cooltime":1000,"delay":0,"maxStack":1});
                Ok(())
            })
            .unwrap();
        rig.packet(
            "C_START_SKILL",
            json!({"skill":10100,"loc":{"x":1,"y":2,"z":3},"w":0}),
            false,
        );
        rig.packet(
            "S_ACTION_STAGE",
            json!({"gameId":111,"id":7,"skill":10100,"stage":0,"loc":{"x":1,"y":2,"z":3}}),
            true,
        );
        rig.dispatch.emitted_packets.clear();
        rig.advance(1);
        // On cooldown at once, but the game only shows what the server says.
        assert!(rig.dispatch.emitted_packets.is_empty());
        assert_eq!(n(&cooldown(&rig.host, 10100, false)["cooldown"]), 1000.);
        assert!(rig.host.kernel.core.is_on_cooldown(10100, None).unwrap());
        rig.advance(161);
        assert!(rig.dispatch.emitted_packets.is_empty());
        assert!(!rig.host.kernel.core.is_on_cooldown(10100, None).unwrap());
        rig.host.kernel.close(&mut rig.dispatch).unwrap();
        rig.native_runtime.clone().unload(&rig.host.owner, &mut rig.dispatch);
        let count = rig.dispatch.emitted_packets.len();
        rig.advance(1000);
        assert_eq!(rig.dispatch.emitted_packets.len(), count);
    }

    /// Wallop, whose cooldown is 10 seconds in the skill tables.
    struct Wallop {
        rig: Rig,
        ping: u64,
        casts: u32,
        time: u64,
        opcodes: [(&'static str, Option<u16>); 2],
    }
    impl Wallop {
        fn new(job: u32, ping: u64) -> Option<Self> {
            let mut rig = Rig::new(job)?;
            rig.native_ping.set_values(ping as f64, ping as f64 / 10.);
            install_cooldown(&rig.host, &mut rig.dispatch).unwrap();
            let wallop = |delay| json!({"type":"normal","categories":[2025,12,102],"animLength":[1500],"applyCooldown":["25-30","25-0"],"cooldown":{"cooltime":10000,"delay":delay,"maxStack":1}});
            rig.host.kernel.tables.replace(json!({"251000": wallop(80), "251030": wallop(60)}), json!({"1": true})).unwrap();
            *rig.records.lock().unwrap() = json!({"abnormality": {
                "201904": {"id":201904,"bySkillCategory":[12],"AbnormalityEffect":[{"type":7,"value":1.08},{"type":208,"value":0.5}]},
                "103100": {"id":103100,"bySkillCategory":[0],"AbnormalityEffect":[{"type":208,"value":0.995}]},
            }});
            rig.packet("S_SKILL_LIST", json!({"skills":[{"id":251000,"active":true},{"id":251030,"active":true}]}), false);
            let opcodes = ["S_START_COOLTIME_SKILL", "S_DECREASE_COOLTIME_SKILL"].map(|name| (name, rig.dispatch.opcode_for_name(name)));
            let mut game = Self { rig, ping, casts: 0, time: 0, opcodes };
            game.combat(1);
            Some(game)
        }
        fn combat(&mut self, status: u32) {
            self.rig.packet("S_USER_STATUS", json!({"gameId":111,"status":status}), false);
        }
        fn buff(&mut self, id: u32, stacks: u32) {
            let name = if stacks == 0 { "S_ABNORMALITY_END" } else { "S_ABNORMALITY_BEGIN" };
            self.rig.packet(name, json!({"target":111,"source":111,"id":id,"stacks":stacks,"duration":600000}), false);
        }
        fn wait(&mut self, time: u64) {
            self.time += time;
            self.rig.advance(self.time);
        }
        /// When the icon ends for every cooldown that the game was told without the server.
        fn told(&mut self, icon: &mut Vec<(u32, f64)>) {
            for packet in std::mem::take(&mut self.rig.dispatch.emitted_packets) {
                let Some((name, _)) = self.opcodes.iter().find(|(_, opcode)| *opcode == Some(packet.opcode)).copied() else { continue };
                let event = decode(&mut self.rig, name, &packet.data);
                icon.push((skill(&event), self.time as f64 + n(&event["cooldown"])));
            }
        }
        /// Uses it. The server answers `late` ms later than its ping, or not at all. Returns whether the
        /// icon started at once and everything the game was told, as when the cooldown of a skill ends.
        fn cast(&mut self, id: u32, real: Option<u32>, late: i64) -> (bool, Vec<(u32, f64)>) {
            self.casts += 1;
            self.rig.packet("C_START_SKILL", json!({"skill":id,"loc":{"x":1,"y":2,"z":3},"w":0}), false);
            self.rig.packet("S_ACTION_STAGE", json!({"gameId":111,"id":self.casts,"skill":id,"stage":0,"loc":{"x":1,"y":2,"z":3}}), true);
            self.rig.dispatch.emitted_packets.clear();
            let mut icon = vec![];
            self.wait(80);
            self.told(&mut icon);
            let at_once = !icon.is_empty();
            assert!(self.rig.host.kernel.core.is_on_cooldown(251000, None).unwrap());
            assert!(self.rig.host.kernel.core.is_on_cooldown(251030, None).unwrap());
            self.wait(self.ping.saturating_add_signed(late));
            if let Some(real) = real {
                for id in [id, 251000 + 251030 - id, 251001] {
                    if let Some(bytes) = self.rig.packet("S_START_COOLTIME_SKILL", json!({"skill":id,"cooldown":real}), false) {
                        let left = n(&decode(&mut self.rig, "S_START_COOLTIME_SKILL", &bytes)["cooldown"]);
                        // 251001 is not in the list of skills, so nothing is taken off.
                        let extra = if id == 251001 { cooldown_adjust(&self.rig.host).round() } else { 0. };
                        icon.push((id, self.time as f64 + left - extra));
                    }
                }
            }
            self.told(&mut icon);
            self.wait(400);
            self.told(&mut icon);
            self.wait(u64::from(real.unwrap_or(0)) + 500);
            self.told(&mut icon);
            assert!(!self.rig.host.kernel.core.is_on_cooldown(id, None).unwrap());
            (at_once, icon)
        }
        /// Every version of the skill starts its icon once per use, and never again.
        fn once(&mut self, id: u32, real: u32, late: i64, at_once: bool) {
            let used = self.time as f64;
            let (first, mut icon) = self.cast(id, Some(real), late);
            assert_eq!(first, at_once, "ping {}, {id} with {real}", self.ping);
            icon.sort_by(|a, b| a.partial_cmp(b).unwrap());
            let skills: Vec<_> = icon.iter().map(|(skill, _)| *skill).collect();
            assert_eq!(skills, [251000, 251001, 251030], "ping {}, {id} with {real}: {icon:?}", self.ping);
            for (_, end) in icon {
                let shown = end - used - 80.;
                assert!((shown - f64::from(real)).abs() <= 60., "ping {}: {shown} instead of {real}", self.ping);
            }
        }
        fn close(mut self) {
            assert!(self.rig.native_runtime.errors().is_empty(), "{:?}", self.rig.native_runtime.errors());
            self.rig.host.kernel.close(&mut self.rig.dispatch).unwrap();
        }
    }
    #[test]
    fn a_fight_shows_each_cooldown_once_and_remembers_it() {
        // From a player next to the server to one far away, as a Lancer, a Gunner and a Ninja.
        for ping in [2, 14, 50, 147, 300] {
            for job in [1, 9, 11] {
                let Some(mut game) = Wallop::new(job, ping) else { return; };
                let (rush, stack) = (201904, 103100);
                // The answers of recorded fights came up to 21 ms earlier and 36 ms later than the ping.
                let early = -(ping.min(21) as i64);
                game.once(251000, 5146, 0, false);
                game.once(251000, 5146, 0, true);
                game.once(251000, 5146, early, true);
                game.once(251000, 5146, 36, true);
                // The other version of the skill has its own answer.
                game.once(251030, 5146, 0, false);
                game.once(251030, 5146, 0, true);
                // A buff that was not there yet has to be seen once, and then both are known.
                game.buff(rush, 1);
                game.once(251000, 2573, 0, false);
                game.once(251000, 2573, 0, true);
                game.buff(rush, 0);
                game.once(251000, 5146, 0, true);
                // One more stack of a known buff only makes it a little shorter.
                game.buff(stack, 1);
                game.once(251000, 5120, 0, false);
                game.buff(stack, 5);
                game.once(251000, 5017, 0, true);
                game.buff(stack, 0);
                // The next fight starts over.
                game.combat(0);
                game.combat(1);
                game.once(251000, 5146, 0, false);
                game.once(251000, 5146, 0, true);
                game.close();
            }
        }
    }
    #[test]
    fn an_icon_is_only_corrected_when_the_server_says_something_else() {
        for ping in [2, 14, 147] {
            let Some(mut game) = Wallop::new(1, ping) else { return; };
            game.once(251000, 6000, 0, false);
            // Something unknown made it shorter: corrected this time, then not shown until it is sure.
            let (at_once, icon) = game.cast(251000, Some(4000), 0);
            assert!(at_once);
            assert_eq!(icon.len(), 6, "{icon:?}");
            game.once(251000, 4000, 0, false);
            game.once(251000, 4000, 0, true);
            // The server did not take the skill, so the icon must not stay.
            let used = game.time as f64;
            let (at_once, icon) = game.cast(251000, None, 0);
            assert!(at_once);
            let (shown, reset) = icon.split_at(3);
            assert!(shown.iter().all(|(_, end)| *end > used + 4000.), "{icon:?}");
            assert!(reset.len() == 3 && reset.iter().all(|(_, end)| *end <= used + 80. + ping as f64 + 400.), "{icon:?}");
            game.once(251000, 4000, 0, true);
            // A new glyph changes it, so nothing old is shown.
            game.rig.packet("S_CREST_INFO", json!({"crests":[{"id":25001,"enable":true}]}), false);
            game.once(251000, 5000, 0, false);
            game.once(251000, 5000, 0, true);
            game.close();
        }
    }
    #[test]
    fn a_shorter_or_reset_cooldown_still_reaches_the_game() {
        let Some(mut game) = Wallop::new(1, 147) else { return; };
        game.once(251000, 6000, 0, false);
        game.casts += 1;
        game.rig.packet("C_START_SKILL", json!({"skill":251000,"loc":{"x":1,"y":2,"z":3},"w":0}), false);
        game.rig.packet("S_ACTION_STAGE", json!({"gameId":111,"id":game.casts,"skill":251000,"stage":0,"loc":{"x":1,"y":2,"z":3}}), true);
        game.wait(80);
        game.wait(147);
        assert!(game.rig.packet("S_START_COOLTIME_SKILL", json!({"skill":251000,"cooldown":6000}), false).is_none());
        for left in [5000, 3000, 0] {
            assert!(game.rig.packet("S_DECREASE_COOLTIME_SKILL", json!({"skill":251000,"cooldown":left}), false).is_some());
        }
        assert!(!game.rig.host.kernel.core.is_on_cooldown(251000, None).unwrap());
        game.close();
    }

    #[test]
    fn ninja_fake_30840_cooldown_is_reaped_on_30800_mismatch_and_kept_on_30840_confirm() {
        for server_cd_skill in [30800u32, 30840u32] {
            let Some(mut rig) = Rig::new(11) else { return; };
            install_cooldown(&rig.host, &mut rig.dispatch).unwrap();
            rig.host
                .kernel
                .tables
                .replace(
                    json!({
                        "30840": {
                            "type": "normal",
                            "animLength": [1363.6],
                            "cooldown": {"cooltime": 20000, "delay": 0, "maxStack": 1}
                        }
                    }),
                    json!({"3": true}),
                )
                .unwrap();
            rig.packet(
                "C_START_SKILL",
                json!({"skill": 30800, "loc": {"x": 1, "y": 2, "z": 3}, "w": 0}),
                false,
            );
            rig.packet(
                "S_ACTION_STAGE",
                json!({"gameId": 111, "id": 7, "skill": 30840, "stage": 0, "loc": {"x": 1, "y": 2, "z": 3}}),
                true,
            );
            rig.dispatch.emitted_packets.clear();
            rig.advance(1);
            assert!(
                rig.host.kernel.core.is_on_cooldown(30840, None).unwrap(),
                "Fake 30840 cooldown should be active right after delay"
            );

            // Server sends real cooldown for either 30800 (variant mismatch) or 30840 (confirmed).
            rig.advance(50);
            rig.packet(
                "S_START_COOLTIME_SKILL",
                json!({"skill": server_cd_skill, "cooldown": 12112}),
                false,
            );

            // Advance past packet_buffer(0.) so finish_reset runs.
            rig.advance(200);
            if server_cd_skill == 30800 {
                assert!(
                    !rig.host.kernel.core.is_on_cooldown(30840, None).unwrap(),
                    "Unconfirmed fake 30840 cooldown must be reaped when server only put 30800 on cooldown"
                );
                assert!(
                    rig.host.kernel.core.is_on_cooldown(30800, None).unwrap(),
                    "Real server 30800 cooldown must remain intact"
                );
            } else {
                assert!(
                    rig.host.kernel.core.is_on_cooldown(30840, None).unwrap(),
                    "Confirmed real server 30840 cooldown must remain intact"
                );
            }
            rig.host.kernel.close(&mut rig.dispatch).unwrap();
        }
    }
    #[test]
    fn a_press_reads_the_same_without_unpacking_it() {
        let Some(skills) = crate::test_env::reference_path("mods/ping-remover-legacy/skills/female/elin") else { return; };
        let Some(mut rig) = Rig::new(0) else { return; };
        let seen = Arc::new(Mutex::new(std::collections::BTreeSet::new()));
        let names = [
            "C_START_SKILL",
            "C_START_TARGETED_SKILL",
            "C_START_COMBO_INSTANT_SKILL",
            "C_START_INSTANCE_SKILL",
            "C_START_INSTANCE_SKILL_EX",
            "C_PRESS_SKILL",
            "C_NOTIMELINE_SKILL",
        ];
        for name in names {
            let fields = PressFields::of(rig.host.flat_layout(&mut rig.dispatch, name).unwrap().as_deref());
            let seen = seen.clone();
            rig.host.hook_lazy_ro(&mut rig.dispatch, name, options(0., None, None), move |_, dispatch, view, _| {
                let read = view.flat_header().map(|reader| fields.read(&reader));
                let event = event_of(dispatch, view)?;
                // Packets with lists in them always get unpacked.
                if let Some(read) = read {
                    assert_eq!(read, press_of(&event), "{name} {event}");
                    seen.lock().unwrap().insert(name);
                }
                Ok(Some(false))
            }).unwrap();
        }
        let mut ids = std::collections::BTreeSet::new();
        for class in std::fs::read_dir(skills).unwrap() {
            let table = crate::prediction::skills::table::parse(&std::fs::read(class.unwrap().path()).unwrap()).unwrap();
            ids.extend(table.as_object().unwrap().keys().filter_map(|id| id.parse::<u32>().ok()));
        }
        for (at, skill) in ids.into_iter().enumerate() {
            let flags = at / names.len();
            rig.packet(names[at % names.len()], json!({"skill":skill,"continue":flags & 1 == 1,"press":flags & 2 == 2}), false);
        }
        for name in ["C_START_SKILL", "C_START_TARGETED_SKILL", "C_PRESS_SKILL"] {
            assert!(seen.lock().unwrap().contains(name), "{name}");
        }
    }
}
