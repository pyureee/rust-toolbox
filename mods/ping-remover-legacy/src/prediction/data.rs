//! Client-wide PR datacenter cache, with sequential and generation-owned queries.
use crate::{
    library_query::{self, Batch},
    query::{streamed_parser, Broker, RawParser, StreamReply, StreamTicket, Ticket},
    runtime::Owner,
};
use anyhow::{Context, Result};
use serde_json::{json, Value};
use std::{
    collections::{HashMap, VecDeque},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
};

#[derive(Clone, Copy, Debug)]
pub struct PrNpcInfo {
    pub backstab: bool,
    pub lockon: bool,
    pub radius: f64,
}
impl PrNpcInfo {
    fn to_json(self) -> Value {
        json!({
            "backstab": self.backstab,
            "lockon": self.lockon,
            "radius": self.radius,
        })
    }
}

enum Storage {
    Mutable(Value),
    Frozen(crate::compact_attributes::FrozenDocument),
}
struct Mutable<'a>(std::sync::MutexGuard<'a, Storage>);
impl std::ops::Deref for Mutable<'_> {
    type Target = Value;
    fn deref(&self) -> &Value {
        match &*self.0 {
            Storage::Mutable(value) => value,
            _ => panic!("PR ingestion attempted to mutate frozen records"),
        }
    }
}
impl std::ops::DerefMut for Mutable<'_> {
    fn deref_mut(&mut self) -> &mut Value {
        match &mut *self.0 {
            Storage::Mutable(value) => value,
            _ => panic!("PR ingestion attempted to mutate frozen records"),
        }
    }
}
struct ArchivedAbnormals {
    archive: crate::compact_attributes::Archive,
    hot: indexmap::IndexMap<u32, Arc<Value>>,
}
impl ArchivedAbnormals {
    fn new(archive: crate::compact_attributes::Archive) -> Self {
        Self {
            archive,
            hot: indexmap::IndexMap::new(),
        }
    }
    fn get_shared(&mut self, id: u32) -> Option<Arc<Value>> {
        if let Some(value) = self.hot.get(&id) {
            return Some(Arc::clone(value));
        }
        let value = self.archive.get_value(u64::from(id))?;
        let arc = Arc::new(value);
        if self.hot.len() >= 128 {
            self.hot.shift_remove_index(0);
        }
        self.hot.insert(id, Arc::clone(&arc));
        Some(arc)
    }
}

struct CompactNpcs {
    keys: Box<[(u32, u32)]>,
    radii: Box<[f64]>,
    flags: Box<[u8]>,
}
impl CompactNpcs {
    fn from_entries(mut entries: Vec<((u32, u32), PrNpcInfo)>) -> Self {
        entries.sort_by_key(|&(k, _)| k);
        let mut keys = Vec::with_capacity(entries.len());
        let mut radii = Vec::with_capacity(entries.len());
        let mut flags = Vec::with_capacity(entries.len());
        for (k, info) in entries {
            let f = u8::from(info.backstab) | (u8::from(info.lockon) << 1);
            if keys.last() == Some(&k) {
                *radii.last_mut().unwrap() = info.radius;
                *flags.last_mut().unwrap() = f;
            } else {
                keys.push(k);
                radii.push(info.radius);
                flags.push(f);
            }
        }
        Self {
            keys: keys.into_boxed_slice(),
            radii: radii.into_boxed_slice(),
            flags: flags.into_boxed_slice(),
        }
    }
    fn info_at(&self, idx: usize) -> PrNpcInfo {
        let f = self.flags[idx];
        PrNpcInfo {
            backstab: (f & 1) != 0,
            lockon: (f & 2) != 0,
            radius: self.radii[idx],
        }
    }
    fn get(&self, zone: u32, template: u32) -> Option<PrNpcInfo> {
        let idx = self.keys.binary_search(&(zone, template)).ok()?;
        Some(self.info_at(idx))
    }
    fn zone_entries(&self, zone: u32) -> impl Iterator<Item = (u32, PrNpcInfo)> + '_ {
        let start = self.keys.partition_point(|&(z, _)| z < zone);
        let mut end = start;
        while end < self.keys.len() && self.keys[end].0 == zone {
            end += 1;
        }
        (start..end).map(move |i| (self.keys[i].1, self.info_at(i)))
    }
    fn iter(&self) -> impl Iterator<Item = ((u32, u32), PrNpcInfo)> + '_ {
        (0..self.keys.len()).map(|i| (self.keys[i], self.info_at(i)))
    }
}

