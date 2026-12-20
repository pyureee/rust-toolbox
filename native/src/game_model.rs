//! Native tera-game-state submodules and their synchronous public events.
use crate::{
    client_data::ClientData,
    ports::Millis,
    runtime::{Owner, Runtime},
};
use anyhow::{Context, Result};
use indexmap::IndexMap;
use serde_json::{json, Map, Value};
use std::{
    collections::{BTreeMap, HashSet},
    sync::{
        atomic::{AtomicBool, AtomicI32, AtomicU64, Ordering},
        Arc, Mutex,
    },
};
use toolbox_core::{Dispatch, FieldValue, HookFilter, HookOptions};
pub type Packet = BTreeMap<String, FieldValue>;
pub fn value(field: &FieldValue) -> Value {
    match field {
        FieldValue::Bool(v) => json!(v),
        FieldValue::Byte(v) => json!(v),
        FieldValue::Int16(v) => json!(v),
        FieldValue::UInt16(v) => json!(v),
        FieldValue::Int32(v) => json!(v),
        FieldValue::UInt32(v) => json!(v),
        FieldValue::Int64(v) => json!(v),
        FieldValue::UInt64(v) => json!(v),
        FieldValue::Float(v) => json!(f64::from(*v)),
        FieldValue::Double(v) | FieldValue::Angle(v) => json!(v),
        FieldValue::String(v) => json!(v),
        FieldValue::Array(v) => Value::Array(v.iter().map(value).collect()),
        FieldValue::Object(v) => Value::Object(packet(v)),
        FieldValue::Vec3(v) | FieldValue::Vec3fa(v) => json!({"x":v.x,"y":v.y,"z":v.z}),
        FieldValue::SkillId(v) | FieldValue::SkillId32(v) => {
            json!({"id":v.id,"type":v.kind,"npc":v.npc,"huntingZoneId":v.hunting_zone_id,"reserved":v.reserved})
        }
        FieldValue::Customize(v) => {
            json!({"unk":v.unk,"skinColor":v.skin_color,"faceStyle":v.face_style,"faceDecal":v.face_decal,"hairStyle":v.hair_style,"hairColor":v.hair_color,"voice":v.voice,"tattoos":v.tattoos})
        }
        FieldValue::Bytes(v) => json!({"type":"Buffer","data":v}),
    }
}
pub fn packet(fields: &Packet) -> Map<String, Value> {
    fields
        .iter()
        .map(|(name, field)| (name.clone(), value(field)))
        .collect()
}

/// Converts a parsed packet to JSON at most once per `(Dispatch::current_packet_epoch, version)`
/// on the current session thread so multiple hooks observing the same packet share one `Arc<Value>`.
pub fn shared_packet(dispatch: &Dispatch, version: u32, fields: &Packet) -> Arc<Value> {
    let epoch = dispatch.current_packet_epoch();
    if epoch == 0 {
        return Arc::new(Value::Object(packet(fields)));
    }
    use std::cell::RefCell;
    thread_local! {
        static CACHE: RefCell<[(u64, u32, Option<Arc<Value>>); 4]> =
            const { RefCell::new([(0, 0, None), (0, 0, None), (0, 0, None), (0, 0, None)]) };
        static NEXT_SLOT: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    }
    CACHE.with(|cache| {
        {
            let slots = cache.borrow();
            for &(cached_epoch, cached_ver, ref val) in slots.iter() {
                if cached_epoch == epoch && cached_ver == version {
                    if let Some(arc) = val {
                        return Arc::clone(arc);
                    }
                }
            }
        }
        let arc = Arc::new(Value::Object(packet(fields)));
        let slot = NEXT_SLOT.with(|next| {
            let i = next.get();
            next.set((i + 1) & 3);
            i
        });
        cache.borrow_mut()[slot] = (epoch, version, Some(Arc::clone(&arc)));
        arc
    })
}
fn options() -> HookOptions {
    HookOptions {
        order: -10000.0,
        filter: HookFilter {
            fake: None,
            incoming: None,
            modified: None,
            silenced: None,
        },
        once: false,
    }
}
fn event(runtime: &Runtime, dispatch: &mut Dispatch, name: &str, args: Value) {
    runtime.clone().emit(dispatch, name, &args);
}
fn register<F>(
    runtime: &mut Runtime,
    owner: &Owner,
    dispatch: &mut Dispatch,
    name: &str,
    version: u32,
    callback: F,
) -> Result<()>
where
    F: Fn(&mut Dispatch, &Value) -> Result<()> + Send + Sync + 'static,
{
    let packet_name = name.to_owned();
    runtime.hook_parsed_readonly(
        owner,
        dispatch,
        name,
        version,
        options(),
        move |dispatch, fields, _, _| {
            let shared = shared_packet(dispatch, version, fields);
            if let Err(error) = callback(dispatch, &shared) {
                if dispatch.hook_errors.len() == 64 {
                    dispatch.hook_errors.remove(0);
                }
                dispatch
                    .hook_errors
                    .push(format!("game state {packet_name}: {error:#}"));
                dispatch.hook_error_seq = dispatch.hook_error_seq.wrapping_add(1);
            }
            None
        },
    )?;
    Ok(())
}
fn register_for_me<F>(
    runtime: &mut Runtime,
    owner: &Owner,
    dispatch: &mut Dispatch,
    name: &str,
    version: u32,
    me: Arc<Me>,
    key: &'static str,
    callback: F,
) -> Result<()>
where
    F: Fn(&mut Dispatch, &Value) -> Result<()> + Send + Sync + 'static,
{
    let packet_name = name.to_owned();
    let me_field = dispatch
        .flat_layout(name, Some(version))?
        .and_then(|l| l.field(key));
    runtime.hook_lazy_readonly(
        owner,
        dispatch,
        name,
        version,
        options(),
        move |dispatch, view, _, _| {
            if let (Some(f), Some(r)) = (me_field, view.flat()) {
                if !r.read_u64(f).is_some_and(|id| me.is(id)) {
                    return None;
                }
            }
            let fields = match view.parsed(dispatch) {
                Ok(fields) => fields,
                Err(error) => {
                    if dispatch.hook_errors.len() == 64 {
                        dispatch.hook_errors.remove(0);
                    }
                    dispatch
                        .hook_errors
                        .push(format!("game state {packet_name}: {error:#}"));
                    dispatch.hook_error_seq = dispatch.hook_error_seq.wrapping_add(1);
                    return None;
                }
            };
            if !fields
                .get(key)
                .and_then(FieldValue::as_u64)
                .is_some_and(|id| me.is(id))
            {
                return None;
            }
            let shared = shared_packet(dispatch, version, fields);
            if let Err(error) = callback(dispatch, &shared) {
                if dispatch.hook_errors.len() == 64 {
                    dispatch.hook_errors.remove(0);
                }
                dispatch
                    .hook_errors
                    .push(format!("game state {packet_name}: {error:#}"));
                dispatch.hook_error_seq = dispatch.hook_error_seq.wrapping_add(1);
            }
            None
        },
    )?;
    Ok(())
}

