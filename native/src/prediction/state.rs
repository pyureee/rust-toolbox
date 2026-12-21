//! Action, last-packet, cooldown, crowd-control and position classes from PR.
//! Resolver/effects inputs are required contracts, not fallback implementations.
use super::{
    effects::AppliedEffects,
    skills::evaluate::{LastFrame, Speed},
};
pub use crate::snapshot_value::SnapshotValue as CachedValue;
use crate::{
    library_state::Library,
    ports::Millis,
    runtime::{Owner, Runtime},
};
use anyhow::Result;
use serde_json::{json, Value};
use std::{
    borrow::Borrow,
    collections::{BTreeMap, HashMap, HashSet},
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Mutex, OnceLock,
    },
};
use toolbox_core::{
    CompiledDefinition, CowHookOutcome as C, Dispatch, FieldValue, FlatField, FlatReader,
    HookFilter, HookOptions, SkillId, Vec3,
};
#[derive(Clone, Copy, Debug)]
pub struct PlayerSnap {
    pub game_id: u64,
    pub template_id: u32,
    pub job: u32,
    pub aspd: f64,
    pub stamina: f64,
    pub has_weapon: bool,
}
#[derive(Clone, Copy, Debug)]
pub struct LastSnap {
    pub latest_loc: Option<Vec3>,
    pub latest_dest: Option<Vec3>,
    pub latest_w: f64,
    pub block_time: f64,
    pub c_start_skill_moving: bool,
    pub instance_skill_id: u32,
    pub instance_endpoint0: Option<Vec3>,
}
impl Default for LastSnap {
    fn default() -> Self {
        Self {
            latest_loc: None,
            latest_dest: None,
            latest_w: f64::NAN,
            block_time: 0.0,
            c_start_skill_moving: false,
            instance_skill_id: 0,
            instance_endpoint0: None,
        }
    }
}
pub struct Contracts {
    pub keep_moving_charge: Arc<dyn Fn(u32) -> bool + Send + Sync>,
    pub speed: Arc<dyn Fn(u32) -> Result<Value> + Send + Sync>,
    pub effects: Arc<dyn Fn(u32) -> Result<Value> + Send + Sync>,
    pub max_stack: Arc<dyn Fn(u32) -> Result<f64> + Send + Sync>,
}
type Cached = Arc<Mutex<CachedValue>>;
fn null_arc() -> Arc<Value> {
    static NULL: OnceLock<Arc<Value>> = OnceLock::new();
    NULL.get_or_init(|| Arc::new(Value::Null)).clone()
}
#[derive(Clone)]
enum LazyPacket {
    Value(Arc<Value>),
    Wire {
        def: Arc<CompiledDefinition>,
        bytes: Arc<[u8]>,
        cached: OnceLock<Arc<Value>>,
    },
}
impl LazyPacket {
    fn null() -> Self {
        Self::Value(null_arc())
    }
    fn wire(def: Arc<CompiledDefinition>, bytes: Arc<[u8]>) -> Self {
        Self::Wire {
            def,
            bytes,
            cached: OnceLock::new(),
        }
    }
    #[inline]
    fn value_ref(&self) -> &Value {
        match self {
            Self::Value(v) => v,
            Self::Wire { def, bytes, cached } => cached.get_or_init(|| {
                let parsed = def.parse(bytes).unwrap_or_default();
                Arc::new(Value::Object(crate::game_model::packet(&parsed)))
            }),
        }
    }
    #[inline]
    fn is_null(&self) -> bool {
        match self {
            Self::Value(v) => v.is_null(),
            Self::Wire { .. } => false,
        }
    }
}
pub type ActionSnap = Arc<ActionState>;
#[derive(Clone)]
pub struct ActionState {
    pub in_action: bool,
    pub in_special_action: bool,
    pub kept_moving_charge: Option<u64>,
    pub server_in_action: Option<bool>,
    last_stage: LazyPacket,
    last_end: LazyPacket,
    pub speed: Arc<Value>,
    pub effects: Arc<Value>,
    server_stage: LazyPacket,
    server_end: LazyPacket,
    pub has_last_stage: bool,
    pub last_stage_skill: u32,
    pub last_stage_skill_type: u8,
    pub last_stage_skill_raw: Option<SkillId>,
    pub last_stage_id: u32,
    pub last_stage_stage: u32,
    pub last_stage_speed: f64,
    pub last_stage_loc: Option<Vec3>,
    pub last_stage_w: f64,
    pub last_stage_time: f64,
    pub last_stage_stage_time: f64,
    last_stage_time_u64: Option<u64>,
    last_stage_stage_time_u64: Option<u64>,
    pub last_stage_push: bool,
    pub last_stage_has_anim_seq: bool,
    pub last_stage_is_stun: bool,
    pub has_last_end: bool,
    pub last_end_id: u32,
    pub last_end_time: f64,
    last_end_time_u64: Option<u64>,
    pub last_end_type: i32,
    pub last_end_loc: Option<Vec3>,
    pub has_server_stage: bool,
    pub server_stage_id: u32,
    pub server_stage_skill: u32,
    pub server_stage_speed: f64,
    pub server_stage_has_anim_seq: bool,
    pub server_stage_time: f64,
    server_stage_time_u64: Option<u64>,
    pub server_end_type: i32,
    pub server_end_skill: u32,
    server_end_time_u64: Option<u64>,
    pub speed_real: f64,
    pub speed_typed: Speed,
    pub has_speed: bool,
    pub effects_typed: AppliedEffects,
    pub has_effects: bool,
    cache: Option<Arc<Value>>,
}
fn stamp_times(raw: &Value, time: Option<u64>, stage_time: Option<u64>) -> Value {
    let mut v = raw.clone();
    if let Some(obj) = v.as_object_mut() {
        if let Some(t) = time {
            obj.insert("_time".into(), json!(t));
        }
        if let Some(st) = stage_time {
            obj.insert("_stageTime".into(), json!(st));
        }
    }
    v
}
fn extract_skill_id(val: &Value) -> Option<SkillId> {
    if !val.is_object() {
        return None;
    }
    let kind = val
        .get("type")
        .or_else(|| val.get("kind"))
        .and_then(Value::as_u64)
        .map(|v| (v as u8) & 0xf)
        .unwrap_or(1);
    let npc = crate::settings::truthy(val.get("npc").unwrap_or(&Value::Null));
    let hunting_zone_id = if npc && kind == 1 {
        val.get("huntingZoneId")
            .or_else(|| val.get("hunting_zone_id"))
            .and_then(Value::as_u64)
            .map(|v| (v as u16) & 0xfff)
            .unwrap_or(0)
    } else {
        0
    };
    let reserved = val
        .get("reserved")
        .and_then(Value::as_u64)
        .map(|v| (v as u32) & 0x7fff_ffff)
        .unwrap_or(0);
    Some(SkillId {
        npc,
        kind,
        hunting_zone_id,
        id: skill(val),
        has_unk: false,
        reserved,
    })
}
fn extract_vec3(val: &Value) -> Option<Vec3> {
    if !crate::settings::truthy(val) || !val.is_object() {
        return None;
    }
    Some(Vec3 {
        x: val.get("x").map(number).unwrap_or(f64::NAN),
        y: val.get("y").map(number).unwrap_or(f64::NAN),
        z: val.get("z").map(number).unwrap_or(f64::NAN),
    })
}
impl ActionState {
    #[inline]
    pub fn last_stage_value(&self) -> &Value {
        self.last_stage.value_ref()
    }
    #[inline]
    pub fn last_end_value(&self) -> &Value {
        self.last_end.value_ref()
    }
    #[inline]
    pub fn server_stage_value(&self) -> &Value {
        self.server_stage.value_ref()
    }
    #[inline]
    pub fn server_end_value(&self) -> &Value {
        self.server_end.value_ref()
    }
    #[inline]
    pub fn last_stage_id_opt(&self) -> Option<u32> {
        self.has_last_stage.then_some(self.last_stage_id)
    }
    #[inline]
    pub fn last_end_id_opt(&self) -> Option<u32> {
        self.has_last_end.then_some(self.last_end_id)
    }
    #[inline]
    pub fn server_stage_id_opt(&self) -> Option<u32> {
        self.has_server_stage.then_some(self.server_stage_id)
    }
    #[inline]
    pub fn last_stage_is_null(&self) -> bool {
        self.last_stage.is_null()
    }
    fn new() -> Self {
        let n = null_arc();
        Self {
            in_action: false,
            in_special_action: false,
            kept_moving_charge: None,
            server_in_action: None,
            last_stage: LazyPacket::null(),
            last_end: LazyPacket::null(),
            speed: n.clone(),
            effects: n,
            server_stage: LazyPacket::null(),
            server_end: LazyPacket::null(),
            has_last_stage: false,
            last_stage_skill: 0,
            last_stage_skill_type: 0,
            last_stage_skill_raw: None,
            last_stage_id: 0,
            last_stage_stage: 0,
            last_stage_speed: f64::NAN,
            last_stage_loc: None,
            last_stage_w: f64::NAN,
            last_stage_time: f64::NAN,
            last_stage_stage_time: f64::NAN,
            last_stage_time_u64: None,
            last_stage_stage_time_u64: None,
            last_stage_push: false,
            last_stage_has_anim_seq: false,
            last_stage_is_stun: false,
            has_last_end: false,
            last_end_id: 0,
            last_end_time: f64::NAN,
            last_end_time_u64: None,
            last_end_type: i32::MIN,
            last_end_loc: None,
            has_server_stage: false,
            server_stage_id: 0,
            server_stage_skill: 0,
            server_stage_speed: f64::NAN,
            server_stage_has_anim_seq: false,
            server_stage_time: f64::NAN,
            server_stage_time_u64: None,
            server_end_type: i32::MIN,
            server_end_skill: 0,
            server_end_time_u64: None,
            speed_real: f64::NAN,
            speed_typed: Speed {
                real: f64::NAN,
                stage: f64::NAN,
                projectile: f64::NAN,
                fixed: f64::NAN,
                not_fixed: f64::NAN,
            },
            has_speed: false,
            effects_typed: AppliedEffects::UNSET,
            has_effects: false,
            cache: None,
        }
    }
    fn to_value(&self) -> Value {
        let speed_val = if !self.speed.is_null() {
            (*self.speed).clone()
        } else if self.has_speed {
            self.speed_typed.value()
        } else {
            Value::Null
        };
        let effects_val = if !self.effects.is_null() {
            (*self.effects).clone()
        } else if self.has_effects {
            self.effects_typed.to_value()
        } else {
            Value::Null
        };
        json!({
            "inAction": self.in_action,
            "lastStage": stamp_times(self.last_stage.value_ref(), self.last_stage_time_u64, self.last_stage_stage_time_u64),
            "lastEnd": stamp_times(self.last_end.value_ref(), self.last_end_time_u64, None),
            "speed": speed_val,
            "effects": effects_val,
            "inSpecialAction": self.in_special_action,
            "keptMovingCharge": self.kept_moving_charge,
            "serverInAction": self.server_in_action,
            "serverStage": stamp_times(self.server_stage.value_ref(), self.server_stage_time_u64, None),
            "serverEnd": stamp_times(self.server_end.value_ref(), self.server_end_time_u64, None),
        })
    }
    fn shared(&mut self) -> Arc<Value> {
        if let Some(cached) = &self.cache {
            return cached.clone();
        }
        let shared = Arc::new(self.to_value());
        self.cache = Some(shared.clone());
        shared
    }
}
struct PositionState {
    enabled: bool,
    has_reaction: bool,
    reaction: Vec3,
    has_last_update: bool,
    last_update: Vec3,
    w: f64,
    cache: Option<Arc<Value>>,
}
impl PositionState {
    fn new() -> Self {
        Self {
            enabled: true,
            has_reaction: false,
            reaction: Vec3 { x: 0., y: 0., z: 0. },
            has_last_update: false,
            last_update: Vec3 { x: 0., y: 0., z: 0. },
            w: 0.,
            cache: None,
        }
    }
    fn reaction_json(&self) -> Value {
        if self.has_reaction {
            json!({"x": self.reaction.x, "y": self.reaction.y, "z": self.reaction.z})
        } else {
            json!({})
        }
    }
    fn last_update_json(&self) -> Value {
        if self.has_last_update {
            json!({"x": self.last_update.x, "y": self.last_update.y, "z": self.last_update.z})
        } else {
            json!({})
        }
    }
    fn to_snapshot_value(&self) -> Value {
        json!({
            "enabled": self.enabled,
            "reaction": self.reaction_json(),
            "w": self.w,
            "lastUpdate": self.last_update_json(),
        })
    }
    fn shared(&mut self) -> Arc<Value> {
        if let Some(cached) = &self.cache {
            return cached.clone();
        }
        let reaction = self.reaction_json();
        let shared = Arc::new(json!({
            "enabled": self.enabled,
            "reaction": reaction,
            "loc": reaction,
            "w": self.w,
            "lastUpdate": self.last_update_json(),
        }));
        self.cache = Some(shared.clone());
        shared
    }
}
enum LazySlot {
    Raw {
        raw: Arc<Value>,
        time: u64,
        name: Option<Arc<str>>,
    },
    Wire {
        def: Arc<CompiledDefinition>,
        bytes: Arc<[u8]>,
        time: u64,
        name: Option<Arc<str>>,
    },
    Cached(Cached),
}
impl LazySlot {
    fn materialize(&mut self) -> Cached {
        match self {
            Self::Cached(c) => c.clone(),
            Self::Raw { raw, time, name } => {
                let mut v = (**raw).clone();
                if let Some(obj) = v.as_object_mut() {
                    obj.insert("_time".into(), json!(*time));
                    if let Some(n) = name {
                        obj.insert("_name".into(), json!(n.as_ref()));
                    }
                }
                let c = cached(v);
                *self = Self::Cached(c.clone());
                c
            }
            Self::Wire {
                def,
                bytes,
                time,
                name,
            } => {
                let parsed = def.parse(bytes).unwrap_or_default();
                let mut v = Value::Object(crate::game_model::packet(&parsed));
                if let Some(obj) = v.as_object_mut() {
                    obj.insert("_time".into(), json!(*time));
                    if let Some(n) = name {
                        obj.insert("_name".into(), json!(n.as_ref()));
                    }
                }
                let c = cached(v);
                *self = Self::Cached(c.clone());
                c
            }
        }
    }
    fn snapshot_value(&self) -> Value {
        match self {
            Self::Cached(c) => c.lock().unwrap().clone(),
            Self::Raw { raw, time, name } => {
                let mut v = (**raw).clone();
                if let Some(obj) = v.as_object_mut() {
                    obj.insert("_time".into(), json!(*time));
                    if let Some(n) = name {
                        obj.insert("_name".into(), json!(n.as_ref()));
                    }
                }
                v
            }
            Self::Wire {
                def,
                bytes,
                time,
                name,
            } => {
                let parsed = def.parse(bytes).unwrap_or_default();
                let mut v = Value::Object(crate::game_model::packet(&parsed));
                if let Some(obj) = v.as_object_mut() {
                    obj.insert("_time".into(), json!(*time));
                    if let Some(n) = name {
                        obj.insert("_name".into(), json!(n.as_ref()));
                    }
                }
                v
            }
        }
    }
}
struct Last {
    next_slot: u64,
    slots: HashMap<u64, LazySlot>,
    packets: BTreeMap<Arc<str>, u64>,
    skills: BTreeMap<u32, u64>,
    latest: u64,
    latest_name: Option<Arc<str>>,
    instant: LazySlot,
    location: LazySlot,
    block: LazySlot,
    snap: LastSnap,
    skill_list: Arc<Value>,
    passives: Arc<Value>,
    passives_set: Arc<HashSet<Box<str>>>,
    frame_cache: Option<Arc<LastFrame>>,
    external_handles: bool,
}
impl Last {
    fn new() -> Self {
        let blank_slot = || LazySlot::Cached(cached(json!({"_time": 0})));
        let mut slots = HashMap::new();
        slots.insert(0, blank_slot());
        Self {
            next_slot: 1,
            slots,
            packets: BTreeMap::new(),
            skills: BTreeMap::new(),
            latest: 0,
            latest_name: None,
            instant: blank_slot(),
            location: blank_slot(),
            block: blank_slot(),
            snap: LastSnap::default(),
            skill_list: Arc::new(json!({"skills":{},"passives":{}})),
            passives: Arc::new(json!({})),
            passives_set: Arc::new(HashSet::new()),
            frame_cache: None,
            external_handles: false,
        }
    }
    fn materialize_id(&mut self, slot_id: u64) -> Cached {
        self.slots
            .get_mut(&slot_id)
            .expect("Valid last slot")
            .materialize()
    }
    fn prune_slots(&mut self) {
        if self.slots.len() <= self.packets.len() + self.skills.len() + 16 {
            return;
        }
        let latest = self.latest;
        let packets = &self.packets;
        let skills = &self.skills;
        self.slots.retain(|&id, _| {
            id == latest
                || packets.values().any(|&v| v == id)
                || skills.values().any(|&v| v == id)
        });
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CooldownSource {
    Start,
    Decrease,
    Crest,
}
impl CooldownSource {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Start => "start",
            Self::Decrease => "decrease",
            Self::Crest => "crest",
        }
    }
}
#[derive(Clone, Copy, Debug)]
pub struct CooldownSnap {
    pub time: f64,
    pub cooldown: f64,
    pub source: CooldownSource,
    pub fake: bool,
    pub is_reset: bool,
}
#[derive(Clone, Copy)]
struct CooldownFast {
    time: f64,
    cooldown: f64,
    used_stacks: f64,
    next_stack_cooldown: f64,
    has_used_stacks: bool,
    source: CooldownSource,
    fake: bool,
    is_reset: bool,
}
struct State {
    action: Arc<ActionState>,
    last: Last,
    cooldowns: BTreeMap<u32, Cached>,
    cooldown_fast: HashMap<u32, CooldownFast>,
    server: BTreeMap<u32, Cached>,
    server_fast: HashMap<u32, CooldownFast>,
    position: PositionState,
    timer: Option<u64>,
    feared: bool,
}
pub struct Core {
    state: Mutex<State>,
    passives_version: AtomicU64,
    pub library: Arc<Library>,
    view: Contracts,
    speed_typed: OnceLock<Arc<dyn Fn(u32) -> Result<Speed> + Send + Sync>>,
    typed_effects: OnceLock<Arc<dyn Fn(u32) -> Result<AppliedEffects> + Send + Sync>>,
    shared_effects: OnceLock<Arc<dyn Fn(u32) -> Result<Arc<Value>> + Send + Sync>>,
    enabled: OnceLock<Arc<dyn Fn() -> bool + Send + Sync>>,
    runtime: Runtime,
    owner: Owner,
    wall: Millis,
}
fn number(value: &Value) -> f64 {
    if value.is_null() {
        f64::NAN
    } else {
        crate::js_number::number(value)
    }
}
fn id(value: &Value) -> u32 {
    value.as_u64().unwrap_or(0) as u32
}
fn skill(value: &Value) -> u32 {
    id(value.get("id").unwrap_or(value))
}
fn options(order: f64, fake: Option<bool>) -> HookOptions {
    HookOptions {
        order,
        filter: HookFilter {
            fake,
            ..Default::default()
        },
        once: false,
    }
}
fn cached(value: Value) -> Cached {
    Arc::new(Mutex::new(value.into()))
}
fn field_vec3(fields: &BTreeMap<String, FieldValue>, key: &str) -> Option<Vec3> {
    match fields.get(key) {
        Some(FieldValue::Vec3(v) | FieldValue::Vec3fa(v)) => Some(*v),
        _ => None,
    }
}
fn field_f64(fields: &BTreeMap<String, FieldValue>, key: &str) -> Option<f64> {
    match fields.get(key) {
        Some(FieldValue::Angle(v) | FieldValue::Double(v)) => Some(*v),
        Some(FieldValue::Float(v)) => Some(f64::from(*v)),
        Some(FieldValue::Int32(v)) => Some(f64::from(*v)),
        Some(FieldValue::UInt32(v)) => Some(f64::from(*v)),
        Some(FieldValue::Int16(v)) => Some(f64::from(*v)),
        Some(FieldValue::UInt16(v)) => Some(f64::from(*v)),
        Some(FieldValue::Byte(v)) => Some(f64::from(*v)),
        Some(FieldValue::Int64(v)) => Some(*v as f64),
        Some(FieldValue::UInt64(v)) => Some(*v as f64),
        _ => None,
    }
}
fn field_skill_id(fields: &BTreeMap<String, FieldValue>, key: &str) -> u32 {
    match fields.get(key) {
        Some(FieldValue::SkillId(s) | FieldValue::SkillId32(s)) => s.id,
        Some(v) => v.as_u64().unwrap_or(0) as u32,
        None => 0,
    }
}
impl Core {
    pub fn bind_speed_typed(&self, f: Arc<dyn Fn(u32) -> Result<Speed> + Send + Sync>) {
        let _ = self.speed_typed.set(f);
    }
    pub fn bind_typed_effects(&self, f: Arc<dyn Fn(u32) -> Result<AppliedEffects> + Send + Sync>) {
        let _ = self.typed_effects.set(f);
    }
    pub fn bind_shared_effects(&self, f: Arc<dyn Fn(u32) -> Result<Arc<Value>> + Send + Sync>) {
        let _ = self.shared_effects.set(f);
    }
    pub fn bind_enabled(&self, f: Arc<dyn Fn() -> bool + Send + Sync>) {
        let _ = self.enabled.set(f);
    }
    fn position_active(&self) -> bool {
        self.enabled.get().is_none_or(|f| f())
    }
    pub fn reset_character(&self) {
        let previous = {
            let mut state = self.state.lock().unwrap();
            state.action = Arc::new(ActionState::new());
            state.last = Last::new();
            state.cooldowns.clear();
            state.cooldown_fast.clear();
            state.server.clear();
            state.server_fast.clear();
            state.position = PositionState::new();
            state.feared = false;
            state.timer.take()
        };
        if let Some(timer) = previous {
            self.runtime.clone().cancel_timer(timer);
        }
        self.passives_version.fetch_add(1, Ordering::AcqRel);
    }
    pub fn install(
        runtime: &mut Runtime,
        owner: &Owner,
        dispatch: &mut Dispatch,
        library: Arc<Library>,
        wall: Millis,
        view: Contracts,
    ) -> Result<Arc<Self>> {
        let core = Arc::new(Self {
            state: Mutex::new(State {
                action: Arc::new(ActionState::new()),
                last: Last::new(),
                cooldowns: BTreeMap::new(),
                cooldown_fast: HashMap::new(),
                server: BTreeMap::new(),
                server_fast: HashMap::new(),
                position: PositionState::new(),
                timer: None,
                feared: false,
            }),
            passives_version: AtomicU64::new(0),
            library,
            view,
            speed_typed: OnceLock::new(),
            typed_effects: OnceLock::new(),
            shared_effects: OnceLock::new(),
            enabled: OnceLock::new(),
            runtime: runtime.clone(),
            owner: owner.clone(),
            wall,
        });
        for name in ["S_ACTION_STAGE", "S_ACTION_END", "S_EACH_SKILL_RESULT"] {
            let version = core.library.packet.get(name, None)?;
            let layout = dispatch.flat_layout(name, Some(version))?;
            let f_game_id = layout.as_deref().and_then(|l| l.field("gameId"));
            let f_skill = layout.as_deref().and_then(|l| l.field("skill"));
            let f_stage = layout.as_deref().and_then(|l| l.field("stage"));
            let f_id = layout.as_deref().and_then(|l| l.field("id"));
            let f_speed = layout.as_deref().and_then(|l| l.field("speed"));
            let f_loc = layout.as_deref().and_then(|l| l.field("loc"));
            let f_w = layout.as_deref().and_then(|l| l.field("w"));
            let f_push = layout.as_deref().and_then(|l| l.field("push"));
            let f_type = layout.as_deref().and_then(|l| l.field("type"));
            let a_anim_seq = layout.as_deref().and_then(|l| l.array("animSeq"));
            let af_anim_dur = layout
                .as_deref()
                .and_then(|l| l.array_field("animSeq", "duration"));
            let f_react_enable = layout.as_deref().and_then(|l| l.field("reaction.enable"));
            let f_source = layout.as_deref().and_then(|l| l.field("source"));
            let f_target = layout.as_deref().and_then(|l| l.field("target"));
            for (server, order, fake) in [(false, 95.0, None), (true, -100.0, Some(false))] {
                let core = core.clone();
                runtime.hook_lazy_readonly(
                    owner,
                    dispatch,
                    name,
                    version,
                    options(order, fake),
                    move |dispatch, view, _, _| {
                        if name == "S_EACH_SKILL_RESULT" {
                            if let Some(r) = view.flat() {
                                let enabled = f_react_enable
                                    .and_then(|f| r.read_bool(f))
                                    .unwrap_or(false);
                                if !enabled
                                    || f_source
                                        .and_then(|f| r.read_u64(f))
                                        .is_some_and(|id| core.library.is_me(id))
                                    || !f_target
                                        .and_then(|f| r.read_u64(f))
                                        .is_some_and(|id| core.library.is_me(id))
                                {
                                    return None;
                                }
                            }
                            let fields = match view.parsed(dispatch) {
                                Ok(fields) => fields,
                                Err(error) => {
                                    core.runtime
                                        .record_error(format!("PR action {name}: {error:#}"));
                                    return None;
                                }
                            };
                            let reaction_enabled = fields
                                .get("reaction")
                                .and_then(FieldValue::as_object)
                                .and_then(|r| r.get("enable"))
                                .is_some_and(|v| matches!(v, FieldValue::Bool(true)));
                            if !reaction_enabled
                                || fields
                                    .get("source")
                                    .and_then(FieldValue::as_u64)
                                    .is_some_and(|id| core.library.is_me(id))
                                || !fields
                                    .get("target")
                                    .and_then(FieldValue::as_u64)
                                    .is_some_and(|id| core.library.is_me(id))
                            {
                                return None;
                            }
                            let shared =
                                crate::game_model::shared_packet(dispatch, version, fields);
                            if let Err(error) = core.action(dispatch, name, shared, server) {
                                core.runtime
                                    .record_error(format!("PR action {name}: {error:#}"));
                            }
                            return None;
                        }
                        if let (Some(r), Some(def)) = (view.flat(), view.compiled(dispatch)) {
                            if !f_game_id
                                .and_then(|f| r.read_u64(f))
                                .is_some_and(|id| core.library.is_me(id))
                            {
                                return None;
                            }
                            let bytes = view.shared_bytes();
                            let packet = LazyPacket::wire(def, bytes);
                            if name == "S_ACTION_END" {
                                let end_id = f_id.and_then(|f| r.read_u32(f)).unwrap_or(0);
                                let end_type = f_type.and_then(|f| r.read_i32(f)).unwrap_or(i32::MIN);
                                let end_skill = f_skill
                                    .and_then(|f| r.read_skill(f).map(|s| s.id).or_else(|| r.read_u32(f)))
                                    .unwrap_or(0);
                                let end_loc = f_loc.and_then(|f| r.read_vec3(f));
                                core.action_end_inner(
                                    packet, end_id, end_type, end_skill, end_loc, server,
                                );
                                return None;
                            }
                            let skill_raw = f_skill.and_then(|f| r.read_skill(f));
                            let skill_id = skill_raw
                                .map(|s| s.id)
                                .or_else(|| f_skill.and_then(|f| r.read_u32(f)))
                                .unwrap_or(0);
                            let skill_type = skill_raw.map(|s| s.kind).unwrap_or(0);
                            let stage_num = f_stage.and_then(|f| r.read_u32(f)).unwrap_or(0);
                            let action_id = f_id.and_then(|f| r.read_u32(f)).unwrap_or(0);
                            let stage_speed =
                                f_speed.and_then(|f| r.read_f64(f)).unwrap_or(f64::NAN);
                            let stage_loc = f_loc.and_then(|f| r.read_vec3(f));
                            let stage_w = f_w.and_then(|f| r.read_f64(f)).unwrap_or(f64::NAN);
                            let stage_push =
                                f_push.and_then(|f| r.read_bool(f)).unwrap_or(false);
                            let stage_has_anim_seq =
                                a_anim_seq.is_some_and(|a| r.array_len(a) > 0);
                            let stage_is_stun = skill_type == 2
                                && af_anim_dur.is_some_and(|(a, f)| {
                                    r.array_first_i32(a, f) == Some(88888888)
                                });
                            if let Err(error) = core.action_stage_inner(
                                packet,
                                skill_id,
                                skill_type,
                                skill_raw,
                                stage_num,
                                action_id,
                                stage_speed,
                                stage_loc,
                                stage_w,
                                stage_push,
                                stage_has_anim_seq,
                                stage_is_stun,
                                server,
                            ) {
                                core.runtime
                                    .record_error(format!("PR action {name}: {error:#}"));
                            }
                            return None;
                        }
                        let fields = match view.parsed(dispatch) {
                            Ok(fields) => fields,
                            Err(error) => {
                                core.runtime
                                    .record_error(format!("PR action {name}: {error:#}"));
                                return None;
                            }
                        };
                        if !fields
                            .get("gameId")
                            .and_then(FieldValue::as_u64)
                            .is_some_and(|id| core.library.is_me(id))
                        {
                            return None;
                        }
                        let shared = crate::game_model::shared_packet(dispatch, version, fields);
                        if let Err(error) = core.action(dispatch, name, shared, server) {
                            core.runtime
                                .record_error(format!("PR action {name}: {error:#}"));
                        }
                        None
                    },
                )?;
            }
        }
        for name in [
            "S_DECREASE_COOLTIME_SKILL",
            "S_START_COOLTIME_SKILL",
            "S_CREST_MESSAGE",
        ] {
            let core = core.clone();
            let version = core.library.packet.get(name, None)?;
            let layout = dispatch.flat_layout(name, Some(version))?;
            let f_type = layout.as_deref().and_then(|l| l.field("type"));
            let f_skill = layout.as_deref().and_then(|l| l.field("skill"));
            let f_cooldown = layout.as_deref().and_then(|l| l.field("cooldown"));
            let f_used = layout.as_deref().and_then(|l| l.field("usedStacks"));
            let f_next = layout.as_deref().and_then(|l| l.field("nextStackCooldown"));
            runtime.hook_lazy_readonly(
                owner,
                dispatch,
                name,
                version,
                options(95.0, None),
                move |dispatch, view, fake, _| {
                    if let Some(r) = view.flat() {
                        if name == "S_CREST_MESSAGE" {
                            if f_type.and_then(|f| r.read_u64(f)) != Some(6) {
                                return None;
                            }
                            let skill_id = f_skill
                                .and_then(|f| r.read_skill(f).map(|s| s.id).or_else(|| r.read_u32(f)))
                                .unwrap_or(0);
                            core.cooldown_record(
                                dispatch,
                                CooldownSource::Crest,
                                skill_id,
                                None,
                                None,
                                None,
                                fake,
                            );
                            return None;
                        }
                        let source = if name == "S_DECREASE_COOLTIME_SKILL" {
                            CooldownSource::Decrease
                        } else {
                            CooldownSource::Start
                        };
                        let skill_id = f_skill
                            .and_then(|f| r.read_skill(f).map(|s| s.id).or_else(|| r.read_u32(f)))
                            .unwrap_or(0);
                        let cooldown = f_cooldown.and_then(|f| r.read_field(f));
                        let used = f_used.and_then(|f| r.read_field(f));
                        let next = f_next.and_then(|f| r.read_field(f));
                        core.cooldown_record(dispatch, source, skill_id, cooldown, used, next, fake);
                        return None;
                    }
                    if let Ok(fields) = view.parsed(dispatch) {
                        core.cooldown_fields(dispatch, name, fields, fake);
                    }
                    None
                },
            )?;
        }
        for name in [
            "S_INSTANT_MOVE",
            "S_SKILL_LIST",
            "S_DEFEND_SUCCESS",
            "C_PLAYER_LOCATION",
            "C_START_SKILL",
            "C_START_TARGETED_SKILL",
            "C_START_COMBO_INSTANT_SKILL",
            "C_START_INSTANCE_SKILL",
            "C_START_INSTANCE_SKILL_EX",
            "C_PRESS_SKILL",
            "C_NOTIMELINE_SKILL",
        ] {
            let core = core.clone();
            let version = core.library.packet.get(name, None)?;
            let order = if name.starts_with("S_") { 95.0 } else { -100.0 };
            let check_me = matches!(name, "S_INSTANT_MOVE" | "S_DEFEND_SUCCESS");
            let layout = dispatch.flat_layout(name, Some(version))?;
            let f_game_id = layout.as_deref().and_then(|l| l.field("gameId"));
            let f_skill = layout.as_deref().and_then(|l| l.field("skill"));
            let f_loc = layout.as_deref().and_then(|l| l.field("loc"));
            let f_dest = layout.as_deref().and_then(|l| l.field("dest"));
            let f_w = layout.as_deref().and_then(|l| l.field("w"));
            let f_moving = layout.as_deref().and_then(|l| l.field("moving"));
            let a_endpoints = layout.as_deref().and_then(|l| l.array("endpoints"));
            runtime.hook_lazy_readonly(
                owner,
                dispatch,
                name,
                version,
                options(order, None),
                move |dispatch, view, _, _| {
                    if name != "S_SKILL_LIST" {
                        if let (Some(r), Some(def)) = (view.flat(), view.compiled(dispatch)) {
                            if check_me
                                && !f_game_id
                                    .and_then(|f| r.read_u64(f))
                                    .is_some_and(|id| core.library.is_me(id))
                            {
                                return None;
                            }
                            let now = (core.wall)();
                            let bytes = view.shared_bytes();
                            match name {
                                "S_INSTANT_MOVE" => {
                                    core.state.lock().unwrap().last.instant = LazySlot::Wire {
                                        def,
                                        bytes,
                                        time: now,
                                        name: None,
                                    };
                                }
                                "S_DEFEND_SUCCESS" => {
                                    let mut state = core.state.lock().unwrap();
                                    state.last.snap.block_time = now as f64;
                                    state.last.block = LazySlot::Wire {
                                        def,
                                        bytes,
                                        time: now,
                                        name: None,
                                    };
                                    state.last.frame_cache = None;
                                }
                                "C_PLAYER_LOCATION" => {
                                    core.state.lock().unwrap().last.location = LazySlot::Wire {
                                        def,
                                        bytes,
                                        time: now,
                                        name: None,
                                    };
                                }
                                _ => {
                                    let skill_raw = f_skill.and_then(|f| r.read_skill(f));
                                    let skill_id = skill_raw
                                        .map(|s| s.id)
                                        .or_else(|| f_skill.and_then(|f| r.read_u32(f)))
                                        .unwrap_or(0);
                                    let loc = f_loc.and_then(|f| r.read_vec3(f));
                                    let dest = f_dest.and_then(|f| r.read_vec3(f));
                                    let w = f_w.and_then(|f| r.read_f64(f)).unwrap_or(f64::NAN);
                                    let moving = f_moving
                                        .and_then(|f| r.read_bool(f))
                                        .unwrap_or(false);
                                    let (inst_skill_id, inst_ep0) =
                                        if name == "C_START_INSTANCE_SKILL" {
                                            (
                                                skill_raw.map(|s| s.id).unwrap_or(0),
                                                a_endpoints
                                                    .and_then(|a| r.array_first_vec3(a)),
                                            )
                                        } else {
                                            (0, None)
                                        };
                                    core.last_skill_slot_insert(
                                        name,
                                        skill_id,
                                        loc,
                                        dest,
                                        w,
                                        moving,
                                        inst_skill_id,
                                        inst_ep0,
                                        |name_arc| LazySlot::Wire {
                                            def,
                                            bytes,
                                            time: now,
                                            name: Some(name_arc),
                                        },
                                    );
                                }
                            }
                            return None;
                        }
                    }
                    let Ok(fields) = view.parsed(dispatch) else {
                        return None;
                    };
                    if check_me
                        && !fields
                            .get("gameId")
                            .and_then(FieldValue::as_u64)
                            .is_some_and(|id| core.library.is_me(id))
                    {
                        return None;
                    }
                    let shared = crate::game_model::shared_packet(dispatch, version, fields);
                    if name == "S_SKILL_LIST" {
                        core.last_skill_list(&shared);
                    } else {
                        core.last_shared(name, shared);
                    }
                    None
                },
            )?;
        }
        let state = core.clone();
        runtime.hook_event(
            owner,
            dispatch,
            "S_RETURN_TO_LOBBY",
            HookOptions {
                order: -100.0,
                ..Default::default()
            },
            move |_, _| {
                state.reset_character();
                None
            },
        )?;
        let state = core.clone();
        runtime.hook_event(
            owner,
            dispatch,
            "S_LOGIN",
            HookOptions {
                order: -100.0,
                ..Default::default()
            },
            move |_, _| {
                state.reset_character();
                if let Err(error) = state.start_position() {
                    state
                        .runtime
                        .record_error(format!("PR position: {error:#}"));
                }
                None
            },
        )?;
        for name in [
            "C_UPDATE_REACTION_POS",
            "S_REQUEST_REACTION_POS_TICK",
            "C_PLAYER_LOCATION",
            "C_NOTIFY_LOCATION_IN_ACTION",
            "S_INSTANT_MOVE",
            "S_ACTION_STAGE",
            "S_ACTION_END",
        ] {
            let core = core.clone();
            let version = core.library.packet.get(name, None)?;
            let layout = dispatch.flat_layout(name, Some(version))?;
            let f_game_id = layout.as_deref().and_then(|l| l.field("gameId"));
            let f_loc = layout.as_deref().and_then(|l| l.field("loc"));
            let f_w = layout.as_deref().and_then(|l| l.field("w"));
            let f_skill = layout.as_deref().and_then(|l| l.field("skill"));
            let f_tick = layout.as_deref().and_then(|l| l.field("tick"));
            let check_me = matches!(name, "S_INSTANT_MOVE" | "S_ACTION_STAGE" | "S_ACTION_END");
            let hook_opts = options(
                if matches!(
                    name,
                    "C_UPDATE_REACTION_POS" | "S_REQUEST_REACTION_POS_TICK"
                ) {
                    -5.0
                } else {
                    95.0
                },
                if matches!(
                    name,
                    "C_UPDATE_REACTION_POS" | "S_REQUEST_REACTION_POS_TICK"
                ) {
                    Some(false)
                } else {
                    None
                },
            );
            if name == "S_REQUEST_REACTION_POS_TICK" {
                runtime.hook_lazy_cow(owner, dispatch, name, version, hook_opts, move |dispatch, view, _, _| {
                    if let Some(r) = view.flat() {
                        let tick = f_tick.and_then(|f| r.read_u64(f)).unwrap_or(0);
                        match core.position_apply(name, None, None, false, tick) {
                            PositionOutcome::Pass => return C::Pass,
                            PositionOutcome::Suppress => return C::Silenced,
                            PositionOutcome::Tick => {
                                let Ok(fields) = view.parsed(dispatch) else {
                                    return C::Pass;
                                };
                                let mut updated = fields.clone();
                                if let Some(field) = updated.get_mut("tick") {
                                    *field = match field {
                                        FieldValue::UInt64(_) => FieldValue::UInt64(50),
                                        FieldValue::Int64(_) => FieldValue::Int64(50),
                                        FieldValue::UInt32(_) => FieldValue::UInt32(50),
                                        FieldValue::Int32(_) => FieldValue::Int32(50),
                                        FieldValue::UInt16(_) => FieldValue::UInt16(50),
                                        _ => FieldValue::Int32(50),
                                    };
                                }
                                return C::Modified(updated);
                            }
                        }
                    }
                    let Ok(fields) = view.parsed(dispatch) else {
                        return C::Pass;
                    };
                    match core.position_fields(name, fields) {
                        PositionOutcome::Pass => C::Pass,
                        PositionOutcome::Suppress => C::Silenced,
                        PositionOutcome::Tick => {
                            let mut updated = fields.clone();
                            if let Some(field) = updated.get_mut("tick") {
                                *field = match field {
                                    FieldValue::UInt64(_) => FieldValue::UInt64(50),
                                    FieldValue::Int64(_) => FieldValue::Int64(50),
                                    FieldValue::UInt32(_) => FieldValue::UInt32(50),
                                    FieldValue::Int32(_) => FieldValue::Int32(50),
                                    FieldValue::UInt16(_) => FieldValue::UInt16(50),
                                    _ => FieldValue::Int32(50),
                                };
                            }
                            C::Modified(updated)
                        }
                    }
                })?;
            } else {
                runtime.hook_lazy_readonly(owner, dispatch, name, version, hook_opts, move |dispatch, view, _, _| {
                    if let Some(r) = view.flat() {
                        if check_me
                            && !f_game_id
                                .and_then(|f| r.read_u64(f))
                                .is_some_and(|id| core.library.is_me(id))
                        {
                            return None;
                        }
                        let loc = f_loc.and_then(|f| r.read_vec3(f));
                        let w = f_w.and_then(|f| r.read_f64(f));
                        let has_skill = f_skill.is_some_and(|f| flat_has_skill(r, f));
                        return match core.position_apply(name, loc, w, has_skill, 0) {
                            PositionOutcome::Suppress => Some(false),
                            _ => None,
                        };
                    }
                    let Ok(fields) = view.parsed(dispatch) else {
                        return None;
                    };
                    match core.position_fields(name, fields) {
                        PositionOutcome::Suppress => Some(false),
                        _ => None,
                    }
                })?;
            }
        }
        Ok(core)
    }
    fn me(&self, value: &Value) -> bool {
        value.as_u64().is_some_and(|id| self.library.is_me(id))
    }
    fn action_end_inner(
        &self,
        packet: LazyPacket,
        end_id: u32,
        end_type: i32,
        end_skill: u32,
        end_loc: Option<Vec3>,
        server: bool,
    ) {
        let now = (self.wall)();
        let mut state = self.state.lock().unwrap();
        let action = Arc::make_mut(&mut state.action);
        if server {
            // A delayed end for an older action cannot close a newer active server stage.
            if action.server_in_action == Some(true) && action.server_stage_id != end_id {
                return;
            }
            action.server_in_action = Some(false);
            action.server_end = packet;
            action.server_end_type = end_type;
            action.server_end_skill = end_skill;
            action.server_end_time_u64 = Some(now);
        } else {
            // A late end for an older action cannot close a newer active client stage.
            if action.in_action && action.last_stage_id != end_id {
                return;
            }
            action.in_action = false;
            action.in_special_action = false;
            action.last_end = packet;
            action.has_last_end = true;
            action.last_end_id = end_id;
            action.last_end_time = now as f64;
            action.last_end_time_u64 = Some(now);
            action.last_end_type = end_type;
            action.last_end_loc = end_loc;
        }
        action.cache = None;
    }
    #[allow(clippy::too_many_arguments)]
    fn action_stage_inner(
        &self,
        packet: LazyPacket,
        skill_id: u32,
        skill_type: u8,
        skill_raw: Option<SkillId>,
        stage_num: u32,
        action_id: u32,
        stage_speed: f64,
        stage_loc: Option<Vec3>,
        stage_w: f64,
        stage_push: bool,
        stage_has_anim_seq: bool,
        stage_is_stun: bool,
        server: bool,
    ) -> Result<()> {
        let now = (self.wall)();
        let first = stage_num == 0;
        if server {
            let mut state = self.state.lock().unwrap();
            let (stage_time_u64, stage_time) = if first {
                (now, now as f64)
            } else if let Some(prev) = state.action.server_stage_time_u64.filter(|&v| v != 0) {
                (prev, prev as f64)
            } else {
                (now, now as f64)
            };
            let action = Arc::make_mut(&mut state.action);
            action.server_in_action = Some(true);
            action.server_stage = packet;
            action.has_server_stage = true;
            action.server_stage_id = action_id;
            action.server_stage_skill = skill_id;
            action.server_stage_speed = stage_speed;
            action.server_stage_has_anim_seq = stage_has_anim_seq;
            action.server_stage_time = stage_time;
            action.server_stage_time_u64 = Some(stage_time_u64);
            action.cache = None;
            return Ok(());
        }
        let keep_moving = (self.view.keep_moving_charge)(skill_id);
        let (stage_time_u64, stage_time_val) = {
            let mut state = self.state.lock().unwrap();
            let action = Arc::make_mut(&mut state.action);
            action.in_action = true;
            action.in_special_action = false;
            if keep_moving {
                action.kept_moving_charge = Some(u64::from(action.last_stage_stage));
            }
            let (t_u64, t) = if first {
                (now, now as f64)
            } else if let Some(prev) = action.last_stage_time_u64.filter(|&v| v != 0) {
                (prev, prev as f64)
            } else {
                (now, now as f64)
            };
            action.cache = None;
            if !first {
                action.last_stage = packet;
                action.has_last_stage = true;
                action.last_stage_skill = skill_id;
                action.last_stage_skill_type = skill_type;
                action.last_stage_skill_raw = skill_raw;
                action.last_stage_id = action_id;
                action.last_stage_stage = stage_num;
                action.last_stage_speed = stage_speed;
                action.last_stage_loc = stage_loc;
                action.last_stage_w = stage_w;
                action.last_stage_time = t;
                action.last_stage_stage_time = now as f64;
                action.last_stage_time_u64 = Some(t_u64);
                action.last_stage_stage_time_u64 = Some(now);
                action.last_stage_push = stage_push;
                action.last_stage_has_anim_seq = stage_has_anim_seq;
                action.last_stage_is_stun = stage_is_stun;
                return Ok(());
            }
            (t_u64, t)
        };
        let (speed_typed, speed_arc) = if let Some(typed_fn) = self.speed_typed.get() {
            (typed_fn(skill_id)?, null_arc())
        } else {
            let v = (self.view.speed)(skill_id)?;
            let typed = Speed {
                real: v.get("real").map(number).unwrap_or(f64::NAN),
                stage: v.get("stage").map(number).unwrap_or(f64::NAN),
                projectile: v.get("projectile").map(number).unwrap_or(f64::NAN),
                fixed: v.get("fixed").map(number).unwrap_or(f64::NAN),
                not_fixed: v.get("not_fixed").map(number).unwrap_or(f64::NAN),
            };
            (typed, Arc::new(v))
        };
        let (effects_typed, effects_arc) = if let Some(typed_fn) = self.typed_effects.get() {
            (typed_fn(skill_id)?, null_arc())
        } else if let Some(shared_fn) = self.shared_effects.get() {
            let shared = shared_fn(skill_id)?;
            (AppliedEffects::from_value(&shared), shared)
        } else {
            let v = (self.view.effects)(skill_id)?;
            (AppliedEffects::from_value(&v), Arc::new(v))
        };
        let mut state = self.state.lock().unwrap();
        let action = Arc::make_mut(&mut state.action);
        action.speed = speed_arc;
        action.speed_typed = speed_typed;
        action.speed_real = speed_typed.real;
        action.has_speed = true;
        action.effects = effects_arc;
        action.effects_typed = effects_typed;
        action.has_effects = true;
        action.last_stage = packet;
        action.has_last_stage = true;
        action.last_stage_skill = skill_id;
        action.last_stage_skill_type = skill_type;
        action.last_stage_skill_raw = skill_raw;
        action.last_stage_id = action_id;
        action.last_stage_stage = stage_num;
        action.last_stage_speed = stage_speed;
        action.last_stage_loc = stage_loc;
        action.last_stage_w = stage_w;
        action.last_stage_time = stage_time_val;
        action.last_stage_stage_time = now as f64;
        action.last_stage_time_u64 = Some(stage_time_u64);
        action.last_stage_stage_time_u64 = Some(now);
        action.last_stage_push = stage_push;
        action.last_stage_has_anim_seq = stage_has_anim_seq;
        action.last_stage_is_stun = stage_is_stun;
        action.cache = None;
        Ok(())
    }
    fn action(
        &self,
        dispatch: &mut Dispatch,
        name: &str,
        event: Arc<Value>,
        server: bool,
    ) -> Result<()> {
        if name == "S_EACH_SKILL_RESULT" {
            if !crate::settings::truthy(&event["reaction"]["enable"])
                || self.me(&event["source"])
                || !self.me(&event["target"])
            {
                return Ok(());
            }
            let now = (self.wall)();
            let mut reaction = event["reaction"].clone();
            reaction["_time"] = json!(now);
            let reaction_skill = skill(&reaction["skill"]);
            let reaction_skill_raw = extract_skill_id(&reaction["skill"]);
            let reaction_skill_type = reaction["skill"]["type"]
                .as_u64()
                .map(|v| v as u8)
                .unwrap_or(0);
            let reaction_id = id(&reaction["id"]);
            let reaction_stage = id(&reaction["stage"]);
            let reaction_speed = reaction.get("speed").map(number).unwrap_or(f64::NAN);
            let reaction_loc = extract_vec3(&reaction["loc"]);
            let reaction_w = reaction.get("w").map(number).unwrap_or(f64::NAN);
            let reaction_push = crate::settings::truthy(&reaction["push"]);
            let reaction_has_anim_seq = reaction["animSeq"]
                .as_array()
                .is_some_and(|seq| !seq.is_empty());
            let reaction_is_stun = reaction_skill_type == 2
                && reaction["animSeq"][0]["duration"] == 88888888;
            let reaction_arc = Arc::new(reaction);
            if server {
                let mut state = self.state.lock().unwrap();
                let action = Arc::make_mut(&mut state.action);
                action.server_in_action = Some(true);
                action.server_stage = LazyPacket::Value(reaction_arc);
                action.has_server_stage = true;
                action.server_stage_id = reaction_id;
                action.server_stage_skill = reaction_skill;
                action.server_stage_speed = reaction_speed;
                action.server_stage_has_anim_seq = reaction_has_anim_seq;
                action.server_stage_time = now as f64;
                action.server_stage_time_u64 = Some(now);
                action.cache = None;
            } else {
                self.runtime.clone().emit(
                    dispatch,
                    "prediction.action.reaction",
                    &reaction_arc,
                );
                let mut state = self.state.lock().unwrap();
                let action = Arc::make_mut(&mut state.action);
                action.in_action = true;
                action.in_special_action = true;
                action.last_stage = LazyPacket::Value(reaction_arc);
                action.has_last_stage = true;
                action.last_stage_skill = reaction_skill;
                action.last_stage_skill_type = reaction_skill_type;
                action.last_stage_skill_raw = reaction_skill_raw;
                action.last_stage_id = reaction_id;
                action.last_stage_stage = reaction_stage;
                action.last_stage_speed = reaction_speed;
                action.last_stage_loc = reaction_loc;
                action.last_stage_w = reaction_w;
                action.last_stage_time = now as f64;
                action.last_stage_stage_time = f64::NAN;
                action.last_stage_time_u64 = Some(now);
                action.last_stage_stage_time_u64 = None;
                action.last_stage_push = reaction_push;
                action.last_stage_has_anim_seq = reaction_has_anim_seq;
                action.last_stage_is_stun = reaction_is_stun;
                action.cache = None;
            }
            return Ok(());
        }
        if !self.me(&event["gameId"]) {
            return Ok(());
        }
        if name == "S_ACTION_END" {
            let end_id = id(&event["id"]);
            let end_type = event["type"].as_i64().map(|v| v as i32).unwrap_or(i32::MIN);
            let end_skill = skill(&event["skill"]);
            let end_loc = extract_vec3(&event["loc"]);
            self.action_end_inner(
                LazyPacket::Value(event),
                end_id,
                end_type,
                end_skill,
                end_loc,
                server,
            );
            return Ok(());
        }
        let skill_id = skill(&event["skill"]);
        let skill_raw = extract_skill_id(&event["skill"]);
        let skill_type = event["skill"]["type"]
            .as_u64()
            .map(|v| v as u8)
            .unwrap_or(0);
        let stage_num = id(&event["stage"]);
        let action_id = id(&event["id"]);
        let stage_speed = event.get("speed").map(number).unwrap_or(f64::NAN);
        let stage_loc = extract_vec3(&event["loc"]);
        let stage_w = event.get("w").map(number).unwrap_or(f64::NAN);
        let stage_push = crate::settings::truthy(&event["push"]);
        let stage_has_anim_seq = event["animSeq"]
            .as_array()
            .is_some_and(|seq| !seq.is_empty());
        let stage_is_stun =
            skill_type == 2 && event["animSeq"][0]["duration"] == 88888888;
        self.action_stage_inner(
            LazyPacket::Value(event),
            skill_id,
            skill_type,
            skill_raw,
            stage_num,
            action_id,
            stage_speed,
            stage_loc,
            stage_w,
            stage_push,
            stage_has_anim_seq,
            stage_is_stun,
            server,
        )
    }
    #[allow(clippy::too_many_arguments)]
    fn cooldown_record(
        &self,
        dispatch: &mut Dispatch,
        source: CooldownSource,
        skill_id: u32,
        cooldown_val: Option<FieldValue>,
        used_val: Option<FieldValue>,
        next_val: Option<FieldValue>,
        fake: bool,
    ) {
        let now = (self.wall)();
        let crest = source == CooldownSource::Crest;
        let (data, fast) = if crest {
            (
                json!({"time": now, "cooldown": 0, "usedStacks": 0, "nextStackCooldown": 0}),
                CooldownFast {
                    time: now as f64,
                    cooldown: 0.0,
                    used_stacks: 0.0,
                    next_stack_cooldown: 0.0,
                    has_used_stacks: false,
                    source,
                    fake,
                    is_reset: true,
                },
            )
        } else {
            let mut map = serde_json::Map::with_capacity(4);
            map.insert("time".into(), json!(now));
            if let Some(val) = cooldown_val {
                map.insert("cooldown".into(), crate::game_model::value(&val));
            }
            if let Some(val) = used_val {
                map.insert("usedStacks".into(), crate::game_model::value(&val));
            }
            if let Some(val) = next_val {
                map.insert("nextStackCooldown".into(), crate::game_model::value(&val));
            }
            let cooldown = map.get("cooldown").map(number).unwrap_or(0.0);
            let used_v = map.get("usedStacks");
            let has_used_stacks = used_v.is_some_and(crate::settings::truthy);
            let used_stacks = used_v.map(number).unwrap_or(f64::NAN);
            let next_stack_cooldown = map.get("nextStackCooldown").map(number).unwrap_or(f64::NAN);
            (
                Value::Object(map),
                CooldownFast {
                    time: now as f64,
                    cooldown,
                    used_stacks,
                    next_stack_cooldown,
                    has_used_stacks,
                    source,
                    fake,
                    is_reset: cooldown == 0.0,
                },
            )
        };
        let data = cached(data);
        {
            let mut state = self.state.lock().unwrap();
            for id in [skill_id, skill_id / 10000] {
                state.cooldowns.insert(id, data.clone());
                state.cooldown_fast.insert(id, fast);
                if !fake {
                    state.server.insert(id, data.clone());
                    state.server_fast.insert(id, fast);
                }
            }
        }
        if crest {
            self.runtime.clone().emit(
                dispatch,
                "prediction.cooldown.reset",
                &json!([skill_id, fake]),
            );
        }
    }
    fn cooldown_fields(
        &self,
        dispatch: &mut Dispatch,
        name: &str,
        fields: &BTreeMap<String, FieldValue>,
        fake: bool,
    ) {
        let source = match name {
            "S_CREST_MESSAGE" => {
                if fields.get("type").and_then(FieldValue::as_u64) != Some(6) {
                    return;
                }
                CooldownSource::Crest
            }
            "S_DECREASE_COOLTIME_SKILL" => CooldownSource::Decrease,
            _ => CooldownSource::Start,
        };
        let skill_id = field_skill_id(fields, "skill");
        self.cooldown_record(
            dispatch,
            source,
            skill_id,
            fields.get("cooldown").cloned(),
            fields.get("usedStacks").cloned(),
            fields.get("nextStackCooldown").cloned(),
            fake,
        );
    }
    fn last_skill_list(&self, event: &Value) {
        let mut data = json!({"skills":{},"passives":{}});
        let mut passives_set = HashSet::new();
        for item in event["skills"].as_array().into_iter().flatten() {
            let skill_id = skill(&item["id"]);
            if !crate::settings::truthy(&item["active"]) {
                let k = skill_id.to_string();
                passives_set.insert(k.as_str().into());
                data["passives"][k] = json!(true);
                continue;
            }
            data["skills"][skill_id.to_string()] = json!(true);
            let key = format!("{}-{}", skill_id / 10000, skill_id % 100);
            if !crate::settings::truthy(&data["skills"][&key]) {
                data["skills"][&key] = json!([]);
            }
            data["skills"][&key]
                .as_array_mut()
                .unwrap()
                .push(json!((skill_id / 100) % 100));
        }
        let mut state = self.state.lock().unwrap();
        state.last.passives = Arc::new(data["passives"].clone());
        state.last.passives_set = Arc::new(passives_set);
        state.last.skill_list = Arc::new(data);
        self.passives_version.fetch_add(1, Ordering::AcqRel);
    }
    #[allow(clippy::too_many_arguments)]
    fn last_skill_slot_insert(
        &self,
        name: &str,
        skill_id: u32,
        loc: Option<Vec3>,
        dest: Option<Vec3>,
        w: f64,
        moving: bool,
        instance_skill_id: u32,
        instance_endpoint0: Option<Vec3>,
        make_slot: impl FnOnce(Arc<str>) -> LazySlot,
    ) {
        let mut state = self.state.lock().unwrap();
        state.last.snap.latest_loc = loc;
        state.last.snap.latest_dest = dest;
        state.last.snap.latest_w = w;
        if name == "C_START_SKILL" {
            state.last.snap.c_start_skill_moving = moving;
        } else if name == "C_START_INSTANCE_SKILL" {
            state.last.snap.instance_skill_id = instance_skill_id;
            state.last.snap.instance_endpoint0 = instance_endpoint0;
        }
        let name_arc = state
            .last
            .packets
            .get_key_value(name)
            .map(|(k, _)| k.clone())
            .unwrap_or_else(|| Arc::<str>::from(name));
        state.last.latest_name = Some(name_arc.clone());
        let existing_pkt = state.last.packets.get(name).copied();
        let existing_skill = state.last.skills.get(&skill_id).copied();
        let reuse_in_place = !state.last.external_handles
            && existing_pkt.is_some()
            && existing_pkt == Some(state.last.latest)
            && existing_pkt == existing_skill
            && matches!(
                state.last.slots.get(&state.last.latest),
                Some(LazySlot::Raw { .. } | LazySlot::Wire { .. })
            );
        if reuse_in_place {
            let slot_id = state.last.latest;
            if let Some(slot) = state.last.slots.get_mut(&slot_id) {
                *slot = make_slot(name_arc);
            }
        } else {
            let slot_id = state.last.next_slot;
            state.last.next_slot += 1;
            state.last.slots.insert(slot_id, make_slot(name_arc.clone()));
            state.last.latest = slot_id;
            if let Some(slot) = state.last.packets.get_mut(name) {
                *slot = slot_id;
            } else {
                state.last.packets.insert(name_arc, slot_id);
            }
            state.last.skills.insert(skill_id, slot_id);
            state.last.prune_slots();
        }
        state.last.frame_cache = None;
    }
    fn last_shared(&self, name: &str, event: Arc<Value>) {
        if matches!(name, "S_INSTANT_MOVE" | "S_DEFEND_SUCCESS") && !self.me(&event["gameId"]) {
            return;
        }
        if name == "S_SKILL_LIST" {
            self.last_skill_list(&event);
            return;
        }
        let now = (self.wall)();
        match name {
            "S_INSTANT_MOVE" => {
                self.state.lock().unwrap().last.instant = LazySlot::Raw {
                    raw: event,
                    time: now,
                    name: None,
                };
            }
            "S_DEFEND_SUCCESS" => {
                let mut state = self.state.lock().unwrap();
                state.last.snap.block_time = now as f64;
                state.last.block = LazySlot::Raw {
                    raw: event,
                    time: now,
                    name: None,
                };
                state.last.frame_cache = None;
            }
            "C_PLAYER_LOCATION" => {
                self.state.lock().unwrap().last.location = LazySlot::Raw {
                    raw: event,
                    time: now,
                    name: None,
                };
            }
            _ => {
                let skill_id = skill(&event["skill"]);
                let loc = extract_vec3(&event["loc"]);
                let dest = extract_vec3(&event["dest"]);
                let w = event.get("w").map(number).unwrap_or(f64::NAN);
                let moving = name == "C_START_SKILL" && crate::settings::truthy(&event["moving"]);
                let (inst_skill_id, inst_ep0) = if name == "C_START_INSTANCE_SKILL" {
                    let s_id = if event["skill"]["id"].is_number() {
                        id(&event["skill"]["id"])
                    } else {
                        0
                    };
                    let ep0 = event["endpoints"]
                        .as_array()
                        .and_then(|arr| arr.first())
                        .map(|v| {
                            if crate::settings::truthy(v) {
                                Vec3 {
                                    x: v.get("x").map(number).unwrap_or(f64::NAN),
                                    y: v.get("y").map(number).unwrap_or(f64::NAN),
                                    z: v.get("z").map(number).unwrap_or(f64::NAN),
                                }
                            } else {
                                Vec3 { x: 0., y: 0., z: 0. }
                            }
                        });
                    (s_id, ep0)
                } else {
                    (0, None)
                };
                self.last_skill_slot_insert(
                    name,
                    skill_id,
                    loc,
                    dest,
                    w,
                    moving,
                    inst_skill_id,
                    inst_ep0,
                    |name_arc| LazySlot::Raw {
                        raw: event,
                        time: now,
                        name: Some(name_arc),
                    },
                );
            }
        }
    }
    fn last(&self, name: &str, event: Value) {
        self.last_shared(name, Arc::new(event));
    }
    fn position_apply(
        &self,
        name: &str,
        loc: Option<Vec3>,
        w: Option<f64>,
        has_skill: bool,
        tick: u64,
    ) -> PositionOutcome {
        let active = self.position_active();
        let mut state = self.state.lock().unwrap();
        state.position.cache = None;
        match name {
            "S_REQUEST_REACTION_POS_TICK" => {
                if tick != 0 {
                    state.position.enabled = false;
                } else {
                    state.position.enabled = true;
                    if active {
                        return PositionOutcome::Tick;
                    }
                }
            }
            "C_UPDATE_REACTION_POS" => {
                if let Some(loc) = loc {
                    state.position.reaction = loc;
                    state.position.has_reaction = true;
                    state.position.last_update = loc;
                    state.position.has_last_update = true;
                }
                if active && state.position.enabled {
                    return PositionOutcome::Suppress;
                }
            }
            "C_PLAYER_LOCATION" | "C_NOTIFY_LOCATION_IN_ACTION" => {
                if let Some(loc) = loc {
                    state.position.reaction = loc;
                    state.position.has_reaction = true;
                }
                if !state.action.in_action || has_skill {
                    if let Some(w) = w {
                        state.position.w = w;
                    }
                }
            }
            "S_INSTANT_MOVE" => {
                if let Some(loc) = loc {
                    state.position.reaction = loc;
                    state.position.has_reaction = true;
                }
                if let Some(w) = w.filter(|w| w.is_finite()) {
                    state.position.w = w;
                }
            }
            _ => {
                if let Some(loc) = loc {
                    state.position.reaction = loc;
                    state.position.has_reaction = true;
                }
                if let Some(w) = w {
                    state.position.w = w;
                }
            }
        }
        PositionOutcome::Pass
    }
    fn position_fields(&self, name: &str, fields: &BTreeMap<String, FieldValue>) -> PositionOutcome {
        if matches!(name, "S_INSTANT_MOVE" | "S_ACTION_STAGE" | "S_ACTION_END")
            && !fields
                .get("gameId")
                .and_then(FieldValue::as_u64)
                .is_some_and(|id| self.library.is_me(id))
        {
            return PositionOutcome::Pass;
        }
        let loc = field_vec3(fields, "loc");
        let w = field_f64(fields, "w");
        let has_skill = fields.get("skill").is_some_and(|v| match v {
            FieldValue::SkillId(s) | FieldValue::SkillId32(s) => {
                s.id != 0 || s.kind != 0 || s.npc
            }
            FieldValue::Bool(b) => *b,
            other => other.as_u64().is_some_and(|n| n != 0),
        });
        let tick = fields.get("tick").and_then(FieldValue::as_u64).unwrap_or(0);
        self.position_apply(name, loc, w, has_skill, tick)
    }
    pub fn start_position(self: &Arc<Self>) -> Result<()> {
        let previous = self.state.lock().unwrap().timer.take();
        if let Some(timer) = previous {
            self.runtime.clone().cancel_timer(timer);
        }
        let state = Arc::downgrade(self);
        let timer =
            self.runtime
                .clone()
                .timer(&self.owner, 500, Some(500), move |_, dispatch, _| {
                    if let Some(state) = state.upgrade() {
                        if state.position_active() && state.state.lock().unwrap().position.enabled {
                            let version = state
                                .library
                                .packet
                                .get("S_REQUEST_REACTION_POS_TICK", None)?;
                            crate::packet::send(
                                dispatch,
                                "S_REQUEST_REACTION_POS_TICK",
                                version,
                                json!({"tick":50}),
                            )?;
                        }
                    }
                    Ok(())
                })?;
        self.state.lock().unwrap().timer = Some(timer);
        Ok(())
    }
    pub fn seed_position_from_library(&self) {
        let mut state = self.state.lock().unwrap();
        if state.position.has_reaction {
            return;
        }
        let loc = self.library.player_loc_json();
        let (Some(x), Some(y), Some(z)) = (
            loc.get("x").and_then(Value::as_f64).filter(|v| v.is_finite()),
            loc.get("y").and_then(Value::as_f64).filter(|v| v.is_finite()),
            loc.get("z").and_then(Value::as_f64).filter(|v| v.is_finite()),
        ) else {
            return;
        };
        state.position.reaction = Vec3 { x, y, z };
        state.position.has_reaction = true;
        if let Some(w) = loc.get("w").and_then(Value::as_f64).filter(|v| v.is_finite()) {
            state.position.w = w;
        }
        state.position.cache = None;
    }
    pub fn export_reload_state(&self) -> Value {
        let finite = |v: f64| -> Value {
            if v.is_finite() {
                json!(v)
            } else {
                Value::Null
            }
        };
        let encode_cooldowns = |map: &HashMap<u32, CooldownFast>| -> Value {
            let mut out = serde_json::Map::with_capacity(map.len());
            for (&skill_id, entry) in map {
                out.insert(
                    skill_id.to_string(),
                    json!({
                        "time": finite(entry.time),
                        "cooldown": finite(entry.cooldown),
                        "usedStacks": finite(entry.used_stacks),
                        "nextStackCooldown": finite(entry.next_stack_cooldown),
                        "hasUsedStacks": entry.has_used_stacks,
                        "source": entry.source.as_str(),
                        "fake": entry.fake,
                        "isReset": entry.is_reset,
                    }),
                );
            }
            Value::Object(out)
        };
        let state = self.state.lock().unwrap();
        let pos = &state.position;
        json!({
            "skillList": (*state.last.skill_list).clone(),
            "cooldowns": encode_cooldowns(&state.cooldown_fast),
            "serverCooldowns": encode_cooldowns(&state.server_fast),
            "position": {
                "enabled": pos.enabled,
                "hasReaction": pos.has_reaction,
                "reaction": {
                    "x": finite(pos.reaction.x),
                    "y": finite(pos.reaction.y),
                    "z": finite(pos.reaction.z),
                },
                "hasLastUpdate": pos.has_last_update,
                "lastUpdate": {
                    "x": finite(pos.last_update.x),
                    "y": finite(pos.last_update.y),
                    "z": finite(pos.last_update.z),
                },
                "w": finite(pos.w),
            },
            "feared": state.feared,
        })
    }
    pub fn import_reload_state(&self, value: &Value) {
        let decode_cooldowns = |src: &Value| -> (BTreeMap<u32, Cached>, HashMap<u32, CooldownFast>) {
            let mut cached_map = BTreeMap::new();
            let mut fast_map = HashMap::new();
            let Some(obj) = src.as_object() else {
                return (cached_map, fast_map);
            };
            for (k, entry) in obj {
                let Ok(skill_id) = k.parse::<u32>() else {
                    continue;
                };
                let time = entry.get("time").and_then(Value::as_f64).unwrap_or(0.0);
                let cooldown = entry.get("cooldown").and_then(Value::as_f64).unwrap_or(0.0);
                let used_stacks = entry
                    .get("usedStacks")
                    .and_then(Value::as_f64)
                    .unwrap_or(f64::NAN);
                let next_stack_cooldown = entry
                    .get("nextStackCooldown")
                    .and_then(Value::as_f64)
                    .unwrap_or(f64::NAN);
                let has_used_stacks = entry
                    .get("hasUsedStacks")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let source = match entry.get("source").and_then(Value::as_str) {
                    Some("decrease") => CooldownSource::Decrease,
                    Some("crest") => CooldownSource::Crest,
                    _ => CooldownSource::Start,
                };
                let fake = entry.get("fake").and_then(Value::as_bool).unwrap_or(false);
                let is_reset = entry
                    .get("isReset")
                    .and_then(Value::as_bool)
                    .unwrap_or(cooldown == 0.0);
                let mut json_entry = serde_json::Map::with_capacity(4);
                json_entry.insert("time".into(), json!(time));
                json_entry.insert("cooldown".into(), json!(cooldown));
                if used_stacks.is_finite() {
                    json_entry.insert("usedStacks".into(), json!(used_stacks));
                }
                if next_stack_cooldown.is_finite() {
                    json_entry.insert("nextStackCooldown".into(), json!(next_stack_cooldown));
                }
                cached_map.insert(skill_id, cached(Value::Object(json_entry)));
                fast_map.insert(
                    skill_id,
                    CooldownFast {
                        time,
                        cooldown,
                        used_stacks,
                        next_stack_cooldown,
                        has_used_stacks,
                        source,
                        fake,
                        is_reset,
                    },
                );
            }
            (cached_map, fast_map)
        };
        let decode_vec3 = |val: &Value| -> Option<Vec3> {
            let x = val.get("x").and_then(Value::as_f64)?;
            let y = val.get("y").and_then(Value::as_f64)?;
            let z = val.get("z").and_then(Value::as_f64)?;
            if x.is_finite() && y.is_finite() && z.is_finite() {
                Some(Vec3 { x, y, z })
            } else {
                None
            }
        };
        let mut updated_passives = false;
        {
            let mut state = self.state.lock().unwrap();
            if value["skillList"].is_object() {
                let passives = if value["skillList"]["passives"].is_object() {
                    value["skillList"]["passives"].clone()
                } else {
                    json!({})
                };
                let mut passives_set = HashSet::new();
                if let Some(map) = passives.as_object() {
                    for (k, v) in map {
                        if crate::settings::truthy(v) {
                            passives_set.insert(k.as_str().into());
                        }
                    }
                }
                state.last.passives = Arc::new(passives);
                state.last.passives_set = Arc::new(passives_set);
                state.last.skill_list = Arc::new(value["skillList"].clone());
                updated_passives = true;
            }
            if value.get("cooldowns").is_some_and(Value::is_object) {
                let (cd, fast) = decode_cooldowns(&value["cooldowns"]);
                state.cooldowns = cd;
                state.cooldown_fast = fast;
            }
            if value.get("serverCooldowns").is_some_and(Value::is_object) {
                let (cd, fast) = decode_cooldowns(&value["serverCooldowns"]);
                state.server = cd;
                state.server_fast = fast;
            }
            if let Some(pos) = value.get("position").and_then(Value::as_object) {
                if let Some(enabled) = pos.get("enabled").and_then(Value::as_bool) {
                    state.position.enabled = enabled;
                }
                let has_reaction = pos
                    .get("hasReaction")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                if has_reaction {
                    if let Some(vec) = pos.get("reaction").and_then(decode_vec3) {
                        state.position.reaction = vec;
                        state.position.has_reaction = true;
                    }
                }
                let has_last_update = pos
                    .get("hasLastUpdate")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                if has_last_update {
                    if let Some(vec) = pos.get("lastUpdate").and_then(decode_vec3) {
                        state.position.last_update = vec;
                        state.position.has_last_update = true;
                    }
                }
                if let Some(w) = pos.get("w").and_then(Value::as_f64).filter(|v| v.is_finite()) {
                    state.position.w = w;
                }
                state.position.cache = None;
            }
            if let Some(feared) = value.get("feared").and_then(Value::as_bool) {
                state.feared = feared;
            }
        }
        if updated_passives {
            self.passives_version.fetch_add(1, Ordering::AcqRel);
        }
    }
    pub fn action_info(&self) -> Value {
        self.state.lock().unwrap().action.to_value()
    }
    pub fn action_shared(&self) -> Arc<Value> {
        let mut state = self.state.lock().unwrap();
        if let Some(value) = &state.action.cache {return value.clone();}
        Arc::make_mut(&mut state.action).shared()
    }
    pub fn action_snap(&self) -> ActionSnap {
        self.state.lock().unwrap().action.clone()
    }
    pub fn eval_snap(&self) -> (ActionSnap, LastSnap, (Vec3, f64)) {
        let state = self.state.lock().unwrap();
        let mut last = state.last.snap;
        if state.last.external_handles {
            if let Some(LazySlot::Cached(c)) = state.last.slots.get(&state.last.latest) {
                let guard = c.lock().unwrap();
                last.latest_loc = extract_vec3(&guard["loc"]);
                last.latest_dest = extract_vec3(&guard["dest"]);
                last.latest_w = guard.get("w").map(number).unwrap_or(f64::NAN);
            }
        }
        (
            state.action.clone(),
            last,
            (state.position.reaction, state.position.w),
        )
    }
    pub fn last_latest_name(&self) -> Option<Arc<str>> {
        self.state.lock().unwrap().last.latest_name.clone()
    }
    pub fn last_frame(&self) -> LastFrame {
        let mut state = self.state.lock().unwrap();
        let latest_id = state.last.latest;
        let latest = state.last.materialize_id(latest_id).lock().unwrap().shared();
        let block = state.last.block.materialize().lock().unwrap().shared();
        let packet_entries: Vec<(Arc<str>, u64)> = state
            .last
            .packets
            .iter()
            .map(|(k, &v)| (k.clone(), v))
            .collect();
        let mut packets = BTreeMap::new();
        for (key, slot_id) in packet_entries {
            let shared = state.last.materialize_id(slot_id).lock().unwrap().shared();
            packets.insert(key, shared);
        }
        LastFrame {
            latest,
            block,
            packets: Arc::new(packets),
        }
    }
    pub fn last_frame_shared(&self) -> Arc<LastFrame> {
        let mut state = self.state.lock().unwrap();
        if !state.last.external_handles {
            if let Some(cached) = &state.last.frame_cache {
                return cached.clone();
            }
        }
        let latest_id = state.last.latest;
        let latest = state.last.materialize_id(latest_id).lock().unwrap().shared();
        let block = state.last.block.materialize().lock().unwrap().shared();
        let packet_entries: Vec<(Arc<str>, u64)> = state
            .last
            .packets
            .iter()
            .map(|(k, &v)| (k.clone(), v))
            .collect();
        let mut packets = BTreeMap::new();
        for (key, slot_id) in packet_entries {
            let shared = state.last.materialize_id(slot_id).lock().unwrap().shared();
            packets.insert(key, shared);
        }
        let frame = Arc::new(LastFrame {
            latest,
            block,
            packets: Arc::new(packets),
        });
        if !state.last.external_handles {
            state.last.frame_cache = Some(frame.clone());
        }
        frame
    }
    pub fn set_action_speed(&self, value: Value) -> Result<()> {
        anyhow::ensure!(value.is_object(), "Invalid action speed");
        let typed = Speed {
            real: value.get("real").map(number).unwrap_or(f64::NAN),
            stage: value.get("stage").map(number).unwrap_or(f64::NAN),
            projectile: value.get("projectile").map(number).unwrap_or(f64::NAN),
            fixed: value.get("fixed").map(number).unwrap_or(f64::NAN),
            not_fixed: value.get("not_fixed").map(number).unwrap_or(f64::NAN),
        };
        let mut state = self.state.lock().unwrap();
        let action = Arc::make_mut(&mut state.action);
        action.speed = Arc::new(value);
        action.speed_typed = typed;
        action.speed_real = typed.real;
        action.has_speed = true;
        action.cache = None;
        Ok(())
    }
    /// Move the start of the running action `by` ms later.
    pub fn delay_action_start(&self, id: u32, by: u64) -> bool {
        let mut state = self.state.lock().unwrap();
        if !state.action.in_action || state.action.last_stage_id != id {
            return false;
        }
        let action = Arc::make_mut(&mut state.action);
        let Some(start) = action.last_stage_time_u64 else {
            return false;
        };
        action.last_stage_time_u64 = Some(start + by);
        action.last_stage_time = (start + by) as f64;
        action.cache = None;
        true
    }
    pub fn set_action_speed_typed(&self, speed: Speed) {
        let mut state = self.state.lock().unwrap();
        let action = Arc::make_mut(&mut state.action);
        action.speed = null_arc();
        action.speed_typed = speed;
        action.speed_real = speed.real;
        action.has_speed = true;
        action.cache = None;
    }
    pub fn set_action_effects(&self, effects: Value) -> Result<()> {
        anyhow::ensure!(effects.is_object(), "Action effects must be an object");
        let typed = AppliedEffects::from_value(&effects);
        let mut state = self.state.lock().unwrap();
        let action = Arc::make_mut(&mut state.action);
        action.effects = Arc::new(effects);
        action.effects_typed = typed;
        action.has_effects = true;
        action.cache = None;
        Ok(())
    }
    pub fn set_action_effects_typed(&self, effects: AppliedEffects) -> Result<()> {
        let mut state = self.state.lock().unwrap();
        let action = Arc::make_mut(&mut state.action);
        action.effects = null_arc();
        action.effects_typed = effects;
        action.has_effects = true;
        action.cache = None;
        Ok(())
    }
    pub fn position_shared(&self) -> Arc<Value> {
        self.state.lock().unwrap().position.shared()
    }
    pub fn position_loc_w(&self) -> (Vec3, f64) {
        let state = self.state.lock().unwrap();
        (state.position.reaction, state.position.w)
    }
    pub fn position_info(&self) -> Value {
        (*self.position_shared()).clone()
    }
    pub fn last_latest_shared(&self) -> Arc<Value> {
        let mut state = self.state.lock().unwrap();
        let latest_id = state.last.latest;
        state.last.materialize_id(latest_id).lock().unwrap().shared()
    }
    pub fn last_instant_shared(&self) -> Arc<Value> {
        let mut state = self.state.lock().unwrap();
        state.last.instant.materialize().lock().unwrap().shared()
    }
    pub fn skill_list(&self) -> Value {
        (*self.skill_list_shared()).clone()
    }
    pub fn skill_list_shared(&self) -> Arc<Value> {
        self.state.lock().unwrap().last.skill_list.clone()
    }
    pub fn passives(&self) -> Value {
        (*self.passives_shared()).clone()
    }
    pub fn passives_shared(&self) -> Arc<Value> {
        self.state.lock().unwrap().last.passives.clone()
    }
    pub fn passives_set_shared(&self) -> Arc<HashSet<Box<str>>> {
        self.state.lock().unwrap().last.passives_set.clone()
    }
    pub fn passives_version(&self) -> u64 {
        self.passives_version.load(Ordering::Acquire)
    }
    pub fn last_info(&self) -> Value {
        let state = self.state.lock().unwrap();
        let packets: serde_json::Map<_, _> = state
            .last
            .packets
            .iter()
            .map(|(name, &slot_id)| {
                (
                    name.to_string(),
                    state.last.slots[&slot_id].snapshot_value(),
                )
            })
            .collect();
        json!({"latest":state.last.slots[&state.last.latest].snapshot_value(),"defendSuccess":state.last.block.snapshot_value(),"packet":packets,"skillList":*state.last.skill_list})
    }
    pub fn cache_packet(&self, name: &str, event: Value) {
        self.last(name, event);
    }
    pub fn last_packet(&self, name: &str) -> Option<Cached> {
        let mut state = self.state.lock().unwrap();
        let slot_id = *state.last.packets.get(name)?;
        let found = state.last.materialize_id(slot_id);
        state.last.external_handles = true;
        state.last.frame_cache = None;
        Some(found)
    }
    pub fn packet_for_skill(&self, skill: u32) -> Option<Cached> {
        let mut state = self.state.lock().unwrap();
        let slot_id = *state.last.skills.get(&skill)?;
        let found = state.last.materialize_id(slot_id);
        state.last.external_handles = true;
        state.last.frame_cache = None;
        Some(found)
    }
    pub fn cooldown_data(&self, skill: u32, server: bool) -> Option<Cached> {
        let state = self.state.lock().unwrap();
        if server {
            state.server.get(&skill)
        } else {
            state.cooldowns.get(&skill)
        }
        .cloned()
    }
    pub fn cooldown_snap(&self, skill: u32, server: bool) -> Option<CooldownSnap> {
        let state = self.state.lock().unwrap();
        let entry = if server {
            state.server_fast.get(&skill)
        } else {
            state.cooldown_fast.get(&skill)
        }?;
        Some(CooldownSnap {
            time: entry.time,
            cooldown: entry.cooldown,
            source: entry.source,
            fake: entry.fake,
            is_reset: entry.is_reset,
        })
    }
    /// Source aliases the same cooldown object under base/full IDs and in both
    /// caches. Apply the out-of-combat item adjustment once per object.
    pub fn decrease_cooldowns(&self, amount: f64) {
        let mut state = self.state.lock().unwrap();
        let mut seen = std::collections::HashSet::new();
        for data in state.cooldowns.values().chain(state.server.values()) {
            if seen.insert(Arc::as_ptr(data) as usize) {
                let mut data = data.lock().unwrap();
                data["cooldown"] = json!(number(&data["cooldown"]) - amount);
            }
        }
        for fast in state.cooldown_fast.values_mut() {
            fast.cooldown -= amount;
        }
        for fast in state.server_fast.values_mut() {
            fast.cooldown -= amount;
        }
    }
    pub fn is_on_cooldown(&self, skill: u32, original: Option<u32>) -> Result<bool> {
        let now = (self.wall)() as f64;
        let check = {
            let state = self.state.lock().unwrap();
            let stack_used = original.and_then(|orig| {
                state
                    .cooldown_fast
                    .get(&orig)
                    .filter(|f| f.has_used_stacks)
                    .map(|f| {
                        let used = f.used_stacks
                            - if f.time + f.next_stack_cooldown > now {
                                0.0
                            } else {
                                1.0
                            };
                        (orig, used)
                    })
            });
            match stack_used {
                Some((orig, used)) => Err((orig, used)),
                None => Ok(state
                    .cooldown_fast
                    .get(&skill)
                    .is_some_and(|f| f.time + f.cooldown > now)),
            }
        };
        match check {
            Ok(on_cd) => Ok(on_cd),
            Err((orig, used)) => Ok((self.view.max_stack)(orig)? == used),
        }
    }
    pub fn is_on_cooldown_base(&self, skill: u32) -> bool {
        let now = (self.wall)() as f64;
        self.state
            .lock()
            .unwrap()
            .cooldown_fast
            .get(&skill)
            .is_some_and(|f| f.time + f.cooldown > now)
    }
    pub fn fear(&self, game_id: u64, enabled: bool) {
        if self.library.is_me(game_id) {
            self.state.lock().unwrap().feared = enabled;
        }
    }
    pub fn crowd_control_fast(
        &self,
        skill_type: u32,
        abnorm_cc: std::result::Result<i32, &'static str>,
        knockdown: bool,
    ) -> Result<i32> {
        let code = abnorm_cc.map_err(|msg| anyhow::anyhow!(msg))?;
        if code != 0 {
            return Ok(code);
        }
        let state = self.state.lock().unwrap();
        if state.feared {
            return Ok(-21);
        }
        let in_action = state.action.in_action && knockdown;
        if state.action.in_special_action {
            if state.action.last_stage_push {
                return Ok(-23);
            }
            if state.action.last_stage_has_anim_seq && !in_action {
                return Ok(-24);
            }
        }
        if in_action && skill_type != 27 {
            return Ok(-22);
        }
        Ok(0)
    }
    pub fn crowd_control<T: Borrow<Value>>(
        &self,
        skill_type: u32,
        active: &[T],
        knockdown: bool,
        abnormalities: &Value,
    ) -> Result<i32> {
        for abnormality in active {
            let abnormality = abnormality.borrow();
            if [10152220, 10152221, 905649].contains(&id(&abnormality["id"])) {
                continue;
            }
            for effect in abnormality["AbnormalityEffect"]
                .as_array()
                .into_iter()
                .flatten()
            {
                match id(&effect["type"]) {
                    211 => {
                        if {
                            let status = abnormalities
                                .get(id(&abnormality["id"]).to_string())
                                .and_then(|v| v.get("status"))
                                .ok_or_else(|| {
                                    anyhow::anyhow!("Active abnormality status is unavailable")
                                })?;
                            crate::settings::truthy(
                                status
                                    .as_array()
                                    .and_then(|v| v.get(16))
                                    .or_else(|| status.get("16"))
                                    .unwrap_or(&Value::Null),
                            )
                        } {
                            continue;
                        }
                        return Ok(-1211);
                    }
                    232 => return Ok(-1232),
                    274 if skill_type != 27 => return Ok(-1274),
                    _ => {}
                }
            }
        }
        let state = self.state.lock().unwrap();
        if state.feared {
            return Ok(-21);
        }
        let in_action = state.action.in_action && knockdown;
        if state.action.in_special_action {
            if state.action.last_stage_push {
                return Ok(-23);
            }
            if state.action.last_stage_has_anim_seq && !in_action {
                return Ok(-24);
            }
        }
        if in_action && skill_type != 27 {
            return Ok(-22);
        }
        Ok(0)
    }
    pub fn snapshot(&self) -> Value {
        let state = self.state.lock().unwrap();
        let map = |values: &BTreeMap<u32, Cached>| {
            Value::Object(
                values
                    .iter()
                    .map(|(key, value)| (key.to_string(), value.lock().unwrap().clone()))
                    .collect(),
            )
        };
        let mut packets = serde_json::Map::from_iter([("_time".into(), json!(0))]);
        packets.extend(state.last.packets.iter().map(|(key, &slot_id)| {
            (key.to_string(), state.last.slots[&slot_id].snapshot_value())
        }));
        let mut skills = Value::Object(
            state
                .last
                .skills
                .iter()
                .map(|(key, &slot_id)| {
                    (key.to_string(), state.last.slots[&slot_id].snapshot_value())
                })
                .collect(),
        );
        skills["_time"] = json!(0);
        json!({"action":state.action.to_value(),"last":{"packet":packets,"latest":state.last.slots[&state.last.latest].snapshot_value(),"skill":skills,"instantMove":state.last.instant.snapshot_value(),"cPlayerLocation":state.last.location.snapshot_value(),"defendSuccess":state.last.block.snapshot_value(),"skillList":*state.last.skill_list},"cooldown":{"skills":map(&state.cooldowns),"server":map(&state.server)},"position":state.position.to_snapshot_value(),"crowdControl":{"feared":state.feared}})
    }
}
fn flat_has_skill(reader: FlatReader<'_>, field: FlatField) -> bool {
    if let Some(s) = reader.read_skill(field) {
        return s.id != 0 || s.kind != 0 || s.npc;
    }
    if let Some(b) = reader.read_bool(field) {
        return b;
    }
    reader.read_u64(field).is_some_and(|n| n != 0)
}
enum PositionOutcome {
    Pass,
    Suppress,
    Tick,
}
impl Drop for Core {
    fn drop(&mut self) {
        if let Some(timer) = self.state.lock().unwrap().timer {
            self.runtime.clone().cancel_timer(timer);
        }
    }
}
