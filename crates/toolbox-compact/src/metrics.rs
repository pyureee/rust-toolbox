//! Pure JSON and container heap-estimation helpers for developer memory profiling.
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, HashSet},
    hash::{Hash, Hasher},
};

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
pub fn table_storage<K, V>((keys, rows): (usize, usize)) -> usize {
    hash_storage::<K, u32>(keys) + rows * std::mem::size_of::<V>()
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
