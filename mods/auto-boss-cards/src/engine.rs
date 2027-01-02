//! The running mod.
mod catalog;
mod config;
mod damage;
mod dreadspire;
mod lookup;
mod planner;
mod plans;
#[cfg(test)]
mod flow_tests;
#[cfg(test)]
mod tests;
mod wire;

use self::{
    catalog::{Catalog, Id, Npc},
    config::{Config, Mode},
    damage::{Model, Stats},
    lookup::Lookup,
    planner::{Effects, Owned, Plan, Selected},
    plans::{Plans, Request},
};
use crate::{format_mresist, parse_mresist, CollectionOption, COLLECTIONS_CACHE, ID};
use toolbox_plugin::{
    chat::Chat,
    packet,
    ports::{Millis, Port, Services},
    runtime::{Owner, Runtime},
    settings::Settings,
    Dispatch, HookFilter, HookOptions,
};
use anyhow::{Context, Result};
use indexmap::IndexMap;
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, VecDeque},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc, Arc, Mutex,
    },
};

const NAME: &str = "Auto Boss Cards";
/// Stands for a boss that was announced but is not there yet. No real creature has this ID.
const EXPECTED: u64 = u64::MAX;
/// How often to look for bosses without a ready plan.
const PREPARE_MS: u64 = 1000;
/// Revived in the middle of a fight, the game takes a moment to say so. Changes wait for that.
const REVIVE_MS: u64 = 3000;
/// How long a boss may wait for its cards before the player is told why.
const EXPLAIN_MS: u64 = 5000;
/// When to ask for the player's cards again without an answer. Later each time.
const SNAPSHOT_MS: u64 = 10_000;
/// A change without an answer is checked and tried again this often.
const RETRIES: u32 = 2;

fn known_collection_name(id: Id) -> Option<&'static str> {
    match id {
        17 => Some("At Last United"),
        23 => Some("Immense"),
        25 => Some("Nyah, Nyah!"),
        35 => Some("Lie Like a Rug"),
        _ => None,
    }
}

fn passive_stat_label(stat: u32, amount: f64) -> Option<String> {
    let val = if amount.fract() == 0.0 && amount.abs() < 1e12 {
        format!("{:+.0}", amount)
    } else {
        format!("{:+.4}", amount)
            .trim_end_matches('0')
            .trim_end_matches('.')
            .to_string()
    };
    Some(match stat {
        3 => format!("Power {val}"),
        1001 | 1101 => format!("Phys. Amp {val}"),
        1002 | 1102 => format!("Mag. Amp {val}"),
        1005 | 1103 => format!("Phys. Crit Power {val}"),
        1006 | 1104 => format!("Mag. Crit Power {val}"),
        1007 => format!("Phys. Piercing {val}"),
        1008 => format!("Mag. Piercing {val}"),
        1009 => format!("Phys. Ignore {val}"),
        1010 => format!("Mag. Ignore {val}"),
        1003 | 116 => format!("Phys. Defense {val}"),
        1004 | 117 => format!("Mag. Defense {val}"),
        6 => format!("Crit Factor {val}"),
        152 => format!("Damage {:+.2}%", (amount - 1.) * 100.),
        _ => return None,
    })
}

fn summarize_collections(catalog: &Catalog) -> Vec<CollectionOption> {
    let mut out = Vec::with_capacity(catalog.combinations.len());
    for (&id, combo) in &catalog.combinations {
        let mut parts = Vec::new();
        let mut species_tag = None;
        for &(passive_id, _) in &combo.passives {
            let Some(p) = catalog.passives.get(&passive_id) else {
                continue;
            };
            if species_tag.is_none() && p.species != 0 {
                species_tag = catalog
                    .species
                    .get(&p.species)
                    .cloned()
                    .or_else(|| Some(format!("Species #{}", p.species)));
            }
            if let Some(text) = passive_stat_label(p.stat, p.amount) {
                if !parts.contains(&text) && parts.len() < 2 {
                    parts.push(text);
                }
            }
        }
        let mut detail_parts = Vec::new();
        if let Some(species) = species_tag {
            detail_parts.push(species);
        }
        detail_parts.extend(parts);
        let label = known_collection_name(id)
            .map(str::to_owned)
            .unwrap_or_else(|| format!("Collection #{id}"));
        out.push(CollectionOption {
            id,
            label,
            detail: detail_parts.join(" · "),
        });
    }
    out
}

fn write_collections_cache(root: &Path, catalog: &Catalog) -> Result<()> {
    let path = root.join(COLLECTIONS_CACHE);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let items = summarize_collections(catalog);
    let bytes = serde_json::to_vec_pretty(&items)?;
    if std::fs::read(&path).ok().as_deref() == Some(bytes.as_slice()) {
        return Ok(());
    }
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, bytes)?;
    std::fs::rename(tmp, path)?;
    Ok(())
}

fn id(value: &Value) -> Id {
    value
        .as_u64()
        .and_then(|n| Id::try_from(n).ok())
        .or_else(|| value.as_str()?.trim().parse().ok())
        .unwrap_or(0)
}
fn game_id(value: &Value) -> u64 {
    value.as_u64().unwrap_or(0)
}
type Position = [f64; 3];
fn position(value: &Value) -> Option<Position> {
    Some([
        value["x"].as_f64()?,
        value["y"].as_f64()?,
        value["z"].as_f64()?,
    ])
}

struct Mob {
    zone: Id,
    template: Id,
    loc: Option<Position>,
    hostile: bool,
    gauge: bool,
}
#[derive(Default)]
struct Character {
    id: u64,
    template: Id,
    alive: bool,
    reviving: bool,
    loading: bool,
    combat: bool,
    loc: Option<Position>,
    ranks: Option<BTreeMap<Id, Id>>,
    buffs: Selected,
    stats: Option<Baseline>,
}
struct Baseline {
    stats: Stats,
    cards: Option<Selected>,
    collections: Option<Vec<Id>>,
    buffs: Selected,
}
#[derive(Default)]
struct Collection {
    cards_ready: bool,
    combines_ready: bool,
    owned: Owned,
    presets: BTreeMap<Id, Selected>,
    active: Selected,
    preset: Id,
    level: Id,
}
impl Collection {
    fn equipped(&self) -> Selected {
        self.presets.get(&self.preset).cloned().unwrap_or_default()
    }
}
#[derive(Clone, Copy)]
enum Operation {
    Equip { preset: Id, card: Id, add: bool },
    Effect { id: Id, add: bool },
}
impl Operation {
    fn request(self) -> &'static str {
        match self {
            Self::Equip { add: true, .. } => "C_MOUNT_CARD",
            Self::Equip { add: false, .. } => "C_UNMOUNT_CARD",
            Self::Effect { add: true, .. } => "C_ACTIVATE_CARD_COMBINE_LIST",
            Self::Effect { add: false, .. } => "C_DEACTIVATE_CARD_COMBINE_LIST",
        }
    }
    fn reply(self) -> &'static str {
        match self {
            Self::Equip { add: true, .. } => "S_MOUNT_CARD",
            Self::Equip { add: false, .. } => "S_UNMOUNT_CARD",
            Self::Effect { add: true, .. } => "S_ACTIVATE_CARD_COMBINE_LIST",
            Self::Effect { add: false, .. } => "S_DEACTIVATE_CARD_COMBINE_LIST",
        }
    }
    fn payload(self, player: u64) -> Value {
        match self {
            Self::Equip {
                preset,
                card,
                add: true,
            } => json!({"id":card,"preset":preset,"gameId":player}),
            Self::Equip {
                preset,
                card,
                add: false,
            } => json!({"id":card,"preset":preset}),
            Self::Effect { id, .. } => json!({"id":id}),
        }
    }
    fn matches(self, name: &str, e: &Value) -> bool {
        self.reply() == name
            && match self {
                Self::Equip { preset, card, .. } => {
                    id(&e["preset"]) == preset && id(&e["id"]) == card
                }
                Self::Effect { id: effect, .. } => id(&e["id"]) == effect,
            }
    }
    fn present(self, cards: &Collection) -> bool {
        match self {
            Self::Equip { preset, card, add } => {
                cards.cards_ready
                    && cards
                        .presets
                        .get(&preset)
                        .is_some_and(|equipped| equipped.contains(&card) == add)
            }
            Self::Effect { id, add } => cards.combines_ready && cards.active.contains(&id) == add,
        }
    }
}

