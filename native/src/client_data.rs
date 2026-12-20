//! Client-wide game-state data cache, populated through the real dcquery wire.
pub use crate::compact_attributes::Attributes;
use crate::compact_attributes::{ItemRows, Pool, RowData};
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
                cache.pool.finish_loading();
                cache.users.shrink_to_fit();
                cache.continents.shrink_to_fit();
                cache.abnormalities.shrink_to_fit();
                cache.ready = true;
            }
            Ok(())
        })();
        if let Err(error) = &result {
            self.cache.lock().unwrap().error = Some(format!("{error:#}"));
        }
        result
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
            let Cache { items, pool, .. } = &mut *cache;
            return items.get(id, pool);
        }
        let Cache {users,continents,abnormalities,pool,..} = &mut *cache;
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
        !self.cache.lock().unwrap().abnormalities.is_empty()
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
            "abnormalities" => Some(cache.abnormalities.keys().copied().collect()),
            "users" => Some(cache.users.keys().copied().collect()),
            _ => None,
        }
    }
    fn memory_stats(&self) -> Value {
        let cache = self.cache.lock().unwrap();
        let mut all = crate::memory_profile::JsonStats::default();
        let mut seen=std::collections::HashSet::new();
        let mut bytes=crate::memory_profile::ByteEstimate::exact(16+std::mem::size_of::<Self>()+cache.pool.memory_heap(&mut seen));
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
}