pub struct Me {
    state: Mutex<Value>,
    game_id: AtomicU64,
    mounted: AtomicBool,
    status_code: AtomicI32,
    pub data: Arc<ClientData>,
    pub server_id: Mutex<Value>,
    runtime: Runtime,
    clock: Millis,
    abnormalities: Mutex<Option<IndexMap<u32, Abnormality>>>,
}
#[derive(Clone)]
pub struct Abnormality {
    pub id: u32,
    pub stacks: u32,
    pub until: i128,
}
impl Me {
    pub fn new(data: Arc<ClientData>, runtime: Runtime, clock: Millis) -> Arc<Self> {
        let me = Arc::new(Self {
            state: Mutex::new(Value::Null),
            game_id: AtomicU64::new(0),
            mounted: AtomicBool::new(false),
            status_code: AtomicI32::new(-1),
            data,
            server_id: Mutex::new(Value::Null),
            runtime,
            clock,
            abnormalities: Mutex::new(None),
        });
        me.reset();
        me
    }
    pub fn snapshot(&self) -> Value {
        self.state.lock().unwrap().clone()
    }
    pub fn is(&self, id: u64) -> bool {
        let own = self.game_id.load(Ordering::Acquire);
        own != 0 && own == id
    }
    #[inline]
    pub fn in_combat(&self) -> bool {
        self.status_code.load(Ordering::Acquire) == 1
    }
    #[inline]
    pub fn on_pegasus(&self) -> bool {
        self.status_code.load(Ordering::Acquire) == 3
    }
    #[inline]
    pub fn mounted(&self) -> bool {
        self.mounted.load(Ordering::Acquire)
    }
    pub fn zone_type(&self) -> Option<String> {
        let zone = self.state.lock().unwrap()["zone"].as_u64()?;
        self.data.get("continents", zone)?.lock().unwrap()["channelType"]
            .as_str()
            .map(str::to_owned)
    }
    pub fn in_open_world(&self) -> bool {
        self.zone_type()
            .is_some_and(|zone| matches!(zone.as_str(), "none" | "field" | "channelingZone"))
    }
    pub fn in_battleground(&self) -> bool {
        self.zone_type().as_deref() == Some("battleField")
    }
    pub fn in_dungeon(&self) -> bool {
        self.zone_type().as_deref() == Some("dungeon")
    }
    pub fn in_civil_unrest(&self) -> bool {
        self.zone_type().as_deref() == Some("citywar")
    }
    pub fn reset(&self) {
        self.game_id.store(0, Ordering::Release);
        self.mounted.store(false, Ordering::Release);
        self.status_code.store(-1, Ordering::Release);
        *self.state.lock().unwrap() = json!({"gameId":null,"templateId":null,"playerId":null,"name":null,"level":null,"class":null,"race":null,"gender":null,"zone":null,"alive":null,"mountId":null,"mountSkill":null,"status":null});
        if let Some(abnormalities) = self.abnormalities.lock().unwrap().as_mut() {
            abnormalities.clear();
        }
    }
    fn change(&self, key: &str, next: Value) -> Option<Value> {
        let mut state = self.state.lock().unwrap();
        if state[key] == next {
            return None;
        }
        let old = state[key].clone();
        state[key] = next;
        Some(old)
    }
    fn emit(&self, dispatch: &mut Dispatch, name: &str, args: Value) {
        event(&self.runtime, dispatch, &format!("game.me.{name}"), args);
    }
    fn template(&self, dispatch: &mut Dispatch, id: Value) -> Result<()> {
        if self.change("templateId", id.clone()).is_some() {
            let data = self
                .data
                .get("users", id.as_u64().context("Invalid template ID")?)
                .context("Unknown user template ID")?;
            let data = data.lock().unwrap();
            let mut state = self.state.lock().unwrap();
            for key in ["class", "race", "gender"] {
                state[key] = data.get(key).cloned().unwrap_or(Value::Null);
            }
            let args = json!([id, state["class"], state["race"], state["gender"]]);
            drop(state);
            drop(data);
            self.emit(dispatch, "change_template", args);
        }
        Ok(())
    }
    fn name(&self, dispatch: &mut Dispatch, name: Value) {
        if let Some(old) = self.change("name", name.clone()) {
            if !old.is_null() {
                self.emit(dispatch, "change_name", json!([name]));
            }
        }
    }
    fn level(&self, dispatch: &mut Dispatch, level: Value) {
        if let Some(old) = self.change("level", level.clone()) {
            if !old.is_null() {
                self.emit(dispatch, "change_level", json!([level]));
            }
        }
    }
    fn alive(&self, dispatch: &mut Dispatch, alive: Value) {
        if let Some(old) = self.change("alive", alive.clone()) {
            if !old.is_null() {
                self.emit(
                    dispatch,
                    if crate::settings::truthy(&alive) {
                        "resurrect"
                    } else {
                        "die"
                    },
                    json!([]),
                );
            }
        }
    }
    fn status(&self, dispatch: &mut Dispatch, status: Value) {
        if let Some(old) = self.change("status", status.clone()) {
            self.status_code.store(
                status.as_i64().and_then(|v| i32::try_from(v).ok()).unwrap_or(-1),
                Ordering::Release,
            );
            match old.as_i64() {
                Some(1) => self.emit(dispatch, "leave_combat", json!([])),
                Some(3) => self.emit(dispatch, "finish_pegasus", json!([])),
                _ => {}
            }
            match status.as_i64() {
                Some(1) => self.emit(dispatch, "enter_combat", json!([])),
                Some(3) => self.emit(dispatch, "start_pegasus", json!([])),
                _ => {}
            }
        }
    }
    fn mount(&self, dispatch: &mut Dispatch, id: Value, skill: Value) {
        let is_mounted = crate::settings::truthy(&id);
        let changed = {
            let mut state = self.state.lock().unwrap();
            let changed = state["mountId"] != id || state["mountSkill"] != skill;
            state["mountId"] = id.clone();
            state["mountSkill"] = skill.clone();
            self.mounted.store(is_mounted, Ordering::Release);
            changed
        };
        if changed {
            self.emit(
                dispatch,
                if is_mounted { "mount" } else { "dismount" },
                if is_mounted {
                    json!([id, skill])
                } else {
                    json!([])
                },
            );
        }
    }
    pub fn install(
        self: &Arc<Self>,
        runtime: &mut Runtime,
        owner: &Owner,
        dispatch: &mut Dispatch,
    ) -> Result<()> {
        let me = self.clone();
        let version = if dispatch.major_patch_version >= 114 {
            15
        } else {
            14
        };
        register(
            runtime,
            owner,
            dispatch,
            "S_LOGIN",
            version,
            move |dispatch, packet| {
                {
                    let mut state = me.state.lock().unwrap();
                    state["gameId"] = packet["gameId"].clone();
                    state["playerId"] = packet["playerId"].clone();
                    me.game_id
                        .store(packet["gameId"].as_u64().unwrap_or(0), Ordering::Release);
                }
                me.template(dispatch, packet["templateId"].clone())?;
                me.name(dispatch, packet["name"].clone());
                me.level(dispatch, packet["level"].clone());
                me.status(dispatch, packet["status"].clone());
                me.alive(dispatch, packet["alive"].clone());
                Ok(())
            },
        )?;
        if dispatch.major_patch_version >= 99 {
            let me = self.clone();
            register_for_me(
                runtime,
                owner,
                dispatch,
                "TTB_S_CHANGE_HERO",
                1,
                self.clone(),
                "gameId",
                move |dispatch, packet| {
                    me.template(dispatch, packet["templateId"].clone())?;
                    Ok(())
                },
            )?;
        }
        let me = self.clone();
        register(
            runtime,
            owner,
            dispatch,
            "S_LOAD_TOPO",
            3,
            move |dispatch, packet| {
                me.mount(dispatch, Value::Null, Value::Null);
                if me.change("zone", packet["zone"].clone()).is_some() {
                    me.emit(
                        dispatch,
                        "change_zone",
                        json!([packet["zone"], packet["quick"]]),
                    );
                }
                Ok(())
            },
        )?;
        for (name, version) in [
            ("S_SPAWN_ME", 3),
            ("S_CREATURE_LIFE", 3),
            ("S_MOUNT_VEHICLE", 2),
            ("S_UNMOUNT_VEHICLE", 2),
            ("S_USER_CHANGE_NAME", 1),
            ("S_USER_LEVELUP", 2),
            (
                "S_USER_STATUS",
                if dispatch.major_patch_version >= 108 {
                    4
                } else {
                    3
                },
            ),
        ] {
            if matches!(name, "S_USER_CHANGE_NAME" | "S_USER_LEVELUP")
                && (dispatch.opcode_for_name(name).is_none()
                    || dispatch
                        .get_compiled_definition(name, Some(version))
                        .is_err())
            {
                continue;
            }
            let me = self.clone();
            if name == "S_SPAWN_ME" {
                register(
                    runtime,
                    owner,
                    dispatch,
                    name,
                    version,
                    move |dispatch, packet| {
                        me.alive(dispatch, packet["alive"].clone());
                        Ok(())
                    },
                )?;
            } else {
                register_for_me(
                    runtime,
                    owner,
                    dispatch,
                    name,
                    version,
                    self.clone(),
                    "gameId",
                    move |dispatch, packet| {
                        match name {
                            "S_CREATURE_LIFE" => me.alive(dispatch, packet["alive"].clone()),
                            "S_MOUNT_VEHICLE" => {
                                me.mount(dispatch, packet["id"].clone(), packet["skill"].clone())
                            }
                            "S_UNMOUNT_VEHICLE" => me.mount(dispatch, Value::Null, Value::Null),
                            "S_USER_CHANGE_NAME" => me.name(dispatch, packet["name"].clone()),
                            "S_USER_LEVELUP" => me.level(dispatch, packet["level"].clone()),
                            "S_USER_STATUS" => me.status(dispatch, packet["status"].clone()),
                            _ => {}
                        }
                        Ok(())
                    },
                )?;
            }
        }
        let me = Arc::downgrade(self);
        runtime.on(owner, "game.leave_game", false, move |_, _, _| {
            if let Some(me) = me.upgrade() {
                me.reset();
            }
            Ok(())
        })?;
        Ok(())
    }
    pub fn initialize_abnormalities(
        self: &Arc<Self>,
        runtime: &mut Runtime,
        owner: &Owner,
        dispatch: &mut Dispatch,
    ) -> Result<()> {
        {
            let mut state = self.abnormalities.lock().unwrap();
            if state.is_some() {
                return Ok(());
            }
            *state = Some(IndexMap::new());
        }
        for (name, version) in [
            (
                "S_ABNORMALITY_BEGIN",
                if dispatch.major_patch_version <= 106 {
                    4
                } else {
                    5
                },
            ),
            ("S_ABNORMALITY_REFRESH", 2),
            ("S_ABNORMALITY_END", 1),
        ] {
            let me = self.clone();
            let layout = dispatch.flat_layout(name, Some(version))?;
            let target_f = layout.as_ref().and_then(|l| l.field("target"));
            let id_f = layout.as_ref().and_then(|l| l.field("id"));
            let dur_f = layout.as_ref().and_then(|l| l.field("duration"));
            let stacks_f = layout.as_ref().and_then(|l| l.field("stacks"));
            let is_end = name == "S_ABNORMALITY_END";
            runtime.hook_lazy_readonly(
                owner,
                dispatch,
                name,
                version,
                options(),
                move |dispatch, view, _, _| {
                    if let (Some(tf), Some(idf), Some(r)) = (target_f, id_f, view.flat()) {
                        if !r.read_u64(tf).is_some_and(|gid| me.is(gid)) {
                            return None;
                        }
                        if let Some(id) = r.read_u32(idf) {
                            let mut abnormalities = me.abnormalities.lock().unwrap();
                            let abnormalities = abnormalities.as_mut().unwrap();
                            if is_end {
                                abnormalities.shift_remove(&id);
                                return None;
                            }
                            if let Some(df) = dur_f {
                                if let Some(dur) = r.read_u64(df) {
                                    let duration = dur as i64 as i128;
                                    let stacks = stacks_f
                                        .and_then(|sf| r.read_u32(sf))
                                        .unwrap_or(0);
                                    abnormalities.insert(
                                        id,
                                        Abnormality {
                                            id,
                                            stacks,
                                            until: i128::from((me.clock)()) + duration,
                                        },
                                    );
                                    return None;
                                }
                            }
                        }
                    }
                    let Ok(fields) = view.parsed(dispatch) else {
                        return None;
                    };
                    if !fields
                        .get("target")
                        .and_then(FieldValue::as_u64)
                        .is_some_and(|gid| me.is(gid))
                    {
                        return None;
                    }
                    let packet = shared_packet(dispatch, version, fields);
                    let Some(id) = packet["id"].as_u64().map(|v| v as u32) else {
                        return None;
                    };
                    let mut abnormalities = me.abnormalities.lock().unwrap();
                    let abnormalities = abnormalities.as_mut().unwrap();
                    if is_end {
                        abnormalities.shift_remove(&id);
                    } else if let Some(duration) = packet["duration"]
                        .as_i64()
                        .map(i128::from)
                        .or_else(|| packet["duration"].as_u64().map(i128::from))
                    {
                        abnormalities.insert(
                            id,
                            Abnormality {
                                id,
                                stacks: packet["stacks"].as_u64().unwrap_or(0) as u32,
                                until: i128::from((me.clock)()) + duration,
                            },
                        );
                    }
                    None
                },
            )?;
        }
        Ok(())
    }
    pub fn abnormality(&self, id: u32) -> Option<(Abnormality, u128)> {
        let abnormality = self
            .abnormalities
            .lock()
            .unwrap()
            .as_ref()?
            .get(&id)?
            .clone();
        let remaining = (abnormality.until - i128::from((self.clock)())).max(0) as u128;
        Some((abnormality, remaining))
    }
    pub fn abnormality_ids(&self) -> Vec<u32> {
        self.abnormalities
            .lock()
            .unwrap()
            .as_ref()
            .map(|items| items.keys().copied().collect())
            .unwrap_or_default()
    }
}