pub struct Records {
    info: Mutex<Storage>,
    abnormals: Mutex<Option<ArchivedAbnormals>>,
    npcs: Mutex<Option<CompactNpcs>>,
    error: Mutex<Option<String>>,
    gunner_passivities: Mutex<Option<HashMap<u32, Arc<Value>>>>,
    gunner_crystals: Mutex<Option<HashMap<u32, Box<[u32]>>>>,
    gunner_items: Mutex<Option<HashMap<u32, Box<[u32]>>>>,
    gunner_loaded: AtomicBool,
}
impl Records {
    #[cfg(test)]
    pub fn from_profile_fixture(value: Value) -> Arc<Self> {
        Arc::new(Self {
            info: Mutex::new(Storage::Mutable(value)),
            abnormals: Mutex::new(None),
            npcs: Mutex::new(None),
            error: Mutex::new(None),
            gunner_passivities: Mutex::new(None),
            gunner_crystals: Mutex::new(None),
            gunner_items: Mutex::new(None),
            gunner_loaded: AtomicBool::new(false),
        })
    }
    fn mutable(&self) -> Mutable<'_> {
        Mutable(self.info.lock().unwrap())
    }
    pub fn freeze(&self) -> Result<()> {
        let mut storage = self.info.lock().unwrap();
        if let Storage::Mutable(value) = &mut *storage {
            anyhow::ensure!(
                value["loaded"] == true,
                "PR records cannot freeze before ingestion completes"
            );
            let frozen = crate::compact_attributes::FrozenDocument::new(std::mem::take(value));
            *storage = Storage::Frozen(frozen);
        }
        Ok(())
    }
    pub fn frozen(&self) -> bool {
        matches!(&*self.info.lock().unwrap(), Storage::Frozen(_))
    }
    pub fn snapshot(&self) -> Value {
        let mut out = match &*self.info.lock().unwrap() {
            Storage::Mutable(value) => value.clone(),
            Storage::Frozen(value) => value.snapshot(),
        };
        if let Some(abnormals) = &*self.abnormals.lock().unwrap() {
            if let Some(target) = out.get_mut("abnormality").and_then(Value::as_object_mut) {
                for (id, value) in abnormals.archive.all_entries() {
                    target.insert(id.to_string(), value);
                }
            }
        }
        if let Some(npcs) = &*self.npcs.lock().unwrap() {
            let mut by_zone: HashMap<u32, serde_json::Map<String, Value>> = HashMap::new();
            for ((zone, npc_id), info) in npcs.iter() {
                by_zone
                    .entry(zone)
                    .or_default()
                    .insert(npc_id.to_string(), info.to_json());
            }
            if let Some(target) = out.get_mut("npcData").and_then(Value::as_object_mut) {
                for (zone, entries) in by_zone {
                    let zone_key = zone.to_string();
                    if let Some(existing) = target.get_mut(&zone_key).and_then(Value::as_object_mut)
                    {
                        for (k, v) in entries {
                            existing.insert(k, v);
                        }
                    } else {
                        target.insert(zone_key, Value::Object(entries));
                    }
                }
            }
        }
        out
    }
    pub fn abnormal_shared(&self, id: u32) -> Option<Arc<Value>> {
        if let Some(abnormals) = &mut *self.abnormals.lock().unwrap() {
            if let Some(value) = abnormals.get_shared(id) {
                return Some(value);
            }
        }
        let mut buf = [0u8; 12];
        let mut n = id;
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
        let key = std::str::from_utf8(&buf[i..]).unwrap();
        match &mut *self.info.lock().unwrap() {
            Storage::Mutable(value) => value
                .get("abnormality")
                .and_then(|value| value.get(key))
                .cloned()
                .map(Arc::new),
            Storage::Frozen(value) => value.get_shared("abnormality", key),
        }
    }
    pub fn get_shared(&self, table: &str, key: &str) -> Option<Arc<Value>> {
        if table == "abnormality" {
            if let Some(id) = key.parse::<u32>().ok().filter(|n| n.to_string() == key) {
                if let Some(abnormals) = &mut *self.abnormals.lock().unwrap() {
                    if let Some(value) = abnormals.get_shared(id) {
                        return Some(value);
                    }
                }
            }
        } else if table == "npcData" {
            if let Ok(zone) = key.parse::<u32>() {
                if let Some(npcs) = &*self.npcs.lock().unwrap() {
                    let mut out = serde_json::Map::new();
                    for (npc_id, info) in npcs.zone_entries(zone) {
                        out.insert(npc_id.to_string(), info.to_json());
                    }
                    if !out.is_empty() {
                        return Some(Arc::new(Value::Object(out)));
                    }
                }
            }
        }
        match &mut *self.info.lock().unwrap() {
            Storage::Mutable(value) => value
                .get(table)
                .and_then(|value| value.get(key))
                .cloned()
                .map(Arc::new),
            Storage::Frozen(value) => value.get_shared(table, key),
        }
    }
    pub fn get(&self, table: &str, key: &str) -> Option<Value> {
        self.get_shared(table, key).map(|arc| (*arc).clone())
    }
    pub fn npc_info(&self, zone: u32, template: u32) -> Option<PrNpcInfo> {
        if let Some(npcs) = &*self.npcs.lock().unwrap() {
            if let Some(info) = npcs.get(zone, template) {
                return Some(info);
            }
        }
        let zone_val = self.get_shared("npcData", &zone.to_string())?;
        let npc = zone_val.get(&template.to_string())?;
        let backstab = crate::settings::truthy(&npc["backstab"]);
        let lockon = crate::settings::truthy(&npc["lockon"]);
        let radius = npc
            .get("radius")
            .filter(|v| crate::settings::truthy(v))
            .map(crate::js_number::number)
            .unwrap_or(75.0);
        Some(PrNpcInfo {
            backstab,
            lockon,
            radius,
        })
    }
    pub fn loaded(&self) -> bool {
        match &*self.info.lock().unwrap() {
            Storage::Mutable(value) => value["loaded"] == true,
            Storage::Frozen(value) => value.loaded(),
        }
    }
    pub fn gunner_data_loaded(&self) -> bool {
        self.gunner_loaded.load(Ordering::Acquire)
    }
    pub fn passivity_shared(&self, id: u32) -> Option<Arc<Value>> {
        if let Some(map) = &*self.gunner_passivities.lock().unwrap() {
            if let Some(val) = map.get(&id) {
                return Some(val.clone());
            }
        }
        self.get_shared("passivity", &id.to_string())
    }
    pub fn crystal_passivities(&self, id: u32) -> Vec<u32> {
        if let Some(map) = &*self.gunner_crystals.lock().unwrap() {
            if let Some(list) = map.get(&id) {
                return list.to_vec();
            }
        }
        self.get_shared("crystalInfo", &id.to_string())
            .and_then(|v| {
                v.as_array().map(|arr| {
                    arr.iter()
                        .filter_map(|x| {
                            x.as_u64()
                                .map(|n| n as u32)
                                .or_else(|| x.as_str().and_then(|s| s.parse().ok()))
                        })
                        .collect()
                })
            })
            .unwrap_or_default()
    }
    pub fn item_passivities(&self, id: u32) -> Vec<u32> {
        if let Some(map) = &*self.gunner_items.lock().unwrap() {
            if let Some(list) = map.get(&id) {
                return list.to_vec();
            }
        }
        self.get_shared("itemInfo", &id.to_string())
            .and_then(|v| {
                v.as_array().map(|arr| {
                    arr.iter()
                        .filter_map(|x| {
                            x.as_u64()
                                .map(|n| n as u32)
                                .or_else(|| x.as_str().and_then(|s| s.parse().ok()))
                        })
                        .collect()
                })
            })
            .unwrap_or_default()
    }
    pub fn error(&self) -> Option<String> {
        self.error.lock().unwrap().clone()
    }
    pub fn categories(&self, zone: u32) -> Option<Value> {
        let info = self.info.lock().unwrap();
        let Storage::Mutable(info) = &*info else {
            if let Storage::Frozen(value) = &*info {
                return value.categories(zone);
            }
            unreachable!()
        };
        info["continentChannelType"][zone.to_string()]
            .as_str()
            .and_then(|channel| info["skillConfigInfo"].get(channel))
            .cloned()
    }
    pub fn is_knockdown(&self, job: u32, skill: u32) -> bool {
        let info = self.info.lock().unwrap();
        let Storage::Mutable(info) = &*info else {
            if let Storage::Frozen(value) = &*info {
                return value.is_knockdown(job, skill);
            }
            unreachable!()
        };
        let target_u64 = u64::from(skill);
        let target_f64 = f64::from(skill);
        info["knockdownInfo"][job.to_string()]
            .as_array()
            .is_some_and(|ids| {
                ids.iter().any(|value| {
                    value.as_u64() == Some(target_u64) || value.as_f64() == Some(target_f64)
                })
            })
    }
}
enum Phase {
    Users,
    Config,
    Disable,
    Abnormal,
    Npc,
    Hotkeys,
    Done,
}
enum BatchOutput {
    Json(Vec<Value>),
    Streamed(Vec<Box<dyn std::any::Any + Send>>),
}
struct StreamBatch {
    broker: Arc<Broker>,
    client: u64,
    owner: Owner,
    pending: Option<StreamTicket>,
    remaining: VecDeque<(String, Vec<Value>)>,
    make_parser: Box<dyn Fn() -> RawParser + Send + Sync>,
    json_values: Vec<Value>,
    streamed: Vec<Box<dyn std::any::Any + Send>>,
    finished: bool,
}
impl StreamBatch {
    fn new(
        broker: Arc<Broker>,
        client: u64,
        owner: Owner,
        queries: Vec<(String, Vec<Value>)>,
        make_parser: impl Fn() -> RawParser + Send + Sync + 'static,
    ) -> Result<Self> {
        let mut batch = Self {
            broker,
            client,
            owner,
            pending: None,
            remaining: queries.into(),
            make_parser: Box::new(make_parser),
            json_values: Vec::new(),
            streamed: Vec::new(),
            finished: false,
        };
        batch.start()?;
        Ok(batch)
    }
    fn start(&mut self) -> Result<()> {
        if let Some((path, args)) = self.remaining.pop_front() {
            let parser = (self.make_parser)();
            self.pending = Some(self.broker.request_streamed(
                self.client,
                &self.owner,
                crate::query::Request {
                    query: path,
                    arguments: json!(args),
                    find_all: true,
                    children: true,
                    attribute_filter: Value::Null,
                },
                30_000,
                parser,
            )?);
        }
        Ok(())
    }
    fn poll(&mut self) -> Option<Result<BatchOutput>> {
        if self.finished {
            return None;
        }
        loop {
            let Some(ticket) = self.pending.as_ref() else {
                self.finished = true;
                return Some(Ok(if !self.streamed.is_empty() && self.json_values.is_empty() {
                    BatchOutput::Streamed(std::mem::take(&mut self.streamed))
                } else {
                    BatchOutput::Json(std::mem::take(&mut self.json_values))
                }));
            };
            let result = ticket.poll_stream()?;
            self.pending = None;
            match result {
                Ok(StreamReply::Json(Value::Array(values))) => {
                    self.json_values.extend(values);
                }
                Ok(StreamReply::Json(value)) => self.json_values.push(value),
                Ok(StreamReply::Streamed(payload)) => self.streamed.push(payload),
                Err(error) => {
                    self.finished = true;
                    return Some(Err(anyhow::anyhow!(error)));
                }
            }
            if let Err(error) = self.start() {
                self.finished = true;
                return Some(Err(error));
            }
        }
    }
}
enum Pending {
    One(Ticket),
    Many(Batch),
    Streamed(StreamBatch),
}
pub struct Loader {
    pub records: Arc<Records>,
    broker: Arc<Broker>,
    client: u64,
    owner: Owner,
    phase: Phase,
    pending: Option<Pending>,
    disabled: VecDeque<Value>,
    current: Option<Value>,
    abnormal_pool: Option<Arc<crate::compact_attributes::Pool>>,
}
impl Loader {
    pub fn start(broker: Arc<Broker>, client: u64, owner: Owner) -> Result<Self> {
        let records = Arc::new(Records {
            info: Mutex::new(Storage::Mutable(
                json!({"userData":{},"continentChannelType":{},"skillConfigInfo":{},"abnormality":{},"passivity":{},"ccInfo":{},"npcData":{},"knockdownInfo":{},"loaded":false}),
            )),
            abnormals: Mutex::new(None),
            npcs: Mutex::new(None),
            error: Mutex::new(None),
            gunner_passivities: Mutex::new(None),
            gunner_crystals: Mutex::new(None),
            gunner_items: Mutex::new(None),
            gunner_loaded: AtomicBool::new(false),
        });
        let pending = library_query::query_f(
            &broker,
            client,
            &owner,
            "/UserData/",
            true,
            true,
            Value::Null,
        )?;
        Ok(Self {
            records,
            broker,
            client,
            owner,
            phase: Phase::Users,
            pending: Some(Pending::One(pending)),
            disabled: VecDeque::new(),
            current: None,
            abnormal_pool: None,
        })
    }
    fn query_f(&mut self, path: &str) -> Result<()> {
        self.pending = Some(Pending::One(library_query::query_f(
            &self.broker,
            self.client,
            &self.owner,
            path,
            true,
            true,
            Value::Null,
        )?));
        Ok(())
    }
    fn many(&mut self, queries: Vec<(String, Vec<Value>)>) -> Result<()> {
        self.pending = Some(Pending::Many(Batch::new(
            self.broker.clone(),
            self.client,
            self.owner.clone(),
            queries,
        )?));
        Ok(())
    }
    fn split_streamed(
        &mut self,
        path: &str,
        threshold: u32,
        make_parser: impl Fn() -> RawParser + Send + Sync + 'static,
    ) -> Result<()> {
        self.pending = Some(Pending::Streamed(StreamBatch::new(
            self.broker.clone(),
            self.client,
            self.owner.clone(),
            vec![
                (format!("{path}>=?"), vec![json!(threshold)]),
                (format!("{path}<?"), vec![json!(threshold)]),
            ],
            make_parser,
        )?));
        Ok(())
    }
    pub fn poll(&mut self) -> Result<bool> {
        if self.records.error().is_some() {
            return Ok(false);
        }
        let result = self.advance();
        if let Err(error) = &result {
            *self.records.error.lock().unwrap() = Some(format!("{error:#}"));
            self.pending = None;
        }
        result
    }
    fn advance(&mut self) -> Result<bool> {
        loop {
            let Some(pending) = self.pending.as_mut() else {
                return Ok(self.records.loaded());
            };
            let mut streamed_chunks: Option<Vec<Box<dyn std::any::Any + Send>>> = None;
            let data = match pending {
                Pending::One(ticket) => {
                    let Some(result) = ticket.poll() else {
                        return Ok(false);
                    };
                    result.map_err(anyhow::Error::msg)?
                }
                Pending::Many(batch) => {
                    let Some(result) = batch.poll() else {
                        return Ok(false);
                    };
                    Value::Array(result?)
                }
                Pending::Streamed(batch) => {
                    let Some(result) = batch.poll() else {
                        return Ok(false);
                    };
                    match result? {
                        BatchOutput::Json(values) => Value::Array(values),
                        BatchOutput::Streamed(chunks) => {
                            streamed_chunks = Some(chunks);
                            Value::Null
                        }
                    }
                }
            };
            self.pending = None;
            match self.phase {
                Phase::Users => {
                    let data = library_query::concat(data)?;
                    let mut info = self.records.mutable();
                    for node in array(&data["children"])? {
                        let mut attrs = node["attributes"].clone();
                        if attrs["race"] == "popori" && attrs["gender"] == "female" {
                            attrs["race"] = json!("elin");
                        }
                        let class = attrs["class"]
                            .as_str()
                            .context("Missing PR user class")?
                            .to_owned();
                        attrs["name"] = json!(class);
                        if let Some(name) = class_name(&class) {
                            attrs["class"] = json!(name);
                        } else {
                            attrs.as_object_mut().unwrap().remove("class");
                        }
                        let key = key(&attrs["id"]);
                        info["userData"][key] = attrs;
                    }
                    drop(info);
                    self.phase = Phase::Config;
                    self.query_f("/WorldData/SkillConfig/")?;
                }
                Phase::Config => {
                    let data = library_query::concat(data)?;
                    self.disabled = array(&data["children"])?
                        .iter()
                        .filter(|node| {
                            node["name"]
                                .as_str()
                                .is_some_and(|name| name.starts_with("DisableIn"))
                        })
                        .cloned()
                        .collect();
                    self.next_disabled()?;
                }
                Phase::Disable => {
                    let entry = self
                        .current
                        .take()
                        .context("Missing disable-category entry")?;
                    let channel = entry["name"]
                        .as_str()
                        .unwrap()
                        .replacen("DisableIn", "", 1)
                        .to_lowercase();
                    let mut info = self.records.mutable();
                    for node in array(&data)? {
                        info["continentChannelType"][key(&node["attributes"]["id"])] =
                            json!(channel);
                    }
                    if !crate::settings::truthy(&info["skillConfigInfo"][&channel]) {
                        info["skillConfigInfo"][&channel] = json!([]);
                    }
                    info["skillConfigInfo"][&channel]
                        .as_array_mut()
                        .context("Invalid category cache")?
                        .push(entry["attributes"]["id"].clone());
                    drop(info);
                    self.next_disabled()?;
                }
                Phase::Abnormal => {
                    let mut info = self.records.mutable();
                    if let Some(chunks) = streamed_chunks {
                        let pool = self
                            .abnormal_pool
                            .take()
                            .context("Missing PR abnormality streaming pool")?;
                        let mut all_rows: Vec<(u32, crate::compact_attributes::Cell)> = Vec::new();
                        for chunk in chunks {
                            let (rows, cc) = *chunk
                                .downcast::<(
                                    Vec<(u32, crate::compact_attributes::Cell)>,
                                    Vec<(String, Value)>,
                                )>()
                                .map_err(|_| anyhow::anyhow!("Unexpected PR abnormality payload"))?;
                            all_rows.extend(rows);
                            for (id, entry) in cc {
                                info["ccInfo"][id] = entry;
                            }
                        }
                        let (archive, fallback) = pool.archive_packed_rows(all_rows)?;
                        if !archive.is_empty() {
                            *self.records.abnormals.lock().unwrap() =
                                Some(ArchivedAbnormals::new(archive));
                        }
                        for (k, v) in fallback {
                            info["abnormality"][k] = v;
                        }
                        // Drop the temporary abnormality arena immediately so its memory is
                        // freed before Phase::Npc allocates.
                        drop(pool);
                    } else {
                        self.abnormal_pool = None;
                        ingest_flat(&mut info, "abnormality", data, "bySkillCategory")?;
                        let nodes: Vec<_> = info["abnormality"]
                            .as_object()
                            .unwrap()
                            .values()
                            .filter(|node| {
                                node["AbnormalityEffect"].as_array().is_some_and(|effects| {
                                    effects.iter().any(|effect| effect["type"] == 211)
                                })
                            })
                            .cloned()
                            .collect();
                        for node in nodes {
                            for effect in node["AbnormalityEffect"].as_array().into_iter().flatten()
                            {
                                if effect["type"] == 211
                                    && ![10152220, 10152221, 905649]
                                        .contains(&super::host::id(&node["id"]))
                                {
                                    info["ccInfo"][key(&node["id"])] = json!({"dur":json_number(crate::js_number::number(&node["time"])),"categories":node["bySkillCategory"],"type":"stunned"});
                                }
                            }
                        }
                    }
                    drop(info);
                    self.phase = Phase::Npc;
                    self.split_streamed("/NpcData@huntingZoneId", 780, || {
                        streamed_parser(|raw| {
                            parse_pr_npc_reply(raw)
                                .map(|zones| Box::new(zones) as Box<dyn std::any::Any + Send>)
                                .map_err(|e| e.to_string())
                        })
                    })?;
                }
                Phase::Npc => {
                    let mut info = self.records.mutable();
                    if let Some(chunks) = streamed_chunks {
                        let mut compact_npcs: Vec<((u32, u32), PrNpcInfo)> = Vec::new();
                        for chunk in chunks {
                            let zones = *chunk
                                .downcast::<Vec<(String, Vec<(String, bool, bool, f64)>)>>()
                                .map_err(|_| anyhow::anyhow!("Unexpected PR NPC payload"))?;
                            for (zone, npcs) in zones {
                                let zone_u32 = zone.parse::<u32>().ok().filter(|v| v.to_string() == zone);
                                for (npc_id, backstab, lockon, radius) in npcs {
                                    let npc_u32 = npc_id
                                        .parse::<u32>()
                                        .ok()
                                        .filter(|v| v.to_string() == npc_id);
                                    if let (Some(z), Some(id)) = (zone_u32, npc_u32) {
                                        compact_npcs.push((
                                            (z, id),
                                            PrNpcInfo {
                                                backstab,
                                                lockon,
                                                radius,
                                            },
                                        ));
                                    } else {
                                        if info["npcData"].get(&zone).is_none() {
                                            info["npcData"][&zone] = json!({});
                                        }
                                        info["npcData"][&zone][npc_id] = json!({
                                            "backstab": backstab,
                                            "lockon": lockon,
                                            "radius": radius,
                                        });
                                    }
                                }
                            }
                        }
                        if !compact_npcs.is_empty() {
                            *self.records.npcs.lock().unwrap() =
                                Some(CompactNpcs::from_entries(compact_npcs));
                        }
                    } else {
                        for node in array(&data)? {
                            let zone = key(&node["attributes"]["huntingZoneId"]);
                            for npc in array(&node["children"])? {
                                if info["npcData"].get(&zone).is_none() {
                                    info["npcData"][&zone] = json!({});
                                }
                                let attrs = &npc["attributes"];
                                let fallback = |name: &str, default: f64| {
                                    if crate::settings::truthy(&attrs[name]) {
                                        crate::js_number::number(&attrs[name])
                                    } else {
                                        default
                                    }
                                };
                                let size = match attrs["size"].as_str() {
                                    Some("medium") => 0.25,
                                    Some("small") => 0.125,
                                    _ => 1.0,
                                };
                                let radius =
                                    fallback("resourceSize", 100.0) / fallback("scale", 1.0) * size;
                                info["npcData"][&zone][key(&attrs["id"])] = json!({"backstab":!crate::settings::truthy(&attrs["cannotPassThrough"]),"lockon":!["isObjectNpc","villager","isServant"].iter().any(|name|crate::settings::truthy(&attrs[*name])),"radius":if radius.is_nan(){f64::NAN}else{radius.max(75.0)}});
                            }
                        }
                    }
                    let mut classes = indexmap::IndexSet::new();
                    let mut users: Vec<_> = info["userData"].as_object().unwrap().iter().collect();
                    users.sort_by_key(|(key, _)| key.parse::<u64>().unwrap_or(u64::MAX));
                    for (_, user) in users {
                        classes.insert(
                            user["name"]
                                .as_str()
                                .context("Missing hotkey class")?
                                .to_lowercase(),
                        );
                    }
                    drop(info);
                    self.phase = Phase::Hotkeys;
                    self.many(
                        classes
                            .into_iter()
                            .map(|class| {
                                ("/SkillHotKeyData/HotKey@class=?".into(), vec![json!(class)])
                            })
                            .collect(),
                    )?;
                }
                Phase::Hotkeys => {
                    let mut info = self.records.mutable();
                    for node in array(&data)? {
                        let class = node["attributes"]["class"]
                            .as_str()
                            .context("Missing hotkey class")?
                            .to_lowercase();
                        let reactions: Vec<_> = array(&node["children"])?
                            .iter()
                            .filter(|child| child["name"] == "Reaction")
                            .map(|child| {
                                json_number(crate::js_number::number(&child["attributes"]["id"]))
                            })
                            .collect();
                        let jobs: Vec<_> = info["userData"]
                            .as_object()
                            .unwrap()
                            .iter()
                            .filter(|(_, user)| {
                                user["name"]
                                    .as_str()
                                    .is_some_and(|name| name.to_lowercase() == class)
                            })
                            .map(|(template, _)| {
                                ((template.parse::<i64>().unwrap_or(10101) - 10101) % 100)
                                    .to_string()
                            })
                            .collect();
                        for job in jobs {
                            info["knockdownInfo"][job] = json!(reactions);
                        }
                    }
                    info["loaded"] = json!(true);
                    drop(info);
                    self.records.freeze()?;
                    compact_heap();
                    self.phase = Phase::Done;
                    return Ok(true);
                }
                Phase::Done => return Ok(true),
            }
        }
    }
    fn next_disabled(&mut self) -> Result<()> {
        if let Some(entry) = self.disabled.pop_front() {
            let channel = entry["name"]
                .as_str()
                .unwrap()
                .replacen("DisableIn", "", 1)
                .to_lowercase();
            self.current = Some(entry);
            self.phase = Phase::Disable;
            self.pending = Some(Pending::One(library_query::query(
                &self.broker,
                self.client,
                &self.owner,
                "/ContinentData/Continent@channelType=?/",
                vec![json!(channel)],
            )?));
        } else {
            self.phase = Phase::Abnormal;
            let pool = crate::compact_attributes::Pool::new();
            self.abnormal_pool = Some(pool.clone());
            self.split_streamed("/Abnormality/Abnormal@id", 100000, move || {
                let pool = pool.clone();
                streamed_parser(move |raw| {
                    crate::compact_attributes::streaming::parse_pr_abnormals_reply(
                        raw,
                        &pool,
                        "bySkillCategory",
                        crate::js_number::number_string,
                        crate::js_number::number,
                    )
                    .map(|chunk| Box::new(chunk) as Box<dyn std::any::Any + Send>)
                    .map_err(|e| e.to_string())
                })
            })?;
        }
        Ok(())
    }
    /// The source exposes this loader but does not call it during initial load.
    pub fn passivity_queries(&self) -> Result<Batch> {
        Batch::new(
            self.broker.clone(),
            self.client,
            self.owner.clone(),
            vec![
                ("/Passivity/Passive@id>=?".into(), vec![json!(100000)]),
                ("/Passivity/Passive@id<?".into(), vec![json!(100000)]),
            ],
        )
    }
    pub fn ingest_passivities(&self, nodes: Value) -> Result<()> {
        let mut storage = self.records.info.lock().unwrap();
        match &mut *storage {
            Storage::Mutable(info) => ingest_flat(info, "passivity", nodes, "conditionCategory"),
            Storage::Frozen(info) => {
                let mut temporary = Value::Object(serde_json::Map::from_iter([(
                    "passivity".into(),
                    info.table("passivity").unwrap_or_else(|| json!({})),
                )]));
                let result = ingest_flat(&mut temporary, "passivity", nodes, "conditionCategory");
                info.replace_table("passivity", temporary["passivity"].take());
                result
            }
        }
    }
}
fn array(value: &Value) -> Result<&Vec<Value>> {
    value.as_array().context("Invalid PR client-data result")
}
fn key(value: &Value) -> String {
    value
        .as_str()
        .map(str::to_owned)
        .unwrap_or_else(|| value.to_string())
}
fn ingest_flat(info: &mut Value, table: &str, nodes: Value, category: &str) -> Result<()> {
    let Value::Array(nodes) = nodes else {
        anyhow::bail!("Invalid PR client-data result");
    };
    for mut node in nodes {
        let mut attrs = node
            .get_mut("attributes")
            .map(Value::take)
            .unwrap_or(Value::Null);
        let Value::Array(children) = node
            .get_mut("children")
            .map(Value::take)
            .unwrap_or(Value::Null)
        else {
            anyhow::bail!("Invalid PR client-data result");
        };
        for mut child in children {
            let name_value = child
                .get_mut("name")
                .map(Value::take)
                .unwrap_or(Value::Null);
            let name = name_value.as_str().context("Missing PR data node name")?;
            if !crate::settings::truthy(&attrs[name]) {
                attrs[name] = json!([]);
            }
            attrs[name]
                .as_array_mut()
                .context("Invalid PR nested data")?
                .push(
                    child
                        .get_mut("attributes")
                        .map(Value::take)
                        .unwrap_or(Value::Null),
                );
        }
        let values: Vec<_> = attrs[category]
            .as_str()
            .unwrap_or("")
            .split(',')
            .filter(|part| !part.is_empty())
            .map(|part| json_number(crate::js_number::number_string(part)))
            .collect();
        attrs[category] = Value::Array(values);
        let id = key(&attrs["id"]);
        info[table][id] = attrs;
    }
    Ok(())
}

