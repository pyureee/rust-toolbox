use super::{
    catalog::{self, Catalog, Id, Npc, Query},
    damage::Skill,
};
use toolbox_plugin::{
    query::{Broker, Ticket, WakeRegistration},
    runtime::Owner,
    session::ClientServices,
    transport::WakeSlot,
};
use anyhow::{ensure, Result};
use indexmap::IndexMap;
use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    sync::Arc,
};

pub(super) struct Lookup {
    broker: Arc<Broker>,
    client: u64,
    owner: Owner,
    _wake: WakeRegistration,
    startup: VecDeque<Query>,
    pending: Option<(Query, Ticket)>,
    building: Catalog,
    pub catalog: Option<Arc<Catalog>>,
    pub skills: BTreeMap<Id, Vec<Skill>>,
    pub zones: IndexMap<Id, BTreeMap<Id, Npc>>,
    boss_gauges: BTreeSet<(Id, Id)>,
    zone_rows: Vec<serde_json::Value>,
    failed: bool,
}
impl Lookup {
    pub fn new(client: &ClientServices, owner: &Owner, wake: WakeSlot) -> Result<Self> {
        let broker = client.queries.clone();
        Ok(Self {
            _wake: broker.bind_waker(owner, wake)?,
            broker,
            client: client.client_id,
            owner: owner.clone(),
            startup: VecDeque::from([Query::Cards, Query::Levels, Query::Combinations]),
            pending: None,
            building: Catalog::default(),
            catalog: None,
            skills: BTreeMap::new(),
            zones: IndexMap::new(),
            boss_gauges: BTreeSet::new(),
            zone_rows: Vec::new(),
            failed: false,
        })
    }
    pub fn retry(&mut self) {
        if self.failed {
            self.building = Catalog::default();
            self.startup = VecDeque::from([Query::Cards, Query::Levels, Query::Combinations]);
            self.pending.take();
            self.zone_rows.clear();
            self.failed = false;
        }
        self.skills.retain(|_, skills| !skills.is_empty());
        self.zones.retain(|_, npcs| !npcs.is_empty());
    }
    pub fn note_boss(&mut self, zone: Id, template: Id) {
        if self.boss_gauges.insert((zone, template))
            && self
                .zones
                .get(&zone)
                .is_some_and(|rows| !rows.contains_key(&template))
        {
            self.zones.shift_remove(&zone);
        }
    }

    pub fn poll(&mut self, template: Option<Id>, missing_zone: Option<Id>) -> Result<bool> {
        if self.failed {
            return Ok(false);
        }
        let outcome = self.advance(template, missing_zone);
        if outcome.is_err() {
            self.failed = true;
        }
        outcome
    }
    fn advance(&mut self, template: Option<Id>, missing_zone: Option<Id>) -> Result<bool> {
        let mut changed = false;
        if let Some((_, ticket)) = &self.pending {
            let Some(result) = ticket.poll() else {
                return Ok(false);
            };
            let (query, _) = self.pending.take().unwrap();
            match query {
                Query::Skills(template) => {
                    if self.skills.len() >= 8 {
                        self.skills.clear();
                    }
                    self.skills.insert(
                        template,
                        result.as_ref().map_or_else(|_| Vec::new(), catalog::skills),
                    );
                }
                Query::Npcs(zone) => {
                    let known = self.catalog.as_ref().map(|catalog| &catalog.bosses);
                    let ids: Vec<_> = known
                        .into_iter()
                        .flat_map(|ids| ids.range((zone, 0)..=(zone, Id::MAX)))
                        .chain(self.boss_gauges.range((zone, 0)..=(zone, Id::MAX)))
                        .map(|&(_, id)| id)
                        .collect::<BTreeSet<_>>()
                        .into_iter()
                        .collect();
                    if ids.is_empty() {
                        self.store_zone(
                            zone,
                            result
                                .as_ref()
                                .map_or_else(|_| BTreeMap::new(), catalog::npcs),
                        );
                        changed = true;
                    } else {
                        self.zone_rows = result.as_ref().map_or_else(
                            |_| Vec::new(),
                            |data| catalog::rows(data).cloned().collect(),
                        );
                        self.startup.push_front(Query::BossTemplates(zone, ids));
                    }
                }
                Query::BossTemplates(zone, _) => {
                    let mut rows: BTreeMap<_, _> = self
                        .zone_rows
                        .drain(..)
                        .map(|node| (super::id(&node["attributes"]["id"]), node))
                        .collect();
                    if let Ok(data) = result {
                        rows.extend(
                            catalog::rows(&data)
                                .map(|node| (super::id(&node["attributes"]["id"]), node.clone())),
                        );
                    }
                    self.store_zone(
                        zone,
                        catalog::npcs(&serde_json::Value::Array(rows.into_values().collect())),
                    );
                    changed = true;
                }
                _ => {
                    match result {
                        Ok(data) => self.building.load(&query, &data)?,
                        Err(_) if matches!(query, Query::Bosses | Query::Species) => {}
                        Err(error) => anyhow::bail!("{error}"),
                    }
                    match query {
                        Query::Combinations => {
                            let ids: Vec<_> = self.building.passive_ids().into_iter().collect();
                            self.startup
                                .extend(ids.chunks(400).map(|part| Query::Passives(part.to_vec())));
                            if ids.is_empty() {
                                self.queue_optional();
                            }
                        }
                        Query::Passives(_) if self.startup.is_empty() => {
                            ensure!(
                                self.building
                                    .passive_ids()
                                    .iter()
                                    .all(|id| self.building.passives.contains_key(id)),
                                "Client datacenter is missing card passives"
                            );
                            let procs = self.building.proc_ids();
                            let all: Vec<_> =
                                procs.union(&self.building.ignored_procs).copied().collect();
                            self.startup
                                .extend(all.chunks(400).map(|part| Query::Buffs(part.to_vec())));
                            self.queue_optional();
                        }
                        Query::Species => {
                            ensure!(
                                !self.building.cards.is_empty()
                                    && !self.building.levels.is_empty()
                                    && !self.building.passives.is_empty(),
                                "Card datacenter returned no usable records"
                            );
                            ensure!(
                                self.building
                                    .proc_ids()
                                    .iter()
                                    .all(|id| self.building.abnormalities.contains_key(id)),
                                "Client datacenter is missing collection buff data"
                            );
                            self.catalog = Some(Arc::new(std::mem::take(&mut self.building)));
                            changed = true;
                        }
                        _ => {}
                    }
                }
            }
        }
        let next = self
            .startup
            .pop_front()
            .or_else(|| {
                template
                    .filter(|t| !self.skills.contains_key(t))
                    .map(Query::Skills)
            })
            .or_else(|| {
                missing_zone
                    .filter(|z| !self.zones.contains_key(z))
                    .map(Query::Npcs)
            });
        if let Some(query) = next {
            let ticket = self
                .broker
                .request(self.client, &self.owner, query.request(), 30_000)?;
            self.pending = Some((query, ticket));
        }
        Ok(changed)
    }
    fn queue_optional(&mut self) {
        self.startup.extend([Query::Bosses, Query::Species]);
    }
    fn store_zone(&mut self, zone: Id, npcs: BTreeMap<Id, Npc>) {
        if self.zones.len() >= 8 && !self.zones.contains_key(&zone) {
            self.zones.shift_remove_index(0);
        }
        self.zones.insert(zone, npcs);
    }
}