/// The next card to add or remove. A wanted card goes in as soon as it fits, so
/// an interrupted swap leaves as few empty slots as possible.
fn deck_step(
    catalog: Option<&Catalog>,
    level: Id,
    current: &Selected,
    wanted: &[Id],
) -> Option<(Id, bool)> {
    let fits = |id: Id| {
        let Some((catalog, limits)) = catalog.and_then(|c| Some((c, c.levels.get(&level)?))) else {
            return false;
        };
        let Some(card) = catalog.cards.get(&id) else {
            return false;
        };
        let mut cost = u64::from(card.cost);
        let mut same_property = 0;
        for id in current {
            let Some(other) = catalog.cards.get(id) else {
                return false;
            };
            cost += u64::from(other.cost);
            if other.property == card.property {
                same_property += 1;
                if other.category == card.category {
                    return false;
                }
            }
        }
        current.len() < limits.slots
            && same_property < limits.duplicates
            && cost <= u64::from(limits.cost)
    };
    let mut missing = wanted.iter().copied().filter(|id| !current.contains(id));
    if let Some(card) = missing.clone().find(|&id| fits(id)) {
        return Some((card, true));
    }
    current
        .iter()
        .copied()
        .find(|id| !wanted.contains(id))
        .map(|card| (card, false))
        .or_else(|| missing.next().map(|card| (card, true)))
}

/// Only a deck made of cards we know and the player has completed may be changed.
fn deck_known(catalog: &Catalog, owned: &Owned, equipped: &Selected) -> bool {
    equipped.iter().all(|id| {
        catalog
            .cards
            .get(id)
            .is_some_and(|card| owned.get(id) == Some(&card.activation))
    })
}

struct Expected {
    until: u64,
    /// The player changed cards since. Leave them alone for this boss.
    cancelled: bool,
}
/// The one plan being made in the background.
struct Job {
    /// The selection that waits for it. None when it is only made ahead.
    revision: Option<u64>,
    catalog: Arc<Catalog>,
    request: Arc<Request>,
    stop: Arc<AtomicBool>,
    result: mpsc::Receiver<Result<Plan>>,
}

struct Actor {
    me: Character,
    me_id: Arc<AtomicU64>,
    cards: Collection,
    lookup: Lookup,
    mobs: IndexMap<u64, Mob>,
    gone: VecDeque<u64>,
    target: Option<u64>,
    /// Its mob is in `mobs` as `EXPECTED`.
    expected: Option<Expected>,
    continent: Id,
    root: PathBuf,
    settings: Arc<Settings>,
    cfg: Config,
    chat: Arc<Chat>,
    clock: Millis,
    wake: toolbox_plugin::transport::WakeSlot,
    revision: u64,
    plan: Option<Plan>,
    computing: Option<Job>,
    plans: Plans,
    /// Bosses of this dungeon already looked at in this round.
    prepared: usize,
    next_prepare: u64,
    apply: bool,
    blocked: bool,
    pending: Option<(Operation, u64)>,
    due: u64,
    last_snapshot: Option<u64>,
    /// How often the cards were asked for since the last answer.
    asked: u64,
    /// Changes without an answer since the boss was chosen.
    unanswered: u32,
    /// The boss was chosen, but the player has to be alive first.
    after_revive: bool,
    /// The last thing the player was told about what is missing, to say it only once.
    told: Option<&'static str>,
    next_config_read: u64,
}

