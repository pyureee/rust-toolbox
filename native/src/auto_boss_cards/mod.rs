//! Native port of Auto Boss Cards 1.6.30-sheet.1.
mod catalog;
mod config;
mod damage;
mod lookup;
mod planner;
#[cfg(test)]
mod tests;
mod wire;

use self::{
    catalog::{Catalog, Id, Npc},
    config::{Config, Mode},
    damage::{Model, Stats},
    lookup::Lookup,
    planner::{Effects, Owned, Plan, Selected},
};
use crate::{
    chat::Chat,
    packet,
    ports::{Millis, Port, Services},
    runtime::{Owner, Runtime},
    settings::Settings,
};
use anyhow::{Context, Result};
use indexmap::IndexMap;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, VecDeque},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicU64, Ordering},
        mpsc, Arc, Mutex,
    },
};
use toolbox_core::{Dispatch, HookFilter, HookOptions};

pub(crate) use config::defaults;
const NAME: &str = "Auto Boss Cards";
const COLLECTIONS_CACHE: &str = "modules/auto-boss-cards/collections.json";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CollectionOption {
    pub id: u32,
    pub label: String,
    pub detail: String,
}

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

pub fn read_collections(root: &Path) -> Vec<CollectionOption> {
    let path = root.join(COLLECTIONS_CACHE);
    let Ok(raw) = std::fs::read_to_string(path) else {
        return Vec::new();
    };
    serde_json::from_str(raw.trim_start_matches('\u{feff}')).unwrap_or_default()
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

pub fn flat_shred(mresist: f64) -> f64 {
    damage::HealerShred::flat_for(mresist)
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
pub fn format_mresist(value: f64) -> String {
    if value.fract() == 0.0 && value >= 0.0 && value <= (u64::MAX as f64) {
        format!("{}", value as u64)
    } else {
        format!("{value:.1}")
    }
}

pub fn parse_mresist(raw: &str) -> Option<f64> {
    let cleaned: String = raw
        .trim()
        .chars()
        .filter(|&c| c != ',' && c != '_')
        .collect();
    if cleaned.is_empty() {
        return None;
    }
    let value: f64 = cleaned.parse().ok()?;
    (value.is_finite() && value >= 0.0).then_some(value)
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

struct Actor {
    me: Character,
    me_id: Arc<AtomicU64>,
    cards: Collection,
    lookup: Lookup,
    mobs: IndexMap<u64, Mob>,
    gone: VecDeque<u64>,
    target: Option<u64>,
    root: PathBuf,
    settings: Arc<Settings>,
    cfg: Config,
    chat: Arc<Chat>,
    clock: Millis,
    wake: crate::transport::WakeSlot,
    revision: u64,
    plan: Option<Plan>,
    computing: Option<(u64, mpsc::Receiver<Result<Plan>>)>,
    apply: bool,
    blocked: bool,
    pending: Option<(Operation, u64)>,
    due: u64,
    last_snapshot: Option<u64>,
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
    }
    fn select(&mut self, allow: bool) {
        self.cancel_selection();
        self.blocked = false;
        self.apply = allow && self.target.is_some() && self.me.alive && !self.me.reviving;
        self.due = (self.clock)().saturating_add(config::OPERATION_DELAY_MS);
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
        self.last_snapshot = None;
        self.select(false);
    }
    fn life(&mut self, alive: bool) {
        self.me.alive = alive;
        if alive {
            self.me.reviving = false;
        }
        if !alive {
            self.me.reviving = true;
            self.cancel_selection();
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
        (mob.hostile || mob.gauge)
            && (mob.gauge || self.distance(mob) <= config::DETECTION_RANGE as f64 * 100.)
    }
    fn choose_target(&mut self, allow: bool) {
        if self.me.loading {
            return;
        }
        let next = self
            .mobs
            .iter()
            .filter(|(_, mob)| self.can_target(mob))
            .min_by(|(_, a), (_, b)| self.distance(a).total_cmp(&self.distance(b)))
            .map(|(&id, _)| id);
        if next != self.target {
            self.target = next;
            self.select(allow);
        }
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
            stat.cards = self.cards.presets.get(&self.cards.preset).cloned();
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
        match name {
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
            }
            "S_SPAWN_ME" => {
                let select = !self.me.reviving && self.me.alive;
                self.me.loading = false;
                self.me.loc = position(&e["loc"]);
                self.life(e["alive"] != false);
                self.me.reviving = !self.me.alive;
                if !self.cards.cards_ready || !self.cards.combines_ready {
                    self.request_snapshots(d, true)?;
                }
                if self.target.is_none() {
                    self.choose_target(select);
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
            "S_SPAWN_NPC" if game != 0 => {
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
                    let before = self.mobs.get(&game).is_some_and(|mob| self.can_target(mob));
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
            | "C_DEACTIVATE_CARD_COMBINE_LIST" => self.cancel_selection(),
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
                self.confirm_snapshot(true);
            }
            "S_REGISTER_CARD" => {
                self.cards.owned.insert(id(&e["cardId"]), id(&e["count"]));
            }
            "S_CARD_COLLECTION_BOOK_LEVEL_UP" => self.cards.level = id(&e["collectionLevel"]),
            "S_CHANGE_CARD_PRESET" => {
                let preset = id(&e["preset"]);
                if self.cards.cards_ready && preset != self.cards.preset {
                    self.cancel_selection();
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
                self.confirm_snapshot(false);
            }
            "S_ACTIVATE_CARD_COMBINE_LIST" => {
                self.cards.active.insert(id(&e["id"]));
            }
            "S_DEACTIVATE_CARD_COMBINE_LIST" => {
                self.cards.active.remove(&id(&e["id"]));
            }
            _ => {}
        }
        if self.pending.is_some_and(|(op, _)| op.matches(name, &e)) {
            self.complete();
        }
        Ok(())
    }
    fn confirm_snapshot(&mut self, is_cards: bool) {
        if self.pending.is_some_and(|(op, _)| {
            matches!(op, Operation::Equip { .. }) == is_cards && op.present(&self.cards)
        }) {
            self.complete();
        }
    }
    fn complete(&mut self) {
        self.pending = None;
        self.due = (self.clock)().saturating_add(config::OPERATION_DELAY_MS);
    }
    fn next_operation(&self, plan: &Plan) -> Option<Operation> {
        if let Some(wanted_cards) = plan.cards.as_ref() {
            let preset = self.cards.preset;
            let cards = self.cards.presets.get(&preset)?;
            if let Some((card, add)) = deck_step(
                self.lookup.catalog.as_deref(),
                self.cards.level,
                cards,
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
            model.stats.values[stat as usize] -= fixed.additive[stat as usize] + from_buffs;
        }
        model.healer = self.healer_shred();
        Some(model)
    }
    fn start_plan(&mut self) -> Result<()> {
        let Some(catalog) = self.lookup.catalog.clone() else {
            return Ok(());
        };
        let Some((mob, npc)) = self
            .target
            .and_then(|id| self.mobs.get(&id))
            .and_then(|mob| Some((mob, self.lookup.zones.get(&mob.zone)?.get(&mob.template)?)))
        else {
            return Ok(());
        };
        if !self.can_target(mob) {
            return Ok(());
        }
        let job = (self.me.template % 100).saturating_sub(1) as usize;
        let Some(mode) = self.cfg.mode(job) else {
            return Ok(());
        };
        if !self.cards.cards_ready || !self.cards.combines_ready {
            return Ok(());
        }
        let Some(limits) = catalog.levels.get(&self.cards.level).copied() else {
            return Ok(());
        };
        let Some(equipped) = self.cards.presets.get(&self.cards.preset) else {
            return Ok(());
        };
        let Some(model) = self.damage_model(&catalog, &mode, npc) else {
            return Ok(());
        };
        let (owned, equipped, active, npc) = (
            self.cards.owned.clone(),
            equipped.clone(),
            self.cards.active.clone(),
            npc.clone(),
        );
        let manage_cards =
            self.cfg.change_deck && deck_known(&catalog, &owned, &equipped);
        let (send, recv) = mpsc::sync_channel(1);
        let wake = self.wake.clone();
        std::thread::Builder::new()
            .name("auto-boss-cards".into())
            .spawn(move || {
                let result = planner::plan(planner::Input {
                    catalog: &catalog,
                    owned: &owned,
                    equipped: &equipped,
                    active: &active,
                    limits,
                    mode: &mode,
                    npc: &npc,
                    species: true,
                    manage_cards,
                    manage: true,
                    model: Some(&model),
                });
                if send.send(result).is_ok() {
                    let callback = wake.lock().unwrap().clone();
                    if let Some(callback) = callback {
                        callback();
                    }
                }
            })?;
        self.computing = Some((self.revision, recv));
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
                " | estimated crit damage {:+.2}%",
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
            .find(|mob| (mob.hostile || mob.gauge) && !self.lookup.zones.contains_key(&mob.zone))
            .map(|mob| mob.zone);
        let had_catalog = self.lookup.catalog.is_some();
        match self.lookup.poll(template, zone) {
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
        if let Some((revision, receiver)) = &self.computing {
            let result = match receiver.try_recv() {
                Ok(result) => Some(result),
                Err(mpsc::TryRecvError::Empty) => None,
                Err(mpsc::TryRecvError::Disconnected) => {
                    Some(Err(anyhow::anyhow!("Loadout planner stopped")))
                }
            };
            if let Some(result) = result {
                let revision = *revision;
                self.computing.take();
                if revision == self.revision {
                    match result {
                        Ok(plan) => {
                            let message = self.plan_message(&plan);
                            if self.apply {
                                let tail = if self.me.combat {
                                    " | changes after combat"
                                } else {
                                    ""
                                };
                                self.say(d, &format!("{message}{tail}"))?;
                            }
                            self.plan = Some(plan);
                        }
                        Err(error) => {
                            self.blocked = true;
                            self.say(d, &format!("Selection paused. {error:#}"))?;
                        }
                    }
                }
            }
        }
        if let Some((op, deadline)) = self.pending {
            if now >= deadline {
                self.pending = None;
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
        if self.me.loading || !self.me.alive || self.blocked || now < self.due {
            return Ok(());
        }
        if self.plan.is_none() && self.computing.is_none() && self.apply && self.cfg.enabled {
            self.start_plan()?;
        }
        if !self.apply || !self.cfg.enabled || self.me.combat {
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
    let settings = services.settings.get("auto-boss-cards")?;
    let cfg = Config::read(&settings.data_shared());
    let me_id = Arc::new(AtomicU64::new(0));
    let state = Arc::new(Mutex::new(Actor {
        me: Character {
            loading: true,
            ..Default::default()
        },
        me_id: me_id.clone(),
        cards: Collection::default(),
        lookup: Lookup::new(client, owner, services.wake.clone())?,
        mobs: IndexMap::new(),
        gone: VecDeque::new(),
        target: None,
        root: root.to_path_buf(),
        settings,
        cfg,
        chat,
        clock,
        wake: services.wake.clone(),
        revision: 0,
        plan: None,
        computing: None,
        apply: false,
        blocked: false,
        pending: None,
        due: 0,
        last_snapshot: None,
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
        let (version, _) =
            dispatch.get_compiled_definition(name, wire::VERSIONED.contains(&name).then_some(1))?;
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
                    if let Some(r) = view.flat() {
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
                    let event = crate::game_model::shared_packet(d, version, fields);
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
                let event = crate::game_model::shared_packet(d, version, fields);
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
    for name in ["S_LOAD_TOPO", "S_RETURN_TO_LOBBY", "C_CHANGE_CARD_PRESET"] {
        let actor = state.clone();
        runtime.hook_event(owner, dispatch, name, hooks.clone(), move |_, _| {
            let mut actor = actor.lock().unwrap();
            match name {
                "S_LOAD_TOPO" => actor.changing_zone(),
                "S_RETURN_TO_LOBBY" => {
                    actor.changing_zone();
                    actor.me_id.store(0, Ordering::Release);
                    actor.me = Character {
                        loading: true,
                        ..Default::default()
                    };
                    actor.cards = Collection::default();
                }
                _ => actor.cancel_selection(),
            }
            None
        })?;
    }
    let commands = state.clone();
    let settings_bank = services.settings.clone();
    runtime.register_command(owner, &["bcards", "bosscards"], move |_, d, args| {
        let mut actor = commands.lock().unwrap();
        match args.first().map(|s| s.to_ascii_lowercase()).as_deref() {
            None | Some("ui") => settings_bank.request_window("auto-boss-cards"),
            Some("mresist") => actor.handle_mresist(d, &args[1..])?,
            Some("refresh") => {
                actor.lookup.retry();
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
        owner: owner.clone(),
        settings: None,
        save: false,
        cleanup: None,
        poll: Some(Arc::new(move |dispatch| {
            state.lock().unwrap().poll(dispatch)
        })),
        save_state: None,
        restore_state: None,
    })
}
