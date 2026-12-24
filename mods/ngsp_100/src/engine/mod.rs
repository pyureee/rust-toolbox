//! NGSP's patch-100 prediction for the local player's first animation stage.
mod data;
mod log;
mod npc;
mod record;
#[cfg(test)]
mod tests;
mod timing;

use anyhow::{ensure, Context, Result};
use data::{Rules, SkillBook};
use serde_json::{json, Value};
use std::{
    collections::{HashMap, HashSet},
    path::Path,
    sync::{atomic::{AtomicU64, Ordering}, Arc, Mutex},
};
use timing::{matches_effect, Effects};
use toolbox_plugin::{
    chat::Chat,
    game::{GameState, State as GameStateKind},
    game_model::{Model, Packet},
    library_state::Library,
    ping::Ping,
    ports::{Millis, Port, Services},
    runtime::{Owner, Runtime},
    settings::{truthy, Settings},
    Dispatch, FieldValue as F, HookFilter, HookOptions, ParsedHookOutcome as P, SkillId, Vec3,
};

const STAGE: (&str, u32) = ("S_ACTION_STAGE", 9);
const END: (&str, u32) = ("S_ACTION_END", 5);
const FIRST_LOCAL_ID: u32 = 0x8000_0000;

#[derive(Clone, Copy)]
struct Visual {
    id: u32,
    game_id: u64,
    template: u32,
    skill: SkillId,
    location: Vec3,
    heading: f64,
}

impl Visual {
    fn fields(self) -> Value {
        json!({
            "id": self.id, "gameId": self.game_id, "templateId": self.template,
            "loc": self.location, "w": self.heading, "skill": self.skill.id
        })
    }

    fn end(self, dispatch: &mut Dispatch, reason: i32) -> Result<()> {
        let mut fields = self.fields();
        fields["type"] = reason.into();
        toolbox_plugin::packet::send(dispatch, END.0, END.1, fields)?;
        Ok(())
    }
}

struct Pending {
    visual: Visual,
    timer: u64,
    stage: Value,
}

#[derive(Default)]
struct Session {
    template: Option<u32>,
    book: Option<SkillBook>,
    passives: HashSet<u32>,
    disabled_categories: HashSet<u32>,
    polishing: HashSet<u32>,
    cooldowns: HashMap<u32, u64>,
    zone_ok: bool,
    zone: Option<u32>,
    notice_timers: Vec<u64>,
    npc: npc::Timings,
    next_id: u32,
    server_action: Option<u32>,
    pending: Option<Pending>,
    // The authoritative action ID and the local animation ID, paired only after a stage match.
    confirmed: Option<(u32, u32)>,
}

struct Ngsp {
    rules: Rules,
    game: Arc<GameState>,
    library: Arc<Library>,
    model: Arc<Model>,
    ping: Arc<Ping>,
    settings: Arc<Settings>,
    log: log::Log,
    /// The skill that Macro Maker is sending right now, as [`replayed`] writes it.
    replay: Arc<AtomicU64>,
    session: Mutex<Session>,
    owner: Owner,
    runtime: Runtime,
    clock: Millis,
}

/// Macro Maker tells which skill it is sending by a number that both mods know, so that NGSP plays
/// it like one of the player's own. The same in Macro Maker.
fn replayed(name: &str, skill: u32) -> u64 {
    let kind = match name {
        "C_START_SKILL" => 1,
        "C_PRESS_SKILL" => 2,
        _ => 3,
    };
    kind << 32 | u64::from(skill)
}

fn integer(packet: &Packet, key: &str) -> Option<u64> {
    packet.get(key)?.as_u64()
}

fn skill(packet: &Packet) -> Option<SkillId> {
    match packet.get("skill")? {
        F::SkillId(skill) | F::SkillId32(skill) => Some(*skill),
        _ => None,
    }
}

/// The attack speed each class started with, Warrior to Mystic. The server raised some
/// of them since, but still plays skills relative to these, so the raise adds speed.
const CLASS_SPEED: [f64; 8] = [120.0, 100.0, 110.0, 90.0, 110.0, 120.0, 105.0, 105.0];

fn options(order: f64, incoming: bool) -> HookOptions {
    HookOptions {
        order,
        filter: HookFilter {
            incoming: Some(incoming),
            ..HookFilter::default()
        },
        ..HookOptions::default()
    }
}

