use crate::{DEFAULT_DISTANCE, ID};
use anyhow::Result;
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    path::Path,
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Arc, Mutex,
    },
};
use toolbox_plugin::{
    chat::Chat,
    ports::{Millis, Port, Services},
    runtime::{Owner, Runtime},
    settings::Settings,
    Dispatch, FieldValue, HookFilter, HookOptions, Name, SkillId, Vec3,
};

const SORC_JOB: i64 = 4;
const ICE_LANCES_SKILL_ID: u32 = 350_100;
const ICE_LANCES_PREFIX: u32 = 3_501;
const SPAM_INTERVAL_MS: u64 = 100;
const SPAM_MAX_ATTEMPTS: u32 = 8;

#[derive(Clone, Copy)]
struct Options {
    nova: bool,
    fireblast: bool,
    arcane: bool,
    hailstorm: bool,
    fusion: bool,
    distance: f64,
}

impl Options {
    fn from_value(data: &Value) -> Self {
        let distance = toolbox_plugin::js_number::number(&data["distance"]);
        Self {
            nova: toolbox_plugin::settings::truthy(&data["nova"]),
            fireblast: toolbox_plugin::settings::truthy(&data["fireblast"]),
            arcane: toolbox_plugin::settings::truthy(&data["arcane"]),
            hailstorm: toolbox_plugin::settings::truthy(&data["hailstorm"]),
            fusion: toolbox_plugin::settings::truthy(&data["fusion"]),
            distance: if distance.is_finite() && distance > 0.0 {
                distance
            } else {
                DEFAULT_DISTANCE
            },
        }
    }

    #[inline]
    fn matches_start_skill(self, group: u32) -> bool {
        match group {
            2 | 11 | 12 => true,
            4 | 33 => self.arcane,
            6 | 32 => self.fireblast,
            27 => self.hailstorm,
            30 => self.nova,
            36 => self.fusion,
            _ => false,
        }
    }

    #[inline]
    fn matches_instance_skill(self, group: u32) -> bool {
        match group {
            2 | 11 | 12 => true,
            33 => self.arcane,
            36 => self.fusion,
            _ => false,
        }
    }
}

struct State {
    options: Options,
    my_position: Option<Vec3>,
    my_angle: f64,
    boss_loc: Option<Vec3>,
    spam_timer: Option<u64>,
    spam_attempts: u32,
    destroyed: bool,
}

struct AutoIceLances {
    state: Mutex<State>,
    cid: AtomicU64,
    sorc_enab: AtomicBool,
    boss_id: AtomicU64,
    enabled: AtomicBool,
    last_settings_rev: AtomicU64,
    settings: Arc<Settings>,
    runtime: Runtime,
    owner: Owner,
    chat: Arc<Chat>,
    prefix: String,
}

#[inline]
fn is_sorc_template(template_id: i64) -> bool {
    template_id >= 10101 && (template_id - 10101) % 100 == SORC_JOB
}

impl AutoIceLances {
    fn sync_settings(&self) {
        let rev = self.settings.revision();
        if self.last_settings_rev.swap(rev, Ordering::AcqRel) == rev {
            return;
        }
        let data = self.settings.data_shared();
        self.enabled
            .store(toolbox_plugin::settings::truthy(&data["enabled"]), Ordering::Release);
        self.state.lock().unwrap().options = Options::from_value(&data);
    }

    fn stop_spam(&self) {
        let timer = {
            let mut state = self.state.lock().unwrap();
            state.spam_attempts = 0;
            state.spam_timer.take()
        };
        if let Some(id) = timer {
            self.runtime.clone().cancel_timer(id);
        }
    }

    fn on_login(&self, game_id: u64, template_id: i64) {
        self.stop_spam();
        self.cid.store(game_id, Ordering::Release);
        self.sorc_enab
            .store(is_sorc_template(template_id), Ordering::Release);
        self.boss_id.store(0, Ordering::Release);
        self.state.lock().unwrap().boss_loc = None;
    }

    fn update_my_loc(&self, loc: Vec3, w: f64) {
        let mut state = self.state.lock().unwrap();
        state.my_position = Some(loc);
        state.my_angle = w;
    }

    fn on_boss_gage(&self, id: u64, hunting_zone_id: u32, template_id: u32) {
        if hunting_zone_id != 0 && template_id != 0 && id != 0 {
            let prev = self.boss_id.load(Ordering::Acquire);
            if prev != id {
                self.boss_id.store(id, Ordering::Release);
            }
        }
    }