#[derive(Clone)]
pub struct InventoryItem {
    pub fields: Map<String, Value>,
    pub data: Option<crate::client_data::Attributes>,
}
pub type Item = Arc<Mutex<InventoryItem>>;
#[derive(Clone)]
pub struct Pocket {
    pub size: Value,
    pub loot_priority: Value,
    pub slots: BTreeMap<u32, Item>,
}
impl Default for Pocket {
    fn default() -> Self {
        Self {
            size: json!(0),
            loot_priority: Value::Null,
            slots: BTreeMap::new(),
        }
    }
}
#[derive(Default)]
struct InventoryState {
    buffer: Option<Value>,
    dbids: IndexMap<u64, Item>,
    equipment: Pocket,
    pockets: BTreeMap<u32, Pocket>,
    money: Value,
    tcat: Value,
    pocket_count: u32,
    equipment_item_level: Value,
    total_item_level: Value,
}
pub struct Inventory {
    state: Mutex<InventoryState>,
    me: Arc<Me>,
    runtime: Runtime,
}
#[derive(Clone, Copy)]
pub enum Container {
    All,
    Equipment,
    Bag,
    Pocket(u32),
    Pockets,
    BagOrPockets,
}
impl Inventory {
    pub fn new(me: Arc<Me>, runtime: Runtime) -> Arc<Self> {
        Arc::new(Self {
            state: Mutex::new(InventoryState::default()),
            me,
            runtime,
        })
    }
    pub fn reset(&self) {
        *self.state.lock().unwrap() = InventoryState::default();
    }
    pub fn install(
        self: &Arc<Self>,
        runtime: &mut Runtime,
        owner: &Owner,
        dispatch: &mut Dispatch,
    ) -> Result<()> {
        for root in ["game.enter_game", "game.leave_game"] {
            let inv = Arc::downgrade(self);
            runtime.on(owner, root, false, move |_, _, _| {
                if let Some(inv) = inv.upgrade() {
                    inv.reset();
                }
                Ok(())
            })?;
        }
        let inv = self.clone();
        register_for_me(
            runtime,
            owner,
            dispatch,
            "S_INVEN_USERDATA",
            2,
            self.me.clone(),
            "gameId",
            move |_, packet| {
                let mut state = inv.state.lock().unwrap();
                state.equipment_item_level = packet["itemLevel"].clone();
                state.total_item_level = packet["itemLevelInventory"].clone();
                state.tcat = packet["tcat"].clone();
                Ok(())
            },
        )?;
        let inv = self.clone();
        register_for_me(
            runtime,
            owner,
            dispatch,
            "S_ITEMLIST",
            if dispatch.major_patch_version >= 96 {
                4
            } else {
                3
            },
            self.me.clone(),
            "gameId",
            move |dispatch, packet| {
                let update = inv.item_list(packet)?;
                if update {
                    event(&inv.runtime, dispatch, "game.inventory.update", json!([]));
                }
                Ok(())
            },
        )?;
        Ok(())
    }
    fn item_list(&self, packet: &Value) -> Result<bool> {
        let mut state = self.state.lock().unwrap();
        if packet["first"] == true {
            state.buffer = Some(packet.clone());
        } else {
            let buffer = state
                .buffer
                .as_mut()
                .context("Item-list continuation arrived before first packet")?;
            let additions = packet["items"].as_array().context("Invalid item list")?;
            buffer["items"]
                .as_array_mut()
                .context("Invalid buffered items")?
                .extend(additions.iter().cloned());
        }
        if packet["more"] == true {
            return Ok(false);
        }
        let buffer = state.buffer.take().context("Missing inventory batch")?;
        let container = buffer["container"].as_u64().context("Invalid container")?;
        let pocket = buffer["pocket"].as_u64().unwrap_or(0) as u32;
        if matches!(container, 0 | 14) {
            let previous = if container == 14 {
                Some(state.equipment.clone())
            } else {
                state.pockets.get(&pocket).cloned()
            };
            if let Some(previous) = previous {
                for item in previous.slots.values() {
                    if let Some(dbid) = item.lock().unwrap().fields["dbid"].as_u64() {
                        state.dbids.shift_remove(&dbid);
                    }
                }
            }
            let mut next = Pocket {
                size: buffer["size"].clone(),
                loot_priority: buffer["lootPriority"].clone(),
                slots: BTreeMap::new(),
            };
            for fields in buffer["items"].as_array().context("Invalid item records")? {
                let mut fields = fields.as_object().context("Invalid item")?.clone();
                let id = fields["id"].as_u64().context("Invalid item ID")?;
                let slot = fields["slot"].as_u64().context("Invalid item slot")? as u32;
                let dbid = fields["dbid"].as_u64().context("Invalid item DBID")?;
                fields.insert("container".into(), buffer["container"].clone());
                fields.insert("pocket".into(), buffer["pocket"].clone());
                let item = Arc::new(Mutex::new(InventoryItem {
                    fields,
                    data: self.me.data.get("items", id),
                }));
                next.slots.insert(slot, item.clone());
                state.dbids.insert(dbid, item);
            }
            if container == 14 {
                state.equipment = next;
            } else {
                state.money = buffer["money"].clone();
                state.pocket_count = buffer["numPockets"].as_u64().unwrap_or(0) as u32;
                state.pockets.insert(pocket, next);
            }
        }
        Ok(packet["lastInBatch"] == true)
    }
    pub fn items(&self, container: Container) -> Result<Vec<Item>> {
        let state = self.state.lock().unwrap();
        let items = match container {
            Container::All => {
                let mut integers: Vec<_> = state
                    .dbids
                    .iter()
                    .filter(|(id, _)| **id < u64::from(u32::MAX))
                    .collect();
                integers.sort_by_key(|(id, _)| **id);
                integers
                    .into_iter()
                    .chain(
                        state
                            .dbids
                            .iter()
                            .filter(|(id, _)| **id >= u64::from(u32::MAX)),
                    )
                    .map(|(_, item)| item.clone())
                    .collect()
            }
            Container::Equipment => state.equipment.slots.values().cloned().collect(),
            Container::Bag => state
                .pockets
                .get(&0)
                .context("Bag inventory is not loaded")?
                .slots
                .values()
                .cloned()
                .collect(),
            Container::Pocket(pocket) => {
                if pocket >= state.pocket_count {
                    vec![]
                } else {
                    state
                        .pockets
                        .get(&pocket)
                        .context("Pocket inventory is not loaded")?
                        .slots
                        .values()
                        .cloned()
                        .collect()
                }
            }
            Container::Pockets => {
                let mut items = vec![];
                for pocket in 1..state.pocket_count {
                    items.extend(
                        state
                            .pockets
                            .get(&pocket)
                            .context("Pocket inventory is not loaded")?
                            .slots
                            .values()
                            .cloned(),
                    );
                }
                items
            }
            Container::BagOrPockets => {
                let mut items: Vec<_> = state
                    .pockets
                    .get(&0)
                    .context("Bag inventory is not loaded")?
                    .slots
                    .values()
                    .cloned()
                    .collect();
                for pocket in 1..state.pocket_count {
                    items.extend(
                        state
                            .pockets
                            .get(&pocket)
                            .context("Pocket inventory is not loaded")?
                            .slots
                            .values()
                            .cloned(),
                    );
                }
                items
            }
        };
        Ok(items)
    }
    pub fn find_all(&self, container: Container, ids: &[u64]) -> Result<Vec<Item>> {
        Ok(self
            .items(container)?
            .into_iter()
            .filter(|item| {
                item.lock().unwrap().fields["id"]
                    .as_u64()
                    .is_some_and(|id| ids.contains(&id))
            })
            .collect())
    }
    pub fn find(&self, container: Container, ids: &[u64]) -> Result<Option<Item>> {
        if matches!(container, Container::Pockets | Container::BagOrPockets) {
            if matches!(container, Container::BagOrPockets) {
                if let Some(item) = self.find(Container::Bag, ids)? {
                    return Ok(Some(item));
                }
            }
            let count = self.state.lock().unwrap().pocket_count;
            for pocket in 1..count {
                if let Some(item) = self.find(Container::Pocket(pocket), ids)? {
                    return Ok(Some(item));
                }
            }
            return Ok(None);
        }
        Ok(self.find_all(container, ids)?.into_iter().next())
    }
    pub fn bag_or_pocket_items(&self) -> Vec<Item> {
        self.items(Container::All)
            .unwrap_or_default()
            .into_iter()
            .filter(|item| item.lock().unwrap().fields["container"] == 0)
            .collect()
    }
    pub fn total(&self, container: Container, ids: &[u64]) -> Result<u64> {
        Ok(self
            .find_all(container, ids)?
            .iter()
            .map(|item| item.lock().unwrap().fields["amount"].as_u64().unwrap_or(0))
            .sum())
    }
    pub fn metadata(&self) -> Value {
        let state = self.state.lock().unwrap();
        json!({"money":state.money,"tcat":state.tcat,"pocketCount":state.pocket_count,"equipmentItemLevel":state.equipment_item_level,"totalItemLevel":state.total_item_level})
    }
    pub(crate) fn free_inventory_slots(&self) -> Option<u64> {
        let state = self.state.lock().unwrap();
        state.pockets.get(&0)?;
        Some(state.pockets.values().map(|pocket| {
            pocket.size.as_u64().unwrap_or(0).saturating_sub(pocket.slots.len() as u64)
        }).sum())
    }
    pub(crate) fn item_by_dbid(&self, dbid: u64) -> Option<Item> {
        self.state.lock().unwrap().dbids.get(&dbid).cloned()
    }
    pub fn weapon_equipped(&self) -> bool {
        self.state.lock().unwrap().equipment.slots.contains_key(&1)
    }
    pub fn equipment_crystals(&self) -> Vec<Value> {
        self.state
            .lock()
            .unwrap()
            .equipment
            .slots
            .values()
            .flat_map(|item| {
                item.lock()
                    .unwrap()
                    .fields
                    .get("crystals")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default()
                    .into_iter()
                    .filter(|id| *id != 0)
            })
            .collect()
    }
    pub fn equipment_passivities(&self) -> Vec<Value> {
        let mut result = vec![];
        for item in self.state.lock().unwrap().equipment.slots.values() {
            let item = item.lock().unwrap();
            let sets = item.fields.get("passivitySets").and_then(Value::as_array);
            let index = item
                .fields
                .get("passivitySet")
                .and_then(Value::as_u64)
                .unwrap_or(0) as usize;
            if let Some(set) = sets.and_then(|sets| sets.get(index)) {
                if let Some(passivities) = set["passivities"].as_array() {
                    result.extend(passivities.iter().filter(|id| **id != 0).cloned());
                }
            }
            if let Some(merged) = item
                .fields
                .get("mergedPassivities")
                .and_then(Value::as_array)
            {
                result.extend(merged.iter().cloned());
            }
        }
        result
    }
}