fn vector_close(left: &Value, right: &Value) -> bool {
    ["x", "y", "z"].into_iter().all(|axis| {
        left[axis]
            .as_f64()
            .zip(right[axis].as_f64())
            .is_some_and(|(a, b)| (a - b).abs() <= 0.01)
    })
}

/// Whether the server's destination says that the player stays in place. For most skills it
/// sends the player's own position, for some it sends zeros.
fn stays_in_place(local: &Value, dest: &Value) -> bool {
    vector_close(dest, &local["loc"]) || vector_close(dest, &json!({"x":0,"y":0,"z":0}))
}

fn equivalent_stage(local: &Value, packet: &Packet) -> bool {
    let numeric_close = |key: &str, tolerance: f64| {
        packet
            .get(key)
            .map(toolbox_plugin::game_model::value)
            .and_then(|value| value.as_f64())
            .zip(local[key].as_f64())
            .is_some_and(|(server, predicted)| (server - predicted).abs() <= tolerance)
    };
    let vector = |key: &str| {
        packet
            .get(key)
            .map(toolbox_plugin::game_model::value)
            .is_some_and(|server| vector_close(&server, &local[key]))
    };
    numeric_close("speed", 0.01)
        && numeric_close("projectileSpeed", 0.01)
        && numeric_close("effectScale", 0.01)
        && numeric_close("w", 0.0002)
        && vector("loc")
        && packet
            .get("dest")
            .map(toolbox_plugin::game_model::value)
            .is_some_and(|dest| stays_in_place(local, &dest))
        && packet.get("moving") == Some(&F::Bool(false))
        && integer(packet, "target") == Some(0)
        && packet
            .get("animSeq")
            .is_some_and(|seq| toolbox_plugin::game_model::value(seq) == local["animSeq"])
}

impl Ngsp {
    fn flag(&self, key: &str) -> bool {
        self.settings.data_shared()[key].as_bool().unwrap_or(true)
    }

    fn active(&self) -> bool {
        if !self.flag("enabled") || !self.session.lock().unwrap().zone_ok {
            return false;
        }
        let game = self.game.snapshot();
        game.state == GameStateKind::Ingame && !game.loading && !game.is_tba
    }

    fn latency(&self) -> f64 {
        let (ping, _) = self.ping.values();
        if ping.is_finite() {
            ping.max(0.0)
        } else {
            0.0
        }
    }

    fn timeout(&self) -> u64 {
        let config = self.settings.data_shared();
        let base = config["serverTimeout"]
            .as_u64()
            .unwrap_or(150)
            .clamp(50, 2000);
        let (_, jitter) = self.ping.values();
        (base as f64 + 3.0 * self.latency() + 2.0 * jitter.max(0.0)).clamp(50.0, 2000.0) as u64
    }

    fn reset(&self, full: bool, zone_ok: bool) {
        let mut session = self.session.lock().unwrap();
        if let Some(pending) = session.pending.take() {
            self.runtime.clone().cancel_timer(pending.timer);
        }
        if full {
            for timer in session.notice_timers.drain(..) {
                self.runtime.clone().cancel_timer(timer);
            }
            *session = Session::default();
        }
        session.server_action = None;
        session.confirmed = None;
        session.zone_ok = zone_ok;
        session.npc.leave_zone();
    }

    fn start_notices(self: &Arc<Self>, chat: &Arc<Chat>) -> Result<()> {
        let job = self.library.job();
        for group in [job.to_string().as_str(), "*"] {
            let Some(notices) = self.rules.notices.get(group) else {
                continue;
            };
            for (index, rule) in notices.iter().enumerate() {
                if rule.exclude_jobs.contains(&job) {
                    continue;
                }
                let weak = Arc::downgrade(self);
                let chat = chat.clone();
                let group = group.to_owned();
                let timer = self.runtime.clone().timer(
                    &self.owner,
                    rule.check_interval,
                    Some(rule.check_interval),
                    move |_, dispatch, _| {
                        let Some(ngsp) = weak.upgrade() else {
                            return Ok(());
                        };
                        ngsp.maybe_notify(dispatch, &*chat, &ngsp.rules.notices[&group][index])
                    },
                )?;
                self.session.lock().unwrap().notice_timers.push(timer);
            }
        }
        Ok(())
    }

