//! Compact immutable datacenter rows backed by a flat pool arena.
//! The public lookup still returns the original shared mutable JSON map,
//! retained strongly after first expansion.
mod items {
    include!("compact_attributes/items.rs");
}
mod archive {
    include!("compact_attributes/archive.rs");
}
#[allow(unused_imports)]
pub use archive::{Archive, BLOCK};
#[allow(unused_imports)]
pub use items::ItemRows;
use serde_json::{Map, Number, Value};
#[cfg(feature = "memory-profile")]
use std::collections::HashSet;
use std::{
    collections::HashMap,
    hash::{Hash, Hasher},
    sync::{Arc, Mutex},
};
pub type Attributes = Arc<Mutex<Map<String, Value>>>;

const NO_NEXT: u32 = u32::MAX;

#[inline]
fn hash_str(value: &str) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    value.hash(&mut hasher);
    hasher.finish()
}

#[derive(Default)]
pub struct StringSlab {
    data: String,
    ends: Vec<u32>,
}

impl StringSlab {
    fn push(&mut self, value: &str) {
        let end = self.data.len().checked_add(value.len())
            .and_then(|n| u32::try_from(n).ok()).expect("Datacenter string slab limit");
        self.data.push_str(value);
        self.ends.push(end);
    }
    pub fn get(&self, id: u32) -> &str {
        let i = id as usize;
        let start = if i == 0 { 0 } else { self.ends[i - 1] };
        &self.data[start as usize..self.ends[i] as usize]
    }
    fn len(&self) -> usize { self.ends.len() }
    fn shrink_to_fit(&mut self) {
        self.ends.shrink_to_fit();
        self.data.shrink_to_fit();
    }
}

pub struct Atoms {
    pub names: StringSlab,
    big_ints: Vec<i64>,
    big_uints: Vec<u64>,
    floats: Vec<f64>,
    wide_spans: Vec<(usize, usize)>,
    name_heads: HashMap<u64, u32>,
    name_next: Vec<u32>,
    pub texts: StringSlab,
    text_heads: HashMap<u64, u32>,
    text_next: Vec<u32>,
    pub array_cells: Vec<Cell>,
    pub obj_keys: Vec<u32>,
    pub obj_vals: Vec<Cell>,
}

impl Default for Atoms {
    fn default() -> Self {
        Self {
            names: StringSlab::default(),
            big_ints: Vec::new(),
            big_uints: Vec::new(),
            floats: Vec::new(),
            wide_spans: Vec::new(),
            name_heads: HashMap::new(),
            name_next: Vec::new(),
            // Index 0 is permanently reserved for the empty string so Cell::truthy() is O(1).
            texts: StringSlab { data: String::new(), ends: vec![0] },
            text_heads: HashMap::new(),
            text_next: vec![NO_NEXT],
            array_cells: Vec::new(),
            obj_keys: Vec::new(),
            obj_vals: Vec::new(),
        }
    }
}

impl Atoms {
    #[inline]
    pub fn name_id(&self, name: &str) -> Option<u32> {
        let hash = hash_str(name);
        let mut cursor = *self.name_heads.get(&hash)?;
        while cursor != NO_NEXT {
            if self.names.get(cursor) == name {
                return Some(cursor);
            }
            cursor = self.name_next[cursor as usize];
        }
        None
    }

    pub fn name_ref(&mut self, name: &str) -> u32 {
        let hash = hash_str(name);
        let head = self.name_heads.get(&hash).copied().unwrap_or(NO_NEXT);
        let mut cursor = head;
        while cursor != NO_NEXT {
            if self.names.get(cursor) == name {
                return cursor;
            }
            cursor = self.name_next[cursor as usize];
        }
        let id = u32::try_from(self.names.len()).expect("Datacenter field-name limit");
        self.names.push(name);
        self.name_next.push(head);
        self.name_heads.insert(hash, id);
        id
    }

    pub fn name(&mut self, name: String) -> u32 {
        self.name_ref(&name)
    }

    pub fn text_ref(&mut self, text: &str) -> u32 {
        if text.is_empty() {
            return 0;
        }
        let hash = hash_str(text);
        let head = self.text_heads.get(&hash).copied().unwrap_or(NO_NEXT);
        let mut cursor = head;
        while cursor != NO_NEXT {
            if self.texts.get(cursor) == text {
                return cursor;
            }
            cursor = self.text_next[cursor as usize];
        }
        let id = u32::try_from(self.texts.len()).expect("Datacenter interned-text limit");
        self.texts.push(text);
        if self.text_next.len() == id as usize {
            self.text_next.push(head);
            self.text_heads.insert(hash, id);
        }
        id
    }

    pub fn text(&mut self, text: String) -> u32 {
        self.text_ref(&text)
    }

    #[inline]
    pub fn push_array(&mut self, values: &[Cell]) -> Cell {
        if values.is_empty() {
            return Cell::span(false, 0, 0, self);
        }
        let start = self.array_cells.len();
        let len = values.len();
        self.array_cells.extend_from_slice(values);
        Cell::span(false, start, len, self)
    }

    #[inline]
    pub fn push_object(&mut self, entries: &[(u32, Cell)]) -> Cell {
        if entries.is_empty() {
            return Cell::span(true, 0, 0, self);
        }
        let start = self.obj_keys.len();
        let len = entries.len();
        self.obj_keys.reserve(entries.len());
        self.obj_vals.reserve(entries.len());
        for &(key, val) in entries {
            self.obj_keys.push(key);
            self.obj_vals.push(val);
        }
        Cell::span(true, start, len, self)
    }

    #[inline]
    pub fn obj_slice(&self, start: usize, len: usize) -> (&[u32], &[Cell]) {
        let s = start as usize;
        let e = s + len as usize;
        (&self.obj_keys[s..e], &self.obj_vals[s..e])
    }
}

#[derive(Default)]
pub struct Pool(pub Mutex<Atoms>);
impl Pool {
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }
    /// Release the ingestion-only string deduplication index and trim all arena
    /// buffers once bulk loading finishes.
    pub fn finish_loading(&self) {
        let mut atoms = self.0.lock().unwrap();
        atoms.text_heads = HashMap::new();
        atoms.text_next = Vec::new();
        atoms.names.shrink_to_fit();
        atoms.big_ints.shrink_to_fit();
        atoms.big_uints.shrink_to_fit();
        atoms.floats.shrink_to_fit();
        atoms.wide_spans.shrink_to_fit();
        atoms.name_heads.shrink_to_fit();
        atoms.name_next.shrink_to_fit();
        atoms.texts.shrink_to_fit();
        atoms.array_cells.shrink_to_fit();
        atoms.obj_keys.shrink_to_fit();
        atoms.obj_vals.shrink_to_fit();
    }
    pub fn snapshot_entries<'a>(
        &self,
        entries: impl Iterator<Item = (&'a String, Result<&'a Value, &'a Cell>)>,
    ) -> Map<String, Value> {
        let atoms = self.0.lock().unwrap();
        entries
            .map(|(key, value)| {
                let materialized = match value {
                    Ok(expanded) => expanded.clone(),
                    Err(packed) => packed.materialize(&atoms),
                };
                (key.clone(), materialized)
            })
            .collect()
    }
    /// Compresses packed `(name_token, Cell)` rows directly into a deflate-blocked `Archive`
    /// using a single scratch buffer, deduplicating duplicate keys (last wins). Any rows whose
    /// key is not a canonical `u32` string are returned separately so callers can keep them in
    /// fallback storage.
    pub fn archive_packed_rows(
        &self,
        rows: Vec<(u32, Cell)>,
    ) -> anyhow::Result<(Archive, Vec<(String, Value)>)> {
        let atoms = self.0.lock().unwrap();
        let mut dedup: Vec<(u32, Cell)> = Vec::with_capacity(rows.len());
        let mut seen: HashMap<u32, usize> = HashMap::with_capacity(rows.len());
        for (k, v) in rows {
            if let Some(&idx) = seen.get(&k) {
                dedup[idx].1 = v;
            } else {
                seen.insert(k, dedup.len());
                dedup.push((k, v));
            }
        }
        drop(seen);

        let mut numeric: Vec<(u32, Cell)> = Vec::with_capacity(dedup.len());
        let mut fallback: Vec<(String, Value)> = Vec::new();
        for (k, cell) in dedup {
            let key_str = atoms.names.get(k);
            if let Some(id) = key_str
                .parse::<u32>()
                .ok()
                .filter(|n| n.to_string() == key_str)
            {
                numeric.push((id, cell));
            } else {
                fallback.push((key_str.to_owned(), cell.materialize(&atoms)));
            }
        }
        numeric.sort_unstable_by_key(|&(id, _)| id);

        let ids: Vec<u32> = numeric.iter().map(|&(id, _)| id).collect();
        let mut archive = Archive::from_sorted_u32(ids);
        let mut deflate = Archive::deflate();
        let mut scratch = Vec::with_capacity(16 * 1024);
        for chunk in numeric.chunks(BLOCK) {
            scratch.clear();
            for (i, &(_, cell)) in chunk.iter().enumerate() {
                if i > 0 {
                    scratch.push(b'\n');
                }
                cell.write_json(&atoms, &mut scratch)?;
            }
            archive.push_block(&scratch, &mut deflate)?;
        }
        archive.finish();
        Ok((archive, fallback))
    }
    #[cfg(feature = "memory-profile")]
    pub fn memory_heap(&self, _seen: &mut HashSet<usize>) -> usize {
        let atoms = self.0.lock().unwrap();
        16
            + std::mem::size_of::<Self>()
            + atoms.names.ends.capacity() * 4 + atoms.names.data.capacity()
            + crate::metrics::hash_storage::<u64, u32>(atoms.name_heads.capacity())
            + atoms.name_next.capacity() * std::mem::size_of::<u32>()
            + atoms.texts.ends.capacity() * 4 + atoms.texts.data.capacity()
            + crate::metrics::hash_storage::<u64, u32>(atoms.text_heads.capacity())
            + atoms.text_next.capacity() * std::mem::size_of::<u32>()
            + atoms.array_cells.capacity() * std::mem::size_of::<Cell>()
            + atoms.obj_keys.capacity() * std::mem::size_of::<u32>()
            + atoms.obj_vals.capacity() * std::mem::size_of::<Cell>()
            + (atoms.big_ints.capacity() + atoms.big_uints.capacity() + atoms.floats.capacity()) * 8
            + atoms.wide_spans.capacity() * std::mem::size_of::<(usize, usize)>()

    }
}

