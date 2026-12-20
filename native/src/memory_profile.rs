//! Developer-only weak registry. Collection scans are manual and read-only.
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, HashSet},
    hash::{Hash, Hasher},
    sync::{Arc, Mutex, OnceLock, Weak},
};
pub trait Source: Send + Sync {
    fn memory_stats(&self) -> Value;
    fn numeric_keys(&self, _table: &str) -> Option<Vec<u64>> {
        None
    }
}

/// File-backed owners can be constructed and dropped in an isolated allocator
/// probe without launching the proxy or contacting any server.
pub enum OfflineOwner {
    Protocol(Box<toolbox_core::ProtocolCatalog>),
    Padding(toolbox_core::PaddingTable),
    #[cfg(feature = "shinra-preview")]
    Catalog(Box<toolbox_meter::catalog::Catalog>),
    PrFixture(Value),
    PrSkills(Box<crate::prediction::skills::metadata::Tables>),
}
pub use crate::compact_attributes::{Pool, Row};
pub struct StreamPrototype(crate::compact_attributes::FrozenDocument);
pub struct ItemFixture {
    rows: crate::compact_attributes::ItemRows,
    pool: Arc<crate::compact_attributes::Pool>,
}
impl ItemFixture {
    pub fn parse(bytes: &[u8], stream: bool) -> anyhow::Result<Self> {
        use crate::compact_attributes::{ItemRows, Pool};
        let pool = Pool::new();
        let mut rows = if stream {
            ItemRows::from_reply(serde_json::from_slice(bytes)?, &pool)?
        } else {
            let mut rows = ItemRows::default();
            for node in serde_json::from_slice::<Vec<Value>>(bytes)? {
                rows.insert_node(node, &pool)?;
            }
            rows
        };
        rows.finish_loading();
        pool.finish_loading();
        Ok(Self { rows, pool })
    }