    fn maybe_notify(
        &self,
        dispatch: &mut Dispatch,
        chat: &Chat,
        rule: &data::Notice,
    ) -> Result<()> {
        if self.settings.data_shared()["notifications"] != true
            || !self.library.in_combat()
            || !self.active()
            || self.library.player_number("level") < rule.min_level as f64
        {
            return Ok(());
        }
        let zone = self.session.lock().unwrap().zone;
        if zone.is_some_and(|id| self.rules.in_dungeon(id) || self.model.me.in_dungeon())
            && !rule
                .abnormies
                .iter()
                .any(|id| self.model.me.abnormality(*id).is_some_and(|(_, ms)| ms > 0))
        {
            chat.message(dispatch, Some("NGSP"), &rule.message)?;
        }
        Ok(())
    }

    fn clear_pending(&self, dispatch: &mut Dispatch, reason: i32) -> Result<()> {
        let pending = self.session.lock().unwrap().pending.take();
        if let Some(pending) = pending {
            self.runtime.clone().cancel_timer(pending.timer);
            self.note(|| format!("stopped skill:{}", pending.visual.skill.id));
            pending.visual.end(dispatch, reason)?;
        }
        Ok(())
    }

    fn npc_timing(&self, packet: &mut Packet, name: &str) -> P {
        if !skill(packet).is_some_and(|skill| skill.npc)
            || !self.active()
            || !self.flag("advancedNpcsAttacks")
        {
            return P::Pass;
        }
        let now = (self.clock)();
        let mut session = self.session.lock().unwrap();
        if name == END.0 {
            session.npc.end(packet, now);
            return P::Pass;
        }
        let min = self.latency();
        let average = npc::median(
            self.ping
                .samples()
                .into_iter()
                .filter(|sample| sample.is_finite() && *sample >= min)
                .collect(),
        );
        session
            .npc
            .stage(packet, now, average.map(|average| (min, average)))
    }

    fn paired_stage(&self, dispatch: &mut Dispatch, packet: &mut Packet) -> Result<P> {
        let Some(id) = integer(packet, "id").map(|id| id as u32) else {
            return Ok(P::Pass);
        };
        let mut session = self.session.lock().unwrap();
        session.server_action = Some(id);
        if let Some((server_id, local_id)) = session.confirmed {
            if id == server_id {
                packet.insert("id".into(), F::UInt32(local_id));
                return Ok(P::Modified);
            }
            session.confirmed = None;
        }
        let Some(pending) = session.pending.take() else {
            return Ok(P::Pass);
        };
        self.runtime.clone().cancel_timer(pending.timer);
        if integer(packet, "stage") == Some(0)
            && skill(packet) == Some(pending.visual.skill)
            && integer(packet, "templateId") == Some(u64::from(pending.visual.template))
            && equivalent_stage(&pending.stage, packet)
        {
            session.confirmed = Some((id, pending.visual.id));
            self.note(|| format!("matched skill:{}", pending.visual.skill.id));
            return Ok(P::Silenced);
        }
        drop(session);
        self.note(|| {
            let differences = log::differences(&pending.stage, packet);
            format!("RESTARTED skill:{} {differences}", pending.visual.skill.id)
        });
        pending.visual.end(dispatch, 6)?;
        Ok(P::Pass)
    }

    fn paired_end(&self, packet: &mut Packet) -> P {
        let Some(id) = integer(packet, "id").map(|id| id as u32) else {
            return P::Pass;
        };
        let mut session = self.session.lock().unwrap();
        if session.server_action == Some(id) {
            session.server_action = None;
        }
        if let Some((server_id, local_id)) = session.confirmed {
            if id == server_id {
                session.confirmed = None;
                packet.insert("id".into(), F::UInt32(local_id));
                return P::Modified;
            }
        }
        P::Pass
    }