#[derive(Clone, Copy)]
pub enum CellValue {
    Null,
    Bool(bool),
    Int(i64),
    UInt(u64),
    Float(f64),
    Text(u32),
    Array { start: usize, len: usize },
    Object { start: usize, len: usize },
}

#[repr(transparent)]
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Cell(u64);

const _: () = assert!(std::mem::size_of::<Cell>() == 8);

impl Cell {
    pub const NULL: Self = Self(0);
    const FALSE: Self = Self(1);
    const TRUE: Self = Self(2);
    const MASK: u64 = (1 << 60) - 1;

    fn tagged(tag: u64, value: u64) -> Self {
        debug_assert!(value <= Self::MASK);
        Self(tag << 60 | value)
    }
    fn boolean(value: bool) -> Self { if value { Self::TRUE } else { Self::FALSE } }
    fn text(id: u32) -> Self { Self::tagged(1, id as u64) }
    fn int(n: i64, atoms: &mut Atoms) -> Self {
        if (-(1 << 59)..(1 << 59)).contains(&n) {
            Self::tagged(2, n as u64 & Self::MASK)
        } else {
            atoms.big_ints.push(n);
            Self::tagged(4, (atoms.big_ints.len()-1) as u64)
        }
    }
    fn uint(n: u64, atoms: &mut Atoms) -> Self {
        if n <= Self::MASK { Self::tagged(3, n) } else {
            atoms.big_uints.push(n);
            Self::tagged(5, (atoms.big_uints.len()-1) as u64)
        }
    }
    fn float(n: f64, atoms: &mut Atoms) -> Self {
        if !n.is_finite() {
            return Self::NULL;
        }
        if n == 0.0 {
            return Self(if n.is_sign_negative() { 4 } else { 3 });
        }
        atoms.floats.push(n);
        Self::tagged(6, (atoms.floats.len() - 1) as u64)
    }
    fn span(object: bool, start: usize, len: usize, atoms: &mut Atoms) -> Self {
        if len < 1 << 24 && (start as u64) < 1 << 36 {
            Self::tagged(7 + u64::from(object), (start as u64) << 24 | len as u64)
        } else {
            atoms.wide_spans.push((start,len));
            Self::tagged(9 + u64::from(object), (atoms.wide_spans.len()-1) as u64)
        }
    }
    pub fn view(self, atoms: &Atoms) -> CellValue {
        let data = self.0 & Self::MASK;
        let tag = self.0 >> 60;
        match tag {
            0 => match data {
                0 => CellValue::Null,
                1 | 2 => CellValue::Bool(data == 2),
                3 => CellValue::Float(0.0),
                4 => CellValue::Float(-0.0),
                _ => unreachable!(),
            },
            1 => CellValue::Text(data as u32),
            2 => CellValue::Int(((data << 4) as i64) >> 4),
            3 => CellValue::UInt(data),
            4 => CellValue::Int(atoms.big_ints[data as usize]),
            5 => CellValue::UInt(atoms.big_uints[data as usize]),
            6 => CellValue::Float(atoms.floats[data as usize]),
            7..=10 => {
                let (start,len) = if tag < 9 { ((data >> 24) as usize,(data & 0xff_ffff) as usize) }
                    else { atoms.wide_spans[data as usize] };
                if tag == 8 || tag == 10 { CellValue::Object {start,len} } else { CellValue::Array {start,len} }
            }
            _ => unreachable!(),
        }
    }
}

impl Cell {
    pub fn pack_entries(values: Map<String, Value>, pool: &Pool) -> Vec<(String, Self)> {
        let mut atoms = pool.0.lock().unwrap();
        values
            .into_iter()
            .map(|(key, value)| (key, Self::pack(value, &mut atoms)))
            .collect()
    }
    pub fn field(self, atoms:&Atoms,name:&str)->Option<Self> {
        let CellValue::Object{start,len}=self.view(atoms) else {return None;};
        let token=atoms.name_id(name)?;
        let (keys,values)=atoms.obj_slice(start,len);
        keys.iter().rposition(|&k| k==token).map(|i|values[i])
    }
    pub fn expand_in(self, pool: &Pool) -> Value {
        self.materialize(&pool.0.lock().unwrap())
    }
    #[inline]
    pub fn truthy(&self) -> bool {
        !matches!(self.0, 0 | 1 | 3 | 4) &&
            !matches!((self.0 >> 60, self.0 & Self::MASK), (1..=3, 0))
    }
    #[cfg(feature = "memory-profile")]
    pub fn memory_heap(&self, _seen: &mut HashSet<usize>) -> usize {
        // Arena-backed children and interned text are accounted for once in Pool::memory_heap.
        0
    }
    pub fn materialize(&self, atoms: &Atoms) -> Value {
        match self.view(atoms) {
            CellValue::Null => Value::Null,
            CellValue::Bool(v) => Value::Bool(v),
            CellValue::Int(v) => Value::Number(Number::from(v)),
            CellValue::UInt(v) => Value::Number(Number::from(v)),
            CellValue::Float(v) => Number::from_f64(v).map_or(Value::Null, Value::Number),
            CellValue::Text(id) => Value::String(atoms.texts.get(id).to_owned()),
            CellValue::Array { start, len } => {
                let s = start as usize;
                let e = s + len as usize;
                Value::Array(
                    atoms.array_cells[s..e]
                        .iter()
                        .map(|value| value.materialize(atoms))
                        .collect(),
                )
            }
            CellValue::Object { start, len } => {
                let (keys, vals) = atoms.obj_slice(start, len);
                Value::Object(
                    keys.iter()
                        .zip(vals.iter())
                        .map(|(&key, value)| {
                            (
                                atoms.names.get(key).to_owned(),
                                value.materialize(atoms),
                            )
                        })
                        .collect(),
                )
            }
        }
    }
    /// Streams this cell directly as compact JSON without building intermediate `serde_json::Value` trees.
    pub fn write_json(&self, atoms: &Atoms, out: &mut Vec<u8>) -> std::io::Result<()> {
        use std::io::Write;
        match self.view(atoms) {
            CellValue::Null => out.write_all(b"null"),
            CellValue::Bool(true) => out.write_all(b"true"),
            CellValue::Bool(false) => out.write_all(b"false"),
            CellValue::Int(v) => serde_json::to_writer(&mut *out, &v).map_err(std::io::Error::other),
            CellValue::UInt(v) => serde_json::to_writer(&mut *out, &v).map_err(std::io::Error::other),
            CellValue::Float(v) => {
                serde_json::to_writer(&mut *out, &Number::from_f64(v)).map_err(std::io::Error::other)
            }
            CellValue::Text(id) => {
                serde_json::to_writer(&mut *out, atoms.texts.get(id)).map_err(std::io::Error::other)
            }
            CellValue::Array { start, len } => {
                out.push(b'[');
                for (i, value) in atoms.array_cells[start..start + len].iter().enumerate() {
                    if i > 0 {
                        out.push(b',');
                    }
                    value.write_json(atoms, out)?;
                }
                out.push(b']');
                Ok(())
            }
            CellValue::Object { start, len } => {
                let (keys, vals) = atoms.obj_slice(start, len);
                out.push(b'{');
                for (i, (&key, value)) in keys.iter().zip(vals.iter()).enumerate() {
                    if i > 0 {
                        out.push(b',');
                    }
                    serde_json::to_writer(&mut *out, atoms.names.get(key))
                        .map_err(std::io::Error::other)?;
                    out.push(b':');
                    value.write_json(atoms, out)?;
                }
                out.push(b'}');
                Ok(())
            }
        }
    }
    #[cfg(feature = "memory-profile")]
    pub fn heap(&self, _seen: &mut HashSet<usize>) -> usize {
        0
    }
    pub fn pack(value: Value, atoms: &mut Atoms) -> Self {
        match value {
            Value::Null => Self::NULL,
            Value::Bool(value) => Self::boolean(value),
            Value::Number(value) => {
                if let Some(v) = value.as_u64() {
                    Self::uint(v, atoms)
                } else if let Some(v) = value.as_i64() {
                    Self::int(v, atoms)
                } else if let Some(v) = value.as_f64() {
                    Self::float(v, atoms)
                } else {
                    Self::NULL
                }
            }
            Value::String(value) => Self::text(atoms.text(value)),
            Value::Array(values) => {
                let packed: Vec<Cell> = values
                    .into_iter()
                    .map(|value| Self::pack(value, atoms))
                    .collect();
                atoms.push_array(&packed)
            }
            Value::Object(values) => {
                let entries: Vec<(u32, Cell)> = values
                    .into_iter()
                    .map(|(key, value)| {
                        let k = atoms.name(key);
                        let v = Self::pack(value, atoms);
                        (k, v)
                    })
                    .collect();
                atoms.push_object(&entries)
            }
        }
    }
    pub fn expand(self, atoms: &Atoms) -> Value {
        self.materialize(atoms)
    }
    #[cfg(feature = "memory-profile")]
    fn profile(&self, atoms: &Atoms, stats: &mut crate::metrics::JsonStats) {
        stats.values += 1;
        match self.view(atoms) {
            CellValue::Text(id) => stats.string(&atoms.texts.get(id)),
            CellValue::Array { start, len } => {
                stats.arrays += 1;
                let s = start as usize;
                let e = s + len as usize;
                for value in &atoms.array_cells[s..e] {
                    value.profile(atoms, stats);
                }
            }
            CellValue::Object { start, len } => {
                stats.objects += 1;
                let (keys, vals) = atoms.obj_slice(start, len);
                for (&key, value) in keys.iter().zip(vals.iter()) {
                    stats.key(&atoms.names.get(key));
                    value.profile(atoms, stats);
                }
            }
            _ => {}
        }
    }
}