pub struct Party {
    members: Mutex<Vec<Value>>,
    me: Arc<Me>,
    runtime: Runtime,
}
impl Party {
    fn new(me: Arc<Me>, runtime: Runtime) -> Arc<Self> {
        Arc::new(Self {
            members: Mutex::new(vec![]),
            me,
            runtime,
        })
    }
    pub fn reset(&self) {
        self.members.lock().unwrap().clear();
    }
    pub fn members(&self) -> Vec<Value> {
        self.members.lock().unwrap().clone()
    }
    pub fn is_member(&self, id: u64) -> bool {
        self.members
            .lock()
            .unwrap()
            .iter()
            .any(|member| member["gameId"] == id)
    }
    pub fn member(&self, id: u64) -> Option<Value> {
        self.members
            .lock()
            .unwrap()
            .iter()
            .find(|member| member["gameId"] == id)
            .cloned()
    }
    pub fn in_party(&self) -> bool {
        !self.members.lock().unwrap().is_empty()
    }
    fn emit_list(&self, dispatch: &mut Dispatch) {
        event(
            &self.runtime,
            dispatch,
            "game.party.list",
            json!([self.members()]),
        );
    }
    fn install(
        self: &Arc<Self>,
        runtime: &mut Runtime,
        owner: &Owner,
        dispatch: &mut Dispatch,
    ) -> Result<()> {
        for root in ["game.enter_game", "game.leave_game"] {
            let party = Arc::downgrade(self);
            runtime.on(owner, root, false, move |_, _, _| {
                if let Some(party) = party.upgrade() {
                    party.reset();
                }
                Ok(())
            })?;
        }
        let party = self.clone();
        register(
            runtime,
            owner,
            dispatch,
            "S_PARTY_MEMBER_LIST",
            if dispatch.major_patch_version >= 106 {
                9
            } else {
                7
            },
            move |dispatch, packet| {
                let mut members = vec![];
                for member in packet["members"]
                    .as_array()
                    .context("Invalid party members")?
                {
                    // Preserve the installed source's packet-level gameId test.
                    if !packet["gameId"].as_u64().is_some_and(|id| party.me.is(id)) {
                        members.push(json!({"gameId":member["gameId"],"playerId":member["playerId"],"serverId":member["serverId"],"name":member["name"],"class":member["class"]}));
                    }
                }
                *party.members.lock().unwrap() = members;
                party.emit_list(dispatch);
                Ok(())
            },
        )?;
        for (name, version, signal) in [
            ("S_LEAVE_PARTY_MEMBER", 2, "member_leave"),
            ("S_BAN_PARTY_MEMBER", 1, "member_kick"),
        ] {
            let party = self.clone();
            register(
                runtime,
                owner,
                dispatch,
                name,
                version,
                move |dispatch, packet| {
                    let output = {
                        let mut members = party.members.lock().unwrap();
                        let class = members
                            .iter()
                            .filter(|member| {
                                member["serverId"] == packet["serverId"]
                                    && member["playerId"] == packet["playerId"]
                            })
                            .last()
                            .map(|member| member["class"].clone())
                            .unwrap_or(json!(-1));
                        members.retain(|member| {
                            member["serverId"] != packet["serverId"]
                                || member["playerId"] != packet["playerId"]
                        });
                        json!({"class":class,"playerId":packet["playerId"],"serverId":packet["serverId"],"name":packet["name"]})
                    };
                    event(
                        &party.runtime,
                        dispatch,
                        &format!("game.party.{signal}"),
                        json!([output]),
                    );
                    party.emit_list(dispatch);
                    Ok(())
                },
            )?;
        }
        let party = self.clone();
        runtime.hook_event(
            owner,
            dispatch,
            "S_LEAVE_PARTY",
            options(),
            move |dispatch, _| {
                party.reset();
                event(&party.runtime, dispatch, "game.party.leave", json!([]));
                None
            },
        )?;
        let party = self.clone();
        register(
            runtime,
            owner,
            dispatch,
            "S_SPAWN_USER",
            if dispatch.major_patch_version >= 101 {
                17
            } else {
                15
            },
            move |dispatch, packet| {
                let fixed = {
                    let mut members = party.members.lock().unwrap();
                    let mut fixed = false;
                    for member in members.iter_mut() {
                        if member["serverId"] == packet["serverId"]
                            && member["playerId"] == packet["playerId"]
                            && member["gameId"] != packet["gameId"]
                        {
                            member["gameId"] = packet["gameId"].clone();
                            fixed = true;
                        }
                    }
                    fixed
                };
                if fixed {
                    party.emit_list(dispatch);
                }
                Ok(())
            },
        )?;
        Ok(())
    }
}
pub struct Glyphs {
    known: Mutex<BTreeMap<u32, bool>>,
    runtime: Runtime,
}
impl Glyphs {
    fn new(runtime: Runtime) -> Arc<Self> {
        Arc::new(Self {
            known: Mutex::new(BTreeMap::new()),
            runtime,
        })
    }
    pub fn reset(&self) {
        self.known.lock().unwrap().clear();
    }
    pub fn enabled(&self) -> Vec<String> {
        self.known
            .lock()
            .unwrap()
            .iter()
            .filter(|(_, enabled)| **enabled)
            .map(|(id, _)| id.to_string())
            .collect()
    }
    pub fn is_known(&self, id: u32) -> bool {
        self.known.lock().unwrap().contains_key(&id)
    }
    pub fn is_enabled(&self, id: u32) -> bool {
        self.known
            .lock()
            .unwrap()
            .get(&id)
            .copied()
            .unwrap_or(false)
    }
    pub fn known(&self) -> BTreeMap<u32, bool> {
        self.known.lock().unwrap().clone()
    }
    fn install(
        self: &Arc<Self>,
        runtime: &mut Runtime,
        owner: &Owner,
        dispatch: &mut Dispatch,
    ) -> Result<()> {
        for root in ["game.enter_game", "game.leave_game"] {
            let glyphs = Arc::downgrade(self);
            runtime.on(owner, root, false, move |_, _, _| {
                if let Some(glyphs) = glyphs.upgrade() {
                    glyphs.reset();
                }
                Ok(())
            })?;
        }
        for name in ["S_CREST_INFO", "S_CREST_APPLY"] {
            let glyphs = self.clone();
            register(
                runtime,
                owner,
                dispatch,
                name,
                2,
                move |dispatch, packet| {
                    {
                        let mut known = glyphs.known.lock().unwrap();
                        if name == "S_CREST_INFO" {
                            known.clear();
                            for glyph in
                                packet["crests"].as_array().context("Invalid crest list")?
                            {
                                known.insert(
                                    glyph["id"].as_u64().context("Invalid glyph ID")? as u32,
                                    glyph["enable"] == true,
                                );
                            }
                        } else {
                            known.insert(
                                packet["id"].as_u64().context("Invalid glyph ID")? as u32,
                                packet["enable"] == true,
                            );
                        }
                    }
                    event(&glyphs.runtime, dispatch, "game.glyphs.change", json!([]));
                    Ok(())
                },
            )?;
        }
        Ok(())
    }
}
pub struct Talents {
    perks: Mutex<BTreeMap<u32, u32>>,
    runtime: Runtime,
}
impl Talents {
    fn new(runtime: Runtime) -> Arc<Self> {
        Arc::new(Self {
            perks: Mutex::new(BTreeMap::new()),
            runtime,
        })
    }
    pub fn reset(&self) {
        self.perks.lock().unwrap().clear();
    }
    pub fn level(&self, id: u32) -> u32 {
        self.perks.lock().unwrap().get(&id).copied().unwrap_or(0)
    }
    pub fn has(&self, id: u32) -> bool {
        self.perks.lock().unwrap().contains_key(&id)
    }
    pub fn perks(&self) -> BTreeMap<u32, u32> {
        self.perks.lock().unwrap().clone()
    }
    fn install(
        self: &Arc<Self>,
        runtime: &mut Runtime,
        owner: &Owner,
        dispatch: &mut Dispatch,
    ) -> Result<()> {
        for root in ["game.enter_game", "game.leave_game"] {
            let talents = Arc::downgrade(self);
            runtime.on(owner, root, false, move |_, _, _| {
                if let Some(talents) = talents.upgrade() {
                    talents.reset();
                }
                Ok(())
            })?;
        }
        let mut hooks = vec![
            (
                "S_LOAD_EP_INFO",
                if dispatch.major_patch_version >= 105 {
                    3
                } else {
                    1
                },
                "init",
            ),
            ("S_LEARN_EP_PERK", 1, "learn"),
            ("S_RESET_EP_PERK", 1, "reset"),
        ];
        if dispatch.major_patch_version >= 96 {
            hooks.push(("TTB_S_LOAD_EP_PAGE", 1, "change_preset"));
        }
        for (name, version, signal) in hooks {
            let talents = self.clone();
            register(
                runtime,
                owner,
                dispatch,
                name,
                version,
                move |dispatch, packet| {
                    if matches!(name, "S_LEARN_EP_PERK" | "S_RESET_EP_PERK")
                        && packet["success"] != true
                    {
                        return Ok(());
                    }
                    {
                        let mut perks = talents.perks.lock().unwrap();
                        perks.clear();
                        if name != "S_RESET_EP_PERK" {
                            for perk in packet["perks"].as_array().context("Invalid talent list")? {
                                perks.insert(
                                    perk["id"].as_u64().context("Invalid talent ID")? as u32,
                                    perk["level"].as_u64().context("Invalid talent level")? as u32,
                                );
                            }
                        }
                    }
                    event(
                        &talents.runtime,
                        dispatch,
                        "game.talents.change_perks",
                        json!([signal]),
                    );
                    Ok(())
                },
            )?;
        }
        Ok(())
    }
}
pub struct Contract {
    state: Mutex<(Value, Value)>,
    runtime: Runtime,
}
impl Contract {
    fn new(runtime: Runtime) -> Arc<Self> {
        Arc::new(Self {
            state: Mutex::new((Value::Null, Value::Null)),
            runtime,
        })
    }
    pub fn reset(&self) {
        *self.state.lock().unwrap() = (Value::Null, Value::Null);
    }
    pub fn active(&self) -> bool {
        crate::settings::truthy(&self.state.lock().unwrap().0)
    }
    pub fn snapshot(&self) -> (Value, Value) {
        self.state.lock().unwrap().clone()
    }
    fn install(
        self: &Arc<Self>,
        runtime: &mut Runtime,
        owner: &Owner,
        dispatch: &mut Dispatch,
    ) -> Result<()> {
        for root in [
            "game.enter_game",
            "game.leave_game",
            "game.enter_loading_screen",
            "game.me.die",
            "game.me.resurrect",
        ] {
            let contract = Arc::downgrade(self);
            runtime.on(owner, root, false, move |_, _, _| {
                if let Some(contract) = contract.upgrade() {
                    contract.reset();
                }
                Ok(())
            })?;
        }
        let contract = self.clone();
        register(
            runtime,
            owner,
            dispatch,
            "S_REQUEST_CONTRACT",
            if dispatch.major_patch_version >= 108 {
                2
            } else {
                1
            },
            move |dispatch, packet| {
                *contract.state.lock().unwrap() = (packet["id"].clone(), packet["type"].clone());
                event(
                    &contract.runtime,
                    dispatch,
                    "game.contract.begin",
                    json!([packet["type"], packet["id"]]),
                );
                Ok(())
            },
        )?;
        for (name, signal) in [
            ("S_ACCEPT_CONTRACT", "accept"),
            ("S_REJECT_CONTRACT", "reject"),
            ("S_CANCEL_CONTRACT", "cancel"),
        ] {
            let contract = self.clone();
            runtime.hook_event(owner, dispatch, name, options(), move |dispatch, _| {
                contract.reset();
                event(
                    &contract.runtime,
                    dispatch,
                    "game.contract.end",
                    json!([signal]),
                );
                None
            })?;
        }
        Ok(())
    }
}