    fn motion_fields(
        &self,
        name: &str,
        session: &mut Session,
        input: SkillId,
    ) -> Result<Option<Value>> {
        let template = self.library.template_id();
        if session.template != Some(template) {
            session.book = self.rules.for_template(template)?;
            session.template = Some(template);
        }
        let Some(book) = &session.book else {
            return Ok(None);
        };
        let Some(rule) = self.rules.skill(book, input.id) else {
            return Ok(None);
        };
        // These types need motion, targeting, or charge redirects from the server.
        if !matches!(
            rule["type"].as_str(),
            None | Some("charging" | "hold" | "holdInfinite")
        ) || truthy(&rule["forceClip"])
            || truthy(&rule["onlyTarget"])
            || truthy(&rule["onlyDefenceSuccess"])
            || truthy(&rule["setEndpointStage"])
            || truthy(&rule["sendEndpont"])
            || truthy(&rule["forceDelay"])
            || (truthy(&rule["onlyOutOfCombat"]) && self.library.in_combat())
            || (truthy(&rule["needWeapon"]) && !self.library.has_weapon())
            || timing::ids(&rule["category"]).any(|id| session.disabled_categories.contains(&id))
        {
            return Ok(None);
        }
        let mut abnormalities = self.model.me.abnormality_ids();
        abnormalities.retain(|id| self.model.me.abnormality(*id).is_some_and(|(_, ms)| ms > 0));
        abnormalities.sort_unstable();
        if (!rule["enableOnAbnormal"].is_null()
            && !matches_effect(&rule["enableOnAbnormal"], &abnormalities))
            || matches_effect(&rule["disableOnAbnormal"], &abnormalities)
            || rule["abnormals"].as_object().is_some_and(|entries| {
                abnormalities
                    .iter()
                    .any(|id| entries.contains_key(&id.to_string()))
            })
            || rule["abnormalChains"].as_object().is_some_and(|entries| {
                abnormalities
                    .iter()
                    .any(|id| entries.contains_key(&id.to_string()))
            })
        {
            return Ok(None);
        }
        let mut passives = session.passives.clone();
        passives.extend(
            self.model
                .glyphs
                .known()
                .into_iter()
                .filter_map(|(id, enabled)| enabled.then_some(id)),
        );
        passives.extend(
            self.model
                .inventory
                .equipment_passivities()
                .iter()
                .filter_map(|value| u32::try_from(value.as_u64()?).ok()),
        );
        let effects = Effects {
            rules: &self.rules.effects,
            abnormalities: &abnormalities,
            passives: &passives,
            talents: &self.model.talents.perks(),
            polishing: &session.polishing,
        };
        if effects.crowd_controlled(&rule) {
            return Ok(None);
        }
        let attack_speed = self.library.player_number("attackSpeed");
        let bonus = self.library.player_number("attackSpeedBonus");
        let divider = CLASS_SPEED.get(book.job as usize).copied().unwrap_or(100.0);
        let aspd = (attack_speed + bonus) / divider;
        let Some(motion) = effects.motion(name, book.job, input.id / 10000, aspd, &rule) else {
            return Ok(None);
        };
        if motion.stamina > 0.0 && self.library.stamina() < motion.stamina {
            return Ok(None);
        }
        let animation = if rule["length"].is_array() {
            &rule["inPlace"]["animSeq"][0]
        } else {
            &rule["inPlace"]["animSeq"]
        };
        Ok(Some(json!({
            "templateId": book.template,
            "stage": 0,
            "speed": motion.speed,
            "projectileSpeed": motion.animation_speed,
            "effectScale": motion.effect_scale,
            "moving": false,
            "target": 0,
            "animSeq": animation.as_array().cloned().unwrap_or_default()
        })))
    }