impl Actor {
    fn say(&self, d: &mut Dispatch, message: &str) -> Result<()> {
        self.chat.message(d, Some(NAME), message)
    }
    fn cancel_selection(&mut self) {
        self.revision = self.revision.wrapping_add(1);
        self.plan = None;
        self.apply = false;
        self.after_revive = false;
    }
    fn manual_change(&mut self) {
        self.cancel_selection();
        if let Some(expected) = &mut self.expected {
            expected.cancelled = true;
        }
    }
    fn select(&mut self, allow: bool) {
        self.cancel_selection();
        self.blocked = false;
        self.unanswered = 0;
        let wanted = allow && self.target.is_some();
        let able = self.me.alive && !self.me.reviving;
        self.apply = wanted && able;
        self.after_revive = wanted && !able;
        self.due = (self.clock)().saturating_add(config::SETTLE_MS);
    }
    fn changing_zone(&mut self) {
        if self.pending.take().is_some() {
            self.cards.cards_ready = false;
            self.cards.combines_ready = false;
        }
        self.me.loading = true;
        self.me.loc = None;
        self.mobs.clear();
        self.gone.clear();
        self.target = None;
        self.expected = None;
        self.stop_job();
        self.prepared = 0;
        self.next_prepare = 0;
        self.last_snapshot = None;
        self.select(false);
    }
    fn life(&mut self, alive: bool) {
        let revived = alive && self.me.reviving;
        self.me.alive = alive;
        self.me.reviving = !alive;
        if revived && self.after_revive {
            self.select(true);
            self.due = self.due.saturating_add(REVIVE_MS);
        }
        if !alive {
            let wanted = self.apply || self.after_revive;
            self.forget_expected();
            self.cancel_selection();
            self.after_revive = wanted && self.target.is_some();
            if self.pending.take().is_some() {
                self.cards.cards_ready = false;
                self.cards.combines_ready = false;
            }
        }
    }
    fn distance(&self, mob: &Mob) -> f64 {
        self.me.loc.zip(mob.loc).map_or(f64::INFINITY, |(me, npc)| {
            me.into_iter()
                .zip(npc)
                .map(|(a, b)| (a - b).powi(2))
                .sum::<f64>()
                .sqrt()
        })
    }
    /// A boss bar is only for bosses. Others are in the client's list of bosses, often before they
    /// can be attacked.
    fn is_boss(&self, mob: &Mob) -> bool {
        mob.gauge
            || self
                .lookup
                .catalog
                .as_ref()
                .is_some_and(|catalog| catalog.bosses.contains(&(mob.zone, mob.template)))
    }
    fn can_target(&self, mob: &Mob) -> bool {
        if self.lookup.catalog.is_none() {
            return false;
        }
        if !self
            .lookup
            .zones
            .get(&mob.zone)
            .is_some_and(|zone| zone.contains_key(&mob.template))
        {
            return false;
        }
        (mob.hostile || self.is_boss(mob))
            && (mob.gauge || self.distance(mob) <= config::DETECTION_RANGE as f64 * 100.)
    }
    /// The nearest boss, or else the nearest other big monster.
    fn nearest(&self) -> Option<u64> {
        self.mobs
            .iter()
            .filter(|&(&id, mob)| id != EXPECTED && self.can_target(mob))
            .min_by(|(_, a), (_, b)| {
                self.is_boss(b)
                    .cmp(&self.is_boss(a))
                    .then_with(|| self.distance(a).total_cmp(&self.distance(b)))
            })
            .map(|(&id, _)| id)
    }
    /// Chooses again when walking has brought the player to another boss. Nothing else tells,
    /// because everything around may have been in sight all the time.
    fn look_around(&mut self) {
        if self.me.loading || !self.me.alive || self.me.combat || self.expected.is_some() {
            return;
        }
        let Some(next) = self.nearest().filter(|&id| self.target != Some(id)) else {
            return;
        };
        let closer = self.target.filter(|id| self.mobs.contains_key(id)).is_none_or(|id| {
            let (old, new) = (&self.mobs[&id], &self.mobs[&next]);
            // Much closer, so that two bosses at the same distance don't take turns. Of the same
            // kind it would get the same cards.
            !self.can_target(old)
                || self.is_boss(new) != self.is_boss(old)
                || self.kind(next) != self.kind(id)
                    && self.distance(new) < self.distance(old) * 0.6
        });
        if closer {
            self.choose_target(true);
        }
    }
    fn choose_target(&mut self, allow: bool) {
        if self.me.loading {
            return;
        }
        let next = self
            .nearest()
            .or_else(|| {
                let expected = self.mobs.get(&EXPECTED)?;
                self.can_target(expected).then_some(EXPECTED)
            });
        if next == self.target {
            return;
        }
        let mut allow = allow;
        if let (Some(id), Some(expected)) = (next, &self.expected) {
            if id == EXPECTED {
                allow &= !expected.cancelled;
            } else {
                // The announced boss is here. What was started for it goes on.
                let handled = !self.blocked
                    && (self.target == Some(EXPECTED) || expected.cancelled)
                    && self.kind(id) == self.kind(EXPECTED);
                self.forget_expected();
                if handled {
                    self.target = next;
                    return;
                }
            }
        }
        self.target = next;
        self.select(allow);
    }
    fn kind(&self, id: u64) -> Option<&Npc> {
        let mob = self.mobs.get(&id)?;
        self.lookup.zones.get(&mob.zone)?.get(&mob.template)
    }
    fn forget_expected(&mut self) {
        self.expected = None;
        self.mobs.shift_remove(&EXPECTED);
        if self.target == Some(EXPECTED) {
            self.target = None;
        }
    }
    /// The boss announced by the creature in this packet, if that is a Phantom.
    fn announced(&self, e: &Value) -> Option<Id> {
        (self.continent == dreadspire::CONTINENT && id(&e["huntingZoneId"]) == dreadspire::ZONE)
            .then(|| dreadspire::boss_of_phantom(id(&e["templateId"])))?
    }
    /// A Phantom announced this boss. Get ready unless another one is being fought.
    fn expect_boss(&mut self, template: Id) {
        if self.continent != dreadspire::CONTINENT
            || !self.me.alive
            || self.target.is_some_and(|id| id != EXPECTED)
            || self.mobs.get(&EXPECTED).is_some_and(|mob| mob.template == template)
        {
            return;
        }
        if self.expected.is_some() {
            self.forget_expected();
            self.cancel_selection();
        }
        self.mobs.insert(
            EXPECTED,
            Mob {
                zone: dreadspire::ZONE,
                template,
                loc: None,
                hostile: true,
                gauge: true,
            },
        );
        self.expected = Some(Expected {
            until: (self.clock)().saturating_add(dreadspire::WAIT_MS),
            cancelled: false,
        });
        self.choose_target(true);
    }
    fn remove_mob(&mut self, id: u64) {
        if id == 0 {
            return;
        }
        if !self.gone.contains(&id) {
            if self.gone.len() == 4096 {
                self.gone.pop_front();
            }
            self.gone.push_back(id);
        }
        if self
            .mobs
            .shift_remove(&id)
            .is_some_and(|mob| self.can_target(&mob))
            || self.target == Some(id)
        {
            self.choose_target(true);
        }
    }
    fn request_snapshots(&mut self, d: &mut Dispatch, force: bool) -> Result<()> {
        let now = (self.clock)();
        if self.me.id == 0
            || self.me.loading
            || !force
                && self
                    .last_snapshot
                    .is_some_and(|last| now.saturating_sub(last) < 1500)
        {
            return Ok(());
        }
        self.last_snapshot = Some(now);
        self.asked += 1;
        packet::send(
            d,
            "C_REQUEST_OTHERS_CARD_DATA_WITH_GAMEID",
            1,
            json!({"gameId":self.me.id}),
        )?;
        packet::send(
            d,
            "C_REQUEST_MY_ACTIVATE_CARD_COMBINE_LIST_DATA",
            1,
            json!({}),
        )?;
        Ok(())
    }
    fn capture_stat_sources(&mut self) {
        let Some(stat) = &mut self.me.stats else {
            return;
        };
        if self.cards.cards_ready && stat.cards.is_none() {
            // The game may leave out a preset without cards.
            stat.cards = Some(self.cards.equipped());
        }
        if self.cards.cards_ready && self.cards.combines_ready && stat.collections.is_none() {
            if let Some(catalog) = &self.lookup.catalog {
                stat.collections = Some(
                    planner::unlocked_collections(catalog, &self.cards.owned)
                        .into_iter()
                        .filter(|(id, _)| self.cards.active.contains(id))
                        .flat_map(|(_, ps)| ps)
                        .collect(),
                );
            }
        }
    }
    fn observe(&mut self, d: &mut Dispatch, name: &str, e: &Value) -> Result<()> {
        let game = game_id(&e["gameId"]);
        let mut confirmed = false;
        match name {
            "S_LOAD_TOPO" => {
                self.changing_zone();
                self.continent = id(&e["zone"]);
            }
            "S_DUNGEON_EVENT_MESSAGE" => {
                if let Some(boss) = e["message"].as_str().and_then(dreadspire::boss_of_message) {
                    self.expect_boss(boss);
                }
            }
            "S_LOGIN" => {
                self.changing_zone();
                self.me_id.store(game, Ordering::Release);
                self.me = Character {
                    id: game,
                    template: id(&e["templateId"]),
                    alive: e["alive"] != false,
                    combat: e["status"] == 1,
                    loading: true,
                    ..Default::default()
                };
                self.cards = Collection::default();
                self.asked = 0;
                self.told = None;
            }
            "S_SPAWN_ME" => {
                self.me.loading = false;
                self.me.loc = position(&e["loc"]);
                self.life(e["alive"] != false);
                if !self.cards.cards_ready || !self.cards.combines_ready {
                    self.request_snapshots(d, true)?;
                }
                if self.target.is_none() {
                    self.choose_target(true);
                }
            }
            "S_SKILL_LIST" if self.me.id != 0 => {
                damage::learn(
                    self.me.ranks.get_or_insert_with(BTreeMap::new),
                    &e["skills"],
                );
            }
            "S_USER_STATUS" if game == self.me.id => {
                if self.me.combat && e["status"] != 1 {
                    self.blocked = false;
                    if self.apply && self.pending.is_none() {
                        self.select(true);
                    }
                }
                self.me.combat = e["status"] == 1;
            }
            "S_CREATURE_LIFE" if game == self.me.id => {
                self.life(e["alive"] == true);
                if self.me.alive && (!self.cards.cards_ready || !self.cards.combines_ready) {
                    self.request_snapshots(d, true)?;
                }
            }
            "S_CREATURE_LIFE" if e["alive"] == false => self.remove_mob(game),
            "C_PLAYER_LOCATION" => self.me.loc = position(&e["loc"]),
            "S_NPC_LOCATION" => {
                if let Some(mob) = self.mobs.get_mut(&game) {
                    mob.loc = position(&e["loc"]);
                }
            }
            "S_SPAWN_NPC" if e["status"] == 4 => self.remove_mob(game),
            // A Phantom is never a target itself.
            "S_SPAWN_NPC" | "S_BOSS_GAGE_INFO" | "S_BOSS_GAGE_STACK_INFO"
                if self.announced(e).is_some() =>
            {
                if let Some(boss) = self.announced(e).filter(|_| name == "S_SPAWN_NPC") {
                    self.expect_boss(boss);
                }
            }
            // Friendly creatures, and those that belong to a player.
            "S_SPAWN_NPC" if e["villager"] == true || game_id(&e["owner"]) != 0 => {}
            "S_SPAWN_NPC" if game != 0 => {
                // A boss that changes its shape is a new creature.
                self.remove_mob(game_id(&e["replaceId"]));
                self.gone.retain(|&id| id != game);
                let prior = self.mobs.get(&game);
                let ready = prior.is_some_and(|mob| self.can_target(mob));
                let hostile = e["aggressive"] == true
                    || e["aggressive"] == 1
                    || e["relation"] == 12
                    || e["relation"] == 10 && e["spawnType"] == 1
                    || ["aggressive", "relation", "spawnType"]
                        .iter()
                        .all(|n| e.get(n).is_none());
                let status = prior.is_some_and(|mob| mob.gauge);
                self.mobs.insert(
                    game,
                    Mob {
                        zone: id(&e["huntingZoneId"]),
                        template: id(&e["templateId"]),
                        loc: position(&e["loc"]),
                        hostile,
                        gauge: status,
                    },
                );
                if ready != self.can_target(&self.mobs[&game])
                    || self.target == Some(game) && !self.can_target(&self.mobs[&game])
                {
                    self.choose_target(true);
                }
            }
            "S_BOSS_GAGE_INFO" if damage::number(&e["curHp"]) <= 0. => {
                self.remove_mob(game_id(&e["id"]))
            }
            "S_BOSS_GAGE_INFO" | "S_BOSS_GAGE_STACK_INFO" => {
                let game = if name == "S_BOSS_GAGE_INFO" {
                    game_id(&e["id"])
                } else {
                    game
                };
                if game != 0 && !self.gone.contains(&game) {
                    let before = self.mobs.get(&game).is_some_and(|mob| mob.gauge);
                    self.mobs
                        .entry(game)
                        .or_insert_with(|| Mob {
                            zone: id(&e["huntingZoneId"]),
                            template: id(&e["templateId"]),
                            loc: None,
                            hostile: true,
                            gauge: true,
                        })
                        .gauge = true;
                    let mob = &self.mobs[&game];
                    self.lookup.note_boss(mob.zone, mob.template);
                    // The one that is fought goes before others around it.
                    if !before && self.can_target(&self.mobs[&game]) {
                        self.choose_target(true);
                    }
                }
            }
            "S_DESPAWN_NPC" => self.remove_mob(game),
            "S_CREATURE_CHANGE_HP" if damage::number(&e["curHp"]) <= 0. => {
                self.remove_mob(game_id(&e["target"]))
            }
            "S_PLAYER_STAT_UPDATE" if self.me.id != 0 => {
                self.me.stats = Some(Baseline {
                    stats: Stats::read(e),
                    cards: None,
                    collections: None,
                    buffs: self.me.buffs.clone(),
                });
                self.capture_stat_sources();
            }
            "S_ABNORMALITY_BEGIN" | "S_ABNORMALITY_REFRESH"
                if game_id(&e["target"]) == self.me.id =>
            {
                self.me.buffs.insert(id(&e["id"]));
            }
            "S_ABNORMALITY_END" if game_id(&e["target"]) == self.me.id => {
                self.me.buffs.remove(&id(&e["id"]));
            }
            "C_MOUNT_CARD"
            | "C_UNMOUNT_CARD"
            | "C_ACTIVATE_CARD_COMBINE_LIST"
            | "C_DEACTIVATE_CARD_COMBINE_LIST" => self.manual_change(),
            "S_CARD_DATA" if game != 0 && game == self.me.id => {
                self.cards.owned = catalog::rows(&e["cards"])
                    .map(|c| (id(&c["cardId"]), id(&c["cardCount"])))
                    .collect();
                self.cards.presets = catalog::rows(&e["presets"])
                    .map(|p| {
                        (
                            id(&p["index"]),
                            catalog::rows(&p["presetCards"])
                                .map(|c| id(&c["cardId"]))
                                .collect(),
                        )
                    })
                    .collect();
                self.cards.preset = id(&e["currentPreset"]);
                self.cards.level = id(&e["collectionLevel"]);
                self.cards.cards_ready = true;
                self.capture_stat_sources();
                confirmed = self.snapshot_confirms(true);
            }
            "S_REGISTER_CARD" => {
                self.cards.owned.insert(id(&e["cardId"]), id(&e["count"]));
            }
            "S_CARD_COLLECTION_BOOK_LEVEL_UP" => self.cards.level = id(&e["collectionLevel"]),
            "S_CHANGE_CARD_PRESET" => {
                let preset = id(&e["preset"]);
                if self.cards.cards_ready && preset != self.cards.preset {
                    self.manual_change();
                }
                self.cards.preset = preset;
            }
            "S_CARD_DATA_RESET" => {
                self.cancel_selection();
                self.pending = None;
                self.cards = Collection::default();
                self.request_snapshots(d, false)?;
            }
            "S_MOUNT_CARD" | "S_UNMOUNT_CARD" => {
                let preset = self.cards.presets.entry(id(&e["preset"])).or_default();
                if name == "S_MOUNT_CARD" {
                    preset.insert(id(&e["id"]));
                } else {
                    preset.remove(&id(&e["id"]));
                }
            }
            "S_ACTIVATE_CARD_COMBINE_LIST_DATA" if game != 0 && game == self.me.id => {
                self.cards.active = catalog::rows(&e["combineList"])
                    .map(|entry| id(&entry["id"]))
                    .collect();
                self.cards.combines_ready = true;
                self.capture_stat_sources();
                confirmed = self.snapshot_confirms(false);
            }
            "S_ACTIVATE_CARD_COMBINE_LIST" => {
                self.cards.active.insert(id(&e["id"]));
            }
            "S_DEACTIVATE_CARD_COMBINE_LIST" => {
                self.cards.active.remove(&id(&e["id"]));
            }
            _ => {}
        }
        if confirmed || self.pending.is_some_and(|(op, _)| op.matches(name, e)) {
            self.pending = None;
            self.send_next(d)?;
        }
        Ok(())
    }
    fn snapshot_confirms(&self, is_cards: bool) -> bool {
        self.pending.is_some_and(|(op, _)| {
            matches!(op, Operation::Equip { .. }) == is_cards && op.present(&self.cards)
        })
    }
    fn next_operation(&self, plan: &Plan) -> Option<Operation> {
        if let Some(wanted_cards) = plan.cards.as_ref() {
            let preset = self.cards.preset;
            if let Some((card, add)) = deck_step(
                self.lookup.catalog.as_deref(),
                self.cards.level,
                &self.cards.equipped(),
                wanted_cards,
            ) {
                return Some(Operation::Equip { preset, card, add });
            }
        }
        let wanted = plan.collections.as_ref()?;
        if let Some(&id) = self.cards.active.iter().find(|id| !wanted.contains(id)) {
            return Some(Operation::Effect { id, add: false });
        }
        wanted
            .iter()
            .find(|id| !self.cards.active.contains(id))
            .map(|&id| Operation::Effect { id, add: true })
    }

