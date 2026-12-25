//! Stateful Library API. Independent from tera-game-state: its hook orders,
//! inventory buffers and position estimates follow the original Library.
use crate::{
    library::{apply_distance, Packets, Position},
    ports::Millis,
    runtime::{Owner, Runtime},
};
use anyhow::Result;
use indexmap::{IndexMap, IndexSet};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, HashMap},
    sync::{
        atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering},
        Arc, Mutex,
    },
};
use toolbox_core::{codec::CompiledDefinition, Dispatch, FieldValue, HookFilter, HookOptions, Name};
fn minimum(a: f64, b: f64) -> f64 {
    if a.is_nan() || b.is_nan() {
        f64::NAN
    } else {
        a.min(b)
    }
}
fn n(v: &Value) -> f64 {
    if v.is_null() {
        f64::NAN
    } else {
        crate::js_number::number(v)
    }
}
fn id(v: &Value) -> u64 {
    v.as_u64()
        .or_else(|| v.as_str().and_then(|v| v.parse().ok()))
        .unwrap_or(0)
}
fn flag(v: &Value) -> bool {
    crate::settings::truthy(v)
}
fn copy(to: &mut Value, from: &Value, names: &[&str]) {
    for name in names {
        if let Some(value) = from.get(*name) {
            to[*name] = value.clone();
        }
    }
}
fn point(v: &Value) -> Position {
    Position {
        x: n(&v["x"]),
        y: n(&v["y"]),
        z: n(&v["z"]),
    }
}
fn distance(loc: &mut Value, w: f64, amount: f64) {
    let moved = apply_distance(point(loc), w, amount);
    loc["x"] = json!(moved.x);
    loc["y"] = json!(moved.y);
}
fn position(loc: &Value, w: &Value) -> Value {
    let mut loc = loc.clone();
    if loc.is_object() {
        loc["w"] = w.clone();
    }
    loc
}
/// Everything `entity_event` reads when a player appears. That packet has more than 60 fields.
const SPAWN_FIELDS: &[&str] = &[
    "gameId", "name", "templateId", "huntingZoneId", "loc", "w", "relation", "visible",
    "runSpeed", "walkSpeed", "serverId", "playerId",
];
fn options(order: f64) -> HookOptions {
    HookOptions {
        order,
        filter: HookFilter {
            fake: None,
            ..Default::default()
        },
        once: false,
    }
}
fn field_f64(fields: &BTreeMap<Name, FieldValue>, key: &str) -> f64 {
    match fields.get(key) {
        Some(FieldValue::Angle(v) | FieldValue::Double(v)) => *v,
        Some(FieldValue::Float(v)) => f64::from(*v),
        Some(FieldValue::Int16(v)) => f64::from(*v),
        Some(FieldValue::UInt16(v)) => f64::from(*v),
        Some(FieldValue::Int32(v)) => f64::from(*v),
        Some(FieldValue::UInt32(v)) => f64::from(*v),
        Some(FieldValue::Int64(v)) => *v as f64,
        Some(FieldValue::UInt64(v)) => *v as f64,
        Some(FieldValue::Byte(v)) => f64::from(*v),
        _ => f64::NAN,
    }
}
fn field_pos(fields: &BTreeMap<Name, FieldValue>, key: &str) -> (Position, bool) {
    match fields.get(key) {
        Some(FieldValue::Vec3(v) | FieldValue::Vec3fa(v)) => (
            Position {
                x: v.x,
                y: v.y,
                z: v.z,
            },
            true,
        ),
        _ => (
            Position {
                x: f64::NAN,
                y: f64::NAN,
                z: f64::NAN,
            },
            false,
        ),
    }
}
fn pos_json(pos: Position, has_loc: bool, w: Option<f64>) -> Value {
    if !has_loc {
        return Value::Null;
    }
    match w {
        Some(w) => json!({"x": pos.x, "y": pos.y, "z": pos.z, "w": w}),
        None => json!({"x": pos.x, "y": pos.y, "z": pos.z}),
    }
}
#[derive(Clone)]
struct Action {
    loc: Position,
    dest: Position,
    has_loc: bool,
    w: f64,
    speed: f64,
    turn_time: f64,
    anim_seq: Box<[(f64, f64)]>,
    time: u64,
    kind: u8,
    start: f64,
}
impl Action {
    fn from_value(event: &Value, time: u64, kind: u8, start: f64) -> Self {
        let loc_val = &event["loc"];
        let has_loc = loc_val.is_object();
        let loc = if has_loc {
            point(loc_val)
        } else {
            Position {
                x: f64::NAN,
                y: f64::NAN,
                z: f64::NAN,
            }
        };
        let dest_val = &event["dest"];
        let dest = if dest_val.is_object() {
            point(dest_val)
        } else {
            Position {
                x: f64::NAN,
                y: f64::NAN,
                z: f64::NAN,
            }
        };
        let anim_seq: Box<[(f64, f64)]> = if matches!(kind, 1 | 3) {
            event["animSeq"]
                .as_array()
                .map(|arr| {
                    arr.iter()
                        .map(|seq| (n(&seq["duration"]), n(&seq["distance"])))
                        .collect()
                })
                .unwrap_or_default()
        } else {
            Box::new([])
        };
        Self {
            loc,
            dest,
            has_loc,
            w: n(&event["w"]),
            speed: n(&event["speed"]),
            turn_time: n(&event["time"]),
            anim_seq,
            time,
            kind,
            start,
        }
    }
}
/// A place and a direction whose JSON has the keys x, y, z and w, in this order.
#[derive(Clone, Copy)]
struct Place {
    x: f64,
    y: f64,
    z: f64,
    w: f64,
}
impl Place {
    fn json(self) -> Value {
        json!({"x": self.x, "y": self.y, "z": self.z, "w": self.w})
    }
    /// Without new keys, as this happens for every step of everyone in sight.
    fn write(self, to: &mut Value) {
        if let Some(place) = to.as_object_mut() {
            if place.keys().eq(["x", "y", "z", "w"]) {
                for (value, new) in place.values_mut().zip([self.x, self.y, self.z, self.w]) {
                    *value = json!(new);
                }
                return;
            }
        }
        *to = self.json();
    }
}
/// The start or end of a skill, read without making JSON of the packet.
struct Step {
    game_id: u64,
    action: Action,
    place: Place,
    end: bool,
}
impl Step {
    fn read(fields: &BTreeMap<Name, FieldValue>, end: bool, time: u64) -> Option<Self> {
        // JSON has no other numbers.
        let number = |fields: &BTreeMap<Name, FieldValue>, key: &str| {
            Some(field_f64(fields, key)).filter(|v| v.is_finite()).unwrap_or(f64::NAN)
        };
        let parts = |key: &str| match fields.get(key) {
            Some(FieldValue::Array(parts)) => parts.as_slice(),
            _ => &[],
        };
        let part = |part: &FieldValue, key: &str| part.as_object().map_or(f64::NAN, |part| number(part, key));
        let (loc, true) = field_pos(fields, "loc") else {
            return None;
        };
        if !matches!(fields.get("w"), Some(FieldValue::Angle(_))) {
            return None;
        }
        let w = number(fields, "w");
        let anim_seq = if end {
            Box::default()
        } else {
            parts("animSeq").iter().map(|seq| (part(seq, "duration"), part(seq, "distance"))).collect()
        };
        let amount = parts("movement").iter().map(|seq| part(seq, "distance")).sum::<f64>();
        let moved = apply_distance(loc, w, amount);
        Some(Self {
            game_id: fields.get("gameId").and_then(FieldValue::as_u64)?,
            action: Action {
                loc,
                dest: field_pos(fields, "dest").0,
                has_loc: true,
                w,
                speed: number(fields, "speed"),
                turn_time: f64::NAN,
                anim_seq,
                time,
                kind: if end { 2 } else { 1 },
                start: 0.0,
            },
            place: Place { x: moved.x, y: moved.y, z: loc.z, w },
            end,
        })
    }
}
/// The last skill of a player or monster, still as a packet.
struct LastSkill {
    bytes: Arc<[u8]>,
    definition: Arc<CompiledDefinition>,
    loc: Place,
    active: bool,
}
impl LastSkill {
    fn json(&self) -> Value {
        let Ok(fields) = self.definition.parse(&self.bytes) else {
            return Value::Null;
        };
        let mut action = Value::Object(crate::game_model::packet(&fields));
        action["loc"] = self.loc.json();
        action["_active"] = json!(self.active);
        action
    }
}
/// What the original Library knows about a player or monster. Few ask for the last skill, but
/// everyone in sight uses one all the time: it only becomes JSON for those who ask.
struct Legacy {
    data: Value,
    skill: Option<LastSkill>,
}
impl Legacy {
    fn full(&mut self) -> &mut Value {
        if let Some(skill) = self.skill.take() {
            self.data["action"] = skill.json();
        }
        &mut self.data
    }
    fn set_skill(&mut self, skill: LastSkill) {
        self.data["action"] = Value::Null;
        self.skill = Some(skill);
    }
}
impl From<Value> for Legacy {
    fn from(data: Value) -> Self {
        Self { data, skill: None }
    }
}
struct Entity {
    data: Value,
    loc: Value,
    w: f64,
    action: Option<Action>,
}
impl Entity {
    fn location(&self, now: u64) -> Value {
        let Some(action) = &self.action else {
            return self.loc.clone();
        };
        match action.kind {
            5 => self.loc.clone(),
            2 => pos_json(action.loc, action.has_loc, Some(action.w)),
            4 => {
                let mut loc = pos_json(action.loc, action.has_loc, Some(action.w));
                let dist = crate::library::dist_2d(action.loc, action.dest);
                let travel = 1000.0 * dist / action.speed;
                let progress = minimum((now as f64 - action.time as f64) / travel, 1.0);
                distance(&mut loc, action.w, dist * progress);
                loc
            }
            1 | 3 => {
                if action.anim_seq.is_empty() {
                    let include_w = action.kind == 1;
                    return pos_json(
                        action.loc,
                        action.has_loc,
                        if include_w { Some(action.w) } else { None },
                    );
                }
                let mut loc = pos_json(action.loc, action.has_loc, Some(action.w));
                let mut at = action.time as f64;
                for &(duration, dist) in action.anim_seq.iter() {
                    let progress = (now as f64 - at) / duration;
                    if progress >= 1.0 {
                        distance(&mut loc, action.w, dist);
                        at += duration;
                    } else {
                        distance(&mut loc, action.w, dist * progress);
                        break;
                    }
                }
                loc
            }
            _ => Value::Null,
        }
    }
    fn direction(&self, now: u64) -> f64 {
        let Some(action) = &self.action else {
            return self.w;
        };
        if action.kind != 5 {
            return action.w;
        }
        let progress = minimum((now as f64 - action.time as f64) / action.turn_time, 1.0);
        let turn = (action.w - action.start + std::f64::consts::PI)
            .rem_euclid(std::f64::consts::TAU)
            - std::f64::consts::PI;
        action.start + turn * progress
    }
}
#[derive(Clone, Copy)]
struct PlayerLoc {
    x: f64,
    y: f64,
    z: f64,
    w: f64,
    updated: u64,
    valid: bool,
}
impl Default for PlayerLoc {
    fn default() -> Self {
        Self {
            x: 0.0,
            y: 0.0,
            z: 0.0,
            w: 0.0,
            updated: 0,
            valid: true,
        }
    }
}
impl PlayerLoc {
    fn to_json(self) -> Value {
        if !self.valid {
            return Value::Null;
        }
        json!({"x":self.x,"y":self.y,"z":self.z,"w":self.w,"updated":self.updated})
    }
}
struct State {
    player: crate::snapshot_value::SnapshotValue,
    loc: PlayerLoc,
    effects: Value,
    entities: IndexMap<u64, Entity>,
    legacy: IndexMap<u64, Legacy>,
    groups: HashMap<String, IndexSet<u64>>,
    action_positions: std::collections::HashSet<u64>,
    spawn_positions: std::collections::HashSet<u64>,
    party: IndexMap<u64, Value>,
    unset: Vec<Value>,
    buffer: IndexMap<u32, Vec<Value>>,
    sizes: HashMap<u32, Value>,
}
pub struct Library {
    state: Mutex<State>,
    game_id: AtomicU64,
    job: AtomicU32,
    template_id: AtomicU32,
    alive: AtomicBool,
    in_combat: AtomicBool,
    has_weapon: AtomicBool,
    moving: AtomicBool,
    aspd_bits: AtomicU64,
    stamina_bits: AtomicU64,
    clock: Millis,
    pub protocol_version: u32,
    pub packet: Packets,
}
impl Library {
    /// For the tests of TERA Guide.
    #[doc(hidden)]
    pub fn seed_guide_reference(&self,player:Value,entity:Value){
        let own = player.get("gameId").map(id).unwrap_or(u64::MAX);
        self.game_id.store(own, Ordering::Release);
        let job = player.get("job").and_then(Value::as_f64).map(|v| v as u32).unwrap_or(u32::MAX);
        self.job.store(job, Ordering::Release);
        let tpl = player.get("templateId").and_then(Value::as_u64).map(|v| v as u32).unwrap_or(0);
        self.template_id.store(tpl, Ordering::Release);
        self.alive.store(player.get("alive").and_then(Value::as_bool).unwrap_or(true), Ordering::Release);
        self.in_combat.store(player.get("inCombat").and_then(Value::as_bool).unwrap_or(false), Ordering::Release);
        self.has_weapon.store(flag(&player["inven"]["weapon"]), Ordering::Release);
        self.moving.store(player.get("moving").and_then(Value::as_bool).unwrap_or(false), Ordering::Release);
        self.aspd_bits.store(n(player.get("aspd").unwrap_or(&Value::Null)).to_bits(), Ordering::Release);
        self.stamina_bits.store(n(player.get("stamina").unwrap_or(&Value::Null)).to_bits(), Ordering::Release);
        let loc = player.get("loc").or_else(|| player.get("pos")).filter(|v| v.is_object()).map(|v| PlayerLoc {
            x: n(&v["x"]),
            y: n(&v["y"]),
            z: n(&v["z"]),
            w: n(&v["w"]),
            updated: v["updated"].as_u64().unwrap_or(0),
            valid: true,
        }).unwrap_or_default();
        let mut state=self.state.lock().unwrap();state.player=player.into();state.loc=loc;state.legacy.clear();state.groups.clear();
        let game_id=id(&entity["gameId"]);state.legacy.insert(game_id,entity.into());state.groups.insert("mobs".into(),IndexSet::from([game_id]));
    }
    pub fn install(
        runtime: &mut Runtime,
        owner: &Owner,
        dispatch: &mut Dispatch,
        clock: Millis,
    ) -> Result<Arc<Self>> {
        let library = Arc::new(Self {
            state: Mutex::new(State {
                player: json!({"onMount":false,"alive":true,"inven":{"weapon":false,"effects":[],"crystals":[],"equipment":[]},"loc":{"x":0,"y":0,"z":0,"w":0,"updated":0},"pos":{"x":0,"y":0,"z":0,"w":0,"updated":0},"moving":false,"zone":-1,"partyLeader":false,"onPegasus":false,"channel":0,"inCombat":false}).into(),
                loc: PlayerLoc::default(),
                effects: json!({"abnormals":{},"glyphs":{},"permanentBuffs":{}}),
                entities: IndexMap::new(),
                legacy: IndexMap::new(),
                groups: HashMap::new(),
                action_positions: Default::default(),
                spawn_positions: Default::default(),
                party: IndexMap::new(),
                unset: vec![],
                buffer: IndexMap::new(),
                sizes: HashMap::new(),
            }),
            game_id: AtomicU64::new(u64::MAX),
            job: AtomicU32::new(u32::MAX),
            template_id: AtomicU32::new(0),
            alive: AtomicBool::new(true),
            in_combat: AtomicBool::new(false),
            has_weapon: AtomicBool::new(false),
            moving: AtomicBool::new(false),
            aspd_bits: AtomicU64::new(f64::NAN.to_bits()),
            stamina_bits: AtomicU64::new(f64::NAN.to_bits()),
            clock,
            protocol_version: dispatch.protocol_version,
            packet: Packets::new(dispatch.major_patch_version)?,
        });
        // Entity hooks are registered before player/effect hooks in the source.
        #[cfg(feature="memory-profile")]
        crate::memory_profile::register(&library);
        let state = library.clone();
        runtime.hook_raw(
            owner,
            dispatch,
            "S_LOAD_TOPO",
            options(-1000.0),
            move |_, _, _, _, _, _| {
                let mut state = state.state.lock().unwrap();
                state.entities.clear();
                state.legacy.clear();
                state.groups.clear();
                state.action_positions.clear();
                state.spawn_positions.clear();
                toolbox_core::RawHookOutcome::Pass
            },
        )?;
        for name in [
            "S_SPAWN_USER",
            "S_SPAWN_NPC",
            "S_DESPAWN_NPC",
            "S_DESPAWN_USER",
            "S_NPC_LOCATION",
            "S_USER_LOCATION",
            "S_CREATURE_ROTATE",
            "S_EACH_SKILL_RESULT",
            "S_ACTION_STAGE",
            "S_ACTION_END",
            "S_CREATURE_CHANGE_HP",
            "S_CHANGE_RELATION",
        ] {
            let state = library.clone();
            let version = library.packet.get(name, None)?;
            let skip_me_key = match name {
                "S_ACTION_STAGE" | "S_ACTION_END" => Some("gameId"),
                "S_EACH_SKILL_RESULT" => Some("target"),
                _ => None,
            };
            let direct_fields = matches!(
                name,
                "S_NPC_LOCATION"
                    | "S_USER_LOCATION"
                    | "S_CREATURE_ROTATE"
                    | "S_CREATURE_CHANGE_HP"
                    | "S_CHANGE_RELATION"
                    | "S_DESPAWN_NPC"
                    | "S_DESPAWN_USER"
            );
            let skill_step = matches!(name, "S_ACTION_STAGE" | "S_ACTION_END");
            let layout = dispatch.flat_layout(name, Some(version))?;
            let skip_me_field = skip_me_key.and_then(|k| layout.as_ref().and_then(|l| l.field(k)));
            let react_enable_field = (name == "S_EACH_SKILL_RESULT")
                .then(|| layout.as_ref().and_then(|l| l.field("reaction.enable")))
                .flatten();
            runtime.hook_lazy_readonly(
                owner,
                dispatch,
                name,
                version,
                options(-1000.0),
                move |dispatch, view, _, _| {
                    if let Some(r) = view.flat() {
                        if let Some(f) = skip_me_field {
                            if r.read_u64(f).is_some_and(|gid| state.is_me(gid)) {
                                return None;
                            }
                        }
                        if let Some(f) = react_enable_field {
                            if !r.read_bool(f).unwrap_or(false) {
                                return None;
                            }
                        }
                    }
                    let definition = skill_step
                        .then(|| {
                            // Once mods have added definitions of their own, the view has none to give.
                            view.compiled(dispatch).or_else(|| {
                                Some(dispatch.get_compiled_definition(name, Some(version)).ok()?.1)
                            })
                        })
                        .flatten();
                    let Ok(fields) = view.parsed(dispatch) else {
                        return None;
                    };
                    if let Some(key) = skip_me_key {
                        if fields
                            .get(key)
                            .and_then(FieldValue::as_u64)
                            .is_some_and(|gid| state.is_me(gid))
                        {
                            return None;
                        }
                    }
                    if direct_fields {
                        state.entity_event_fields(name, fields);
                        return None;
                    }
                    if name == "S_EACH_SKILL_RESULT" {
                        // Only a push or knockdown moves anyone.
                        let reaction = fields.get("reaction").and_then(FieldValue::as_object);
                        let enabled = reaction.and_then(|reaction| reaction.get("enable"));
                        if !enabled.is_some_and(|enabled| flag(&crate::game_model::value(enabled))) {
                            return None;
                        }
                    }
                    if let Some(definition) = definition {
                        let end = name == "S_ACTION_END";
                        if let Some(step) = Step::read(fields, end, (state.clock)()) {
                            state.skill_step(step, || (view.shared_bytes(), definition));
                            return None;
                        }
                    }
                    if name == "S_SPAWN_USER" {
                        state.entity_event(name, &crate::game_model::fields(fields, SPAWN_FIELDS));
                        return None;
                    }
                    let shared = crate::game_model::shared_packet(dispatch, version, fields);
                    state.entity_event(name, &shared);
                    None
                },
            )?;
        }
        for name in [
            "S_LOGIN",
            "S_PLAYER_STAT_UPDATE",
            "S_PLAYER_CHANGE_STAMINA",
            "S_CREATURE_CHANGE_HP",
            "S_PLAYER_CHANGE_MP",
            "S_LOAD_TOPO",
            "S_MOUNT_VEHICLE",
            "S_UNMOUNT_VEHICLE",
            "S_PARTY_MEMBER_LIST",
            "S_CREATURE_LIFE",
        ] {
            let state = library.clone();
            let me_filter_key = match name {
                "S_CREATURE_CHANGE_HP" | "S_PLAYER_CHANGE_MP" => Some("target"),
                "S_MOUNT_VEHICLE" | "S_UNMOUNT_VEHICLE" => Some("gameId"),
                _ => None,
            };
            if let Some(key) = me_filter_key {
                let version = library.packet.get(name, None)?;
                let me_field = dispatch
                    .flat_layout(name, Some(version))?
                    .and_then(|l| l.field(key));
                runtime.hook_lazy_readonly(
                    owner,
                    dispatch,
                    name,
                    version,
                    options(-1001.0),
                    move |dispatch, view, _, _| {
                        if let (Some(f), Some(r)) = (me_field, view.flat()) {
                            if !r.read_u64(f).is_some_and(|gid| state.is_me(gid)) {
                                return None;
                            }
                        }
                        let Ok(fields) = view.parsed(dispatch) else {
                            return None;
                        };
                        if !fields
                            .get(key)
                            .and_then(FieldValue::as_u64)
                            .is_some_and(|gid| state.is_me(gid))
                        {
                            return None;
                        }
                        let shared = crate::game_model::shared_packet(dispatch, version, fields);
                        state.player_event(name, &shared);
                        None
                    },
                )?;
            } else {
                library.hook(
                    runtime,
                    owner,
                    dispatch,
                    name,
                    options(-1001.0),
                    move |event| state.player_event(name, event),
                )?;
            }
        }
        {
            let state = library.clone();
            let version = library.packet.get("C_PLAYER_LOCATION", None)?;
            let type_f = dispatch
                .flat_layout("C_PLAYER_LOCATION", Some(version))?
                .and_then(|l| l.field("type"));
            runtime.hook_lazy_readonly(
                owner,
                dispatch,
                "C_PLAYER_LOCATION",
                version,
                options(-1001.0),
                move |dispatch, view, _, _| {
                    let moving = if let (Some(tf), Some(r)) = (type_f, view.flat()) {
                        r.read_u64(tf) != Some(7)
                    } else if let Ok(fields) = view.parsed(dispatch) {
                        fields.get("type").and_then(FieldValue::as_u64) != Some(7)
                    } else {
                        return None;
                    };
                    state.moving.store(moving, Ordering::Release);
                    None
                },
            )?;
        }
        if dispatch.major_patch_version >= 85 {
            let state = library.clone();
            let version = library.packet.get("S_ITEMLIST", None)?;
            runtime.hook_parsed_readonly(
                owner,
                dispatch,
                "S_ITEMLIST",
                version,
                options(-1001.0),
                move |dispatch, fields, _, _| {
                    if !fields
                        .get("gameId")
                        .and_then(FieldValue::as_u64)
                        .is_some_and(|gid| state.is_me(gid))
                    {
                        return None;
                    }
                    let event = crate::game_model::shared_packet(dispatch, version, fields);
                    state.inventory(&event, false);
                    None
                },
            )?;
        } else {
            let state = library.clone();
            let inven_ver = if dispatch.major_patch_version < 80 {
                17
            } else {
                18
            };
            runtime.hook_parsed_readonly(
                owner,
                dispatch,
                "S_INVEN",
                inven_ver,
                options(-1001.0),
                move |dispatch, fields, _, _| {
                    if !fields
                        .get("gameId")
                        .and_then(FieldValue::as_u64)
                        .is_some_and(|gid| state.is_me(gid))
                    {
                        return None;
                    }
                    let event = crate::game_model::shared_packet(dispatch, inven_ver, fields);
                    state.inventory(&event, true);
                    None
                },
            )?;
        }
        for name in ["S_CURRENT_CHANNEL", "S_SPAWN_USER", "S_USER_STATUS"] {
            let state = library.clone();
            if name == "S_USER_STATUS" {
                let version = library.packet.get(name, None)?;
                runtime.hook_parsed_readonly(
                    owner,
                    dispatch,
                    name,
                    version,
                    HookOptions::default(),
                    move |dispatch, fields, _, _| {
                        if !fields
                            .get("gameId")
                            .and_then(FieldValue::as_u64)
                            .is_some_and(|gid| state.is_me(gid))
                        {
                            return None;
                        }
                        let shared = crate::game_model::shared_packet(dispatch, version, fields);
                        state.player_event(name, &shared);
                        None
                    },
                )?;
            } else if name == "S_SPAWN_USER" {
                let version = library.packet.get(name, None)?;
                runtime.hook_parsed_readonly(
                    owner,
                    dispatch,
                    name,
                    version,
                    HookOptions::default(),
                    move |dispatch, fields, _, _| {
                        if state.in_party(fields) {
                            let shared = crate::game_model::shared_packet(dispatch, version, fields);
                            state.player_event(name, &shared);
                        }
                        None
                    },
                )?;
            } else {
                library.hook(
                    runtime,
                    owner,
                    dispatch,
                    name,
                    HookOptions::default(),
                    move |event| state.player_event(name, event),
                )?;
            }
        }
        {
            let state = library.clone();
            if let Ok(version) = library.packet.get("S_USER_LEVELUP", None) {
                let _ = runtime.hook_parsed_readonly(
                    owner,
                    dispatch,
                    "S_USER_LEVELUP",
                    version,
                    HookOptions::default(),
                    move |dispatch, fields, _, _| {
                        if !fields
                            .get("gameId")
                            .and_then(FieldValue::as_u64)
                            .is_some_and(|gid| state.is_me(gid))
                        {
                            return None;
                        }
                        let shared = crate::game_model::shared_packet(dispatch, version, fields);
                        state.player_event("S_USER_LEVELUP", &shared);
                        None
                    },
                );
            }
        }
        for (name, options) in [
            ("S_LEAVE_PARTY", HookOptions::default()),
            ("S_SPAWN_ME", options(-1001.0)),
            ("S_LOGIN", options(1000.0)),
        ] {
            let lib = library.clone();
            runtime.hook_raw(owner, dispatch, name, options, move |_, _, _, _, _, _| {
                let mut state = lib.state.lock().unwrap();
                match name {
                    "S_LEAVE_PARTY" => {
                        state.party.clear();
                        state.unset.clear();
                    }
                    "S_SPAWN_ME" => {
                        state.player["alive"] = json!(true);
                        lib.alive.store(true, Ordering::Release);
                    }
                    _ => state.effects = json!({"abnormals":{},"glyphs":{},"permanentBuffs":{}}),
                }
                toolbox_core::RawHookOutcome::Pass
            })?;
        }
        for name in [
            "S_ACTION_STAGE",
            "S_ACTION_END",
            "C_PLAYER_LOCATION",
            "C_NOTIFY_LOCATION_IN_ACTION",
            "C_NOTIFY_LOCATION_IN_DASH",
            "C_START_SKILL",
            "C_START_TARGETED_SKILL",
            "C_START_COMBO_INSTANT_SKILL",
            "C_START_INSTANCE_SKILL",
            "C_START_INSTANCE_SKILL_EX",
            "C_PRESS_SKILL",
        ] {
            let state = library.clone();
            let version = match library.packet.get(name, None) {
                Ok(v) => v,
                Err(_) if name == "C_NOTIFY_LOCATION_IN_DASH" => continue,
                Err(e) => return Err(e),
            };
            let is_server = name.starts_with("S_");
            let layout = dispatch.flat_layout(name, Some(version)).ok().flatten();
            let gid_f = is_server
                .then(|| layout.as_ref().and_then(|l| l.field("gameId")))
                .flatten();
            let loc_f = layout.as_ref().and_then(|l| l.field("loc"));
            let w_f = layout.as_ref().and_then(|l| l.field("w"));
            let result = runtime.hook_lazy_readonly(
                owner,
                dispatch,
                name,
                version,
                options(if is_server { 10000.0 } else { -10000.0 }),
                move |dispatch, view, _, _| {
                    if let Some(r) = view.flat() {
                        if is_server {
                            let Some(gf) = gid_f else { return None };
                            if !r.read_u64(gf).is_some_and(|gid| state.is_me(gid)) {
                                return None;
                            }
                        }
                        let now = (state.clock)();
                        let mut guard = state.state.lock().unwrap();
                        let w = w_f.and_then(|f| r.read_f64(f)).unwrap_or(guard.loc.w);
                        if let Some(v) = loc_f.and_then(|f| r.read_vec3(f)) {
                            guard.loc = PlayerLoc {
                                x: v.x,
                                y: v.y,
                                z: v.z,
                                w,
                                updated: now,
                                valid: true,
                            };
                        } else {
                            guard.loc.w = w;
                            guard.loc.updated = now;
                        }
                        return None;
                    }
                    let Ok(fields) = view.parsed(dispatch) else {
                        return None;
                    };
                    if is_server
                        && !fields
                            .get("gameId")
                            .and_then(FieldValue::as_u64)
                            .is_some_and(|gid| state.is_me(gid))
                    {
                        return None;
                    }
                    let now = (state.clock)();
                    let mut guard = state.state.lock().unwrap();
                    let w = match fields.get("w") {
                        Some(FieldValue::Angle(v) | FieldValue::Double(v)) => *v,
                        Some(FieldValue::Float(v)) => f64::from(*v),
                        Some(FieldValue::Int16(v)) => f64::from(*v),
                        Some(FieldValue::UInt16(v)) => f64::from(*v),
                        Some(FieldValue::Int32(v)) => f64::from(*v),
                        Some(FieldValue::UInt32(v)) => f64::from(*v),
                        _ => guard.loc.w,
                    };
                    if let Some(FieldValue::Vec3(v) | FieldValue::Vec3fa(v)) = fields.get("loc") {
                        guard.loc = PlayerLoc {
                            x: v.x,
                            y: v.y,
                            z: v.z,
                            w,
                            updated: now,
                            valid: true,
                        };
                    } else {
                        guard.loc.w = w;
                        guard.loc.updated = now;
                    }
                    None
                },
            );
            if name != "C_NOTIFY_LOCATION_IN_DASH" {
                result?;
            }
        }
        for name in [
            "S_HOLD_ABNORMALITY_ADD",
            "S_CLEAR_ALL_HOLDED_ABNORMALITY",
            "S_CREST_INFO",
            "S_CREST_APPLY",
            "S_ABNORMALITY_BEGIN",
            "S_ABNORMALITY_REFRESH",
            "S_ABNORMALITY_END",
        ] {
            let state = library.clone();
            if matches!(
                name,
                "S_ABNORMALITY_BEGIN" | "S_ABNORMALITY_REFRESH" | "S_ABNORMALITY_END"
            ) {
                let version = library.packet.get(name, None)?;
                let layout = dispatch.flat_layout(name, Some(version))?;
                let target_f = layout.as_ref().and_then(|l| l.field("target"));
                let id_f = layout.as_ref().and_then(|l| l.field("id"));
                let active = name != "S_ABNORMALITY_END";
                runtime.hook_lazy_readonly(
                    owner,
                    dispatch,
                    name,
                    version,
                    options(1000.0),
                    move |dispatch, view, _, _| {
                        if let (Some(tf), Some(idf), Some(r)) = (target_f, id_f, view.flat()) {
                            if !r.read_u64(tf).is_some_and(|gid| state.is_me(gid)) {
                                return None;
                            }
                            if let Some(abnorm_id) = r.read_u64(idf) {
                                state.state.lock().unwrap().effects["abnormals"]
                                    [abnorm_id.to_string()] = json!(active);
                                return None;
                            }
                        }
                        let Ok(fields) = view.parsed(dispatch) else {
                            return None;
                        };
                        if !fields
                            .get("target")
                            .and_then(FieldValue::as_u64)
                            .is_some_and(|gid| state.is_me(gid))
                        {
                            return None;
                        }
                        let shared = crate::game_model::shared_packet(dispatch, version, fields);
                        state.effect_event(name, &shared);
                        None
                    },
                )?;
            } else {
                library.hook(
                    runtime,
                    owner,
                    dispatch,
                    name,
                    options(1000.0),
                    move |event| state.effect_event(name, event),
                )?;
            }
        }
        Ok(library)
    }
    fn hook(
        &self,
        runtime: &mut Runtime,
        owner: &Owner,
        dispatch: &mut Dispatch,
        name: &str,
        options: HookOptions,
        callback: impl Fn(&Value) + Send + Sync + 'static,
    ) -> Result<()> {
        let version = self.packet.get(name, None)?;
        runtime.hook_parsed_readonly(
            owner,
            dispatch,
            name,
            version,
            options,
            move |dispatch, fields, _, _| {
                let shared = crate::game_model::shared_packet(dispatch, version, fields);
                callback(&shared);
                None
            },
        )?;
        Ok(())
    }
    pub fn is_me(&self, game_id: u64) -> bool {
        let own = self.game_id.load(Ordering::Acquire);
        own != u64::MAX && own == game_id
    }
    #[inline]
    pub fn game_id(&self) -> u64 {
        let own = self.game_id.load(Ordering::Acquire);
        if own == u64::MAX { 0 } else { own }
    }
    #[inline]
    pub fn job(&self) -> u32 {
        self.job.load(Ordering::Acquire)
    }
    #[inline]
    pub fn template_id(&self) -> u32 {
        self.template_id.load(Ordering::Acquire)
    }
    #[inline]
    pub fn aspd(&self) -> f64 {
        f64::from_bits(self.aspd_bits.load(Ordering::Acquire))
    }
    #[inline]
    pub fn stamina(&self) -> f64 {
        f64::from_bits(self.stamina_bits.load(Ordering::Acquire))
    }
    #[inline]
    pub fn has_weapon(&self) -> bool {
        self.has_weapon.load(Ordering::Acquire)
    }
    #[inline]
    pub fn alive(&self) -> bool {
        self.alive.load(Ordering::Acquire)
    }
    #[inline]
    pub fn in_combat(&self) -> bool {
        self.in_combat.load(Ordering::Acquire)
    }
    #[inline]
    pub fn moving(&self) -> bool {
        self.moving.load(Ordering::Acquire)
    }
    pub fn player_loc_json(&self) -> Value {
        self.state.lock().unwrap().loc.to_json()
    }
    pub fn player(&self) -> Value {
        let state = self.state.lock().unwrap();
        let mut player = state.player.owned();
        let loc = state.loc.to_json();
        player["loc"] = loc.clone();
        player["pos"] = loc;
        player["moving"] = json!(self.moving.load(Ordering::Acquire));
        player
    }
    pub fn player_shared(&self)->Arc<Value>{self.state.lock().unwrap().player.shared()}
    pub fn player_number(&self,key:&str)->f64{
        match key {
            "aspd" => self.aspd(),
            "stamina" => self.stamina(),
            _ => self.state.lock().unwrap().player.get(key).map(crate::js_number::number).unwrap_or(f64::NAN),
        }
    }
    pub fn effects(&self) -> Value {
        self.state.lock().unwrap().effects.clone()
    }
    pub fn entity_data(&self, game_id: u64) -> Option<Value> {
        self.state.lock().unwrap().legacy.get_mut(&game_id).map(|entity| entity.full().clone())
    }
    /// Everyone else in the party by game ID.
    pub(crate) fn party(&self) -> Value {
        let state = self.state.lock().unwrap();
        Value::Object(state.party.iter().map(|(id, member)| (id.to_string(), member.clone())).collect())
    }
    pub fn location(&self, game_id: u64) -> Option<Value> {
        self.state
            .lock()
            .unwrap()
            .entities
            .get(&game_id)
            .map(|entity| entity.location((self.clock)()))
    }
    pub fn direction(&self, game_id: u64) -> Option<f64> {
        self.state
            .lock()
            .unwrap()
            .entities
            .get(&game_id)
            .map(|entity| entity.direction((self.clock)()))
    }
    pub fn in_group(&self, kind: &str, game_id: u64) -> bool {
        self.state
            .lock()
            .unwrap()
            .groups
            .get(kind)
            .is_some_and(|ids| ids.contains(&game_id))
    }
    pub fn group(&self, kind: &str) -> Value {
        let mut state = self.state.lock().unwrap();
        let State { groups, legacy, .. } = &mut *state;
        let mut out = serde_json::Map::new();
        for id in groups.get(kind).into_iter().flatten() {
            if let Some(entity) = legacy.get_mut(id) {
                out.insert(id.to_string(), entity.full().clone());
            }
        }
        Value::Object(out)
    }
    pub fn nearby(
        &self,
        pos: Position,
        player_radius: f64,
        entity_radius: f64,
        groups: &[&str],
    ) -> bool {
        let state = self.state.lock().unwrap();
        groups
            .iter()
            .flat_map(|kind| state.groups.get(*kind).into_iter().flatten())
            .filter_map(|id| state.legacy.get(id))
            .any(|entity| {
                crate::library::positions_intersect(
                    point(&entity.data["pos"]),
                    pos,
                    player_radius,
                    entity_radius,
                )
            })
    }
    pub fn snapshot(&self) -> Value {
        let state = self.state.lock().unwrap();
        let mut player = state.player.owned();
        let loc = state.loc.to_json();
        player["loc"] = loc.clone();
        player["pos"] = loc;
        player["moving"] = json!(self.moving.load(Ordering::Acquire));
        player["playersInParty"] = json!(state
            .party
            .iter()
            .map(|(id, member)| json!([id, member]))
            .collect::<Vec<_>>());
        player["unsetPlayersInParty"] = json!(state.unset);
        let mut entities = serde_json::Map::new();
        for (id, entity) in &state.entities {
            let mut data = entity.data.clone();
            data["location"] = entity.location((self.clock)());
            data["direction"] = json!(entity.direction((self.clock)()));
            entities.insert(id.to_string(), data);
        }
        json!({"player":player,"effects":state.effects,"entities":entities})
    }
    fn effect_event(&self, name: &str, event: &Value) {
        if matches!(
            name,
            "S_ABNORMALITY_BEGIN" | "S_ABNORMALITY_REFRESH" | "S_ABNORMALITY_END"
        ) && !self.is_me(id(&event["target"]))
        {
            return;
        }
        let mut state = self.state.lock().unwrap();
        let key = id(&event["id"]).to_string();
        match name {
            "S_HOLD_ABNORMALITY_ADD" => state.effects["permanentBuffs"][key] = json!(true),
            "S_CLEAR_ALL_HOLDED_ABNORMALITY" => state.effects["permanentBuffs"] = json!({}),
            "S_CREST_INFO" => {
                state.effects["glyphs"] = json!({});
                for crest in event["crests"].as_array().into_iter().flatten() {
                    if flag(&crest["enable"]) {
                        state.effects["glyphs"][id(&crest["id"]).to_string()] = json!(true);
                    }
                }
            }
            "S_CREST_APPLY" => state.effects["glyphs"][key] = json!(flag(&event["enable"])),
            _ => {
                state.effects["abnormals"][key] = json!(name != "S_ABNORMALITY_END");
            }
        }
    }
    fn entity_event_fields(&self, name: &str, fields: &BTreeMap<Name, FieldValue>) {
        let key = if matches!(name, "S_CREATURE_CHANGE_HP" | "S_CHANGE_RELATION") {
            "target"
        } else {
            "gameId"
        };
        let game_id = fields.get(key).and_then(FieldValue::as_u64).unwrap_or(0);
        let now = (self.clock)();
        let mut state = self.state.lock().unwrap();
        match name {
            "S_DESPAWN_NPC" | "S_DESPAWN_USER" => {
                state.spawn_positions.remove(&game_id);
                state.action_positions.remove(&game_id);
                state.entities.shift_remove(&game_id);
                state.legacy.shift_remove(&game_id);
                for ids in state.groups.values_mut() {
                    ids.shift_remove(&game_id);
                }
            }
            "S_NPC_LOCATION" | "S_USER_LOCATION" => {
                state.spawn_positions.remove(&game_id);
                state.action_positions.remove(&game_id);
                let (loc, has_loc) = field_pos(fields, "loc");
                let (dest, has_dest) = field_pos(fields, "dest");
                let w = field_f64(fields, "w");
                let speed = field_f64(fields, "speed");
                if let Some(entity) = state.entities.get_mut(&game_id) {
                    entity.action = Some(Action {
                        loc,
                        dest,
                        has_loc,
                        w,
                        speed,
                        turn_time: f64::NAN,
                        anim_seq: Box::new([]),
                        time: now,
                        kind: 4,
                        start: 0.0,
                    });
                }
                if let Some(entity) = state.legacy.get_mut(&game_id) {
                    let pos = &mut entity.data["pos"];
                    if has_dest {
                        Place { x: dest.x, y: dest.y, z: dest.z, w }.write(pos);
                    } else {
                        *pos = Value::Null;
                    }
                }
            }
            "S_CREATURE_ROTATE" => {
                let spawn = state.spawn_positions.contains(&game_id);
                let action = state.action_positions.contains(&game_id);
                let w = field_f64(fields, "w");
                let turn_time = field_f64(fields, "time");
                if let Some(entity) = state.entities.get_mut(&game_id) {
                    let start = entity.direction(now);
                    entity.loc = entity.location(now);
                    entity.action = Some(Action {
                        loc: Position {
                            x: f64::NAN,
                            y: f64::NAN,
                            z: f64::NAN,
                        },
                        dest: Position {
                            x: f64::NAN,
                            y: f64::NAN,
                            z: f64::NAN,
                        },
                        has_loc: false,
                        w,
                        speed: f64::NAN,
                        turn_time,
                        anim_seq: Box::new([]),
                        time: now,
                        kind: 5,
                        start,
                    });
                }
                if let Some(entity) = state.legacy.get_mut(&game_id) {
                    let data = if action { entity.full() } else { &mut entity.data };
                    let w_val = fields
                        .get("w")
                        .map(crate::game_model::value)
                        .unwrap_or(Value::Null);
                    data["pos"]["w"] = w_val.clone();
                    if spawn {
                        data["loc"]["w"] = w_val.clone();
                    }
                    if action {
                        data["action"]["loc"]["w"] = w_val;
                    }
                }
            }
            "S_CREATURE_CHANGE_HP" => {
                if let Some(Legacy { data, .. }) = state.legacy.get_mut(&game_id) {
                    if let Some(v) = fields.get("curHp") {
                        data["curHp"] = crate::game_model::value(v);
                    }
                    if let Some(v) = fields.get("maxHp") {
                        data["maxHp"] = crate::game_model::value(v);
                    }
                }
            }
            "S_CHANGE_RELATION" => {
                if state.entities.contains_key(&game_id) || state.legacy.contains_key(&game_id) {
                    let rel = fields
                        .get("relation")
                        .map(crate::game_model::value)
                        .unwrap_or(Value::Null);
                    if let Some(entity) = state.entities.get_mut(&game_id) {
                        entity.data["relation"] = rel.clone();
                    }
                    if let Some(Legacy { data, .. }) = state.legacy.get_mut(&game_id) {
                        data["relation"] = rel;
                    }
                }
            }
            _ => {}
        }
    }
    /// Someone else starts or ends a skill.
    fn skill_step(&self, step: Step, packet: impl FnOnce() -> (Arc<[u8]>, Arc<CompiledDefinition>)) {
        let game_id = step.game_id;
        let mut state = self.state.lock().unwrap();
        if game_id == id(&state.player["gameId"]) {
            return;
        }
        state.spawn_positions.remove(&game_id);
        state.action_positions.insert(game_id);
        if let Some(entity) = state.entities.get_mut(&game_id) {
            entity.action = Some(step.action);
        }
        if let Some(entity) = state.legacy.get_mut(&game_id) {
            step.place.write(&mut entity.data["pos"]);
            let (bytes, definition) = packet();
            entity.set_skill(LastSkill { bytes, definition, loc: step.place, active: !step.end });
        }
    }
    fn entity_event(&self, name: &str, event: &Value) {
        let game_id = id(&event[if name == "S_EACH_SKILL_RESULT" { "target" } else { "gameId" }]);
        if matches!(name, "S_ACTION_STAGE" | "S_ACTION_END" | "S_EACH_SKILL_RESULT")
            && self.is_me(game_id)
        {
            return;
        }
        let now = (self.clock)();
        let mut state = self.state.lock().unwrap();
        match name {
            "S_SPAWN_USER" | "S_SPAWN_NPC" => {
                state.spawn_positions.insert(game_id);
                state.action_positions.remove(&game_id);
                let mob = name == "S_SPAWN_NPC";
                let template = n(&event["templateId"]);
                let mut data = json!({"isPlayer":flag(&event["name"]),"isMob":!flag(&event["name"])&&!flag(&event["villager"]),"job":(template-10101.0)%100.0,"race":((template-10101.0)/100.0).floor()});
                copy(
                    &mut data,
                    &event,
                    &[
                        "huntingZoneId",
                        "templateId",
                        "gameId",
                        "relation",
                        "visible",
                        "runSpeed",
                        "walkSpeed",
                    ],
                );
                if flag(&event["name"]) {
                    data["name"] = event["name"].clone();
                } else if let Some(name) = event.get("npcName") {
                    data["name"] = name.clone();
                }
                state.entities.insert(
                    game_id,
                    Entity {
                        data,
                        loc: position(&event["loc"], &event["w"]),
                        w: n(&event["w"]),
                        action: None,
                    },
                );
                let kind = if mob && flag(&event["villager"]) {
                    "npcs"
                } else if mob
                    && (flag(&event["aggressive"])
                        || event["relation"] == 12
                        || (event["relation"] == 10 && event["spawnType"] == 1))
                {
                    "mobs"
                } else {
                    "unknown"
                };
                let mut legacy = json!({"info":{},"job":(template-10101.0)%100.0,"race":((template-10101.0)/100.0).floor(),"loc":position(&event["loc"],&event["w"]),"pos":position(&event["loc"],&event["w"]),"var":if mob{kind}else{"players"}});
                copy(
                    &mut legacy,
                    &event,
                    &[
                        "name",
                        "relation",
                        "huntingZoneId",
                        "templateId",
                        "gameId",
                        "visible",
                    ],
                );
                copy(
                    &mut legacy["info"],
                    &event,
                    &["huntingZoneId", "templateId"],
                );
                state.groups.entry(kind.into()).or_default().insert(game_id);
                if !mob {
                    copy(&mut legacy, &event, &["serverId", "playerId"]);
                    state
                        .groups
                        .entry("players".into())
                        .or_default()
                        .insert(game_id);
                }
                state.legacy.insert(game_id, legacy.into());
            }
            "S_ACTION_STAGE" | "S_ACTION_END" | "S_EACH_SKILL_RESULT" => {
                if game_id == id(&state.player["gameId"]) {
                    return;
                }
                let reaction = name == "S_EACH_SKILL_RESULT";
                let end = name == "S_ACTION_END";
                if !reaction {
                    state.spawn_positions.remove(&game_id);
                    state.action_positions.insert(game_id);
                }
                let action_position = state.action_positions.contains(&game_id);
                let spawn_position = state.spawn_positions.contains(&game_id);
                if let Some(entity) = state.entities.get_mut(&game_id) {
                    if !reaction || flag(&event["reaction"]["enable"]) {
                        let kind = if reaction {
                            3
                        } else if end {
                            2
                        } else {
                            1
                        };
                        let src = if reaction { &event["reaction"] } else { event };
                        entity.action = Some(Action::from_value(src, now, kind, 0.0));
                    }
                }
                if let Some(entity) = state.legacy.get_mut(&game_id) {
                    let data = entity.full();
                    if reaction {
                        if flag(&event["reaction"]["enable"]) {
                            let amount = event["reaction"]["animSeq"]
                                .as_array()
                                .into_iter()
                                .flatten()
                                .map(|seq| n(&seq["distance"]))
                                .sum::<f64>();
                            let w = n(&data["pos"]["w"]);
                            distance(&mut data["pos"], w, -amount);
                            if action_position {
                                data["action"]["loc"] = data["pos"].clone();
                            }
                            if spawn_position {
                                data["loc"] = data["pos"].clone();
                            }
                        }
                    } else {
                        let mut pos = position(&event["loc"], &event["w"]);
                        let amount = event["movement"]
                            .as_array()
                            .into_iter()
                            .flatten()
                            .map(|seq| n(&seq["distance"]))
                            .sum::<f64>();
                        distance(&mut pos, n(&event["w"]), amount);
                        data["pos"] = pos;
                        let mut action = event.clone();
                        action["loc"] = data["pos"].clone();
                        action["_active"] = json!(!end);
                        data["action"] = action;
                    }
                }
            }
            _ => {}
        }
    }
    /// Whether someone who appears is in the party, so that `player_event` has something to do.
    fn in_party(&self, fields: &BTreeMap<Name, FieldValue>) -> bool {
        let state = self.state.lock().unwrap();
        if state.unset.is_empty() {
            let who = fields.get("gameId").and_then(FieldValue::as_u64).unwrap_or(0);
            return state.party.contains_key(&who);
        }
        let [server, player] =
            ["serverId", "playerId"].map(|key| fields.get(key).map_or(Value::Null, crate::game_model::value));
        state.unset.iter().any(|member| member["serverId"] == server && member["playerId"] == player)
    }
    fn player_event(&self, name: &str, event: &Value) {
        match name {
            "S_USER_LEVELUP" | "S_MOUNT_VEHICLE" | "S_UNMOUNT_VEHICLE" | "S_USER_STATUS" => {
                if !self.is_me(id(&event["gameId"])) {
                    return;
                }
            }
            "S_CREATURE_CHANGE_HP" | "S_PLAYER_CHANGE_MP" => {
                if !self.is_me(id(&event["target"])) {
                    return;
                }
            }
            "S_PARTY_MEMBER_STAT_UPDATE" | "S_PARTY_MEMBER_INTERVAL_POS_UPDATE" => return,
            _ => {}
        }
        let mut state = self.state.lock().unwrap();
        let me = id(&state.player["gameId"]);
        match name {
            "S_LOGIN" => {
                if let Some(gid) = event.get("gameId") {
                    self.game_id.store(id(gid), Ordering::Release);
                }
                copy(
                    &mut state.player,
                    event,
                    &[
                        "gameId",
                        "templateId",
                        "serverId",
                        "playerId",
                        "name",
                        "level",
                        "classChangeLevel",
                    ],
                );
                state.player["onPegasus"] = json!(false);
                state.player["inCombat"] = json!(false);
                self.in_combat.store(false, Ordering::Release);
                let tpl_id = id(&event["templateId"]) as u32;
                self.template_id.store(tpl_id, Ordering::Release);
                let template = n(&event["templateId"]) - 10101.0;
                let job_val = template % 100.0;
                self.job.store(job_val as u32, Ordering::Release);
                state.player["race"] = json!((template / 100.0).floor());
                state.player["job"] = json!(job_val);
            }
            "S_USER_LEVELUP" => {
                if id(&event["gameId"]) == me {
                    state.player["level"] = event["level"].clone();
                }
            }
            "S_PLAYER_STAT_UPDATE" => {
                state.player["previous_sPlayerStatUpdate"] = event.clone();
                for (to, from) in [
                    ("stamina", "stamina"),
                    ("health", "hp"),
                    ("maxHealth", "maxHp"),
                    ("mana", "mp"),
                    ("maxMana", "maxMp"),
                    ("attackSpeed", "attackSpeed"),
                    ("attackSpeedBonus", "attackSpeedBonus"),
                    ("fireEdge", "fireEdge"),
                    ("iceEdge", "iceEdge"),
                    ("lightningEdge", "lightningEdge"),
                ] {
                    state.player[to] = event[from].clone();
                }
                let job = n(&state.player["job"]);
                let speed = n(&event["attackSpeed"]);
                let base = [
                    120., 100., 110., 90., 110., 120., 105., 105., 105., 90., 90., 100., 100.,
                ]
                .get(job as usize)
                .copied()
                .unwrap_or(f64::NAN);
                let divider = if job >= 8.0 {
                    100.0
                } else {
                    speed / (speed / base)
                };
                let aspd = (speed + n(&event["attackSpeedBonus"])) / divider;
                state.player["aspdDivider"] = json!(divider);
                state.player["aspd"] = json!(aspd);
                self.aspd_bits.store(aspd.to_bits(), Ordering::Release);
                self.stamina_bits
                    .store(n(&event["stamina"]).to_bits(), Ordering::Release);
                for (to, from) in [("msWalk", "walkSpeed"), ("msRun", "runSpeed")] {
                    let bonus = format!("{from}Bonus");
                    state.player[to] = json!(n(&event[from]) + n(&event[&bonus]));
                    state.player[format!("{to}Base")] = event[from].clone();
                    state.player[format!("{to}Bonus")] = event[&bonus].clone();
                }
            }
            "S_CURRENT_CHANNEL" => {
                state.player["channel"] = json!(n(&event["channel"]) - 1.0);
                state.player["zone"] = event["zone"].clone();
            }
            "S_PLAYER_CHANGE_STAMINA" => {
                state.player["stamina"] = event["current"].clone();
                self.stamina_bits
                    .store(n(&event["current"]).to_bits(), Ordering::Release);
            }
            "S_CREATURE_CHANGE_HP" => {
                if id(&event["target"]) == me {
                    state.player["health"] = event["curHp"].clone();
                    state.player["maxHealth"] = event["maxHp"].clone();
                }
            }
            "S_PLAYER_CHANGE_MP" => {
                if id(&event["target"]) == me {
                    state.player["mana"] = event["currentMp"].clone();
                    state.player["maxMana"] = event["maxMp"].clone();
                }
            }
            "S_LOAD_TOPO" => {
                state.player["onMount"] = json!(false);
                state.player["zone"] = event["zone"].clone();
            }
            "S_MOUNT_VEHICLE" | "S_UNMOUNT_VEHICLE" => {
                if id(&event["gameId"]) == me {
                    state.player["onMount"] = json!(name == "S_MOUNT_VEHICLE");
                }
            }
            "S_USER_STATUS" => {
                if id(&event["gameId"]) == me {
                    state.player["onPegasus"] = json!(event["status"] == 3);
                    let combat = event["status"] == 1;
                    state.player["inCombat"] = json!(combat);
                    self.in_combat.store(combat, Ordering::Release);
                }
            }
            "C_PLAYER_LOCATION" => {
                self.moving.store(event["type"] != 7, Ordering::Release);
            }
            "S_CREATURE_LIFE" => {
                let who = id(&event["gameId"]);
                if who == me {
                    let alive = flag(&event["alive"]);
                    state.player["alive"] = event["alive"].clone();
                    self.alive.store(alive, Ordering::Release);
                    if let Some(loc) = event["loc"].as_object() {
                        if let Some(v) = loc.get("x") {
                            state.loc.x = n(v);
                        }
                        if let Some(v) = loc.get("y") {
                            state.loc.y = n(v);
                        }
                        if let Some(v) = loc.get("z") {
                            state.loc.z = n(v);
                        }
                        state.loc.valid = true;
                    }
                } else if let Some(member) = state.party.get_mut(&who) {
                    member["alive"] = event["alive"].clone();
                }
            }
            "S_PARTY_MEMBER_LIST" => {
                state.party.clear();
                state.unset.clear();
                state.player["partyLeader"] = json!(
                    event["leader"]["serverId"] == state.player["serverId"]
                        && event["leader"]["playerId"] == state.player["playerId"]
                );
                for member in event["members"].as_array().into_iter().flatten() {
                    let mut member = member.clone();
                    member["alive"] = json!(true);
                    let who = id(&member["gameId"]);
                    if who == me {
                        continue;
                    }
                    if who != 0 {
                        state.party.insert(who, member);
                    } else {
                        let found = state
                            .groups
                            .get("players")
                            .into_iter()
                            .flatten()
                            .find(|id| {
                                state.legacy.get(*id).is_some_and(|Legacy { data, .. }| {
                                    data["serverId"] == member["serverId"]
                                        && data["playerId"] == member["playerId"]
                                })
                            })
                            .copied();
                        if let Some(who) = found {
                            state.party.insert(who, member);
                        } else {
                            state.unset.push(member);
                        }
                    }
                }
            }
            // The source reverses Map.forEach's arguments for these two methods;
            // they leave party entries unchanged. Spawn/life updates still apply.
            "S_PARTY_MEMBER_STAT_UPDATE" | "S_PARTY_MEMBER_INTERVAL_POS_UPDATE" => {}
            "S_SPAWN_USER" => {
                let who = id(&event["gameId"]);
                if state.unset.is_empty() {
                    let zone = state.player["zone"].clone();
                    if let Some(member) = state.party.get_mut(&who) {
                        member["zone"] = zone;
                        member["alive"] = json!(true);
                    }
                } else if let Some(index) = state.unset.iter().position(|member| {
                    member["serverId"] == event["serverId"]
                        && member["playerId"] == event["playerId"]
                }) {
                    let mut member = state.unset.remove(index);
                    member
                        .as_object_mut()
                        .unwrap()
                        .extend(event.as_object().unwrap().clone());
                    member["alive"] = json!(true);
                    state.party.insert(who, member);
                }
            }
            _ => {}
        }
    }
    fn inventory(&self, event: &Value, old: bool) {
        if !self.is_me(id(&event["gameId"])) {
            return;
        }
        let mut state = self.state.lock().unwrap();
        let pocket = if old { 0 } else { id(&event["pocket"]) as u32 };
        let values = event["items"].as_array().cloned().unwrap_or_default();
        if flag(&event["first"]) {
            state.buffer.insert(pocket, values);
        } else {
            state.buffer.entry(pocket).or_default().extend(values);
        }
        state.sizes.insert(pocket, event["size"].clone());
        state.player["gold"] = event[if old { "gold" } else { "money" }].clone();
        if flag(&event["more"]) {
            return;
        }
        let container = if old { 0 } else { id(&event["container"]) };
        if container == 0 {
            let mut items = serde_json::Map::<String, Value>::new();
            let mut slots = 0.0;
            let mut weapon = false;
            for (pocket, values) in &state.buffer {
                slots += n(state.sizes.get(pocket).unwrap_or(&Value::Null));
                for item in values {
                    let mut item = item.clone();
                    item["itemId"] = item["id"].clone();
                    let key = id(&item["id"]).to_string();
                    items
                        .entry(key)
                        .or_insert_with(|| json!([]))
                        .as_array_mut()
                        .unwrap()
                        .push(item.clone());
                    if old && item["slot"] == 1 {
                        weapon = true;
                    }
                }
            }
            state.player["inven"]["items"] = Value::Object(items);
            if old {
                state.player["inven"]["weapon"] = json!(weapon);
                self.has_weapon.store(weapon, Ordering::Release);
                state.player["inven"]["effects"] = json!([]);
                state.buffer.clear();
            } else {
                state.player["inven"]["slots"] = json!(slots);
            }
        }
        if container == 14 {
            let mut weapon = false;
            let mut crystals = vec![];
            let mut effects = vec![];
            let mut equipment = vec![];
            for item in state.buffer.get(&0).into_iter().flatten() {
                equipment.push(item["id"].clone());
                if item["slot"] == 1 {
                    weapon = true;
                }
                crystals.extend(item["crystals"].as_array().into_iter().flatten().cloned());
                let sets = item["passivitySets"].as_array();
                if let Some(set) = sets.and_then(|sets| {
                    sets.get(id(&item["passivitySet"]) as usize)
                        .or_else(|| sets.first())
                }) {
                    effects.extend(set["passivities"].as_array().into_iter().flatten().cloned());
                }
            }
            let inven = &mut state.player["inven"];
            inven["weapon"] = json!(weapon);
            self.has_weapon.store(weapon, Ordering::Release);
            inven["crystals"] = json!(crystals);
            inven["effects"] = json!(effects);
            inven["equipment"] = json!(equipment);
        }
    }
    pub(crate) fn export_state(&self) -> Value {
        let mut state = self.state.lock().unwrap();
        let entities: serde_json::Map<String, Value> = state
            .entities
            .iter()
            .map(|(k, e)| (k.to_string(), json!({"data": e.data, "loc": e.loc, "w": e.w})))
            .collect();
        let legacy: serde_json::Map<String, Value> = state
            .legacy
            .iter_mut()
            .map(|(k, v)| (k.to_string(), v.full().clone()))
            .collect();
        let groups: serde_json::Map<String, Value> = state
            .groups
            .iter()
            .map(|(k, ids)| (k.clone(), json!(ids.iter().copied().collect::<Vec<_>>())))
            .collect();
        let party: serde_json::Map<String, Value> = state
            .party
            .iter()
            .map(|(k, v)| (k.to_string(), v.clone()))
            .collect();
        let buffer: serde_json::Map<String, Value> = state
            .buffer
            .iter()
            .map(|(k, v)| (k.to_string(), json!(v)))
            .collect();
        let sizes: serde_json::Map<String, Value> = state
            .sizes
            .iter()
            .map(|(k, v)| (k.to_string(), v.clone()))
            .collect();
        json!({
            "game_id": self.game_id.load(Ordering::Acquire),
            "job": self.job.load(Ordering::Acquire),
            "template_id": self.template_id.load(Ordering::Acquire),
            "alive": self.alive.load(Ordering::Acquire),
            "in_combat": self.in_combat.load(Ordering::Acquire),
            "has_weapon": self.has_weapon.load(Ordering::Acquire),
            "moving": self.moving.load(Ordering::Acquire),
            "aspd_bits": self.aspd_bits.load(Ordering::Acquire),
            "stamina_bits": self.stamina_bits.load(Ordering::Acquire),
            "player": state.player.owned(),
            "loc": {
                "x": state.loc.x, "y": state.loc.y, "z": state.loc.z,
                "w": state.loc.w, "updated": state.loc.updated, "valid": state.loc.valid,
            },
            "effects": state.effects,
            "entities": entities,
            "legacy": legacy,
            "groups": groups,
            "action_positions": state.action_positions.iter().copied().collect::<Vec<_>>(),
            "spawn_positions": state.spawn_positions.iter().copied().collect::<Vec<_>>(),
            "party": party,
            "unset": state.unset,
            "buffer": buffer,
            "sizes": sizes,
        })
    }
    pub(crate) fn import_state(&self, value: &Value) {
        if let Some(v) = value["game_id"].as_u64() { self.game_id.store(v, Ordering::Release); }
        if let Some(v) = value["job"].as_u64() { self.job.store(v as u32, Ordering::Release); }
        if let Some(v) = value["template_id"].as_u64() { self.template_id.store(v as u32, Ordering::Release); }
        if let Some(v) = value["alive"].as_bool() { self.alive.store(v, Ordering::Release); }
        if let Some(v) = value["in_combat"].as_bool() { self.in_combat.store(v, Ordering::Release); }
        if let Some(v) = value["has_weapon"].as_bool() { self.has_weapon.store(v, Ordering::Release); }
        if let Some(v) = value["moving"].as_bool() { self.moving.store(v, Ordering::Release); }
        if let Some(v) = value["aspd_bits"].as_u64() { self.aspd_bits.store(v, Ordering::Release); }
        if let Some(v) = value["stamina_bits"].as_u64() { self.stamina_bits.store(v, Ordering::Release); }
        let mut state = self.state.lock().unwrap();
        if value["player"].is_object() { state.player = value["player"].clone().into(); }
        if value["loc"].is_object() {
            state.loc = PlayerLoc {
                x: n(&value["loc"]["x"]),
                y: n(&value["loc"]["y"]),
                z: n(&value["loc"]["z"]),
                w: n(&value["loc"]["w"]),
                updated: value["loc"]["updated"].as_u64().unwrap_or(0),
                valid: value["loc"]["valid"].as_bool().unwrap_or(true),
            };
        }
        if value["effects"].is_object() { state.effects = value["effects"].clone(); }
        if let Some(map) = value["entities"].as_object() {
            state.entities = map
                .iter()
                .filter_map(|(k, v)| {
                    Some((
                        k.parse::<u64>().ok()?,
                        Entity {
                            data: v["data"].clone(),
                            loc: v["loc"].clone(),
                            w: n(&v["w"]),
                            action: None,
                        },
                    ))
                })
                .collect();
        }
        if let Some(map) = value["legacy"].as_object() {
            state.legacy = map
                .iter()
                .filter_map(|(k, v)| Some((k.parse::<u64>().ok()?, v.clone().into())))
                .collect();
        }
        if let Some(map) = value["groups"].as_object() {
            state.groups = map
                .iter()
                .map(|(k, v)| {
                    let set = v.as_array().into_iter().flatten().filter_map(Value::as_u64).collect();
                    (k.clone(), set)
                })
                .collect();
        }
        if let Some(arr) = value["action_positions"].as_array() {
            state.action_positions = arr.iter().filter_map(Value::as_u64).collect();
        }
        if let Some(arr) = value["spawn_positions"].as_array() {
            state.spawn_positions = arr.iter().filter_map(Value::as_u64).collect();
        }
        if let Some(map) = value["party"].as_object() {
            state.party = map
                .iter()
                .filter_map(|(k, v)| Some((k.parse::<u64>().ok()?, v.clone())))
                .collect();
        }
        if let Some(arr) = value["unset"].as_array() {
            state.unset = arr.clone();
        }
        if let Some(map) = value["buffer"].as_object() {
            state.buffer = map
                .iter()
                .filter_map(|(k, v)| Some((k.parse::<u32>().ok()?, v.as_array()?.clone())))
                .collect();
        }
        if let Some(map) = value["sizes"].as_object() {
            state.sizes = map
                .iter()
                .filter_map(|(k, v)| Some((k.parse::<u32>().ok()?, v.clone())))
                .collect();
        }
    }
}

