//! PR's independent actual/server effect caches and effect calculations.
//! Resolver/datacenter dependencies are required; whole-mod registration waits
//! for their live bindings and the complete emulation/plugin path.
use super::skills::metadata::{Tables, TypedEffectMod, TypedEffectSource};
use crate::{
    library_state::Library,
    ports::Millis,
    runtime::{Owner, Runtime},
};
use anyhow::{ensure, Context, Result};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    sync::{
        atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering},
        Arc, Mutex, OnceLock,
    },
};
use toolbox_core::{FieldValue, HookFilter, HookOptions};
use toolbox_plugin::Dispatch;
#[derive(Clone, Copy, Debug)]
pub struct AppliedEffects {
    pub abnorm_speed: f64,
    pub passive_speed: f64,
    pub abnorm_cooldown_value: f64,
    pub abnorm_cooldown_rate: f64,
    pub passive_cooldown_rate: f64,
    pub charge_speed: f64,
    pub lockon: f64,
    pub block: bool,
    pub stamina: f64,
    pub attack_speed: f64,
    pub reset: bool,
    pub dist: f64,
    pub noct: f64,
    pub transform: u32,
    pub effect_scale: f64,
}
impl Default for AppliedEffects {
    fn default() -> Self {
        Self {
            abnorm_speed: 1.,
            passive_speed: 1.,
            abnorm_cooldown_value: 0.,
            abnorm_cooldown_rate: 0.,
            passive_cooldown_rate: 0.,
            charge_speed: 0.,
            lockon: 0.,
            block: false,
            stamina: 0.,
            attack_speed: 1.,
            reset: false,
            dist: 1.,
            noct: 1.,
            transform: 0,
            effect_scale: 1.,
        }
    }
}
impl AppliedEffects {
    pub const UNSET: Self = Self {
        abnorm_speed: f64::NAN,
        passive_speed: f64::NAN,
        abnorm_cooldown_value: f64::NAN,
        abnorm_cooldown_rate: f64::NAN,
        passive_cooldown_rate: f64::NAN,
        charge_speed: f64::NAN,
        lockon: f64::NAN,
        block: false,
        stamina: f64::NAN,
        attack_speed: f64::NAN,
        reset: false,
        dist: f64::NAN,
        noct: f64::NAN,
        transform: 0,
        effect_scale: f64::NAN,
    };
    pub fn from_value(v: &Value) -> Self {
        Self {
            abnorm_speed: number(v.get("abnormSpeed")),
            passive_speed: number(v.get("passiveSpeed")),
            abnorm_cooldown_value: v
                .get("abnormCooldownValue")
                .map(|x| number(Some(x)))
                .unwrap_or(0.),
            abnorm_cooldown_rate: v
                .get("abnormCooldownRate")
                .map(|x| number(Some(x)))
                .unwrap_or(0.),
            passive_cooldown_rate: v
                .get("passiveCooldownRate")
                .map(|x| number(Some(x)))
                .unwrap_or(0.),
            charge_speed: number(v.get("chargeSpeed")),
            lockon: number(v.get("lockon")),
            block: truth(&v["block"]),
            stamina: number(v.get("stamina")),
            attack_speed: number(v.get("attackSpeed")),
            reset: truth(&v["reset"]),
            dist: number(v.get("dist")),
            noct: number(v.get("noct")),
            transform: if truth(&v["transform"]) {
                number(v.get("transform")) as u32
            } else {
                0
            },
            effect_scale: number(v.get("effectScale")),
        }
    }
    pub fn to_value(self) -> Value {
        json!({
            "abnormSpeed": self.abnorm_speed,
            "passiveSpeed": self.passive_speed,
            "chargeSpeed": self.charge_speed,
            "lockon": self.lockon,
            "block": self.block,
            "stamina": self.stamina,
            "attackSpeed": self.attack_speed,
            "reset": self.reset,
            "dist": self.dist,
            "noct": self.noct,
            "transform": self.transform,
            "effectScale": self.effect_scale,
        })
    }
}
#[derive(Clone, Copy, Debug)]
pub struct AbnormSnap {
    pub id: u32,
    pub stacks: f64,
    pub duration: f64,
    pub time: f64,
    pub fake: bool,
}
#[derive(Clone, Debug)]
struct AbnormEntry {
    id: u32,
    stacks: f64,
    stacks_u64: Option<u64>,
    duration: f64,
    time: f64,
    time_u64: Option<u64>,
    fake: bool,
    immune_16: Option<bool>,
    status_json: Option<Value>,
    raw: Option<Value>,
}
impl AbnormEntry {
    fn snap(&self) -> AbnormSnap {
        AbnormSnap {
            id: self.id,
            stacks: self.stacks,
            duration: self.duration,
            time: self.time,
            fake: self.fake,
        }
    }
    fn to_value(&self) -> Value {
        if let Some(raw) = &self.raw {
            return raw.clone();
        }
        let stacks = match self.stacks_u64 {
            Some(s) => json!(s),
            None => json!(self.stacks),
        };
        let time = match self.time_u64 {
            Some(t) => json!(t),
            None => json!(self.time),
        };
        let status = self.status_json.clone().unwrap_or_else(|| json!({}));
        json!({"id": self.id, "stacks": stacks, "duration": self.duration, "status": status, "time": time, "fake": self.fake})
    }
    fn from_restored(id_num: u32, v: &Value) -> Self {
        let immune_16 = v.get("status").map(|status| {
            truth(
                status
                    .as_array()
                    .and_then(|arr| arr.get(16))
                    .or_else(|| status.get("16"))
                    .unwrap_or(&Value::Null),
            )
        });
        Self {
            id: v.get("id").and_then(Value::as_u64).map(|x| x as u32).unwrap_or(id_num),
            stacks: number(v.get("stacks")),
            stacks_u64: v.get("stacks").and_then(Value::as_u64),
            duration: number(v.get("duration")),
            time: number(v.get("time")),
            time_u64: v.get("time").and_then(Value::as_u64),
            fake: truth(v.get("fake").unwrap_or(&Value::Null)),
            immune_16,
            status_json: v.get("status").cloned(),
            raw: Some(v.clone()),
        }
    }
}
#[derive(Default)]
struct TypedState {
    abnormality: BTreeMap<u32, AbnormEntry>,
    server_abnormality: BTreeMap<u32, AbnormEntry>,
    extra_abnormality: Vec<(String, Value)>,
    extra_server_abnormality: Vec<(String, Value)>,
    glyphs: HashMap<Box<str>, bool>,
    buffs: HashMap<Box<str>, bool>,
    armor_rolls: HashMap<Box<str>, bool>,
    gear_passivities: HashMap<Box<str>, bool>,
    etching_passivities: HashMap<Box<str>, bool>,
    polishing: HashMap<Box<str>, bool>,
    talents: HashMap<Box<str>, Option<f64>>,
    info_abnorm_dirty: bool,
}
fn fmt_u32_buf(mut n: u32, buf: &mut [u8; 12]) -> &str {
    let mut i = buf.len();
    if n == 0 {
        i -= 1;
        buf[i] = b'0';
    } else {
        while n > 0 {
            i -= 1;
            buf[i] = b'0' + (n % 10) as u8;
            n /= 10;
        }
    }
    std::str::from_utf8(&buf[i..]).unwrap()
}
pub struct Contracts {
    pub skill_effects: Arc<dyn Fn(u32) -> Result<Value> + Send + Sync>,
    pub categories: Arc<dyn Fn(u32) -> Result<Vec<u32>> + Send + Sync>,
    pub abnormal_data: Arc<dyn Fn(u32) -> Option<Arc<Value>> + Send + Sync>,
    pub passives: Arc<dyn Fn() -> Value + Send + Sync>,
    pub enabled: Arc<dyn Fn() -> bool + Send + Sync>,
}

