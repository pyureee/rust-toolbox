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

/// A dungeon holds a few zones. More would push the current one out of `Lookup::zones`.
const DUNGEON_ZONES: usize = 6;
/// A busy client can leave a question without an answer. Ask again this often, each time later.
const TRIES: u64 = 4;
const TRY_AGAIN_MS: u64 = 3000;

/// The kinds of boss the current dungeon has, for planning ahead.
#[derive(Default)]
pub(super) struct Dungeon {
    pub continent: Id,
    asked: bool,
    zones: BTreeSet<Id>,
    waiting: VecDeque<Id>,
    /// Zones are read one by one, real bosses go before other big monsters.
    pub bosses: Vec<Npc>,
    pub others: Vec<Npc>,
}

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
    pub dungeon: Dungeon,
    boss_gauges: BTreeSet<(Id, Id)>,
    zone_rows: Vec<serde_json::Value>,
    /// Questions in a row without an answer, and when to ask again.
    misses: u64,
    wait_until: u64,
    /// Something stayed unanswered. It is asked again in the next zone.
    unsure: bool,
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
            dungeon: Dungeon::default(),
            boss_gauges: BTreeSet::new(),
            zone_rows: Vec::new(),
            misses: 0,
            wait_until: 0,
            unsure: false,
            failed: false,
        })
    }
    /// As after reading everything about cards.
    #[cfg(test)]
    pub fn finish_with(&mut self, catalog: Catalog) {
        self.startup.clear();
        self.catalog = Some(Arc::new(catalog));
    }
    /// As after reading the cards, with only the lists of bosses and boss types to come.
    #[cfg(test)]
    pub fn finish_later(&mut self, catalog: Catalog) {
        self.startup.clear();
        self.catalog = None;
        self.building = catalog;
        self.queue_optional();
    }
    pub fn retry(&mut self) {
        if self.failed {
            self.building = Catalog::default();
            self.startup = VecDeque::from([Query::Cards, Query::Levels, Query::Combinations]);
            self.pending.take();
            self.zone_rows.clear();
            self.failed = false;
        }
        self.misses = 0;
        self.wait_until = 0;
        self.unsure = false;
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

    pub fn poll(
        &mut self,
        now: u64,
        template: Option<Id>,
        missing_zone: Option<Id>,
        continent: Option<Id>,
    ) -> Result<bool> {
        if let Some(continent) = continent.filter(|&c| c != self.dungeon.continent) {
            if self.failed || self.unsure {
                self.retry();
            }
            self.dungeon = Dungeon {
                continent,
                ..Dungeon::default()
            };
        }
        if self.failed {
            return Ok(false);
        }
        let outcome = self.advance(now, template, missing_zone);
        if outcome.is_err() {
            self.failed = true;
        }
        outcome
    }
    fn advance(
        &mut self,
        now: u64,
        template: Option<Id>,
        missing_zone: Option<Id>,
    ) -> Result<bool> {
        let mut changed = false;
        if let Some((_, ticket)) = &self.pending {
            let Some(result) = ticket.poll() else {
                return Ok(false);
            };
            let (query, _) = self.pending.take().unwrap();
            let optional = matches!(query, Query::Bosses | Query::Species);
            if result.is_ok() {
                self.misses = 0;
            } else {
                self.misses += 1;
                // Some clients don't have these lists, and everything else waits for the answer.
                if self.misses < if optional { 2 } else { TRIES } {
                    self.startup.push_front(query);
                    self.wait_until = now.saturating_add(self.misses * TRY_AGAIN_MS);
                    return Ok(false);
                }
                self.misses = 0;
                self.unsure |= !optional;
            }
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
                                .map_or_else(|_| BTreeMap::new(), |data| catalog::npcs(data, &[])),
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
                Query::BossTemplates(zone, bosses) => {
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
                        catalog::npcs(
                            &serde_json::Value::Array(rows.into_values().collect()),
                            &bosses,
                        ),
                    );
                    changed = true;
                }
                Query::Dungeon(continent) => {
                    if continent == self.dungeon.continent {
                        self.dungeon.zones = result
                            .map_or_else(|_| BTreeSet::new(), |data| catalog::dungeon_zones(&data, continent))
                            .into_iter()
                            .take(DUNGEON_ZONES)
                            .collect();
                        self.dungeon.waiting = self.dungeon.zones.iter().copied().collect();
                    }
                }
                _ => {
                    match result {
                        Ok(data) => self.building.load(&query, &data)?,
                        Err(_) if optional => {}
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
        if now < self.wait_until {
            return Ok(changed);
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
            })
            .or_else(|| self.dungeon_query());
        if let Some(query) = next {
            let ticket = self
                .broker
                .request(self.client, &self.owner, query.request(), 30_000)?;
            self.pending = Some((query, ticket));
        }
        Ok(changed)
    }
    /// What is still unknown about the current dungeon. Each thing is asked for once.
    fn dungeon_query(&mut self) -> Option<Query> {
        if self.catalog.is_none() || self.dungeon.continent == 0 {
            return None;
        }
        if !std::mem::replace(&mut self.dungeon.asked, true) {
            return Some(Query::Dungeon(self.dungeon.continent));
        }
        while let Some(zone) = self.dungeon.waiting.pop_front() {
            if !self.zones.contains_key(&zone) {
                return Some(Query::Npcs(zone));
            }
            self.add_kinds(zone);
        }
        None
    }
    fn add_kinds(&mut self, zone: Id) {
        let (Some(catalog), Some(npcs)) = (&self.catalog, self.zones.get(&zone)) else {
            return;
        };
        for (&template, npc) in npcs {
            let kinds = if catalog.bosses.contains(&(zone, template)) {
                &mut self.dungeon.bosses
            } else {
                &mut self.dungeon.others
            };
            if !kinds.contains(npc) {
                kinds.push(npc.clone());
            }
        }
    }
    fn queue_optional(&mut self) {
        self.startup.extend([Query::Bosses, Query::Species]);
    }
    fn store_zone(&mut self, zone: Id, npcs: BTreeMap<Id, Npc>) {
        if self.zones.len() >= 8 && !self.zones.contains_key(&zone) {
            let oldest = self.zones.keys().position(|zone| !self.dungeon.zones.contains(zone));
            self.zones.shift_remove_index(oldest.unwrap_or(0));
        }
        self.zones.insert(zone, npcs);
        if self.dungeon.zones.contains(&zone) {
            self.add_kinds(zone);
        }
    }
}
