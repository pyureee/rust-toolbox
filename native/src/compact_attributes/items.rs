use super::{streaming, Atoms, Attributes, Cell, Map, Pool, Value};
use indexmap::{IndexMap, IndexSet};
use std::sync::{Arc, Mutex};

#[derive(Clone, Copy)]
struct Span {
    offset: u32,
    layout: u32,
}

enum Item {
    Cold { base: Span, localized: Option<Span> },
    Shared(Attributes),
}

/// Ordered field layouts shared across item rows, with values stored contiguously.
/// The numeric ID is already the index key, so its slot requires no Cell.
#[derive(Default)]
pub(crate) struct ItemRows {
    rows: IndexMap<u64, Item>,
    cold: Vec<(u64, Span, Option<Span>)>,
    layouts: IndexSet<Box<[u32]>>,
    values: Vec<Cell>,
}

impl ItemRows {
    fn layout_id(&mut self, keys: &[u32]) -> u32 {
        let layout = self
            .layouts
            .get_index_of(keys)
            .unwrap_or_else(|| self.layouts.insert_full(Box::from(keys)).0);
        u32::try_from(layout).expect("Item field-layout limit")
    }

    fn pack(&mut self, attributes: Map<String, Value>, pool: &Pool) -> Span {
        let mut atoms = pool.0.lock().unwrap();
        let offset = u32::try_from(self.values.len()).expect("Item cell limit");
        let mut keys = Vec::with_capacity(attributes.len());
        for (key, value) in attributes {
            let is_id = key == "id";
            keys.push(atoms.name(key));
            if !is_id {
                self.values.push(Cell::pack(value, &mut atoms));
            }
        }
        let layout = self.layout_id(&keys);
        Span { offset, layout }
    }

    pub(crate) fn insert(&mut self, id: u64, attributes: Map<String, Value>, pool: &Pool) {
        // Duplicate IDs previously replaced the entire record. Preserve any already-issued handle.
        let _ = self.get(id, pool);
        self.append(id, attributes, pool);
    }

    fn append(&mut self, id: u64, attributes: Map<String, Value>, pool: &Pool) {
        let base = self.pack(attributes, pool);
        self.rows.insert(
            id,
            Item::Cold {
                base,
                localized: None,
            },
        );
    }

    pub(crate) fn insert_node(&mut self, mut node: Value, pool: &Pool) -> anyhow::Result<()> {
        use anyhow::Context;
        let attributes = node
            .get_mut("attributes")
            .and_then(Value::as_object_mut)
            .map(std::mem::take)
            .context("Missing game-data attributes")?;
        let id = attributes
            .get("id")
            .and_then(Value::as_u64)
            .context("Missing numeric game-data ID")?;
        self.insert(id, attributes, pool);
        Ok(())
    }