#[cfg(test)]
mod snapshot_tests {
    use super::*;
    #[test]
    fn shared_effects_keep_old_frames_stable_and_active_ids_keep_numeric_order() {
        let Some(rig) = crate::prediction::test_support::Rig::new(3) else { return; };
        let effects = &rig.host.kernel.effects;
        let before = effects.shared();
        assert!(Arc::ptr_eq(&before, &effects.shared()));
        let mut restored = effects.snapshot();
        restored["abnormality"] = json!({"10":{"id":10},"2":{"id":2},"0":{"id":0}});
        effects.restore(restored).unwrap();
        assert_eq!(before["abnormality"], json!({}));
        assert_eq!(effects.active_ids(), vec![0, 2, 10]);
        assert!(!Arc::ptr_eq(&before, &effects.shared()));
    }
    #[test]
    fn applied_typed_matches_applied_shared_across_edge_cases() {
        let Some(rig) = crate::prediction::test_support::Rig::new(3) else { return; };
        let table = json!({
            "10100": {
                "categories": [100, 200],
                "appliedEffects": {
                    "abnormal": {
                        "401706": { "attackSpeed": 1.05, "abnormSpeed": 0.1, "requiresAbnormality": [500] },
                        "401707": { "requireBlock": true, "distModifier": 1.25 }
                    },
                    "passivity": {
                        "111": { "passiveSpeed": 0.15, "stamina": -50 },
                        "222": { "noct": 0.08, "moreLockonTargets": 2 },
                        "333": { "chargeSpeed": 0.2 }
                    },
                    "skillPolishing": {
                        "9001": { "effectScale": 1.5, "reset": true }
                    },
                    "talent": {
                        "700-3": { "transform": 10130 },
                        "701": { "stamina": 25 }
                    }
                }
            },
            "10200": {
                "categories": [300],
                "appliedEffects": {
                    "abnormal": {
                        "401706": { "requiresAbnormality": "not-an-array" }
                    }
                }
            }
        });
        rig.host.kernel.tables.replace(table, json!({})).unwrap();
        *rig.records.lock().unwrap() = json!({
            "abnormality": {
                "600": {
                    "id": 600,
                    "bySkillCategory": [100],
                    "AbnormalityEffect": [
                        { "type": 28, "value": 1.2 },
                        { "type": 29, "value": 1.35 }
                    ]
                }
            }
        });
        let mut state = rig.host.kernel.effects.snapshot();
        state["abnormality"] = json!({
            "401706": { "id": 401706, "time": 10, "duration": 5000, "stacks": 1, "status": {} },
            "500": { "id": 500, "time": 10, "duration": 5000, "stacks": 1, "status": {} },
            "600": { "id": 600, "time": 10, "duration": 5000, "stacks": 1, "status": {} }
        });
        // Glyph 222=false must shadow buffs 222=true (exact JS .or_else() parity).
        state["glyphs"] = json!({ "111": true, "222": false });
        state["buffs"] = json!({ "222": true, "333": true });
        state["skillPolishing"] = json!({ "9001": true });
        state["talents"] = json!({ "700": 3 });
        rig.host.kernel.effects.restore(state).unwrap();

        let shared = rig.host.kernel.effects.applied_shared(10100).unwrap();
        let expected = AppliedEffects::from_value(&shared);
        let typed = rig.host.kernel.effects.applied_typed(10100).unwrap();
        assert_eq!(typed.abnorm_speed.to_bits(), expected.abnorm_speed.to_bits());
        assert_eq!(typed.passive_speed.to_bits(), expected.passive_speed.to_bits());
        assert_eq!(typed.charge_speed.to_bits(), expected.charge_speed.to_bits());
        assert_eq!(typed.lockon.to_bits(), expected.lockon.to_bits());
        assert_eq!(typed.block, expected.block);
        assert_eq!(typed.stamina.to_bits(), expected.stamina.to_bits());
        assert_eq!(typed.attack_speed.to_bits(), expected.attack_speed.to_bits());
        assert_eq!(typed.reset, expected.reset);
        assert_eq!(typed.dist.to_bits(), expected.dist.to_bits());
        assert_eq!(typed.noct.to_bits(), expected.noct.to_bits());
        assert_eq!(typed.transform, expected.transform);
        assert_eq!(typed.effect_scale.to_bits(), expected.effect_scale.to_bits());
        assert!(typed.block);
        assert_eq!(typed.transform, 10130);
        assert_eq!(typed.noct, 1.0); // shadowed by glyph 222=false
        assert_eq!(typed.stamina, -25.0); // -50 from 111 + 25 from absent talent 701
        assert!(rig.host.kernel.effects.applied_typed(10200).is_err());
    }
}
pub struct DerivedEffects {
    pub active_redirects: HashMap<u32, (u32, f64)>,
    pub type_334_values: Box<[f64]>,
    pub cat_239_method_3: Box<[u32]>,
    pub cc_normal: std::result::Result<i32, &'static str>,
    pub cc_retaliate: std::result::Result<i32, &'static str>,
}
impl DerivedEffects {
    fn empty_arc() -> Arc<Self> {
        static EMPTY: OnceLock<Arc<DerivedEffects>> = OnceLock::new();
        EMPTY
            .get_or_init(|| {
                Arc::new(Self {
                    active_redirects: HashMap::new(),
                    type_334_values: Box::new([]),
                    cat_239_method_3: Box::new([]),
                    cc_normal: Ok(0),
                    cc_retaliate: Ok(0),
                })
            })
            .clone()
    }
}
/// The archer's Wind Walk needs less stamina than the tables say, and only the server knows how much.
/// So it is cast until the server says no, and from then on not with that little stamina.
#[derive(Default)]
pub struct WindWalk(Mutex<WindWalkState>);
#[derive(Default)]
struct WindWalkState {
    /// How much stamina the cast that waits for the server is short of.
    asked: Option<f64>,
    /// The smallest shortage the server said no to.
    refused: Option<f64>,
    started: Option<u64>,
}
impl WindWalk {
    /// Whether there is too little stamina for a cast that is `short` of the cost in the tables.
    pub fn too_short(&self, short: f64) -> bool {
        let mut state = self.0.lock().unwrap();
        state.asked = (short > 0.).then_some(short);
        short > 0. && state.refused.is_some_and(|refused| short >= refused)
    }
    pub fn started(&self, now: u64) {
        let mut state = self.0.lock().unwrap();
        state.started = Some(now);
        if let Some(short) = state.asked.take() {
            if state.refused.is_some_and(|refused| short >= refused) {
                state.refused = Some(short + 1.);
            }
        }
    }
    /// The server said no. True if that was for the stamina, not for pressing the key twice.
    pub fn refused(&self, now: u64) -> bool {
        let mut state = self.0.lock().unwrap();
        let Some(short) = state.asked.take() else { return false };
        if state.started.is_some_and(|started| now.saturating_sub(started) < 1000) {
            return false;
        }
        state.refused = Some(state.refused.map_or(short, |refused| refused.min(short)));
        true
    }
    pub fn forget(&self) {
        *self.0.lock().unwrap() = WindWalkState::default();
    }
}
pub struct Effects {
    info: Mutex<crate::snapshot_value::SnapshotValue>,
    typed: Mutex<TypedState>,
    identities: Mutex<(u64, std::collections::BTreeMap<(bool, u32), u64>)>,
    warrior_buff: AtomicBool,
    active_count: AtomicUsize,
    has_disabled_categories: AtomicBool,
    pub wind_walk: WindWalk,
    categories_map: Mutex<HashMap<u32, bool>>,
    version: AtomicU64,
    passives_shared: OnceLock<Arc<dyn Fn() -> Arc<Value> + Send + Sync>>,
    passives_set: OnceLock<Arc<dyn Fn() -> Arc<HashSet<Box<str>>> + Send + Sync>>,
    passivity_data: OnceLock<Arc<dyn Fn(u32) -> Option<Arc<Value>> + Send + Sync>>,
    crystal_passivities: OnceLock<Arc<dyn Fn(u32) -> Vec<u32> + Send + Sync>>,
    item_passivities: OnceLock<Arc<dyn Fn(u32) -> Vec<u32> + Send + Sync>>,
    tables: OnceLock<Arc<Tables>>,
    cache_key: OnceLock<Arc<dyn Fn() -> Option<(u64, u64)> + Send + Sync>>,
    applied_cache: Mutex<((u64, u64, u64), HashMap<u32, (Arc<Value>, AppliedEffects)>)>,
    applied_typed_cache: Mutex<((u64, u64, u64), HashMap<u32, AppliedEffects>)>,
    active_effects_cache: Mutex<((u64, u64), Arc<Vec<Arc<Value>>>)>,
    derived_cache: Mutex<((u64, u64), Arc<DerivedEffects>)>,
    library: Arc<Library>,
    view: Contracts,
    wall: Millis,
    runtime: Runtime,
}
fn blank() -> Value {
    json!({"abnormality":{},"serverAbnormality":{},"glyphs":{},"buffs":{},"talents":{},"skillPolishing":{},"category":{},"armorRolls":{}})
}
fn ordered(value: &Value) -> Vec<(String, Value)> {
    let mut values: Vec<_> = value
        .as_object()
        .map(|map| {
            map.iter()
                .map(|(key, value)| (key.clone(), value.clone()))
                .collect()
        })
        .unwrap_or_default();
    values.sort_by(|(a, _), (b, _)| {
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
    values
}
fn number(value: Option<&Value>) -> f64 {
    value.map(crate::js_number::number).unwrap_or(f64::NAN)
}
fn id(value: &Value) -> u32 {
    value.as_u64().unwrap_or(0) as u32
}
fn truth(value: &Value) -> bool {
    crate::settings::truthy(value)
}
fn numeric(value: &Value, number: f64) -> bool {
    value.is_number() && self::number(Some(value)) == number
}
impl Effects {
    pub fn install(
        runtime: &mut Runtime,
        owner: &Owner,
        dispatch: &mut Dispatch,
        library: Arc<Library>,
        wall: Millis,
        view: Contracts,
    ) -> Result<Arc<Self>> {
        let effects = Arc::new(Self {
            info: Mutex::new(blank().into()),
            typed: Mutex::new(TypedState::default()),
            identities: Mutex::new((0, std::collections::BTreeMap::new())),
            warrior_buff: AtomicBool::new(false),
            active_count: AtomicUsize::new(0),
            has_disabled_categories: AtomicBool::new(false),
            wind_walk: WindWalk::default(),
            categories_map: Mutex::new(HashMap::new()),
            version: AtomicU64::new(0),
            passives_shared: OnceLock::new(),
            passives_set: OnceLock::new(),
            passivity_data: OnceLock::new(),
            crystal_passivities: OnceLock::new(),
            item_passivities: OnceLock::new(),
            tables: OnceLock::new(),
            cache_key: OnceLock::new(),
            applied_cache: Mutex::new(((u64::MAX, u64::MAX, u64::MAX), HashMap::new())),
            applied_typed_cache: Mutex::new(((u64::MAX, u64::MAX, u64::MAX), HashMap::new())),
            active_effects_cache: Mutex::new(((u64::MAX, u64::MAX), Arc::new(Vec::new()))),
            derived_cache: Mutex::new(((u64::MAX, u64::MAX), DerivedEffects::empty_arc())),
            library,
            view,
            wall,
            runtime: runtime.clone(),
        });
        for name in ["S_LOGIN", "S_RETURN_TO_LOBBY"] {
            let state = effects.clone();
            runtime.hook_event(
                owner,
                dispatch,
                name,
                HookOptions {
                    order: -100.,
                    ..Default::default()
                },
                move |_, _| {
                    state.reset();
                    None
                },
            )?;
        }
        let state = effects.clone();
        runtime.hook_event(
            owner,
            dispatch,
            "S_ITEMLIST",
            HookOptions {
                order: 95.,
                filter: HookFilter {
                    fake: None,
                    ..Default::default()
                },
                once: false,
            },
            move |_, _| {
                state.armor_rolls();
                None
            },
        )?;
        for name in [
            "S_ABNORMALITY_BEGIN",
            "S_ABNORMALITY_REFRESH",
            "S_ABNORMALITY_END",
        ] {
            let version = effects.library.packet_version(name, None)?;
            let layout = dispatch.flat_layout(name, Some(version))?;
            let target_f = layout.as_ref().and_then(|l| l.field("target"));
            let id_f = layout.as_ref().and_then(|l| l.field("id"));
            let stacks_f = layout.as_ref().and_then(|l| l.field("stacks"));
            let dur_f = layout.as_ref().and_then(|l| l.field("duration"));
            for server in [false, true] {
                let state = effects.clone();
                runtime.hook_lazy_readonly(
                    owner,
                    dispatch,
                    name,
                    version,
                    HookOptions {
                        order: if server { -100. } else { 95. },
                        filter: HookFilter {
                            fake: if server { Some(false) } else { None },
                            ..Default::default()
                        },
                        once: false,
                    },
                    move |dispatch, view, fake, _| {
                        if let (Some(tf), Some(idf), Some(r)) = (target_f, id_f, view.flat()) {
                            if !r.read_u64(tf).is_some_and(|gid| state.library.is_me(gid)) {
                                return None;
                            }
                            if let Some(abnorm_id) = r.read_u32(idf) {
                                let stacks = stacks_f
                                    .and_then(|f| r.read_u64(f))
                                    .unwrap_or(0);
                                let duration = dur_f
                                    .and_then(|f| r.read_f64(f))
                                    .unwrap_or(f64::NAN);
                                if let Err(error) = state.abnormality_raw(
                                    name,
                                    abnorm_id,
                                    stacks,
                                    duration,
                                    fake,
                                    server,
                                ) {
                                    state
                                        .runtime
                                        .record_error(format!("PR effects {name}: {error:#}"));
                                }
                                return None;
                            }
                        }
                        let Ok(packet) = view.parsed(dispatch) else {
                            return None;
                        };
                        if !packet
                            .get("target")
                            .and_then(FieldValue::as_u64)
                            .is_some_and(|gid| state.library.is_me(gid))
                        {
                            return None;
                        }
                        let event = crate::game_model::shared_packet(dispatch, version, packet);
                        if let Err(error) = state.abnormality(name, &event, fake, server) {
                            state
                                .runtime
                                .record_error(format!("PR effects {name}: {error:#}"));
                        }
                        None
                    },
                )?;
            }
        }
        for name in [
            "S_HOLD_ABNORMALITY_ADD",
            "S_CLEAR_ALL_HOLDED_ABNORMALITY",
            "S_CREST_INFO",
            "S_CREST_APPLY",
            "S_SKILL_CATEGORY",
            "S_LOAD_EP_INFO",
            "TTB_S_LOAD_EP_PAGE",
            "S_PLAYER_RESET_EP",
            "S_LEARN_EP_PERK",
            "S_RP_SKILL_POLISHING_LIST",
            "S_CREATURE_LIFE",
        ] {
            let state = effects.clone();
            let version = effects.library.packet_version(name, None)?;
            runtime.hook_parsed_readonly(
                owner,
                dispatch,
                name,
                version,
                HookOptions {
                    order: 95.,
                    filter: HookFilter {
                        fake: None,
                        ..Default::default()
                    },
                    once: false,
                },
                move |dispatch, packet, _, _| {
                    if name == "S_CREATURE_LIFE"
                        && !packet
                            .get("gameId")
                            .and_then(FieldValue::as_u64)
                            .is_some_and(|gid| state.library.is_me(gid))
                    {
                        return None;
                    }
                    let event = crate::game_model::shared_packet(dispatch, version, packet);
                    if let Err(error) = state.packet(name, &event) {
                        state
                            .runtime
                            .record_error(format!("PR effects {name}: {error:#}"));
                    }
                    None
                },
            )?;
        }
        Ok(effects)
    }
    pub fn bind_fast_cache(
        &self,
        passives: Arc<dyn Fn() -> Arc<Value> + Send + Sync>,
        passives_set: Arc<dyn Fn() -> Arc<HashSet<Box<str>>> + Send + Sync>,
        tables: Arc<Tables>,
        cache_key: Arc<dyn Fn() -> Option<(u64, u64)> + Send + Sync>,
    ) {
        let _ = self.passives_shared.set(passives);
        let _ = self.passives_set.set(passives_set);
        let _ = self.tables.set(tables);
        let _ = self.cache_key.set(cache_key);
    }
    pub fn bind_gunner_data(
        &self,
        passivity_data: Arc<dyn Fn(u32) -> Option<Arc<Value>> + Send + Sync>,
        crystal_passivities: Arc<dyn Fn(u32) -> Vec<u32> + Send + Sync>,
        item_passivities: Arc<dyn Fn(u32) -> Vec<u32> + Send + Sync>,
    ) {
        let _ = self.passivity_data.set(passivity_data);
        let _ = self.crystal_passivities.set(crystal_passivities);
        let _ = self.item_passivities.set(item_passivities);
    }
    pub fn invalidate_cache(&self) {
        self.version.fetch_add(1, Ordering::AcqRel);
    }
    /// The buffs on this character that change cooldowns, and how much of the cooldown of a skill in
    /// `categories` they leave. `server` asks for what the server has told so far, without predictions.
    pub fn cooldown_buffs(&self, categories: &[u32], server: bool) -> (Vec<u32>, f64) {
        let active: Vec<(u32, f64)> = {
            let typed = self.typed.lock().unwrap();
            let map = if server { &typed.server_abnormality } else { &typed.abnormality };
            map.iter().map(|(&id, entry)| (id, if entry.stacks >= 1. { entry.stacks } else { 1. })).collect()
        };
        let (mut ids, mut left) = (Vec::new(), 1.);
        for (id, stacks) in active {
            let Some(data) = (self.view.abnormal_data)(id) else {
                continue;
            };
            let applies = data["bySkillCategory"].as_array().is_none_or(|by| {
                by.is_empty() || by.iter().any(|by| numeric(by, 0.) || categories.iter().any(|&category| numeric(by, f64::from(category))))
            });
            for effect in data["AbnormalityEffect"].as_array().into_iter().flatten() {
                let kind = number(effect.get("type"));
                if ![208., 318.].contains(&kind) {
                    continue;
                }
                if ids.last() != Some(&id) {
                    ids.push(id);
                }
                let value = number(effect.get("value"));
                if applies && kind == 208. && value.is_finite() {
                    left -= (1. - value) * stacks;
                }
            }
        }
        (ids, left.max(0.1))
    }
    /// Changes with everything else that cooldowns depend on: gear, crystals, glyphs, talents and polishing.
    pub fn gear_key(&self) -> u64 {
        use std::hash::{Hash, Hasher};
        fn hash(value: impl Hash) -> u64 {
            let mut hasher = std::collections::hash_map::DefaultHasher::new();
            value.hash(&mut hasher);
            hasher.finish()
        }
        let player = self.library.player_shared();
        let inven = ["equipment", "crystals", "effects"].map(|key| player["inven"][key].to_string());
        let typed = self.typed.lock().unwrap();
        // Added up, because the order of the entries says nothing.
        let mut key = hash(inven);
        for (nth, map) in [&typed.glyphs, &typed.armor_rolls, &typed.polishing].into_iter().enumerate() {
            for (id, _) in map.iter().filter(|(_, on)| **on) {
                key = key.wrapping_add(hash((nth, id)));
            }
        }
        for (id, level) in &typed.talents {
            key = key.wrapping_add(hash((9, id, level.map(f64::to_bits))));
        }
        key
    }
    pub fn sync_gunner_gear_passivities(&self) {
        if self.library.job() != 9 {
            return;
        }
        let player = self.library.player_shared();
        let mut next = HashMap::new();
        if let Some(crystals_fn) = self.crystal_passivities.get() {
            for crystal in player["inven"]["crystals"].as_array().into_iter().flatten() {
                if let Some(cid) = crystal.as_u64().map(|v| v as u32) {
                    for pid in crystals_fn(cid) {
                        next.insert(pid.to_string().into_boxed_str(), true);
                    }
                }
            }
        }
        if let Some(items_fn) = self.item_passivities.get() {
            for item in player["inven"]["equipment"].as_array().into_iter().flatten() {
                if let Some(iid) = item.as_u64().map(|v| v as u32) {
                    for pid in items_fn(iid) {
                        next.insert(pid.to_string().into_boxed_str(), true);
                    }
                }
            }
        }
        self.typed.lock().unwrap().gear_passivities = next;
        self.version.fetch_add(1, Ordering::AcqRel);
    }
    pub fn clear_gunner_etchings(&self) {
        if self.library.job() != 9 {
            return;
        }
        let mut typed = self.typed.lock().unwrap();
        if !typed.etching_passivities.is_empty() {
            typed.etching_passivities.clear();
            drop(typed);
            self.version.fetch_add(1, Ordering::AcqRel);
        }
    }
    pub fn record_gunner_etchings(&self, ids: &[u32]) {
        if self.library.job() != 9 || ids.is_empty() {
            return;
        }
        let mut typed = self.typed.lock().unwrap();
        for &pid in ids {
            if pid != 0 {
                typed
                    .etching_passivities
                    .insert(pid.to_string().into_boxed_str(), true);
            }
        }
        drop(typed);
        self.version.fetch_add(1, Ordering::AcqRel);
    }
    pub fn has_passivity_id(&self, id: u32) -> bool {
        let mut buf = [0u8; 12];
        let key = fmt_u32_buf(id, &mut buf);
        if let Some(getter) = self.passives_set.get() {
            if getter().contains(key) {
                return true;
            }
        } else if (self.view.passives)().get(key).is_some_and(truth) {
            return true;
        }
        let state = self.typed.lock().unwrap();
        state
            .etching_passivities
            .get(key)
            .or_else(|| state.gear_passivities.get(key))
            .or_else(|| state.armor_rolls.get(key))
            .or_else(|| state.glyphs.get(key))
            .or_else(|| state.buffs.get(key))
            .copied()
            .unwrap_or(false)
    }
    pub fn abnormalities_with_kind(&self, kind: &Value) -> Vec<(u32, f64)> {
        if self.active_count.load(Ordering::Acquire) == 0 || kind.is_null() {
            return Vec::new();
        }
        let mut matches = Vec::new();
        for data in self.active_effects_shared().iter() {
            let Some(data_kind) = data.get("kind") else {
                continue;
            };
            let same_kind = if data_kind.is_number() && kind.is_number() {
                number(Some(data_kind)) == number(Some(kind))
            } else {
                data_kind == kind
            };
            if same_kind {
                matches.push((id(&data["id"]), number(data.get("level"))));
            }
        }
        matches
    }
    fn sync_info_locked(info: &mut crate::snapshot_value::SnapshotValue, typed: &mut TypedState) {
        if !typed.info_abnorm_dirty {
            return;
        }
        let mut abnorm = serde_json::Map::with_capacity(
            typed.abnormality.len() + typed.extra_abnormality.len(),
        );
        for (&aid, entry) in &typed.abnormality {
            abnorm.insert(aid.to_string(), entry.to_value());
        }
        for (k, v) in &typed.extra_abnormality {
            abnorm.insert(k.clone(), v.clone());
        }
        info["abnormality"] = Value::Object(abnorm);
        let mut server = serde_json::Map::with_capacity(
            typed.server_abnormality.len() + typed.extra_server_abnormality.len(),
        );
        for (&aid, entry) in &typed.server_abnormality {
            server.insert(aid.to_string(), entry.to_value());
        }
        for (k, v) in &typed.extra_server_abnormality {
            server.insert(k.clone(), v.clone());
        }
        info["serverAbnormality"] = Value::Object(server);
        typed.info_abnorm_dirty = false;
    }
    pub fn reset(&self) {
        {
            let mut info = self.info.lock().unwrap();
            let mut typed = self.typed.lock().unwrap();
            *info = blank().into();
            *typed = TypedState::default();
        }
        self.identities.lock().unwrap().1.clear();
        self.wind_walk.forget();
        self.warrior_buff.store(false, Ordering::Release);
        self.active_count.store(0, Ordering::Release);
        self.has_disabled_categories.store(false, Ordering::Release);
        self.categories_map.lock().unwrap().clear();
        {
            let mut cache = self.applied_cache.lock().unwrap();
            cache.0 = (u64::MAX, u64::MAX, u64::MAX);
            cache.1.clear();
        }
        {
            let mut cache = self.applied_typed_cache.lock().unwrap();
            cache.0 = (u64::MAX, u64::MAX, u64::MAX);
            cache.1.clear();
        }
        {
            let mut cache = self.active_effects_cache.lock().unwrap();
            cache.0 = (u64::MAX, u64::MAX);
            cache.1 = Arc::new(Vec::new());
        }
        {
            let mut cache = self.derived_cache.lock().unwrap();
            cache.0 = (u64::MAX, u64::MAX);
            cache.1 = DerivedEffects::empty_arc();
        }
        self.version.fetch_add(1, Ordering::AcqRel);
    }
    pub fn snapshot(&self) -> Value {
        let mut info = self.info.lock().unwrap();
        let mut typed = self.typed.lock().unwrap();
        Self::sync_info_locked(&mut info, &mut typed);
        info.owned()
    }
    pub fn shared(&self) -> Arc<Value> {
        let mut info = self.info.lock().unwrap();
        let mut typed = self.typed.lock().unwrap();
        Self::sync_info_locked(&mut info, &mut typed);
        info.shared()
    }
    pub fn restore(&self, info: Value) -> Result<()> {
        for (key, _) in blank().as_object().unwrap() {
            ensure!(info[key].is_object(), "Missing PR effects state {key}");
        }
        let mut has_warrior = false;
        let mut new_typed = TypedState::default();
        {
            let mut identities = self.identities.lock().unwrap();
            identities.1.clear();
            for (server, key) in [(false, "abnormality"), (true, "serverAbnormality")] {
                for (id_str, val) in info[key].as_object().unwrap() {
                    identities.0 = identities
                        .0
                        .checked_add(1)
                        .context("Abnormality identity exhausted")?;
                    let generation = identities.0;
                    let numeric_id = crate::js_number::number_string(id_str) as u32;
                    if !server && numeric_id == 100201 {
                        has_warrior = true;
                    }
                    identities.1.insert((server, numeric_id), generation);
                    let is_canonical = id_str
                        .parse::<u32>()
                        .ok()
                        .is_some_and(|n| n.to_string() == *id_str);
                    if is_canonical {
                        let entry = AbnormEntry::from_restored(numeric_id, val);
                        if server {
                            new_typed.server_abnormality.insert(numeric_id, entry);
                        } else {
                            new_typed.abnormality.insert(numeric_id, entry);
                        }
                    } else if server {
                        new_typed
                            .extra_server_abnormality
                            .push((id_str.clone(), val.clone()));
                    } else {
                        new_typed
                            .extra_abnormality
                            .push((id_str.clone(), val.clone()));
                    }
                }
            }
        }
        for (k, v) in info["glyphs"].as_object().unwrap() {
            new_typed.glyphs.insert(k.as_str().into(), truth(v));
        }
        for (k, v) in info["buffs"].as_object().unwrap() {
            new_typed.buffs.insert(k.as_str().into(), truth(v));
        }
        for (k, v) in info["armorRolls"].as_object().unwrap() {
            new_typed.armor_rolls.insert(k.as_str().into(), truth(v));
        }
        for (k, v) in info["skillPolishing"].as_object().unwrap() {
            new_typed.polishing.insert(k.as_str().into(), truth(v));
        }
        for (k, v) in info["talents"].as_object().unwrap() {
            new_typed.talents.insert(
                k.as_str().into(),
                v.is_number().then(|| number(Some(v))),
            );
        }
        self.warrior_buff.store(has_warrior, Ordering::Release);
        let active_len = info["abnormality"].as_object().map_or(0, |m| m.len());
        self.active_count.store(active_len, Ordering::Release);
        {
            let mut cats = self.categories_map.lock().unwrap();
            cats.clear();
            let mut any_disabled = false;
            if let Some(map) = info["category"].as_object() {
                for (k, v) in map {
                    if let Ok(cid) = k.parse::<u32>() {
                        let enabled = truth(v);
                        if !enabled {
                            any_disabled = true;
                        }
                        cats.insert(cid, enabled);
                    }
                }
            }
            self.has_disabled_categories
                .store(any_disabled, Ordering::Release);
        }
        {
            let mut info_guard = self.info.lock().unwrap();
            let mut typed_guard = self.typed.lock().unwrap();
            *info_guard = info.into();
            *typed_guard = new_typed;
        }
        self.version.fetch_add(1, Ordering::AcqRel);
        Ok(())
    }
    #[inline]
    pub fn has_warrior_buff(&self) -> bool {
        self.warrior_buff.load(Ordering::Acquire)
    }
    #[inline]
    pub fn has_abnormality(&self, id: u32, server: bool) -> bool {
        if !server && self.active_count.load(Ordering::Acquire) == 0 {
            return false;
        }
        self.identities
            .lock()
            .unwrap()
            .1
            .contains_key(&(server, id))
    }
    pub fn abnormality_identity(&self, id: u32, server: bool) -> Option<u64> {
        self.identities
            .lock()
            .unwrap()
            .1
            .get(&(server, id))
            .copied()
    }
    pub fn abnormality_entry(&self, id: u32, server: bool) -> Option<AbnormSnap> {
        if !server && self.active_count.load(Ordering::Acquire) == 0 {
            return None;
        }
        let typed = self.typed.lock().unwrap();
        let map = if server {
            &typed.server_abnormality
        } else {
            &typed.abnormality
        };
        map.get(&id).map(AbnormEntry::snap)
    }
    pub fn abnormality_data(&self, id: u32, server: bool) -> Option<Value> {
        if !server && self.active_count.load(Ordering::Acquire) == 0 {
            return None;
        }
        let typed = self.typed.lock().unwrap();
        let map = if server {
            &typed.server_abnormality
        } else {
            &typed.abnormality
        };
        if let Some(entry) = map.get(&id) {
            return Some(entry.to_value());
        }
        let extras = if server {
            &typed.extra_server_abnormality
        } else {
            &typed.extra_abnormality
        };
        if extras.is_empty() {
            return None;
        }
        let mut buf = [0u8; 12];
        let key = fmt_u32_buf(id, &mut buf);
        extras.iter().find(|(k, _)| k == key).map(|(_, v)| v.clone())
    }
    fn active_keys(&self) -> Vec<String> {
        let typed = self.typed.lock().unwrap();
        let mut keys = Vec::with_capacity(typed.abnormality.len() + typed.extra_abnormality.len());
        for &aid in typed.abnormality.keys() {
            keys.push(aid.to_string());
        }
        for (k, _) in &typed.extra_abnormality {
            keys.push(k.clone());
        }
        if !typed.extra_abnormality.is_empty() {
            keys.sort_by(|a, b| {
                let index = |key: &str| {
                    key.parse::<u32>()
                        .ok()
                        .filter(|id| *id != u32::MAX && id.to_string() == key)
                };
                match (index(a), index(b)) {
                    (Some(a), Some(b)) => a.cmp(&b),
                    (Some(_), None) => std::cmp::Ordering::Less,
                    (None, Some(_)) => std::cmp::Ordering::Greater,
                    _ => std::cmp::Ordering::Equal,
                }
            });
        }
        keys
    }
    pub fn active_ids(&self) -> Vec<u32> {
        if self.active_count.load(Ordering::Acquire) == 0 {
            return Vec::new();
        }
        let typed = self.typed.lock().unwrap();
        if typed.extra_abnormality.is_empty() {
            return typed.abnormality.keys().copied().collect();
        }
        drop(typed);
        self.active_keys()
            .into_iter()
            .map(|key| crate::js_number::number_string(&key) as u32)
            .collect()
    }
    pub fn active_effects(&self) -> Vec<Option<Value>> {
        self.active_ids()
            .into_iter()
            .map(|id| (self.view.abnormal_data)(id).map(|arc| (*arc).clone()))
            .collect()
    }
    pub fn active_effects_shared(&self) -> Arc<Vec<Arc<Value>>> {
        let key = self
            .cache_key
            .get()
            .and_then(|f| f())
            .map(|(_, tables_ver)| (self.version.load(Ordering::Acquire), tables_ver));
        if let Some(key) = key {
            let cache = self.active_effects_cache.lock().unwrap();
            if cache.0 == key {
                return cache.1.clone();
            }
        }
        let values = Arc::new(
            self.active_ids()
                .into_iter()
                .filter_map(|id| (self.view.abnormal_data)(id))
                .collect::<Vec<_>>(),
        );
        if let Some(key) = key {
            let mut cache = self.active_effects_cache.lock().unwrap();
            *cache = (key, values.clone());
        }
        values
    }
    pub fn active_sorted(&self) -> Vec<u32> {
        let mut info = self.info.lock().unwrap();
        {
            let mut typed = self.typed.lock().unwrap();
            Self::sync_info_locked(&mut info, &mut typed);
        }
        let mut values = ordered(&info["abnormality"]);
        values.sort_by(|(_, a), (_, b)| {
            let delta = number(b.get("time")) - number(a.get("time"));
            delta.partial_cmp(&0.).unwrap_or(std::cmp::Ordering::Equal)
        });
        values
            .into_iter()
            .map(|(_, value)| id(&value["id"]))
            .collect()
    }
    pub fn passivity(&self, key: &str) -> Option<Value> {
        if let Some(shared) = self.passives_shared.get() {
            if let Some(value) = shared().get(key) {
                return Some(value.clone());
            }
        } else {
            let passives = (self.view.passives)();
            if let Some(value) = passives.get(key) {
                return Some(value.clone());
            }
        }
        if self.library.job() == 9 {
            let typed = self.typed.lock().unwrap();
            if let Some(&val) = typed
                .etching_passivities
                .get(key)
                .or_else(|| typed.gear_passivities.get(key))
            {
                return Some(json!(val));
            }
        }
        let info = self.info.lock().unwrap();
        for table in ["armorRolls", "glyphs", "buffs"] {
            if let Some(value) = info[table].get(key) {
                return Some(value.clone());
            }
        }
        None
    }
    pub fn polishing(&self, key: &str) -> Option<Value> {
        self.info.lock().unwrap()["skillPolishing"]
            .get(key)
            .cloned()
    }
    pub fn polishing_active(&self, id: u32) -> bool {
        let mut buf = [0u8; 12];
        let key = fmt_u32_buf(id, &mut buf);
        self.typed
            .lock()
            .unwrap()
            .polishing
            .get(key)
            .copied()
            .unwrap_or(false)
    }
    pub fn talent(&self, key: &str, level: Option<f64>) -> bool {
        let (key, level) = if key.contains('-') {
            let mut parts = key.split('-');
            (
                crate::js_number::display(crate::js_number::number_string(parts.next().unwrap())),
                Some(crate::js_number::number_string(
                    parts.next().unwrap_or("undefined"),
                )),
            )
        } else {
            (key.to_owned(), level)
        };
        let typed = self.typed.lock().unwrap();
        match level {
            None => !typed.talents.contains_key(key.as_str()),
            Some(level) => typed
                .talents
                .get(key.as_str())
                .is_some_and(|val| val.is_some_and(|v| v == level)),
        }
    }
    #[inline]
    pub fn category_enabled(&self, id: u32) -> bool {
        if !self.has_disabled_categories.load(Ordering::Acquire) {
            return true;
        }
        self.categories_map
            .lock()
            .unwrap()
            .get(&id)
            .copied()
            .unwrap_or(true)
    }
    pub fn derived(&self) -> Arc<DerivedEffects> {
        if self.active_count.load(Ordering::Acquire) == 0 {
            return DerivedEffects::empty_arc();
        }
        let key = self
            .cache_key
            .get()
            .and_then(|f| f())
            .map(|(_, tables_ver)| (self.version.load(Ordering::Acquire), tables_ver));
        if let Some(key) = key {
            let cache = self.derived_cache.lock().unwrap();
            if cache.0 == key {
                return cache.1.clone();
            }
        }
        let active_effects = self.active_effects_shared();
        let typed = self.typed.lock().unwrap();
        let mut active_redirects = HashMap::with_capacity(typed.abnormality.len());
        for (&aid, entry) in &typed.abnormality {
            active_redirects.insert(aid, (entry.id, entry.time));
        }
        let mut type_334_values = Vec::new();
        let mut cat_239_method_3 = Vec::new();
        let mut cc_normal: Option<std::result::Result<i32, &'static str>> = None;
        let mut cc_retaliate: Option<std::result::Result<i32, &'static str>> = None;
        for data in active_effects.iter() {
            let abnorm_id = id(&data["id"]);
            let cc_exempt = matches!(abnorm_id, 10152220 | 10152221 | 905649);
            let mut has_239_m3 = false;
            for effect in data["AbnormalityEffect"].as_array().into_iter().flatten() {
                if effect["type"].is_number() {
                    let kind = number(effect.get("type"));
                    if kind == 334. {
                        type_334_values.push(number(effect.get("value")));
                    } else if kind == 239. && number(effect.get("method")) == 3. {
                        has_239_m3 = true;
                    }
                }
                if !cc_exempt && (cc_normal.is_none() || cc_retaliate.is_none()) {
                    match id(&effect["type"]) {
                        211 => match typed.abnormality.get(&abnorm_id).and_then(|e| e.immune_16) {
                            None => {
                                cc_normal.get_or_insert(Err(
                                    "Active abnormality status is unavailable",
                                ));
                                cc_retaliate.get_or_insert(Err(
                                    "Active abnormality status is unavailable",
                                ));
                            }
                            Some(false) => {
                                cc_normal.get_or_insert(Ok(-1211));
                                cc_retaliate.get_or_insert(Ok(-1211));
                            }
                            Some(true) => {}
                        },
                        232 => {
                            cc_normal.get_or_insert(Ok(-1232));
                            cc_retaliate.get_or_insert(Ok(-1232));
                        }
                        274 => {
                            cc_normal.get_or_insert(Ok(-1274));
                        }
                        _ => {}
                    }
                }
            }
            if has_239_m3 {
                for category in data["bySkillCategory"].as_array().into_iter().flatten() {
                    if category.is_number() && truth(category) {
                        let n = number(Some(category));
                        if n.is_finite() && n.fract() == 0. && n >= 0. && n <= u32::MAX as f64 {
                            let cid = n as u32;
                            if !cat_239_method_3.contains(&cid) {
                                cat_239_method_3.push(cid);
                            }
                        }
                    }
                }
            }
        }
        drop(typed);
        let derived = Arc::new(DerivedEffects {
            active_redirects,
            type_334_values: type_334_values.into_boxed_slice(),
            cat_239_method_3: cat_239_method_3.into_boxed_slice(),
            cc_normal: cc_normal.unwrap_or(Ok(0)),
            cc_retaliate: cc_retaliate.unwrap_or(Ok(0)),
        });
        if let Some(key) = key {
            let mut cache = self.derived_cache.lock().unwrap();
            *cache = (key, derived.clone());
        }
        derived
    }
    #[inline]
    pub fn has_active_abnormalities(&self) -> bool {
        self.active_count.load(Ordering::Acquire) != 0
    }
    pub fn has_type_value(&self, kind: f64, value: f64) -> bool {
        self.active_effects_shared().iter().any(|data| {
            data["AbnormalityEffect"]
                .as_array()
                .into_iter()
                .flatten()
                .any(|effect| {
                    effect["type"].is_number()
                        && number(effect.get("type")) == kind
                        && number(effect.get("value")) == value
                })
        })
    }
    pub fn has_category_type_value(
        &self,
        categories: &[u32],
        kind: f64,
        value: Option<f64>,
        method: Option<f64>,
    ) -> bool {
        self.active_effects_shared().iter().any(|data| {
            let matched = data["bySkillCategory"]
                .as_array()
                .into_iter()
                .flatten()
                .find(|category| {
                    categories
                        .iter()
                        .any(|id| numeric(category, f64::from(*id)))
                });
            if !matched.is_some_and(truth) {
                return false;
            }
            data["AbnormalityEffect"]
                .as_array()
                .into_iter()
                .flatten()
                .any(|effect| {
                    effect["type"].is_number()
                        && number(effect.get("type")) == kind
                        && (value.is_none() && method.is_none()
                            || method.is_some_and(|method| number(effect.get("method")) == method)
                            || value.is_some_and(|value| number(effect.get("value")) == value))
                })
        })
    }
    fn compute_status(&self) -> (Option<bool>, Option<Value>) {
        if self.active_count.load(Ordering::Acquire) == 0 {
            return (Some(false), None);
        }
        let mut status: Option<serde_json::Map<String, Value>> = None;
        for data in self.active_effects_shared().iter() {
            for effect in data["AbnormalityEffect"].as_array().into_iter().flatten() {
                if numeric(&effect["type"], 245.) {
                    let method = effect
                        .get("method")
                        .map(|value| match value {
                            Value::String(value) => value.clone(),
                            value if value.is_number() => {
                                crate::js_number::display(number(Some(value)))
                            }
                            value => value.to_string(),
                        })
                        .unwrap_or_else(|| "undefined".into());
                    status
                        .get_or_insert_with(serde_json::Map::new)
                        .insert(method, json!(true));
                }
            }
        }
        match status {
            None => (Some(false), None),
            Some(map) => {
                let immune = map.get("16").is_some_and(truth);
                (Some(immune), Some(Value::Object(map)))
            }
        }
    }
    pub fn status(&self) -> Value {
        self.compute_status().1.unwrap_or_else(|| json!({}))
    }
    pub fn armor_rolls(&self) {
        let player = self.library.player_shared();
        let mut info = self.info.lock().unwrap();
        let mut typed = self.typed.lock().unwrap();
        info["armorRolls"] = json!({});
        typed.armor_rolls.clear();
        for effect in player["inven"]["effects"].as_array().into_iter().flatten() {
            let key = effect
                .as_str()
                .map(str::to_owned)
                .unwrap_or_else(|| effect.to_string());
            typed.armor_rolls.insert(key.as_str().into(), true);
            info["armorRolls"][key] = json!(true);
        }
        drop(typed);
        drop(info);
        if self.library.job() == 9 {
            self.sync_gunner_gear_passivities();
        } else {
            self.version.fetch_add(1, Ordering::AcqRel);
        }
    }
    fn abnormality_raw(
        &self,
        name: &str,
        abnorm_id: u32,
        stacks: u64,
        duration: f64,
        fake: bool,
        server: bool,
    ) -> Result<()> {
        if name == "S_ABNORMALITY_END" {
            let len = {
                let mut guard = self.typed.lock().unwrap();
                let typed = &mut *guard;
                let (map, extra) = if server {
                    (&mut typed.server_abnormality, &typed.extra_server_abnormality)
                } else {
                    (&mut typed.abnormality, &typed.extra_abnormality)
                };
                map.remove(&abnorm_id);
                let len = map.len() + extra.len();
                typed.info_abnorm_dirty = true;
                len
            };
            self.identities
                .lock()
                .unwrap()
                .1
                .remove(&(server, abnorm_id));
            if !server {
                self.active_count.store(len, Ordering::Release);
                if abnorm_id == 100201 {
                    self.warrior_buff.store(false, Ordering::Release);
                }
            }
        } else {
            let (immune_16, status_json) = self.compute_status();
            let now = (self.wall)();
            let entry = AbnormEntry {
                id: abnorm_id,
                stacks: stacks as f64,
                stacks_u64: Some(stacks),
                duration,
                time: now as f64,
                time_u64: Some(now),
                fake,
                immune_16,
                status_json,
                raw: None,
            };
            let len = {
                let mut guard = self.typed.lock().unwrap();
                let typed = &mut *guard;
                let (map, extra) = if server {
                    (&mut typed.server_abnormality, &typed.extra_server_abnormality)
                } else {
                    (&mut typed.abnormality, &typed.extra_abnormality)
                };
                map.insert(abnorm_id, entry);
                let len = map.len() + extra.len();
                typed.info_abnorm_dirty = true;
                len
            };
            let mut identities = self.identities.lock().unwrap();
            identities.0 = identities
                .0
                .checked_add(1)
                .context("Abnormality identity exhausted")?;
            let generation = identities.0;
            identities.1.insert((server, abnorm_id), generation);
            if !server {
                self.active_count.store(len, Ordering::Release);
                if abnorm_id == 100201 {
                    self.warrior_buff.store(true, Ordering::Release);
                }
            }
        }
        if !server {
            self.version.fetch_add(1, Ordering::AcqRel);
        }
        Ok(())
    }
    fn abnormality(&self, name: &str, event: &Value, fake: bool, server: bool) -> Result<()> {
        if !event["target"]
            .as_u64()
            .is_some_and(|id| self.library.is_me(id))
        {
            return Ok(());
        }
        let abnorm_id = id(&event["id"]);
        let stacks = event["stacks"].as_u64().unwrap_or(0);
        let duration = number(event.get("duration"));
        self.abnormality_raw(name, abnorm_id, stacks, duration, fake, server)
    }
    fn packet(&self, name: &str, event: &Value) -> Result<()> {
        if name == "S_CREATURE_LIFE" {
            if (self.view.enabled)()
                && event["gameId"]
                    .as_u64()
                    .is_some_and(|id| self.library.is_me(id))
                && event["alive"] != true
            {
                let mut info = self.info.lock().unwrap();
                let mut typed = self.typed.lock().unwrap();
                info["abnormality"] = json!({});
                info["serverAbnormality"] = json!({});
                typed.abnormality.clear();
                typed.server_abnormality.clear();
                typed.extra_abnormality.clear();
                typed.extra_server_abnormality.clear();
                typed.info_abnorm_dirty = false;
                self.identities.lock().unwrap().1.clear();
                self.active_count.store(0, Ordering::Release);
                self.warrior_buff.store(false, Ordering::Release);
                drop(typed);
                drop(info);
                self.version.fetch_add(1, Ordering::AcqRel);
            }
            return Ok(());
        }
        let mut info = self.info.lock().unwrap();
        let mut typed = self.typed.lock().unwrap();
        match name {
            "S_HOLD_ABNORMALITY_ADD" => {
                let k = id(&event["id"]).to_string();
                typed.buffs.insert(k.as_str().into(), true);
                info["buffs"][k] = json!(true);
            }
            "S_CLEAR_ALL_HOLDED_ABNORMALITY" => {
                typed.buffs.clear();
                info["buffs"] = json!({});
            }
            "S_CREST_INFO" => {
                typed.glyphs.clear();
                info["glyphs"] = json!({});
                for crest in event["crests"].as_array().context("Missing crest list")? {
                    let k = id(&crest["id"]).to_string();
                    let en = truth(&crest["enable"]);
                    typed.glyphs.insert(k.as_str().into(), en);
                    info["glyphs"][k] = json!(en);
                }
            }
            "S_CREST_APPLY" => {
                let k = id(&event["id"]).to_string();
                let en = truth(&event["enable"]);
                typed.glyphs.insert(k.as_str().into(), en);
                info["glyphs"][k] = json!(en);
            }
            "S_SKILL_CATEGORY" => {
                let cid = id(&event["category"]);
                let enabled = truth(&event["enabled"]);
                info["category"][cid.to_string()] = event["enabled"].clone();
                let mut cats = self.categories_map.lock().unwrap();
                cats.insert(cid, enabled);
                if !enabled {
                    self.has_disabled_categories.store(true, Ordering::Release);
                } else if self.has_disabled_categories.load(Ordering::Relaxed) {
                    let any_disabled = cats.values().any(|&v| !v);
                    self.has_disabled_categories
                        .store(any_disabled, Ordering::Release);
                }
            }
            "S_LOAD_EP_INFO" | "TTB_S_LOAD_EP_PAGE" | "S_LEARN_EP_PERK" => {
                if name != "S_LEARN_EP_PERK" || truth(&event["success"]) {
                    typed.talents.clear();
                    info["talents"] = json!({});
                    for perk in event["perks"].as_array().context("Missing talent list")? {
                        let k = id(&perk["id"]).to_string();
                        let lvl = &perk["level"];
                        typed.talents.insert(
                            k.as_str().into(),
                            lvl.is_number().then(|| number(Some(lvl))),
                        );
                        info["talents"][k] = lvl.clone();
                    }
                }
            }
            "S_PLAYER_RESET_EP" => {
                typed.talents.clear();
                info["talents"] = json!({});
            }
            "S_RP_SKILL_POLISHING_LIST" => {
                typed.polishing.clear();
                info["skillPolishing"] = json!({});
                for effect in event["optionEffects"]
                    .as_array()
                    .context("Missing polishing options")?
                {
                    if truth(&effect["active"]) {
                        let k = id(&effect["id"]).to_string();
                        typed.polishing.insert(k.as_str().into(), true);
                        info["skillPolishing"][k] = json!(true);
                    }
                }
                for effect in event["levelEffects"]
                    .as_array()
                    .context("Missing polishing levels")?
                {
                    let k = id(&effect["id"]).to_string();
                    typed.polishing.insert(k.as_str().into(), true);
                    info["skillPolishing"][k] = json!(true);
                }
            }
            _ => {}
        }
        drop(typed);
        drop(info);
        self.version.fetch_add(1, Ordering::AcqRel);
        Ok(())
    }
    pub fn applied(&self, skill: u32) -> Result<Value> {
        Ok((*self.applied_shared(skill)?).clone())
    }
    fn compute_applied_typed(&self, skill: u32) -> Result<Option<AppliedEffects>> {
        let Some(tables) = self.tables.get() else {
            return Ok(None);
        };
        let skill_typed = tables.typed(skill);
        if skill_typed
            .as_ref()
            .is_some_and(|t| t.applied_effects.has_non_canonical_accounted)
        {
            return Ok(None);
        }
        let is_gunner = self.library.job() == 9;
        let mut out = AppliedEffects::default();
        let mut passives_loaded: Option<Arc<HashSet<Box<str>>>> = None;
        let mut active_inline = [(0u32, 1.0f64); 32];
        let mut active_inline_len = 0usize;
        let mut active_overflow: Option<Vec<(u32, f64)>> = None;
        let mut gunner_passivity_ids: Option<Vec<u32>> = None;
        {
            let state = self.typed.lock().unwrap();
            if !state.extra_abnormality.is_empty() {
                return Ok(None);
            }
            if let Some(st) = skill_typed.as_deref() {
                for rule in st.applied_effects.rules.iter() {
                    if let Some(req) = &rule.requires_abnormality {
                        let Ok(ids) = req else {
                            anyhow::bail!("requiresAbnormality must be a list");
                        };
                        if !ids.iter().any(|aid| state.abnormality.contains_key(aid)) {
                            continue;
                        }
                    }
                    if rule.require_block {
                        out.block = true;
                    }
                    if rule.modifiers.is_empty() {
                        continue;
                    }
                    let active = match &rule.source {
                        TypedEffectSource::Abnormal(aid) => state.abnormality.contains_key(aid),
                        TypedEffectSource::Passivity(key) => {
                            let passives = passives_loaded.get_or_insert_with(|| {
                                if let Some(getter) = self.passives_set.get() {
                                    getter()
                                } else {
                                    Arc::new(HashSet::new())
                                }
                            });
                            if passives.contains(key.as_ref()) {
                                true
                            } else if is_gunner {
                                state
                                    .etching_passivities
                                    .get(key.as_ref())
                                    .or_else(|| state.gear_passivities.get(key.as_ref()))
                                    .or_else(|| state.armor_rolls.get(key.as_ref()))
                                    .or_else(|| state.glyphs.get(key.as_ref()))
                                    .or_else(|| state.buffs.get(key.as_ref()))
                                    .copied()
                                    .unwrap_or(false)
                            } else {
                                state
                                    .armor_rolls
                                    .get(key.as_ref())
                                    .or_else(|| state.glyphs.get(key.as_ref()))
                                    .or_else(|| state.buffs.get(key.as_ref()))
                                    .copied()
                                    .unwrap_or(false)
                            }
                        }
                        TypedEffectSource::SkillPolishing(key) => {
                            state.polishing.get(key.as_ref()).copied().unwrap_or(false)
                        }
                        TypedEffectSource::Talent { key, level } => match level {
                            None => !state.talents.contains_key(key.as_ref()),
                            Some(lvl) => state
                                .talents
                                .get(key.as_ref())
                                .is_some_and(|val| val.is_some_and(|v| v == *lvl)),
                        },
                    };
                    if !active {
                        continue;
                    }
                    for m in rule.modifiers.iter() {
                        match m {
                            TypedEffectMod::AbnormSpeed(v) => out.abnorm_speed += *v,
                            TypedEffectMod::PassiveSpeed(v) => out.passive_speed += *v,
                            TypedEffectMod::ChargeSpeed(v) => out.charge_speed += *v,
                            TypedEffectMod::Stamina(v) => out.stamina += *v,
                            TypedEffectMod::Noct(v) => out.noct += *v,
                            TypedEffectMod::MoreLockonTargets(v) => out.lockon += *v,
                            TypedEffectMod::DistModifier(v) => out.dist *= *v,
                            TypedEffectMod::AttackSpeed(v) => out.attack_speed *= *v,
                            TypedEffectMod::Reset => out.reset = true,
                            TypedEffectMod::Transform { id, .. } => out.transform = *id,
                            TypedEffectMod::EffectScale { value, .. } => out.effect_scale = *value,
                        }
                    }
                }
            }
            if !state.abnormality.is_empty() {
                let accounted = skill_typed
                    .as_deref()
                    .map(|t| t.applied_effects.accounted_abnormals.as_ref())
                    .unwrap_or(&[]);
                for (&aid, entry) in &state.abnormality {
                    if accounted.contains(&aid) {
                        continue;
                    }
                    let stacks = if entry.stacks.is_finite() {
                        entry.stacks
                    } else {
                        1.0
                    };
                    if active_inline_len < active_inline.len() {
                        active_inline[active_inline_len] = (aid, stacks);
                        active_inline_len += 1;
                    } else {
                        active_overflow
                            .get_or_insert_with(Vec::new)
                            .push((aid, stacks));
                    }
                }
            }
            if is_gunner && self.passivity_data.get().is_some() {
                let passives = passives_loaded.get_or_insert_with(|| {
                    if let Some(getter) = self.passives_set.get() {
                        getter()
                    } else {
                        Arc::new(HashSet::new())
                    }
                });
                let mut merged: HashMap<&str, bool> = HashMap::new();
                for (k, &v) in &state.buffs {
                    merged.insert(k.as_ref(), v);
                }
                for (k, &v) in &state.glyphs {
                    merged.insert(k.as_ref(), v);
                }
                for (k, &v) in &state.armor_rolls {
                    merged.insert(k.as_ref(), v);
                }
                for (k, &v) in &state.gear_passivities {
                    merged.insert(k.as_ref(), v);
                }
                for (k, &v) in &state.etching_passivities {
                    merged.insert(k.as_ref(), v);
                }
                for k in passives.iter() {
                    merged.insert(k.as_ref(), true);
                }
                let ids: Vec<u32> = merged
                    .into_iter()
                    .filter(|(_, enabled)| *enabled)
                    .filter_map(|(k, _)| k.parse::<u32>().ok())
                    .collect();
                if !ids.is_empty() {
                    gunner_passivity_ids = Some(ids);
                }
            }
        }
        let categories: &[u32] = skill_typed
            .as_deref()
            .map(|t| t.categories.as_ref())
            .unwrap_or(&[]);
        if active_inline_len > 0 {
            let skill_type_id = skill_typed.as_deref().map(|t| t.type_id).unwrap_or(0);
            let overflow_slice = active_overflow.as_deref().unwrap_or(&[]);
            for &(aid, stacks) in active_inline[..active_inline_len]
                .iter()
                .chain(overflow_slice.iter())
            {
                let Some(data) = (self.view.abnormal_data)(aid) else {
                    continue;
                };
                let Some(by) = data["bySkillCategory"].as_array() else {
                    continue;
                };
                if by.len() != 1
                    || !by.iter().any(|id| numeric(id, 0.))
                        && !by.iter().any(|id| {
                            categories
                                .iter()
                                .any(|category| numeric(id, f64::from(*category)))
                        })
                {
                    continue;
                }
                for effect in data["AbnormalityEffect"].as_array().into_iter().flatten() {
                    if !effect["type"].is_number() {
                        continue;
                    }
                    match number(effect.get("type")) {
                        28.0 => {
                            if is_gunner {
                                if !matches!(skill_type_id, 22 | 29) {
                                    out.dist *= 1. - (1. - number(effect.get("value"))) * stacks;
                                }
                            } else {
                                out.dist *= number(effect.get("value"));
                            }
                        }
                        29.0 | 236.0 => {
                            out.charge_speed += number(effect.get("value")) - 1.;
                        }
                        208.0 if is_gunner => {
                            out.abnorm_cooldown_rate +=
                                (1. - number(effect.get("value"))) * stacks;
                        }
                        318.0 if is_gunner => {
                            out.abnorm_cooldown_value += number(effect.get("value"));
                        }
                        _ => {}
                    }
                }
            }
        }
        if let (Some(ids), Some(passivity_fn)) = (gunner_passivity_ids, self.passivity_data.get()) {
            for pid in ids {
                let Some(data) = passivity_fn(pid) else {
                    continue;
                };
                if number(data.get("prob")) != 1.0 || number(data.get("condition")) != 0.0 {
                    continue;
                }
                let Some(cond_cats) = data["conditionCategory"].as_array() else {
                    continue;
                };
                if !cond_cats.iter().any(|id| numeric(id, 0.))
                    && !cond_cats.iter().any(|id| {
                        categories
                            .iter()
                            .any(|category| numeric(id, f64::from(*category)))
                    })
                {
                    continue;
                }
                if data["type"].is_number() && number(data.get("type")) == 71.0 {
                    out.passive_cooldown_rate += 1. - number(data.get("value"));
                }
            }
        }
        Ok(Some(out))
    }
    pub fn applied_typed(&self, skill: u32) -> Result<AppliedEffects> {
        let key = self.cache_key.get().and_then(|f| f()).map(|(pv, tv)| {
            (self.version.load(Ordering::Acquire), pv, tv)
        });
        if let Some(key) = key {
            let cache = self.applied_typed_cache.lock().unwrap();
            if cache.0 == key {
                if let Some(&typed) = cache.1.get(&skill) {
                    return Ok(typed);
                }
            }
        }
        if let Some(typed) = self.compute_applied_typed(skill)? {
            if let Some(key) = key {
                let mut cache = self.applied_typed_cache.lock().unwrap();
                if cache.0 != key {
                    cache.0 = key;
                    cache.1.clear();
                }
                cache.1.insert(skill, typed);
            }
            return Ok(typed);
        }
        let shared = self.applied_shared(skill)?;
        Ok(AppliedEffects::from_value(&shared))
    }
    pub fn applied_shared(&self, skill: u32) -> Result<Arc<Value>> {
        let key = self.cache_key.get().and_then(|f| f()).map(|(pv, tv)| {
            (self.version.load(Ordering::Acquire), pv, tv)
        });
        if let Some(key) = key {
            let cache = self.applied_cache.lock().unwrap();
            if cache.0 == key {
                if let Some((cached, _)) = cache.1.get(&skill) {
                    return Ok(cached.clone());
                }
            }
        }
        let definitions = (self.view.skill_effects)(skill)?;
        let mut result = json!({"abnormSpeed":1.,"passiveSpeed":1.,"chargeSpeed":0.,"lockon":0.,"block":false,"stamina":0.,"attackSpeed":1.,"reset":false,"dist":1.,"noct":1.,"transform":0,"effectScale":1.});
        let info = self.shared();
        let mut passives_loaded: Option<Arc<Value>> = None;
        let mut accounted = std::collections::HashSet::new();
        for (source, definitions) in ordered(&definitions) {
            for (effect_id, modifiers) in ordered(&definitions) {
                if source == "abnormal" {
                    accounted.insert(effect_id.clone());
                }
                if let Some(required) = modifiers
                    .get("requiresAbnormality")
                    .filter(|value| truth(value))
                {
                    ensure!(required.is_array(), "requiresAbnormality must be a list");
                    if !required
                        .as_array()
                        .unwrap()
                        .iter()
                        .any(|id| info["abnormality"].get(&self::id(id).to_string()).is_some())
                    {
                        continue;
                    }
                }
                let active = match source.as_str() {
                    "abnormal" => info["abnormality"]
                        .get(&(crate::js_number::number_string(&effect_id) as u32).to_string())
                        .is_some(),
                    "passivity" => {
                        let passives = passives_loaded.get_or_insert_with(|| {
                            if let Some(shared) = self.passives_shared.get() {
                                shared()
                            } else {
                                Arc::new((self.view.passives)())
                            }
                        });
                        if let Some(val) = passives.get(&effect_id) {
                            truth(val)
                        } else if self.library.job() == 9 {
                            let typed = self.typed.lock().unwrap();
                            typed
                                .etching_passivities
                                .get(effect_id.as_str())
                                .or_else(|| typed.gear_passivities.get(effect_id.as_str()))
                                .copied()
                                .unwrap_or_else(|| {
                                    info["armorRolls"]
                                        .get(&effect_id)
                                        .or_else(|| info["glyphs"].get(&effect_id))
                                        .or_else(|| info["buffs"].get(&effect_id))
                                        .is_some_and(truth)
                                })
                        } else {
                            info["armorRolls"]
                                .get(&effect_id)
                                .or_else(|| info["glyphs"].get(&effect_id))
                                .or_else(|| info["buffs"].get(&effect_id))
                                .is_some_and(truth)
                        }
                    }
                    "skillPolishing" => info["skillPolishing"].get(&effect_id).is_some_and(truth),
                    _ => {
                        let (talent_key, level) = if effect_id.contains('-') {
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
                            (effect_id.clone(), None)
                        };
                        let value = info["talents"].get(&talent_key);
                        match level {
                            None => value.is_none(),
                            Some(level) => value
                                .is_some_and(|value| value.is_number() && number(Some(value)) == level),
                        }
                    }
                };
                for (name, value) in ordered(&modifiers) {
                    if name == "requiresAbnormality" {
                        continue;
                    }
                    if name == "requireBlock" {
                        result["block"] = json!(true);
                        continue;
                    }
                    if !active {
                        continue;
                    }
                    match name.as_str() {
                        "abnormSpeed" | "passiveSpeed" | "chargeSpeed" | "stamina" | "noct" => {
                            result[&name] = json!(number(result.get(&name)) + number(Some(&value)))
                        }
                        "moreLockonTargets" => {
                            result["lockon"] =
                                json!(number(result.get("lockon")) + number(Some(&value)))
                        }
                        "distModifier" => {
                            result["dist"] =
                                json!(number(result.get("dist")) * number(Some(&value)))
                        }
                        "attackSpeed" => {
                            result["attackSpeed"] =
                                json!(number(result.get("attackSpeed")) * number(Some(&value)))
                        }
                        "reset" => result["reset"] = json!(true),
                        "transform" | "effectScale" => result[name] = value,
                        _ => {}
                    }
                }
            }
        }
        let categories = (self.view.categories)(skill)?;
        let active_keys = self.active_keys();
        for abnormal_id in active_keys {
            if accounted.contains(&abnormal_id) {
                continue;
            }
            let Some(data) =
                (self.view.abnormal_data)(crate::js_number::number_string(&abnormal_id) as u32)
            else {
                continue;
            };
            let Some(by) = data["bySkillCategory"].as_array() else {
                continue;
            };
            if by.len() != 1
                || !by.iter().any(|id| numeric(id, 0.))
                    && !by.iter().any(|id| {
                        categories
                            .iter()
                            .any(|category| numeric(id, f64::from(*category)))
                    })
            {
                continue;
            }
            for effect in data["AbnormalityEffect"].as_array().into_iter().flatten() {
                match number(effect.get("type")) {
                    28.0 if effect["type"].is_number() => {
                        result["dist"] =
                            json!(number(result.get("dist")) * number(effect.get("value")))
                    }
                    29.0 | 236.0 if effect["type"].is_number() => {
                        result["chargeSpeed"] = json!(
                            number(result.get("chargeSpeed")) + (number(effect.get("value")) - 1.)
                        )
                    }
                    _ => {}
                }
            }
        }
        let typed = AppliedEffects::from_value(&result);
        let shared = Arc::new(result);
        if let Some(key) = key {
            let mut cache = self.applied_cache.lock().unwrap();
            if cache.0 != key {
                cache.0 = key;
                cache.1.clear();
            }
            cache.1.insert(skill, (shared.clone(), typed));
        }
        Ok(shared)
    }
}