    fn predict(
        self: &Arc<Self>,
        name: &str,
        dispatch: &mut Dispatch,
        packet: &Packet,
    ) -> Result<()> {
        let input = match skill(packet) {
            Some(skill) if skill.kind == 1 && !skill.npc && skill.id != 0 => skill,
            _ => return Ok(()),
        };
        if (name == "C_PRESS_SKILL" && packet.get("press") != Some(&F::Bool(true)))
            || packet.get("continue") == Some(&F::Bool(true))
            || packet.get("moving") == Some(&F::Bool(true))
            || !self.active()
            || !self.library.alive()
            || self.model.me.mounted()
            || self.model.me.on_pegasus()
            || self.model.me.in_battleground()
            || self.model.me.in_civil_unrest()
        {
            self.note(|| format!("not played skill:{} (NGSP is off or it cannot be played now)", input.id));
            return Ok(());
        }
        let (Some(F::Vec3(location)), Some(F::Angle(heading))) =
            (packet.get("loc"), packet.get("w"))
        else {
            return Ok(());
        };
        let mut session = self.session.lock().unwrap();
        if session.server_action.is_some()
            || session.pending.is_some()
            || session
                .cooldowns
                .get(&input.id)
                .is_some_and(|end| *end > (self.clock)())
        {
            self.note(|| format!("not played skill:{} (another skill or its cooldown is running)", input.id));
            return Ok(());
        }
        let Some(mut stage) = self.motion_fields(name, &mut session, input)? else {
            self.note(|| format!("not played skill:{} (left to the server)", input.id));
            return Ok(());
        };
        let visual = Visual {
            id: FIRST_LOCAL_ID | session.next_id,
            game_id: self.library.game_id(),
            template: self.library.template_id(),
            skill: input,
            location: *location,
            heading: *heading,
        };
        session.next_id = session.next_id.wrapping_add(1) & !FIRST_LOCAL_ID;
        drop(session);
        if visual.game_id == 0
            || ![location.x, location.y, location.z, *heading]
                .into_iter()
                .all(f64::is_finite)
        {
            return Ok(());
        }
        stage
            .as_object_mut()
            .unwrap()
            .extend(visual.fields().as_object().unwrap().clone());
        stage["dest"] = json!(visual.location);

        let wait = self.timeout();
        self.note(|| {
            format!(
                "played skill:{} speed:{} attackSpeed:{} attackSpeedBonus:{} wait:{wait}",
                input.id,
                stage["speed"],
                self.library.player_number("attackSpeed"),
                self.library.player_number("attackSpeedBonus"),
            )
        });
        let actor = Arc::downgrade(self);
        let timer = self.runtime.clone().timer(
            &self.owner,
            wait,
            None,
            move |_, dispatch, _| {
                let Some(actor) = actor.upgrade() else {
                    return Ok(());
                };
                let mut session = actor.session.lock().unwrap();
                if session
                    .pending
                    .as_ref()
                    .is_none_or(|pending| pending.visual.id != visual.id)
                {
                    return Ok(());
                }
                session.pending = None;
                drop(session);
                actor.note(|| format!("NO ANSWER from the server in time skill:{}", visual.skill.id));
                visual.end(dispatch, 6)
            },
        )?;
        match toolbox_plugin::packet::send_ref(dispatch, STAGE.0, STAGE.1, &stage) {
            Ok(true) => {
                self.session.lock().unwrap().pending = Some(Pending {
                    visual,
                    timer,
                    stage,
                });
            }
            result => {
                self.runtime.clone().cancel_timer(timer);
                result?;
            }
        }
        Ok(())
    }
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
    ensure!(
        dispatch.major_patch_version() == 100,
        "NGSP requires patch 100"
    );
    let model = services
        .model
        .clone()
        .context("NGSP requires native game state")?;
    let library = (services.library)().context("NGSP requires Library")?;
    let ping = (services.ping)().context("NGSP requires Ping")?;
    let settings = services.settings.get("ngsp_100")?;
    let client = services.client.as_ref().map_or(0, |client| client.client_id);
    let replay = services.settings.number(&format!("macro-replay:{client}"));
    for feature in ["me.abnormalities", "inventory", "glyphs", "talents"] {
        model.initialize(dispatch, feature)?;
    }
    let ngsp = Arc::new(Ngsp {
        rules: Rules::load()?,
        session: Mutex::new(Session::default()),
        game: services.game.clone(),
        model,
        library,
        ping,
        settings,
        replay,
        log: log::Log::new(root.join("modules/ngsp_100/logs")),
        owner: owner.clone(),
        runtime: runtime.clone(),
        clock,
    });
    ngsp.install_hooks(runtime, dispatch, chat)?;
    let saved = ngsp.clone();
    let restored = ngsp;
    Ok(Port {
        owner: owner.clone(),
        settings: None,
        save: false,
        cleanup: None,
        poll: None,
        save_state: Some(Arc::new(move || {
            let s = saved.session.lock().unwrap();
            let cooldowns: serde_json::Map<String, Value> = s
                .cooldowns
                .iter()
                .map(|(k, v)| (k.to_string(), json!(v)))
                .collect();
            json!({
                "template": s.template,
                "passives": s.passives.iter().copied().collect::<Vec<_>>(),
                "disabled_categories": s.disabled_categories.iter().copied().collect::<Vec<_>>(),
                "polishing": s.polishing.iter().copied().collect::<Vec<_>>(),
                "zone_ok": s.zone_ok,
                "zone": s.zone,
                "cooldowns": cooldowns,
            })
        })),
        restore_state: Some(Arc::new(move |value| {
            let mut s = restored.session.lock().unwrap();
            s.template = value["template"].as_u64().map(|v| v as u32);
            if let Some(tpl) = s.template {
                s.book = restored.rules.for_template(tpl).ok().flatten();
            }
            if let Some(arr) = value["passives"].as_array() {
                s.passives = arr.iter().filter_map(|v| v.as_u64().map(|n| n as u32)).collect();
            }
            if let Some(arr) = value["disabled_categories"].as_array() {
                s.disabled_categories = arr.iter().filter_map(|v| v.as_u64().map(|n| n as u32)).collect();
            }
            if let Some(arr) = value["polishing"].as_array() {
                s.polishing = arr.iter().filter_map(|v| v.as_u64().map(|n| n as u32)).collect();
            }
            s.zone_ok = value["zone_ok"].as_bool().unwrap_or(false);
            s.zone = value["zone"].as_u64().map(|v| v as u32);
            if let Some(map) = value["cooldowns"].as_object() {
                s.cooldowns = map
                    .iter()
                    .filter_map(|(k, v)| Some((k.parse::<u32>().ok()?, v.as_u64()?)))
                    .collect();
            }
        })),
    })
}