enum GunnerPhase {
    Passivity,
    Customizing,
    Crystals,
    Items,
    Done,
}

/// Lazy datacenter loader used strictly when Gunner (`job == 9`) is active.
/// Fetches passivities, crystal passivity links, and gear `linkPassivityId`
/// without altering `Loader::start`'s initial query sequence or frozen tables.
pub struct GunnerDataLoader {
    records: Arc<Records>,
    broker: Arc<Broker>,
    client: u64,
    owner: Owner,
    phase: GunnerPhase,
    pending_one: Option<Ticket>,
    pending_many: Option<Batch>,
    item_tickets: VecDeque<(String, Vec<Value>)>,
    item_rows: Vec<Value>,
    passivity_links: HashMap<u32, Box<[u32]>>,
}

impl GunnerDataLoader {
    pub fn start(
        records: Arc<Records>,
        broker: Arc<Broker>,
        client: u64,
        owner: Owner,
    ) -> Result<Self> {
        let batch = Batch::new(
            broker.clone(),
            client,
            owner.clone(),
            vec![
                ("/Passivity/Passive@id>=?".into(), vec![json!(100000)]),
                ("/Passivity/Passive@id<?".into(), vec![json!(100000)]),
            ],
        )?;
        Ok(Self {
            records,
            broker,
            client,
            owner,
            phase: GunnerPhase::Passivity,
            pending_one: None,
            pending_many: Some(batch),
            item_tickets: VecDeque::new(),
            item_rows: Vec::new(),
            passivity_links: HashMap::new(),
        })
    }

