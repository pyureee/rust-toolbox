//! Lancer's configured entry priorities, natural-chain precedence and Divine
//! Protection block sequence. Keyboard monitoring uses the native input service.
use super::{
    host::{apply_distance, id, number as n, options, Host},
    lancer_hits::{self, Ticket},
    skills::{evaluate::Request, resolve::Plan},
};
use anyhow::{Context, Result};
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};
use toolbox_plugin::Dispatch;
pub(super) fn valid_cancel(host: &Host, event: &Value) -> Result<bool> {
    let cancel_skill = id(&event["skill"]);
    if cancel_skill == 0 || host.kernel.tables.typed(cancel_skill).is_none() {
        return Ok(false);
    }
    let action = host.kernel.core.action_snap();
    if !action.in_action || action.last_stage_skill / 10000 != cancel_skill / 10000 {
        return Ok(false);
    }
    Ok(host
        .evaluate(|e| Ok(e.cancel_with_type(action.last_stage_skill, id(&event["type"]))))?
        == Some(true))
}
pub(super) fn has_loc(value: &Value) -> bool {
    value
        .get("x")
        .and_then(Value::as_f64)
        .is_some_and(f64::is_finite)
        && value
            .get("y")
            .and_then(Value::as_f64)
            .is_some_and(f64::is_finite)
        && value
            .get("z")
            .and_then(Value::as_f64)
            .is_some_and(f64::is_finite)
}
fn main_skill(base: u32) -> Option<u32> {
    match base {
        13 => Some(131100),
        3 => Some(30200),
        25 => Some(251000),
        28 => Some(280100),
        _ => None,
    }
}
fn chained_skill(main: u32) -> u32 {
    if main == 280100 {
        280101
    } else {
        main + 30
    }
}
fn maximum(a: f64, b: f64) -> f64 {
    if a.is_nan() || b.is_nan() {
        f64::NAN
    } else {
        a.max(b)
    }
}
fn natural(from: u32, to: u32) -> bool {
    match from {
        18 => [13, 25, 3].contains(&to),
        13 | 15 => [25, 28].contains(&to),
        25 => to == 28,
        10 | 21 | 8 => [13, 25].contains(&to),
        1 => to == 3,
        _ => false,
    }
}
fn natural_skill(skill: u32, to: u32) -> bool {
    let base = skill / 10000;
    if to == 28 {
        return match base {
            15 | 25 => true,
            13 => skill % 100 == 30,
            18 => skill % 100 == 1,
            5 => skill == 50101,
            _ => false,
        };
    }
    natural(base, to)
}
fn rear_override(skill: u32) -> Option<f64> {
    Some(match skill {
        131100 | 131130 => 500.,
        181101 => 200.,
        181100 => 190.,
        210402 | 210401 | 210400 => 400.,
        210430 => 363.,
        100300 => 500.,
        100330 | 50101 | 50102 => 454.,
        80200 => 667.,
        11200 => 391.,
        151000 => 0.,
        _ => return None,
    })
}
/// When a block may cancel `skill`: the server refuses one before the skill's
/// rear cancel, and one before the last hit would lose that hit. The latter only
/// counts while last hit protection is on.
fn block_ready(host: &Host, skill: u32, speed: f64) -> f64 {
    block_after(host, skill, speed, host.kernel.settings.lancer_hit_protection())
}
fn block_after(host: &Host, skill: u32, speed: f64, last_hit: bool) -> f64 {
    if !(speed > 0.) {
        return 0.;
    }
    let hit: f64 = match skill / 10000 {
        _ if !last_hit => 0.,
        13 => 900.,
        3 => 2545.,
        _ => 0.,
    };
    let Some(typed) = host.kernel.tables.typed(skill) else {
        return hit / speed;
    };
    if typed.is_dash {
        return DASH_MS;
    }
    let rear = typed.cancels.rear_start;
    if rear > 0. {
        (hit / speed).max(rear / speed + 10.)
    } else {
        hit / speed
    }
}
/// How long after the start of an entry its chain opens, in whole milliseconds.
/// The main skill is never sent before that: the server could accept it too early.
fn chain_opens(rear: f64, speed: f64) -> f64 {
    (rear / speed).ceil().max(1.)
}
/// Longest flight of Charging Lunge. It never ends early for an entry.
const DASH_MS: f64 = 1200.;
/// A running skill is kept this long past its block for a main skill whose
/// cooldown is about to end. Chaining from it saves the entry.
const CHAIN_WAIT: f64 = 150.;
/// Wallop has to be ready this long before Spring Attack ends to chain from it.
const CHAIN_MARGIN: f64 = 100.;
/// Combo Attack is short: its follow-up has to be ready this long before the end.
const COMBO_MARGIN: f64 = 30.;
/// How long before its main skill comes off cooldown an entry may start.
fn head_start(entry: &Choice) -> f64 {
    let spare = if entry.candidate / 10000 == 1 {
        // At high attack speed Combo Attack would be over before the main is ready.
        (150. / entry.speed).min(100.)
    } else {
        100.
    };
    entry.rear / entry.speed + spare
}
#[derive(Clone, Copy, PartialEq)]
enum Phase {
    Waiting,
    Block,
    Entry,
    Main,
}
#[derive(Clone)]
struct Choice {
    candidate: u32,
    request: u32,
    speed: f64,
    rear: f64,
}
#[derive(Clone)]
struct Cast {
    key: u64,
    main: u32,
    base: u32,
    event: Value,
    hotkey: bool,
    phase: Phase,
    source: Option<u32>,
    previous_base: u32,
    token: Option<Ticket>,
    expires: f64,
    entry: Option<Choice>,
    entry_base: u32,
    entry_action: Option<u32>,
    main_action: Option<u32>,
    waiting_for: Option<u64>,
    ready: f64,
    deadline: f64,
    precast_dash: bool,
}
#[derive(Clone)]
struct Divine {
    key: u64,
    source: u32,
    loc: Value,
    w: f64,
    phase: Phase,
    deadline: f64,
    block_packet: Value,
    block_action: Option<u32>,
    started: bool,
    released: bool,
}
#[derive(Clone)]
/// Divine Protection's own block.
pub struct BlockTicket {
    key: u64,
}
#[derive(Clone, Copy)]
pub struct StartTicket {
    key: u64,
    request: u32,
    main: bool,
}
impl StartTicket {

