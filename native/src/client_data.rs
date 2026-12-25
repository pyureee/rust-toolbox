//! Client-wide game-state data cache, populated through the real dcquery wire.
pub use crate::compact_attributes::Attributes;
use crate::compact_attributes::{Archive, ItemRows, Pool, RowData, BLOCK};
use crate::{
    query::{Broker, Request, Ticket},
    runtime::{Owner, Runtime, Scope},
};
use anyhow::{Context, Result};
use indexmap::IndexMap;
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};
struct Cache {
    pool: Arc<Pool>,
    users: IndexMap<u64, RowData>,
    items: ItemRows,
    continents: IndexMap<u64, RowData>,
    abnormalities: IndexMap<u64, RowData>,
    /// Where items and abnormalities go shortly after loading, except those someone asked for.
    archived_items: Archive,
    archived_abnormalities: Archive,
    stage: usize,
    ticket: Option<Ticket>,
    ready: bool,
    error: Option<String>,
    closed: bool,
}
pub struct ClientData {
    client: u64,
    major: u32,
    broker: Arc<Broker>,
    owner: Owner,
    cache: Mutex<Cache>,
}
impl ClientData {
    pub fn start(client: u64, major: u32, broker: Arc<Broker>) -> Result<Arc<Self>> {
        let owner = Runtime::default().load("tera-game-state", Scope::Client(client))?;
        let data = Arc::new(Self {
            client,
            major,
            broker,
            owner,
            cache: Mutex::new(Cache {
                pool: Pool::new(),
                users: IndexMap::new(),
                items: ItemRows::default(),
                continents: IndexMap::new(),
                abnormalities: IndexMap::new(),
                archived_items: Archive::default(),
                archived_abnormalities: Archive::default(),
                stage: 0,
                ticket: None,
                ready: false,
                error: None,
                closed: false,
            }),
        });
        let _ = data.poll();
        #[cfg(feature = "memory-profile")]
        crate::memory_profile::register(&data);
        Ok(data)
    }
    fn stages(&self) -> Vec<(&'static str, bool, Option<&'static [&'static str]>)> {
        let mut stages = vec![(
            "/UserData/Template/",
            false,
            Some(&["id", "class", "race", "gender"][..]),
        )];
        if self.major >= 99 {
            stages.push((
                "/HeroData/Template/",
                false,
                Some(&["id", "class", "race", "gender"][..]),
            ));
        }
        stages.extend([
            (
                "/ContinentData/Continent/",
                false,
                Some(&["id", "channelType"][..]),
            ),
            (
                "/ItemData/Item/",
                false,
                Some(&["id", "combatItemType", "rareGrade"][..]),
            ),
            ("/StrSheet_Item/String/", false, None),
            (
                "/Abnormality/Abnormal/",
                true,
                Some(
                    &[
                        "id",
                        "bySkillCategory",
                        "infinity",
                        "time",
                        "method",
                        "tickInterval",
                        "type",
                        "value",
                    ][..],
                ),
            ),
            ("/StrSheet_Abnormality/String/", false, None),
        ]);
        stages
    }
    pub fn poll(&self) -> Result<()> {
        let result = (|| -> Result<()> {
            let mut should_compact = false;
            let mut cache = self.cache.lock().unwrap();
            if cache.ready || cache.error.is_some() || cache.closed {
                return Ok(());
            }
            if let Some(ticket) = cache.ticket.as_ref() {
                let Some(result) = ticket.poll_reply() else {
                    return Ok(());
                };
                cache.ticket.take();
                let data = result.map_err(anyhow::Error::msg)?;
                match data {
                    crate::query::Reply::Json(data) => self.apply(&mut cache, data)?,
                    crate::query::Reply::Items(rows) => cache.items = rows,
                    crate::query::Reply::Streamed(payload) => {
                        let path = self.stages()[cache.stage].0;
                        match path {
                            "/StrSheet_Item/String/" => {
                                let entries = *payload
                                    .downcast::<Vec<crate::compact_attributes::streaming::LocalizedText>>()
                                    .map_err(|_| anyhow::anyhow!("Unexpected strsheet payload"))?;
                                let Cache { items, pool, .. } = &mut *cache;
                                items.localize_batch(entries, pool);
                                // Archive items and release their text pool before abnormalities load,
                                // cutting peak working set and avoiding heap fragmentation.
                                items.finish_loading();
                                Self::archive_items_locked(&mut cache);
                                should_compact = true;
                            }
                            "/Abnormality/Abnormal/" => {
                                let rows = *payload
                                    .downcast::<IndexMap<u64, RowData>>()
                                    .map_err(|_| anyhow::anyhow!("Unexpected abnormality payload"))?;
                                cache.abnormalities = rows;
                            }
                            "/StrSheet_Abnormality/String/" => {
                                let entries = *payload
                                    .downcast::<Vec<crate::compact_attributes::streaming::LocalizedText>>()
                                    .map_err(|_| anyhow::anyhow!("Unexpected abnormality strsheet payload"))?;
                                let pool=cache.pool.clone();
                                for entry in entries {
                                    if let Some(abnormality) = cache.abnormalities.get_mut(&entry.id) {
                                        if let Some(name) = entry.name {
                                            abnormality.insert_packed("name", name,&pool);
                                        }
                                        if let Some(tooltip) = entry.tooltip {
                                            abnormality.insert_packed("tooltip", tooltip,&pool);
                                        }
                                    }
                                }
                            }
                            _ => anyhow::bail!("Unexpected streamed query stage {path}"),
                        }
                    }
                }
                cache.stage += 1;
            }
            let stages = self.stages();
            if let Some((query, children, attributes)) = stages.get(cache.stage) {
                let request = Request {
                    query: (*query).into(),
                    arguments: json!([]),
                    find_all: true,
                    children: *children,
                    attribute_filter: attributes
                        .map(|values| json!(values))
                        .unwrap_or(Value::Null),
                };
                cache.ticket = Some(match *query {
                    "/ItemData/Item/" => {
                        self.broker
                            .request_items(self.client, &self.owner, request, cache.pool.clone())?
                    }
                    "/StrSheet_Item/String/" => {let pool=cache.pool.clone(); self.broker.request_streamed(
                        self.client,
                        &self.owner,
                        request,
                        30_000,
                        Box::new(move |data| {
                            crate::compact_attributes::streaming::parse_strsheet_reply(
                                data, "string", "toolTip", &pool,
                            )
                            .map(|rows| crate::query::Reply::Streamed(Box::new(rows)))
                            .map_err(|e| e.to_string())
                        }),
                    )? },
                    "/Abnormality/Abnormal/" => {
                        let pool = cache.pool.clone();
                        self.broker.request_streamed(
                            self.client,
                            &self.owner,
                            request,
                            30_000,
                            Box::new(move |data| {
                                crate::compact_attributes::streaming::parse_client_abnormals_reply(
                                    data, &pool,
                                )
                                .map(|rows| crate::query::Reply::Streamed(Box::new(rows)))
                                .map_err(|e| e.to_string())
                            }),
                        )?
                    }
                    "/StrSheet_Abnormality/String/" => {let pool=cache.pool.clone(); self.broker.request_streamed(
                        self.client,
                        &self.owner,
                        request,
                        30_000,
                        Box::new(move |data| {
                            crate::compact_attributes::streaming::parse_strsheet_reply(
                                data, "name", "tooltip", &pool,
                            )
                            .map(|rows| crate::query::Reply::Streamed(Box::new(rows)))
                            .map_err(|e| e.to_string())
                        }),
                    )? },
                    _ => self.broker.request(self.client, &self.owner, request, 30_000)?,
                });
            } else {
                cache.items.finish_loading();
                Self::archive_items_locked(&mut cache);
                Self::archive_abnormalities_locked(&mut cache);
                cache.users.shrink_to_fit();
                cache.continents.shrink_to_fit();
                cache.ready = true;
                should_compact = true;
            }
            drop(cache);
            if should_compact {
                crate::compact_heap();
            }
            Ok(())
        })();
        if let Err(error) = &result {
            self.cache.lock().unwrap().error = Some(format!("{error:#}"));
        }
        result
    }
    /// Rebuilds the string pool keeping only `users` and `continents`, dropping archived text
    /// atoms once no packed `abnormalities` reference the old pool.
    fn compact_pool_locked(cache: &mut Cache, finish: bool) {
        if !cache
            .abnormalities
            .values()
            .all(|row| matches!(row, RowData::Shared(_)))
        {
            return;
        }
        let pool = Pool::new();
        let Cache { users, continents, pool: old, .. } = cache;
        for row in users.values_mut().chain(continents.values_mut()) {
            if let Some(values) = row.unopened(old) {
                *row = RowData::new(values, &pool);
            }
        }
        if finish {
            pool.finish_loading();
        }
        cache.pool = pool;
    }
    /// Compresses unopened item rows directly from compact cells into `Archive`, then drops
    /// the cold item arena before abnormalities are loaded.
    fn archive_items_locked(cache: &mut Cache) -> Option<()> {
        let item_ids = cache.items.cold_ids();
        if item_ids.is_empty() {
            return Some(());
        }
        let mut archive = Archive::new(&item_ids)?;
        let mut deflate = Archive::deflate();
        let mut text = Vec::with_capacity(16 * 1024);
        {
            let atoms = cache.pool.0.lock().unwrap();
            for chunk in item_ids.chunks(BLOCK) {
                text.clear();
                for &id in chunk {
                    if !cache.items.write_unopened_json(id, &atoms, &mut text).ok()? {
                        text.extend_from_slice(b"null");
                    }
                    text.push(b'\n');
                }
                archive.push_block(&text, &mut deflate).ok()?;
            }
        }
        archive.finish();
        cache.items.drop_cold();
        cache.archived_items = archive;
        Self::compact_pool_locked(cache, false);
        Some(())
    }
    /// Compresses unopened abnormality rows directly from compact cells into `Archive`, then
    /// rebuilds the pool with only the small `users` and `continents` tables.
    fn archive_abnormalities_locked(cache: &mut Cache) -> Option<()> {
        let mut abnormality_ids: Vec<u64> = cache.abnormalities.keys().copied().collect();
        if abnormality_ids.is_empty() {
            cache.pool.finish_loading();
            return Some(());
        }
        abnormality_ids.sort_unstable();
        let mut archive = Archive::new(&abnormality_ids)?;
        let mut deflate = Archive::deflate();
        let mut text = Vec::with_capacity(16 * 1024);
        {
            let atoms = cache.pool.0.lock().unwrap();
            for chunk in abnormality_ids.chunks(BLOCK) {
                text.clear();
                for &id in chunk {
                    let wrote = match cache.abnormalities.get(&id) {
                        Some(row) => row.write_unopened_json(&atoms, &mut text).ok()?,
                        None => false,
                    };
                    if !wrote {
                        text.extend_from_slice(b"null");
                    }
                    text.push(b'\n');
                }
                archive.push_block(&text, &mut deflate).ok()?;
            }
        }
        archive.finish();
        cache.abnormalities.retain(|_, row| matches!(row, RowData::Shared(_)));
        cache.abnormalities.shrink_to_fit();
        cache.archived_abnormalities = archive;
        Self::compact_pool_locked(cache, true);
        Some(())
    }
    #[cfg(test)]
    fn archive(&self) -> Option<()> {
        let mut cache = self.cache.lock().unwrap();
        if cache.closed {
            return None;
        }
        Self::archive_items_locked(&mut cache)?;
        Self::archive_abnormalities_locked(&mut cache)?;
        Some(())
    }
    fn apply(&self, cache: &mut Cache, data: Value) -> Result<()> {
        let Value::Array(nodes) = data else {
            anyhow::bail!("Client game-data query must return an array");
        };
        let path = self.stages()[cache.stage].0;
        for mut node in nodes {
            if path == "/ItemData/Item/" {
                cache.items.insert_node(node, &cache.pool)?;
                continue;
            }
            let mut attributes = node
                .get_mut("attributes")
                .and_then(Value::as_object_mut)
                .map(std::mem::take)
                .context("Missing game-data attributes")?;
            let id = attributes
                .get("id")
                .and_then(Value::as_u64)
                .context("Missing numeric game-data ID")?;
            match path {
                "/UserData/Template/" | "/HeroData/Template/" => {
                    let row = RowData::new(attributes, &cache.pool);
                    cache.users.insert(id, row);
                }
                "/ContinentData/Continent/" => {
                    let row = RowData::new(attributes, &cache.pool);
                    cache.continents.insert(id, row);
                }
                "/StrSheet_Item/String/" => {
                    cache.items.localize(id, attributes, &cache.pool);
                }
                "/Abnormality/Abnormal/" => {
                    let effects = node
                        .get_mut("children")
                        .and_then(Value::as_array_mut)
                        .map(std::mem::take)
                        .context("Missing abnormality effects")?
                        .into_iter()
                        .map(|mut child| {
                            child
                                .get_mut("attributes")
                                .map(Value::take)
                                .unwrap_or(Value::Null)
                        })
                        .collect::<Vec<_>>();
                    attributes.insert("effects".into(), Value::Array(effects));
                    let row = RowData::new(attributes, &cache.pool);
                    cache.abnormalities.insert(id, row);
                }
                "/StrSheet_Abnormality/String/" => {
                    if let Some(abnormality) = cache.abnormalities.get_mut(&id) {
                        for key in ["name", "tooltip"] {
                            if let Some(value) = attributes.remove(key) {
                                abnormality.insert(key,value,&cache.pool);
                            }
                        }
                    }
                }
                _ => {}
            }
        }
        Ok(())
    }
    pub fn get(&self, table: &str, id: u64) -> Option<Attributes> {
        let mut cache = self.cache.lock().unwrap();
        if table == "items" {
            let Cache { items, pool, archived_items, .. } = &mut *cache;
            return items
                .get(id, pool)
                .or_else(|| Some(items.open(id, archived_items.get(id)?)));
        }
        let Cache {users,continents,abnormalities,archived_abnormalities,pool,..} = &mut *cache;
        if table == "abnormalities" && !abnormalities.contains_key(&id) {
            let values = archived_abnormalities.get(id)?;
            abnormalities.insert(id, RowData::Shared(Arc::new(Mutex::new(values))));
        }
        match table {
            "users" => users.get_mut(&id),
            "continents" => continents.get_mut(&id),
            "abnormalities" => abnormalities.get_mut(&id),
            _ => None,
        }
        .map(|row| row.shared(pool))
    }
    pub fn ready(&self) -> bool {
        self.cache.lock().unwrap().ready
    }
    pub fn has_abnormalities(&self) -> bool {
        let cache = self.cache.lock().unwrap();
        !cache.abnormalities.is_empty() || !cache.archived_abnormalities.is_empty()
    }
    pub fn error(&self) -> Option<String> {
        self.cache.lock().unwrap().error.clone()
    }
    pub fn close(&self) {
        let mut cache = self.cache.lock().unwrap();
        cache.closed = true;
        cache.ticket.take();
    }
}

#[cfg(feature = "memory-profile")]
impl crate::memory_profile::Source for ClientData {
    fn numeric_keys(&self, table: &str) -> Option<Vec<u64>> {
        let cache = self.cache.lock().unwrap();
        match table {
            "abnormalities" => Some(
                cache.abnormalities.keys().copied()
                    .chain(cache.archived_abnormalities.ids().filter(|id| !cache.abnormalities.contains_key(id)))
                    .collect(),
            ),
            "users" => Some(cache.users.keys().copied().collect()),
            _ => None,
        }
    }
    fn memory_stats(&self) -> Value {
        let cache = self.cache.lock().unwrap();
        let mut all = crate::memory_profile::JsonStats::default();
        let mut seen=std::collections::HashSet::new();
        let mut bytes=crate::memory_profile::ByteEstimate::exact(16+std::mem::size_of::<Self>()+cache.pool.memory_heap(&mut seen)
            +cache.archived_items.heap()+cache.archived_abnormalities.heap());
        let mut tables = serde_json::Map::new();
        for (name, rows) in [
            ("users", &cache.users),
            ("continents", &cache.continents),
            ("abnormalities", &cache.abnormalities),
        ] {
            let mut expanded = 0;
            let mut table_bytes = crate::memory_profile::ByteEstimate::exact(
                crate::memory_profile::index_storage::<u64, RowData>(rows.capacity()));
            for row in rows.values() {
                table_bytes.add(row.memory_heap(&mut seen));
                if row.profile(&cache.pool,&mut all) {
                    expanded += 1;
                }
            }
            tables.insert(
                name.into(),
                json!({"rows":rows.len(),"expanded":expanded,"packed":rows.len()-expanded,"estimated_heap":table_bytes.json()}),
            );
            bytes.add(table_bytes);
        }
        let (expanded, item_bytes) = cache.items.memory_stats(&mut seen);
        let mut items = cache.items.profile(expanded);
        items["estimated_heap"] = item_bytes.json();
        tables.insert("items".into(), items);
        bytes.add(item_bytes);
        json!({"kind":"client_data","client":self.client,"ready":cache.ready,"closed":cache.closed,"tables":tables,"json":all.json(),
            "serde_json_value_bytes":std::mem::size_of::<Value>(),"packed_cell_bytes":crate::compact_attributes::Row::cell_bytes(),"packed_field_entry_bytes":crate::compact_attributes::Row::entry_bytes(),"estimated_heap":bytes.json()})
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn sequential_client_queries_populate_shared_records_and_hero_overrides() {
        let sent = Arc::new(Mutex::new(vec![]));
        let out = sent.clone();
        let broker = Broker::new(
            Arc::new(move |_, command, data| {
                assert_eq!(command, "dcquery");
                out.lock().unwrap().push(data);
                Ok(())
            }),
            Arc::new(|| 0),
        );
        let cache = ClientData::start(1, 100, broker.clone()).unwrap();
        let results = [
            json!([{"attributes":{"id":1,"class":"warrior","race":"human","gender":"male"}}]),
            json!([{"attributes":{"id":1,"class":"lancer","race":"human","gender":"female"}}]),
            json!([{"attributes":{"id":2,"channelType":"dungeon"}}]),
            json!([{"attributes":{"id":3,"combatItemType":1,"rareGrade":4}}]),
            json!([{"attributes":{"id":3,"string":"Potion","toolTip":"Heals"}}]),
            json!([{"attributes":{"id":4,"time":100},"children":[{"attributes":{"type":1,"value":5}}]}]),
            json!([{"attributes":{"id":4,"name":"Buff","tooltip":"Tooltip"}}]),
        ];
        for (index, data) in results.into_iter().enumerate() {
            let request = sent.lock().unwrap()[index].clone();
            let reply = json!({"id":request["id"],"success":true,"data":data});
            if matches!(index, 3 | 4 | 5 | 6) {
                let reply = serde_json::value::to_raw_value(&reply).unwrap();
                assert!(!broker.receive_raw(2, &reply).unwrap());
                assert!(broker.receive_raw(1, &reply).unwrap());
                assert!(!broker.receive_raw(1, &reply).unwrap());
            } else {
                broker.receive(1, reply).unwrap();
            }
            cache.poll().unwrap();
        }
        assert!(cache.ready());
        assert_eq!(
            cache.get("users", 1).unwrap().lock().unwrap()["class"],
            "lancer"
        );
        assert_eq!(
            cache.get("items", 3).unwrap().lock().unwrap()["name"],
            "Potion"
        );
        assert_eq!(
            cache.get("abnormalities", 4).unwrap().lock().unwrap()["effects"],
            json!([{"type":1,"value":5}])
        );
        assert_eq!(sent.lock().unwrap()[0]["arguments"], json!([]));
        assert_eq!(
            sent.lock().unwrap()[0]["attributeFilter"],
            json!(["id", "class", "race", "gender"])
        );
        assert_eq!(broker.pending(), 0);
    }
    #[test]
    fn archived_rows_read_like_packed_ones_and_keep_shared_edits() {
        let broker = Broker::new(Arc::new(|_, _, _| Ok(())), Arc::new(|| 0));
        let data = ClientData::start(1, 100, broker).unwrap();
        let row = |id: u64| {
            let Value::Object(row) = json!({
                "rareGrade": id % 6, "id": id, "value": id as f64 / 7., "zero": -0.0, "whole": 3.0, "big": u64::MAX - id,
                "small": i64::MIN + id as i64, "tiny": 1e-300, "text": format!("Größe\n\u{0}\"\\ 雪 {id}"), "none": null, "": "",
                "effects": [{"type": id, "value": 0.1}, null, [], {}, [true, "x"]],
            }) else {
                unreachable!()
            };
            row
        };
        // Neither sorted nor a multiple of the block size.
        let ids: Vec<u64> = (0..1003).map(|n| (n * 7919) % 100_003 + 5).collect();
        {
            let mut cache = data.cache.lock().unwrap();
            let Cache { items, abnormalities, users, continents, pool, .. } = &mut *cache;
            for &id in &ids {
                items.insert_node(json!({"attributes": row(id)}), pool).unwrap();
                items.localize(id, json!({"string": format!("Item {id}"), "toolTip": "Tip"}).as_object().unwrap().clone(), pool);
                let mut effect = RowData::new(row(id), pool);
                effect.insert("name", json!(format!("Effect {id}")), pool);
                abnormalities.insert(id, effect);
            }
            for rows in [users, continents] {
                rows.insert(1, RowData::new(row(1), pool));
                rows.insert(2, RowData::new(row(2), pool));
            }
            items.finish_loading();
            pool.finish_loading();
        }
        let open = [("items", ids[3]), ("abnormalities", ids[4]), ("users", 2)].map(|(table, id)| {
            let row = data.get(table, id).unwrap();
            row.lock().unwrap().insert("edit".into(), json!(table));
            (table, id, row)
        });
        data.archive().unwrap();
        for (table, id, row) in &open {
            assert!(Arc::ptr_eq(row, &data.get(table, *id).unwrap()));
        }
        assert!(data.has_abnormalities());
        for &id in &ids {
            for (table, extra) in [
                ("items", vec![("name", format!("Item {id}")), ("tooltip", "Tip".into())]),
                ("abnormalities", vec![("name", format!("Effect {id}"))]),
            ] {
                let mut expected = row(id);
                expected.extend(extra.into_iter().map(|(key, value)| (key.to_owned(), json!(value))));
                if open.iter().any(|(edited, edited_id, _)| *edited == table && *edited_id == id) {
                    expected.insert("edit".into(), json!(table));
                }
                let first = data.get(table, id).unwrap();
                assert_eq!(serde_json::to_string(&*first.lock().unwrap()).unwrap(), serde_json::to_string(&expected).unwrap());
                assert_eq!(*first.lock().unwrap(), expected);
                assert!(Arc::ptr_eq(&first, &data.get(table, id).unwrap()));
            }
        }
        for table in ["users", "continents"] {
            assert_eq!(*data.get(table, 1).unwrap().lock().unwrap(), row(1));
        }
        for id in [0, 4, 100_020, u64::MAX, u64::from(u32::MAX) + 1 + ids[0]] {
            assert!(data.get("items", id).is_none() && data.get("abnormalities", id).is_none());
        }
        assert!(data.get("other", ids[0]).is_none());
    }
}