    fn start_next_item_query(&mut self) -> Result<()> {
        if let Some((path, args)) = self.item_tickets.pop_front() {
            self.pending_one = Some(self.broker.request(
                self.client,
                &self.owner,
                crate::query::Request {
                    query: path,
                    arguments: json!(args),
                    find_all: true,
                    children: false,
                    attribute_filter: json!(["id", "linkPassivityId"]),
                },
                30_000,
            )?);
        }
        Ok(())
    }

    pub fn poll(&mut self) -> Result<bool> {
        loop {
            match self.phase {
                GunnerPhase::Done => return Ok(true),
                GunnerPhase::Passivity => {
                    let Some(batch) = self.pending_many.as_mut() else {
                        self.phase = GunnerPhase::Done;
                        return Ok(true);
                    };
                    let Some(result) = batch.poll() else {
                        return Ok(false);
                    };
                    self.pending_many = None;
                    let nodes = result?;
                    let mut map = HashMap::with_capacity(nodes.len());
                    for mut node in nodes {
                        let mut attrs = node
                            .get_mut("attributes")
                            .map(Value::take)
                            .unwrap_or(Value::Null);
                        if let Some(Value::Array(children)) = node.get_mut("children").map(Value::take) {
                            for mut child in children {
                                if let Some(name) = child
                                    .get("name")
                                    .and_then(Value::as_str)
                                    .map(str::to_owned)
                                {
                                    if !crate::settings::truthy(&attrs[&name]) {
                                        attrs[&name] = json!([]);
                                    }
                                    if let Some(arr) = attrs[&name].as_array_mut() {
                                        arr.push(
                                            child
                                                .get_mut("attributes")
                                                .map(Value::take)
                                                .unwrap_or(Value::Null),
                                        );
                                    }
                                }
                            }
                        }
                        let cats: Vec<_> = attrs["conditionCategory"]
                            .as_str()
                            .unwrap_or("")
                            .split(',')
                            .filter(|part| !part.is_empty())
                            .map(|part| json_number(crate::js_number::number_string(part)))
                            .collect();
                        attrs["conditionCategory"] = Value::Array(cats);
                        if let Some(pid) = attrs["id"]
                            .as_u64()
                            .map(|v| v as u32)
                            .or_else(|| attrs["id"].as_str().and_then(|s| s.parse().ok()))
                        {
                            map.insert(pid, Arc::new(attrs));
                        }
                    }
                    *self.records.gunner_passivities.lock().unwrap() = Some(map);
                    self.phase = GunnerPhase::Customizing;
                    self.pending_one = Some(library_query::query(
                        &self.broker,
                        self.client,
                        &self.owner,
                        "/CustomizingItems",
                        vec![],
                    )?);
                }
                GunnerPhase::Customizing => {
                    let Some(ticket) = self.pending_one.as_ref() else {
                        self.phase = GunnerPhase::Done;
                        return Ok(true);
                    };
                    let Some(result) = ticket.poll() else {
                        return Ok(false);
                    };
                    self.pending_one = None;
                    let data = result.map_err(anyhow::Error::msg)?;
                    self.passivity_links.clear();
                    for item in data["children"].as_array().into_iter().flatten() {
                        let attrs = &item["attributes"];
                        let Some(cid) = attrs["id"]
                            .as_u64()
                            .map(|v| v as u32)
                            .or_else(|| attrs["id"].as_str().and_then(|s| s.parse().ok()))
                        else {
                            continue;
                        };
                        let links: Box<[u32]> = attrs["passivityLink"]
                            .as_str()
                            .unwrap_or("")
                            .split(';')
                            .filter(|s| !s.is_empty())
                            .filter_map(|s| s.trim().parse::<u32>().ok())
                            .collect();
                        if !links.is_empty() {
                            self.passivity_links.insert(cid, links);
                        }
                    }
                    self.phase = GunnerPhase::Crystals;
                    self.pending_many = Some(Batch::new(
                        self.broker.clone(),
                        self.client,
                        self.owner.clone(),
                        vec![
                            (
                                "/ItemData/Item@category=?".into(),
                                vec![json!("customize_weapon")],
                            ),
                            (
                                "/ItemData/Item@category=?".into(),
                                vec![json!("customize_armor")],
                            ),
                        ],
                    )?);
                }
                GunnerPhase::Crystals => {
                    let Some(batch) = self.pending_many.as_mut() else {
                        self.phase = GunnerPhase::Done;
                        return Ok(true);
                    };
                    let Some(result) = batch.poll() else {
                        return Ok(false);
                    };
                    self.pending_many = None;
                    let items = result?;
                    let mut crystals = HashMap::new();
                    for item in items {
                        let attrs = &item["attributes"];
                        let Some(item_id) = attrs["id"]
                            .as_u64()
                            .map(|v| v as u32)
                            .or_else(|| attrs["id"].as_str().and_then(|s| s.parse().ok()))
                        else {
                            continue;
                        };
                        let Some(link_id) = attrs["linkCustomizingId"]
                            .as_u64()
                            .map(|v| v as u32)
                            .or_else(|| {
                                attrs["linkCustomizingId"]
                                    .as_str()
                                    .and_then(|s| s.parse().ok())
                            })
                        else {
                            continue;
                        };
                        if let Some(passivities) = self.passivity_links.get(&link_id) {
                            crystals.insert(item_id, passivities.clone());
                        }
                    }
                    self.passivity_links.clear();
                    *self.records.gunner_crystals.lock().unwrap() = Some(crystals);
                    self.phase = GunnerPhase::Items;
                    self.item_tickets = VecDeque::from([
                        ("/ItemData/Item@id>=?".into(), vec![json!(100000)]),
                        ("/ItemData/Item@id<?".into(), vec![json!(100000)]),
                    ]);
                    self.item_rows.clear();
                    self.start_next_item_query()?;
                }
                GunnerPhase::Items => {
                    let Some(ticket) = self.pending_one.as_ref() else {
                        let mut item_map = HashMap::new();
                        for item in std::mem::take(&mut self.item_rows) {
                            let attrs = &item["attributes"];
                            let Some(item_id) = attrs["id"]
                                .as_u64()
                                .map(|v| v as u32)
                                .or_else(|| attrs["id"].as_str().and_then(|s| s.parse().ok()))
                            else {
                                continue;
                            };
                            let passivities: Box<[u32]> = attrs["linkPassivityId"]
                                .as_str()
                                .unwrap_or("")
                                .split(';')
                                .filter(|s| !s.is_empty())
                                .filter_map(|s| s.trim().parse::<u32>().ok())
                                .collect();
                            if !passivities.is_empty() {
                                item_map.insert(item_id, passivities);
                            }
                        }
                        *self.records.gunner_items.lock().unwrap() = Some(item_map);
                        self.records.gunner_loaded.store(true, Ordering::Release);
                        self.phase = GunnerPhase::Done;
                        return Ok(true);
                    };
                    let Some(result) = ticket.poll() else {
                        return Ok(false);
                    };
                    self.pending_one = None;
                    match result.map_err(anyhow::Error::msg)? {
                        Value::Array(rows) => self.item_rows.extend(rows),
                        other => self.item_rows.push(other),
                    }
                    self.start_next_item_query()?;
                }
            }
        }
    }
}
fn compact_heap() {
    #[cfg(windows)]
    unsafe {
        let heap = windows_sys::Win32::System::Memory::GetProcessHeap();
        if !heap.is_null() {
            windows_sys::Win32::System::Memory::HeapCompact(heap, 0);
        }
    }
}

