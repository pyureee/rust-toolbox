//! Developer-only weak registry. Collection scans are manual and read-only.
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex, OnceLock, Weak},
};
#[cfg(feature = "shinra-preview")]
use std::collections::HashSet;
pub use toolbox_compact::metrics::*;
pub trait Source: Send + Sync {
    fn memory_stats(&self) -> Value;
    fn numeric_keys(&self, _table: &str) -> Option<Vec<u64>> {
        None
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
        sum.add(ByteEstimate::exact(self.archived_heap_bytes()));
        json!({"kind":"protocol_catalog","packet_names":self.message_count(),"estimated_heap":sum.json()})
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
            catalog::{GuardInfo, SectionInfo, WorldInfo},
        };
        let (atom_cap, atom_text, atom_map_cap, _) = self.skill_index_capacities();
        let mut bytes = std::mem::size_of::<Self>()
            + 16
            + self.npcs.heap_bytes()
            + self.skills.heap_bytes()
            + atom_cap * std::mem::size_of::<String>()
            + atom_text
            + hash_storage::<String, u16>(atom_map_cap)
            + table_storage::<u32, HotDot>(self.hotdots.entries.capacities())
            + self.hotdots.archive_heap_bytes();
        let mut seen_shared: HashSet<usize> = HashSet::new();
        let mut count_shared = |value: &toolbox_meter::abnormality::SharedStr| -> usize {
            if value.is_empty() || !seen_shared.insert(value.ptr_id()) {
                0
            } else {
                (16 + value.len() + 7) & !7
            }
        };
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
        json!({"kind":"shinra_catalog","skills":self.skills.len(),"npcs":self.npcs.len(),"hotdots":self.hotdots.len(),"estimated_heap":ByteEstimate::exact(bytes).json(),"shared_instance":true})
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
