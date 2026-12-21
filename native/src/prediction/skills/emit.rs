use super::{
    evaluate::{id, n, truth, Evaluate, Speed},
    metadata::{Arrow, TypedAnimStep},
};
use crate::{library::Packets, prediction::effects::AppliedEffects};
use anyhow::{Context, Result};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use toolbox_core::{Dispatch, FieldValue as F, SkillId, Vec3};
fn vector(value: &Value) -> Vec3 {
    if truth(value) {
        Vec3 {
            x: n(value.get("x")),
            y: n(value.get("y")),
            z: n(value.get("z")),
        }
    } else {
        Vec3 {
            x: 0.,
            y: 0.,
            z: 0.,
        }
    }
}
fn vvalue(value: Vec3) -> Value {
    json!({"x":value.x,"y":value.y,"z":value.z})
}
fn skill(id: u32) -> F {
    F::SkillId(SkillId {
        npc: false,
        kind: 1,
        hunting_zone_id: 0,
        id,
        has_unk: false,
        reserved: 0,
    })
}
impl Evaluate<'_> {
    pub fn value(&self, skill: u32, key: &str) -> Option<Value> {
        self.tables.field_value(skill, key)
    }
    pub fn abnormalities_start(&self, skill: u32) -> Value {
        self.value(skill, "abnormalityApply")
            .filter(truth)
            .unwrap_or_else(|| json!([]))
    }
    pub fn abnormalities_end(&self, skill: u32, on_stage: bool) -> Value {
        self.tables
            .nested_field_value(
                skill,
                "abnormalityConsume",
                if on_stage { "stage" } else { "end" },
            )
            .filter(truth)
            .unwrap_or_else(|| json!([]))
    }
    pub fn is_chain(&self, from: u32, to: u32) -> bool {
        if self.job() == 9 {
            let current_categories = self
                .tables
                .typed(from)
                .map(|typed| typed.categories.clone())
                .unwrap_or_default();
            return self
                .tables
                .typed(to)
                .is_some_and(|typed| typed.asura_chain(&current_categories).is_some());
        }
        self.tables
            .typed(from)
            .is_some_and(|typed| typed.chain(to / 10000).is_some())
    }
    pub fn charge_skill(&self, skill: u32, stage: usize) -> Option<u32> {
        self.tables.typed(skill).and_then(|typed| {
            typed
                .charge_stages
                .get(stage)
                .and_then(|entry| entry.skill_u64)
        })
    }
    pub fn direction_modifier(&self, skill: u32, direction: usize) -> f64 {
        self.tables
            .typed(skill)
            .and_then(|typed| typed.direction_modifier.get(direction).copied())
            .unwrap_or(0.)
    }
    pub fn destination(
        &self,
        skill: u32,
        stage: usize,
        effects: &Value,
        location: Vec3,
        heading: f64,
    ) -> Result<Vec3> {
        self.destination_dist(skill, stage, n(effects.get("dist")), location, heading)
    }
    fn destination_dist(
        &self,
        skill: u32,
        stage: usize,
        dist_mod: f64,
        location: Vec3,
        heading: f64,
    ) -> Result<Vec3> {
        let typed = self
            .tables
            .typed(skill)
            .context("Unknown action destination metadata")?;
        let mode = typed.use_dest.get(stage).copied().unwrap_or(f64::NAN);
        if mode == 1. {
            return Ok(location);
        }
        if mode == 2. {
            if let Some(endpoint) = self.instance_endpoint0(skill) {
                return Ok(endpoint);
            }
        }
        let distance = typed.distance.get(stage).copied().unwrap_or(0.);
        if distance == 0. || mode == 0. {
            return Ok(Vec3 {
                x: 0.,
                y: 0.,
                z: 0.,
            });
        }
        let direction = typed.direction_modifier.get(stage).copied().unwrap_or(0.);
        let distance = distance * dist_mod;
        Ok(Vec3 {
            x: location.x + (heading + direction).cos() * distance,
            y: location.y + (heading + direction).sin() * distance,
            z: location.z,
        })
    }
    /// The source mutates the effects object for Archer Wind Walk. The caller
    /// must publish it back when this is a continuation of the current action.
    pub fn animation_sequence(
        &self,
        skill: u32,
        stage: usize,
        effects: &mut Value,
    ) -> Result<Vec<F>> {
        let _typed = self
            .tables
            .typed(skill)
            .context("Unknown animation sequence metadata")?;
        let wind_walk = if self.frame.patch >= 114 {
            [340101, 340102].contains(&skill)
        } else {
            skill == 340100
        };
        if self.job() == 5 && wind_walk {
            effects["dist"] = json!(0);
        }
        self.animation_sequence_ro(skill, stage, effects)
    }
    fn animation_sequence_ro(
        &self,
        skill: u32,
        stage: usize,
        effects: &Value,
    ) -> Result<Vec<F>> {
        let typed = self
            .tables
            .typed(skill)
            .context("Unknown animation sequence metadata")?;
        let hold = typed.hold_if_not_moving && !self.c_start_skill_moving();
        let distance = n(effects.get("dist"));
        if distance == 1. && !hold {
            return Ok(vec![]);
        }
        let Some(raw) = typed
            .anim_seq
            .get(stage)
            .filter(|values| !values.is_empty())
        else {
            return Ok(vec![]);
        };
        let scale = distance * if hold { 0. } else { 1. };
        Ok(raw
            .iter()
            .map(|step| {
                F::Object(BTreeMap::from([
                    ("duration".into(), F::Int32(step.duration)),
                    ("xyRate".into(), F::Float(step.xy_rate)),
                    ("zRate".into(), F::Float(step.z_rate)),
                    ("distance".into(), F::Float((step.distance * scale) as f32)),
                ]))
            })
            .collect())
    }
    pub fn send_stage(
        &self,
        dispatch: &mut Dispatch,
        packets: &Packets,
        skill_id: u32,
        continuation: bool,
        stage: Option<u32>,
        publish_effects: impl FnOnce(Value) -> Result<()>,
    ) -> Result<()> {
        let base_json = continuation.then(|| self.frame.action.effects_value());
        self.send_stage_typed(dispatch, packets, skill_id, continuation, stage, |effects| {
            let value = match base_json {
                Some(existing) if existing.is_object() => {
                    let mut owned = existing.clone();
                    let wind_walk = self.job() == 5
                        && if self.frame.patch >= 114 {
                            [340101, 340102].contains(&skill_id)
                        } else {
                            skill_id == 340100
                        };
                    if wind_walk {
                        owned["dist"] = json!(0);
                    }
                    owned
                }
                _ => effects.to_value(),
            };
            publish_effects(value)
        })
    }
    pub fn send_stage_typed(
        &self,
        dispatch: &mut Dispatch,
        packets: &Packets,
        skill_id: u32,
        continuation: bool,
        stage: Option<u32>,
        publish_effects: impl FnOnce(AppliedEffects) -> Result<()>,
    ) -> Result<()> {
        let (stage, speed, action_id, mut effects): (u32, Speed, u32, AppliedEffects) =
            if continuation {
                (
                    self.frame
                        .action
                        .stage_num()
                        .unwrap_or(0)
                        .checked_add(1)
                        .context("Action stage exhausted")?,
                    self.frame.action.speed_typed()?,
                    self.frame.action.stage_id(),
                    self.frame.action.effects_typed(),
                )
            } else {
                (
                    stage.unwrap_or(0),
                    self.speed(skill_id)?,
                    self.tables.next_counter()? as u32,
                    self.effects.applied_typed(skill_id)?,
                )
            };
        let mut effect_scale = effects.effect_scale;
        if self.job() == 7 && [25, 27, 33, 34].contains(&(skill_id / 10000)) {
            for polishing in 16084501..=16084560 {
                if self.effects.polishing_active(polishing) {
                    effect_scale += f64::from(polishing % 16084500) / 100.;
                }
            }
        }
        let heading = if stage != 0 {
            self.frame.position.w()
        } else {
            self.start_w()
        };
        let location = if stage != 0 {
            self.frame.position.loc()
        } else {
            self.start_loc().unwrap_or_else(|| self.frame.position.loc())
        };
        let destination =
            self.destination_dist(skill_id, stage as usize, effects.dist, location, heading)?;
        let typed = self
            .tables
            .typed(skill_id)
            .context("Unknown animation sequence metadata")?;
        let wind_walk = self.job() == 5
            && if self.frame.patch >= 114 {
                [340101, 340102].contains(&skill_id)
            } else {
                skill_id == 340100
            };
        if wind_walk {
            effects.dist = 0.;
        }
        if continuation {
            publish_effects(effects)?;
        }
        let hold = typed.hold_if_not_moving && !self.c_start_skill_moving();
        let distance_mod = effects.dist;
        let (anim_steps, anim_scale): (&[TypedAnimStep], f64) = if distance_mod == 1. && !hold {
            (&[], 1.)
        } else if let Some(raw) = typed
            .anim_seq
            .get(stage as usize)
            .filter(|values| !values.is_empty())
        {
            (raw, distance_mod * if hold { 0. } else { 1. })
        } else {
            (&[], 1.)
        };
        let game_id = self.player_game_id();
        let template_id = self.player_template_id();
        let skill_field = skill(skill_id);
        let version = packets.get("S_ACTION_STAGE", None)?;
        if let Some(opcode) = dispatch.opcode_for_name("S_ACTION_STAGE") {
            let (_, definition) = dispatch.get_compiled_definition("S_ACTION_STAGE", Some(version))?;
            if let Some(raw) = definition.write_flat_with_rows(
                opcode,
                |name, _| {
                    Ok(match name {
                        "gameId" => Some(F::UInt64(game_id)),
                        "loc" => Some(F::Vec3(location)),
                        "w" => Some(F::Angle(heading)),
                        "templateId" => Some(F::Int32(template_id)),
                        "skill" => Some(skill_field.clone()),
                        "stage" => Some(F::Int32(stage as i32)),
                        "speed" => Some(F::Float(speed.stage as f32)),
                        "projectileSpeed" => Some(F::Float(speed.projectile as f32)),
                        "id" => Some(F::UInt32(action_id)),
                        "effectScale" => Some(F::Float(effect_scale as f32)),
                        "moving" => Some(F::Bool(false)),
                        "dest" => Some(F::Vec3(destination)),
                        "target" => Some(F::UInt64(0)),
                        _ => None,
                    })
                },
                |name| if name == "animSeq" { anim_steps.len() } else { 0 },
                |arr_name, idx, sub_name, _| {
                    if arr_name != "animSeq" {
                        return Ok(None);
                    }
                    let step = &anim_steps[idx];
                    Ok(match sub_name {
                        "duration" => Some(F::Int32(step.duration)),
                        "xyRate" => Some(F::Float(step.xy_rate)),
                        "zRate" => Some(F::Float(step.z_rate)),
                        "distance" => Some(F::Float((step.distance * anim_scale) as f32)),
                        _ => None,
                    })
                },
            )? {
                dispatch.write_raw_packet(false, raw)?;
                return Ok(());
            }
        }
        let sequence: Vec<F> = anim_steps
            .iter()
            .map(|step| {
                F::Object(BTreeMap::from([
                    ("duration".into(), F::Int32(step.duration)),
                    ("xyRate".into(), F::Float(step.xy_rate)),
                    ("zRate".into(), F::Float(step.z_rate)),
                    ("distance".into(), F::Float((step.distance * anim_scale) as f32)),
                ]))
            })
            .collect();
        let event = BTreeMap::from([
            ("gameId".into(), F::UInt64(game_id)),
            ("loc".into(), F::Vec3(location)),
            ("w".into(), F::Angle(heading)),
            ("templateId".into(), F::Int32(template_id)),
            ("skill".into(), skill_field),
            ("stage".into(), F::Int32(stage as i32)),
            ("speed".into(), F::Float(speed.stage as f32)),
            ("projectileSpeed".into(), F::Float(speed.projectile as f32)),
            ("id".into(), F::UInt32(action_id)),
            ("effectScale".into(), F::Float(effect_scale as f32)),
            ("moving".into(), F::Bool(false)),
            ("dest".into(), F::Vec3(destination)),
            ("target".into(), F::UInt64(0)),
            ("animSeq".into(), F::Array(sequence)),
        ]);
        dispatch.write_message(false, "S_ACTION_STAGE", Some(version), &event)?;
        Ok(())
    }
    pub fn send_end(
        &self,
        dispatch: &mut Dispatch,
        packets: &Packets,
        skill_id: u32,
        kind: i32,
        location: Option<Vec3>,
        use_location: bool,
    ) -> Result<()> {
        let current = self.frame.position.loc();
        let heading = self.frame.position.w();
        let game_id = self.player_game_id();
        let template_id = self.player_template_id();
        let skill_field = if let Some(raw) = self
            .frame
            .action
            .stage_skill_raw()
            .filter(|s| s.id == skill_id)
        {
            F::SkillId(raw)
        } else {
            let stage_skill = &self.stage()["skill"];
            if stage_skill.is_object() && id(&stage_skill["id"]) == skill_id {
                let kind = stage_skill
                    .get("type")
                    .or_else(|| stage_skill.get("kind"))
                    .and_then(Value::as_u64)
                    .map(|v| (v as u8) & 0xf)
                    .unwrap_or(1);
                let npc = truth(stage_skill.get("npc").unwrap_or(&Value::Null));
                let hunting_zone_id = if npc && kind == 1 {
                    stage_skill
                        .get("huntingZoneId")
                        .or_else(|| stage_skill.get("hunting_zone_id"))
                        .and_then(Value::as_u64)
                        .map(|v| (v as u16) & 0xfff)
                        .unwrap_or(0)
                } else {
                    0
                };
                let reserved = stage_skill
                    .get("reserved")
                    .and_then(Value::as_u64)
                    .map(|v| (v as u32) & 0x7fff_ffff)
                    .unwrap_or(0);
                F::SkillId(SkillId {
                    npc,
                    kind,
                    hunting_zone_id,
                    id: skill_id,
                    has_unk: false,
                    reserved,
                })
            } else {
                skill(skill_id)
            }
        };
        let action_id = self.frame.action.stage_id();
        send_end_raw(
            dispatch,
            packets,
            game_id,
            template_id,
            current,
            heading,
            skill_field,
            kind,
            action_id,
            location,
            use_location,
        )
    }
    pub fn send_arrow(
        &self,
        dispatch: &mut Dispatch,
        packets: &Packets,
        skill_id: u32,
        by_grant: bool,
    ) -> Result<bool> {
        if by_grant {
            return Ok(false);
        }
        let Some(sub) = self.tables.typed(skill_id).and_then(|t| t.arrow_chain) else {
            return Ok(false);
        };
        if !self.in_action() {
            return Ok(false);
        }
        let target = (skill_id / 10000) * 10000 + (skill_id / 100 % 100) * 100 + sub;
        self.tables.set_arrow(
            target,
            Arrow {
                skill: skill_id,
                until: self
                    .now
                    .checked_add(200)
                    .context("Skill arrow deadline overflow")?,
            },
        );
        let version = packets.get("S_CONNECT_SKILL_ARROW", None)?;
        let event = crate::packet::event(
            dispatch,
            "S_CONNECT_SKILL_ARROW",
            version,
            &json!({"templateId":self.player_template_id(),"unk1":0,"skill":target,"unk2":1}),
        )?;
        dispatch.write_message(false, "S_CONNECT_SKILL_ARROW", Some(version), &event)?;
        Ok(true)
    }
    pub fn send_arrow_asura(
        &self,
        dispatch: &mut Dispatch,
        packets: &Packets,
        skill_id: u32,
        by_grant: bool,
        original_skill_id: u32,
        plan: &super::resolve::Plan,
    ) -> Result<bool> {
        if by_grant {
            return Ok(false);
        }
        if plan.has("abn") && !plan.has("chain") {
            return Ok(false);
        }
        if self
            .tables
            .typed(original_skill_id)
            .and_then(|t| t.arrow_chain)
            .is_none()
        {
            return Ok(false);
        }
        if !self.in_action() {
            return Ok(false);
        }
        let target = plan.skill.unwrap_or(skill_id);
        self.tables.set_arrow(
            target,
            Arrow {
                skill: skill_id,
                until: self
                    .now
                    .checked_add(200)
                    .context("Skill arrow deadline overflow")?,
            },
        );
        let version = packets.get("S_CONNECT_SKILL_ARROW", None)?;
        let event = crate::packet::event(
            dispatch,
            "S_CONNECT_SKILL_ARROW",
            version,
            &json!({"templateId":self.player_template_id(),"unk1":0,"skill":target,"unk2":1}),
        )?;
        dispatch.write_message(false, "S_CONNECT_SKILL_ARROW", Some(version), &event)?;
        Ok(true)
    }
    pub fn destination_value(
        &self,
        skill: u32,
        stage: usize,
        effects: &Value,
        location: &Value,
        heading: f64,
    ) -> Result<Value> {
        Ok(vvalue(self.destination(
            skill,
            stage,
            effects,
            vector(location),
            heading,
        )?))
    }
}
#[allow(clippy::too_many_arguments)]
pub fn send_end_direct(
    dispatch: &mut Dispatch,
    packets: &Packets,
    game_id: u64,
    template_id: i32,
    current: Vec3,
    heading: f64,
    stage_skill_raw: Option<SkillId>,
    stage_id: u32,
    skill_id: u32,
    kind: i32,
    location: Option<Vec3>,
    use_location: bool,
) -> Result<()> {
    let skill_field = match stage_skill_raw.filter(|s| s.id == skill_id) {
        Some(raw) => F::SkillId(raw),
        None => skill(skill_id),
    };
    send_end_raw(
        dispatch,
        packets,
        game_id,
        template_id,
        current,
        heading,
        skill_field,
        kind,
        stage_id,
        location,
        use_location,
    )
}
#[allow(clippy::too_many_arguments)]
fn send_end_raw(
    dispatch: &mut Dispatch,
    packets: &Packets,
    game_id: u64,
    template_id: i32,
    current: Vec3,
    heading: f64,
    skill_field: F,
    kind: i32,
    action_id: u32,
    location: Option<Vec3>,
    use_location: bool,
) -> Result<()> {
    let end_version = packets.get("S_ACTION_END", None)?;
    let mut sent_end = false;
    if let Some(end_opcode) = dispatch.opcode_for_name("S_ACTION_END") {
        let (_, end_def) = dispatch.get_compiled_definition("S_ACTION_END", Some(end_version))?;
        if let Some(raw) = end_def.write_flat_with(
            end_opcode,
            |name, _| {
                Ok(match name {
                    "gameId" => Some(F::UInt64(game_id)),
                    "loc" => Some(F::Vec3(current)),
                    "w" => Some(F::Angle(heading)),
                    "templateId" => Some(F::Int32(template_id)),
                    "skill" => Some(skill_field.clone()),
                    "type" => Some(F::Int32(kind)),
                    "id" => Some(F::UInt32(action_id)),
                    _ => None,
                })
            },
            |_| None,
        )? {
            dispatch.write_raw_packet(false, raw)?;
            sent_end = true;
        }
    }
    if !sent_end {
        let event = BTreeMap::from([
            ("gameId".into(), F::UInt64(game_id)),
            ("loc".into(), F::Vec3(current)),
            ("w".into(), F::Angle(heading)),
            ("templateId".into(), F::Int32(template_id)),
            ("skill".into(), skill_field),
            ("type".into(), F::Int32(kind)),
            ("id".into(), F::UInt32(action_id)),
        ]);
        dispatch.write_message(false, "S_ACTION_END", Some(end_version), &event)?;
    }
    if use_location {
        let move_loc = location.unwrap_or(current);
        let move_version = packets.get("S_INSTANT_MOVE", None)?;
        let mut sent_move = false;
        if let Some(move_opcode) = dispatch.opcode_for_name("S_INSTANT_MOVE") {
            let (_, move_def) =
                dispatch.get_compiled_definition("S_INSTANT_MOVE", Some(move_version))?;
            if let Some(raw) = move_def.write_flat_with(
                move_opcode,
                |name, _| {
                    Ok(match name {
                        "gameId" => Some(F::UInt64(game_id)),
                        "loc" => Some(F::Vec3(move_loc)),
                        "w" => Some(F::Angle(heading)),
                        _ => None,
                    })
                },
                |_| None,
            )? {
                dispatch.write_raw_packet(false, raw)?;
                sent_move = true;
            }
        }
        if !sent_move {
            let event = BTreeMap::from([
                ("gameId".into(), F::UInt64(game_id)),
                ("loc".into(), F::Vec3(move_loc)),
                ("w".into(), F::Angle(heading)),
            ]);
            dispatch.write_message(false, "S_INSTANT_MOVE", Some(move_version), &event)?;
        }
    }
    Ok(())
}