    fn damage_model(&self, catalog: &Catalog, mode: &Mode, npc: &Npc) -> Option<Model> {
        let baseline = self.me.stats.as_ref()?;
        let skills = self.lookup.skills.get(&self.me.template)?;
        let mut model = Model::profile(
            baseline.stats.clone(),
            skills,
            mode.magical,
            self.me.ranks.as_ref()?,
        )?;
        let equipped: Vec<_> = baseline
            .cards
            .as_ref()?
            .iter()
            .filter_map(|id| catalog.cards.get(id))
            .flat_map(|card| card.passives.iter().copied())
            .chain(baseline.collections.as_ref()?.iter().copied())
            .collect();
        let fixed = Effects::from_passives(catalog, &equipped, npc, true, mode.healer_support);
        if baseline
            .buffs
            .iter()
            .any(|id| catalog.ignored_procs.contains(id) && !catalog.abnormalities.contains_key(id))
        {
            return None;
        }
        for &stat in damage::BASE_STATS {
            let from_buffs = baseline
                .buffs
                .iter()
                .filter_map(|id| catalog.abnormalities.get(id))
                .flat_map(|buff| &buff.effects)
                .filter(|(typ, _)| stat.types().contains(typ))
                .map(|(_, amount)| amount)
                .sum::<f64>();
            let value = &mut model.stats.values[stat as usize];
            *value -= fixed.additive[stat as usize] + from_buffs;
            // Subtracting leaves tiny rounding rests. Without them equal stats stay equal.
            *value = (*value * 1e6).round() / 1e6;
        }
        // These do not change damage.
        for stat in [damage::Stat::PhysicalDefense, damage::Stat::MagicalDefense] {
            model.stats.values[stat as usize] = 0.;
        }
        model.healer = self.healer_shred();
        model.crit_rate = mode.crit_rate;
        Some(model)
    }
    /// What is still missing to choose cards, as something the player can read.
    fn missing(&self) -> Option<&'static str> {
        if self.me.id == 0 || self.me.ranks.is_none() {
            return Some(
                "I was started after you logged in, so I don't know your skills yet. \
                 Go back to the character list and log in again.",
            );
        }
        let Some(catalog) = &self.lookup.catalog else {
            return Some("Still reading the card list of the game.");
        };
        if !self.cards.cards_ready || !self.cards.combines_ready {
            return Some("The game has not sent your cards yet. I keep asking.");
        }
        let Some(stats) = &self.me.stats else {
            return Some(
                "The game has not sent your stats yet. \
                 Take off a piece of gear and put it back on, then it does.",
            );
        };
        if !catalog.levels.contains_key(&self.cards.level) {
            return Some("The game files don't know the level of your card book.");
        }
        match self.lookup.skills.get(&self.me.template) {
            None => return Some("Still reading your skills from the game files."),
            Some(skills) if skills.is_empty() => {
                return Some(
                    "Your skills could not be read from the game files. \
                     Type /8 bcards refresh to try again.",
                )
            }
            _ => {}
        }
        stats
            .buffs
            .iter()
            .any(|id| catalog.ignored_procs.contains(id) && !catalog.abnormalities.contains_key(id))
            .then_some("Waiting for a card bonus to run out, because I don't know what it does.")
    }
    /// Tells the player why a boss that is here gets no cards. Once for each reason.
    fn explain(&mut self, d: &mut Dispatch, now: u64) -> Result<()> {
        if !self.cfg.enabled
            || self.me.loading
            || self.blocked
            || self.plan.is_some()
            || self.computing.is_some()
            || now < self.due.saturating_add(EXPLAIN_MS)
            // Without the card list nothing is a target yet.
            || !self.apply && !(self.lookup.catalog.is_none() && self.mobs.values().any(|mob| mob.gauge))
        {
            return Ok(());
        }
        let Some(text) = self.missing().filter(|&text| self.told != Some(text)) else {
            return Ok(());
        };
        self.told = Some(text);
        self.say(d, &format!("A boss is here, but I can't choose cards. {text}"))
    }
    /// What a plan for this kind of boss would be made from, once everything is known.
    fn request(&self, npc: &Npc) -> Option<(Arc<Catalog>, Request)> {
        let catalog = self.lookup.catalog.clone()?;
        let job = (self.me.template % 100).saturating_sub(1) as usize;
        let mode = self.cfg.mode(job)?;
        if !self.cards.cards_ready || !self.cards.combines_ready {
            return None;
        }
        let limits = *catalog.levels.get(&self.cards.level)?;
        let equipped = self.cards.equipped();
        let model = self.damage_model(&catalog, &mode, npc)?;
        let owned = self.cards.owned.clone();
        let manage_cards = self.cfg.change_deck && deck_known(&catalog, &owned, &equipped);
        let request = Request {
            npc: npc.clone(),
            model,
            mode,
            limits,
            manage_cards,
            equipped,
            active: self.cards.active.clone(),
            owned,
        };
        Some((catalog, request))
    }
    fn target_request(&self) -> Option<(Arc<Catalog>, Request)> {
        let id = self.target?;
        self.can_target(self.mobs.get(&id)?)
            .then(|| self.request(self.kind(id)?))?
    }
    /// Uses a plan that is already there, or has one made.
    fn start_plan(&mut self, d: &mut Dispatch) -> Result<()> {
        if self.computing.as_ref().is_some_and(|job| job.revision == Some(self.revision)) {
            return Ok(());
        }
        let Some((catalog, request)) = self.target_request() else {
            return Ok(());
        };
        if let Some(plan) = self.plans.get(&catalog, &request).cloned() {
            return self.use_plan(d, plan);
        }
        match &self.computing {
            None => self.compute(catalog, request, Some(self.revision))?,
            // Already made ahead right now. Wait for it.
            Some(job) if *job.request == request => {}
            Some(_) => self.stop_job(),
        }
        Ok(())
    }
    /// Lets the running calculation end early. Its thread is gone once the result is read.
    fn stop_job(&self) {
        if let Some(job) = &self.computing {
            job.stop.store(true, Ordering::Relaxed);
        }
    }
    fn compute(
        &mut self,
        catalog: Arc<Catalog>,
        request: Request,
        revision: Option<u64>,
    ) -> Result<()> {
        let request = Arc::new(request);
        let (send, result) = mpsc::sync_channel(1);
        let wake = self.wake.clone();
        let stop = Arc::new(AtomicBool::new(false));
        let (data, input, stopped) = (catalog.clone(), request.clone(), stop.clone());
        std::thread::Builder::new()
            .name("auto-boss-cards".into())
            .spawn(move || {
                if send.send(input.plan(&data, &stopped)).is_ok() {
                    let callback = wake.lock().unwrap().clone();
                    if let Some(callback) = callback {
                        callback();
                    }
                }
            })?;
        self.computing = Some(Job {
            revision,
            catalog,
            request,
            stop,
            result,
        });
        Ok(())
    }
    /// Makes the next missing plan for the bosses of this dungeon, while there is nothing else to do.
    fn prepare(&mut self, now: u64) -> Result<()> {
        if !self.cfg.enabled
            || self.apply
            || self.blocked
            || self.me.loading
            || !self.me.alive
            || self.me.combat
            || self.pending.is_some()
            || self.computing.is_some()
            || now < self.next_prepare
            || self.lookup.dungeon.continent != self.continent
        {
            return Ok(());
        }
        loop {
            let dungeon = &self.lookup.dungeon;
            let Some((catalog, request)) = dungeon
                .bosses
                .iter()
                .chain(&dungeon.others)
                .take(plans::KINDS)
                .nth(self.prepared)
                .and_then(|npc| self.request(npc))
            else {
                break;
            };
            self.prepared += 1;
            if self.plans.get(&catalog, &request).is_none() {
                return self.compute(catalog, request, None);
            }
        }
        self.prepared = 0;
        self.next_prepare = now.saturating_add(PREPARE_MS);
        Ok(())
    }
    fn use_plan(&mut self, d: &mut Dispatch, plan: Plan) -> Result<()> {
        self.told = None;
        if self.apply {
            let message = self.plan_message(&plan);
            let tail = if self.me.combat {
                " | changes after combat"
            } else {
                ""
            };
            self.say(d, &format!("{message}{tail}"))?;
        }
        self.plan = Some(plan);
        Ok(())
    }
    fn plan_message(&self, plan: &Plan) -> String {
        let target = self
            .target
            .and_then(|id| self.mobs.get(&id))
            .map(|m| {
                let species = self
                    .lookup
                    .zones
                    .get(&m.zone)
                    .and_then(|zone| zone.get(&m.template))
                    .map(|n| n.species);
                let label = species
                    .and_then(|id| self.lookup.catalog.as_ref()?.species.get(&id))
                    .map_or("", String::as_str);
                format!("{}:{} {label}", m.zone, m.template)
            })
            .unwrap_or_default();
        format!(
            "{target} | Cards {} | Collections {} | {} {:+.4}{}{}{}",
            plan.cards
                .as_ref()
                .map_or_else(|| "unchanged".into(), |ids| format!("{ids:?}")),
            plan.collections
                .as_ref()
                .map_or_else(|| "unchanged".into(), |ids| format!("{ids:?}")),
            plan.primary.name(),
            plan.primary_gain,
            plan.damage_gain.map_or_else(String::new, |gain| format!(
                " | estimated damage {:+.2}%",
                gain * 100.
            )),
            if plan.overlaps {
                " | overlapping effects use the lower value"
            } else {
                ""
            },
            plan.damage_gain.map_or_else(String::new, |_| {
                plan.healer.as_ref().map_or_else(
                    || " | healer shred 0".into(),
                    |healer| {
                        format!(
                            " | shred {:.1} (healer mresist {})",
                            healer.flat(),
                            format_mresist(healer.magical_defense),
                        )
                    },
                )
            })
        )
    }
    fn status(&self) -> String {
        let mut flags = vec![if self.cfg.enabled {
            "enabled"
        } else {
            "disabled"
        }];
        if self.lookup.catalog.is_none() {
            flags.push("waiting for client catalog");
        }
        if !self.cards.cards_ready {
            flags.push("waiting for cards");
        }
        if !self.cards.combines_ready {
            flags.push("waiting for collection effects");
        }
        if self.me.ranks.is_none() {
            flags.push("waiting for your skills, log in again");
        }
        if self.me.stats.is_none() {
            flags.push("waiting for your stats");
        }
        if self.cfg.change_deck
            && self.cards.cards_ready
            && self.lookup.catalog.as_ref().is_some_and(|catalog| {
                !deck_known(catalog, &self.cards.owned, &self.cards.equipped())
            })
        {
            flags.push("your deck has a card that is not complete, so the deck stays as it is");
        }
        if self.me.loading {
            flags.push("loading");
        }
        if self.me.combat {
            flags.push("in combat");
        }
        if self.blocked {
            flags.push("paused after an error. Use bcards refresh");
        }
        if let Some((op, _)) = self.pending {
            flags.push(op.reply());
        }
        let target = self.target.and_then(|id| self.mobs.get(&id)).map_or_else(
            || "no eligible target".into(),
            |m| format!("target {}:{}", m.zone, m.template),
        );
        format!(
            "{}; healer mresist {} (shred {:.1}); {target}",
            flags.join("; "),
            format_mresist(self.cfg.healer_mresist),
            damage::HealerShred::flat_for(self.cfg.healer_mresist),
        )
    }
    fn sync_config(&mut self) {
        let cfg = Config::read(&self.settings.data_shared());
        if self.cfg != cfg {
            self.cfg = cfg;
            self.choose_target(true);
            self.select(true);
        }
    }
    fn healer_shred(&self) -> Option<damage::HealerShred> {
        Some(damage::HealerShred {
            magical_defense: self.cfg.healer_mresist,
        })
    }
    fn mresist_status(&self) -> String {
        format!(
            "Healer Magic Resistance {} | shred {:.1}",
            format_mresist(self.cfg.healer_mresist),
            damage::HealerShred::flat_for(self.cfg.healer_mresist),
        )
    }
    fn handle_mresist(&mut self, d: &mut Dispatch, args: &[String]) -> Result<()> {
        let Some(raw) = args.first() else {
            return self.say(
                d,
                &format!("{} (use bcards mresist <value> to change)", self.mresist_status()),
            );
        };
        if args.len() > 1 {
            return self.say(
                d,
                &format!(
                    "Usage: bcards mresist <non-negative number> (current: {})",
                    self.mresist_status(),
                ),
            );
        }
        let Some(value) = parse_mresist(raw) else {
            return self.say(
                d,
                &format!(
                    "Invalid value \"{raw}\". Usage: bcards mresist <non-negative number> (current: {})",
                    self.mresist_status(),
                ),
            );
        };
        let stored = if value.fract() == 0.0 && value <= (u64::MAX as f64) {
            json!(value as u64)
        } else {
            json!(value)
        };
        self.settings.change("healerMagicResist", stored, true)?;
        self.sync_config();
        self.say(
            d,
            &format!(
                "Healer Magic Resistance set to {} | shred {:.1}",
                format_mresist(self.cfg.healer_mresist),
                damage::HealerShred::flat_for(self.cfg.healer_mresist),
            ),
        )
    }
    fn poll(&mut self, d: &mut Dispatch) -> Result<()> {
        let now = (self.clock)();
        if now >= self.next_config_read {
            self.next_config_read = now.saturating_add(250);
            self.sync_config();
            self.look_around();
            let ready = self.cards.cards_ready && self.cards.combines_ready;
            if ready {
                self.asked = 0;
            } else if self.cfg.enabled
                && self.me.alive
                && self.last_snapshot.is_none_or(|last| {
                    now.saturating_sub(last) >= SNAPSHOT_MS * self.asked.clamp(1, 6)
                })
            {
                self.request_snapshots(d, true)?;
            }
        }
        let template = (self.me.template != 0
            && self
                .cfg
                .mode((self.me.template % 100).saturating_sub(1) as usize)
                .is_some())
        .then_some(self.me.template);
        let zone = self
            .mobs
            .values()
            .find(|mob| {
                (mob.hostile || self.is_boss(mob)) && !self.lookup.zones.contains_key(&mob.zone)
            })
            .map(|mob| mob.zone);
        let had_catalog = self.lookup.catalog.is_some();
        let continent = (self.cfg.enabled && !self.me.loading).then_some(self.continent);
        match self.lookup.poll(now, template, zone, continent) {
            Ok(true) => {
                if !had_catalog {
                    if let Some(catalog) = &self.lookup.catalog {
                        if let Err(error) = write_collections_cache(&self.root, catalog) {
                            self.chat.log(&format!(
                                "[Auto Boss Cards] Could not cache collections: {error:#}"
                            ));
                        }
                    }
                }
                self.capture_stat_sources();
                self.choose_target(true);
            }
            Ok(false) => {}
            Err(error) => self.say(d, &format!("Could not load card data. {error:#}"))?,
        }
        if let Some(job) = &self.computing {
            let result = match job.result.try_recv() {
                Ok(result) => Some(result),
                Err(mpsc::TryRecvError::Empty) => None,
                Err(mpsc::TryRecvError::Disconnected) => {
                    Some(Err(anyhow::anyhow!("Loadout planner stopped")))
                }
            };
            if let Some((job, result)) = result.and_then(|r| Some((self.computing.take()?, r))) {
                let wanted = job.revision == Some(self.revision);
                match result {
                    Ok(plan) => {
                        self.plans.keep(job.catalog, job.request, plan.clone());
                        if wanted {
                            self.use_plan(d, plan)?;
                        }
                    }
                    Err(error) if wanted => {
                        self.blocked = true;
                        self.say(
                            d,
                            &format!(
                                "Could not choose cards for this boss. I try again at the next one. {error:#}"
                            ),
                        )?;
                    }
                    Err(_) if job.stop.load(Ordering::Relaxed) => self.prepared = 0,
                    // Trying the same again right away would fail the same way.
                    Err(_) => self.next_prepare = now.saturating_add(60 * PREPARE_MS),
                }
            }
        }
        if self.expected.as_ref().is_some_and(|expected| now >= expected.until) {
            let waiting = self.target == Some(EXPECTED);
            self.forget_expected();
            if waiting {
                self.cancel_selection();
            }
        }
        self.prepare(now)?;
        if let Some((op, deadline)) = self.pending {
            if now >= deadline {
                self.pending = None;
                self.unanswered += 1;
                if self.unanswered <= RETRIES {
                    // See what the game really did, and go on from there.
                    self.cards.cards_ready = false;
                    self.cards.combines_ready = false;
                    return self.request_snapshots(d, true);
                }
                self.blocked = true;
                self.say(
                    d,
                    &format!(
                        "No acknowledgement for {}. Use bcards refresh to retry.",
                        op.request()
                    ),
                )?;
                self.request_snapshots(d, false)?;
            }
            return Ok(());
        }
        self.explain(d, now)?;
        self.send_next(d)
    }
    /// Sends the next change, one at a time. Also called as soon as the last one is confirmed.
    fn send_next(&mut self, d: &mut Dispatch) -> Result<()> {
        let now = (self.clock)();
        if self.pending.is_some()
            || self.me.loading
            || !self.me.alive
            || self.blocked
            || !self.apply
            || !self.cfg.enabled
            || now < self.due
        {
            return Ok(());
        }
        if self.plan.is_none() {
            self.start_plan(d)?;
        }
        if self.me.combat || !self.cards.cards_ready || !self.cards.combines_ready {
            return Ok(());
        }
        let Some(plan) = self.plan.as_ref() else {
            return Ok(());
        };
        let Some(op) = self.next_operation(plan) else {
            self.apply = false;
            return Ok(());
        };
        let payload = op.payload(self.me.id);
        if packet::send(d, op.request(), 1, payload)? {
            self.pending = Some((op, now.saturating_add(config::ACK_TIMEOUT_MS)));
        } else {
            self.blocked = true;
            self.say(d, "Card change was blocked. Use bcards refresh to retry.")?;
        }
        Ok(())
    }
}