impl Ngsp {
    fn install_hooks(
        self: &Arc<Self>,
        runtime: &mut Runtime,
        dispatch: &mut Dispatch,
        chat: Arc<Chat>,
    ) -> Result<()> {
        let owner = &self.owner;
        for (name, version) in [
            ("C_START_SKILL", 7),
            ("C_START_TARGETED_SKILL", 7),
            ("C_START_COMBO_INSTANT_SKILL", 6),
            ("C_START_INSTANCE_SKILL", 7),
            ("C_START_INSTANCE_SKILL_EX", 5),
            ("C_PRESS_SKILL", 4),
        ] {
            let ngsp = self.clone();
            let mut options = options(999_999.0, false);
            if matches!(name, "C_START_SKILL" | "C_PRESS_SKILL") {
                options.filter.fake = None;
            }
            runtime.hook_parsed_readonly(
                owner,
                dispatch,
                name,
                version,
                options,
                move |dispatch, packet, fake, _| {
                    let replay = |skill: SkillId| ngsp.replay.load(Ordering::Acquire) == replayed(name, skill.id);
                    if fake && !skill(packet).is_some_and(replay) {
                        return None;
                    }
                    if let Err(error) = ngsp.predict(name, dispatch, packet) {
                        ngsp.runtime.record_error(format!("NGSP {name}: {error:#}"));
                    }
                    None
                },
            )?;
        }
        for (name, version) in [STAGE, END] {
            let ngsp = self.clone();
            runtime.hook_parsed(
                owner,
                dispatch,
                name,
                version,
                options(999_999.0, true),
                move |dispatch, packet, _, _| {
                    if !integer(packet, "gameId").is_some_and(|id| ngsp.library.is_me(id)) {
                        return ngsp.npc_timing(packet, name);
                    }
                    if name == END.0 {
                        return ngsp.paired_end(packet);
                    }
                    ngsp.paired_stage(dispatch, packet).unwrap_or_else(|error| {
                        ngsp.runtime.record_error(format!("NGSP {name}: {error:#}"));
                        P::Pass
                    })
                },
            )?;
        }
        for (name, version) in [
            ("S_CANNOT_START_SKILL", 4),
            ("S_INSTANT_MOVE", 3),
            ("S_INSTANT_DASH", 3),
            ("S_CREATURE_LIFE", 3),
        ] {
            let ngsp = self.clone();
            runtime.hook_parsed_readonly(
                owner,
                dispatch,
                name,
                version,
                options(999_999.0, true),
                move |dispatch, packet, _, _| {
                    let rejected = if name == "S_CANNOT_START_SKILL" {
                        ngsp.session
                            .lock()
                            .unwrap()
                            .pending
                            .as_ref()
                            .is_some_and(|pending| {
                                skill(packet)
                                    .is_some_and(|received| received.id == pending.visual.skill.id)
                            })
                    } else {
                        integer(packet, "gameId").is_some_and(|id| ngsp.library.is_me(id))
                            && (name != "S_CREATURE_LIFE"
                                || packet.get("alive") == Some(&F::Bool(false)))
                    };
                    if rejected {
                        if let Err(error) = ngsp.clear_pending(dispatch, 6) {
                            ngsp.runtime.record_error(format!("NGSP {name}: {error:#}"));
                        }
                    }
                    None
                },
            )?;
        }
        let ngsp = self.clone();
        runtime.hook_parsed_readonly(
            owner,
            dispatch,
            "S_LOAD_TOPO",
            3,
            options(999_999.0, true),
            move |_, packet, _, _| {
                let zone = integer(packet, "zone").and_then(|id| u32::try_from(id).ok());
                ngsp.reset(false, zone != Some(118));
                ngsp.session.lock().unwrap().zone = zone;
                None
            },
        )?;
        for name in ["S_LOGIN", "S_RETURN_TO_LOBBY", "TTB_S_CHANGE_HERO"] {
            let ngsp = self.clone();
            runtime.hook_event(owner, dispatch, name, options(-10.0, true), move |_, _| {
                ngsp.reset(true, name == "S_LOGIN");
                None
            })?;
        }
        let ngsp = self.clone();
        let notices_chat = chat.clone();
        runtime.hook_event(
            owner,
            dispatch,
            "S_LOGIN",
            options(999_999.0, true),
            move |_, _| {
                ngsp.note_character();
                if let Err(error) = ngsp.start_notices(&notices_chat) {
                    ngsp.runtime
                        .record_error(format!("NGSP notifications: {error:#}"));
                }
                None
            },
        )?;
        self.install_cooldowns(runtime, dispatch)?;
        self.install_player_inputs(runtime, dispatch)?;
        let ngsp = self.clone();
        runtime.hook_parsed(
            owner,
            dispatch,
            "S_CREATURE_ROTATE",
            2,
            options(999_999.0, true),
            move |_, packet, _, _| {
                if !ngsp.active()
                    || !ngsp.flag("advancedNpcsAttacks")
                    || integer(packet, "gameId").is_some_and(|id| ngsp.library.is_me(id))
                {
                    return P::Pass;
                }
                let Some(F::UInt32(time)) = packet.get_mut("time") else {
                    return P::Pass;
                };
                let adjusted = time.saturating_sub(ngsp.latency() as u32);
                if adjusted == *time {
                    return P::Pass;
                }
                *time = adjusted;
                P::Modified
            },
        )?;
        let ngsp = self.clone();
        runtime.hook_parsed(
            owner,
            dispatch,
            "S_START_USER_PROJECTILE",
            9,
            options(999_999.0, true),
            move |_, packet, _, _| {
                let Some(game_id) = integer(packet, "gameId") else {
                    return P::Pass;
                };
                // Own projectile speed can affect when the client reports a hit.
                if ngsp.library.is_me(game_id)
                    || !ngsp.active()
                    || !ngsp.flag("advancedProjectiles")
                {
                    return P::Pass;
                }
                let (Some(F::Float(distance)), Some(F::Float(speed))) =
                    (packet.get("distance"), packet.get("speed"))
                else {
                    return P::Pass;
                };
                let Some(speed) = timing::projectile_speed(*distance, *speed, ngsp.latency())
                else {
                    return P::Pass;
                };
                packet.insert("speed".into(), F::Float(speed));
                P::Modified
            },
        )?;
        let ngsp = self.clone();
        runtime.register_command(owner, &["ngsp", "sp"], move |_, dispatch, args| {
            let enabled = match args.first().map(String::as_str) {
                None => !ngsp.flag("enabled"),
                Some("on") => true,
                Some("off") => false,
                Some("ping") => {
                    let (ping, jitter) = ngsp.ping.values();
                    let line = if ping.is_finite() {
                        format!("Ping {ping:.0} ms, jitter {:.0} ms.", jitter.max(0.0))
                    } else {
                        "Waiting for a ping sample.".into()
                    };
                    chat.message(dispatch, Some("NGSP"), &line)?;
                    return Ok(Value::Null);
                }
                Some("status") => {
                    let status = if ngsp.flag("enabled") { "ON" } else { "OFF" };
                    let line = format!("Skill prediction is {status}.");
                    chat.message(dispatch, Some("NGSP"), &line)?;
                    return Ok(Value::Null);
                }
                Some("debug") => {
                    let line = if ngsp.toggle_log(dispatch)? {
                        "Recording started. Type ngsp save and a name to save it."
                    } else {
                        "Recording stopped. You can still save it with ngsp save and a name."
                    };
                    chat.message(dispatch, Some("NGSP"), line)?;
                    return Ok(Value::Null);
                }
                Some("save") => {
                    let line = ngsp.save_log(&args[1..].join(" "));
                    chat.message(dispatch, Some("NGSP"), &line)?;
                    return Ok(Value::Null);
                }
                _ => {
                    chat.message(dispatch, Some("NGSP"), log::HELP)?;
                    return Ok(Value::Null);
                }
            };
            ngsp.settings.change("enabled", json!(enabled), true)?;
            if !enabled {
                ngsp.clear_pending(dispatch, 6)?;
            }
            chat.message(
                dispatch,
                Some("NGSP"),
                if enabled {
                    "Skill prediction enabled."
                } else {
                    "Skill prediction disabled."
                },
            )?;
            Ok(Value::Null)
        })?;
        let ngsp = self.clone();
        runtime.on(
            owner,
            "toolbox.before_unload.ngsp_100",
            false,
            move |_, dispatch, _| ngsp.clear_pending(dispatch, 6),
        )?;
        Ok(())
    }