    pub fn matches(self, resolved: u32) -> bool {
        if self.main {
            resolved == chained_skill(self.request)
        } else {
            resolved / 10000 == self.request / 10000
        }
    }
}
#[derive(Default)]
struct State {
    next: u64,
    pending: Option<Cast>,
    timer: Option<u64>,
    divine: Option<Divine>,
    divine_timer: Option<u64>,
    issuing: Option<u64>,
    issuing_start: Option<StartTicket>,
    client_heading: Option<f64>,
    skill_heading: Option<f64>,
    dash_suppress_until: f64,
    closed: bool,
}
/// Ends the given local action and owes the server its block, see
/// `emulation::lancer`.
pub type BlockCancel = Arc<dyn Fn(&mut Dispatch, u32) -> Result<bool> + Send + Sync>;
pub struct Entry {
    state: Mutex<State>,
    block_cancel: BlockCancel,
    hits: Arc<lancer_hits::Actor>,
    monitor: super::keyboard::Monitor,
}
fn request(skill: u32) -> Request {
    Request {
        by_grant: false,
        press: None,
        original: Some(skill),
    }
}
fn window(host: &Host) -> f64 {
    let (ping, jitter) = host.kernel.ping.values();
    (4. * (if ping.is_nan() { 0. } else { ping } + if jitter.is_nan() { 0. } else { jitter })
        + 500.)
        .clamp(1000., 3000.)
}
impl Entry {
    pub fn snapshot(&self) -> Value {
        let state = self.state.lock().unwrap();
        json!({"pending":state.pending.as_ref().map(|cast|json!({"mainId":cast.main,"entryCandidate":cast.entry.as_ref().map(|entry|entry.candidate),"entryAction":cast.entry_action})),"divine":state.divine.is_some()})
    }
    pub fn install(
        host: &Host,
        dispatch: &mut Dispatch,
        hits: Arc<lancer_hits::Actor>,
        keyboard: super::keyboard::Parameters,
        block_cancel: BlockCancel,
    ) -> Result<Arc<Self>> {
        host.kernel.settings.mutate(|settings| {
            if !settings
                .get("lancer_entry_precast")
                .is_some_and(crate::settings::truthy)
            {
                settings["lancer_entry_precast"] = json!({});
            }
            if settings["lancer_entry_precast"].get("enabled").is_none() {
                settings["lancer_entry_precast"]["enabled"] = json!(true);
            }
        });
        let actor = Arc::new(Self {
            state: Mutex::new(State::default()),
            block_cancel,
            hits,
            monitor: super::keyboard::Monitor::new(keyboard),
        });
        let state = actor.clone();
        host.hook_ro_for_job(
            dispatch,
            1,
            "S_ACTION_STAGE",
            options(105., Some(true), Some(false)),
            move |host, dispatch, event, _| {
                state.divine_stage(host, dispatch, event)?;
                Ok(None)
            },
        )?;
        let state = actor.clone();
        host.hook_ro_for_job(
            dispatch,
            1,
            "S_ACTION_END",
            options(105., Some(true), Some(false)),
            move |host, dispatch, event, _| {
                if !host.me(event, "gameId") {
                    return Ok(None);
                }
                let end_id = id(&event["id"]);
                let cast = state.state.lock().unwrap().divine.clone();
                let Some(cast) = cast else { return Ok(None) };
                if cast.phase == Phase::Waiting && cast.source == end_id {
                    state.clear_divine(host, dispatch)?;
                } else if cast.phase == Phase::Block && cast.block_action == Some(end_id) {
                    if !cast.released {
                        state.clear_divine(host, dispatch)?;
                        return Ok(None);
                    }
                    if let Some(current) = state
                        .state
                        .lock()
                        .unwrap()
                        .divine
                        .as_mut()
                        .filter(|current| current.key == cast.key)
                    {
                        current.phase = Phase::Main;
                    }
                    let actor = state.clone();
                    host.timer(1., move |host, dispatch| {
                        if actor
                            .state
                            .lock()
                            .unwrap()
                            .divine
                            .as_ref()
                            .is_none_or(|current| current.key != cast.key)
                        {
                            return Ok(());
                        }
                        let position = host.kernel.core.position_info();
                        let loc = if has_loc(&position["loc"]) {
                            position["loc"].clone()
                        } else {
                            cast.loc.clone()
                        };
                        host.send(
                            dispatch,
                            "C_START_SKILL",
                            json!({
                                "skill": {"id": 300100, "type": 1},
                                "loc": loc,
                                "dest": loc,
                                "w": cast.w,
                                "continue": false,
                                "moving": false,
                                "target": 0,
                                "unk": true,
                                "unk2": false,
                                "destPosOnAir": true,
                                "isPerfectCombo": false
                            }),
                        )?;
                        Ok(())
                    })?;
                }
                Ok(None)
            },
        )?;
        let state = actor.clone();
        host.hook_ro_for_job(
            dispatch,
            1,
            "C_START_SKILL",
            options(-15., Some(false), Some(false)),
            move |host, dispatch, event, _| {
                if state.state.lock().unwrap().divine.is_some() && id(&event["skill"]) / 10000 == 30
                {
                    return Ok(Some(false));
                }
                state.input(host, dispatch, event, false, None)
            },
        )?;
        let state = actor.clone();
        host.hook_ro_for_job(
            dispatch,
            1,
            "C_PRESS_SKILL",
            options(-15., Some(false), Some(false)),
            move |_, _, event, _| {
                if n(&event["w"]).is_finite() {
                    state.state.lock().unwrap().skill_heading = Some(n(&event["w"]));
                }
                Ok(None)
            },
        )?;
        let state = actor.clone();
        let f_pl_w = host
            .flat_layout(dispatch, "C_PLAYER_LOCATION")?
            .and_then(|l| l.field("w"));
        host.hook_lazy_ro(
            dispatch,
            "C_PLAYER_LOCATION",
            options(-100., Some(false), None),
            move |host, dispatch, view, _| {
                if host.kernel.library.job() != 1 {
                    return Ok(None);
                }
                let w = if let (Some(f), Some(r)) = (f_pl_w, view.flat_header()) {
                    r.read_f64(f).unwrap_or(f64::NAN)
                } else {
                    let ver = view.version();
                    let fields = view.parsed(dispatch)?;
                    let event = crate::game_model::shared_packet(dispatch, ver, fields);
                    n(&event["w"])
                };
                if w.is_finite() {
                    state.state.lock().unwrap().client_heading = Some(w);
                }
                Ok(None)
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
            host.hook_ro_for_job(
                dispatch,
                1,
                name,
                options(-15., Some(false), Some(false)),
                move |host, dispatch, event, _| {
                    if name == "C_CANCEL_SKILL" && !valid_cancel(host, event)? {
                        return Ok(None);
                    }
                    if name == "C_START_TARGETED_SKILL" {
                        state.state.lock().unwrap().dash_suppress_until = 0.;
                    }
                    state.cancel(host, dispatch)?;
                    Ok(None)
                },
            )?;
        }
        let state = actor.clone();
        host.hook_ro_for_job(
            dispatch,
            1,
            "S_INSTANT_DASH",
            options(-10., None, Some(false)),
            move |host, _, event, fake| {
                if !host.me(event, "gameId") {
                    return Ok(None);
                }
                let mut state = state.state.lock().unwrap();
                if fake {
                    if state.pending.as_ref().is_some_and(|cast| cast.precast_dash) {
                        return Ok(Some(false));
                    }
                } else if (host.now() as f64) <= state.dash_suppress_until {
                    state.dash_suppress_until = 0.;
                    return Ok(Some(false));
                }
                Ok(None)
            },
        )?;
        let state = actor.clone();
        host.hook_ro_for_job(
            dispatch,
            1,
            "S_ACTION_STAGE",
            options(110., Some(true), Some(false)),
            move |host, dispatch, event, _| {
                state.local_stage(host, dispatch, event)?;
                Ok(None)
            },
        )?;
        let state = actor.clone();
        host.hook_ro_for_job(
            dispatch,
            1,
            "S_ACTION_END",
            options(110., Some(true), Some(false)),
            move |host, dispatch, event, _| {
                if !host.me(event, "gameId") {
                    return Ok(None);
                }
                let cast = state.state.lock().unwrap().pending.clone();
                let Some(cast) = cast else { return Ok(None) };
                if (cast.phase == Phase::Entry && cast.entry_action == Some(id(&event["id"])))
                    || (cast.phase == Phase::Main && cast.main_action == Some(id(&event["id"])))
                {
                    state.cancel(host, dispatch)?;
                }
                if cast.phase == Phase::Main
                    && cast.main_action.is_none()
                    && cast.entry_action == Some(id(&event["id"]))
                {
                    // Normal handoff emits the end before the new stage in
                    // the same dispatch. That stage cancels this cleanup.
                    state.later(host, cast.key, 0, 1.)?;
                }
                Ok(None)
            },
        )?;
        let state = actor.clone();
        host.hook_ro_for_job(
            dispatch,
            1,
            "S_CANNOT_START_SKILL",
            // Real rejections are matched by action in the emulator. A local
            // failure can only abort a start that has not produced a stage.
            options(-90., Some(true), None),
            move |host, dispatch, event, _| {
                let cast = state.state.lock().unwrap().pending.clone();
                if let Some(cast) = cast.filter(|cast| cast.phase != Phase::Waiting) {
                    let expected = match cast.phase {

                        Phase::Entry if cast.entry_action.is_none() => cast.entry_base,
                        Phase::Main if cast.main_action.is_none() => cast.base,
                        _ => return Ok(None),
                    };
                    if id(&event["skill"]) / 10000 == expected {
                        state.cancel(host, dispatch)?;
                    }
                }
                Ok(None)
            },
        )?;
        let state = actor.clone();
        host.reset_hooks(dispatch, move |host, dispatch| {
            {
                let mut state = state.state.lock().unwrap();
                state.client_heading = None;
                state.skill_heading = None;
                state.dash_suppress_until = 0.;
            }
            state.cancel(host, dispatch)
        })?;
        let state = actor.clone();
        host.hook_ro_for_job(
            dispatch,
            1,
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
        let state = actor.clone();
        let handle = host.clone();
        host.runtime.clone().hook_event(
            &host.owner,
            dispatch,
            "S_LOGIN",
            options(110., Some(false), Some(false)),
            move |_, _| {
                if let Err(error) = state.monitor.synchronize(&handle) {
                    handle
                        .runtime
                        .record_error(format!("Lancer keyboard monitor: {error:#}"));
                }
                None
            },
        )?;
        let state = Arc::downgrade(&actor);
        let weak = host.downgrade();
        host.kernel.commands.add(
            "lancer entry",
            Arc::new(move |dispatch, _| {
                let host = weak.upgrade()?;
                let actor = state.upgrade().context("Lancer entry is closed")?;
                let mut enabled = false;
                host.kernel.settings.mutate(|settings| {
                    enabled =
                        !crate::settings::truthy(&settings["lancer_entry_precast"]["enabled"]);
                    settings["lancer_entry_precast"]["enabled"] = json!(enabled);
                });
                if enabled {
                    actor.monitor.synchronize(&host)?;
                } else {
                    actor.cancel(&host, dispatch)?;
                    actor.monitor.close();
                }
                host.kernel.commands.message(
                    dispatch,
                    if enabled {
                        "Lancer Entry: ON"
                    } else {
                        "Lancer Entry: OFF"
                    },
                )
            }),
        );
        actor.monitor.synchronize(host)?;
        Ok(actor)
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
        let base = skill / 10000;
        let local = id(&event["id"]);
        match cast.phase {
            Phase::Waiting => {
                if natural_skill(skill, cast.base) && event["stage"] == 0 {
                    if let Some(cast) = self.state.lock().unwrap().pending.as_mut() {
                        cast.source = Some(local);
                        cast.waiting_for = None;
                    }
                    return self.later(host, cast.key, 1, 1.);
                }
                if Some(local) != cast.source && base != 2 {
                    self.cancel(host, dispatch)?;
                }
            }
            Phase::Block => {}
            Phase::Main => {
                if base != cast.base {
                    self.cancel(host, dispatch)?;
                } else if event["stage"] == 0 {
                    let mut state = self.state.lock().unwrap();
                    if let Some(current) = state.pending.as_mut() {
                        current.main_action = Some(local);
                    }
                    host.cancel(state.timer.take());
                }
            }
            Phase::Entry => {
                if base != cast.entry_base {
                    return self.cancel(host, dispatch);
                }
                if let Some(previous) = cast.entry_action {
                    if previous != local {
                        self.cancel(host, dispatch)?;
                    }
                    return Ok(());
                }
                if event["stage"] != 0 {
                    return Ok(());
                }
                let speed = host.kernel.core.action_snap().speed_real;
                if !(speed > 0.) {
                    return self.cancel(host, dispatch);
                }
                let rear = cast
                    .entry
                    .as_ref()
                    .context("Entry stage has no selected skill")?
                    .rear
                    .max(self.rear(host, id(&event["skill"])));
                let ready = host.now() as f64 + chain_opens(rear, speed);
                {
                    let mut state = self.state.lock().unwrap();
                    if cast.precast_dash {
                        state.dash_suppress_until =
                            host.now() as f64 + host.kernel.packet_buffer(250.);
                    }
                    if let Some(current) = state
                        .pending
                        .as_mut()
                        .filter(|current| current.key == cast.key)
                    {
                        if let Some(entry) = current.entry.as_mut() {
                            entry.rear = rear;
                        }
                        current.entry_action = Some(local);
                        current.ready = ready;
                    }
                }
                self.later(host, cast.key, 2, (ready - host.now() as f64).max(1.))?;
            }
        }
        Ok(())
    }
    fn clear_divine(&self, host: &Host, dispatch: &mut Dispatch) -> Result<()> {
        let cast = {
            let mut state = self.state.lock().unwrap();
            host.cancel(state.divine_timer.take());
            state.divine.take()
        };
        if let Some(cast) = cast.filter(|cast| cast.started && !cast.released) {
            let mut packet = cast.block_packet;
            packet["press"] = json!(false);
            host.send(dispatch, "C_PRESS_SKILL", packet)?;
        }
        Ok(())
    }
    fn divine_later(
        self: &Arc<Self>,
        host: &Host,
        key: u64,
        delay: f64,
        clear: bool,
    ) -> Result<()> {
        host.cancel(self.state.lock().unwrap().divine_timer.take());
        let actor = self.clone();
        let timer = host.timer(delay, move |host, dispatch| {
            actor.state.lock().unwrap().divine_timer = None;
            if actor
                .state
                .lock()
                .unwrap()
                .divine
                .as_ref()
                .is_none_or(|cast| cast.key != key)
            {
                return Ok(());
            }
            if clear {
                actor.clear_divine(host, dispatch)
            } else {
                actor.try_divine(host, dispatch, key)
            }
        })?;
        self.state.lock().unwrap().divine_timer = Some(timer);
        Ok(())
    }
    fn try_divine(self: &Arc<Self>, host: &Host, dispatch: &mut Dispatch, key: u64) -> Result<()> {
        let cast = self.state.lock().unwrap().divine.clone();
        let Some(cast) = cast.filter(|cast| cast.key == key) else {
            return Ok(());
        };
        let action = host.kernel.core.action_snap();
        if !action.in_action
            || action.last_stage_id != cast.source
            || host.now() as f64 > cast.deadline
            || self.remaining(host, 300100)? > 0.
        {
            return self.clear_divine(host, dispatch);
        }
        let skill = action.last_stage_skill;
        let rear = host
            .kernel
            .tables
            .typed(skill)
            .map(|t| t.cancels.rear_start)
            .unwrap_or(f64::NAN);
        let speed = action.speed_real;
        if !(rear >= 0.) || !(speed > 0.) {
            return self.clear_divine(host, dispatch);
        }
        let mut ready = action.last_stage_time + rear / speed;
        let (ping, jitter) = host.kernel.ping.values();
        if action.server_in_action == Some(true)
            && action.server_stage_skill == skill
            && action.server_stage_time >= action.last_stage_time
            && action.server_stage_speed > 0.
        {
            ready = ready.max(
                action.server_stage_time + rear / action.server_stage_speed
                    - if ping.is_nan() { 0. } else { ping },
            );
        } else {
            ready += if jitter.is_nan() {
                25.
            } else {
                jitter.max(25.)
            };
        }
        ready += 10.;
        if (host.now() as f64) < ready || !self.allowed(host, 20200, false)? {
            let wait = (ready - host.now() as f64).ceil();
            return self.divine_later(
                host,
                key,
                if wait == 0. || wait.is_nan() {
                    10.
                } else {
                    wait
                }
                .clamp(1., 20.),
                false,
            );
        }
        if let Some(cast) = self
            .state
            .lock()
            .unwrap()
            .divine
            .as_mut()
            .filter(|cast| cast.key == key)
        {
            cast.phase = Phase::Block;
        }
        self.divine_later(
            host,
            key,
            (2. * if ping.is_nan() { 0. } else { ping } + 100.).max(400.),
            true,
        )?;
        self.state.lock().unwrap().issuing = Some(key);
        let result = host.send(dispatch, "C_PRESS_SKILL", cast.block_packet);
        self.state.lock().unwrap().issuing = None;
        result?;
        Ok(())
    }
    fn start_divine(self: &Arc<Self>, host: &Host, dispatch: &mut Dispatch) -> Result<()> {
        let state = self.state.lock().unwrap();
        let closed = state.closed;
        let exists = state.divine.is_some();
        let heading = state.skill_heading;
        drop(state);
        let action = host.kernel.core.action_snap();
        let (pos_loc, pos_w) = host.kernel.core.position_loc_w();
        let has_pos = pos_loc.x.is_finite() && pos_loc.y.is_finite() && pos_loc.z.is_finite();
        if exists
            || closed
            || host.kernel.settings.shared()["lancer_entry_precast"]["enabled"] == false
            || host.kernel.library.job() != 1
            || !host.kernel.library.alive()
            || !action.in_action
            || ![3, 13].contains(&(action.last_stage_skill / 10000))
            || self.remaining(host, 300100)? > 0.
            || !host.enabled(Some(300100))?
            || !host.kernel.can_cast()
            || action.in_special_action
            || !host.enabled(Some(20200))?
        {
            return Ok(());
        }
        let loc_v = if has_pos {
            pos_loc
        } else if let Some(v) = action
            .last_stage_loc
            .filter(|v| v.x.is_finite() && v.y.is_finite() && v.z.is_finite())
        {
            v
        } else {
            return Ok(());
        };
        let loc = json!({"x": loc_v.x, "y": loc_v.y, "z": loc_v.z});
        self.cancel(host, dispatch)?;
        let key = {
            let mut state = self.state.lock().unwrap();
            state.next = state
                .next
                .checked_add(1)
                .context("Divine Protection ownership exhausted")?;
            let key = state.next;
            state.divine = Some(Divine {
                key,
                source: action.last_stage_id,
                loc: loc.clone(),
                w: heading.filter(|heading| heading.is_finite()).unwrap_or(pos_w),
                phase: Phase::Waiting,
                deadline: host.now() as f64 + 1500.,
                started: false,
                released: false,
                block_action: None,
                block_packet: json!({"skill":{"id":20200,"type":1},"press":true,"loc":loc,"w":pos_w}),
            });
            key
        };
        self.try_divine(host, dispatch, key)
    }
    fn divine_stage(
        self: &Arc<Self>,
        host: &Host,
        dispatch: &mut Dispatch,
        event: &Value,
    ) -> Result<()> {
        let cast = self.state.lock().unwrap().divine.clone();
        let Some(cast) = cast.filter(|_| host.me(event, "gameId") && event["stage"] == 0) else {
            return Ok(());
        };
        let base = id(&event["skill"]) / 10000;
        if cast.phase == Phase::Block && base == 2 {
            let block_id = id(&event["id"]);
            if let Some(current) = self
                .state
                .lock()
                .unwrap()
                .divine
                .as_mut()
                .filter(|current| current.key == cast.key)
            {
                current.started = true;
                current.block_action = Some(block_id);
            }
            // Release block BEFORE sending C_START_SKILL(300100): the live server rejects
            // Divine Protection while Stand Fast (20200) is still held.
            let actor = self.clone();
            host.timer(1., move |host, dispatch| {
                let packet = {
                    let mut state = actor.state.lock().unwrap();
                    let Some(current) = state
                        .divine
                        .as_mut()
                        .filter(|c| c.key == cast.key && c.phase == Phase::Block && !c.released)
                    else {
                        return Ok(());
                    };
                    current.released = true;
                    let mut packet = current.block_packet.clone();
                    packet["press"] = json!(false);
                    packet
                };
                host.send(dispatch, "C_PRESS_SKILL", packet)?;
                Ok(())
            })?;
        } else if cast.phase == Phase::Main && base == 30 {
            self.clear_divine(host, dispatch)?;
        }
        Ok(())
    }
    pub fn hotkey(self: &Arc<Self>, host: &Host, dispatch: &mut Dispatch, key: &str) -> Result<()> {
        if key == "cancel" {
            self.hits.clear(host, dispatch)?;
            return self.cancel(host, dispatch);
        }
        if key == "divine" {
            self.hits.clear(host, dispatch)?;
            return self.start_divine(host, dispatch);
        }
        let skill = match key {
            "spring" => 131100,
            "onslaught" => 30200,
            "wallop" => 251000,
            "superleap" => 280100,
            _ => return Ok(()),
        };
        let position = host.kernel.core.position_info();
        if !self.enabled(host, skill)?
            || !crate::settings::truthy(&position["loc"])
            || !n(&position["w"]).is_finite()
        {
            return Ok(());
        }
        let pending = self.state.lock().unwrap().pending.clone();
        if pending.is_none()
            && self.remaining(host, skill)? == 0.
            && !host.kernel.core.action_snap().in_action
        {
            return Ok(());
        }
        if pending
            .as_ref()
            .is_some_and(|cast| cast.main == skill && cast.token.is_none())
        {
            return Ok(());
        }
        let state = self.state.lock().unwrap();
        if skill == 131100
            && state
                .skill_heading
                .is_none_or(|heading| !heading.is_finite())
        {
            return Ok(());
        }
        let heading = if skill == 131100 {
            state.skill_heading
        } else {
            state.client_heading
        };
        drop(state);
        let event = json!({"skill":{"id":skill,"type":1},"loc":position["loc"],"dest":{"x":0,"y":0,"z":0},"w":heading.filter(|heading|heading.is_finite()).unwrap_or_else(||n(&position["w"])),"continue":false,"moving":false,"target":0,"unk":true,"unk2":false,"destPosOnAir":true,"isPerfectCombo":false});
        if self.hits.before_input(
            host,
            dispatch,
            self.hits.input("C_START_SKILL", event.clone(), false, true),
        )? {
            return Ok(());
        }
        self.input(host, dispatch, &event, true, None)?;
        Ok(())
    }
    pub fn sync_keyboard(&self, host: &Host) -> Result<()> {
        self.monitor.synchronize(host)
    }
    pub fn poll(self: &Arc<Self>, host: &Host, dispatch: &mut Dispatch) -> Result<()> {
        self.monitor.poll(host, dispatch, |host, dispatch, key| {
            self.hotkey(host, dispatch, key)
        })
    }
    pub fn close(&self, host: &Host, dispatch: &mut Dispatch) -> Result<()> {
        self.state.lock().unwrap().closed = true;
        self.cancel(host, dispatch)?;
        self.clear_divine(host, dispatch)?;
        self.monitor.close();
        host.kernel.commands.remove("lancer entry");
        Ok(())
    }
    fn enabled(&self, host: &Host, skill: u32) -> Result<bool> {
        Ok(!self.state.lock().unwrap().closed
            && host.kernel.settings.shared()["lancer_entry_precast"]["enabled"] != false
            && host.kernel.library.job() == 1
            && host.kernel.library.alive()
            && host.enabled(Some(skill))?
            && host.kernel.can_cast()
            && !host.kernel.core.action_snap().in_special_action)
    }
    /// Whether `main` comes off cooldown in time to follow the running skill.
    /// Otherwise the skill is better block cancelled than played to its end.
    fn chain_in_time(&self, host: &Host, main: u32) -> Result<bool> {
        let cooldown = self.remaining(host, main)?;
        let action = host.kernel.core.action_snap();
        let speed = action.speed_real;
        if !action.in_action || !(speed > 0.) {
            return Ok(true);
        }
        let skill = action.last_stage_skill;
        let elapsed = host.now() as f64 - action.last_stage_time;
        if skill / 10000 == 1 {
            // The third hit chains so late that another entry can be faster.
            if let Some(entry) = self.choose(host, main / 10000)? {
                let chain = self.rear(host, skill) / speed - elapsed;
                if chain.max(cooldown) > (entry.rear / entry.speed).max(cooldown) {
                    return Ok(false);
                }
            }
        }
        if cooldown <= 0. {
            return Ok(true);
        }
        let animation = || {
            host.evaluate(|e| {
                if e.stage_count(skill) == 0 {
                    e.animation_length(skill, 0, speed)
                } else {
                    e.animation_all(skill, speed, None)
                }
            })
        };
        let limit = if self.choose(host, main / 10000)?.is_some() {
            // Also without last hit protection: a skill that chains from this one
            // is worth waiting for, a block would spend another entry on it.
            let limit = block_after(host, skill, speed, true).max(elapsed) + CHAIN_WAIT;
            if (skill, main) == (131130, 251000) {
                // Wallop comes out just as early from Spring Attack itself.
                limit.max(animation()? - CHAIN_MARGIN)
            } else if skill / 10000 == 1 {
                limit.min(animation()? - COMBO_MARGIN)
            } else {
                limit
            }
        } else {
            // Without an entry this chain is the only fast way in.
            animation()?
        };
        Ok(elapsed + cooldown <= limit)
    }
    pub fn remaining(&self, host: &Host, skill: u32) -> Result<f64> {
        let data = host
            .kernel
            .core
            .cooldown_data(skill, false)
            .map(|data| data.lock().unwrap().clone());
        let base = host
            .kernel
            .core
            .cooldown_data(skill / 10000, false)
            .map(|data| data.lock().unwrap().clone());
        let data = match (data, base) {
            (Some(a), Some(b)) => Some(if n(&b["time"]) - n(&a["time"]) > 0. {
                b
            } else {
                a
            }),
            (a, None) => a,
            (None, b) => b,
        };
        let Some(data) = data else {
            return Ok(
                if host.kernel.core.is_on_cooldown(skill, Some(skill))?
                    || host.kernel.core.is_on_cooldown_base(skill / 10000)
                {
                    f64::INFINITY
                } else {
                    0.
                },
            );
        };
        if crate::settings::truthy(&data["usedStacks"]) {
            let max = host.kernel.tables.info(skill).and_then(|data| {
                data["cooldown"]
                    .get("maxStack")
                    .filter(|max| crate::settings::truthy(max))
                    .map(n)
            });
            let Some(max) = max else {
                return Ok(f64::INFINITY);
            };
            let used = n(&data["usedStacks"])
                - if n(&data["time"]) + n(&data["nextStackCooldown"]) > host.now() as f64 {
                    0.
                } else {
                    1.
                };
            return Ok(if used >= max {
                maximum(
                    n(&data["time"]) + n(&data["nextStackCooldown"]) - host.now() as f64,
                    0.,
                )
            } else {
                0.
            });
        }
        Ok(maximum(
            n(&data["time"]) + n(&data["cooldown"]) - host.now() as f64,
            0.,
        ))
    }
    fn allowed(&self, host: &Host, skill: u32, ignore_cooldown: bool) -> Result<bool> {
        if host.kernel.tables.info(skill).is_none() || !self.enabled(host, skill)? {
            return Ok(false);
        }
        Ok(host
            .evaluate(|e| {
                e.can_cast(
                    &Plan::new(skill).flag("noAction", true).value(),
                    request(skill),
                )
            })?
            .is_some_and(|code| code >= -2 || ignore_cooldown && code == -12))
    }
    fn resolve(&self, host: &Host, skill: u32) -> Result<Plan> {
        host.evaluate(|e| e.new_skill(skill, request(skill)))
    }
    fn choose(&self, host: &Host, base: u32) -> Result<Option<Choice>> {
        let priorities: &[u32] = match base {
            13 => &[181101, 181100, 210402, 210401, 100300],
            3 => &[50101, 50102, 181101, 181100, 11200],
            25 => &[181101, 181100, 100300, 210402, 210401],
            28 => &[151000],
            _ => return Ok(None),
        };
        for &candidate in priorities {
            if self.remaining(
                host,
                if candidate / 10000 == 18 {
                    181100
                } else {
                    candidate
                },
            )? > 0.
                || host.kernel.tables.info(candidate).is_none()
            {
                continue;
            }
            let mut requested = if candidate == 181101 {
                181100
            } else {
                candidate
            };
            if self.resolve(host, candidate)?.skill == Some(50130) {
                requested = 50102;
            }
            if !self.allowed(host, requested, false)? {
                continue;
            }
            let speed = host.evaluate(|e| e.speed(requested))?.real;
            if !(speed > 0.) || !speed.is_finite() {
                continue;
            }
            return Ok(Some(Choice {
                candidate,
                request: requested,
                speed,
                rear: rear_override(candidate).context("Missing entry priority timing")?,
            }));
        }
        Ok(None)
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
    fn rear(&self, host: &Host, skill: u32) -> f64 {
        rear_override(skill)
            .or_else(|| {
                host.kernel
                    .tables
                    .info(skill)
                    .and_then(|data| data["cancels"]["pendingStartTime"].as_f64())
            })
            .unwrap_or(500.)
    }
    fn packet(&self, host: &Host, cast: &Cast, skill: u32) -> Value {
        let position = host.kernel.core.position_info();
        let state = self.state.lock().unwrap();
        let heading = if cast.base == 13 {
            state.skill_heading
        } else {
            state.client_heading
        };
        let mut event = cast.event.clone();
        event["skill"]["id"] = json!(skill);
        event["continue"] = json!(false);
        if has_loc(&position["loc"]) {
            event["loc"] = position["loc"].clone();
        }
        if cast.hotkey {
            if let Some(heading) = heading.filter(|heading| heading.is_finite()) {
                event["w"] = json!(heading);
            }
        }
        event
    }
    fn send(&self, host: &Host, dispatch: &mut Dispatch, cast: &Cast, skill: u32) -> Result<()> {
        let (packet_name, event) = if skill / 10000 == 15 {
            // Charging Lunge is a targeted dash skill and must use C_START_TARGETED_SKILL.
            let base_pkt = self.packet(host, cast, skill);
            let loc = if has_loc(&base_pkt["loc"]) {
                base_pkt["loc"].clone()
            } else {
                json!({"x": 0., "y": 0., "z": 0.})
            };
            let w = n(&base_pkt["w"]);
            let w = if w.is_finite() { w } else { 0. };
            let dest = apply_distance(&loc, w, 95.);
            let target = cast.event["target"].as_u64().unwrap_or(0);
            (
                "C_START_TARGETED_SKILL",
                json!({
                    "skill": {"id": skill, "type": 1},
                    "loc": loc,
                    "w": w,
                    "dest": dest,
                    "targets": [{"gameId": target, "hitCylinderId": 0}],
                }),
            )
        } else {
            ("C_START_SKILL", self.packet(host, cast, skill))
        };
        let ticket = StartTicket {
            key: cast.key,
            request: skill,
            main: skill == cast.main,
        };
        self.state.lock().unwrap().issuing_start = Some(ticket);
        let result = if let Some(token) = &cast.token {
            self.hits
                .with_request(host, token.clone(), packet_name, &event, || {
                    host.send(dispatch, packet_name, event.clone())?;
                    Ok(())
                })
                .map(|_| ())
        } else {
            host.send(dispatch, packet_name, event).map(|_| ())
        };
        self.state.lock().unwrap().issuing_start = None;
        result
    }
    pub fn capture_start(&self, event: &Value) -> Option<StartTicket> {
        self.state
            .lock()
            .unwrap()
            .issuing_start
            .filter(|t| t.request == id(&event["skill"]))
    }
    pub fn owns_start(&self, ticket: StartTicket) -> bool {
        let state = self.state.lock().unwrap();
        !state.closed
            && state.pending.as_ref().is_some_and(|cast| {
                if cast.phase == Phase::Waiting {
                    return cast.waiting_for == Some(ticket.key);
                }
                cast.key == ticket.key
                    && if ticket.main {
                        cast.phase == Phase::Main && cast.main_action.is_none()
                    } else {
                        cast.phase == Phase::Entry && cast.entry_action.is_none()
                    }
            })
    }
    pub fn cancel(&self, host: &Host, _: &mut Dispatch) -> Result<()> {
        let mut state = self.state.lock().unwrap();
        host.cancel(state.timer.take());
        state.pending = None;
        Ok(())
    }
    fn later(self: &Arc<Self>, host: &Host, key: u64, task: u8, delay: f64) -> Result<()> {
        host.cancel(self.state.lock().unwrap().timer.take());
        let actor = self.clone();
        let timer = host.timer(delay.ceil().max(1.), move |host, dispatch| {
            actor.state.lock().unwrap().timer = None;
            if actor.current(key).is_none() {
                return Ok(());
            }
            match task {
                0 => actor.cancel(host, dispatch),
                1 => actor.run(host, dispatch, key),
                _ => actor.finish(host, dispatch, key),
            }
        })?;
        self.state.lock().unwrap().timer = Some(timer);
        Ok(())
    }
    pub fn input(
        self: &Arc<Self>,
        host: &Host,
        dispatch: &mut Dispatch,
        event: &Value,
        hotkey: bool,
        token: Option<Ticket>,
    ) -> Result<Option<bool>> {
        let skill = id(&event["skill"]);
        let base = skill / 10000;
        // Once a follow-up owns preparation, repeating its predecessor
        // cannot replace it. A different next skill can still take over.
        if event["continue"] != true
            && main_skill(base) == Some(skill)
            && self
                .state
                .lock()
                .unwrap()
                .pending
                .as_ref()
                .is_some_and(|cast| {
                    cast.main_action.is_none() && cast.base != base && cast.previous_base == base
                })
        {
            return Ok(Some(false));
        }
        // A held attack key asks for the next combo hit all the time. It must not
        // drop the skill that is already waiting to chain from Combo Attack.
        if base == 1
            && self.state.lock().unwrap().pending.as_ref().is_some_and(|cast| {
                cast.phase != Phase::Waiting && cast.entry_base == 1 && cast.main_action.is_none()
            })
        {
            return Ok(Some(false));
        }
        if !hotkey && n(&event["w"]).is_finite() {
            let mut state = self.state.lock().unwrap();
            state.client_heading = Some(n(&event["w"]));
            state.skill_heading = Some(n(&event["w"]));
        }
        if main_skill(base) != Some(skill)
            || event["continue"] == true
            || !self.enabled(host, skill)?
            || !n(&event["w"]).is_finite()
        {
            self.cancel(host, dispatch)?;
            return Ok(None);
        }
        {
            let mut state = self.state.lock().unwrap();
            if let Some(cast) = state.pending.as_mut().filter(|cast| cast.main == skill) {
                if !hotkey {
                    cast.event = event.clone();
                    cast.hotkey = false;
                }
                return Ok(Some(false));
            }
        }
        let (pending_base, waiting_for) = self
            .state
            .lock()
            .unwrap()
            .pending
            .as_ref()
            .map(|cast| {
                if cast.phase == Phase::Main
                    && cast.main_action.is_none()
                    && natural(cast.base, base)
                {
                    (cast.base, Some(cast.key))
                } else if cast.phase == Phase::Entry
                    && cast.entry_action.is_none()
                    && natural(cast.entry_base, base)
                {
                    (cast.entry_base, Some(cast.key))
                } else {
                    (0, None)
                }
            })
            .unwrap_or_default();
        self.cancel(host, dispatch)?;
        let action = host.kernel.core.action_snap();
        let current_skill = action.last_stage_skill;
        let current = current_skill / 10000;
        if action.in_action && current == base {
            return Ok(None);
        }
        let active_natural = action.in_action && natural_skill(current_skill, base);
        let resolved = self.resolve(host, skill)?;
        // The resolver takes Combo Attack's first hit for its chain point.
        let too_early = active_natural
            && current == 1
            && host.now() as f64 - action.last_stage_time
                < self.rear(host, current_skill) / action.speed_real;
        if resolved.skill == Some(chained_skill(skill))
            && !too_early
            && self.remaining(host, skill)? == 0.
            && !hotkey
            && (!active_natural || resolved.time.filter(|time| !time.is_nan()).unwrap_or(0.) <= 0.)
        {
            return Ok(None);
        }
        if !self.allowed(host, skill, true)? {
            return Ok(None);
        }
        let natural_base = if active_natural {
            current
        } else {
            pending_base
        };
        let choice = if natural_base != 0 {
            let source = if active_natural {
                current_skill
            } else {
                main_skill(natural_base).unwrap_or(match natural_base {
                    8 => 80200,
                    15 => 151000,
                    _ => 131100,
                })
            };
            let speed = action.speed_real;
            let speed = if speed != 0. && !speed.is_nan() {
                speed
            } else {
                let speed = host.evaluate(|e| e.speed(source))?.real;
                if speed != 0. && !speed.is_nan() {
                    speed
                } else {
                    1.
                }
            };
            Some(Choice {
                candidate: source,
                request: source,
                speed,
                rear: self.rear(host, source),
            })
        } else {
            self.choose(host, base)?
        };
        let Some(choice) = choice else {
            return Ok(None);
        };
        let wait = maximum(
            self.remaining(host, skill)? - head_start(&choice),
            0.,
        );
        if !wait.is_finite() || wait > 1500. {
            return Ok(None);
        }
        // The hit queue's budget is only for waiting for the hit.
        // Transfer the valid input before sending even the preparatory guard.
        if let Some(ticket) = &token {
            if !self.hits.valid(host, Some(ticket))? {
                return Ok(Some(false));
            }
            self.hits.handoff(host, ticket);
        }
        let key = {
            let mut state = self.state.lock().unwrap();
            state.next = state
                .next
                .checked_add(1)
                .context("Lancer entry ownership exhausted")?;
            let key = state.next;
            // Pressed early, it also waits for the running skill's cancel point.
            let held = if action.in_action {
                block_ready(host, current_skill, action.speed_real)
            } else {
                0.
            };
            let expires = host.now() as f64 + wait + held + window(host);
            state.pending = Some(Cast {
                key,
                main: skill,
                base,
                event: event.clone(),
                hotkey,
                phase: Phase::Waiting,
                source: if action.in_action {
                    action.last_stage_id_opt()
                } else {
                    None
                },
                previous_base: if pending_base != 0 {
                    pending_base
                } else if action.in_action {
                    current
                } else {
                    0
                },
                token,
                expires,
                entry: None,
                entry_base: 0,
                entry_action: None,
                main_action: None,
                waiting_for,
                ready: f64::NAN,
                deadline: 0.,
                precast_dash: false,
            });
            key
        };
        if pending_base == 0 {
            self.run(host, dispatch, key)?;
        } else {
            // A natural follow-up may inherit an already queued start. Do not
            // swallow repeated inputs forever if the start never happens.
            self.later(host, key, 0, window(host))?;
        }
        Ok(Some(false))
    }
    fn start_entry(self: &Arc<Self>, host: &Host, dispatch: &mut Dispatch, key: u64) -> Result<()> {
        let Some(cast) = self.current(key) else {
            return Ok(());
        };
        if !self.enabled(host, cast.main)? || !self.allowed(host, cast.main, true)? {
            return self.cancel(host, dispatch);
        }
        let Some(entry) = self.choose(host, cast.base)? else {
            return self.cancel(host, dispatch);
        };
        if let Some(cast) = self
            .state
            .lock()
            .unwrap()
            .pending
            .as_mut()
            .filter(|cast| cast.key == key)
        {
            cast.entry_base = entry.request / 10000;
            cast.entry = Some(entry.clone());
            cast.phase = Phase::Entry;
            cast.entry_action = None;
            cast.precast_dash = entry.request / 10000 == 15;
            cast.deadline = host.now() as f64 + window(host);
        }
        self.later(host, key, 0, window(host))?;
        if let Some(cast) = self.current(key) {
            self.send(host, dispatch, &cast, entry.request)?;
        }
        Ok(())
    }
    fn finish(self: &Arc<Self>, host: &Host, dispatch: &mut Dispatch, key: u64) -> Result<()> {
        let Some(cast) = self.current(key) else {
            return Ok(());
        };
        if !self.hits.valid(host, cast.token.as_ref())?
            || cast.phase != Phase::Entry
            || !self.enabled(host, cast.main)?
        {
            return self.cancel(host, dispatch);
        }
        let action = host.kernel.core.action_snap();
        if !action.in_action
            || action.last_stage_id_opt() != cast.entry_action
            || host.now() as f64 > cast.deadline
        {
            return self.cancel(host, dispatch);
        }
        let hit_wait = self.hits.remaining(host)?;
        if cast.token.is_none() && hit_wait > 0. {
            let input = self
                .hits
                .input("C_START_SKILL", cast.event.clone(), false, cast.hotkey);
            self.hits.before_input(host, dispatch, input)?;
            return Ok(());
        }
        let ready = match (
            cast.entry.as_ref(),
            (action.last_stage_time.is_finite() && action.last_stage_time != 0.)
                .then_some(action.last_stage_time),
            action.speed_real,
        ) {
            (Some(entry), Some(started), speed) if speed > 0. && speed.is_finite() => {
                started + chain_opens(entry.rear, speed)
            }
            _ => cast.ready,
        };
        let wait = maximum(
            maximum(ready - host.now() as f64, self.remaining(host, cast.main)?),
            hit_wait,
        );
        if !wait.is_finite() {
            return self.cancel(host, dispatch);
        }
        if wait > 0. {
            return self.later(host, key, 2, wait.min(10.));
        }
        if !self.allowed(host, cast.main, false)? {
            return self.cancel(host, dispatch);
        }
        let plan = self.resolve(host, cast.main)?;
        if plan.has("failed") || plan.skill != Some(chained_skill(cast.main)) {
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
            cast.deadline = host.now() as f64 + window(host);
        }
        self.send(host, dispatch, &cast, cast.main)?;
        if self
            .current(key)
            .is_some_and(|cast| cast.main_action.is_none())
        {
            self.later(host, key, 0, window(host))?;
        }
        Ok(())
    }
    fn run(self: &Arc<Self>, host: &Host, dispatch: &mut Dispatch, key: u64) -> Result<()> {
        let Some(cast) = self.current(key) else {
            return Ok(());
        };
        if !self.hits.valid(host, cast.token.as_ref())?
            || !self.enabled(host, cast.main)?
            || !self.allowed(host, cast.main, true)?
            || host.now() as f64 > cast.expires
        {
            return self.cancel(host, dispatch);
        }
        let hits = self.hits.remaining(host)?;
        if hits > 0. {
            if cast.token.is_none() {
                let input =
                    self.hits
                        .input("C_START_SKILL", cast.event.clone(), false, cast.hotkey);
                self.hits.before_input(host, dispatch, input)?;
                return Ok(());
            }
            return self.later(host, key, 1, hits.min(10.));
        }
        let action = host.kernel.core.action_snap();
        let current = action.last_stage_skill;
        let speed = action.speed_real;
        if action.in_action
            && natural_skill(current, cast.base)
            && self.chain_in_time(host, cast.main)?
        {
            if current == 0 || !(speed > 0.) || !speed.is_finite() {
                return self.cancel(host, dispatch);
            }
            let rear = self.rear(host, current);
            if let Some(cast) = self
                .state
                .lock()
                .unwrap()
                .pending
                .as_mut()
                .filter(|cast| cast.key == key)
            {
                cast.entry = Some(Choice {
                    candidate: current,
                    request: current,
                    speed,
                    rear,
                });
                cast.entry_base = current / 10000;
                cast.phase = Phase::Entry;
                cast.entry_action = action.last_stage_id_opt();
                cast.ready = (action.last_stage_time.is_finite() && action.last_stage_time != 0.)
                    .then_some(action.last_stage_time)
                    .unwrap_or(host.now() as f64)
                    + chain_opens(rear, speed);
                cast.deadline = host.now() as f64 + window(host);
            }
            return self.finish(host, dispatch, key);
        }
        let Some(entry) = self.choose(host, cast.base)? else {
            return self.cancel(host, dispatch);
        };
        let wait = maximum(
            self.remaining(host, cast.main)? - head_start(&entry),
            0.,
        );
        if !wait.is_finite() || wait > 1500. {
            return self.cancel(host, dispatch);
        }
        if wait > 0. {
            return self.later(host, key, 1, wait.min(25.));
        }
        if action.in_action && current / 10000 == cast.base {
            return self.cancel(host, dispatch);
        }
        let lock = if action.in_action {
            action.last_stage_time + block_ready(host, current, speed) - host.now() as f64
        } else {
            0.
        };
        if lock > 0. {
            return self.later(host, key, 1, lock.min(25.));
        }
        if action.in_action && current / 10000 != 2 {
            // The entry carries the block that cancels this skill, so both
            // reach the server together.
            if !self.allowed(host, 20200, false)?
                || !(self.block_cancel)(dispatch, action.last_stage_id)?
            {
                return self.cancel(host, dispatch);
            }
        }
        self.start_entry(host, dispatch, key)
    }
    pub fn handles(&self, host: &Host, skill: u32) -> Result<bool> {
        Ok(main_skill(skill / 10000) == Some(skill) && self.enabled(host, skill)?)
    }
    pub fn owns_token(&self, token: &Ticket) -> bool {
        self.state
            .lock()
            .unwrap()
            .pending
            .as_ref()
            .and_then(|cast| cast.token.as_ref())
            .is_some_and(|owned| Arc::ptr_eq(owned, token))
    }
    pub fn divine_request(&self) -> bool {
        let state = self.state.lock().unwrap();
        state
            .divine
            .as_ref()
            .is_some_and(|cast| state.issuing == Some(cast.key))
    }
    pub fn capture_block(&self, event: &Value) -> Option<BlockTicket> {
        if event["press"] != true || id(&event["skill"]) / 10000 != 2 {
            return None;
        }
        let key = self.state.lock().unwrap().issuing?;
        Some(BlockTicket { key })
    }
    pub fn stale_block(&self, ticket: Option<&BlockTicket>) -> bool {
        ticket.is_some_and(|ticket| {
            self.state
                .lock()
                .unwrap()
                .divine
                .as_ref()
                .is_none_or(|cast| cast.key != ticket.key || cast.phase != Phase::Block)
        })
    }
    pub fn suppress_auto_block(&self, host: &Host, event: &Value) -> Result<bool> {
        if self.hits.has_input() {
            return Ok(true);
        }
        let main = {
            let state = self.state.lock().unwrap();
            if state.divine.is_some() {
                return Ok(true);
            }
            let Some(cast) = state.pending.as_ref() else {
                return Ok(false);
            };
            match cast.phase {
                Phase::Entry => return Ok(id(&event["skill"]) / 10000 == cast.entry_base),
                Phase::Main => return Ok(cast.entry_action == Some(id(&event["id"]))),
                // The hit guard already handed this input to us.
                // Don't race the entry block with the source's tap.
                Phase::Waiting
                    if natural_skill(id(&event["skill"]), cast.base)
                        || cast.token.is_some() && cast.source == Some(id(&event["id"])) =>
                {
                    cast.main
                }
                _ => return Ok(false),
            }
        };
        self.chain_in_time(host, main)
    }
    pub fn auto_blocked(self: &Arc<Self>, host: &Host) -> Result<()> {
        let pending = self.state.lock().unwrap().pending.clone();
        if let Some(cast) = pending.filter(|cast| cast.phase == Phase::Waiting) {
            self.later(host, cast.key, 1, 1.)?;
        }
        Ok(())
    }
}