fn json_number(value: f64) -> Value {
    if value.is_finite() && value.fract() == 0.0 {
        if (0.0..9_007_199_254_740_992.0).contains(&value) {
            return json!(value as u64);
        }
        if (-9_007_199_254_740_992.0..0.0).contains(&value) {
            return json!(value as i64);
        }
    }
    json!(value)
}
#[cfg(test)]
mod streaming_tests {
    use super::*;

    fn normalize(v: Value) -> Value {
        match v {
            Value::Number(n) => n
                .as_f64()
                .filter(|v| v.fract() == 0.0)
                .map(|v| json!(v as i64))
                .unwrap_or(Value::Number(n)),
            Value::Array(v) => Value::Array(v.into_iter().map(normalize).collect()),
            Value::Object(v) => {
                Value::Object(v.into_iter().map(|(k, v)| (k, normalize(v))).collect())
            }
            v => v,
        }
    }

    #[test]
    fn raw_streamed_pr_ingestion_matches_reference_snapshot() {
        use toolbox_native::{
            plugins::host::Queries,
            query::Broker as NativeBroker,
            runtime::{Runtime, Scope},
        };
        let Some(reference) =
            crate::test_env::docs_json("native-prediction-data-reference.json")
        else {
            return;
        };
        let answers = reference["answers"].clone();
        let slot: Arc<Mutex<Option<std::sync::Weak<NativeBroker>>>> = Arc::new(Mutex::new(None));
        let reply = slot.clone();
        let native_broker = NativeBroker::new(
            Arc::new(move |client, _, payload| {
                let mut answer = answers[payload["query"].as_str().unwrap()].clone();
                if !answer.is_array() {
                    answer = answer[payload["arguments"][0].as_str().unwrap()].clone();
                }
                let raw = serde_json::value::to_raw_value(
                    &json!({"id":payload["id"],"success":true,"data":answer}),
                )?;
                reply
                    .lock()
                    .unwrap()
                    .as_ref()
                    .unwrap()
                    .upgrade()
                    .unwrap()
                    .receive_raw(client, &raw)?;
                Ok(())
            }),
            Arc::new(|| 0),
        );
        *slot.lock().unwrap() = Some(Arc::downgrade(&native_broker));
        let broker: Arc<Broker> = Arc::new(Queries(native_broker.clone()));
        let mut runtime = Runtime::default();
        let owner = runtime.load("prediction-data-raw", Scope::Client(1)).unwrap();
        let mut loader = Loader::start(broker, 1, owner).unwrap();
        assert!(loader.poll().unwrap());
        assert_eq!(normalize(loader.records.snapshot()), reference["initial"]);
        loader.records.freeze().unwrap();
        assert_eq!(normalize(loader.records.snapshot()), reference["initial"]);
        assert!(loader.records.is_knockdown(0, 40100));
        assert!(loader.records.is_knockdown(11, 40200));
        assert!(!loader.records.is_knockdown(0, 40200));
        assert_eq!(native_broker.pending(), 0);
    }
}