pub struct Model {
    pub me: Arc<Me>,
    pub inventory: Arc<Inventory>,
    pub party: Arc<Party>,
    pub glyphs: Arc<Glyphs>,
    pub talents: Arc<Talents>,
    pub contract: Arc<Contract>,
    initialized: Mutex<HashSet<String>>,
    runtime: Runtime,
    owner: Owner,
}
impl Model {
    pub fn install(
        data: Arc<ClientData>,
        runtime: &mut Runtime,
        owner: &Owner,
        dispatch: &mut Dispatch,
        clock: Millis,
    ) -> Result<Arc<Self>> {
        let me = Me::new(data, runtime.clone(), clock);
        let model = Arc::new(Self {
            me: me.clone(),
            inventory: Inventory::new(me.clone(), runtime.clone()),
            party: Party::new(me, runtime.clone()),
            glyphs: Glyphs::new(runtime.clone()),
            talents: Talents::new(runtime.clone()),
            contract: Contract::new(runtime.clone()),
            initialized: Mutex::new(HashSet::new()),
            runtime: runtime.clone(),
            owner: owner.clone(),
        });
        model.initialize(dispatch, "me")?;
        #[cfg(feature="memory-profile")]
        crate::memory_profile::register(&model);
        Ok(model)
    }
    pub fn initialize(&self, dispatch: &mut Dispatch, feature: &str) -> Result<()> {
        {
            let initialized = self.initialized.lock().unwrap();
            if initialized.contains(feature) {
                return Ok(());
            }
        }
        let mut runtime = self.runtime.clone();
        match feature {
            "me" => self.me.install(&mut runtime, &self.owner, dispatch)?,
            "me.abnormalities" => {
                self.initialize(dispatch, "me")?;
                self.me
                    .initialize_abnormalities(&mut runtime, &self.owner, dispatch)?;
            }
            "inventory" => self
                .inventory
                .install(&mut runtime, &self.owner, dispatch)?,
            "party" => self.party.install(&mut runtime, &self.owner, dispatch)?,
            "glyphs" => self.glyphs.install(&mut runtime, &self.owner, dispatch)?,
            "talents" => self.talents.install(&mut runtime, &self.owner, dispatch)?,
            "contract" => self.contract.install(&mut runtime, &self.owner, dispatch)?,
            _ => anyhow::bail!("Invalid game-state feature {feature}"),
        }
        self.initialized.lock().unwrap().insert(feature.into());
        Ok(())
    }
    pub fn reset(&self) {
        self.me.reset();
        self.inventory.reset();
        self.party.reset();
        self.glyphs.reset();
        self.talents.reset();
        self.contract.reset();
    }
}