#[derive(Clone, PartialEq, Eq)]
struct HotKey {
    table: Box<str>,
    key: Box<str>,
}
impl std::hash::Hash for HotKey {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        (&*self.table, &*self.key).hash(state);
    }
}
impl indexmap::Equivalent<HotKey> for (&str, &str) {
    fn equivalent(&self, key: &HotKey) -> bool {
        self.0 == &*key.table && self.1 == &*key.key
    }
}

/// Read-only table document. Field-name tokens are indexed once, preserving
/// exact values while get_shared() returns an Arc<Value> with zero cloning on cache hit.
pub struct FrozenDocument {
    root: Cell,
    pool: Arc<Pool>,
    tables: HashMap<u32, u32>,
    rows: Vec<Option<HashMap<u32, u32>>>,
    hot: indexmap::IndexMap<HotKey, (Arc<Value>, usize)>,
    hot_bytes: usize,
}
impl FrozenDocument {
    #[allow(dead_code)]
    pub fn from_json_slice(bytes: &[u8]) -> Result<Self, serde_json::Error> {
        use serde::de::DeserializeSeed;
        let pool = Pool::new();
        let root = {
            let mut atoms = pool.0.lock().unwrap();
            let mut deserializer = serde_json::Deserializer::from_slice(bytes);
            let root = streaming::Seed { atoms: &mut atoms }.deserialize(&mut deserializer)?;
            deserializer.end()?;
            root
        };
        pool.finish_loading();
        let mut value = Self {
            root,
            pool,
            tables: HashMap::new(),
            rows: Vec::new(),
            hot: indexmap::IndexMap::new(),
            hot_bytes: 0,
        };
        value.reindex();
        Ok(value)
    }
    pub fn new(value: Value) -> Self {
        let pool = Pool::new();
        let root = Cell::pack(value, &mut pool.0.lock().unwrap());
        pool.finish_loading();
        let mut value = Self {
            root,
            pool,
            tables: HashMap::new(),
            rows: Vec::new(),
            hot: indexmap::IndexMap::new(),
            hot_bytes: 0,
        };
        value.reindex();
        value
    }
    pub fn from_value_with_packed(
        value: Value,
        pool: Arc<Pool>,
        extra_tables: Vec<(&str, Vec<(u32, Cell)>)>,
    ) -> Self {
        let root = {
            let mut atoms = pool.0.lock().unwrap();
            let mut root = Cell::pack(value, &mut atoms);
            for (table_name, rows) in extra_tables {
                // Deduplicate keeping last value per key, preserving overwrite semantics.
                let mut dedup: Vec<(u32, Cell)> = Vec::with_capacity(rows.len());
                let mut seen: HashMap<u32, usize> = HashMap::with_capacity(rows.len());
                for (k, v) in rows {
                    if let Some(&idx) = seen.get(&k) {
                        dedup[idx].1 = v;
                    } else {
                        seen.insert(k, dedup.len());
                        dedup.push((k, v));
                    }
                }
                let table_cell = atoms.push_object(&dedup);
                let name_id = atoms.name_ref(table_name);
                let CellValue::Object { start, len } = root.view(&atoms) else {
                    panic!("Frozen records root is not an object");
                };
                let s = start as usize;
                let e = s + len as usize;
                if let Some(pos) = atoms.obj_keys[s..e].iter().position(|&k| k == name_id) {
                    atoms.obj_vals[s + pos] = table_cell;
                } else {
                    let mut fields: Vec<(u32, Cell)> = atoms.obj_keys[s..e]
                        .iter()
                        .copied()
                        .zip(atoms.obj_vals[s..e].iter().copied())
                        .collect();
                    fields.push((name_id, table_cell));
                    root = atoms.push_object(&fields);
                }
            }
            root
        };
        pool.finish_loading();
        let mut doc = Self {
            root,
            pool,
            tables: HashMap::new(),
            rows: Vec::new(),
            hot: indexmap::IndexMap::new(),
            hot_bytes: 0,
        };
        doc.reindex();
        doc
    }
    fn reindex(&mut self) {
        self.tables.clear();
        self.rows.clear();
        let atoms = self.pool.0.lock().unwrap();
        if let CellValue::Object { start, len } = self.root.view(&atoms) {
            let (table_keys, table_vals) = atoms.obj_slice(start, len);
            self.tables.reserve(table_keys.len());
            self.rows.reserve(table_keys.len());
            for (index, (&key, value)) in table_keys.iter().zip(table_vals.iter()).enumerate() {
                self.tables.insert(key, index as u32);
                self.rows.push(if let CellValue::Object { start: rs, len: rl } = value.view(&atoms) {
                    let (row_keys, _) = atoms.obj_slice(rs, rl);
                    let mut map = HashMap::with_capacity(row_keys.len());
                    for (i, &row_key) in row_keys.iter().enumerate() {
                        map.insert(row_key, i as u32);
                    }
                    map.shrink_to_fit();
                    Some(map)
                } else {
                    None
                });
            }
        }
        self.tables.shrink_to_fit();
        self.rows.shrink_to_fit();
    }
    fn root_field(&self, token: u32, atoms: &Atoms) -> Option<Cell> {
        let CellValue::Object { start, len } = self.root.view(&atoms) else {
            return None;
        };
        let index = *self.tables.get(&token)? as usize;
        let (_, vals) = atoms.obj_slice(start, len);
        Some(vals[index])
    }
    fn cell(&self, table: &str, key: &str, atoms: &Atoms) -> Option<Cell> {
        let table_id = atoms.name_id(table)?;
        let index = *self.tables.get(&table_id)? as usize;
        let CellValue::Object { start, len } = self.root.view(&atoms) else {
            return None;
        };
        let (_, table_vals) = atoms.obj_slice(start, len);
        let CellValue::Object { start: rs, len: rl } = table_vals[index].view(&atoms) else {
            return None;
        };
        let key_id = atoms.name_id(key)?;
        let row_index = *self.rows[index].as_ref()?.get(&key_id)? as usize;
        let (_, row_vals) = atoms.obj_slice(rs, rl);
        Some(row_vals[row_index])
    }
    pub fn get_shared(&mut self, table: &str, key: &str) -> Option<Arc<Value>> {
        if let Some((value, _)) = self.hot.get(&(table, key)) {
            return Some(Arc::clone(value));
        }
        let value = {
            let atoms = self.pool.0.lock().unwrap();
            self.cell(table, key, &atoms)?.materialize(&atoms)
        };
        let weight = cache_weight(&value);
        let arc = Arc::new(value);
        if weight <= 128 * 1024 {
            while self.hot.len() >= 128 || self.hot_bytes + weight > 4 * 1024 * 1024 {
                let Some((_, (_, cost))) = self.hot.shift_remove_index(0) else {
                    break;
                };
                self.hot_bytes = self.hot_bytes.saturating_sub(cost);
            }
            self.hot.insert(
                HotKey {
                    table: table.into(),
                    key: key.into(),
                },
                (Arc::clone(&arc), weight),
            );
            self.hot_bytes += weight;
        }
        Some(arc)
    }
    #[allow(dead_code)]
    pub fn get(&mut self, table: &str, key: &str) -> Option<Value> {
        self.get_shared(table, key).map(|arc| (*arc).clone())
    }
    pub fn snapshot(&self) -> Value {
        self.root.materialize(&self.pool.0.lock().unwrap())
    }
    pub fn table(&self, name: &str) -> Option<Value> {
        let atoms = self.pool.0.lock().unwrap();
        self.root_field(atoms.name_id(name)?, &atoms)
            .map(|value| value.materialize(&atoms))
    }
    pub fn loaded(&self) -> bool {
        let atoms = self.pool.0.lock().unwrap();
        atoms
            .name_id("loaded")
            .and_then(|id| self.root_field(id, &atoms))
            .is_some_and(|v| v == Cell::TRUE)
    }
    pub fn categories(&self, zone: u32) -> Option<Value> {
        let mut key = [0; 10];
        let key = number_key(zone, &mut key);
        let atoms = self.pool.0.lock().unwrap();
        let CellValue::Text(channel_id) = self.cell("continentChannelType", key, &atoms)?.view(&atoms) else {
            return None;
        };
        let channel = atoms.texts.get(channel_id);
        self.cell("skillConfigInfo", channel, &atoms)
            .map(|value| value.materialize(&atoms))
    }
    pub fn is_knockdown(&self, job: u32, skill: u32) -> bool {
        let mut key = [0; 10];
        let key = number_key(job, &mut key);
        let atoms = self.pool.0.lock().unwrap();
        let Some(CellValue::Array { start, len }) = self.cell("knockdownInfo", key, &atoms).map(|c| c.view(&atoms)) else {
            return false;
        };
        let target_u64 = u64::from(skill);
        let target_f64 = f64::from(skill);
        let s = start as usize;
        let e = s + len as usize;
        atoms.array_cells[s..e].iter().any(|value| match value.view(&atoms) {
            CellValue::UInt(v) => v == target_u64,
            CellValue::Int(v) => v >= 0 && v as u64 == target_u64,
            CellValue::Float(v) => v == target_f64,
            _ => false,
        })
    }
    pub fn replace_table(&mut self, name: &str, value: Value) {
        self.hot.clear();
        self.hot_bytes = 0;
        {
            let mut atoms = self.pool.0.lock().unwrap();
            let key = atoms.name_ref(name);
            let value = Cell::pack(value, &mut atoms);
            let CellValue::Object { start, len } = self.root.view(&atoms) else {
                panic!("Frozen records root is not an object");
            };
            if let Some(&index) = self.tables.get(&key) {
                atoms.obj_vals[start as usize + index as usize] = value;
            } else {
                let s = start as usize;
                let e = s + len as usize;
                let mut fields: Vec<(u32, Cell)> = atoms.obj_keys[s..e]
                    .iter()
                    .copied()
                    .zip(atoms.obj_vals[s..e].iter().copied())
                    .collect();
                fields.push((key, value));
                self.root = atoms.push_object(&fields);
            }
        }
        self.pool.finish_loading();
        self.reindex();
    }
    #[cfg(feature = "memory-profile")]
    pub fn profile_stats(&self) -> (Value, Value, Value) {
        let atoms = self.pool.0.lock().unwrap();
        let mut stats = crate::metrics::JsonStats::default();
        self.root.profile(&atoms, &mut stats);
        let mut counts = serde_json::Map::new();
        if let CellValue::Object { start, len } = self.root.view(&atoms) {
            let (table_keys, table_vals) = atoms.obj_slice(start, len);
            for (&key, value) in table_keys.iter().zip(table_vals.iter()) {
                let length = if let CellValue::Object { len, .. } = value.view(&atoms) {
                    len as usize
                } else {
                    0
                };
                counts.insert(atoms.names.get(key).to_string(), Value::from(length));
            }
        }
        drop(atoms);
        let mut seen = HashSet::new();
        let mut heap = self.pool.memory_heap(&mut seen)
            + self.root.heap(&mut seen)
            + crate::metrics::hash_storage::<u32, u32>(self.tables.capacity())
            + self.rows.capacity() * std::mem::size_of::<Option<HashMap<u32, u32>>>()
            + self
                .rows
                .iter()
                .flatten()
                .map(|map| crate::metrics::hash_storage::<u32, u32>(map.capacity()))
                .sum::<usize>();
        heap += crate::metrics::index_storage::<HotKey, (Arc<Value>, usize)>(
            self.hot.capacity(),
        ) + self
            .hot
            .iter()
            .map(|(k, (v, _))| {
                k.table.len()
                    + k.key.len()
                    + 16
                    + std::mem::size_of::<Value>()
                    + crate::metrics::json_heap(v).typical
            })
            .sum::<usize>();
        (
            stats.json(),
            Value::Object(counts),
            crate::metrics::ByteEstimate::exact(heap).json(),
        )
    }
    #[cfg(feature = "memory-profile")]
    pub fn numeric_keys(&self, name: &str) -> Option<Vec<u64>> {
        let atoms = self.pool.0.lock().unwrap();
        let CellValue::Object { start, len } = self.root_field(atoms.name_id(name)?, &atoms)?.view(&atoms) else {
            return None;
        };
        let (row_keys, _) = atoms.obj_slice(start, len);
        Some(
            row_keys
                .iter()
                .filter_map(|&key| atoms.names.get(key).parse().ok())
                .collect(),
        )
    }
}

