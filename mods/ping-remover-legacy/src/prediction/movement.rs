//! Instant arrows, dash/backstab/jaunt prediction and server movement reconciliation.
use super::host::{apply_distance, distance, id, number as n, options, Host};
use anyhow::{Context, Result};
use serde_json::{json, Value};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc, Mutex,
};
use toolbox_core::FieldValue;
use toolbox_plugin::Dispatch;
#[derive(Clone)]
struct Decoy {
    action: u32,
    skill: u32,
    timer: Option<u64>,
    sent: bool,
    loc: Value,
    w: f64,
    deadline: f64,
}
/// Where a backstab put the player.
struct Landing {
    action: u32,
    loc: Value,
}
/// The server's position after a teleport counts if it is at least this far away.
const MISPLACED: f64 = 35.;
#[derive(Default)]
struct State {
    dash: f64,
    movement: f64,
    decoy: Option<Decoy>,
    landing: Option<Landing>,
}
pub struct Movement {
    state: Mutex<State>,
    has_decoy: AtomicBool,
}
pub fn can_backstab(host: &Host, target: u64) -> bool {
    let Some(entity) = host.kernel.library.entity_data(target) else {
        return false;
    };
    if host.kernel.library.in_group("players", target) {
        return true;
    }
    host.kernel
        .npc_info(id(&entity["huntingZoneId"]), id(&entity["templateId"]))
        .is_some_and(|info| info.backstab)
}
pub fn boss_radius(host: &Host, target: u64) -> Option<f64> {
    let entity = host.kernel.library.entity_data(target)?;
    if host.kernel.library.in_group("players", target) {
        return Some(25.);
    }
    Some(
        host.kernel
            .npc_info(id(&entity["huntingZoneId"]), id(&entity["templateId"]))
            .map(|info| info.radius)
            .filter(|r| r.is_finite() && *r != 0.0)
            .unwrap_or(75.),
    )
}
impl Movement {
    pub(super) fn clear_decoy(&self, host: &Host) {
        if !self.has_decoy.load(Ordering::Acquire) {
            return;
        }
        let mut state = self.state.lock().unwrap();
        if let Some(decoy) = state.decoy.take() {
            host.cancel(decoy.timer);
            if decoy.deadline == state.movement {
                state.movement = 0.;
            }
        }
        self.has_decoy.store(false, Ordering::Release);
    }
    pub fn install(host: &Host, dispatch: &mut Dispatch) -> Result<Arc<Self>> {
        let actor = Arc::new(Self {
            state: Mutex::new(State::default()),
            has_decoy: AtomicBool::new(false),
        });
        let weak = host.downgrade();
        host.kernel.commands.add(
            "dash",
            Arc::new(move |dispatch, args| {
                let host = weak.upgrade()?;
                let Some(input) = args.first().filter(|arg| !arg.is_empty()) else {
                    return host.kernel.commands.message(
                        dispatch,
                        "Set the amount of delay your dashes have (default 25ms)",
                    );
                };
                let delay = crate::js_number::number_string(input);
                if !delay.is_finite() {
                    return host
                        .kernel
                        .commands
                        .message(dispatch, "Dash delay needs to be a number");
                }
                let mut previous = Value::Null;
                host.kernel.settings.mutate(|settings| {
                    previous = settings["dash"].clone();
                    settings["dash"] = json!(delay);
                });
                host.kernel.commands.message(
                    dispatch,
                    &format!(
                        "Dash delay has been set to {}ms from {}ms",
                        crate::js_number::display(delay),
                        crate::js_number::display(n(&previous))
                    ),
                )
            }),
        );
        let state = actor.clone();
        let st_layout = host.flat_layout(dispatch, "S_ACTION_STAGE")?;
        let f_st_gid = st_layout.as_deref().and_then(|l| l.field("gameId"));
        let f_st_skill = st_layout.as_deref().and_then(|l| l.field("skill"));
        let f_st_id = st_layout.as_deref().and_then(|l| l.field("id"));
        let f_st_stage = st_layout.as_deref().and_then(|l| l.field("stage"));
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
                    let skill = f_st_skill
                        .and_then(|f| r.read_skill(f).map(|s| s.id).or_else(|| r.read_u32(f)))
                        .unwrap_or(0);
                    let action = f_st_id.and_then(|f| r.read_u32(f)).unwrap_or(0);
                    let stage_num = f_st_stage.and_then(|f| r.read_u32(f)).unwrap_or(0);
                    if state.has_decoy.load(Ordering::Acquire)
                        && state
                            .state
                            .lock()
                            .unwrap()
                            .decoy
                            .as_ref()
                            .is_some_and(|decoy| decoy.action != action)
                    {
                        state.clear_decoy(host);
                    }
                    if !host.enabled(Some(skill))? {
                        return Ok(None);
                    }
                    let is_gunner = host.kernel.library.job() == 9;
                    let needs_arrow = stage_num == 0
                        && host.kernel.core.last_latest_name().as_deref().is_some_and(|name| {
                            matches!(
                                name,
                                "C_START_COMBO_INSTANT_SKILL" | "C_START_INSTANCE_SKILL"
                            ) || (is_gunner && name == "C_START_INSTANCE_SKILL_EX")
                        });
                    let needs_special = host.kernel.tables.typed(skill).is_some_and(|t| {
                        (stage_num == 0 && (t.is_dash || t.is_catch_back))
                            || (stage_num == 1 && t.is_short_tel && host.kernel.settings.jaunt())
                    });
                    if !needs_arrow && !needs_special {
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
                state.stage(host, dispatch, &event)?;
                Ok(None)
            },
        )?;
        let state = actor.clone();
        host.hook_ro_me(
            dispatch,
            "S_INSTANT_MOVE",
            "gameId",
            options(-5., Some(false), Some(false)),
            move |host, _, event, _| {
                if !host.me(event, "gameId") {
                    return Ok(None);
                }
                let decoy = state.state.lock().unwrap().decoy.clone();
                if let Some(decoy) = decoy {
                    if !decoy.sent || host.now() as f64 > decoy.deadline {
                        state.clear_decoy(host);
                        return Ok(None);
                    }
                    let angle = if n(&event["w"]).is_finite() {
                        let difference = n(&event["w"]) - decoy.w;
                        difference.sin().atan2(difference.cos())
                    } else {
                        f64::INFINITY
                    };
                    if distance(&event["loc"], &decoy.loc) < MISPLACED && angle.abs() < 0.001 {
                        return Ok(Some(false));
                    }
                    state.clear_decoy(host);
                    return Ok(None);
                }
                let current = host.kernel.core.action_snap().last_stage_id;
                let mut state = state.state.lock().unwrap();
                if host.now() as f64 > state.movement {
                    return Ok(None);
                }
                // The target turned or moved meanwhile. Once the next skill is out, the server
                // takes the position that came with it, so this one is too late then.
                let misplaced = state.landing.as_ref().is_some_and(|landing| {
                    landing.action == current
                        && distance(&event["loc"], &landing.loc) >= MISPLACED
                });
                if misplaced {
                    state.landing = None;
                    state.movement = 0.;
                    return Ok(None);
                }
                Ok(Some(false))
            },
        )?;
        let state = actor.clone();
        host.hook_ro_me(
            dispatch,
            "S_INSTANT_DASH",
            "gameId",
            options(-5., Some(false), Some(false)),
            move |host, _, event, _| {
                Ok(
                    if host.me(event, "gameId")
                        && (host.now() as f64) <= state.state.lock().unwrap().dash
                    {
                        Some(false)
                    } else {
                        None
                    },
                )
            },
        )?;
        host.hook_ro_me(
            dispatch,
            "S_INSTANCE_ARROW",
            "gameId",
            options(-5., Some(false), Some(false)),
            |host, _, event, _| {
                Ok(
                    if host.me(event, "gameId") && host.enabled(Some(id(&event["skill"])))? {
                        Some(false)
                    } else {
                        None
                    },
                )
            },
        )?;
        let state = actor.clone();
        host.reset_hooks(dispatch, move |host, _| {
            state.clear_decoy(host);
            let mut inner = state.state.lock().unwrap();
            inner.movement = 0.;
            inner.dash = 0.;
            inner.landing = None;
            Ok(())
        })?;
        let state = actor.clone();
        host.hook_ro_me(
            dispatch,
            "S_CREATURE_LIFE",
            "gameId",
            options(-100., None, Some(false)),
            move |host, _, event, _| {
                if host.me(event, "gameId") && event["alive"] == false {
                    state.clear_decoy(host);
                }
                Ok(None)
            },
        )?;
        let state = actor.clone();
        host.hook_ro(
            dispatch,
            "C_CANCEL_SKILL",
            options(-100., Some(false), Some(false)),
            move |host, _, event, _| {
                if state
                    .state
                    .lock()
                    .unwrap()
                    .decoy
                    .as_ref()
                    .is_some_and(|decoy| decoy.skill == id(&event["skill"]))
                {
                    state.clear_decoy(host);
                }
                Ok(None)
            },
        )?;
        let state = actor.clone();
        let ae_layout = host.flat_layout(dispatch, "S_ACTION_END")?;
        let f_ae_gid = ae_layout.as_deref().and_then(|l| l.field("gameId"));
        let f_ae_type = ae_layout.as_deref().and_then(|l| l.field("type"));
        let f_ae_id = ae_layout.as_deref().and_then(|l| l.field("id"));
        host.hook_lazy_ro(
            dispatch,
            "S_ACTION_END",
            options(100., Some(true), Some(false)),
            move |host, dispatch, view, _| {
                if !state.has_decoy.load(Ordering::Acquire) {
                    return Ok(None);
                }
                let (end_type, end_id) = if let Some(r) = view.flat_header() {
                    if !f_ae_gid
                        .and_then(|f| r.read_u64(f))
                        .is_some_and(|g| host.kernel.library.is_me(g))
                    {
                        return Ok(None);
                    }
                    (
                        f_ae_type.and_then(|f| r.read_i32(f)).unwrap_or(0),
                        f_ae_id.and_then(|f| r.read_u32(f)).unwrap_or(0),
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
                        fields.get("type").and_then(FieldValue::as_u64).unwrap_or(0) as i32,
                        fields.get("id").and_then(FieldValue::as_u64).unwrap_or(0) as u32,
                    )
                };
                if end_type != 0
                    && state
                        .state
                        .lock()
                        .unwrap()
                        .decoy
                        .as_ref()
                        .is_some_and(|decoy| decoy.action == end_id)
                {
                    state.clear_decoy(host);
                }
                Ok(None)
            },
        )?;
        Ok(actor)
    }
    fn stage(self: &Arc<Self>, host: &Host, _dispatch: &mut Dispatch, event: &Value) -> Result<()> {
        if !host.me(event, "gameId") {
            return Ok(());
        }
        let skill = id(&event["skill"]);
        let action = id(&event["id"]);
        if self
            .state
            .lock()
            .unwrap()
            .decoy
            .as_ref()
            .is_some_and(|decoy| decoy.action != action)
        {
            self.clear_decoy(host);
        }
        if !host.enabled(Some(skill))? {
            return Ok(());
        }
        let is_gunner = host.kernel.library.job() == 9;
        let last_name = if event["stage"] == 0 {
            host.kernel.core.last_latest_name()
        } else {
            None
        };
        if event["stage"] == 0
            && last_name.as_deref().is_some_and(|name| {
                matches!(
                    name,
                    "C_START_COMBO_INSTANT_SKILL" | "C_START_INSTANCE_SKILL"
                ) || (is_gunner && name == "C_START_INSTANCE_SKILL_EX")
            })
        {
            let last = host.kernel.core.last_latest_shared();
            if ["targets", "endpoints"].iter().any(|key| {
                last[*key]
                    .as_array()
                    .is_some_and(|entries| !entries.is_empty())
            }) {
                let event = event.clone();
                let request = last.clone();
                host.timer(3., move |host, dispatch| {
                    if !host.enabled(Some(skill))? {
                        return Ok(());
                    }
                    let current = host.kernel.core.action_snap();
                    if !current.in_action || current.last_stage_id != action {
                        return Ok(());
                    }
                    let mut reply = (*request).clone();
                    reply
                        .as_object_mut()
                        .context("Missing instant-start request")?
                        .extend(event.as_object().cloned().unwrap_or_default());
                    reply["actionId"] = event["id"].clone();
                    host.send(dispatch, "S_INSTANCE_ARROW", reply)?;
                    Ok(())
                })?;
            }
            if is_gunner
                && last_name.as_deref() == Some("C_START_INSTANCE_SKILL_EX")
                && !crate::settings::truthy(&last["targets"])
                && crate::settings::truthy(&last["dest"])
                && crate::settings::truthy(&last["projectile"])
            {
                let event = event.clone();
                let request = last.clone();
                host.timer(3., move |host, dispatch| {
                    if !host.enabled(Some(skill))? {
                        return Ok(());
                    }
                    let current = host.kernel.core.action_snap();
                    if !current.in_action || current.last_stage_id != action {
                        return Ok(());
                    }
                    let mut reply = (*request).clone();
                    let dest = request["dest"].clone();
                    reply
                        .as_object_mut()
                        .context("Missing instant-start-ex request")?
                        .extend(event.as_object().cloned().unwrap_or_default());
                    reply["endpoints"] = json!([dest]);
                    reply["actionId"] = event["id"].clone();
                    host.send(dispatch, "S_INSTANCE_ARROW", reply)?;
                    Ok(())
                })?;
            }
        }
        let Some(typed) = host.kernel.tables.typed(skill) else {
            return Ok(());
        };
        if event["stage"] == 0 && typed.is_dash {
            let packet = host
                .kernel
                .core
                .last_packet("C_START_TARGETED_SKILL")
                .context("Dash has no targeted request")?
                .lock()
                .unwrap()
                .clone();
            let target = packet["targets"][0]["gameId"].clone();
            let event = event.clone();
            let state = self.clone();
            host.timer(host.kernel.settings.dash(),move|host,dispatch|{
                let action=host.kernel.core.action_snap();if action.last_stage_id_opt()!=event["id"].as_u64().map(|v|v as u32) || !action.in_action{return Ok(());}
                state.state.lock().unwrap().dash=host.now() as f64+host.kernel.packet_buffer(0.);
                host.send(dispatch,"S_INSTANT_DASH",json!({"gameId":event["gameId"],"target":target,"loc":packet["dest"],"w":packet["w"]}))?;Ok(())
            })?;
        } else if event["stage"] == 0 && typed.is_catch_back {
            let player = host.kernel.library.player_shared();
            let job = host.kernel.library.job();
            if job == 8
                || player["zone"] == 9950
                || host.kernel.model.me.in_battleground()
                || host.kernel.model.me.in_civil_unrest()
            {
                return Ok(());
            }
            let target = host
                .kernel
                .core
                .last_packet("C_START_TARGETED_SKILL")
                .and_then(|packet| packet.lock().unwrap()["targets"][0]["gameId"].as_u64())
                .unwrap_or(0);
            if !can_backstab(host, target) {
                return Ok(());
            }
            let decoy = job == 11 && skill / 10000 == 7;
            if decoy {
                self.clear_decoy(host);
                self.state.lock().unwrap().decoy = Some(Decoy {
                    action,
                    skill,
                    timer: None,
                    sent: false,
                    loc: Value::Null,
                    w: f64::NAN,
                    deadline: 0.,
                });
                self.has_decoy.store(true, Ordering::Release);
            }
            let state = self.clone();
            let event = event.clone();
            let timer =
                host.timer(if job == 12 { 185. } else { 25. }, move |host, dispatch| {
                    if decoy {
                        let mut state = state.state.lock().unwrap();
                        let Some(attempt) = state
                            .decoy
                            .as_mut()
                            .filter(|attempt| attempt.action == action)
                        else {
                            return Ok(());
                        };
                        attempt.timer = None;
                    }
                    let current = host.kernel.core.action_snap();
                        let ev_id = event["id"].as_u64().map(|v| v as u32);
                        let ended = decoy
                            && current.last_end_id_opt() == ev_id
                            && current.last_end_type == 0;
                        if current.last_stage_id_opt() != ev_id
                            || !current.in_action && !ended
                            || current.in_special_action
                            || !host.kernel.library.alive()
                            || !host.enabled(Some(skill))?
                            || !host.kernel.can_cast()
                            || !can_backstab(host, target)
                        {
                            if decoy {
                                state.clear_decoy(host);
                            }
                            return Ok(());
                        }
                        let location = host.kernel.library.location(target);
                        let Some(location) = location.filter(|loc| n(&loc["w"]).is_finite()) else {
                            if decoy {
                                state.clear_decoy(host);
                            }
                            return Ok(());
                        };
                        let loc = apply_distance(
                            &location,
                            n(&location["w"]) + std::f64::consts::PI,
                            boss_radius(host, target).unwrap_or(0.),
                        );
                        let deadline = host.now() as f64 + host.kernel.packet_buffer(0.);
                        {
                            let mut state = state.state.lock().unwrap();
                            state.movement = deadline;
                            if decoy {
                                if let Some(attempt) = state
                                    .decoy
                                    .as_mut()
                                    .filter(|attempt| attempt.action == action)
                                {
                                    attempt.sent = true;
                                    attempt.loc = loc.clone();
                                    attempt.w = n(&location["w"]);
                                    attempt.deadline = deadline;
                                }
                            } else {
                                state.landing = Some(Landing { action, loc: loc.clone() });
                            }
                        }
                        host.send(
                            dispatch,
                            "S_INSTANT_MOVE",
                            json!({"gameId":event["gameId"],"loc":loc,"w":location["w"]}),
                        )?;
                        Ok(())
                    })?;
                if decoy {
                    if let Some(decoy) = self.state.lock().unwrap().decoy.as_mut() {
                        decoy.timer = Some(timer);
                    }
                }
        } else if event["stage"] == 1
            && typed.is_short_tel
            && host.kernel.settings.jaunt()
        {
            let player = host.kernel.library.player_shared();
            for target in host
                .kernel
                .library
                .group("players")
                .as_object()
                .into_iter()
                .flatten()
                .map(|(_, target)| target)
            {
                if ![3, 5, 8].contains(&id(&target["relation"])) {
                    continue;
                }
                let dist = distance(&player["loc"], &target["pos"]);
                if dist >= 55. {
                    continue;
                }
                if dist <= 5. {
                    return Ok(());
                }
                let angle = (n(&target["pos"]["y"]) - n(&player["loc"]["y"]))
                    .atan2(n(&target["pos"]["x"]) - n(&player["loc"]["x"]));
                if ((angle + std::f64::consts::PI) % std::f64::consts::PI
                    - (n(&event["w"]) + std::f64::consts::PI) % std::f64::consts::PI)
                    .abs()
                    <= 2.
                {
                    return Ok(());
                }
            }
            let packet = host
                .kernel
                .core
                .packet_for_skill(skill)
                .context("Jaunt has no request")?
                .lock()
                .unwrap()
                .clone();
            let mut event = event.clone();
            let mut dest = apply_distance(&event["loc"], n(&event["w"]), 334.);
            if distance(&packet["loc"], &packet["dest"]) < distance(&event["loc"], &dest) {
                dest = packet["dest"].clone();
            }
            dest["z"] = packet["dest"]["z"].clone();
            event["dest"] = dest;
            let state = self.clone();
            host.timer(25., move |host, dispatch| {
                let action = host.kernel.core.action_snap();
                if action.last_stage_id_opt() != event["id"].as_u64().map(|v| v as u32)
                    || !action.in_action
                {
                    return Ok(());
                }
                state.state.lock().unwrap().movement =
                    host.now() as f64 + host.kernel.packet_buffer(0.);
                host.send(
                    dispatch,
                    "S_INSTANT_MOVE",
                    json!({"gameId":event["gameId"],"loc":event["dest"],"w":event["w"]}),
                )?;
                Ok(())
            })?;
        }
        Ok(())
    }
    pub fn close(&self, host: &Host) {
        self.clear_decoy(host);
        host.kernel.commands.remove("dash");
    }
}