#[cfg(feature="memory-profile")]
impl crate::memory_profile::Source for Model {
    fn memory_stats(&self)->Value {
        use crate::memory_profile::{ByteEstimate,json_heap,json_map_heap,tree_storage,index_storage};
        let mut size=json_heap(&self.me.state.lock().unwrap());size.add(json_heap(&self.me.server_id.lock().unwrap()));
        let party=self.party.members.lock().unwrap();size.add(ByteEstimate::exact(party.capacity()*std::mem::size_of::<Value>()));for value in party.iter(){size.add(json_heap(value));}drop(party);
        let inventory=self.inventory.state.lock().unwrap();let mut seen=HashSet::new();let mut items=0;
        for item in inventory.dbids.values().chain(inventory.equipment.slots.values()).chain(inventory.pockets.values().flat_map(|pocket|pocket.slots.values())) {
            if !seen.insert(Arc::as_ptr(item) as usize){continue;}items+=1;
            let item=item.lock().unwrap();size.add(json_map_heap(&item.fields));size.add(ByteEstimate::exact(16+std::mem::size_of::<Mutex<InventoryItem>>()));
        }
        size.add(ByteEstimate::exact(index_storage::<u64,Item>(inventory.dbids.capacity())));size.add(tree_storage::<u32,Pocket>(inventory.pockets.len()));size.add(tree_storage::<u32,Item>(inventory.equipment.slots.len()));
        for pocket in inventory.pockets.values(){size.add(tree_storage::<u32,Item>(pocket.slots.len()));size.add(json_heap(&pocket.size));size.add(json_heap(&pocket.loot_priority));}
        if let Some(value)=&inventory.buffer{size.add(json_heap(value));}
        for value in [&inventory.money,&inventory.tcat,&inventory.equipment_item_level,&inventory.total_item_level]{size.add(json_heap(value));}
        let contract=self.contract.state.lock().unwrap();size.add(json_heap(&contract.0));size.add(json_heap(&contract.1));
        size.add(tree_storage::<u32,bool>(self.glyphs.known.lock().unwrap().len()));size.add(tree_storage::<u32,u32>(self.talents.perks.lock().unwrap().len()));
        json!({"kind":"game_model","inventory_items":items,"pockets":inventory.pockets.len(),"estimated_heap":size.json(),"shared_client_data_excluded":true,"shared_inventory_items_deduplicated":true})
    }
}