pub mod streaming {
    use super::*;
    use serde::de::{
        DeserializeSeed, Deserializer, Error, IgnoredAny, MapAccess, SeqAccess, Visitor,
    };

    pub struct Seed<'a> {
        pub atoms: &'a mut Atoms,
    }
    impl<'de> DeserializeSeed<'de> for Seed<'_> {
        type Value = Cell;
        fn deserialize<D: Deserializer<'de>>(self, deserializer: D) -> Result<Cell, D::Error> {
            deserializer.deserialize_any(self)
        }
    }
    pub struct Name<'a>(pub &'a mut Atoms);
    impl<'de> DeserializeSeed<'de> for Name<'_> {
        type Value = u32;
        fn deserialize<D: Deserializer<'de>>(self, deserializer: D) -> Result<u32, D::Error> {
            deserializer.deserialize_str(self)
        }
    }
    impl<'de> Visitor<'de> for Name<'_> {
        type Value = u32;
        fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
            f.write_str("an object field name")
        }
        fn visit_str<E: Error>(self, value: &str) -> Result<u32, E> {
            Ok(self.0.name_ref(value))
        }
        fn visit_borrowed_str<E: Error>(self, value: &'de str) -> Result<u32, E> {
            Ok(self.0.name_ref(value))
        }
        fn visit_string<E: Error>(self, value: String) -> Result<u32, E> {
            Ok(self.0.name(value))
        }
    }
    impl<'de> Visitor<'de> for Seed<'_> {
        type Value = Cell;
        fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
            f.write_str("a JSON value")
        }
        fn visit_unit<E: Error>(self) -> Result<Cell, E> {
            Ok(Cell::NULL)
        }
        fn visit_none<E: Error>(self) -> Result<Cell, E> {
            Ok(Cell::NULL)
        }
        fn visit_bool<E: Error>(self, value: bool) -> Result<Cell, E> {
            Ok(Cell::boolean(value))
        }
        fn visit_i64<E: Error>(self, value: i64) -> Result<Cell, E> {
            Ok(Cell::int(value, self.atoms))
        }
        fn visit_u64<E: Error>(self, value: u64) -> Result<Cell, E> {
            Ok(Cell::uint(value, self.atoms))
        }
        fn visit_f64<E: Error>(self, value: f64) -> Result<Cell, E> {
            if value.is_finite() {
                Ok(Cell::float(value, self.atoms))
            } else {
                Err(E::custom("non-finite JSON number"))
            }
        }
        fn visit_str<E: Error>(self, value: &str) -> Result<Cell, E> {
            Ok(Cell::text(self.atoms.text_ref(value)))
        }
        fn visit_borrowed_str<E: Error>(self, value: &'de str) -> Result<Cell, E> {
            Ok(Cell::text(self.atoms.text_ref(value)))
        }
        fn visit_string<E: Error>(self, value: String) -> Result<Cell, E> {
            Ok(Cell::text(self.atoms.text(value)))
        }
        fn visit_seq<A: SeqAccess<'de>>(self, mut sequence: A) -> Result<Cell, A::Error> {
            let mut values = Vec::new();
            while let Some(value) = sequence.next_element_seed(Seed { atoms: self.atoms })? {
                values.push(value);
            }
            Ok(self.atoms.push_array(&values))
        }
        fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Cell, A::Error> {
            let mut values: Vec<(u32, Cell)> = Vec::new();
            let mut positions: Option<HashMap<u32, usize>> = None;
            while let Some(name) = map.next_key_seed(Name(self.atoms))? {
                let value = map.next_value_seed(Seed { atoms: self.atoms })?;
                if positions.is_none() && values.len() >= 32 {
                    positions = Some(
                        values
                            .iter()
                            .enumerate()
                            .map(|(i, (key, _))| (*key, i))
                            .collect(),
                    );
                }
                let found = if let Some(index) = &positions {
                    index.get(&name).copied()
                } else {
                    values.iter().position(|(key, _)| *key == name)
                };
                if let Some(index) = found {
                    values[index].1 = value;
                } else {
                    if let Some(index) = &mut positions {
                        index.insert(name, values.len());
                    }
                    values.push((name, value));
                }
            }
            Ok(self.atoms.push_object(&values))
        }
    }

    pub struct LocalizedText {
        pub id: u64,
        pub name: Option<Cell>,
        pub tooltip: Option<Cell>,
    }

    /// Stream `/StrSheet_Item/String/` or `/StrSheet_Abnormality/String/` directly
    /// from `&RawValue` without allocating a `Vec<Value>` for the full reply.
    pub fn parse_strsheet_reply(
        data: &serde_json::value::RawValue,
        name_key: &'static str,
        tooltip_key: &'static str,
        pool: &Pool,
    ) -> serde_json::Result<Vec<LocalizedText>> {
        struct AttrsSeed<'a> {
            atoms: &'a mut Atoms,
            name_key: &'static str,
            tooltip_key: &'static str,
        }
        impl<'de> DeserializeSeed<'de> for AttrsSeed<'_> {
            type Value = LocalizedText;
            fn deserialize<D: Deserializer<'de>>(self, de: D) -> Result<Self::Value, D::Error> {
                de.deserialize_map(self)
            }
        }
        impl<'de> Visitor<'de> for AttrsSeed<'_> {
            type Value = LocalizedText;
            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("a strsheet attributes object")
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                let mut id = None;
                let mut name = None;
                let mut tooltip = None;
                while let Some(key) = map.next_key::<std::borrow::Cow<'de, str>>()? {
                    if key == "id" {
                        let v: Value = map.next_value()?;
                        id = v.as_u64();
                    } else if key == self.name_key {
                        name = Some(map.next_value_seed(Seed {atoms:self.atoms})?);
                    } else if key == self.tooltip_key {
                        tooltip = Some(map.next_value_seed(Seed {atoms:self.atoms})?);
                    } else {
                        let _ = map.next_value::<IgnoredAny>()?;
                    }
                }
                let id = id.ok_or_else(|| A::Error::custom("Missing numeric game-data ID"))?;
                Ok(LocalizedText { id, name, tooltip })
            }
        }
        struct NodeSeed<'a> {
            atoms: &'a mut Atoms,
            name_key: &'static str,
            tooltip_key: &'static str,
        }
        impl<'de> DeserializeSeed<'de> for NodeSeed<'_> {
            type Value = LocalizedText;
            fn deserialize<D: Deserializer<'de>>(self, de: D) -> Result<Self::Value, D::Error> {
                de.deserialize_map(self)
            }
        }
        impl<'de> Visitor<'de> for NodeSeed<'_> {
            type Value = LocalizedText;
            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("a strsheet node object")
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                let mut entry = None;
                while let Some(key) = map.next_key::<std::borrow::Cow<'de, str>>()? {
                    if key == "attributes" {
                        entry = Some(map.next_value_seed(AttrsSeed {
                            atoms:self.atoms,
                            name_key: self.name_key,
                            tooltip_key: self.tooltip_key,
                        })?);
                    } else {
                        let _ = map.next_value::<IgnoredAny>()?;
                    }
                }
                entry.ok_or_else(|| A::Error::custom("Missing game-data attributes"))
            }
        }
        struct ArraySeed<'a> {
            atoms: &'a mut Atoms,
            name_key: &'static str,
            tooltip_key: &'static str,
        }
        impl<'de> DeserializeSeed<'de> for ArraySeed<'_> {
            type Value = Vec<LocalizedText>;
            fn deserialize<D: Deserializer<'de>>(self, de: D) -> Result<Self::Value, D::Error> {
                de.deserialize_seq(self)
            }
        }
        impl<'de> Visitor<'de> for ArraySeed<'_> {
            type Value = Vec<LocalizedText>;
            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("an array of strsheet records")
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
                let mut out = Vec::new();
                while let Some(entry) = seq.next_element_seed(NodeSeed {
                    atoms:self.atoms,
                    name_key: self.name_key,
                    tooltip_key: self.tooltip_key,
                })? {
                    out.push(entry);
                }
                Ok(out)
            }
        }
        let mut parser = serde_json::Deserializer::from_str(data.get());
        let rows = ArraySeed {
            atoms:&mut pool.0.lock().unwrap(),
            name_key,
            tooltip_key,
        }
        .deserialize(&mut parser)?;
        parser.end()?;
        Ok(rows)
    }

    /// Stream `/Abnormality/Abnormal/` directly into packed `Row`s in `pool`.
    pub fn parse_client_abnormals_reply(
        data: &serde_json::value::RawValue,
        pool: &Arc<Pool>,
    ) -> serde_json::Result<indexmap::IndexMap<u64, RowData>> {
        struct ChildSeed<'a>(&'a mut Atoms);
        impl<'de> DeserializeSeed<'de> for ChildSeed<'_> {
            type Value = Cell;
            fn deserialize<D: Deserializer<'de>>(self, de: D) -> Result<Cell, D::Error> {
                de.deserialize_map(self)
            }
        }
        impl<'de> Visitor<'de> for ChildSeed<'_> {
            type Value = Cell;
            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("an abnormality effect child")
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Cell, A::Error> {
                let mut attrs = Cell::NULL;
                while let Some(key) = map.next_key::<std::borrow::Cow<'de, str>>()? {
                    if key == "attributes" {
                        attrs = map.next_value_seed(Seed { atoms: self.0 })?;
                    } else {
                        let _ = map.next_value::<IgnoredAny>()?;
                    }
                }
                Ok(attrs)
            }
        }
        struct ChildrenSeed<'a>(&'a mut Atoms);
        impl<'de> DeserializeSeed<'de> for ChildrenSeed<'_> {
            type Value = Cell;
            fn deserialize<D: Deserializer<'de>>(self, de: D) -> Result<Cell, D::Error> {
                de.deserialize_seq(self)
            }
        }
        impl<'de> Visitor<'de> for ChildrenSeed<'_> {
            type Value = Cell;
            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("an array of abnormality children")
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Cell, A::Error> {
                let mut effects = Vec::new();
                while let Some(cell) = seq.next_element_seed(ChildSeed(self.0))? {
                    effects.push(cell);
                }
                Ok(self.0.push_array(&effects))
            }
        }
        struct AttrsVecSeed<'a>(&'a mut Atoms);
        impl<'de> DeserializeSeed<'de> for AttrsVecSeed<'_> {
            type Value = (Option<u64>, Vec<(u32, Cell)>);
            fn deserialize<D: Deserializer<'de>>(self, de: D) -> Result<Self::Value, D::Error> {
                de.deserialize_map(self)
            }
        }
        impl<'de> Visitor<'de> for AttrsVecSeed<'_> {
            type Value = (Option<u64>, Vec<(u32, Cell)>);
            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("an abnormality attributes map")
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                let id_token = self.0.name_ref("id");
                let mut id = None;
                let mut fields: Vec<(u32, Cell)> = Vec::new();
                while let Some(name) = map.next_key_seed(Name(self.0))? {
                    let cell = map.next_value_seed(Seed { atoms: self.0 })?;
                    if name == id_token {
                        id = match cell.view(self.0) {
                            CellValue::UInt(v) => Some(v),
                            CellValue::Int(v) if v >= 0 => Some(v as u64),
                            _ => None,
                        };
                    }
                    if let Some((_, old)) = fields.iter_mut().find(|(k, _)| *k == name) {
                        *old = cell;
                    } else {
                        fields.push((name, cell));
                    }
                }
                Ok((id, fields))
            }
        }
        struct NodeSeed<'a> {
            atoms: &'a mut Atoms,
            effects_token: u32,
        }
        impl<'de> DeserializeSeed<'de> for NodeSeed<'_> {
            type Value = (u64, RowData);
            fn deserialize<D: Deserializer<'de>>(self, de: D) -> Result<Self::Value, D::Error> {
                de.deserialize_map(self)
            }
        }
        impl<'de> Visitor<'de> for NodeSeed<'_> {
            type Value = (u64, RowData);
            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("an abnormality node")
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                let mut attrs: Option<(Option<u64>, Vec<(u32, Cell)>)> = None;
                let mut effects: Option<Cell> = None;
                while let Some(key) = map.next_key::<std::borrow::Cow<'de, str>>()? {
                    if key == "attributes" {
                        attrs = Some(map.next_value_seed(AttrsVecSeed(self.atoms))?);
                    } else if key == "children" {
                        effects = Some(map.next_value_seed(ChildrenSeed(self.atoms))?);
                    } else {
                        let _ = map.next_value::<IgnoredAny>()?;
                    }
                }
                let (id, mut fields) =
                    attrs.ok_or_else(|| A::Error::custom("Missing game-data attributes"))?;
                let id = id.ok_or_else(|| A::Error::custom("Missing numeric game-data ID"))?;
                let effects =
                    effects.ok_or_else(|| A::Error::custom("Missing abnormality effects"))?;
                if let Some((_, old)) = fields.iter_mut().find(|(k, _)| *k == self.effects_token) {
                    *old = effects;
                } else {
                    fields.push((self.effects_token, effects));
                }
                let row = RowData::from_packed_fields(&fields,self.atoms);
                Ok((id, row))
            }
        }
        struct RowsSeed<'a>(&'a Arc<Pool>);
        impl<'de> DeserializeSeed<'de> for RowsSeed<'_> {
            type Value = indexmap::IndexMap<u64, RowData>;
            fn deserialize<D: Deserializer<'de>>(self, de: D) -> Result<Self::Value, D::Error> {
                de.deserialize_seq(self)
            }
        }
        impl<'de> Visitor<'de> for RowsSeed<'_> {
            type Value = indexmap::IndexMap<u64, RowData>;
            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("an array of client abnormality records")
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
                let mut atoms = self.0.0.lock().unwrap();
                let effects_token = atoms.name_ref("effects");
                let mut rows = indexmap::IndexMap::new();
                while let Some((id, row)) = seq.next_element_seed(NodeSeed {
                    atoms: &mut atoms,
                    effects_token,
                })? {
                    rows.insert(id, row);
                }
                Ok(rows)
            }
        }
        let mut parser = serde_json::Deserializer::from_str(data.get());
        let rows = RowsSeed(pool).deserialize(&mut parser)?;
        parser.end()?;
        Ok(rows)
    }

    /// Stream PR abnormality chunks directly into packed `(id_token, Cell::Object)` rows
    /// in `pool`, extracting stun `ccInfo` entries on the fly without inflating a `Value` tree.
    pub fn parse_pr_abnormals_reply(
        data: &serde_json::value::RawValue,
        pool: &Arc<Pool>,
        category: &'static str,
        parse_number_str: fn(&str) -> f64,
        parse_number_val: fn(&Value) -> f64,
    ) -> serde_json::Result<(Vec<(u32, Cell)>, Vec<(String, Value)>)> {
        fn cell_to_key(cell: Cell, atoms: &Atoms) -> String {
            match cell.view(atoms) {
                CellValue::Text(id) => atoms.texts.get(id).to_owned(),
                _ => cell.materialize(atoms).to_string(),
            }
        }
        fn cell_to_id_u64(cell: Cell, atoms: &Atoms) -> u64 {
            match cell.view(atoms) {
                CellValue::UInt(v) => v,
                CellValue::Int(v) if v >= 0 => v as u64,
                CellValue::Float(v) => v as u64,
                CellValue::Text(id) => atoms.texts.get(id).parse().unwrap_or(0),
                _ => 0,
            }
        }
        fn cell_to_js_number(
            cell: Cell,
            atoms: &Atoms,
            parse_number_str: fn(&str) -> f64,
            parse_number_val: fn(&Value) -> f64,
        ) -> f64 {
            match cell.view(atoms) {
                CellValue::Null => 0.0,
                CellValue::Bool(b) => if b { 1.0 } else { 0.0 },
                CellValue::Int(v) => v as f64,
                CellValue::UInt(v) => v as f64,
                CellValue::Float(v) => v,
                CellValue::Text(id) => parse_number_str(&atoms.texts.get(id)),
                _ => parse_number_val(&cell.materialize(atoms)),
            }
        }
        fn js_number_to_cell(value: f64, atoms: &mut Atoms) -> Cell {
            if value.is_finite() && value.fract() == 0.0 {
                if (0.0..9_007_199_254_740_992.0).contains(&value) {
                    return Cell::uint(value as u64, atoms);
                }
                if (-9_007_199_254_740_992.0..0.0).contains(&value) {
                    return Cell::int(value as i64, atoms);
                }
            }
            if value.is_finite() {
                Cell::float(value, atoms)
            } else {
                Cell::NULL
            }
        }
        fn js_number_to_json(value: f64) -> Value {
            if value.is_finite() && value.fract() == 0.0 {
                if (0.0..9_007_199_254_740_992.0).contains(&value) {
                    return serde_json::json!(value as u64);
                }
                if (-9_007_199_254_740_992.0..0.0).contains(&value) {
                    return serde_json::json!(value as i64);
                }
            }
            serde_json::json!(value)
        }

        struct ChildSeed<'a> {
            atoms: &'a mut Atoms,
            type_token: u32,
        }
        impl<'de> DeserializeSeed<'de> for ChildSeed<'_> {
            type Value = (u32, Cell, bool);
            fn deserialize<D: Deserializer<'de>>(self, de: D) -> Result<Self::Value, D::Error> {
                de.deserialize_map(self)
            }
        }
        impl<'de> Visitor<'de> for ChildSeed<'_> {
            type Value = (u32, Cell, bool);
            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("a PR abnormality child node")
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                let mut child_name: Option<u32> = None;
                let mut attrs = Cell::NULL;
                while let Some(key) = map.next_key::<std::borrow::Cow<'de, str>>()? {
                    if key == "name" {
                        child_name = Some(map.next_value_seed(Name(self.atoms))?);
                    } else if key == "attributes" {
                        attrs = map.next_value_seed(Seed { atoms: self.atoms })?;
                    } else {
                        let _ = map.next_value::<IgnoredAny>()?;
                    }
                }
                let child_name =
                    child_name.ok_or_else(|| A::Error::custom("Missing PR data node name"))?;
                let mut is_stun = false;
                if let CellValue::Object { start, len } = attrs.view(self.atoms) {
                    let (ks, vs) = self.atoms.obj_slice(start, len);
                    for (&k, &v) in ks.iter().zip(vs.iter()) {
                        if k == self.type_token {
                            is_stun = matches!(v.view(self.atoms), CellValue::UInt(211) | CellValue::Int(211))
                                || matches!(v.view(self.atoms), CellValue::Float(f) if f == 211.0);
                            break;
                        }
                    }
                }
                Ok((child_name, attrs, is_stun))
            }
        }
        struct ChildrenSeed<'a> {
            atoms: &'a mut Atoms,
            type_token: u32,
        }
        impl<'de> DeserializeSeed<'de> for ChildrenSeed<'_> {
            type Value = Vec<(u32, Cell, bool)>;
            fn deserialize<D: Deserializer<'de>>(self, de: D) -> Result<Self::Value, D::Error> {
                de.deserialize_seq(self)
            }
        }
        impl<'de> Visitor<'de> for ChildrenSeed<'_> {
            type Value = Vec<(u32, Cell, bool)>;
            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("an array of PR abnormality children")
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
                let mut out = Vec::new();
                while let Some(child) = seq.next_element_seed(ChildSeed {
                    atoms: self.atoms,
                    type_token: self.type_token,
                })? {
                    out.push(child);
                }
                Ok(out)
            }
        }
        struct AttrsMapSeed<'a>(&'a mut Atoms);
        impl<'de> DeserializeSeed<'de> for AttrsMapSeed<'_> {
            type Value = Vec<(u32, Cell)>;
            fn deserialize<D: Deserializer<'de>>(self, de: D) -> Result<Self::Value, D::Error> {
                de.deserialize_map(self)
            }
        }
        impl<'de> Visitor<'de> for AttrsMapSeed<'_> {
            type Value = Vec<(u32, Cell)>;
            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("a PR abnormality attributes map")
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                let mut fields: Vec<(u32, Cell)> = Vec::new();
                while let Some(name) = map.next_key_seed(Name(self.0))? {
                    let cell = map.next_value_seed(Seed { atoms: self.0 })?;
                    if let Some((_, old)) = fields.iter_mut().find(|(k, _)| *k == name) {
                        *old = cell;
                    } else {
                        fields.push((name, cell));
                    }
                }
                Ok(fields)
            }
        }
        struct NodeSeed<'a> {
            atoms: &'a mut Atoms,
            id_token: u32,
            time_token: u32,
            cat_token: u32,
            effect_token: u32,
            type_token: u32,
            parse_number_str: fn(&str) -> f64,
            parse_number_val: fn(&Value) -> f64,
        }
        impl<'de> DeserializeSeed<'de> for NodeSeed<'_> {
            type Value = ((u32, Cell), Option<(String, Value)>);
            fn deserialize<D: Deserializer<'de>>(self, de: D) -> Result<Self::Value, D::Error> {
                de.deserialize_map(self)
            }
        }
        impl<'de> Visitor<'de> for NodeSeed<'_> {
            type Value = ((u32, Cell), Option<(String, Value)>);
            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("a PR abnormality node")
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                let mut attrs: Vec<(u32, Cell)> = Vec::new();
                let mut children: Option<Vec<(u32, Cell, bool)>> = None;
                while let Some(key) = map.next_key::<std::borrow::Cow<'de, str>>()? {
                    if key == "attributes" {
                        attrs = map.next_value_seed(AttrsMapSeed(self.atoms))?;
                    } else if key == "children" {
                        children = Some(map.next_value_seed(ChildrenSeed {
                            atoms: self.atoms,
                            type_token: self.type_token,
                        })?);
                    } else {
                        let _ = map.next_value::<IgnoredAny>()?;
                    }
                }
                let children = children
                    .ok_or_else(|| A::Error::custom("Invalid PR client-data result"))?;
                let mut grouped: Vec<(u32, Vec<Cell>)> = Vec::new();
                let mut has_stun_effect = false;
                for (child_name, child_attrs, is_stun) in children {
                    if child_name == self.effect_token && is_stun {
                        has_stun_effect = true;
                    }
                    if let Some((_, list)) = grouped.iter_mut().find(|(k, _)| *k == child_name) {
                        list.push(child_attrs);
                    } else {
                        // Preserve existing array if truthy (matching ingest_flat semantics).
                        let mut list = Vec::new();
                        if let Some((_, existing)) = attrs.iter().find(|(k, _)| *k == child_name) {
                            if existing.truthy() {
                                if let CellValue::Array { start, len } = existing.view(self.atoms) {
                                    let s = start as usize;
                                    list.extend_from_slice(
                                        &self.atoms.array_cells[s..s + len as usize],
                                    );
                                } else {
                                    return Err(A::Error::custom("Invalid PR nested data"));
                                }
                            }
                        }
                        list.push(child_attrs);
                        grouped.push((child_name, list));
                    }
                }
                for (child_name, list) in grouped {
                    let arr = self.atoms.push_array(&list);
                    if let Some((_, slot)) = attrs.iter_mut().find(|(k, _)| *k == child_name) {
                        *slot = arr;
                    } else {
                        attrs.push((child_name, arr));
                    }
                }
                // Transform category CSV string into array of numbers.
                let cat_pos = attrs.iter().position(|(k, _)| *k == self.cat_token);
                let cat_cells: Vec<Cell> = match cat_pos.map(|i| attrs[i].1.view(self.atoms)) {
                    Some(CellValue::Text(text_id)) => self.atoms.texts.get(text_id)
                        .split(',')
                        .filter(|part| !part.is_empty())
                        .map(self.parse_number_str).collect::<Vec<_>>().into_iter()
                        .map(|n| js_number_to_cell(n, self.atoms))
                        .collect(),
                    _ => Vec::new(),
                };
                let cat_cell = self.atoms.push_array(&cat_cells);
                if let Some(pos) = cat_pos {
                    attrs[pos].1 = cat_cell;
                } else {
                    attrs.push((self.cat_token, cat_cell));
                }

                let id_cell = attrs
                    .iter()
                    .find(|(k, _)| *k == self.id_token)
                    .map(|(_, v)| *v)
                    .unwrap_or(Cell::NULL);
                let id_str = cell_to_key(id_cell, self.atoms);
                let id_num = cell_to_id_u64(id_cell, self.atoms);
                let cc_entry = if has_stun_effect
                    && ![10152220, 10152221, 905649].contains(&id_num)
                {
                    let time_cell = attrs
                        .iter()
                        .find(|(k, _)| *k == self.time_token)
                        .map(|(_, v)| *v)
                        .unwrap_or(Cell::NULL);
                    let dur = js_number_to_json(cell_to_js_number(
                        time_cell,
                        self.atoms,
                        self.parse_number_str,
                        self.parse_number_val,
                    ));
                    let categories = cat_cell.materialize(self.atoms);
                    Some((
                        id_str.clone(),
                        serde_json::json!({
                            "dur": dur,
                            "categories": categories,
                            "type": "stunned"
                        }),
                    ))
                } else {
                    None
                };
                let key_token = self.atoms.name(id_str);
                let row_cell = self.atoms.push_object(&attrs);
                Ok(((key_token, row_cell), cc_entry))
            }
        }
        struct ArraySeed<'a> {
            pool: &'a Arc<Pool>,
            category: &'static str,
            parse_number_str: fn(&str) -> f64,
            parse_number_val: fn(&Value) -> f64,
        }
        impl<'de> DeserializeSeed<'de> for ArraySeed<'_> {
            type Value = (Vec<(u32, Cell)>, Vec<(String, Value)>);
            fn deserialize<D: Deserializer<'de>>(self, de: D) -> Result<Self::Value, D::Error> {
                de.deserialize_seq(self)
            }
        }
        impl<'de> Visitor<'de> for ArraySeed<'_> {
            type Value = (Vec<(u32, Cell)>, Vec<(String, Value)>);
            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("an array of PR abnormality nodes")
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
                let mut atoms = self.pool.0.lock().unwrap();
                let id_token = atoms.name_ref("id");
                let time_token = atoms.name_ref("time");
                let cat_token = atoms.name_ref(self.category);
                let effect_token = atoms.name_ref("AbnormalityEffect");
                let type_token = atoms.name_ref("type");
                let mut rows = Vec::new();
                let mut cc = Vec::new();
                while let Some((row, cc_entry)) = seq.next_element_seed(NodeSeed {
                    atoms: &mut atoms,
                    id_token,
                    time_token,
                    cat_token,
                    effect_token,
                    type_token,
                    parse_number_str: self.parse_number_str,
                    parse_number_val: self.parse_number_val,
                })? {
                    rows.push(row);
                    if let Some(entry) = cc_entry {
                        cc.push(entry);
                    }
                }
                Ok((rows, cc))
            }
        }
        let mut parser = serde_json::Deserializer::from_str(data.get());
        let out = ArraySeed {
            pool,
            category,
            parse_number_str,
            parse_number_val,
        }
        .deserialize(&mut parser)?;
        parser.end()?;
        Ok(out)
    }

    /// Stream a top-level JSON object directly into packed `(String, Cell)` pairs in a fresh `Pool`,
    /// avoiding inflating a temporary `serde_json::Value` tree.
    pub fn parse_top_level_object_into_pool(
        text: &str,
    ) -> serde_json::Result<(Arc<Pool>, Vec<(String, Cell)>)> {
        struct TopObjectSeed<'a> {
            atoms: &'a mut Atoms,
        }
        impl<'de> DeserializeSeed<'de> for TopObjectSeed<'_> {
            type Value = Vec<(String, Cell)>;
            fn deserialize<D: Deserializer<'de>>(
                self,
                deserializer: D,
            ) -> Result<Self::Value, D::Error> {
                deserializer.deserialize_map(self)
            }
        }
        impl<'de> Visitor<'de> for TopObjectSeed<'_> {
            type Value = Vec<(String, Cell)>;
            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("a top-level JSON object")
            }
            fn visit_map<A: MapAccess<'de>>(
                self,
                mut map: A,
            ) -> Result<Self::Value, A::Error> {
                let mut out: Vec<(String, Cell)> = Vec::with_capacity(map.size_hint().unwrap_or(0));
                let mut positions: Option<HashMap<String, usize>> = None;
                while let Some(key) = map.next_key::<String>()? {
                    let cell = map.next_value_seed(Seed { atoms: self.atoms })?;
                    if positions.is_none() && out.len() >= 32 {
                        positions = Some(
                            out.iter()
                                .enumerate()
                                .map(|(i, (k, _))| (k.clone(), i))
                                .collect(),
                        );
                    }
                    let found = if let Some(index) = &positions {
                        index.get(&key).copied()
                    } else {
                        out.iter().position(|(k, _)| k == &key)
                    };
                    if let Some(index) = found {
                        out[index].1 = cell;
                    } else {
                        if let Some(index) = &mut positions {
                            index.insert(key.clone(), out.len());
                        }
                        out.push((key, cell));
                    }
                }
                Ok(out)
            }
        }
        let pool = Pool::new();
        let entries = {
            let mut atoms = pool.0.lock().unwrap();
            let mut parser = serde_json::Deserializer::from_str(text);
            let entries = TopObjectSeed { atoms: &mut atoms }.deserialize(&mut parser)?;
            parser.end()?;
            entries
        };
        pool.finish_loading();
        Ok((pool, entries))
    }
}