    fn on_despawn_npc(&self, game_id: u64) {
        if self.boss_id.load(Ordering::Acquire) == game_id && game_id != 0 {
            self.boss_id.store(0, Ordering::Release);
            self.state.lock().unwrap().boss_loc = None;
        }
    }

    fn cast_lances_once(&self, dispatch: &mut Dispatch, distance: f64, z_offset: f64) -> Result<()> {
        let (my_pos, my_angle, boss_loc) = {
            let state = self.state.lock().unwrap();
            if state.destroyed {
                return Ok(());
            }
            let Some(pos) = state.my_position else {
                return Ok(());
            };
            let boss = (self.boss_id.load(Ordering::Acquire) != 0)
                .then_some(state.boss_loc)
                .flatten();
            (pos, state.my_angle, boss)
        };
        let final_angle = if let Some(boss_loc) = boss_loc {
            (boss_loc.y - my_pos.y).atan2(boss_loc.x - my_pos.x)
        } else {
            my_angle
        };
        let dest = Vec3::new(
            final_angle.cos() * distance + my_pos.x,
            final_angle.sin() * distance + my_pos.y,
            my_pos.z + z_offset,
        );
        let fields = BTreeMap::from([
            (
                Name::from("skill"),
                FieldValue::SkillId(SkillId {
                    reserved: 0,
                    npc: false,
                    kind: 1,
                    hunting_zone_id: 0,
                    id: ICE_LANCES_SKILL_ID,
                    has_unk: false,
                }),
            ),
            (Name::from("w"), FieldValue::Angle(final_angle)),
            (Name::from("loc"), FieldValue::Vec3(my_pos)),
            (Name::from("dest"), FieldValue::Vec3(dest)),
            (Name::from("unk"), FieldValue::Bool(true)),
            (Name::from("moving"), FieldValue::Bool(false)),
            (Name::from("continue"), FieldValue::Bool(false)),
            (Name::from("target"), FieldValue::UInt64(0)),
            (Name::from("unk2"), FieldValue::Bool(false)),
        ]);
        dispatch.write_message(true, "C_START_SKILL", Some(7), &fields)?;
        Ok(())
    }

    fn start_lances_spam(
        self: &Arc<Self>,
        dispatch: &mut Dispatch,
        distance: f64,
        z_offset: f64,
    ) -> Result<()> {
        self.stop_spam();
        // Immediate first cast attempt.
        self.cast_lances_once(dispatch, distance, z_offset)?;

        let weak = Arc::downgrade(self);
        let timer = self.runtime.clone().timer(
            &self.owner,
            SPAM_INTERVAL_MS,
            Some(SPAM_INTERVAL_MS),
            move |_, dispatch, _| {
                let Some(this) = weak.upgrade() else {
                    return Ok(());
                };
                let stop_id = {
                    let mut state = this.state.lock().unwrap();
                    if state.destroyed {
                        state.spam_timer.take()
                    } else {
                        state.spam_attempts += 1;
                        if state.spam_attempts > SPAM_MAX_ATTEMPTS {
                            state.spam_attempts = 0;
                            state.spam_timer.take()
                        } else {
                            None
                        }
                    }
                };
                if let Some(id) = stop_id {
                    this.runtime.clone().cancel_timer(id);
                    return Ok(());
                }
                this.cast_lances_once(dispatch, distance, z_offset)
            },
        )?;
        let replaced = {
            let mut state = self.state.lock().unwrap();
            if state.destroyed {
                Some(timer)
            } else {
                state.spam_timer.replace(timer)
            }
        };
        if let Some(cancel) = replaced {
            self.runtime.clone().cancel_timer(cancel);
        }
        Ok(())
    }

    fn trigger_skill(
        self: &Arc<Self>,
        dispatch: &mut Dispatch,
        skill_id: u32,
        loc: Vec3,
        w: f64,
        instance: bool,
    ) -> Result<()> {
        if !self.sorc_enab.load(Ordering::Acquire) || !self.enabled.load(Ordering::Acquire) {
            return Ok(());
        }
        let group = skill_id / 10_000;
        let distance = {
            let mut state = self.state.lock().unwrap();
            let matched = if instance {
                state.options.matches_instance_skill(group)
            } else {
                state.options.matches_start_skill(group)
            };
            if !matched {
                return Ok(());
            }
            state.my_position = Some(loc);
            state.my_angle = w;
            state.options.distance
        };
        self.start_lances_spam(dispatch, distance, 0.0)
    }