    pub fn get(&mut self, id: u64) -> Option<Value> {
        self.rows.get(id, &self.pool)
            .map(|attributes| Value::Object(attributes.lock().unwrap().clone()))
    }
}
impl StreamPrototype {
    pub fn parse(bytes: &[u8]) -> anyhow::Result<Self> {
        Ok(Self(
            crate::compact_attributes::FrozenDocument::from_json_slice(bytes)?,
        ))
    }
    pub fn parse_via_value(bytes: &[u8]) -> anyhow::Result<Self> {
        Ok(Self(crate::compact_attributes::FrozenDocument::new(
            serde_json::from_slice(bytes)?,
        )))
    }
    pub fn snapshot(&self) -> Value {
        self.0.snapshot()
    }
}
impl OfflineOwner {
    pub fn load(kind: &str, profile: &std::path::Path, region: &str) -> anyhow::Result<Self> {
        Ok(match kind {
            "protocol" => Self::Protocol(Box::new(toolbox_core::ProtocolCatalog::load_for_protocol(
                &profile.join("data"),
                "pc",
                100,
                Some("382972"),
            )?)),
            "padding" => Self::Padding(toolbox_core::PaddingTable::load_from_file(
                &profile.join("data/padding.json"),
            )?),
            #[cfg(feature = "shinra-preview")]
            "shinra_catalog" => {
                Self::Catalog(Box::new(toolbox_meter::catalog::Catalog::load_region(
                    &profile.join("modules/shinra-meter-asura/resources/data"),
                    region,
                )?))
            }
            "pr_skill_tables" => {
                let root = profile.join("modules/ping-remover-legacy");
                let raw = std::fs::read(root.join("skills/male/human/Berserker.json"))?;
                let (pool, packed) = crate::prediction::skills::table::parse_into_pool(&raw)?;
                drop(raw);
                let config: Value =
                    serde_json::from_slice(&std::fs::read(root.join("skills.json"))?)?;
                let tables = Box::new(crate::prediction::skills::metadata::Tables::default());
                tables.replace_packed(pool, packed, config["berserker"].clone())?;
                crate::prediction::skills::overrides::apply(&tables, 3, false)?;
                Self::PrSkills(tables)
            }
            "pr_ingestion_fixture" => {
                let docs = std::env::var_os("RUST_TOOLBOX_DOCS")
                    .map(std::path::PathBuf::from)
                    .unwrap_or_else(|| {
                        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../docs")
                    });
                let mut reference: Value = serde_json::from_str(&std::fs::read_to_string(
                    docs.join("native-prediction-data-reference.json"),
                )?)?;
                Self::PrFixture(reference["initial"].take())
            }
            _ => anyhow::bail!("Unknown offline owner {kind}"),
        })
    }
    pub fn catalog_key_area_saving_upper_bound(&self) -> usize {
        #[cfg(feature = "shinra-preview")]
        if let Self::Catalog(value) = self {
            let text = value
                .npcs
                .values()
                .map(|npc| npc.area.heap_bytes())
                .sum::<usize>();
            return text + value.npcs.capacity().next_power_of_two() * 8;
        }
        0
    }
    pub fn counts(&self) -> [usize; 4] {
        match self {
            Self::Protocol(value) => [
                value.messages.len(),
                value.messages.values().map(|versions| versions.len()).sum(),
                value.bundled_opcode_maps.len(),
                value.custom_opcode_maps.len(),
            ],
            Self::Padding(_) => [0; 4],
            #[cfg(feature = "shinra-preview")]
            Self::Catalog(value) => [
                value.skills.len(),
                value.npcs.len(),
                value.hotdots.entries.len(),
                value.worlds.len(),
            ],
            Self::PrFixture(value) => [value.as_object().map_or(0, |m| m.len()), 0, 0, 0],
            Self::PrSkills(value) => [value.count(), 0, 0, 0],
        }
    }
}
static SOURCES: OnceLock<Mutex<Vec<Weak<dyn Source>>>> = OnceLock::new();
pub fn register<T: Source + 'static>(value: &Arc<T>) {
    let erased: Arc<dyn Source> = value.clone();
    SOURCES
        .get_or_init(Default::default)
        .lock()
        .unwrap()
        .push(Arc::downgrade(&erased));
}
pub fn capture() -> Vec<Value> {
    let active = {
        let mut sources = SOURCES.get_or_init(Default::default).lock().unwrap();
        let active: Vec<_> = sources.iter().filter_map(Weak::upgrade).collect();
        sources.retain(|source| source.strong_count() != 0);
        active
    };
    let mut reports: Vec<_> = active.iter().map(|source| source.memory_stats()).collect();
    let source_count = reports.len();
    for i in 0..source_count {
        if reports[i]["kind"] != "client_data" {
            continue;
        }
        for j in 0..source_count {
            if reports[j]["kind"] != "pr_records" {
                continue;
            }
            for (client_table, pr_table) in
                [("abnormalities", "abnormality"), ("users", "userData")]
            {
                let (Some(mut left), Some(mut right)) = (
                    active[i].numeric_keys(client_table),
                    active[j].numeric_keys(pr_table),
                ) else {
                    continue;
                };
                left.sort_unstable();
                right.sort_unstable();
                let (mut a, mut b, mut shared) = (0, 0, 0);
                while a < left.len() && b < right.len() {
                    match left[a].cmp(&right[b]) {
                        std::cmp::Ordering::Equal => {
                            shared += 1;
                            a += 1;
                            b += 1;
                        }
                        std::cmp::Ordering::Less => a += 1,
                        std::cmp::Ordering::Greater => b += 1,
                    }
                }
                reports.push(json!({"kind":"cache_id_overlap","client_source_index":i,"pr_source_index":j,"client_table":client_table,"pr_table":pr_table,
                    "client_ids":left.len(),"pr_ids":right.len(),"matching_numeric_ids":shared,
                    "limit":"ID overlap only: source association, row contents and mutation equivalence are not established"}));
            }
        }
    }
    reports
}
#[derive(Default)]
pub struct JsonStats {
    pub keys: u64,
    pub key_bytes: u64,
    pub value_strings: u64,
    pub value_string_bytes: u64,
    pub values: u64,
    pub arrays: u64,
    pub objects: u64,
    pub distinct: HashSet<(u64, usize)>,
    pub distinct_string_bytes: u64,
    pub distinct_keys: HashSet<(u64, usize)>,
    pub distinct_key_bytes: u64,
}
impl JsonStats {
    pub fn key(&mut self, key: &str) {
        self.keys += 1;
        self.key_bytes += key.len() as u64;
        let mut hash = std::collections::hash_map::DefaultHasher::new();
        key.hash(&mut hash);
        if self.distinct_keys.insert((hash.finish(), key.len())) {
            self.distinct_key_bytes += key.len() as u64;
        }
    }
    pub fn string(&mut self, value: &str) {
        self.value_strings += 1;
        self.value_string_bytes += value.len() as u64;
        let mut hash = std::collections::hash_map::DefaultHasher::new();
        value.hash(&mut hash);
        if self.distinct.insert((hash.finish(), value.len())) {
            self.distinct_string_bytes += value.len() as u64;
        }
    }
    pub fn value(&mut self, value: &Value) {
        self.values += 1;
        match value {
            Value::String(value) => self.string(value),
            Value::Array(values) => {
                self.arrays += 1;
                for value in values {
                    self.value(value);
                }
            }
            Value::Object(values) => {
                self.objects += 1;
                for (key, value) in values {
                    self.key(key);
                    self.value(value);
                }
            }
            _ => {}
        }
    }
    pub fn json(&self) -> Value {
        json!({"keys":self.keys,"key_string_bytes":self.key_bytes,"distinct_key_hash_and_length_pairs":self.distinct_keys.len(),"distinct_key_string_bytes":self.distinct_key_bytes,"value_string_occurrences":self.value_strings,
        "value_string_bytes":self.value_string_bytes,"distinct_value_hash_and_length_pairs":self.distinct.len(),"distinct_value_string_bytes":self.distinct_string_bytes,
        "values":self.values,"arrays":self.arrays,"objects":self.objects,
        "distinct_method":"64-bit hash plus byte length, estimate; no value text is exported or copied into the profiler"})
    }
}
pub fn table_counts(value: &Value) -> BTreeMap<String, usize> {
    value
        .as_object()
        .into_iter()
        .flatten()
        .map(|(key, value)| (key.clone(), value.as_object().map_or(0, |map| map.len())))
        .collect()
}