#[cfg(feature="memory-profile")]
impl crate::memory_profile::Source for Library {
    fn memory_stats(&self)->Value{
        use crate::memory_profile::{ByteEstimate,json_heap,index_storage,hash_storage};
        let state=self.state.lock().unwrap();let mut size=json_heap(&state.player);size.add(json_heap(&state.effects));
        size.add(ByteEstimate::exact(index_storage::<u64,Entity>(state.entities.capacity())+index_storage::<u64,Legacy>(state.legacy.capacity())+index_storage::<u64,Value>(state.party.capacity())));
        for entity in state.entities.values(){size.add(json_heap(&entity.data));size.add(json_heap(&entity.loc));if let Some(action)=&entity.action{size.add(ByteEstimate::exact(action.anim_seq.len()*std::mem::size_of::<(f64,f64)>()));}}
        for entity in state.legacy.values(){size.add(json_heap(&entity.data));if let Some(skill)=&entity.skill{size.add(ByteEstimate::exact(skill.bytes.len()+16));}}
        for value in state.party.values().chain(state.sizes.values()).chain(state.unset.iter()){size.add(json_heap(value));}
        size.add(ByteEstimate::exact(state.unset.capacity()*std::mem::size_of::<Value>()+hash_storage::<String,IndexSet<u64>>(state.groups.capacity())+index_storage::<u32,Vec<Value>>(state.buffer.capacity())));
        for(key,values)in&state.groups{size.add(ByteEstimate::exact(key.capacity()+index_storage::<u64,()>(values.capacity())));}
        for values in state.buffer.values(){size.add(ByteEstimate::exact(values.capacity()*std::mem::size_of::<Value>()));for value in values{size.add(json_heap(value));}}
        json!({"kind":"library_state","entities":state.entities.len(),"legacy":state.legacy.len(),"inventory_buffers":state.buffer.len(),"estimated_heap":size.json(),"shared_client_data_excluded":true})
    }
}