fn class_name(class: &str) -> Option<&'static str> {
    Some(match class {
        "warrior" => "Warrior",
        "lancer" => "Lancer",
        "slayer" => "Slayer",
        "berserker" => "Berserker",
        "sorcerer" => "Sorcerer",
        "archer" => "Archer",
        "priest" => "Priest",
        "elementalist" => "Mystic",
        "soulless" => "Reaper",
        "engineer" => "Gunner",
        "fighter" => "Brawler",
        "assassin" => "Ninja",
        "glaiver" => "Valkyrie",
        _ => return None,
    })
}

/// Stream `/NpcData@huntingZoneId...` replies directly from `&RawValue`, keeping
/// only the 8 attributes PR uses and skipping the ~42 unused fields without allocation.
fn parse_pr_npc_reply(
    data: &serde_json::value::RawValue,
) -> serde_json::Result<Vec<(String, Vec<(String, bool, bool, f64)>)>> {
    use serde::de::{DeserializeSeed, Deserializer, IgnoredAny, MapAccess, SeqAccess, Visitor};

    struct NpcAttrsSeed;
    impl<'de> DeserializeSeed<'de> for NpcAttrsSeed {
        type Value = (String, bool, bool, f64);
        fn deserialize<D: Deserializer<'de>>(self, de: D) -> Result<Self::Value, D::Error> {
            de.deserialize_map(self)
        }
    }
    impl<'de> Visitor<'de> for NpcAttrsSeed {
        type Value = (String, bool, bool, f64);
        fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
            f.write_str("an NPC attributes object")
        }
        fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
            let mut id = Value::Null;
            let mut size_val = Value::Null;
            let mut resource_size = Value::Null;
            let mut scale = Value::Null;
            let mut cannot_pass = Value::Null;
            let mut is_obj = Value::Null;
            let mut villager = Value::Null;
            let mut is_servant = Value::Null;
            while let Some(k) = map.next_key::<std::borrow::Cow<'de, str>>()? {
                match k.as_ref() {
                    "id" => id = map.next_value()?,
                    "size" => size_val = map.next_value()?,
                    "resourceSize" => resource_size = map.next_value()?,
                    "scale" => scale = map.next_value()?,
                    "cannotPassThrough" => cannot_pass = map.next_value()?,
                    "isObjectNpc" => is_obj = map.next_value()?,
                    "villager" => villager = map.next_value()?,
                    "isServant" => is_servant = map.next_value()?,
                    _ => {
                        let _ = map.next_value::<IgnoredAny>()?;
                    }
                }
            }
            let fallback = |val: &Value, default: f64| {
                if crate::settings::truthy(val) {
                    crate::js_number::number(val)
                } else {
                    default
                }
            };
            let size = match size_val.as_str() {
                Some("medium") => 0.25,
                Some("small") => 0.125,
                _ => 1.0,
            };
            let radius = fallback(&resource_size, 100.0) / fallback(&scale, 1.0) * size;
            let radius = if radius.is_nan() {
                f64::NAN
            } else {
                radius.max(75.0)
            };
            let backstab = !crate::settings::truthy(&cannot_pass);
            let lockon = !crate::settings::truthy(&is_obj)
                && !crate::settings::truthy(&villager)
                && !crate::settings::truthy(&is_servant);
            Ok((key(&id), backstab, lockon, radius))
        }
    }

    struct NpcChildSeed;
    impl<'de> DeserializeSeed<'de> for NpcChildSeed {
        type Value = (String, bool, bool, f64);
        fn deserialize<D: Deserializer<'de>>(self, de: D) -> Result<Self::Value, D::Error> {
            de.deserialize_map(self)
        }
    }
    impl<'de> Visitor<'de> for NpcChildSeed {
        type Value = (String, bool, bool, f64);
        fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
            f.write_str("an NPC child object")
        }
        fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
            let mut attrs = None;
            while let Some(k) = map.next_key::<std::borrow::Cow<'de, str>>()? {
                if k == "attributes" {
                    attrs = Some(map.next_value_seed(NpcAttrsSeed)?);
                } else {
                    let _ = map.next_value::<IgnoredAny>()?;
                }
            }
            Ok(attrs.unwrap_or_else(|| ("null".into(), true, true, 100.0)))
        }
    }

    struct NpcChildrenSeed;
    impl<'de> DeserializeSeed<'de> for NpcChildrenSeed {
        type Value = Vec<(String, bool, bool, f64)>;
        fn deserialize<D: Deserializer<'de>>(self, de: D) -> Result<Self::Value, D::Error> {
            de.deserialize_seq(self)
        }
    }
    impl<'de> Visitor<'de> for NpcChildrenSeed {
        type Value = Vec<(String, bool, bool, f64)>;
        fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
            f.write_str("an array of NPC children")
        }
        fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
            let mut out = Vec::new();
            while let Some(npc) = seq.next_element_seed(NpcChildSeed)? {
                out.push(npc);
            }
            Ok(out)
        }
    }

    struct ZoneAttrsSeed;
    impl<'de> DeserializeSeed<'de> for ZoneAttrsSeed {
        type Value = String;
        fn deserialize<D: Deserializer<'de>>(self, de: D) -> Result<String, D::Error> {
            de.deserialize_map(self)
        }
    }
    impl<'de> Visitor<'de> for ZoneAttrsSeed {
        type Value = String;
        fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
            f.write_str("a zone attributes object")
        }
        fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<String, A::Error> {
            let mut hz = Value::Null;
            while let Some(k) = map.next_key::<std::borrow::Cow<'de, str>>()? {
                if k == "huntingZoneId" {
                    hz = map.next_value()?;
                } else {
                    let _ = map.next_value::<IgnoredAny>()?;
                }
            }
            Ok(key(&hz))
        }
    }

    struct ZoneSeed;
    impl<'de> DeserializeSeed<'de> for ZoneSeed {
        type Value = (String, Vec<(String, bool, bool, f64)>);
        fn deserialize<D: Deserializer<'de>>(self, de: D) -> Result<Self::Value, D::Error> {
            de.deserialize_map(self)
        }
    }
    impl<'de> Visitor<'de> for ZoneSeed {
        type Value = (String, Vec<(String, bool, bool, f64)>);
        fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
            f.write_str("an NPC zone node")
        }
        fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
            let mut zone = String::from("null");
            let mut children: Option<Vec<(String, bool, bool, f64)>> = None;
            while let Some(k) = map.next_key::<std::borrow::Cow<'de, str>>()? {
                if k == "attributes" {
                    zone = map.next_value_seed(ZoneAttrsSeed)?;
                } else if k == "children" {
                    children = Some(map.next_value_seed(NpcChildrenSeed)?);
                } else {
                    let _ = map.next_value::<IgnoredAny>()?;
                }
            }
            let children =
                children.ok_or_else(|| serde::de::Error::custom("Invalid PR client-data result"))?;
            Ok((zone, children))
        }
    }

    struct ZonesSeed;
    impl<'de> DeserializeSeed<'de> for ZonesSeed {
        type Value = Vec<(String, Vec<(String, bool, bool, f64)>)>;
        fn deserialize<D: Deserializer<'de>>(self, de: D) -> Result<Self::Value, D::Error> {
            de.deserialize_seq(self)
        }
    }
    impl<'de> Visitor<'de> for ZonesSeed {
        type Value = Vec<(String, Vec<(String, bool, bool, f64)>)>;
        fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
            f.write_str("an array of NPC zone nodes")
        }
        fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
            let mut out = Vec::new();
            while let Some(zone) = seq.next_element_seed(ZoneSeed)? {
                out.push(zone);
            }
            Ok(out)
        }
    }

    let mut parser = serde_json::Deserializer::from_str(data.get());
    let zones = ZonesSeed.deserialize(&mut parser)?;
    parser.end()?;
    Ok(zones)
}