fn number_key(mut value: u32, buffer: &mut [u8; 10]) -> &str {
    let mut start = buffer.len();
    loop {
        start -= 1;
        buffer[start] = b'0' + (value % 10) as u8;
        value /= 10;
        if value == 0 {
            break;
        }
    }
    std::str::from_utf8(&buffer[start..]).expect("numeric key is ASCII")
}
fn cache_weight(value: &Value) -> usize {
    let fixed = std::mem::size_of::<Value>();
    fixed
        + match value {
            Value::String(value) => value.capacity(),
            Value::Array(values) => {
                values.capacity() * fixed + values.iter().map(cache_weight).sum::<usize>()
            }
            Value::Object(values) => {
                values.len() * (fixed + std::mem::size_of::<String>() + 24) * 2
                    + values
                        .iter()
                        .map(|(key, value)| key.capacity() + cache_weight(value))
                        .sum::<usize>()
            }
            _ => 0,
        }
}

#[derive(Clone, Copy, Default)]
pub struct SliceSpan {
    start: u32,
    len: u32,
}

fn push_span_entries(entries: &[(u32, Cell)], atoms: &mut Atoms) -> SliceSpan {
    if entries.is_empty() {
        return SliceSpan::default();
    }
    let start = u32::try_from(atoms.obj_keys.len()).expect("Datacenter object arena limit");
    let len = u32::try_from(entries.len()).expect("Datacenter object length limit");
    atoms.obj_keys.reserve(entries.len());
    atoms.obj_vals.reserve(entries.len());
    for &(k, v) in entries {
        atoms.obj_keys.push(k);
        atoms.obj_vals.push(v);
    }
    SliceSpan { start, len }
}