    fn close(&self) {
        let timer = {
            let mut state = self.state.lock().unwrap();
            state.destroyed = true;
            state.spam_attempts = 0;
            state.spam_timer.take()
        };
        if let Some(id) = timer {
            self.runtime.clone().cancel_timer(id);
        }
    }
}

pub fn install(
    _root: &Path,
    runtime: &mut Runtime,
    owner: &Owner,
    dispatch: &mut Dispatch,
    chat: Arc<Chat>,
    _clock: Millis,
    services: &Services,
) -> Result<Port> {
    let settings = services.settings.get(ID)?;
    let initial_rev = settings.revision();
    let data = settings.data_shared();
    let initial_enabled = toolbox_plugin::settings::truthy(&data["enabled"]);
    let initial_options = Options::from_value(&data);

    // If loaded mid-session while already in game, seed character ID & class immediately.
    let (init_cid, init_sorc) = services
        .model
        .as_ref()
        .map(|model| {
            let me = model.me.snapshot();
            let cid = me["gameId"].as_u64().unwrap_or(0);
            let tpl = me["templateId"].as_i64().unwrap_or(0);
            (cid, is_sorc_template(tpl))
        })
        .unwrap_or((0, false));

    let this = Arc::new(AutoIceLances {
        state: Mutex::new(State {
            options: initial_options,
            my_position: None,
            my_angle: 0.0,
            boss_loc: None,
            spam_timer: None,
            spam_attempts: 0,
            destroyed: false,
        }),
        cid: AtomicU64::new(init_cid),
        sorc_enab: AtomicBool::new(init_sorc),
        boss_id: AtomicU64::new(0),
        enabled: AtomicBool::new(initial_enabled),
        last_settings_rev: AtomicU64::new(initial_rev),
        settings: settings.clone(),
        runtime: runtime.clone(),
        owner: owner.clone(),
        chat,
        prefix: services.label(ID, "Salchy Auto Ice Lances"),
    });

    // S_LOGIN v14: detect Sorcerer class and reset boss tracking.
    let weak = Arc::downgrade(&this);
    runtime.hook_parsed_readonly(
        owner,
        dispatch,
        "S_LOGIN",
        14,
        HookOptions::default(),
        move |_, event, _, _| {
            if let Some(this) = weak.upgrade() {
                let gid = event.get("gameId").and_then(FieldValue::as_u64).unwrap_or(0);
                let tpl = event
                    .get("templateId")
                    .and_then(FieldValue::as_u64)
                    .unwrap_or(0) as i64;
                this.on_login(gid, tpl);
            }
            None
        },
    )?;

    // Self-position packets: zero-allocation flat reads of loc and w.
    for (name, version) in [
        ("S_SPAWN_ME", 3),
        ("C_NOTIFY_LOCATION_IN_DASH", 4),
        ("C_NOTIFY_LOCATION_IN_ACTION", 4),
        ("C_PLAYER_LOCATION", 5),
    ] {
        let layout = dispatch.flat_layout(name, Some(version)).ok().flatten();
        let f_loc = layout.as_ref().and_then(|l| l.field("loc"));
        let f_w = layout.as_ref().and_then(|l| l.field("w"));
        let weak = Arc::downgrade(&this);
        runtime.hook_lazy_readonly(
            owner,
            dispatch,
            name,
            version,
            HookOptions::default(),
            move |dispatch, view, _, _| {
                let Some(this) = weak.upgrade() else {
                    return None;
                };
                if let (Some(f_loc), Some(f_w), Some(reader)) = (f_loc, f_w, view.flat()) {
                    if let (Some(loc), Some(w)) = (reader.read_vec3(f_loc), reader.read_f64(f_w)) {
                        this.update_my_loc(loc, w);
                        return None;
                    }
                }
                if let Ok(event) = view.parsed(dispatch) {
                    if let Some(FieldValue::Vec3(loc) | FieldValue::Vec3fa(loc)) = event.get("loc")
                    {
                        let w = match event.get("w") {
                            Some(FieldValue::Angle(v) | FieldValue::Double(v)) => *v,
                            _ => 0.0,
                        };
                        this.update_my_loc(*loc, w);
                    }
                }
                None
            },
        )?;
    }

    // S_BOSS_GAGE_INFO (*): track active boss ID with zero-allocation flat read.
    let gage_ver = dispatch.latest_version("S_BOSS_GAGE_INFO")?;
    let gage_layout = dispatch
        .flat_layout("S_BOSS_GAGE_INFO", Some(gage_ver))
        .ok()
        .flatten();
    let f_gage_id = gage_layout.as_ref().and_then(|l| l.field("id"));
    let f_gage_hz = gage_layout.as_ref().and_then(|l| l.field("huntingZoneId"));
    let f_gage_tpl = gage_layout.as_ref().and_then(|l| l.field("templateId"));
    let weak = Arc::downgrade(&this);
    runtime.hook_lazy_readonly(
        owner,
        dispatch,
        "S_BOSS_GAGE_INFO",
        gage_ver,
        HookOptions::default(),
        move |dispatch, view, _, _| {
            let Some(this) = weak.upgrade() else {
                return None;
            };
            if let (Some(f_id), Some(f_hz), Some(f_tpl), Some(reader)) =
                (f_gage_id, f_gage_hz, f_gage_tpl, view.flat())
            {
                if let (Some(id), Some(hz), Some(tpl)) = (
                    reader.read_u64(f_id),
                    reader.read_u32(f_hz),
                    reader.read_u32(f_tpl),
                ) {
                    this.on_boss_gage(id, hz, tpl);
                    return None;
                }
            }
            if let Ok(event) = view.parsed(dispatch) {
                let id = event.get("id").and_then(FieldValue::as_u64).unwrap_or(0);
                let hz = event
                    .get("huntingZoneId")
                    .and_then(FieldValue::as_u64)
                    .unwrap_or(0) as u32;
                let tpl = event
                    .get("templateId")
                    .and_then(FieldValue::as_u64)
                    .unwrap_or(0) as u32;
                this.on_boss_gage(id, hz, tpl);
            }
            None
        },
    )?;

    // S_ACTION_STAGE (*): early-stop spam on own Ice Lances (3501xx) and update boss position.
    let stage_ver = dispatch.latest_version("S_ACTION_STAGE")?;
    let stage_layout = dispatch
        .flat_layout("S_ACTION_STAGE", Some(stage_ver))
        .ok()
        .flatten();
    let f_stage_gid = stage_layout.as_ref().and_then(|l| l.field("gameId"));
    let f_stage_skill = stage_layout.as_ref().and_then(|l| l.field("skill"));
    let f_stage_loc = stage_layout.as_ref().and_then(|l| l.field("loc"));
    let weak = Arc::downgrade(&this);
    runtime.hook_lazy_readonly(
        owner,
        dispatch,
        "S_ACTION_STAGE",
        stage_ver,
        HookOptions::default(),
        move |dispatch, view, _, _| {
            let Some(this) = weak.upgrade() else {
                return None;
            };
            let cid = this.cid.load(Ordering::Acquire);
            let boss = this.boss_id.load(Ordering::Acquire);
            if cid == 0 && boss == 0 {
                return None;
            }
            if let (Some(f_gid), Some(f_skill), Some(f_loc), Some(reader)) =
                (f_stage_gid, f_stage_skill, f_stage_loc, view.flat())
            {
                let gid = reader.read_u64(f_gid).unwrap_or(0);
                if gid == cid && cid != 0 {
                    if let Some(skill) = reader.read_skill(f_skill) {
                        if skill.id / 100 == ICE_LANCES_PREFIX {
                            this.stop_spam();
                        }
                    }
                }
                if boss != 0 && gid == boss {
                    if let Some(loc) = reader.read_vec3(f_loc) {
                        this.state.lock().unwrap().boss_loc = Some(loc);
                    }
                }
                return None;
            }
            if let Ok(event) = view.parsed(dispatch) {
                let gid = event.get("gameId").and_then(FieldValue::as_u64).unwrap_or(0);
                if gid == cid && cid != 0 {
                    if let Some(FieldValue::SkillId(s) | FieldValue::SkillId32(s)) =
                        event.get("skill")
                    {
                        if s.id / 100 == ICE_LANCES_PREFIX {
                            this.stop_spam();
                        }
                    }
                }
                if boss != 0 && gid == boss {
                    if let Some(FieldValue::Vec3(loc) | FieldValue::Vec3fa(loc)) = event.get("loc")
                    {
                        this.state.lock().unwrap().boss_loc = Some(*loc);
                    }
                }
            }
            None
        },
    )?;

    // S_NPC_LOCATION (*) and S_INSTANT_MOVE (*): track boss movement & teleports.
    for name in ["S_NPC_LOCATION", "S_INSTANT_MOVE"] {
        let ver = dispatch.latest_version(name)?;
        let layout = dispatch.flat_layout(name, Some(ver)).ok().flatten();
        let f_gid = layout.as_ref().and_then(|l| l.field("gameId"));
        let f_loc = layout.as_ref().and_then(|l| l.field("loc"));
        let weak = Arc::downgrade(&this);
        runtime.hook_lazy_readonly(
            owner,
            dispatch,
            name,
            ver,
            HookOptions::default(),
            move |dispatch, view, _, _| {
                let Some(this) = weak.upgrade() else {
                    return None;
                };
                let boss = this.boss_id.load(Ordering::Acquire);
                if boss == 0 {
                    return None;
                }
                if let (Some(f_gid), Some(f_loc), Some(reader)) = (f_gid, f_loc, view.flat()) {
                    if reader.read_u64(f_gid) == Some(boss) {
                        if let Some(loc) = reader.read_vec3(f_loc) {
                            this.state.lock().unwrap().boss_loc = Some(loc);
                        }
                    }
                    return None;
                }
                if let Ok(event) = view.parsed(dispatch) {
                    if event.get("gameId").and_then(FieldValue::as_u64) == Some(boss) {
                        if let Some(FieldValue::Vec3(loc) | FieldValue::Vec3fa(loc)) =
                            event.get("loc")
                        {
                            this.state.lock().unwrap().boss_loc = Some(*loc);
                        }
                    }
                }
                None
            },
        )?;
    }

    // S_DESPAWN_NPC (*): clear tracked boss when it despawns.
    let despawn_ver = dispatch.latest_version("S_DESPAWN_NPC")?;
    let despawn_layout = dispatch
        .flat_layout("S_DESPAWN_NPC", Some(despawn_ver))
        .ok()
        .flatten();
    let f_despawn_gid = despawn_layout.as_ref().and_then(|l| l.field("gameId"));
    let weak = Arc::downgrade(&this);
    runtime.hook_lazy_readonly(
        owner,
        dispatch,
        "S_DESPAWN_NPC",
        despawn_ver,
        HookOptions::default(),
        move |dispatch, view, _, _| {
            let Some(this) = weak.upgrade() else {
                return None;
            };
            let boss = this.boss_id.load(Ordering::Acquire);
            if boss == 0 {
                return None;
            }
            if let (Some(f_gid), Some(reader)) = (f_despawn_gid, view.flat()) {
                if reader.read_u64(f_gid) == Some(boss) {
                    this.on_despawn_npc(boss);
                }
                return None;
            }
            if let Ok(event) = view.parsed(dispatch) {
                if event.get("gameId").and_then(FieldValue::as_u64) == Some(boss) {
                    this.on_despawn_npc(boss);
                }
            }
            None
        },
    )?;

    let trigger_opts = HookOptions {
        order: f64::NEG_INFINITY,
        filter: HookFilter {
            fake: None,
            ..Default::default()
        },
        once: false,
    };

    // C_START_SKILL v7 & C_START_INSTANCE_SKILL v7: trigger Ice Lances spam on matching Sorcerer skills.
    for (name, instance) in [("C_START_SKILL", false), ("C_START_INSTANCE_SKILL", true)] {
        let layout = dispatch.flat_layout(name, Some(7)).ok().flatten();
        let f_skill = layout.as_ref().and_then(|l| l.field("skill"));
        let f_loc = layout.as_ref().and_then(|l| l.field("loc"));
        let f_w = layout.as_ref().and_then(|l| l.field("w"));
        let weak = Arc::downgrade(&this);
        runtime.hook_lazy_readonly(
            owner,
            dispatch,
            name,
            7,
            trigger_opts,
            move |dispatch, view, _, _| {
                let Some(this) = weak.upgrade() else {
                    return None;
                };
                if !this.sorc_enab.load(Ordering::Acquire)
                    || !this.enabled.load(Ordering::Acquire)
                {
                    return None;
                }
                if let (Some(f_skill), Some(f_loc), Some(f_w), Some(reader)) =
                    (f_skill, f_loc, f_w, view.flat())
                {
                    if let (Some(skill), Some(loc), Some(w)) = (
                        reader.read_skill(f_skill),
                        reader.read_vec3(f_loc),
                        reader.read_f64(f_w),
                    ) {
                        if let Err(error) =
                            this.trigger_skill(dispatch, skill.id, loc, w, instance)
                        {
                            this.runtime
                                .record_error(format!("auto-ice-lances: {error:#}"));
                        }
                        return None;
                    }
                }
                if let Ok(event) = view.parsed(dispatch) {
                    let skill_id = match event.get("skill") {
                        Some(FieldValue::SkillId(s) | FieldValue::SkillId32(s)) => s.id,
                        _ => return None,
                    };
                    let loc = match event.get("loc") {
                        Some(FieldValue::Vec3(v) | FieldValue::Vec3fa(v)) => *v,
                        _ => return None,
                    };
                    let w = match event.get("w") {
                        Some(FieldValue::Angle(v) | FieldValue::Double(v)) => *v,
                        _ => 0.0,
                    };
                    if let Err(error) = this.trigger_skill(dispatch, skill_id, loc, w, instance) {
                        this.runtime
                            .record_error(format!("auto-ice-lances: {error:#}"));
                    }
                }
                None
            },
        )?;
    }

    // `/8 al`: toggle enabled; `/8 alui`: open settings window.
    let weak = Arc::downgrade(&this);
    runtime.register_command(owner, &["al"], move |_, dispatch, _| {
        if let Some(this) = weak.upgrade() {
            let next = this.settings.toggle("enabled", true)?;
            this.enabled.store(next, Ordering::Release);
            this.last_settings_rev
                .store(this.settings.revision(), Ordering::Release);
            if !next {
                this.stop_spam();
            }
            this.chat.message(
                dispatch,
                Some(&this.prefix),
                &format!(
                    "Salchy's sorc auto lance is now {}abled.",
                    if next { "en" } else { "dis" }
                ),
            )?;
        }
        Ok(Value::Null)
    })?;

    let bank = services.settings.clone();
    runtime.register_command(owner, &["alui"], move |_, _, _| {
        if bank.has_windows() {
            toolbox_plugin::mod_windows::request(&*bank, ID, 0);
        }
        Ok(Value::Null)
    })?;

    let cleanup = this.clone();
    let polled = this.clone();
    let saved = this.clone();
    let restored = this;
    Ok(Port {
        owner: owner.clone(),
        settings: Some(settings),
        save: true,
        cleanup: Some(Arc::new(move || cleanup.close())),
        poll: Some(Arc::new(move |_| {
            polled.sync_settings();
            Ok(())
        })),
        save_state: Some(Arc::new(move || {
            let state = saved.state.lock().unwrap();
            json!({
                "cid": saved.cid.load(Ordering::Acquire),
                "sorc_enab": saved.sorc_enab.load(Ordering::Acquire),
                "boss_id": saved.boss_id.load(Ordering::Acquire),
                "my_position": state.my_position,
                "my_angle": state.my_angle,
                "boss_loc": state.boss_loc,
            })
        })),
        restore_state: Some(Arc::new(move |value| {
            restored
                .cid
                .store(value["cid"].as_u64().unwrap_or(0), Ordering::Release);
            restored.sorc_enab.store(
                value["sorc_enab"].as_bool().unwrap_or(false),
                Ordering::Release,
            );
            restored
                .boss_id
                .store(value["boss_id"].as_u64().unwrap_or(0), Ordering::Release);
            let mut state = restored.state.lock().unwrap();
            state.my_position = serde_json::from_value(value["my_position"].clone()).ok();
            state.my_angle = value["my_angle"].as_f64().unwrap_or(0.0);
            state.boss_loc = serde_json::from_value(value["boss_loc"].clone()).ok();
        })),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicU64;
    use toolbox_core::{PaddingTable, ProtocolCatalog};
    use toolbox_native::{
        chat::Chat as NativeChat,
        game::GameState as NativeGameState,
        plugins::host,
        ports::{Services as NativeServices, Shared},
        runtime::{Runtime as NativeRuntime, Scope},
        settings::Bank,
    };

    struct Harness {
        _root: tempfile::TempDir,
        runtime: NativeRuntime,
        dispatch: toolbox_core::Dispatch,
        bank: Arc<Bank>,
        port: Port,
        now: Arc<AtomicU64>,
    }

    impl Harness {
        fn new(cfg: Value) -> Self {
            let root = tempfile::tempdir().unwrap();
            let dir = root.path().join("modules/auto-ice-lances");
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(
                dir.join("config.json"),
                json!({"version": 1, "data": cfg}).to_string(),
            )
            .unwrap();
            let data_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../release/data");
            let catalog = Arc::new(ProtocolCatalog::load(&data_dir, "pc", 100).unwrap());
            let mut dispatch = toolbox_core::Dispatch::new(
                catalog,
                Arc::new(PaddingTable::default()),
                376012,
                100,
                2,
                "pc",
                false,
            );
            let mut runtime = NativeRuntime::default();
            let now = Arc::new(AtomicU64::new(1_000_000));
            let clock_ref = now.clone();
            let clock: Millis = Arc::new(move || clock_ref.load(Ordering::Acquire));
            runtime.set_clock(clock.clone());

            let bank = Bank::new(root.path());
            let cmd_settings = bank.get("command").unwrap();
            let chat = NativeChat::install(&mut runtime, &mut dispatch, cmd_settings, "eme", "live").unwrap();
            let gs_owner = runtime.load("tera-game-state", Scope::Network(1)).unwrap();
            let game = NativeGameState::install(
                &mut runtime,
                &gs_owner,
                &mut dispatch,
                Arc::new(std::time::Instant::now),
            )
            .unwrap();

            let owner = runtime.load(ID, Scope::Network(1)).unwrap();
            let native_services = NativeServices {
                shared: Arc::new(Shared::default()),
                wake: Default::default(),
                ping: Default::default(),
                tcp_stats: Default::default(),
                library: Default::default(),
                publisher: "eme".into(),
                game,
                model: None,
                client: None,
                settings: bank.clone(),
                random: Arc::new(|| 0.0),
                labels: Default::default(),
                reloadable: Default::default(),
                lancer_blocks_predicted: Default::default(),
                ping_cache: Default::default(),
            };
            let offered = host::services(ID, &native_services);
            let mut plugin_runtime = host::runtime(&runtime);
            let port = install(
                root.path(),
                &mut plugin_runtime,
                &owner,
                &mut dispatch,
                chat,
                clock,
                &offered,
            )
            .unwrap();

            let mut h = Self {
                _root: root,
                runtime,
                dispatch,
                bank,
                port,
                now,
            };
            // templateId 10105 => (10105 - 10101) % 100 == 4 (Sorcerer)
            h.send_packet("S_LOGIN", 14, json!({"gameId": 55u64, "templateId": 10105}));
            h.send_packet("S_SPAWN_ME", 3, json!({"gameId": 55u64, "loc": {"x": 0.0, "y": 0.0, "z": 10.0}, "w": 0.0, "alive": true}));
            h.advance(2_100);
            h.dispatch.emitted_packets.clear();
            h
        }

        fn send_packet(&mut self, name: &str, version: u32, data: Value) {
            let fields = toolbox_plugin::host::packet::event(&mut self.dispatch, name, version, &data).unwrap();
            let bytes = self.dispatch.write_packet_bytes(name, Some(version), &fields).unwrap();
            self.dispatch.handle(bytes, name.starts_with("S_"), false).unwrap();
            let now = self.now.load(Ordering::Acquire);
            self.runtime.advance(&mut self.dispatch, now).unwrap();
        }

        fn advance(&mut self, ms: u64) {
            let now = self.now.fetch_add(ms, Ordering::AcqRel) + ms;
            self.runtime.advance(&mut self.dispatch, now).unwrap();
        }

        fn cast_lances(&mut self) -> Vec<(u32, f64, Vec3, Vec3)> {
            let code = self.dispatch.opcode_for_name("C_START_SKILL").unwrap();
            let raw: Vec<Vec<u8>> = self
                .dispatch
                .emitted_packets
                .iter()
                .filter(|p| p.opcode == code)
                .map(|p| p.data.clone())
                .collect();
            raw.into_iter()
                .map(|bytes| {
                    let pkt = self.dispatch.parse_packet("C_START_SKILL", Some(7), &bytes).unwrap();
                    let skill = match pkt.get("skill") {
                        Some(FieldValue::SkillId(s)) => s.id,
                        _ => 0,
                    };
                    let w = match pkt.get("w") {
                        Some(FieldValue::Angle(v)) => *v,
                        _ => 0.0,
                    };
                    let loc = match pkt.get("loc") {
                        Some(FieldValue::Vec3(v)) => *v,
                        _ => Vec3::new(0.0, 0.0, 0.0),
                    };
                    let dest = match pkt.get("dest") {
                        Some(FieldValue::Vec3(v)) => *v,
                        _ => Vec3::new(0.0, 0.0, 0.0),
                    };
                    (skill, w, loc, dest)
                })
                .collect()
        }
    }

    impl Drop for Harness {
        fn drop(&mut self) {
            if let Some(cleanup) = &self.port.cleanup {
                cleanup();
            }
        }
    }

    #[test]
    fn aims_at_tracked_boss_retries_8_times_and_stops_early_on_3501xx() {
        let mut h = Harness::new(crate::defaults());
        // Track boss at (0, 500) -> atan2(500, 0) = +PI/2.
        h.send_packet(
            "S_BOSS_GAGE_INFO",
            3,
            json!({"id": 999u64, "huntingZoneId": 700, "templateId": 1000}),
        );
        h.send_packet(
            "S_NPC_LOCATION",
            3,
            json!({"gameId": 999u64, "loc": {"x": 0.0, "y": 500.0, "z": 10.0}, "w": 0.0}),
        );

        // Casting Fireblast (group 6) triggers immediate cast aimed north (+PI/2) at distance 1000.
        h.send_packet(
            "C_START_SKILL",
            7,
            json!({"skill": {"id": 60100, "type": 1}, "loc": {"x": 0.0, "y": 0.0, "z": 10.0}, "w": 0.0}),
        );
        let casts = h.cast_lances();
        assert_eq!(casts.len(), 1);
        assert_eq!(casts[0].0, 350_100);
        assert!((casts[0].1 - std::f64::consts::FRAC_PI_2).abs() < 0.01);
        assert!(casts[0].3.x.abs() < 1.0 && (casts[0].3.y - 1000.0).abs() < 1.0);

        // Two 100ms interval ticks -> 2 more casts (total 3).
        h.advance(100);
        h.advance(100);
        assert_eq!(h.cast_lances().len(), 3);

        // S_ACTION_STAGE with own Ice Lances (3501xx) stops the retry timer immediately.
        h.send_packet(
            "S_ACTION_STAGE",
            9,
            json!({"gameId": 55u64, "skill": {"id": 350_100, "type": 1}, "loc": {"x": 0.0, "y": 0.0, "z": 10.0}, "w": 0.0}),
        );
        for _ in 0..10 {
            h.advance(100);
        }
        assert_eq!(h.cast_lances().len(), 3);

        // Despawn boss -> falls back to player facing angle, and completes full 1 + 8 = 9 attempts.
        h.dispatch.emitted_packets.clear();
        h.send_packet("S_DESPAWN_NPC", 3, json!({"gameId": 999u64}));
        h.send_packet(
            "C_START_INSTANCE_SKILL",
            7,
            json!({"skill": {"id": 360_600, "type": 1}, "loc": {"x": 10.0, "y": 20.0, "z": 30.0}, "w": 0.0}),
        );
        for _ in 0..12 {
            h.advance(100);
        }
        let casts = h.cast_lances();
        assert_eq!(casts.len(), 9);
        assert!((casts[0].3.x - 1010.0).abs() < 1.0 && (casts[0].3.y - 20.0).abs() < 1.0);
    }

    #[test]
    fn respects_skill_toggles_non_sorc_gate_and_commands() {
        let mut cfg = crate::defaults();
        cfg["fireblast"] = json!(false);
        let mut h = Harness::new(cfg);

        // Fireblast disabled -> no cast.
        h.send_packet(
            "C_START_SKILL",
            7,
            json!({"skill": {"id": 60100, "type": 1}, "loc": {"x": 0.0, "y": 0.0, "z": 0.0}, "w": 0.0}),
        );
        assert!(h.cast_lances().is_empty());

        // Group 2/11/12 always triggers regardless of toggles.
        h.send_packet(
            "C_START_SKILL",
            7,
            json!({"skill": {"id": 21020, "type": 1}, "loc": {"x": 0.0, "y": 0.0, "z": 0.0}, "w": 0.0}),
        );
        assert_eq!(h.cast_lances().len(), 1);

        // `/8 al` disables and stops spam.
        h.runtime.execute(&mut h.dispatch, &["al".into()]).unwrap();
        assert_eq!(h.bank.get(ID).unwrap().data()["enabled"], json!(false));
        h.advance(1_000);
        assert_eq!(h.cast_lances().len(), 1);

        // `/8 alui` requests the settings window when GUI listener is attached.
        h.bank.on_window_request(Arc::new(|| {}));
        h.runtime.execute(&mut h.dispatch, &["alui".into()]).unwrap();
        assert_eq!(h.bank.take_window_request().as_deref(), Some("auto-ice-lances@0"));

        // Non-sorcerer login (warrior templateId 10101 => job 0) disables triggers.
        h.runtime.execute(&mut h.dispatch, &["al".into()]).unwrap();
        h.send_packet("S_LOGIN", 14, json!({"gameId": 56u64, "templateId": 10101}));
        h.send_packet(
            "C_START_SKILL",
            7,
            json!({"skill": {"id": 21020, "type": 1}, "loc": {"x": 0.0, "y": 0.0, "z": 0.0}, "w": 0.0}),
        );
        assert_eq!(h.cast_lances().len(), 1);
    }
}