    fn install_cooldowns(
        self: &Arc<Self>,
        runtime: &mut Runtime,
        dispatch: &mut Dispatch,
    ) -> Result<()> {
        for name in ["S_START_COOLTIME_SKILL", "S_DECREASE_COOLTIME_SKILL"] {
            let ngsp = self.clone();
            runtime.hook_parsed(
                &self.owner,
                dispatch,
                name,
                3,
                options(999_999.0, true),
                move |_, packet, _, _| {
                    let Some(input) = skill(packet) else {
                        return P::Pass;
                    };
                    let (duration, signed) = match packet.get("cooldown") {
                        Some(F::Int32(value)) => ((*value).max(0) as u32, true),
                        Some(F::UInt32(value)) => (*value, false),
                        _ => return P::Pass,
                    };
                    let now = (ngsp.clock)();
                    let mut session = ngsp.session.lock().unwrap();
                    session.cooldowns.retain(|_, until| *until > now);
                    if duration > 0 {
                        session
                            .cooldowns
                            .insert(input.id, now.saturating_add(u64::from(duration)));
                    } else {
                        session.cooldowns.remove(&input.id);
                    }
                    drop(session);
                    if !ngsp.active() || !ngsp.flag("advancedCooldowns") {
                        return P::Pass;
                    }
                    let visible = duration.saturating_sub(ngsp.latency() as u32);
                    if visible == duration {
                        return P::Pass;
                    }
                    packet.insert(
                        "cooldown".into(),
                        if signed {
                            F::Int32(visible as i32)
                        } else {
                            F::UInt32(visible)
                        },
                    );
                    P::Modified
                },
            )?;
        }
        Ok(())
    }