fn expand_span(span: SliceSpan, atoms: &Atoms, out: &mut Map<String, Value>) {
    let (keys, vals) = atoms.obj_slice(span.start as usize, span.len as usize);
    for (&key, value) in keys.iter().zip(vals.iter()) {
        out.insert(
            atoms.names.get(key).to_owned(),
            value.materialize(atoms),
        );
    }
}

pub enum RowData {
    Packed {
        base: SliceSpan,
        extra: SliceSpan,
    },
    Shared(Attributes),
}
impl RowData {
    #[cfg(feature = "memory-profile")]
    pub fn memory_heap(&self, _seen: &mut HashSet<usize>) -> crate::metrics::ByteEstimate {
        match self {
            // Packed rows live in the contiguous Pool arena (counted once in Pool::memory_heap).
            Self::Packed { .. } => crate::metrics::ByteEstimate::default(),
            Self::Shared(value) => {
                let mut size = crate::metrics::json_map_heap(&value.lock().unwrap());
                size.add(crate::metrics::ByteEstimate::exact(
                    16 + std::mem::size_of::<Mutex<Map<String, Value>>>(),
                ));
                size
            }
        }
    }
    pub fn new(values: Map<String, Value>, pool: &Arc<Pool>) -> Self {
        let mut atoms = pool.0.lock().unwrap();
        let entries: Vec<(u32, Cell)> = values
            .into_iter()
            .map(|(key, value)| {
                let k = atoms.name(key);
                let v = Cell::pack(value, &mut atoms);
                (k, v)
            })
            .collect();
        let base = push_span_entries(&entries, &mut atoms);
        Self::Packed {
            base,
            extra: SliceSpan::default(),
        }
    }
    pub fn from_packed_fields(
        entries: &[(u32, Cell)],
        atoms: &mut Atoms,
    ) -> Self {
        let base = push_span_entries(entries, atoms);
        Self::Packed {
            base,
            extra: SliceSpan::default(),
        }
    }
    fn insert_cell_locked(
        base: SliceSpan,
        extra: &mut SliceSpan,
        name: u32,
        cell: Cell,
        atoms: &mut Atoms,
    ) {
        let bs = base.start as usize;
        let be = bs + base.len as usize;
        if let Some(pos) = atoms.obj_keys[bs..be].iter().position(|&id| id == name) {
            atoms.obj_vals[bs + pos] = cell;
            return;
        }
        let es = extra.start as usize;
        let ee = es + extra.len as usize;
        if let Some(pos) = atoms.obj_keys[es..ee].iter().position(|&id| id == name) {
            atoms.obj_vals[es + pos] = cell;
            return;
        }
        if extra.len == 0 {
            extra.start = u32::try_from(atoms.obj_keys.len()).expect("Datacenter object arena limit");
            extra.len = 1;
            atoms.obj_keys.push(name);
            atoms.obj_vals.push(cell);
        } else if ee == atoms.obj_keys.len() {
            atoms.obj_keys.push(name);
            atoms.obj_vals.push(cell);
            extra.len += 1;
        } else {
            let new_start =
                u32::try_from(atoms.obj_keys.len()).expect("Datacenter object arena limit");
            let new_len = extra.len + 1;
            atoms.obj_keys.reserve(new_len as usize);
            atoms.obj_vals.reserve(new_len as usize);
            for i in es..ee {
                let k = atoms.obj_keys[i];
                let v = atoms.obj_vals[i];
                atoms.obj_keys.push(k);
                atoms.obj_vals.push(v);
            }
            atoms.obj_keys.push(name);
            atoms.obj_vals.push(cell);
            extra.start = new_start;
            extra.len = new_len;
        }
    }
    pub fn insert(&mut self, key: &str, value: Value, pool: &Pool) {
        if let Self::Shared(values) = self { values.lock().unwrap().insert(key.into(),value); return; }
        let cell = Cell::pack(value,&mut pool.0.lock().unwrap());
        self.insert_packed(key,cell,pool);
    }
    pub fn insert_packed(&mut self, key: &str, cell: Cell, pool: &Pool) {
        match self {
            Self::Shared(values) => {
                let value=cell.expand_in(pool);
                values.lock().unwrap().insert(key.into(), value);
            }
            Self::Packed { base, extra } => {
                let mut atoms = pool.0.lock().unwrap();
                let name = atoms.name_ref(key);
                Self::insert_cell_locked(*base, extra, name, cell, &mut atoms);
            }
        }
    }
    pub fn shared(&mut self,pool:&Pool) -> Attributes {
        if let Self::Packed { base, extra } = self {
            let values = Self::expand(*base, *extra, pool);
            *self = Self::Shared(Arc::new(Mutex::new(values)));
        }
        match self {
            Self::Shared(value) => value.clone(),
            Self::Packed { .. } => unreachable!(),
        }
    }
    fn expand(base: SliceSpan, extra: SliceSpan, pool: &Pool) -> Map<String, Value> {
        let atoms = pool.0.lock().unwrap();
        let mut values = Map::new();
        expand_span(base, &atoms, &mut values);
        expand_span(extra, &atoms, &mut values);
        values
    }
    /// Streams a row that nobody has asked for yet directly as JSON bytes, without
    /// allocating a `serde_json::Map<String, Value>`. Returns `false` if already opened.
    pub fn write_unopened_json(
        &self,
        atoms: &Atoms,
        out: &mut Vec<u8>,
    ) -> std::io::Result<bool> {
        let Self::Packed { base, extra } = self else {
            return Ok(false);
        };
        out.push(b'{');
        let mut first = true;
        for span in [*base, *extra] {
            let (keys, vals) = atoms.obj_slice(span.start as usize, span.len as usize);
            for (&key, value) in keys.iter().zip(vals.iter()) {
                if !first {
                    out.push(b',');
                }
                first = false;
                serde_json::to_writer(&mut *out, atoms.names.get(key))
                    .map_err(std::io::Error::other)?;
                out.push(b':');
                value.write_json(atoms, out)?;
            }
        }
        out.push(b'}');
        Ok(true)
    }
    /// A copy of a row that nobody has asked for yet.
    pub fn unopened(&self, pool: &Pool) -> Option<Map<String, Value>> {
        match self {
            Self::Packed { base, extra } => Some(Self::expand(*base, *extra, pool)),
            Self::Shared(_) => None,
        }
    }
    #[cfg(feature = "memory-profile")]
    pub fn profile(&self,pool:&Pool, stats: &mut crate::metrics::JsonStats) -> bool {
        match self {
            Self::Shared(values) => {
                for (key, value) in values.lock().unwrap().iter() {
                    stats.key(key);
                    stats.value(value);
                }
                true
            }
            Self::Packed { base, extra } => {
                let atoms = pool.0.lock().unwrap();
                for span in [*base, *extra] {
                    let (keys, vals) = atoms.obj_slice(span.start as usize, span.len as usize);
                    for (&key, value) in keys.iter().zip(vals.iter()) {
                        stats.key(&atoms.names.get(key));
                        value.profile(&atoms, stats);
                    }
                }
                false
            }
        }
    }
}
/// Standalone row handle for profiling and callers that retain individual rows.
#[allow(dead_code)]
pub struct Row {
    data: RowData,
    pool: Arc<Pool>,
}
#[allow(dead_code)]
impl Row {
    pub fn new(values: Map<String, Value>, pool: &Arc<Pool>) -> Self {
        Self {
            data: RowData::new(values, pool),
            pool: pool.clone(),
        }
    }
    pub fn shared(&mut self) -> Attributes {
        self.data.shared(&self.pool)
    }
    pub fn insert(&mut self, key: &str, value: Value) {
        self.data.insert(key, value, &self.pool)
    }
    #[cfg(feature = "memory-profile")]
    pub fn memory_heap(&self, seen: &mut HashSet<usize>) -> crate::metrics::ByteEstimate {
        self.data.memory_heap(seen)
    }
    #[cfg(feature = "memory-profile")]
    pub fn profile(&self, stats: &mut crate::metrics::JsonStats) -> bool {
        self.data.profile(&self.pool, stats)
    }
    #[cfg(feature = "memory-profile")]
    pub fn cell_bytes() -> usize {
        std::mem::size_of::<Cell>()
    }
    #[cfg(feature = "memory-profile")]
    pub fn entry_bytes() -> usize {
        std::mem::size_of::<u32>() + std::mem::size_of::<Cell>()
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn packed_cell_boundaries_and_float_bits() {
        let pool = Pool::new();
        let values = json!([i64::MIN,i64::MAX,u64::MAX,-(1i64<<59)-1,-(1i64<<59),
            (1u64<<60)-1,1u64<<60,0.10000000000000002,0.0,-0.0,"", "\u{96ea}", {"b":[2,1],"a":false}]);
        let cell = Cell::pack(values.clone(), &mut pool.0.lock().unwrap());
        pool.finish_loading();
        let result = cell.expand_in(&pool);
        assert_eq!(result.to_string(),values.to_string());
        for i in 7..=9 {assert_eq!(result[i].as_f64().unwrap().to_bits(),values[i].as_f64().unwrap().to_bits());}
        assert_eq!(std::mem::size_of::<Cell>(),8);
    }
    #[test]
    fn frozen_cache_is_bounded_owned_and_invalidated_after_table_replacement() {
        let mut rows = Map::new();
        for id in 0..300 {
            rows.insert(id.to_string(), json!({"id":id,"text":"same"}));
        }
        let mut frozen = FrozenDocument::new(json!({"loaded":true,"rows":rows}));
        for id in 0..300 {
            assert_eq!(frozen.get("rows", &id.to_string()).unwrap()["id"], id);
        }
        assert!(frozen.hot.len() <= 128);
        assert!(frozen.hot_bytes <= 4 * 1024 * 1024);
        let first = frozen.get_shared("rows", "0").unwrap();
        let second = frozen.get_shared("rows", "0").unwrap();
        assert!(Arc::ptr_eq(&first, &second));
        let mut owned = frozen.get("rows", "0").unwrap();
        owned["text"] = json!("caller mutation");
        assert_eq!(frozen.get("rows", "0").unwrap()["text"], "same");
        frozen.replace_table("rows", json!({"0":{"id":0,"text":"late update"}}));
        assert_eq!(frozen.get("rows", "0").unwrap()["text"], "late update");
        assert!(frozen.get("rows", "299").is_none());
    }
    #[test]
    fn streaming_prototype_matches_value_parser_and_rejects_malformed_input() {
        let Some(reference) =
            toolbox_core::test_env::docs_json("native-prediction-data-reference.json")
        else {
            return;
        };
        for name in ["initial", "final", "answers"] {
            let bytes = serde_json::to_vec(&reference[name]).unwrap();
            let packed = FrozenDocument::from_json_slice(&bytes).unwrap();
            assert_eq!(serde_json::to_vec(&packed.snapshot()).unwrap(), bytes);
        }
        for bytes in [
            br#"{"loaded":true,"rows":{"a":{"x":18446744073709551615,"y":-9223372036854775808,"f":-0.0,"e":1e-99,"s":"\u03b1\u0000"}}}"#
                .as_slice(),
            br#"{"z":1,"a":2,"z":3}"#.as_slice(),
        ] {
            let expected: Value = serde_json::from_slice(bytes).unwrap();
            let packed = FrozenDocument::from_json_slice(bytes).unwrap();
            assert_eq!(
                serde_json::to_vec(&packed.snapshot()).unwrap(),
                serde_json::to_vec(&expected).unwrap()
            );
        }
        for bytes in [
            b"{\"x\":".as_slice(),
            b"[1,]".as_slice(),
            b"{\"x\":1e400}".as_slice(),
            b"{} garbage".as_slice(),
        ] {
            assert!(FrozenDocument::from_json_slice(bytes).is_err());
            assert!(serde_json::from_slice::<Value>(bytes).is_err());
        }
    }
    #[test]
    fn packed_roundtrip_keeps_exact_numbers_text_nested_order_and_shared_mutations() {
        let pool = Pool::new();
        let value = json!({"id":u64::MAX,"signed":i64::MIN,"fraction":0.10000000000000002,"text":"α\u{0}日本語","empty":[],"unknown":{"z":true,"a":null},"effects":[{"type":1,"value":"same"}]});
        let mut row = Row::new(value.as_object().unwrap().clone(), &pool);
        row.insert("name", json!("before lookup"));
        pool.finish_loading();
        let first = row.shared();
        let mut expected = value.as_object().unwrap().clone();
        expected.insert("name".into(), json!("before lookup"));
        assert_eq!(*first.lock().unwrap(), expected);
        assert_eq!(
            first.lock().unwrap().keys().collect::<Vec<_>>(),
            expected.keys().collect::<Vec<_>>()
        );
        assert!(Arc::ptr_eq(&first, &row.shared()));
        first
            .lock()
            .unwrap()
            .insert("custom".into(), json!("module write"));
        drop(first);
        row.insert("name", json!("localized later"));
        let again = row.shared();
        assert_eq!(again.lock().unwrap()["custom"], "module write");
        assert_eq!(again.lock().unwrap()["name"], "localized later");
    }
    #[test]
    fn repeated_strings_are_shared_and_lookup_cleanup_drops_dedup_index() {
        let pool = Pool::new();
        let mut first = Row::new(json!({"a":"same"}).as_object().unwrap().clone(), &pool);
        let mut second = Row::new(json!({"a":"same"}).as_object().unwrap().clone(), &pool);
        {
            let atoms = pool.0.lock().unwrap();
            assert_eq!(atoms.texts.len(), 2); // "" + "same"
            assert_eq!(atoms.texts.get(1), "same");
            assert!(!atoms.text_heads.is_empty());
        }
        pool.finish_loading();
        {
            let atoms = pool.0.lock().unwrap();
            assert!(atoms.text_heads.is_empty());
            assert!(atoms.text_next.is_empty());
        }
        first.shared();
        second.shared();
        first.insert("late", json!("new"));
        assert_eq!(first.shared().lock().unwrap()["late"], "new");
        first
            .shared()
            .lock()
            .unwrap()
            .insert("a".into(), json!("changed in one row"));
        assert_eq!(
            second.shared().lock().unwrap()["a"],
            "same",
            "Interning must not alias mutable values between rows"
        );
    }
    #[test]
    fn frozen_knockdown_lookup_matches_integer_and_float_reaction_ids() {
        let frozen = FrozenDocument::new(json!({
            "loaded": true,
            "knockdownInfo": {
                "1": [40100, 40101.0],
                "3": [40200.0]
            }
        }));
        assert!(frozen.is_knockdown(1, 40100));
        assert!(frozen.is_knockdown(1, 40101));
        assert!(frozen.is_knockdown(3, 40200));
        assert!(!frozen.is_knockdown(1, 40200));
        assert!(!frozen.is_knockdown(2, 40100));
    }
    #[test]
    fn cell_truthy_and_non_finite_float_parity() {
        let pool = Pool::new();
        let mut atoms = pool.0.lock().unwrap();
        let cases = [
            json!(null),
            json!(false),
            json!(true),
            json!(0),
            json!(1),
            json!(-1),
            json!(i64::MIN),
            json!(i64::MAX),
            json!(u64::MAX),
            json!(-(1i64 << 59) - 1),
            json!(-(1i64 << 59)),
            json!((1u64 << 60) - 1),
            json!(1u64 << 60),
            json!(0.0),
            json!(-0.0),
            json!(0.10000000000000002),
            json!(""),
            json!("0"),
            json!("false"),
            json!("α"),
            json!([]),
            json!([1]),
            json!({}),
            json!({"a": 1}),
        ];
        fn expected_truthy(value: &Value) -> bool {
            match value {
                Value::Null => false,
                Value::Bool(value) => *value,
                Value::Number(value) => value.as_f64().is_some_and(|value| value != 0.0),
                Value::String(value) => !value.is_empty(),
                _ => true,
            }
        }
        for val in cases {
            let cell = Cell::pack(val.clone(), &mut atoms);
            assert_eq!(
                cell.truthy(),
                expected_truthy(&val),
                "truthy mismatch for {val}"
            );
            assert_eq!(cell.materialize(&atoms).to_string(), val.to_string());
        }
        // Non-finite floats must map to NULL (falsy) and never enter atoms.floats.
        for non_finite in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            let cell = Cell::float(non_finite, &mut atoms);
            assert!(cell == Cell::NULL);
            assert!(!cell.truthy());
        }
        assert!(atoms.floats.iter().all(|f| f.is_finite() && *f != 0.0));
    }
}
