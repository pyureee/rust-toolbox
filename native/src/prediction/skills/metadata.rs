use crate::compact_attributes::{Atoms, Cell, CellValue, Pool};
use anyhow::{ensure, Context, Result};
use indexmap::IndexMap;
use serde_json::{json, Value};
use std::{
    collections::{HashMap, HashSet},
    sync::{
        atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering},
        Arc, RwLock,
    },
};
#[derive(Clone, Debug)]
pub struct Arrow {
    pub skill: u32,
    pub until: u64,
}
#[derive(Clone, Copy, Debug)]
pub struct TypedCancels {
    pub pending_start: f64,
    pub pending_end: f64,
    pub front: f64,
    pub rear_start: f64,
    pub rear_end: f64,
}
impl TypedCancels {
    pub const EMPTY: Self = Self {
        pending_start: -1.0,
        pending_end: -1.0,
        front: -1.0,
        rear_start: -1.0,
        rear_end: -1.0,
    };
    #[inline]
    pub fn pending(self, elapsed: f64) -> bool {
        self.pending_start != -1.0
            && !(elapsed < self.pending_start)
            && !(self.pending_end != -1.0 && elapsed > self.pending_end)
    }
    #[inline]
    pub fn front_ready(self, elapsed: f64) -> bool {
        self.front != -1.0 && !(elapsed < self.front)
    }
    #[inline]
    pub fn rear(self, elapsed: f64) -> bool {
        self.rear_start != -1.0
            && !(elapsed < self.rear_start)
            && !(self.rear_end != -1.0 && elapsed > self.rear_end)
    }
}
#[derive(Clone, Copy, Debug)]
pub struct TypedChargeStage {
    pub duration: f64,
    pub skill_num_id: Option<u32>,
    pub skill_u64: Option<u32>,
}
#[derive(Clone, Copy, Debug)]
pub struct TypedAnimStep {
    pub duration: i32,
    pub xy_rate: f32,
    pub z_rate: f32,
    pub distance: f64,
}
#[derive(Clone, Copy, Debug)]
pub struct TypedAbnormApply {
    pub id: u32,
    pub delay: f64,
    pub fixed: bool,
    pub forced: bool,
    pub duration: Option<f64>,
    pub required_passivity: Option<u32>,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TypedAsuraChain {
    pub cat: Box<[u32]>,
    pub skill: u32,
}
#[derive(Clone, Copy, Debug)]
pub struct TypedAbnormConsume {
    pub id: u32,
    pub delay: f64,
    pub fixed: bool,
    pub forced: bool,
    pub no_timer: bool,
}
#[derive(Clone, Debug)]
pub enum TypedChainEntry {
    List(Box<[Option<u32>]>),
    NotArray,
}
#[derive(Clone, Debug)]
pub enum TypedEffectSource {
    Abnormal(u32),
    Passivity(Box<str>),
    SkillPolishing(Box<str>),
    Talent { key: Box<str>, level: Option<f64> },
}
#[derive(Clone, Debug)]
pub enum TypedEffectMod {
    AbnormSpeed(f64),
    PassiveSpeed(f64),
    ChargeSpeed(f64),
    Stamina(f64),
    Noct(f64),
    MoreLockonTargets(f64),
    DistModifier(f64),
    AttackSpeed(f64),
    Reset,
    Transform { id: u32, raw: Value },
    EffectScale { value: f64, raw: Value },
}
#[derive(Clone, Debug)]
pub struct TypedEffectRule {
    pub source: TypedEffectSource,
    pub requires_abnormality: Option<std::result::Result<Box<[u32]>, ()>>,
    pub require_block: bool,
    pub modifiers: Box<[TypedEffectMod]>,
}
#[derive(Clone, Debug, Default)]
pub struct TypedSkillEffects {
    pub rules: Box<[TypedEffectRule]>,
    pub accounted_abnormals: Box<[u32]>,
    pub has_non_canonical_accounted: bool,
}
#[derive(Clone, Debug)]
pub struct TypedSkill {
    pub type_id: u32,
    pub type_id_num: f64,
    pub type_id_raw: f64,
    pub pending_type_num: f64,
    pub base_id_num: f64,
    pub has_categories_array: bool,
    pub categories: Box<[u32]>,
    pub keep_moving_charge: bool,
    pub kept_moving_charge: bool,
    pub is_normal: bool,
    pub is_moving_charge: bool,
    pub is_moving_skill: bool,
    pub is_notimeline: bool,
    pub is_dash: bool,
    pub is_nocasting: bool,
    pub is_connect: bool,
    pub is_drain: bool,
    pub is_catch_back: bool,
    pub is_short_tel: bool,
    pub is_catch_back_or_short_tel: bool,
    pub is_moving_defence: bool,
    pub is_moving_speed_kind: bool,
    pub fixed_speed: bool,
    pub lockon: bool,
    pub no_need_weapon: bool,
    pub only_after_defence_success: bool,
    pub should_not_use_length: bool,
    pub hold_if_not_moving: bool,
    pub can_cast_during_block: bool,
    pub time_rate: f64,
    pub resource_st: f64,
    pub cooldown_max_stack: f64,
    pub cooldown_cooltime: Option<f64>,
    pub cooldown_base: Option<f64>,
    pub cooldown_delay: f64,
    pub apply_cooldown: Box<[(u32, u32)]>,
    pub last_hit: Option<f64>,
    pub arrow_chain: Option<u32>,
    pub connect_next_skill: Option<u32>,
    pub over_charge_connect_skill: Option<u32>,
    pub next_skill: Option<u32>,
    pub dash_redirect: Option<u32>,
    pub dash_redirect_fail: Option<u32>,
    pub cancels: TypedCancels,
    pub stage_count: usize,
    pub scalar_anim_length: Option<f64>,
    pub anim_length_number: f64,
    pub anim_lengths: Box<[f64]>,
    pub charge_stages: Box<[TypedChargeStage]>,
    pub targeting: Box<[f64]>,
    pub use_dest: Box<[f64]>,
    pub distance: Box<[f64]>,
    pub direction_modifier: Box<[f64]>,
    pub anim_seq: Box<[Box<[TypedAnimStep]>]>,
    pub abnormality_apply: Box<[TypedAbnormApply]>,
    pub abnormality_consume_stage: Box<[TypedAbnormConsume]>,
    pub abnormality_consume_end: Box<[TypedAbnormConsume]>,
    pub abnormality_redirect: Box<[(u32, u32)]>,
    pub abnormality_redirect_to_me: Box<[Value]>,
    pub abnormality_redirect_to_me_ids: Box<[u32]>,
    pub chains: Box<[(u32, TypedChainEntry)]>,
    pub asura_chains: Box<[TypedAsuraChain]>,
    pub connect_skills: Box<[((u32, u32), u32)]>,
    pub applied_effects: TypedSkillEffects,
}
fn to_js_i32(number: f64) -> i32 {
    if number.is_finite() {
        number.trunc().rem_euclid(4294967296.) as u32 as i32
    } else {
        0
    }
}
#[derive(Clone, Copy)]
enum SkillField<'a> {
    Json(&'a Value),
    Packed(Cell, &'a Atoms),
    Missing,
}
impl<'a> SkillField<'a> {
    fn get(self, name: &str) -> Self {
        match self {
            Self::Json(v) => v.get(name).map(Self::Json),
            Self::Packed(c, a) => c.field(a, name).map(|v| Self::Packed(v, a)),
            Self::Missing => None,
        }
        .unwrap_or(Self::Missing)
    }
    fn index(self, i: usize) -> Self {
        match self {
            Self::Json(v) => v.as_array().and_then(|arr| arr.get(i)).map(Self::Json),
            Self::Packed(c, a) => match c.view(a) {
                CellValue::Array { start, len } if i < len => {
                    Some(Self::Packed(a.array_cells[start + i], a))
                }
                _ => None,
            },
            Self::Missing => None,
        }
        .unwrap_or(Self::Missing)
    }
    fn is_array(self) -> bool {
        match self {
            Self::Json(v) => v.is_array(),
            Self::Packed(c, a) => matches!(c.view(a), CellValue::Array { .. }),
            Self::Missing => false,
        }
    }
    fn text(self) -> Option<&'a str> {
        match self {
            Self::Json(v) => v.as_str(),
            Self::Packed(c, a) => match c.view(a) {
                CellValue::Text(id) => Some(a.texts.get(id)),
                _ => None,
            },
            _ => None,
        }
    }
    fn truth(self) -> bool {
        match self {
            Self::Json(v) => crate::settings::truthy(v),
            Self::Packed(c, _) => c.truthy(),
            Self::Missing => false,
        }
    }
    fn numeric(self) -> Option<f64> {
        match self {
            Self::Json(v) => v.as_f64(),
            Self::Packed(c, a) => match c.view(a) {
                CellValue::UInt(n) => Some(n as f64),
                CellValue::Int(n) => Some(n as f64),
                CellValue::Float(n) => Some(n),
                _ => None,
            },
            _ => None,
        }
    }
    fn unsigned(self) -> Option<u64> {
        match self {
            Self::Json(v) => v.as_u64(),
            Self::Packed(c, a) => match c.view(a) {
                CellValue::UInt(n) => Some(n),
                CellValue::Int(n) => n.try_into().ok(),
                _ => None,
            },
            _ => None,
        }
    }
    fn num_id(self) -> Option<u32> {
        let n = self.numeric()?;
        (n.is_finite() && n.fract() == 0.0 && n >= 0.0 && n <= u32::MAX as f64)
            .then_some(n as u32)
    }
    fn id(self) -> u32 {
        self.number() as u32
    }
    fn host_id(self) -> u32 {
        let v = match self.get("id") {
            Self::Missing => self,
            other => other,
        };
        v.unsigned()
            .map(|id| id as u32)
            .or_else(|| v.numeric().map(|id| id as u32))
            .unwrap_or(0)
    }
    fn host_number(self) -> f64 {
        if self.nullish() {
            f64::NAN
        } else {
            self.number()
        }
    }
    fn default_number(self, key: &str, default: f64) -> f64 {
        match self.get(key) {
            Self::Missing => default,
            other => other.number(),
        }
    }
    fn nullish(self) -> bool {
        match self {
            Self::Json(v) => v.is_null(),
            Self::Packed(c, _) => c == Cell::NULL,
            Self::Missing => true,
        }
    }
    fn number(self) -> f64 {
        match self {
            Self::Missing => f64::NAN,
            Self::Json(v) => crate::js_number::number(v),
            Self::Packed(c, a) => match c.view(a) {
                CellValue::Null => 0.0,
                CellValue::Bool(b) => u8::from(b) as f64,
                CellValue::Text(id) => crate::js_number::number_string(a.texts.get(id)),
                CellValue::Array { start, len: 1 } => {
                    let inner = Self::Packed(a.array_cells[start], a);
                    match a.array_cells[start].view(a) {
                        CellValue::Bool(_) => f64::NAN,
                        _ => inner.number(),
                    }
                }
                CellValue::Array { len: 0, .. } => 0.0,
                _ => self.numeric().unwrap_or(f64::NAN),
            },
        }
    }
    fn to_value(self) -> Value {
        match self {
            Self::Json(v) => v.clone(),
            Self::Packed(c, a) => c.materialize(a),
            Self::Missing => Value::Null,
        }
    }
    fn array<T>(self, mut convert: impl FnMut(Self) -> Option<T>) -> Option<Box<[T]>> {
        match self {
            Self::Json(v) => Some(
                v.as_array()?
                    .iter()
                    .filter_map(|x| convert(Self::Json(x)))
                    .collect(),
            ),
            Self::Packed(c, a) => {
                let CellValue::Array { start, len } = c.view(a) else {
                    return None;
                };
                Some(
                    a.array_cells[start..start + len]
                        .iter()
                        .filter_map(|&x| convert(Self::Packed(x, a)))
                        .collect(),
                )
            }
            Self::Missing => None,
        }
    }
    fn visit_object(self, mut f: impl FnMut(&'a str, Self)) {
        match self {
            Self::Json(v) => {
                if let Some(map) = v.as_object() {
                    for (k, val) in map {
                        f(k.as_str(), Self::Json(val));
                    }
                }
            }
            Self::Packed(c, a) => {
                if let CellValue::Object { start, len } = c.view(a) {
                    let (keys, vals) = a.obj_slice(start, len);
                    for (&k, &val) in keys.iter().zip(vals.iter()) {
                        f(a.names.get(k), Self::Packed(val, a));
                    }
                }
            }
            Self::Missing => {}
        }
    }
}
impl TypedSkill {
    pub fn from_value(v: &Value) -> Self {
        Self::read(SkillField::Json(v))
    }
    pub fn from_cell(pool: &Pool, cell: Cell) -> Self {
        let atoms = pool.0.lock().unwrap();
        Self::read(SkillField::Packed(cell, &atoms))
    }
    #[inline]
    pub fn chain(&self, base: u32) -> Option<&TypedChainEntry> {
        let idx = self.chains.binary_search_by_key(&base, |&(k, _)| k).ok()?;
        Some(&self.chains[idx].1)
    }
    #[inline]
    pub fn asura_chain(&self, current_categories: &[u32]) -> Option<u32> {
        self.asura_chains
            .iter()
            .find(|entry| entry.cat.iter().all(|c| current_categories.contains(c)))
            .map(|entry| entry.skill)
    }
    #[inline]
    pub fn connect_skill(&self, base: u32, sub: u32) -> Option<u32> {
        let idx = self
            .connect_skills
            .binary_search_by_key(&(base, sub), |&(k, _)| k)
            .ok()?;
        Some(self.connect_skills[idx].1)
    }
    fn read(v: SkillField<'_>) -> Self {
        let kind = v.get("type").text().unwrap_or("");
        let is_moving_charge = kind == "movingCharge";
        let categories_field = v.get("categories");
        let has_categories_array = categories_field.is_array();
        let categories = categories_field
            .array(|x| x.numeric().map(|n| n as u32))
            .unwrap_or_default();
        let anim = v.get("animLength");
        let anim_length_number = anim.number();
        let mut any_nested_anim = false;
        let (stage_count, scalar_anim_length, anim_lengths) =
            match anim.array(|x| {
                if x.is_array() {
                    any_nested_anim = true;
                }
                Some(x.number())
            }) {
                Some(values) => (values.len(), None, values),
                None => (0, Some(anim_length_number), Box::default()),
            };
        let charge_stages = if is_moving_charge || any_nested_anim {
            anim.array(|stage| {
                let first = stage.index(0);
                let second = stage.index(1);
                Some(TypedChargeStage {
                    duration: first.number(),
                    skill_num_id: second.num_id(),
                    skill_u64: second.unsigned().map(|id| id as u32),
                })
            })
            .unwrap_or_default()
        } else {
            Box::default()
        };
        let targeting = v
            .get("targeting")
            .array(|x| Some(x.number()))
            .unwrap_or_default();
        let use_dest = v
            .get("useDest")
            .array(|x| Some(x.numeric().unwrap_or(f64::NAN)))
            .unwrap_or_default();
        let distance = v
            .get("distance")
            .array(|x| Some(if x.truth() { x.number() } else { 0.0 }))
            .unwrap_or_default();
        let direction_modifier = v
            .get("directionModifier")
            .array(|x| Some(if x.truth() { x.number() } else { 0.0 }))
            .unwrap_or_default();
        let anim_seq = v
            .get("animSeq")
            .array(|stage| {
                Some(
                    stage
                        .array(|step| {
                            Some(TypedAnimStep {
                                duration: to_js_i32(step.get("duration").number()),
                                xy_rate: step.get("xyRate").number() as f32,
                                z_rate: step.get("zRate").number() as f32,
                                distance: step.get("distance").number(),
                            })
                        })
                        .unwrap_or_default(),
                )
            })
            .unwrap_or_default();
        let arrow = v.get("arrowChain");
        let arrow_chain = (!arrow.nullish()).then(|| arrow.number() as u32);
        let type_id_field = v.get("typeId");
        let type_id_num = type_id_field.numeric().unwrap_or(f64::NAN);
        let type_id_raw = type_id_field.number();
        let type_id = type_id_field.unsigned().map(|n| n as u32).unwrap_or_else(|| {
            if type_id_raw.is_finite() {
                type_id_raw as u32
            } else {
                0
            }
        });
        let cancels_field = v.get("cancels");
        let cancels = TypedCancels {
            pending_start: cancels_field.default_number("pendingStartTime", -1.0),
            pending_end: cancels_field.default_number("pendingEndTime", -1.0),
            front: cancels_field.default_number("front", -1.0),
            rear_start: cancels_field.default_number("rearStartTime", -1.0),
            rear_end: cancels_field.default_number("rearEndTime", -1.0),
        };
        let abnormality_apply = v
            .get("abnormalityApply")
            .array(|effect| {
                let dur = effect.get("duration");
                let req_pass = effect.get("requiredPassivity");
                Some(TypedAbnormApply {
                    id: effect.get("id").host_id(),
                    delay: effect.get("delay").host_number(),
                    fixed: effect.get("fixed").truth(),
                    forced: effect.get("forced").truth(),
                    duration: dur.truth().then(|| dur.host_number()),
                    required_passivity: req_pass.num_id().filter(|&id| id != 0),
                })
            })
            .unwrap_or_default();
        let consume_field = v.get("abnormalityConsume");
        let parse_consume = |effect: SkillField<'_>| {
            Some(TypedAbnormConsume {
                id: effect.get("id").host_id(),
                delay: effect.get("delay").host_number(),
                fixed: effect.get("fixed").truth(),
                forced: effect.get("forced").truth(),
                no_timer: effect.get("noTimer").truth(),
            })
        };
        let abnormality_consume_stage = consume_field
            .get("stage")
            .array(parse_consume)
            .unwrap_or_default();
        let abnormality_consume_end = consume_field
            .get("end")
            .array(parse_consume)
            .unwrap_or_default();
        let cooldown_field = v.get("cooldown");
        let cooltime_field = cooldown_field.get("cooltime");
        let global_field = cooldown_field.get("global");
        let cooldown_cooltime = cooltime_field.truth().then(|| cooltime_field.host_number());
        let cooldown_base = (!cooltime_field.nullish())
            .then(|| cooltime_field.host_number())
            .or_else(|| (!global_field.nullish()).then(|| global_field.host_number()));
        let cooldown_delay = cooldown_field.get("delay").host_number();
        let apply_cooldown = v
            .get("applyCooldown")
            .array(|item| {
                let pair = item.text()?;
                let (b, s) = pair.split_once('-')?;
                Some((b.parse::<u32>().ok()?, s.parse::<u32>().ok()?))
            })
            .unwrap_or_default();
        let abnormality_redirect = v
            .get("abnormalityRedirect")
            .array(|entry| Some((entry.get("id").id(), entry.get("skill").id())))
            .unwrap_or_default();
        let abnormality_redirect_to_me = v
            .get("abnormalityRedirectToMe")
            .array(|entry| Some(entry.to_value()))
            .unwrap_or_default();
        let abnormality_redirect_to_me_ids: Box<[u32]> = abnormality_redirect_to_me
            .iter()
            .filter_map(|val| {
                let n = val.as_f64()?;
                (n.is_finite() && n.fract() == 0. && n >= 0. && n <= u32::MAX as f64)
                    .then_some(n as u32)
            })
            .collect();
        let applied_effects = compile_applied_effects(v.get("appliedEffects"));
        let mut chains_vec: Vec<(u32, TypedChainEntry)> = Vec::new();
        v.get("chains").visit_object(|key, val| {
            if let Some(base) = canonical(key) {
                let entry = match val.array(|item| Some(item.num_id())) {
                    Some(list) => TypedChainEntry::List(list),
                    None => TypedChainEntry::NotArray,
                };
                if let Some((_, existing)) = chains_vec.iter_mut().find(|(k, _)| *k == base) {
                    *existing = entry;
                } else {
                    chains_vec.push((base, entry));
                }
            }
        });
        chains_vec.sort_unstable_by_key(|&(k, _)| k);
        let asura_chains = v
            .get("chains")
            .array(|entry| {
                let cat = entry
                    .get("cat")
                    .array(|c| c.numeric().map(|n| n as u32))
                    .unwrap_or_default();
                let skill = entry.get("skill").num_id()?;
                Some(TypedAsuraChain { cat, skill })
            })
            .unwrap_or_default();
        let mut connect_vec: Vec<((u32, u32), u32)> = Vec::new();
        v.get("connectSkills").visit_object(|key, val| {
            if let Some((b, s)) = key.split_once('-') {
                if let (Some(base), Some(sub)) = (canonical(b), canonical(s)) {
                    let level = val.id();
                    if let Some((_, existing)) =
                        connect_vec.iter_mut().find(|(k, _)| *k == (base, sub))
                    {
                        *existing = level;
                    } else {
                        connect_vec.push(((base, sub), level));
                    }
                }
            }
        });
        connect_vec.sort_unstable_by_key(|&(k, _)| k);
        Self {
            type_id,
            type_id_num,
            type_id_raw,
            pending_type_num: v.get("pendingType").numeric().unwrap_or(f64::NAN),
            base_id_num: v.get("baseId").numeric().unwrap_or(f64::NAN),
            has_categories_array,
            categories,
            keep_moving_charge: v.get("keepMovingCharge").truth(),
            kept_moving_charge: v.get("keptMovingCharge").truth(),
            is_normal: kind == "normal",
            is_moving_charge,
            is_moving_skill: kind == "movingSkill",
            is_notimeline: kind == "notimeline",
            is_dash: kind == "dash",
            is_nocasting: kind == "nocasting",
            is_connect: kind == "connect",
            is_drain: kind == "drain",
            is_catch_back: kind == "catchBack",
            is_short_tel: kind == "shortTel",
            is_catch_back_or_short_tel: matches!(kind, "catchBack" | "shortTel"),
            is_moving_defence: kind == "movingDefence",
            is_moving_speed_kind: matches!(
                kind,
                "shootingmovingskill" | "movingSkill" | "movingDefence"
            ),
            fixed_speed: v.get("fixedSpeed").truth(),
            lockon: v.get("lockon").truth(),
            no_need_weapon: v.get("noNeedWeapon").truth(),
            only_after_defence_success: v.get("onlyAfterDefenceSuccess").truth(),
            should_not_use_length: v.get("shouldNotUseLength").truth(),
            hold_if_not_moving: v.get("holdIfNotMoving").truth(),
            can_cast_during_block: v.get("canCastDuringBlock").truth(),
            time_rate: v.get("timeRate").number(),
            resource_st: v.get("resourceUsage").get("st").number(),
            cooldown_max_stack: cooldown_field.get("maxStack").number(),
            cooldown_cooltime,
            cooldown_base,
            cooldown_delay,
            apply_cooldown,
            last_hit: v.get("lastHit").numeric(),
            arrow_chain,
            connect_next_skill: v.get("connectNextSkill").num_id(),
            over_charge_connect_skill: v.get("overChargeConnectSkill").num_id(),
            next_skill: v.get("nextSkill").num_id(),
            dash_redirect: v.get("dashRedirect").num_id(),
            dash_redirect_fail: v.get("dashRedirectFail").num_id(),
            cancels,
            stage_count,
            scalar_anim_length,
            anim_length_number,
            anim_lengths,
            charge_stages,
            targeting,
            use_dest,
            distance,
            direction_modifier,
            anim_seq,
            abnormality_apply,
            abnormality_consume_stage,
            abnormality_consume_end,
            abnormality_redirect,
            abnormality_redirect_to_me,
            abnormality_redirect_to_me_ids,
            chains: chains_vec.into_boxed_slice(),
            asura_chains,
            connect_skills: connect_vec.into_boxed_slice(),
            applied_effects,
        }
    }
}
fn js_ordered_entries<'a>(field: SkillField<'a>) -> Vec<(&'a str, SkillField<'a>)> {
    let mut entries = Vec::new();
    field.visit_object(|k, v| entries.push((k, v)));
    entries.sort_by(|(a, _), (b, _)| {
        let index = |key: &str| {
            key.parse::<u32>()
                .ok()
                .filter(|value| *value != u32::MAX && value.to_string() == key)
        };
        match (index(a), index(b)) {
            (Some(a), Some(b)) => a.cmp(&b),
            (Some(_), None) => std::cmp::Ordering::Less,
            (None, Some(_)) => std::cmp::Ordering::Greater,
            _ => std::cmp::Ordering::Equal,
        }
    });
    entries
}
fn compile_applied_effects(field: SkillField<'_>) -> TypedSkillEffects {
    if !field.truth() {
        return TypedSkillEffects::default();
    }
    let mut rules = Vec::new();
    let mut accounted_abnormals = Vec::new();
    let mut has_non_canonical_accounted = false;
    for (source, defs) in js_ordered_entries(field) {
        for (effect_id, modifiers) in js_ordered_entries(defs) {
            if source == "abnormal" {
                if let Some(cid) = canonical(effect_id) {
                    if !accounted_abnormals.contains(&cid) {
                        accounted_abnormals.push(cid);
                    }
                } else {
                    has_non_canonical_accounted = true;
                }
            }
            let req = modifiers.get("requiresAbnormality");
            let requires_abnormality = if req.truth() {
                if req.is_array() {
                    Some(Ok(req
                        .array(|item| Some(item.unsigned().unwrap_or(0) as u32))
                        .unwrap_or_default()))
                } else {
                    Some(Err(()))
                }
            } else {
                None
            };
            let mut require_block = false;
            let mut mods = Vec::new();
            for (name, val) in js_ordered_entries(modifiers) {
                match name {
                    "requiresAbnormality" => {}
                    "requireBlock" => require_block = true,
                    "abnormSpeed" => mods.push(TypedEffectMod::AbnormSpeed(val.number())),
                    "passiveSpeed" => mods.push(TypedEffectMod::PassiveSpeed(val.number())),
                    "chargeSpeed" => mods.push(TypedEffectMod::ChargeSpeed(val.number())),
                    "stamina" => mods.push(TypedEffectMod::Stamina(val.number())),
                    "noct" => mods.push(TypedEffectMod::Noct(val.number())),
                    "moreLockonTargets" => {
                        mods.push(TypedEffectMod::MoreLockonTargets(val.number()))
                    }
                    "distModifier" => mods.push(TypedEffectMod::DistModifier(val.number())),
                    "attackSpeed" => mods.push(TypedEffectMod::AttackSpeed(val.number())),
                    "reset" => mods.push(TypedEffectMod::Reset),
                    "transform" => {
                        let raw = val.to_value();
                        let id = if crate::settings::truthy(&raw) {
                            crate::js_number::number(&raw) as u32
                        } else {
                            0
                        };
                        mods.push(TypedEffectMod::Transform { id, raw });
                    }
                    "effectScale" => {
                        let raw = val.to_value();
                        let value = crate::js_number::number(&raw);
                        mods.push(TypedEffectMod::EffectScale { value, raw });
                    }
                    _ => {}
                }
            }
            if !require_block && mods.is_empty() && !matches!(requires_abnormality, Some(Err(()))) {
                continue;
            }
            let typed_source = match source {
                "abnormal" => {
                    TypedEffectSource::Abnormal(crate::js_number::number_string(effect_id) as u32)
                }
                "passivity" => TypedEffectSource::Passivity(effect_id.into()),
                "skillPolishing" => TypedEffectSource::SkillPolishing(effect_id.into()),
                _ => {
                    let (key, level) = if effect_id.contains('-') {
                        let mut parts = effect_id.split('-');
                        (
                            crate::js_number::display(crate::js_number::number_string(
                                parts.next().unwrap(),
                            )),
                            Some(crate::js_number::number_string(
                                parts.next().unwrap_or("undefined"),
                            )),
                        )
                    } else {
                        (effect_id.to_owned(), None)
                    };
                    TypedEffectSource::Talent {
                        key: key.into_boxed_str(),
                        level,
                    }
                }
            };
            rules.push(TypedEffectRule {
                source: typed_source,
                requires_abnormality,
                require_block,
                modifiers: mods.into_boxed_slice(),
            });
        }
    }
    TypedSkillEffects {
        rules: rules.into_boxed_slice(),
        accounted_abnormals: accounted_abnormals.into_boxed_slice(),
        has_non_canonical_accounted,
    }
}
enum SkillEntry {
    Packed(Cell),
    Typed(Cell,Arc<TypedSkill>),
    Expanded(Arc<Value>, Arc<TypedSkill>),
}
impl SkillEntry {
    fn expand(&self,pool:&Pool)->(Arc<Value>,Arc<TypedSkill>) {
        match self {
            Self::Typed(cell,typed)=>(Arc::new(cell.expand_in(pool)),typed.clone()),
            Self::Packed(cell)=>{let v=cell.expand_in(pool);let t=TypedSkill::from_value(&v);(Arc::new(v),Arc::new(t))},
            Self::Expanded(v,t)=>(v.clone(),t.clone()),
        }
    }
}
struct State {
    pool: Arc<Pool>,
    entries: IndexMap<String, SkillEntry>,
    index: HashMap<u32, usize>,
    config: Arc<Value>,
    disabled: HashSet<(u32, u32)>,
    arrows: HashMap<u32, Arrow>,
}
pub struct Tables {
    state: RwLock<State>,
    version: AtomicU64,
    count: AtomicUsize,
    counter: AtomicU64,
    has_disabled: AtomicBool,
    has_arrows: AtomicBool,
}
#[cfg(feature = "memory-profile")]
impl crate::memory_profile::Source for Tables {
    fn memory_stats(&self) -> Value {
        use crate::memory_profile::{hash_storage, index_storage, json_heap, ByteEstimate};
        let state = self.state.read().unwrap();
        let mut seen = HashSet::new();
        let mut packed = 0usize;
        let mut expanded = 0usize;
        let mut size = ByteEstimate::exact(
            index_storage::<String, SkillEntry>(state.entries.capacity())
                + hash_storage::<u32, usize>(state.index.capacity())
                + state.pool.memory_heap(&mut seen),
        );
        for (key, entry) in &state.entries {
            size.add(ByteEstimate::exact(key.capacity()));
            match entry {
                SkillEntry::Packed(cell) | SkillEntry::Typed(cell,_) => {
                    packed += 1;
                    size.add(ByteEstimate::exact(cell.memory_heap(&mut seen)));
                }
                SkillEntry::Expanded(value, _) => {
                    expanded += 1;
                    if seen.insert(Arc::as_ptr(value) as usize) {
                        size.add(json_heap(value));
                        size.add(ByteEstimate::exact(16 + std::mem::size_of::<Value>()));
                    }
                }
            }
        }
        if seen.insert(Arc::as_ptr(&state.config) as usize) {
            size.add(json_heap(&state.config));
        }
        json!({"kind":"pr_skill_tables","entries":state.entries.len(),"packed_entries":packed,"expanded_entries":expanded,"unique_trees":expanded + 1,"estimated_heap":size.json(),"alias_trees_deduplicated":true})
    }
}
impl Default for Tables {
    fn default() -> Self {
        Self {
            state: RwLock::new(State {
                pool: Pool::new(),
                entries: IndexMap::new(),
                index: HashMap::new(),
                config: Arc::new(json!({})),
                disabled: HashSet::new(),
                arrows: HashMap::new(),
            }),
            version: AtomicU64::new(0),
            count: AtomicUsize::new(0),
            counter: AtomicU64::new(0),
            has_disabled: AtomicBool::new(false),
            has_arrows: AtomicBool::new(false),
        }
    }
}
fn canonical(key: &str) -> Option<u32> {
    key.parse::<u32>().ok().filter(|id| id.to_string() == key)
}
impl Tables {
    pub fn replace(&self, table: Value, config: Value) -> Result<()> {
        ensure!(table.is_object(), "Skill table must be an object");
        let Value::Object(table) = table else {
            unreachable!()
        };
        let pool = Pool::new();
        let packed = Cell::pack_entries(table, &pool);
        pool.finish_loading();
        self.replace_packed(pool, packed, config)
    }
    pub fn replace_packed(
        &self,
        pool: Arc<Pool>,
        packed: Vec<(String, Cell)>,
        config: Value,
    ) -> Result<()> {
        let mut entries = IndexMap::with_capacity(packed.len());
        let mut index = HashMap::with_capacity(packed.len());
        for (key, cell) in packed {
            let numeric = canonical(&key);
            let (slot, _) = entries.insert_full(key, SkillEntry::Packed(cell));
            if let Some(id) = numeric {
                index.insert(id, slot);
            }
        }
        index.shrink_to_fit();
        let mut disabled = HashSet::new();
        if let Some(config) = config.as_object() {
            for (base, subskills) in config {
                let Some(base) = canonical(base) else {
                    continue;
                };
                if let Some(subskills) = subskills.as_object() {
                    for (sub, value) in subskills {
                        if value == false {
                            if let Some(sub) = canonical(sub) {
                                disabled.insert((base, sub));
                            }
                        }
                    }
                } else if let Some(subskills) = subskills.as_array() {
                    for (sub, value) in subskills.iter().enumerate() {
                        if value == false {
                            disabled.insert((base, u32::try_from(sub)?));
                        }
                    }
                }
            }
        }
        disabled.shrink_to_fit();
        let entry_count = entries.len();
        let any_disabled = !disabled.is_empty();
        let mut state = self.state.write().unwrap();
        state.pool = pool;
        state.entries = entries;
        state.index = index;
        state.config = Arc::new(config);
        state.disabled = disabled;
        self.count.store(entry_count, Ordering::Release);
        self.has_disabled.store(any_disabled, Ordering::Release);
        self.version.fetch_add(1, Ordering::AcqRel);
        Ok(())
    }
    #[inline]
    pub fn version(&self) -> u64 {
        self.version.load(Ordering::Acquire)
    }
    pub fn contains(&self, id: u32) -> bool {
        self.state.read().unwrap().index.contains_key(&id)
    }
    pub fn clear(&self) {
        let mut state = self.state.write().unwrap();
        state.pool = Pool::new();
        state.entries = IndexMap::new();
        state.index = HashMap::new();
        state.disabled = HashSet::new();
        state.config = Arc::new(json!({}));
        self.count.store(0, Ordering::Release);
        self.has_disabled.store(false, Ordering::Release);
        self.version.fetch_add(1, Ordering::AcqRel);
    }
    pub fn edit(&self, id: u32, edit: impl FnOnce(&mut Value) -> Result<()>) -> Result<()> {
        let previous = {
            let mut state = self.state.write().unwrap();
            let slot = *state
                .index
                .get(&id)
                .context("Cannot edit an unknown skill")?;
            let pool = state.pool.clone();
            let (_, entry) = state
                .entries
                .get_index_mut(slot)
                .context("Cannot edit an unknown skill")?;
            if let SkillEntry::Expanded(value,_) = entry {value.clone()} else {
                let (value,typed)=entry.expand(&pool);
                *entry=SkillEntry::Expanded(value.clone(),typed);
                value
            }
        };
        let mut value = (*previous).clone();
        edit(&mut value)?;
        let mut state = self.state.write().unwrap();
        let slot = *state
            .index
            .get(&id)
            .context("Skill table changed while applying an override")?;
        ensure!(
            state.entries.get_index(slot).is_some_and(|(_, entry)| {
                matches!(entry, SkillEntry::Expanded(current, _) if Arc::ptr_eq(current, &previous))
            }),
            "Skill table changed while applying an override"
        );
        let typed = Arc::new(TypedSkill::from_value(&value));
        let value = Arc::new(value);
        if let Some((_, entry)) = state.entries.get_index_mut(slot) {
            *entry = SkillEntry::Expanded(value, typed);
        }
        self.version.fetch_add(1, Ordering::AcqRel);
        Ok(())
    }
    pub fn ids(&self) -> Vec<u32> {
        let mut ids: Vec<_> = self.state.read().unwrap().index.keys().copied().collect();
        ids.sort_unstable();
        ids
    }
    pub fn info(&self, id: u32) -> Option<Arc<Value>> {
        self.info_and_typed(id).map(|(v, _)| v)
    }
    pub fn typed(&self, id: u32) -> Option<Arc<TypedSkill>> {
        {
            let state = self.state.read().unwrap();
            let slot = *state.index.get(&id)?;
            let (_, entry) = state.entries.get_index(slot)?;
            match entry {
                SkillEntry::Typed(_, typed) => return Some(typed.clone()),
                SkillEntry::Expanded(v, typed) => {
                    return crate::settings::truthy(v).then(|| typed.clone());
                }
                SkillEntry::Packed(cell) if !cell.truthy() => return None,
                SkillEntry::Packed(_) => {}
            }
        }
        let mut state = self.state.write().unwrap();
        let slot = *state.index.get(&id)?;
        let pool = state.pool.clone();
        let (_, entry) = state.entries.get_index_mut(slot)?;
        match entry {
            SkillEntry::Packed(cell) if cell.truthy() => {
                let typed = Arc::new(TypedSkill::from_cell(&pool, *cell));
                *entry = SkillEntry::Typed(*cell, typed.clone());
                Some(typed)
            }
            SkillEntry::Typed(_, typed) => Some(typed.clone()),
            SkillEntry::Expanded(v, typed) if crate::settings::truthy(v) => Some(typed.clone()),
            _ => None,
        }
    }
    pub fn type_id(&self, id: u32) -> u32 {
        self.typed(id).map(|t| t.type_id).unwrap_or(0)
    }
    pub fn info_and_typed(&self, id: u32) -> Option<(Arc<Value>, Arc<TypedSkill>)> {
        {
            let state = self.state.read().unwrap();
            let slot = *state.index.get(&id)?;
            let (_, entry) = state.entries.get_index(slot)?;
            if let SkillEntry::Expanded(value, typed) = entry {
                return crate::settings::truthy(value).then(|| (value.clone(), typed.clone()));
            }
        }
        let mut state = self.state.write().unwrap();
        let slot = *state.index.get(&id)?;
        let pool = state.pool.clone();
        let (_, entry) = state.entries.get_index_mut(slot)?;
        match entry {
            SkillEntry::Expanded(value, typed) => {
                crate::settings::truthy(value).then(|| (value.clone(), typed.clone()))
            }
            SkillEntry::Packed(cell) | SkillEntry::Typed(cell,_) => {
                if !cell.truthy() {return None;}
                let (arc,typed)=entry.expand(&pool);
                *entry=SkillEntry::Expanded(arc.clone(),typed.clone());
                Some((arc, typed))
            }
        }
    }
    #[inline]
    pub fn count(&self) -> usize {
        self.count.load(Ordering::Acquire)
    }
    #[inline]
    pub fn disabled(&self, id: u32) -> bool {
        if !self.has_disabled.load(Ordering::Acquire) {
            return false;
        }
        self.state
            .read()
            .unwrap()
            .disabled
            .contains(&(id / 10000, id % 100))
    }
    pub fn config(&self) -> Value {
        (*self.state.read().unwrap().config).clone()
    }
    pub fn snapshot(&self) -> Value {
        let state = self.state.read().unwrap();
        Value::Object(state.pool.snapshot_entries(state.entries.iter().map(
            |(key, entry)| match entry {
                SkillEntry::Expanded(value, _) => (key, Ok(value.as_ref())),
                SkillEntry::Packed(cell) | SkillEntry::Typed(cell,_) => (key, Err(cell)),
            },
        )))
    }
    pub fn field_value(&self, id: u32, key: &str) -> Option<Value> {
        let state = self.state.read().unwrap();
        let slot = *state.index.get(&id)?;
        let (_, entry) = state.entries.get_index(slot)?;
        match entry {
            SkillEntry::Expanded(info, _) => {
                crate::settings::truthy(info)
                    .then(|| info.get(key).cloned())
                    .flatten()
            }
            SkillEntry::Packed(cell) | SkillEntry::Typed(cell, _) => {
                if !cell.truthy() {
                    return None;
                }
                let atoms = state.pool.0.lock().unwrap();
                cell.field(&atoms, key).map(|c| c.materialize(&atoms))
            }
        }
    }
    pub fn nested_field_value(&self, id: u32, key: &str, sub: &str) -> Option<Value> {
        let state = self.state.read().unwrap();
        let slot = *state.index.get(&id)?;
        let (_, entry) = state.entries.get_index(slot)?;
        match entry {
            SkillEntry::Expanded(info, _) => crate::settings::truthy(info)
                .then(|| info.get(key).and_then(|v| v.get(sub)).cloned())
                .flatten(),
            SkillEntry::Packed(cell) | SkillEntry::Typed(cell, _) => {
                if !cell.truthy() {
                    return None;
                }
                let atoms = state.pool.0.lock().unwrap();
                cell.field(&atoms, key)
                    .and_then(|c| c.field(&atoms, sub))
                    .map(|c| c.materialize(&atoms))
            }
        }
    }
    pub fn effects(&self, id: u32) -> Value {
        self.field_value(id, "appliedEffects")
            .filter(|value| crate::settings::truthy(value))
            .unwrap_or_else(|| json!({}))
    }
    pub fn categories(&self, id: u32) -> Vec<u32> {
        self.typed(id)
            .map(|typed| typed.categories.to_vec())
            .unwrap_or_default()
    }
    #[inline]
    pub fn counter(&self) -> u64 {
        self.counter.load(Ordering::Acquire)
    }
    #[inline]
    pub fn restore_counter(&self, counter: u64) {
        self.counter.store(counter, Ordering::Release);
    }
    #[inline]
    pub fn next_counter(&self) -> Result<u64> {
        let mut cur = self.counter.load(Ordering::Acquire);
        loop {
            let next = cur
                .checked_add(1)
                .context("Prediction action counter exhausted")?;
            match self
                .counter
                .compare_exchange_weak(cur, next, Ordering::AcqRel, Ordering::Acquire)
            {
                Ok(_) => return Ok(next),
                Err(actual) => cur = actual,
            }
        }
    }
    #[inline]
    pub fn arrow(&self, id: u32) -> Option<Arrow> {
        if !self.has_arrows.load(Ordering::Acquire) {
            return None;
        }
        self.state.read().unwrap().arrows.get(&id).cloned()
    }
    pub fn clear_arrows(&self) {
        self.has_arrows.store(false, Ordering::Release);
        self.state.write().unwrap().arrows.clear();
    }
    pub fn arrows(&self) -> Value {
        let state = self.state.read().unwrap();
        let mut ids: Vec<_> = state.arrows.keys().copied().collect();
        ids.sort_unstable();
        Value::Object(
            ids.into_iter()
                .map(|id| {
                    let arrow = &state.arrows[&id];
                    (
                        id.to_string(),
                        json!({"skillId":arrow.skill,"time":arrow.until}),
                    )
                })
                .collect(),
        )
    }
    pub fn set_arrow(&self, id: u32, arrow: Arrow) {
        self.state.write().unwrap().arrows.insert(id, arrow);
        self.has_arrows.store(true, Ordering::Release);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::compact_attributes::{Cell, Pool};
    use serde_json::json;

    fn assert_typed_eq(a: &TypedSkill, b: &TypedSkill) {
        assert_eq!(a.type_id, b.type_id);
        assert_eq!(a.type_id_num.to_bits(), b.type_id_num.to_bits());
        assert_eq!(a.type_id_raw.to_bits(), b.type_id_raw.to_bits());
        assert_eq!(a.pending_type_num.to_bits(), b.pending_type_num.to_bits());
        assert_eq!(a.base_id_num.to_bits(), b.base_id_num.to_bits());
        assert_eq!(a.has_categories_array, b.has_categories_array);
        assert_eq!(a.categories, b.categories);
        assert_eq!(a.fixed_speed, b.fixed_speed);
        assert_eq!(a.is_moving_charge, b.is_moving_charge);
        assert_eq!(a.keep_moving_charge, b.keep_moving_charge);
        assert_eq!(a.kept_moving_charge, b.kept_moving_charge);
        assert_eq!(a.is_moving_speed_kind, b.is_moving_speed_kind);
        assert_eq!(a.is_moving_skill, b.is_moving_skill);
        assert_eq!(a.is_dash, b.is_dash);
        assert_eq!(a.is_connect, b.is_connect);
        assert_eq!(a.is_drain, b.is_drain);
        assert_eq!(a.is_catch_back, b.is_catch_back);
        assert_eq!(a.is_short_tel, b.is_short_tel);
        assert_eq!(a.is_catch_back_or_short_tel, b.is_catch_back_or_short_tel);
        assert_eq!(a.is_moving_defence, b.is_moving_defence);
        assert_eq!(a.cooldown_cooltime.map(f64::to_bits), b.cooldown_cooltime.map(f64::to_bits));
        assert_eq!(a.cooldown_base.map(f64::to_bits), b.cooldown_base.map(f64::to_bits));
        assert_eq!(a.cooldown_delay.to_bits(), b.cooldown_delay.to_bits());
        assert_eq!(a.apply_cooldown, b.apply_cooldown);
        assert_eq!(a.abnormality_apply.len(), b.abnormality_apply.len());
        for (x, y) in a.abnormality_apply.iter().zip(b.abnormality_apply.iter()) {
            assert_eq!(x.id, y.id);
            assert_eq!(x.delay.to_bits(), y.delay.to_bits());
            assert_eq!(x.fixed, y.fixed);
            assert_eq!(x.forced, y.forced);
            assert_eq!(x.duration.map(f64::to_bits), y.duration.map(f64::to_bits));
            assert_eq!(x.required_passivity, y.required_passivity);
        }
        assert_eq!(a.abnormality_consume_stage.len(), b.abnormality_consume_stage.len());
        for (x, y) in a.abnormality_consume_stage.iter().zip(b.abnormality_consume_stage.iter()) {
            assert_eq!(x.id, y.id);
            assert_eq!(x.delay.to_bits(), y.delay.to_bits());
            assert_eq!(x.fixed, y.fixed);
            assert_eq!(x.forced, y.forced);
            assert_eq!(x.no_timer, y.no_timer);
        }
        assert_eq!(a.abnormality_consume_end.len(), b.abnormality_consume_end.len());
        for (x, y) in a.abnormality_consume_end.iter().zip(b.abnormality_consume_end.iter()) {
            assert_eq!(x.id, y.id);
            assert_eq!(x.delay.to_bits(), y.delay.to_bits());
            assert_eq!(x.fixed, y.fixed);
            assert_eq!(x.forced, y.forced);
            assert_eq!(x.no_timer, y.no_timer);
        }
        assert_eq!(a.is_notimeline, b.is_notimeline);
        assert_eq!(a.is_nocasting, b.is_nocasting);
        assert_eq!(a.can_cast_during_block, b.can_cast_during_block);
        assert_eq!(a.lockon, b.lockon);
        assert_eq!(a.no_need_weapon, b.no_need_weapon);
        assert_eq!(a.only_after_defence_success, b.only_after_defence_success);
        assert_eq!(a.should_not_use_length, b.should_not_use_length);
        assert_eq!(a.time_rate.to_bits(), b.time_rate.to_bits());
        assert_eq!(a.resource_st.to_bits(), b.resource_st.to_bits());
        assert_eq!(a.cooldown_max_stack.to_bits(), b.cooldown_max_stack.to_bits());
        assert_eq!(a.stage_count, b.stage_count);
        assert_eq!(a.arrow_chain, b.arrow_chain);
        assert_eq!(a.connect_next_skill, b.connect_next_skill);
        assert_eq!(a.over_charge_connect_skill, b.over_charge_connect_skill);
        assert_eq!(a.next_skill, b.next_skill);
        assert_eq!(a.dash_redirect, b.dash_redirect);
        assert_eq!(a.dash_redirect_fail, b.dash_redirect_fail);
        assert_eq!(a.cancels.front.to_bits(), b.cancels.front.to_bits());
        assert_eq!(a.cancels.rear_start.to_bits(), b.cancels.rear_start.to_bits());
        assert_eq!(a.cancels.rear_end.to_bits(), b.cancels.rear_end.to_bits());
        assert_eq!(a.cancels.pending_start.to_bits(), b.cancels.pending_start.to_bits());
        assert_eq!(a.cancels.pending_end.to_bits(), b.cancels.pending_end.to_bits());
        assert_eq!(a.anim_length_number.to_bits(), b.anim_length_number.to_bits());
        assert_eq!(
            a.scalar_anim_length.map(f64::to_bits),
            b.scalar_anim_length.map(f64::to_bits)
        );
        assert_eq!(a.anim_lengths.len(), b.anim_lengths.len());
        for (&x, &y) in a.anim_lengths.iter().zip(b.anim_lengths.iter()) {
            assert_eq!(x.to_bits(), y.to_bits());
        }
        assert_eq!(a.targeting.len(), b.targeting.len());
        for (&x, &y) in a.targeting.iter().zip(b.targeting.iter()) {
            assert_eq!(x.to_bits(), y.to_bits());
        }
        assert_eq!(a.charge_stages.len(), b.charge_stages.len());
        for (x, y) in a.charge_stages.iter().zip(b.charge_stages.iter()) {
            assert_eq!(x.duration.to_bits(), y.duration.to_bits());
            assert_eq!(x.skill_u64, y.skill_u64);
        }
        assert_eq!(a.use_dest.len(), b.use_dest.len());
        for (&x, &y) in a.use_dest.iter().zip(b.use_dest.iter()) {
            assert_eq!(x.to_bits(), y.to_bits());
        }
        assert_eq!(a.distance.len(), b.distance.len());
        for (&x, &y) in a.distance.iter().zip(b.distance.iter()) {
            assert_eq!(x.to_bits(), y.to_bits());
        }
        assert_eq!(a.direction_modifier.len(), b.direction_modifier.len());
        for (&x, &y) in a.direction_modifier.iter().zip(b.direction_modifier.iter()) {
            assert_eq!(x.to_bits(), y.to_bits());
        }
        assert_eq!(a.anim_seq.len(), b.anim_seq.len());
        for (x, y) in a.anim_seq.iter().zip(b.anim_seq.iter()) {
            assert_eq!(x.len(), y.len());
            for (sx, sy) in x.iter().zip(y.iter()) {
                assert_eq!(sx.duration, sy.duration);
                assert_eq!(sx.xy_rate.to_bits(), sy.xy_rate.to_bits());
                assert_eq!(sx.z_rate.to_bits(), sy.z_rate.to_bits());
                assert_eq!(sx.distance.to_bits(), sy.distance.to_bits());
            }
        }
        assert_eq!(a.abnormality_redirect, b.abnormality_redirect);
        assert_eq!(a.abnormality_redirect_to_me, b.abnormality_redirect_to_me);
        assert_eq!(a.chains.len(), b.chains.len());
        for ((kx, vx), (ky, vy)) in a.chains.iter().zip(b.chains.iter()) {
            assert_eq!(kx, ky);
            match (vx, vy) {
                (TypedChainEntry::List(lx), TypedChainEntry::List(ly)) => assert_eq!(lx, ly),
                (TypedChainEntry::NotArray, TypedChainEntry::NotArray) => {}
                _ => panic!("chain variant mismatch"),
            }
        }
        assert_eq!(a.asura_chains, b.asura_chains);
        assert_eq!(a.connect_skills, b.connect_skills);
    }

    #[test]
    fn typed_skill_from_cell_matches_from_value_and_field_reads_stay_packed() {
        let synthetic = json!({
            "10100": {
                "type": "movingCharge",
                "typeId": 25,
                "pendingType": 4,
                "baseId": 1,
                "categories": [100, 200],
                "fixedSpeed": true,
                "keepMovingCharge": true,
                "keptMovingCharge": 2,
                "canCastDuringBlock": true,
                "timeRate": 1.25,
                "resource": {"st": 50},
                "cooldown": {"maxStack": 3},
                "applyCooldown": ["1-0", "1-30"],
                "cancels": {"front": 100, "rearStartTime": 200, "rearEndTime": 500, "pendingStartTime": 150, "pendingEndTime": 450, "move": 300},
                "animLength": [400, 600],
                "targeting": [120, 340],
                "chargeStages": [{"duration": 250, "skill": 10110}, {"duration": 500, "skill": 10120}],
                "useDest": [0, 1],
                "distance": [0, 150.5],
                "directionModifier": [0.0, 1.57],
                "animSeq": [[{"duration": 400, "xyRate": 1, "zRate": 1, "distance": 50}], []],
                "chains": {
                    "2": [20100, 20110],
                    "10": 100100
                },
                "connectSkills": {"3": 30100, "15": 150100},
                "abnormalityRedirect": {"7001": 10199},
                "abnormalityRedirectToMe": {"7002": 10198},
                "appliedEffects": {"speed": 0.1},
                "abnormalityConsume": {"stage": [{"id": 5001}]}
            },
            "20100": {
                "type": "dash",
                "typeId": "custom",
                "animLength": 800,
                "dashRedirect": 20110,
                "dashRedirectFail": 20120,
                "connectNextSkill": 20200,
                "overChargeConnectSkill": 20300,
                "nextSkill": 20400,
                "arrowChain": 30
            }
        });
        let pool = Pool::new();
        for (_, val) in synthetic.as_object().unwrap() {
            let cell = Cell::pack(val.clone(), &mut pool.0.lock().unwrap());
            let from_val = TypedSkill::from_value(val);
            let from_cell = TypedSkill::from_cell(&pool, cell);
            assert_typed_eq(&from_val, &from_cell);
        }

        // Verify Tables::field_value & nested_field_value read directly without expanding packed rows.
        let tables = Tables::default();
        tables.replace(synthetic.clone(), json!({})).unwrap();
        assert_eq!(tables.field_value(10100, "appliedEffects"), Some(json!({"speed": 0.1})));
        assert_eq!(
            tables.nested_field_value(10100, "abnormalityConsume", "stage"),
            Some(json!([{"id": 5001}]))
        );
        assert!(matches!(
            tables.state.read().unwrap().entries.get("10100"),
            Some(SkillEntry::Packed(_))
        ));

        // Also validate against real Berserker.json if present via RUST_TOOLBOX_RELEASE.
        if let Some(zerk_path) = crate::test_env::release_path(
            "modules/ping-remover-legacy/data/skills/Berserker.json",
        ) {
            if zerk_path.is_file() {
            let raw = std::fs::read(&zerk_path).unwrap();
            let parsed: Value = serde_json::from_slice(&raw).unwrap();
            let pool = Pool::new();
            for (_, val) in parsed.as_object().unwrap() {
                if !val.is_object() {
                    continue;
                }
                let cell = Cell::pack(val.clone(), &mut pool.0.lock().unwrap());
                let from_val = TypedSkill::from_value(val);
                let from_cell = TypedSkill::from_cell(&pool, cell);
                assert_typed_eq(&from_val, &from_cell);
            }
            }
        }
    }
}