    fn install_player_inputs(
        self: &Arc<Self>,
        runtime: &mut Runtime,
        dispatch: &mut Dispatch,
    ) -> Result<()> {
        let owner = &self.owner;
        let ngsp = self.clone();
        runtime.hook_parsed_readonly(
            owner,
            dispatch,
            "S_SKILL_LIST",
            2,
            options(0.0, true),
            move |_, packet, _, _| {
                if let Some(F::Array(skills)) = packet.get("skills") {
                    ngsp.session.lock().unwrap().passives = skills
                        .iter()
                        .filter_map(F::as_object)
                        .filter(|entry| entry.get("active") == Some(&F::Bool(false)))
                        .filter_map(|entry| u32::try_from(integer(entry, "id")?).ok())
                        .collect();
                }
                None
            },
        )?;
        let ngsp = self.clone();
        runtime.hook_parsed_readonly(
            owner,
            dispatch,
            "S_SKILL_CATEGORY",
            3,
            options(0.0, true),
            move |_, packet, _, _| {
                if let Some(category) =
                    integer(packet, "category").and_then(|id| u32::try_from(id).ok())
                {
                    let mut session = ngsp.session.lock().unwrap();
                    if packet.get("enabled") == Some(&F::Bool(true)) {
                        session.disabled_categories.remove(&category);
                    } else {
                        session.disabled_categories.insert(category);
                    }
                }
                None
            },
        )?;
        let ngsp = self.clone();
        runtime.hook_parsed_readonly(
            owner,
            dispatch,
            "S_RP_SKILL_POLISHING_LIST",
            1,
            options(0.0, true),
            move |_, packet, _, _| {
                if let Some(F::Array(effects)) = packet.get("optionEffects") {
                    ngsp.session.lock().unwrap().polishing = effects
                        .iter()
                        .filter_map(F::as_object)
                        .filter(|entry| entry.get("active") == Some(&F::Bool(true)))
                        .filter_map(|entry| u32::try_from(integer(entry, "id")?).ok())
                        .collect();
                }
                None
            },
        )?;
        Ok(())
    }
}