    /// Stream `/ItemData/Item/` directly into compact `Cell`s without ever
    /// constructing intermediate `serde_json::Value` maps.
    pub(crate) fn from_reply(
        data: &serde_json::value::RawValue,
        pool: &Pool,
    ) -> serde_json::Result<Self> {
        use serde::de::{DeserializeSeed, Error, IgnoredAny, MapAccess, SeqAccess, Visitor};

        struct AttrsSeed<'a> {
            atoms: &'a mut Atoms,
            id_token: u32,
            keys: &'a mut Vec<u32>,
            vals: &'a mut Vec<Cell>,
        }
        impl<'de> DeserializeSeed<'de> for AttrsSeed<'_> {
            type Value = Option<u64>;
            fn deserialize<D: serde::Deserializer<'de>>(
                self,
                de: D,
            ) -> Result<Self::Value, D::Error> {
                de.deserialize_map(self)
            }
        }
        impl<'de> Visitor<'de> for AttrsSeed<'_> {
            type Value = Option<u64>;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("an item attributes map")
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                let mut id = None;
                let keys = self.keys;
                keys.clear();
                let vals = self.vals;
                vals.clear();
                while let Some(name) = map.next_key_seed(streaming::Name(self.atoms))? {
                    let cell = map.next_value_seed(streaming::Seed { atoms: self.atoms })?;
                    if name == self.id_token {
                        id = match cell.view(self.atoms) {
                            super::CellValue::UInt(v) => Some(v),
                            super::CellValue::Int(v) if v >= 0 => Some(v as u64),
                            _ => None,
                        };
                        if !keys.contains(&name) {
                            keys.push(name);
                        }
                    } else if let Some(pos) = keys.iter().position(|&k| k == name) {
                        let id_before = keys[..pos].contains(&self.id_token);
                        let val_idx = if id_before { pos - 1 } else { pos };
                        vals[val_idx] = cell;
                    } else {
                        keys.push(name);
                        vals.push(cell);
                    }
                }
                Ok(id)
            }
        }

        struct NodeSeed<'a> {
            atoms: &'a mut Atoms,
            id_token: u32,
            keys: &'a mut Vec<u32>,
            vals: &'a mut Vec<Cell>,
        }
        impl<'de> DeserializeSeed<'de> for NodeSeed<'_> {
            type Value = u64;
            fn deserialize<D: serde::Deserializer<'de>>(
                self,
                de: D,
            ) -> Result<Self::Value, D::Error> {
                de.deserialize_map(self)
            }
        }
        impl<'de> Visitor<'de> for NodeSeed<'_> {
            type Value = u64;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("an item node object")
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                let mut attrs = None;
                while let Some(key) = map.next_key::<std::borrow::Cow<'de, str>>()? {
                    if key == "attributes" {
                        attrs = Some(map.next_value_seed(AttrsSeed {
                            atoms: self.atoms,
                            id_token: self.id_token,
                            keys: self.keys,
                            vals: self.vals,
                        })?);
                    } else {
                        let _ = map.next_value::<IgnoredAny>()?;
                    }
                }
                let id =
                    attrs.ok_or_else(|| A::Error::custom("Missing game-data attributes"))?;
                let id = id.ok_or_else(|| A::Error::custom("Missing numeric game-data ID"))?;
                Ok(id)
            }
        }

        struct Rows<'a>(&'a Pool);
        impl<'de> DeserializeSeed<'de> for Rows<'_> {
            type Value = ItemRows;
            fn deserialize<D: serde::Deserializer<'de>>(self, de: D) -> Result<ItemRows, D::Error> {
                de.deserialize_seq(self)
            }
        }
        impl<'de> Visitor<'de> for Rows<'_> {
            type Value = ItemRows;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("an array of client item records")
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<ItemRows, A::Error> {
                let mut rows = ItemRows::default();
                let mut atoms = self.0.0.lock().unwrap();
                let id_token = atoms.name_ref("id");
                let mut keys = Vec::new();
                let mut vals = Vec::new();
                while let Some(id) = seq.next_element_seed(NodeSeed {
                    keys: &mut keys,
                    vals: &mut vals,
                    atoms: &mut atoms,
                    id_token,
                })? {
                    let offset = u32::try_from(rows.values.len()).expect("Item cell limit");
                    rows.values.extend_from_slice(&vals);
                    let layout = rows.layout_id(&keys);
                    rows.rows.insert(
                        id,
                        Item::Cold {
                            base: Span { offset, layout },
                            localized: None,
                        },
                    );
                }
                Ok(rows)
            }
        }
        let mut parser = serde_json::Deserializer::from_str(data.get());
        let rows = Rows(pool).deserialize(&mut parser)?;
        parser.end()?;
        Ok(rows)
    }

    pub(crate) fn localize_batch(
        &mut self,
        entries: Vec<streaming::LocalizedText>,
        pool: &Pool,
    ) {
        let mut atoms = pool.0.lock().unwrap();
        let name_key = atoms.name_ref("name");
        let tooltip_key = atoms.name_ref("tooltip");
        let mut fallback: Vec<(u64, Option<Cell>, Option<Cell>)> = Vec::new();
        for entry in entries {
            if entry.name.is_none() && entry.tooltip.is_none() {
                continue;
            }
            let Some(row) = self.rows.get(&entry.id) else {
                if !self.cold.is_empty()
                    && self
                        .cold
                        .binary_search_by_key(&entry.id, |r| r.0)
                        .is_ok()
                {
                    fallback.push((entry.id, entry.name, entry.tooltip));
                }
                continue;
            };
            if let Item::Cold {
                base,
                localized: None,
            } = row
            {
                let base_keys = &self.layouts[base.layout as usize];
                let overlaps = (entry.name.is_some() && base_keys.contains(&name_key))
                    || (entry.tooltip.is_some() && base_keys.contains(&tooltip_key));
                if !overlaps {
                    let offset = u32::try_from(self.values.len()).expect("Item cell limit");
                    let mut keys = Vec::with_capacity(2);
                    if let Some(name) = entry.name {
                        keys.push(name_key);
                        self.values.push(name);
                    }
                    if let Some(tooltip) = entry.tooltip {
                        keys.push(tooltip_key);
                        self.values.push(tooltip);
                    }
                    let layout = self.layout_id(&keys);
                    if let Some(Item::Cold { localized, .. }) = self.rows.get_mut(&entry.id) {
                        *localized = Some(Span { offset, layout });
                    }
                    continue;
                }
            }
            fallback.push((entry.id, entry.name, entry.tooltip));
        }
        drop(atoms);
        for (id, name, tooltip) in fallback {
            let mut map = Map::new();
            if let Some(v) = name {
                map.insert("string".into(), v.expand_in(pool));
            }
            if let Some(v) = tooltip {
                map.insert("toolTip".into(), v.expand_in(pool));
            }
            self.localize(id, map, pool);
        }
    }

    pub(crate) fn localize(&mut self, id: u64, mut attributes: Map<String, Value>, pool: &Pool) {
        let mut localized = Map::new();
        for (source, destination) in [("string", "name"), ("toolTip", "tooltip")] {
            if let Some(value) = attributes.remove(source) {
                localized.insert(destination.into(), value);
            }
        }
        if localized.is_empty() {
            return;
        }
        if let Some(Item::Cold {
            base,
            localized: None,
        }) = self.rows.get(&id)
        {
            let atoms = pool.0.lock().unwrap();
            let overlaps = self.layouts[base.layout as usize]
                .iter()
                .any(|key| localized.contains_key(atoms.names.get(*key)));
            drop(atoms);
            if !overlaps {
                let span = self.pack(localized, pool);
                if let Some(Item::Cold { localized, .. }) = self.rows.get_mut(&id) {
                    *localized = Some(span);
                }
                return;
            }
        }
        if let Some(shared) = self.get(id, pool) {
            shared.lock().unwrap().extend(localized);
        }
    }

    fn read_span(
        &self,
        span: Span,
        id: u64,
        atoms: &super::Atoms,
        values: &mut Map<String, Value>,
    ) {
        let mut cells = self.values[span.offset as usize..].iter();
        for key in self.layouts[span.layout as usize].iter() {
            let key = atoms.names.get(*key);
            let value = if key == "id" {
                Value::from(id)
            } else {
                cells.next().expect("Item layout matches its cells").expand(atoms)
            };
            values.insert(key.to_string(), value);
        }
    }

    pub(crate) fn get(&mut self, id: u64, pool: &Pool) -> Option<Attributes> {
        if let Some(Item::Shared(shared)) = self.rows.get(&id) {
            return Some(shared.clone());
        }
        let values = self.unopened(id, pool)?;
        Some(self.open(id, values))
    }

    /// From now on everyone who asks for this row gets the same one.
    pub(crate) fn open(&mut self, id: u64, values: Map<String, Value>) -> Attributes {
        let shared = Arc::new(Mutex::new(values));
        self.rows.insert(id, Item::Shared(shared.clone()));
        shared
    }

    fn write_span_json(
        &self,
        span: Span,
        id: u64,
        atoms: &super::Atoms,
        out: &mut Vec<u8>,
        first: &mut bool,
    ) -> std::io::Result<()> {
        let mut cells = self.values[span.offset as usize..].iter();
        for key in self.layouts[span.layout as usize].iter() {
            if !*first {
                out.push(b',');
            }
            *first = false;
            let key = atoms.names.get(*key);
            serde_json::to_writer(&mut *out, key).map_err(std::io::Error::other)?;
            out.push(b':');
            if key == "id" {
                serde_json::to_writer(&mut *out, &id).map_err(std::io::Error::other)?;
            } else {
                cells
                    .next()
                    .expect("Item layout matches its cells")
                    .write_json(atoms, out)?;
            }
        }
        Ok(())
    }

    /// Streams an unopened item row directly as JSON without allocating a `Map<String, Value>`.
    pub(crate) fn write_unopened_json(
        &self,
        id: u64,
        atoms: &super::Atoms,
        out: &mut Vec<u8>,
    ) -> std::io::Result<bool> {
        let (base, localized) = match self.rows.get(&id) {
            Some(Item::Shared(_)) => return Ok(false),
            Some(Item::Cold { base, localized }) => (*base, *localized),
            None => {
                let Ok(index) = self.cold.binary_search_by_key(&id, |row| row.0) else {
                    return Ok(false);
                };
                let (_, base, localized) = self.cold[index];
                (base, localized)
            }
        };
        out.push(b'{');
        let mut first = true;
        self.write_span_json(base, id, atoms, out, &mut first)?;
        if let Some(span) = localized {
            self.write_span_json(span, id, atoms, out, &mut first)?;
        }
        out.push(b'}');
        Ok(true)
    }

    /// A copy of a row that nobody has asked for yet.
    pub(crate) fn unopened(&self, id: u64, pool: &Pool) -> Option<Map<String, Value>> {
        let (base, localized) = match self.rows.get(&id) {
            Some(Item::Shared(_)) => return None,
            Some(Item::Cold { base, localized }) => (*base, *localized),
            None => {
                let index = self.cold.binary_search_by_key(&id, |row| row.0).ok()?;
                let (_, base, localized) = self.cold[index];
                (base, localized)
            }
        };
        let atoms = pool.0.lock().unwrap();
        let mut values = Map::new();
        self.read_span(base, id, &atoms, &mut values);
        if let Some(span) = localized {
            self.read_span(span, id, &atoms, &mut values);
        }
        Some(values)
    }

    /// The rows that nobody had asked for when loading finished, sorted.
    pub(crate) fn cold_ids(&self) -> Vec<u64> {
        self.cold.iter().map(|row| row.0).collect()
    }

    /// Keeps only the rows that someone has asked for.
    pub(crate) fn drop_cold(&mut self) {
        self.cold = Vec::new();
        self.layouts = IndexSet::new();
        self.values = Vec::new();
    }

    pub(crate) fn finish_loading(&mut self) {
        if !self.rows.is_empty() {
            self.cold.retain(|row| !self.rows.contains_key(&row.0));
            let loading = std::mem::take(&mut self.rows);
            self.cold.reserve(loading.len());
            for (id,item) in loading {
                match item {
                    Item::Cold {base,localized} => self.cold.push((id,base,localized)),
                    Item::Shared(_) => { self.rows.insert(id,item); }
                }
            }
            self.cold.sort_unstable_by_key(|row| row.0);
            self.cold.shrink_to_fit();
        }
        self.rows.shrink_to_fit();
        self.layouts.shrink_to_fit();
        self.values.shrink_to_fit();
    }

    #[cfg(feature = "memory-profile")]
    pub(crate) fn memory_stats(
        &self,
        seen: &mut std::collections::HashSet<usize>,
    ) -> (usize, crate::memory_profile::ByteEstimate) {
        use crate::memory_profile::{index_storage, json_map_heap, ByteEstimate};
        use std::mem::size_of;
        let mut bytes = ByteEstimate::exact(
            index_storage::<u64, Item>(self.rows.capacity()) + self.cold.capacity() * size_of::<(u64, Span, Option<Span>)>()
                + index_storage::<Box<[u32]>, ()>(self.layouts.capacity())
                + self
                    .layouts
                    .iter()
                    .map(|layout| std::mem::size_of_val(layout.as_ref()))
                    .sum::<usize>()
                + self.values.capacity() * size_of::<Cell>()
                + self
                    .values
                    .iter()
                    .map(|cell| cell.heap(seen))
                    .sum::<usize>(),
        );
        let mut expanded = 0;
        for row in self.rows.values() {
            if let Item::Shared(value) = row {
                expanded += 1;
                bytes.add(ByteEstimate::exact(
                    16 + size_of::<Mutex<Map<String, Value>>>(),
                ));
                bytes.add(json_map_heap(&value.lock().unwrap()));
            }
        }
        (expanded, bytes)
    }

    #[cfg(feature = "memory-profile")]
    pub(crate) fn profile(&self, expanded: usize) -> Value {
        let count = self.cold.len() + self.rows.keys().filter(|id| self.cold.binary_search_by_key(*id, |r| r.0).is_err()).count();
        serde_json::json!({
            "rows": count, "expanded": expanded, "packed": count - expanded,
            "layouts": self.layouts.len(), "cells": self.values.len(), "cell_capacity": self.values.capacity(),
            "row_bytes": std::mem::size_of::<Item>()
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn streamed_and_value_items_keep_localization_order_shapes_and_shared_edits() {
        let source = json!([
            {"attributes":{"rareGrade":null,"id":u64::MAX,"extra":{"v":[true,1.25]},"name":"old"}},
            {"attributes":{"id":2,"rareGrade":3}},
            {"attributes":{"id":3,"extra":"different layout"}}
        ]);
        let raw = serde_json::value::to_raw_value(&source).unwrap();
        let pool = Pool::new();
        let mut streamed = ItemRows::from_reply(&raw, &pool).unwrap();
        let mut baseline = IndexMap::new();
        for node in source.as_array().unwrap() {
            let row = node["attributes"].as_object().unwrap().clone();
            baseline.insert(
                row["id"].as_u64().unwrap(),
                super::super::Row::new(row, &pool),
            );
        }
        let already_open = streamed.get(2, &pool).unwrap();
        for (id, localization) in [
            (u64::MAX, json!({"string":"Localized","toolTip":"Tooltip"})),
            (2, json!({"string":"New","toolTip":null})),
            (3, json!({"string":"Cold"})),
            (3, json!({"toolTip":"Second update"})),
        ] {
            let row = baseline.get_mut(&id).unwrap();
            let localization = localization.as_object().unwrap().clone();
            for (key, name) in [("string", "name"), ("toolTip", "tooltip")] {
                if let Some(value) = localization.get(key) {
                    row.insert(name, value.clone());
                }
            }
            streamed.localize(id, localization, &pool);
        }
        streamed.finish_loading();
        pool.finish_loading();
        for (id, row) in &mut baseline {
            let expected = row.shared();
            let actual = streamed.get(*id, &pool).unwrap();
            assert_eq!(
                serde_json::to_vec(&*actual.lock().unwrap()).unwrap(),
                serde_json::to_vec(&*expected.lock().unwrap()).unwrap()
            );
        }
        let reopened = streamed.get(2, &pool).unwrap();
        assert!(Arc::ptr_eq(&already_open, &reopened));
        reopened
            .lock()
            .unwrap()
            .insert("edit".into(), Value::Bool(true));
        assert_eq!(already_open.lock().unwrap()["edit"], true);
        assert!(streamed.get(4, &pool).is_none());
    }

    #[test]
    fn strsheet_streaming_and_post_finish_localize_batch_parity() {
        use crate::compact_attributes::streaming::parse_strsheet_reply;
        let items_json = json!([
            {"attributes":{"id":10,"rareGrade":1}},
            {"attributes":{"id":20,"rareGrade":2,"name":"BaseName"}},
            {"attributes":{"id":30,"rareGrade":3}}
        ]);
        let strsheet_json = json!([
            {"attributes":{"id":10,"string":"Ten","toolTip":"TenTip"}},
            {"attributes":{"id":20,"string":"OverrideName","toolTip":"TwentyTip"}},
            {"attributes":{"id":999,"string":"UnknownItem"}}
        ]);
        let items_raw = serde_json::value::to_raw_value(&items_json).unwrap();
        let strsheet_raw = serde_json::value::to_raw_value(&strsheet_json).unwrap();
        let pool = Pool::new();
        let mut rows = ItemRows::from_reply(&items_raw, &pool).unwrap();
        let entries = parse_strsheet_reply(&strsheet_raw, "string", "toolTip", &pool).unwrap();
        assert_eq!(entries.len(), 3);
        rows.localize_batch(entries, &pool);
        rows.finish_loading();

        // Post-finish_loading localize_batch must still update cold rows cleanly.
        let late_json = json!([
            {"attributes":{"id":30,"string":"LateThirty","toolTip":"LateTip"}}
        ]);
        let late_raw = serde_json::value::to_raw_value(&late_json).unwrap();
        let late_entries = parse_strsheet_reply(&late_raw, "string", "toolTip", &pool).unwrap();
        rows.localize_batch(late_entries, &pool);
        pool.finish_loading();

        let r10 = rows.get(10, &pool).unwrap();
        assert_eq!(r10.lock().unwrap()["name"], "Ten");
        assert_eq!(r10.lock().unwrap()["tooltip"], "TenTip");
        let r20 = rows.get(20, &pool).unwrap();
        assert_eq!(r20.lock().unwrap()["name"], "OverrideName");
        assert_eq!(r20.lock().unwrap()["tooltip"], "TwentyTip");
        let r30 = rows.get(30, &pool).unwrap();
        assert_eq!(r30.lock().unwrap()["name"], "LateThirty");
        assert_eq!(r30.lock().unwrap()["tooltip"], "LateTip");
        assert!(rows.get(999, &pool).is_none());
    }

    #[cfg(feature = "memory-profile")]
    #[test]
    fn report_item_layout_and_lookup_cost_against_previous_cache() {
        use std::{collections::HashSet, hint::black_box, time::Instant};
        const COUNT: u64 = 124_504;
        fn attributes(id: u64) -> Map<String, Value> {
            let Value::Object(row) = json!({"id":id,"combatItemType":1,"rareGrade":3}) else {
                unreachable!()
            };
            row
        }
        fn localization(id: u64) -> Map<String, Value> {
            let Value::Object(row) = json!({"string":format!("Item {}",id%20_000),"toolTip":format!("Description {}",id%5_000)})
            else {
                unreachable!()
            };
            row
        }
        let pool = Pool::new();
        let mut old = IndexMap::new();
        for id in 0..COUNT {
            old.insert(id, super::super::Row::new(attributes(id), &pool));
        }
        for (id, item) in &mut old {
            for (key, value) in localization(*id) {
                item.insert(if key == "string" { "name" } else { "tooltip" }, value);
            }
        }
        pool.finish_loading();
        let mut seen = HashSet::new();
        let mut old_bytes = super::super::super::memory_profile::ByteEstimate::exact(
            pool.memory_heap(&mut seen)
                + crate::memory_profile::index_storage::<u64, super::super::Row>(old.capacity()),
        );
        for row in old.values() {
            old_bytes.add(row.memory_heap(&mut seen));
        }
        let before = Instant::now();
        for id in (0..COUNT).step_by(127) {
            black_box(old.get_mut(&id).unwrap().shared());
        }
        let old_lookup = before.elapsed();
        drop(old);

        let pool = Pool::new();
        let mut new = ItemRows::default();
        for id in 0..COUNT {
            new.insert(id, attributes(id), &pool);
        }
        for id in 0..COUNT {
            new.localize(id, localization(id), &pool);
        }
        new.finish_loading();
        pool.finish_loading();
        seen.clear();
        let (_, mut new_bytes) = new.memory_stats(&mut seen);
        new_bytes.add(crate::memory_profile::ByteEstimate::exact(
            pool.memory_heap(&mut seen),
        ));
        let before = Instant::now();
        for id in (0..COUNT).step_by(127) {
            black_box(new.get(id, &pool).unwrap());
        }
        let new_lookup = before.elapsed();
        println!(
            "synthetic item rows {COUNT}: old {} bytes ({old_lookup:?} lookups), new {} bytes ({new_lookup:?} lookups)",
            old_bytes.json()["typical_spare_layout_bytes"],
            new_bytes.json()["typical_spare_layout_bytes"]
        );
        assert!(
            new_bytes.json()["typical_spare_layout_bytes"]
                .as_u64()
                .unwrap()
                < old_bytes.json()["typical_spare_layout_bytes"]
                    .as_u64()
                    .unwrap()
        );
    }
}
