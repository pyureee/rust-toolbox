use super::{metadata::Tables, resolve::Plan};
use crate::prediction::{
    effects::{AppliedEffects, Effects},
    hardcoded,
    state::{ActionSnap, LastSnap, PlayerSnap},
};
use anyhow::{Context, Result};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::sync::Arc;
use toolbox_core::{SkillId, Vec3};
/// Read-only packet references for one evaluation. Cached packet writers detach
/// on mutation so nested synchronous callbacks cannot change an older frame.
#[derive(Clone)]
pub struct LastFrame {
    pub latest: Arc<Value>,
    pub block: Arc<Value>,
    pub packets: Arc<BTreeMap<Arc<str>, Arc<Value>>>,
}
impl From<Value> for LastFrame {
    fn from(mut value: Value) -> Self {
        let values = value.as_object_mut().expect("Last frame must be an object");
        let latest = values
            .remove("startSkill")
            .or_else(|| values.remove("latest"))
            .unwrap_or(Value::Null);
        let block = values
            .remove("block")
            .or_else(|| values.remove("defendSuccess"))
            .unwrap_or(Value::Null);
        let packets = values
            .remove("packets")
            .or_else(|| values.remove("packet"))
            .unwrap_or(Value::Null);
        Self {
            latest: Arc::new(latest),
            block: Arc::new(block),
            packets: Arc::new(
                packets
                    .as_object()
                    .into_iter()
                    .flatten()
                    .map(|(key, value)| (Arc::<str>::from(key.as_str()), Arc::new(value.clone())))
                    .collect(),
            ),
        }
    }
}
pub struct LiveSnap {
    pub action: ActionSnap,
    pub player: PlayerSnap,
    pub last: LastSnap,
}
pub enum ActionFrame {
    Json(Arc<Value>),
    Snap(ActionSnap),
    Live(LiveSnap),
}
impl From<Value> for ActionFrame {
    fn from(v: Value) -> Self {
        Self::Json(Arc::new(v))
    }
}
impl From<Arc<Value>> for ActionFrame {
    fn from(v: Arc<Value>) -> Self {
        Self::Json(v)
    }
}
impl From<ActionSnap> for ActionFrame {
    fn from(s: ActionSnap) -> Self {
        Self::Snap(s)
    }
}
impl From<LiveSnap> for ActionFrame {
    fn from(live: LiveSnap) -> Self {
        Self::Live(live)
    }
}
impl ActionFrame {
    #[inline]
    pub fn in_action(&self) -> bool {
        match self {
            Self::Json(v) => truth(&v["inAction"]),
            Self::Snap(s) => s.in_action,
            Self::Live(l) => l.action.in_action,
        }
    }
    #[inline]
    pub fn in_special_action(&self) -> bool {
        match self {
            Self::Json(v) => truth(&v["inSpecialAction"]),
            Self::Snap(s) => s.in_special_action,
            Self::Live(l) => l.action.in_special_action,
        }
    }
    #[inline]
    pub fn stage(&self) -> &Value {
        match self {
            Self::Json(v) => v.get("stage").unwrap_or(&v["lastStage"]),
            Self::Snap(s) => s.last_stage_value(),
            Self::Live(l) => l.action.last_stage_value(),
        }
    }
    #[inline]
    pub fn server_stage(&self) -> &Value {
        match self {
            Self::Json(v) => &v["serverStage"],
            Self::Snap(s) => s.server_stage_value(),
            Self::Live(l) => l.action.server_stage_value(),
        }
    }
    #[inline]
    pub fn stage_time(&self) -> f64 {
        match self {
            Self::Json(v) => n(v.get("stage").unwrap_or(&v["lastStage"]).get("_time")),
            Self::Snap(s) => s.last_stage_time,
            Self::Live(l) => l.action.last_stage_time,
        }
    }
    #[inline]
    pub fn stage_stage_time(&self) -> f64 {
        match self {
            Self::Json(v) => n(v.get("stage").unwrap_or(&v["lastStage"]).get("_stageTime")),
            Self::Snap(s) => s.last_stage_stage_time,
            Self::Live(l) => l.action.last_stage_stage_time,
        }
    }
    #[inline]
    pub fn server_stage_time(&self) -> f64 {
        match self {
            Self::Json(v) => n(v["serverStage"].get("_time")),
            Self::Snap(s) => s.server_stage_time,
            Self::Live(l) => l.action.server_stage_time,
        }
    }
    #[inline]
    pub fn stage_num(&self) -> Option<u32> {
        match self {
            Self::Json(v) => {
                let val = v.get("stage").unwrap_or(&v["lastStage"]).get("stage")?;
                let num = val.as_f64()?;
                (num.is_finite() && num.fract() == 0. && num >= 0. && num <= u32::MAX as f64)
                    .then_some(num as u32)
            }
            Self::Snap(s) => (!s.last_stage_is_null()).then_some(s.last_stage_stage),
            Self::Live(l) => (!l.action.last_stage_is_null()).then_some(l.action.last_stage_stage),
        }
    }
    #[inline]
    pub fn stage_num_f64(&self) -> f64 {
        match self {
            Self::Json(v) => n(v.get("stage").unwrap_or(&v["lastStage"]).get("stage")),
            Self::Snap(s) => {
                if s.last_stage_is_null() {
                    f64::NAN
                } else {
                    f64::from(s.last_stage_stage)
                }
            }
            Self::Live(l) => {
                if l.action.last_stage_is_null() {
                    f64::NAN
                } else {
                    f64::from(l.action.last_stage_stage)
                }
            }
        }
    }
    #[inline]
    pub fn stage_id(&self) -> u32 {
        match self {
            Self::Json(v) => id(&v.get("stage").unwrap_or(&v["lastStage"])["id"]),
            Self::Snap(s) => s.last_stage_id,
            Self::Live(l) => l.action.last_stage_id,
        }
    }
    #[inline]
    pub fn stage_skill_raw(&self) -> Option<SkillId> {
        match self {
            Self::Json(_) => None,
            Self::Snap(s) => s.last_stage_skill_raw,
            Self::Live(l) => l.action.last_stage_skill_raw,
        }
    }
    #[inline]
    pub fn speed_typed(&self) -> Result<Speed> {
        match self {
            Self::Json(v) => {
                let s = &v["speed"];
                anyhow::ensure!(s.is_object(), "Continuation has no action speed");
                let field = |key: &str| {
                    s.get(key)
                        .filter(|value| !value.is_null())
                        .map(|value| n(Some(value)))
                        .unwrap_or(f64::NAN)
                };
                Ok(Speed {
                    real: field("real"),
                    stage: field("stage"),
                    projectile: field("projectile"),
                    fixed: field("fixed"),
                    not_fixed: field("not_fixed"),
                })
            }
            Self::Snap(s) => {
                anyhow::ensure!(s.has_speed, "Continuation has no action speed");
                Ok(s.speed_typed)
            }
            Self::Live(l) => {
                anyhow::ensure!(l.action.has_speed, "Continuation has no action speed");
                Ok(l.action.speed_typed)
            }
        }
    }
    #[inline]
    pub fn speed_real(&self) -> f64 {
        match self {
            Self::Json(v) => n(v["speed"].get("real")),
            Self::Snap(s) => s.speed_real,
            Self::Live(l) => l.action.speed_real,
        }
    }
    #[inline]
    pub fn effects_value(&self) -> &Value {
        match self {
            Self::Json(v) => &v["effects"],
            Self::Snap(s) => &s.effects,
            Self::Live(l) => &l.action.effects,
        }
    }
    #[inline]
    pub fn effects_typed(&self) -> AppliedEffects {
        match self {
            Self::Json(v) => AppliedEffects::from_value(&v["effects"]),
            Self::Snap(s) => {
                if s.has_effects {
                    s.effects_typed
                } else {
                    AppliedEffects::from_value(&s.effects)
                }
            }
            Self::Live(l) => {
                if l.action.has_effects {
                    l.action.effects_typed
                } else {
                    AppliedEffects::from_value(&l.action.effects)
                }
            }
        }
    }
    #[inline]
    pub fn current_skill(&self) -> u32 {
        match self {
            Self::Json(v) => id(&v.get("stage").unwrap_or(&v["lastStage"])["skill"]["id"]),
            Self::Snap(s) => s.last_stage_skill,
            Self::Live(l) => l.action.last_stage_skill,
        }
    }
    #[inline]
    pub fn kept_moving_charge(&self) -> Option<u32> {
        match self {
            Self::Json(v) => v.get("keptMovingCharge").and_then(|val| {
                val.as_f64()
                    .filter(|f| f.is_finite() && f.fract() == 0. && *f >= 0. && *f <= u32::MAX as f64)
                    .map(|f| f as u32)
            }),
            Self::Snap(s) => s.kept_moving_charge.map(|k| k as u32),
            Self::Live(l) => l.action.kept_moving_charge.map(|k| k as u32),
        }
    }
}
#[derive(Clone)]
pub enum PositionFrame {
    Json(Arc<Value>),
    Typed { loc: toolbox_core::Vec3, w: f64 },
}
impl From<Arc<Value>> for PositionFrame {
    fn from(value: Arc<Value>) -> Self {
        Self::Json(value)
    }
}
impl From<(toolbox_core::Vec3, f64)> for PositionFrame {
    fn from((loc, w): (toolbox_core::Vec3, f64)) -> Self {
        Self::Typed { loc, w }
    }
}
impl PositionFrame {
    pub fn loc(&self) -> toolbox_core::Vec3 {
        match self {
            Self::Typed { loc, .. } => *loc,
            Self::Json(v) => toolbox_core::Vec3 {
                x: crate::js_number::number(&v["loc"]["x"]),
                y: crate::js_number::number(&v["loc"]["y"]),
                z: crate::js_number::number(&v["loc"]["z"]),
            },
        }
    }
    pub fn w(&self) -> f64 {
        match self {
            Self::Typed { w, .. } => *w,
            Self::Json(v) => v
                .get("w")
                .map(crate::js_number::number)
                .unwrap_or(f64::NAN),
        }
    }
}
pub struct Frame {
    pub player: Arc<Value>,
    pub action: ActionFrame,
    pub last: LastFrame,
    pub position: PositionFrame,
    pub jitter: f64,
    pub ping_avg: f64,
    pub patch: u32,
    pub toolbox: bool,
    pub easy_ohs: bool,
    pub cooldown: Arc<dyn Fn(u32, Option<u32>) -> Result<bool> + Send + Sync>,
    pub crowd_control: Arc<dyn Fn(u32) -> Result<i32> + Send + Sync>,
    pub shield_counter: Arc<dyn Fn(u32) -> bool + Send + Sync>,
    pub knockdown: Arc<dyn Fn(u32) -> bool + Send + Sync>,
}
#[derive(Clone, Copy)]
pub struct Request {
    pub by_grant: bool,
    pub press: Option<bool>,
    pub original: Option<u32>,
}
#[derive(Clone, Copy, Debug)]
pub struct Speed {
    pub real: f64,
    pub stage: f64,
    pub projectile: f64,
    pub fixed: f64,
    pub not_fixed: f64,
}
impl Speed {
    pub fn value(&self) -> Value {
        json!({"real":self.real,"stage":self.stage,"projectile":self.projectile,"fixed":self.fixed,"not_fixed":self.not_fixed})
    }
}
pub struct Evaluate<'a> {
    pub tables: &'a Tables,
    pub effects: &'a Effects,
    pub frame: &'a Frame,
    pub now: u64,
}
pub(super) fn n(value: Option<&Value>) -> f64 {
    value.map(crate::js_number::number).unwrap_or(f64::NAN)
}
pub(super) fn truth(value: &Value) -> bool {
    crate::settings::truthy(value)
}
pub(super) fn id(value: &Value) -> u32 {
    n(Some(value)) as u32
}
pub(super) fn default_n(value: &Value, key: &str, default: f64) -> f64 {
    value
        .get(key)
        .map(|value| n(Some(value)))
        .unwrap_or(default)
}
impl Evaluate<'_> {
    pub fn stage(&self) -> &Value {
        self.frame.action.stage()
    }
    pub fn start(&self) -> &Value {
        &self.frame.last.latest
    }
    pub fn block(&self) -> &Value {
        &self.frame.last.block
    }
    pub fn packet(&self, name: &str) -> &Value {
        self.frame
            .last
            .packets
            .get(name)
            .map(AsRef::as_ref)
            .unwrap_or(&Value::Null)
    }
    pub fn in_action(&self) -> bool {
        self.frame.action.in_action()
    }
    pub fn current(&self) -> u32 {
        self.frame.action.current_skill()
    }
    #[inline]
    pub fn job(&self) -> u32 {
        match &self.frame.action {
            ActionFrame::Live(l) => l.player.job,
            _ => id(&self.frame.player["job"]),
        }
    }
    #[inline]
    pub fn player_aspd(&self) -> f64 {
        match &self.frame.action {
            ActionFrame::Live(l) => l.player.aspd,
            _ => n(self.frame.player.get("aspd")),
        }
    }
    #[inline]
    pub fn player_stamina(&self) -> f64 {
        match &self.frame.action {
            ActionFrame::Live(l) => l.player.stamina,
            _ => n(self.frame.player.get("stamina")),
        }
    }
    #[inline]
    pub fn player_has_weapon(&self) -> bool {
        match &self.frame.action {
            ActionFrame::Live(l) => l.player.has_weapon,
            _ => truth(&self.frame.player["inven"]["weapon"]),
        }
    }
    #[inline]
    pub fn player_game_id(&self) -> u64 {
        match &self.frame.action {
            ActionFrame::Live(l) => l.player.game_id,
            _ => self.frame.player["gameId"].as_u64().unwrap_or(0),
        }
    }
    #[inline]
    pub fn player_template_id(&self) -> i32 {
        match &self.frame.action {
            ActionFrame::Live(l) => l.player.template_id as i32,
            _ => {
                let num = n(self.frame.player.get("templateId"));
                if num.is_finite() {
                    num.trunc().rem_euclid(4294967296.) as u32 as i32
                } else {
                    0
                }
            }
        }
    }
    #[inline]
    pub fn block_time(&self) -> f64 {
        match &self.frame.action {
            ActionFrame::Live(l) => l.last.block_time,
            _ => n(self.block().get("_time")),
        }
    }
    #[inline]
    pub fn start_loc(&self) -> Option<Vec3> {
        match &self.frame.action {
            ActionFrame::Live(l) => l.last.latest_loc,
            _ => {
                let start = &self.start()["loc"];
                truth(start).then(|| Vec3 {
                    x: n(start.get("x")),
                    y: n(start.get("y")),
                    z: n(start.get("z")),
                })
            }
        }
    }
    #[inline]
    pub fn start_w(&self) -> f64 {
        match &self.frame.action {
            ActionFrame::Live(l) => l.last.latest_w,
            _ => n(self.start().get("w")),
        }
    }
    #[inline]
    pub fn c_start_skill_moving(&self) -> bool {
        match &self.frame.action {
            ActionFrame::Live(l) => l.last.c_start_skill_moving,
            _ => truth(&self.packet("C_START_SKILL")["moving"]),
        }
    }
    #[inline]
    pub fn instance_endpoint0(&self, skill: u32) -> Option<Vec3> {
        match &self.frame.action {
            ActionFrame::Live(l) => {
                (l.last.instance_skill_id == skill).then_some(l.last.instance_endpoint0).flatten()
            }
            _ => {
                let packet = self.packet("C_START_INSTANCE_SKILL");
                if packet["skill"]["id"].is_number() && id(&packet["skill"]["id"]) == skill {
                    packet["endpoints"]
                        .as_array()
                        .filter(|values| !values.is_empty())
                        .map(|values| {
                            let v = &values[0];
                            if truth(v) {
                                Vec3 {
                                    x: n(v.get("x")),
                                    y: n(v.get("y")),
                                    z: n(v.get("z")),
                                }
                            } else {
                                Vec3 { x: 0., y: 0., z: 0. }
                            }
                        })
                } else {
                    None
                }
            }
        }
    }
    fn policy(&self, skill: u32) -> hardcoded::Context {
        hardcoded::Context {
            job: self.job(),
            active_skill: self.current(),
            stamina: self.player_stamina(),
            warrior_buff: self.effects.has_warrior_buff(),
            notimeline: self
                .tables
                .typed(skill)
                .is_some_and(|t| t.is_notimeline),
        }
    }
    pub fn supported(&self, skill: u32) -> bool {
        if let Some(supported) = self.policy(skill).supported(skill) {
            return supported;
        }
        !self.tables.disabled(skill) && self.tables.typed(skill).is_some()
    }
    pub fn retry_count(&self, skill: u32) -> u32 {
        let count = self.policy(skill).retry_count(skill);
        if count == -1 {
            4
        } else {
            count as u32
        }
    }
    pub fn retry_delay(&self, skill: u32) -> u64 {
        self.policy(skill).retry_delay(skill)
    }
    pub fn allow_future_retry(&self, skill: u32) -> bool {
        self.policy(skill).allow_future_retry(skill)
    }
    pub fn animation_length_non_dash(
        tables: &Tables,
        job: u32,
        skill: u32,
        stage: usize,
        real: f64,
    ) -> Result<Option<f64>> {
        if job == 9 && skill / 10000 == 21 {
            return Ok(Some(1950.0));
        }
        let Some(typed) = tables.typed(skill) else {
            return Ok(Some(-1.));
        };
        if typed.is_dash {
            return Ok(None);
        }
        if typed.is_moving_charge {
            let length = typed
                .charge_stages
                .get(stage)
                .context("Missing moving-charge stage")?;
            return Ok(Some(length.duration / real));
        }
        if typed.should_not_use_length {
            let length = typed.stage_count;
            if length != 0 && stage + 1 != length {
                return Ok(Some(
                    typed.anim_lengths.get(stage).copied().unwrap_or(f64::NAN) / real,
                ));
            }
            return Ok(Some(-1.));
        }
        Ok(Some(
            if let Some(scalar) = typed.scalar_anim_length {
                scalar
            } else {
                typed.anim_lengths.get(stage).copied().unwrap_or(f64::NAN)
            } / real,
        ))
    }
    pub fn animation_length(&self, skill: u32, stage: usize, real: f64) -> Result<f64> {
        if let Some(length) =
            Self::animation_length_non_dash(self.tables, self.job(), skill, stage, real)?
        {
            return Ok(length);
        }
        let typed = self
            .tables
            .typed(skill)
            .context("Missing dash skill metadata")?;
        let (dx, dy) = if let ActionFrame::Live(l) = &self.frame.action {
            let lx = l.last.latest_loc.map_or(f64::NAN, |v| v.x);
            let ly = l.last.latest_loc.map_or(f64::NAN, |v| v.y);
            let dx_v = l.last.latest_dest.map_or(f64::NAN, |v| v.x);
            let dy_v = l.last.latest_dest.map_or(f64::NAN, |v| v.y);
            (lx - dx_v, ly - dy_v)
        } else {
            let start = self.start();
            (
                n(start["loc"].get("x")) - n(start["dest"].get("x")),
                n(start["loc"].get("y")) - n(start["dest"].get("y")),
            )
        };
        Ok(((dx * dx + dy * dy).sqrt().abs() + 25.) * 1000.
            / typed.anim_length_number
            / real)
    }
    pub fn stage_count(&self, skill: u32) -> usize {
        self.tables
            .typed(skill)
            .map(|t| t.stage_count)
            .unwrap_or(0)
    }
    pub fn animation_all(&self, skill: u32, real: f64, count: Option<usize>) -> Result<f64> {
        let count = count.unwrap_or_else(|| self.stage_count(skill));
        anyhow::ensure!(count <= 4096, "Unreasonable prediction stage count");
        let mut total = 0.;
        for stage in 0..count {
            total += self.animation_length(skill, stage, real)?;
        }
        Ok(total)
    }
    pub fn speed_for(
        tables: &Tables,
        effects_store: &Effects,
        _patch: u32,
        _job: u32,
        aspd: f64,
        skill: u32,
    ) -> Result<Speed> {
        let typed = tables.typed(skill);
        let effects = effects_store.applied_typed(skill)?;
        let mut real = if typed.as_ref().is_some_and(|t| t.fixed_speed) {
            1.
        } else {
            aspd
        };
        let mut stage = real;
        let mut projectile = real;
        let (mut fixed, mut not_fixed) = (1., aspd);
        if typed.as_ref().is_some_and(|t| t.is_moving_speed_kind) {
            real = aspd;
        }
        let moving = typed.as_ref().is_some_and(|t| t.is_moving_charge);
        let scale = effects.abnorm_speed * effects.passive_speed;
        if !moving {
            stage *= scale;
        }
        real *= scale;
        projectile *= scale;
        fixed *= scale;
        not_fixed *= scale;
        let noct = effects.noct;
        real *= noct;
        stage *= noct;
        projectile *= noct;
        fixed *= noct;
        not_fixed *= noct;
        if moving {
            let charge = effects.charge_speed;
            real += charge;
            projectile += charge;
            fixed += charge;
            not_fixed += charge;
            projectile *= typed.as_ref().map(|t| t.time_rate).unwrap_or(f64::NAN);
        }
        if typed.as_ref().is_some_and(|t| t.lockon) {
            stage = 1.;
        }
        Ok(Speed {
            real,
            stage,
            projectile,
            fixed,
            not_fixed,
        })
    }
    pub fn speed(&self, skill: u32) -> Result<Speed> {
        Self::speed_for(
            self.tables,
            self.effects,
            self.frame.patch,
            self.job(),
            self.player_aspd(),
            skill,
        )
    }
    pub fn skill_delay(&self, skill: u32, request: Request) -> Result<u64> {
        let delay = self.policy(skill).skill_delay(skill);
        if delay != 0 {
            return Ok(delay);
        }
        let typed = self
            .tables
            .typed(skill)
            .context("Unknown skill delay metadata")?;
        let kind = typed.type_id;
        if kind == 29
            || (request.press == Some(true) && kind == 25 && self.job() != 9)
            || kind == 30 && typed.lockon
        {
            return Ok(30);
        }
        if self.job() == 1 && [3, 46].contains(&kind) && request.press == Some(true) {
            return Ok(5);
        }
        Ok(0)
    }
    pub fn action_stage_delay(&self, skill: u32) -> u64 {
        if self.job() == 2 && [170100, 170200, 170300].contains(&skill) {
            30
        } else {
            0
        }
    }
    pub fn can_cast_plan(&self, plan: &Plan, request: Request) -> Result<Option<i32>> {
        self.can_cast_inner(
            plan.skill.unwrap_or(0),
            plan.has("noAction"),
            plan.has("charge"),
            plan.has("failed"),
            plan.kind,
            request,
            false,
        )
    }
    pub fn can_cast_plan_ignoring_cooldown(
        &self,
        plan: &Plan,
        request: Request,
    ) -> Result<Option<i32>> {
        self.can_cast_inner(
            plan.skill.unwrap_or(0),
            plan.has("noAction"),
            plan.has("charge"),
            plan.has("failed"),
            plan.kind,
            request,
            true,
        )
    }
    pub fn can_cast(&self, plan: &Value, request: Request) -> Result<Option<i32>> {
        self.can_cast_inner(
            id(&plan["skillId"]),
            truth(&plan["noAction"]),
            truth(&plan["charge"]),
            truth(&plan["failed"]),
            plan.get("type").and_then(Value::as_i64).map(|v| v as i32),
            request,
            false,
        )
    }
    #[allow(clippy::too_many_arguments)]
    fn can_cast_inner(
        &self,
        skill: u32,
        no_action: bool,
        charge: bool,
        failed: bool,
        kind_opt: Option<i32>,
        request: Request,
        ignore_cooldown: bool,
    ) -> Result<Option<i32>> {
        let Some(typed) = self.tables.typed(skill) else {
            return Ok(Some(-5));
        };
        let override_code = self.policy(skill).cast_override();
        if override_code != -1 {
            return Ok(Some(override_code));
        }
        let kind = kind_opt.map(f64::from).unwrap_or(f64::NAN);
        let current_typed = self.tables.typed(self.current());
        // Rhythmic Blows (260100 to 260107): the server starts the next blow for any input it gets,
        // even while one still plays, and the game sends the next input by itself while the key is
        // down. -17 also keeps an early one from being sent, so that one press is one blow.
        if self.job() == 10 && skill / 10000 == 26 && self.in_action() {
            let opens = match self.current() {
                260100 => Some(300.),
                260102..=260106 => current_typed.as_ref().map(|c| c.cancels.rear_start - 80.),
                // The one after the finisher has no rear cancel.
                260107 => current_typed.as_ref().map(|c| c.cancels.pending_start - 80.),
                _ => None,
            };
            let elapsed = (self.now as f64 - self.frame.action.stage_time())
                * self.frame.action.speed_real();
            if opens.is_some_and(|opens| elapsed < opens) {
                return Ok(Some(-17));
            }
        }
        let moving = !no_action
            && typed.keep_moving_charge
            && current_typed.as_ref().is_some_and(|c| c.is_moving_charge);
        if !moving {
            anyhow::ensure!(
                typed.has_categories_array,
                "Skill metadata is missing categories"
            );
            for &category in typed.categories.iter() {
                if !self.effects.category_enabled(category) {
                    return Ok(Some(-11));
                }
            }
        }
        if !ignore_cooldown {
            if (self.frame.cooldown)(skill, request.original)? {
                return Ok(Some(-12));
            }
            if self.job() == 9 {
                let family = skill / 10000;
                let level = (skill / 100) % 100;
                for &(base, sub) in typed.apply_cooldown.iter() {
                    if base != family {
                        continue;
                    }
                    let owner = base * 10000 + level * 100 + sub;
                    if owner == skill {
                        continue;
                    }
                    if self.tables.typed(owner).is_some_and(|t| t.type_id == 40)
                        && (self.frame.cooldown)(owner, Some(owner))?
                    {
                        return Ok(Some(-12));
                    }
                }
            }
        }
        if !typed.no_need_weapon && !self.player_has_weapon() {
            return Ok(Some(-13));
        }
        let crowd = (self.frame.crowd_control)(skill)?;
        if crowd != 0 {
            return Ok(Some(crowd));
        }
        if kind != 5. && typed.type_id_num == 27. {
            return Ok(Some(-27));
        }
        let raw_start = self.frame.action.stage_time();
        let start = if raw_start.is_finite() { raw_start } else { 0. };
        let raw_block = self.block_time();
        let block = if raw_block.is_finite() { raw_block } else { 0. };
        if typed.only_after_defence_success
            && (start > block || !self.in_action())
            && !(self.frame.shield_counter)(skill)
        {
            return Ok(Some(-17));
        }
        let effects = self.effects.applied_typed(skill)?;
        let short = typed.resource_st + effects.stamina - self.player_stamina();
        let too_short = if self.job() == 5 && skill / 10000 == 34 {
            self.effects.wind_walk.too_short(short)
        } else {
            short > 0.
        };
        if too_short {
            return Ok(Some(-14));
        }
        if self.job() == 4 && skill == 360120 {
            return Ok(Some(-16));
        }
        if !charge
            && request.press == Some(false)
            && (no_action || skill != self.current())
            && !current_typed.as_ref().is_some_and(|c| c.type_id == 7)
        {
            return Ok(Some(-15));
        }
        if typed.keep_moving_charge && !current_typed.as_ref().is_some_and(|c| c.type_id == 25) {
            return Ok(Some(-18));
        }
        if typed.is_nocasting {
            return Ok(Some(-4));
        }
        if no_action {
            return Ok(Some(-1));
        }
        if charge {
            return Ok(Some(-2));
        }
        if typed.is_notimeline {
            return Ok(Some(-3));
        }
        if failed {
            return Ok(Some(-5));
        }
        if self.current() != 0 && current_typed.as_ref().is_some_and(|c| c.is_notimeline) {
            return Ok(Some(-6));
        }
        if self.frame.action.in_special_action() && typed.type_id_num != 27. {
            return Ok(Some(-7));
        }
        Ok(kind_opt)
    }
    pub fn pending(elapsed: f64, cancels: &Value) -> bool {
        let start = default_n(cancels, "pendingStartTime", -1.);
        let end = default_n(cancels, "pendingEndTime", -1.);
        start != -1. && !(elapsed < start) && !(end != -1. && elapsed > end)
    }
    pub fn front(elapsed: f64, cancels: &Value) -> bool {
        let front = default_n(cancels, "front", -1.);
        front != -1. && !(elapsed < front)
    }
    pub fn rear(elapsed: f64, cancels: &Value) -> bool {
        let start = default_n(cancels, "rearStartTime", -1.);
        let end = default_n(cancels, "rearEndTime", -1.);
        start != -1. && !(elapsed < start) && !(end != -1. && elapsed > end)
    }
    pub fn cancel_with_type(&self, skill: u32, kind: u32) -> Option<bool> {
        if !self.in_action() {
            return None;
        }
        let typed = self.tables.typed(skill);
        let front = typed.as_deref().map_or(-1.0, |t| t.cancels.front);
        let elapsed = (self.now as f64 - self.frame.action.stage_time())
            * self.frame.action.speed_real();
        match kind {
            1 => Some(typed.as_deref().is_some_and(|t| t.type_id_num == 30.)),
            2 => Some(front != -1. && front > elapsed && self.frame.action.stage_num_f64() == 0.),
            _ => None,
        }
    }
    pub fn wiggle(&self) -> f64 {
        if self.job() == 9 {
            return self.frame.ping_avg;
        }
        if self.frame.toolbox {
            80. + self.frame.jitter
        } else {
            self.frame.jitter
        }
    }
    pub fn calculate_time(
        &self,
        cancel: f64,
        elapsed: f64,
        real: f64,
        skill: Option<u32>,
        count: Option<usize>,
        wiggle: bool,
    ) -> Result<f64> {
        let wiggle = if wiggle { self.wiggle() } else { 0. };
        // Not open yet: wait for exactly this. A hit that lands a little before it doesn't count,
        // because the server ignores a cast that comes too early and doesn't say so.
        let until = ((elapsed - cancel - wiggle) / real).floor() - 1.;
        if until < 0. {
            return Ok(until);
        }
        let explicit = skill.filter(|skill| *skill != 0);
        let count = if explicit.is_some() {
            count
        } else {
            Some((self.frame.action.stage_num_f64() + 1.).ceil().max(0.) as usize)
        };
        let skill = explicit.unwrap_or_else(|| self.current());
        let anim_all = self.animation_all(skill, 1., count)?;
        let typed = self.tables.typed(skill);
        let targeting = if self.job() == 9 {
            &[][..]
        } else {
            typed.as_deref().map(|t| t.targeting.as_ref()).unwrap_or(&[])
        };
        let total_len = 2 + targeting.len();
        if total_len <= 16 {
            let mut candidates = [0.0f64; 16];
            candidates[0] = cancel;
            candidates[1] = anim_all;
            for (i, &t) in targeting.iter().enumerate() {
                candidates[2 + i] = t;
            }
            let cands = &candidates[..total_len];
            let mut mapped = [0.0f64; 16];
            for (i, &c) in cands.iter().enumerate() {
                mapped[i] = (c - (elapsed - wiggle)).abs();
            }
            let mut sorted = mapped;
            sorted[..total_len].sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
            let pick = |dist: f64| {
                mapped[..total_len]
                    .iter()
                    .position(|v| *v == dist)
                    .map(|at| cands[at])
                    .unwrap_or(f64::NAN)
            };
            let first = pick(sorted[0]);
            let adjusted = ((elapsed - first - wiggle) / real).floor() - 1.;
            if if first == cancel {
                adjusted <= -wiggle
            } else {
                adjusted <= -8.
            } {
                for &dist in &sorted[..total_len] {
                    let value = ((elapsed - pick(dist) - wiggle) / real).floor() - 1.;
                    if value >= 0. {
                        return Ok(value);
                    }
                }
                return Ok(0.);
            }
            return Ok(adjusted);
        }
        let mut candidates = Vec::with_capacity(total_len);
        candidates.push(cancel);
        candidates.push(anim_all);
        candidates.extend_from_slice(targeting);
        let mapped: Vec<_> = candidates
            .iter()
            .map(|candidate| (candidate - (elapsed - wiggle)).abs())
            .collect();
        let mut sorted = mapped.clone();
        sorted.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        let candidate = |distance: f64| {
            mapped
                .iter()
                .position(|value| *value == distance)
                .and_then(|at| candidates.get(at))
                .copied()
                .unwrap_or(f64::NAN)
        };
        let first = candidate(*sorted.first().unwrap_or(&f64::NAN));
        let adjusted = ((elapsed - first - wiggle) / real).floor() - 1.;
        if if first == cancel {
            adjusted <= -wiggle
        } else {
            adjusted <= -8.
        } {
            for distance in sorted {
                let value = ((elapsed - candidate(distance) - wiggle) / real).floor() - 1.;
                if value >= 0. {
                    return Ok(value);
                }
            }
            return Ok(0.);
        }
        Ok(adjusted)
    }
}