/// Requested-heap estimate: string/vector capacities are observable; serde's
/// map capacity is private, so report compact and typical-spare estimates.
/// Neither result is a measurement of native allocator commit or a hard bound.
#[derive(Clone, Copy, Default)]
pub struct ByteEstimate {
    pub compact: usize,
    pub typical: usize,
}
impl ByteEstimate {
    pub fn exact(bytes: usize) -> Self {
        Self {
            compact: bytes,
            typical: bytes,
        }
    }
    pub fn add(&mut self, value: Self) {
        self.compact += value.compact;
        self.typical += value.typical;
    }
    pub fn json(self) -> Value {
        json!({"compact_layout_bytes":self.compact,"typical_spare_layout_bytes":self.typical,
        "method":"Requested-heap estimate; strings/vectors use capacity; opaque map nodes/spare capacity are modeled, not allocator/native memory"})
    }
}
pub fn hash_storage<K, V>(capacity: usize) -> usize {
    if capacity == 0 {
        return 0;
    }
    let buckets = ((capacity * 8 + 6) / 7).next_power_of_two().max(4);
    buckets * (std::mem::size_of::<(K, V)>() + 1) + 16
}
pub fn index_storage<K, V>(capacity: usize) -> usize {
    capacity * std::mem::size_of::<(usize, K, V)>() + hash_storage::<usize, ()>(capacity)
}
pub fn tree_storage<K, V>(length: usize) -> ByteEstimate {
    let slot = std::mem::size_of::<(K, V)>();
    ByteEstimate {
        compact: length * slot + (length / 11 + 1) * 32,
        typical: length * slot * 3 / 2 + (length / 7 + 1) * 96,
    }
}
pub fn json_map_heap(value: &serde_json::Map<String, Value>) -> ByteEstimate {
    let mut total = if std::mem::size_of::<serde_json::Map<String, Value>>() > 32 {
        ByteEstimate {
            compact: index_storage::<String, Value>(value.len()),
            typical: index_storage::<String, Value>((value.len() * 3 / 2).max(3)),
        }
    } else {
        tree_storage::<String, Value>(value.len())
    };
    for (key, value) in value {
        total.add(ByteEstimate::exact(key.capacity()));
        total.add(json_heap(value));
    }
    total
}
pub fn json_heap(value: &Value) -> ByteEstimate {
    match value {
        Value::String(value) => ByteEstimate::exact(value.capacity()),
        Value::Array(values) => {
            let mut sum = ByteEstimate::exact(values.capacity() * std::mem::size_of::<Value>());
            for value in values {
                sum.add(json_heap(value));
            }
            sum
        }
        Value::Object(values) => json_map_heap(values),
        _ => ByteEstimate::default(),
    }
}
impl Source for toolbox_core::ProtocolCatalog {
    fn memory_stats(&self) -> Value {
        let mut sum = tree_storage::<String, BTreeMap<u32, toolbox_core::PacketDefinition>>(
            self.messages.len(),
        );
        for (name, versions) in &self.messages {
            sum.add(ByteEstimate::exact(name.capacity()));
            sum.add(tree_storage::<u32, toolbox_core::PacketDefinition>(
                versions.len(),
            ));
            for definition in versions.values() {
                let mut bytes = definition.name.capacity()
                    + definition.def_type.capacity()
                    + definition.raw_source.capacity()
                    + definition.platform.as_ref().map_or(0, String::capacity)
                    + definition.fields.capacity()
                        * std::mem::size_of::<toolbox_core::protocol::DefField>();
                for field in &definition.fields {
                    bytes += field.name.capacity() + field.field_type.capacity();
                }
                sum.add(ByteEstimate::exact(bytes));
            }
        }
        for maps in [&self.bundled_opcode_maps, &self.custom_opcode_maps] {
            sum.add(tree_storage::<String, BTreeMap<String, u16>>(maps.len()));
            for (key, map) in maps {
                sum.add(ByteEstimate::exact(key.capacity()));
                sum.add(tree_storage::<String, u16>(map.len()));
                for key in map.keys() {
                    sum.add(ByteEstimate::exact(key.capacity()));
                }
            }
        }
        sum.add(ByteEstimate::exact(
            hash_storage::<String, ()>(self.default_definitions.capacity())
                + self
                    .default_definitions
                    .iter()
                    .map(String::capacity)
                    .sum::<usize>(),
        ));
        sum.add(ByteEstimate::exact(
            hash_storage::<String, u32>(self.lowest_default_versions.capacity())
                + self
                    .lowest_default_versions
                    .keys()
                    .map(String::capacity)
                    .sum::<usize>(),
        ));
        json!({"kind":"protocol_catalog","packet_names":self.messages.len(),"estimated_heap":sum.json()})
    }
}
impl Source for toolbox_core::PaddingTable {
    fn memory_stats(&self) -> Value {
        json!({"kind":"protocol_padding","estimated_heap":ByteEstimate::exact(self.estimated_heap_bytes()).json()})
    }
}
#[cfg(feature = "shinra-preview")]
impl Source for toolbox_meter::catalog::Catalog {
    fn memory_stats(&self) -> Value {
        use toolbox_meter::{
            abnormality::{Effect, HotDot},
            catalog::{GuardInfo, Npc, SectionInfo, Skill, SkillKey, WorldInfo},
        };
        let (atom_cap, atom_text, atom_map_cap, by_class_cap) = self.skill_index_capacities();
        let mut bytes = std::mem::size_of::<Self>()
            + 16
            + hash_storage::<(u32, u32), Npc>(self.npcs.capacity())
            + hash_storage::<SkillKey, Skill>(self.skills.capacity())
            + atom_cap * std::mem::size_of::<String>()
            + atom_text
            + hash_storage::<String, u16>(atom_map_cap)
            + hash_storage::<(u16, u32), SkillKey>(by_class_cap)
            + hash_storage::<u32, HotDot>(self.hotdots.entries.capacity());
        let mut seen_shared: HashSet<usize> = HashSet::new();
        let mut count_shared = |value: &toolbox_meter::abnormality::SharedStr| -> usize {
            if value.is_empty() || !seen_shared.insert(value.ptr_id()) {
                0
            } else {
                (16 + value.len() + 7) & !7
            }
        };
        for npc in self.npcs.values() {
            bytes += count_shared(&npc.name) + count_shared(&npc.area);
        }
        for skill in self.skills.values() {
            bytes += count_shared(&skill.name)
                + count_shared(&skill.detail)
                + count_shared(&skill.icon);
        }
        for dot in self.hotdots.entries.values() {
            bytes += count_shared(&dot.name)
                + count_shared(&dot.short_name)
                + count_shared(&dot.item_name)
                + count_shared(&dot.tooltip)
                + count_shared(&dot.icon)
                + count_shared(&dot.effect_icon)
                + dot.effects.len() * std::mem::size_of::<Effect>();
            for effect in dot.effects.iter() {
                bytes += count_shared(&effect.method);
            }
        }
        for map in [
            &self.zones,
            &self.servers,
            &self.server_regions,
            &self.regions,
        ] {
            bytes += hash_storage::<u32, String>(map.capacity())
                + map.values().map(String::capacity).sum::<usize>();
        }
        bytes += self.default_region.capacity()
            + hash_storage::<u32, WorldInfo>(self.worlds.capacity())
            + hash_storage::<(u32, u32, u32), String>(self.section_images.capacity())
            + self.continent_index_capacity() * std::mem::size_of::<(u32, (u32, u32, u32))>()
            + self
                .section_images
                .values()
                .map(String::capacity)
                .sum::<usize>();
        for world in self.worlds.values() {
            bytes +=
                world.map_id.capacity() + hash_storage::<u32, GuardInfo>(world.guards.capacity());
            for guard in world.guards.values() {
                bytes += guard.map_id.capacity()
                    + hash_storage::<u32, SectionInfo>(guard.sections.capacity());
                for section in guard.sections.values() {
                    bytes += section.map_id.capacity()
                        + section.image.as_ref().map_or(0, String::capacity);
                }
            }
        }
        json!({"kind":"shinra_catalog","skills":self.skills.len(),"npcs":self.npcs.len(),"hotdots":self.hotdots.entries.len(),"estimated_heap":ByteEstimate::exact(bytes).json(),"shared_instance":true})
    }
}
#[cfg(feature = "shinra-preview")]
impl Source for Mutex<toolbox_meter::protocol::State> {
    fn memory_stats(&self) -> Value {
        let state = self.lock().unwrap();
        let meter = &state.meter;
        let spans: usize = meter
            .buffs
            .values()
            .chain(meter.deaths.values())
            .chain(meter.aggro.values())
            .map(|timeline| timeline.intervals().len())
            .sum();
        json!({"kind":"shinra","closed":state.closed,"hits":meter.hits.len(),"hit_capacity":meter.hits.capacity(),
            "hit_size":std::mem::size_of::<toolbox_meter::combat::Hit>(),"hit_reserved_bytes":meter.hits.capacity()*std::mem::size_of::<toolbox_meter::combat::Hit>(),
            "entities":meter.entities.all().count(),"buff_timelines":meter.buffs.len(),"death_timelines":meter.deaths.len(),"aggro_timelines":meter.aggro.len(),"timeline_spans":spans,
            "catalog_skills":state.catalog.skills.len(),"catalog_npcs":state.catalog.npcs.len(),"queued_chat":state.chats.len(),"queued_signals":state.signals.len(),"packets":state.packet_count})
    }
}
pub struct BufferMetrics {
    client: u64,
    length: std::sync::atomic::AtomicUsize,
    capacity: std::sync::atomic::AtomicUsize,
    peak: std::sync::atomic::AtomicUsize,
}
impl BufferMetrics {
    pub fn new(client: u64) -> Arc<Self> {
        let value = Arc::new(Self {
            client,
            length: 0.into(),
            capacity: 0.into(),
            peak: 0.into(),
        });
        register(&value);
        value
    }
    pub fn observe(&self, buffer: &Vec<u8>) {
        use std::sync::atomic::Ordering::Relaxed;
        self.length.store(buffer.len(), Relaxed);
        self.capacity.store(buffer.capacity(), Relaxed);
        self.peak.fetch_max(buffer.len(), Relaxed);
    }
}
impl Source for BufferMetrics {
    fn memory_stats(&self) -> Value {
        use std::sync::atomic::Ordering::Relaxed;
        json!({"kind":"interface_buffer","client":self.client,"length":self.length.load(Relaxed),"capacity_bytes":self.capacity.load(Relaxed),"peak_length":self.peak.load(Relaxed)})
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn profiling_registry_does_not_keep_sessions_alive() {
        struct Probe;
        impl Source for Probe {
            fn memory_stats(&self) -> Value {
                json!({"kind":"weak_registry_test_probe"})
            }
        }
        let value = Arc::new(Probe);
        let weak = Arc::downgrade(&value);
        register(&value);
        assert!(capture()
            .iter()
            .any(|value| value["kind"] == "weak_registry_test_probe"));
        drop(value);
        assert!(weak.upgrade().is_none());
        assert!(!capture()
            .iter()
            .any(|value| value["kind"] == "weak_registry_test_probe"));
    }
    #[test]
    fn profile_counts_nested_strings_and_preserves_buffer_capacity_after_clear() {
        let mut stats = JsonStats::default();
        stats.value(&json!({"a":["same","same"],"b":{"c":"other"}}));
        assert_eq!(stats.value_strings, 3);
        assert_eq!(stats.value_string_bytes, 13);
        assert_eq!(stats.distinct.len(), 2);
        let metrics = BufferMetrics::new(9);
        let mut bytes = vec![0; 12345];
        metrics.observe(&bytes);
        bytes.clear();
        metrics.observe(&bytes);
        let value = metrics.memory_stats();
        assert_eq!(value["length"], 0);
        assert_eq!(value["capacity_bytes"], 12345);
        assert_eq!(value["peak_length"], 12345);
    }
}