/// Who is playing, when the mod is switched on in the middle of it, and where.
fn character(known: &Value, loading: bool) -> (Character, Id) {
    let mut me = Character {
        loading: true,
        ..Default::default()
    };
    me.id = game_id(&known["gameId"]);
    if me.id == 0 {
        return (me, 0);
    }
    me.template = id(&known["templateId"]);
    me.alive = known["alive"] != false;
    me.reviving = !me.alive;
    me.combat = known["status"] == 1;
    me.loading = loading;
    (me, id(&known["zone"]))
}

pub(crate) fn install(
    root: &Path,
    runtime: &mut Runtime,
    owner: &Owner,
    dispatch: &mut Dispatch,
    chat: Arc<Chat>,
    clock: Millis,
    services: &Services,
) -> Result<Port> {
    let client = services
        .client
        .as_ref()
        .context("Auto Boss Cards needs the live client datacenter")?;
    wire::bind(dispatch)?;
    let settings = services.settings.get(ID)?;
    let cfg = Config::read(&settings.data_shared());
    let known = services.model.as_ref().map_or(Value::Null, |model| model.me.snapshot());
    let (me, continent) = character(&known, services.game.is_loading());
    let me_id = Arc::new(AtomicU64::new(me.id));
    let state = Arc::new(Mutex::new(Actor {
        me,
        me_id: me_id.clone(),
        cards: Collection::default(),
        lookup: Lookup::new(client, owner, services.wake.clone())?,
        mobs: IndexMap::new(),
        gone: VecDeque::new(),
        target: None,
        expected: None,
        continent,
        root: root.to_path_buf(),
        settings,
        cfg,
        chat,
        clock,
        wake: services.wake.clone(),
        revision: 0,
        plan: None,
        computing: None,
        plans: Plans::default(),
        prepared: 0,
        next_prepare: 0,
        apply: false,
        blocked: false,
        pending: None,
        due: 0,
        last_snapshot: None,
        asked: 0,
        unanswered: 0,
        after_revive: false,
        told: None,
        next_config_read: 0,
    }));
    let hooks = HookOptions {
        order: 1000.,
        filter: HookFilter {
            fake: Some(false),
            silenced: None,
            modified: None,
            ..Default::default()
        },
        once: false,
    };
    for name in [
        "S_LOGIN",
        "S_LOAD_TOPO",
        "S_DUNGEON_EVENT_MESSAGE",
        "S_SPAWN_ME",
        "S_SKILL_LIST",
        "S_USER_STATUS",
        "S_CREATURE_LIFE",
        "C_PLAYER_LOCATION",
        "S_NPC_LOCATION",
        "S_SPAWN_NPC",
        "S_DESPAWN_NPC",
        "S_BOSS_GAGE_INFO",
        "S_CREATURE_CHANGE_HP",
        "S_PLAYER_STAT_UPDATE",
        "S_ABNORMALITY_BEGIN",
        "S_ABNORMALITY_REFRESH",
        "S_ABNORMALITY_END",
    ]
    .into_iter()
    .chain(wire::VERSIONED.iter().copied())
    {
        let version = if wire::VERSIONED.contains(&name) { 1 } else { dispatch.latest_version(name)? };
        let actor = state.clone();
        if matches!(
            name,
            "S_CREATURE_LIFE"
                | "C_PLAYER_LOCATION"
                | "S_NPC_LOCATION"
                | "S_DESPAWN_NPC"
                | "S_CREATURE_CHANGE_HP"
                | "S_ABNORMALITY_BEGIN"
                | "S_ABNORMALITY_REFRESH"
                | "S_ABNORMALITY_END"
        ) {
            let layout = dispatch.flat_layout(name, Some(version)).ok().flatten();
            let f_game_id = layout.as_ref().and_then(|l| l.field("gameId"));
            let f_alive = layout.as_ref().and_then(|l| l.field("alive"));
            let f_loc = layout.as_ref().and_then(|l| l.field("loc"));
            let f_target = layout.as_ref().and_then(|l| l.field("target"));
            let f_cur_hp = layout.as_ref().and_then(|l| l.field("curHp"));
            let f_id = layout.as_ref().and_then(|l| l.field("id"));
            let my_id = me_id.clone();
            runtime.hook_lazy_readonly(
                owner,
                dispatch,
                name,
                version,
                hooks.clone(),
                move |d, view, _, _| {
                    if let Some(r) = view.flat_header() {
                        match name {
                            "S_CREATURE_LIFE" => {
                                if let (Some(fg), Some(fa)) = (f_game_id, f_alive) {
                                    let game = r.read_u64(fg).unwrap_or(0);
                                    let alive = r.read_bool(fa).unwrap_or(false);
                                    if alive && game != my_id.load(Ordering::Acquire) {
                                        return None;
                                    }
                                    let mut actor = actor.lock().unwrap();
                                    if game == actor.me.id {
                                        actor.life(alive);
                                        if actor.me.alive
                                            && (!actor.cards.cards_ready
                                                || !actor.cards.combines_ready)
                                        {
                                            if let Err(error) = actor.request_snapshots(d, true) {
                                                actor.chat.log(&format!(
                                                    "[Auto Boss Cards] {name}: {error:#}"
                                                ));
                                            }
                                        }
                                    } else if !alive {
                                        actor.remove_mob(game);
                                    }
                                    return None;
                                }
                            }
                            "C_PLAYER_LOCATION" => {
                                if let Some(fl) = f_loc {
                                    let loc = r.read_vec3(fl).map(|v| [v.x, v.y, v.z]);
                                    actor.lock().unwrap().me.loc = loc;
                                    return None;
                                }
                            }
                            "S_NPC_LOCATION" => {
                                if let (Some(fg), Some(fl)) = (f_game_id, f_loc) {
                                    let game = r.read_u64(fg).unwrap_or(0);
                                    let loc = r.read_vec3(fl).map(|v| [v.x, v.y, v.z]);
                                    let mut actor = actor.lock().unwrap();
                                    if let Some(mob) = actor.mobs.get_mut(&game) {
                                        mob.loc = loc;
                                    }
                                    return None;
                                }
                            }
                            "S_DESPAWN_NPC" => {
                                if let Some(fg) = f_game_id {
                                    let game = r.read_u64(fg).unwrap_or(0);
                                    actor.lock().unwrap().remove_mob(game);
                                    return None;
                                }
                            }
                            "S_CREATURE_CHANGE_HP" => {
                                if let (Some(ft), Some(fc)) = (f_target, f_cur_hp) {
                                    if r.read_i64(fc).unwrap_or(0) <= 0 {
                                        let target = r.read_u64(ft).unwrap_or(0);
                                        actor.lock().unwrap().remove_mob(target);
                                    }
                                    return None;
                                }
                            }
                            "S_ABNORMALITY_BEGIN" | "S_ABNORMALITY_REFRESH" => {
                                if let (Some(ft), Some(fi)) = (f_target, f_id) {
                                    let target = r.read_u64(ft).unwrap_or(0);
                                    if target != my_id.load(Ordering::Acquire) {
                                        return None;
                                    }
                                    let abn_id = r.read_u32(fi).unwrap_or(0);
                                    let mut actor = actor.lock().unwrap();
                                    if target == actor.me.id {
                                        actor.me.buffs.insert(abn_id);
                                    }
                                    return None;
                                }
                            }
                            "S_ABNORMALITY_END" => {
                                if let (Some(ft), Some(fi)) = (f_target, f_id) {
                                    let target = r.read_u64(ft).unwrap_or(0);
                                    if target != my_id.load(Ordering::Acquire) {
                                        return None;
                                    }
                                    let abn_id = r.read_u32(fi).unwrap_or(0);
                                    let mut actor = actor.lock().unwrap();
                                    if target == actor.me.id {
                                        actor.me.buffs.remove(&abn_id);
                                    }
                                    return None;
                                }
                            }
                            _ => {}
                        }
                    }
                    let Ok(fields) = view.parsed(d) else {
                        return None;
                    };
                    let event = toolbox_plugin::game_model::shared_packet(d, version, fields);
                    let mut actor = actor.lock().unwrap();
                    if let Err(error) = actor.observe(d, name, &event) {
                        actor
                            .chat
                            .log(&format!("[Auto Boss Cards] {name}: {error:#}"));
                    }
                    None
                },
            )?;
            continue;
        }
        runtime.hook_parsed_readonly(
            owner,
            dispatch,
            name,
            version,
            hooks.clone(),
            move |d, fields, _, _| {
                let event = toolbox_plugin::game_model::shared_packet(d, version, fields);
                let mut actor = actor.lock().unwrap();
                if let Err(error) = actor.observe(d, name, &event) {
                    actor
                        .chat
                        .log(&format!("[Auto Boss Cards] {name}: {error:#}"));
                }
                None
            },
        )?;
    }
    for name in ["S_RETURN_TO_LOBBY", "C_CHANGE_CARD_PRESET"] {
        let actor = state.clone();
        runtime.hook_event(owner, dispatch, name, hooks.clone(), move |_, _| {
            let mut actor = actor.lock().unwrap();
            match name {
                "S_RETURN_TO_LOBBY" => {
                    actor.changing_zone();
                    actor.continent = 0;
                    actor.me_id.store(0, Ordering::Release);
                    actor.me = Character {
                        loading: true,
                        ..Default::default()
                    };
                    actor.cards = Collection::default();
                }
                _ => actor.manual_change(),
            }
            None
        })?;
    }
    let commands = state.clone();
    let settings_bank = services.settings.clone();
    runtime.register_command(owner, &["bcards", "bosscards"], move |_, d, args| {
        let mut actor = commands.lock().unwrap();
        match args.first().map(|s| s.to_ascii_lowercase()).as_deref() {
            None | Some("ui") => settings_bank.request_window(ID),
            Some("mresist") => actor.handle_mresist(d, &args[1..])?,
            Some("refresh") => {
                actor.lookup.retry();
                actor.told = None;
                actor.plans.clear();
                actor.select(true);
                actor.cards.cards_ready = false;
                actor.cards.combines_ready = false;
                actor.request_snapshots(d, true)?;
                actor.say(d, &actor.status())?;
            }
            _ => actor.say(d, "bcards [mresist <value> | refresh]")?,
        }
        Ok(Value::Null)
    })?;
    Ok(Port {
        poll: Some(Arc::new(move |dispatch| {
            state.lock().unwrap().poll(dispatch)
        })),
        ..Port::new(owner)
    })
}
