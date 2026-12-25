//! Names, texts and numbers from the game's own data, per language (`TccDatabases`).
//! A `Db` never changes once loaded; the few things the player edits (dungeon list,
//! hidden monsters) go through the `edit_*` functions, which put a new one in place.
//! `load` reads it from the downloaded tables, `update` says which of them are out of date.
use crate::{abnormality::Abnormality, enums::*, game::Server, skill::Skill, Tcc};
use std::{collections::{BTreeMap, HashMap, HashSet}, path::PathBuf, sync::Arc};

mod extra;
mod load;
mod save;
pub mod update;
pub use extra::passivity_cooldown;

/// Where the tables are, inside TCC's own folder (`App.DataPath`).
pub const FOLDER: &str = "resources/data";

#[derive(Clone, Debug, Default)]
pub struct Db {
    pub language: String,
    pub abnormalities: HashMap<u32, Arc<Abnormality>>,
    pub items: HashMap<u32, Item>,
    pub skills: HashMap<Class, BTreeMap<u32, Skill>>,
    pub monsters: HashMap<(u32, u32), Monster>,
    pub zones: HashMap<u32, String>,
    pub worlds: BTreeMap<u32, World>,
    pub regions: HashMap<u32, String>,
    pub dungeons: BTreeMap<u32, Dungeon>,
    pub messages: HashMap<String, SystemMessageData>,
    pub quests: HashMap<u32, String>,
    pub guild_quests: HashMap<u32, String>,
    pub social: HashMap<u32, String>,
    pub benefits: HashMap<u32, String>,
    /// Achievement id to (name id, name).
    pub achievements: HashMap<u32, (u32, String)>,
    pub achievement_grades: HashMap<u32, String>,
    /// Item id, then enchant level, to the experience needed.
    pub item_exp: HashMap<u32, HashMap<i32, i32>>,
    /// Name id of an achievement to its id.
    pub achievement_names: HashMap<u32, u32>,
    /// Every known game server, in the order of the list.
    pub servers: Vec<Server>,
    /// What the player (and the shipped file) changed about monsters, by (zone, template).
    pub overrides: BTreeMap<(u32, u32), Override>,
    /// Where it was loaded from and where changes are saved; empty for made-up data.
    pub folder: PathBuf,
}
#[derive(Clone, Debug, PartialEq)]
pub struct Item { pub id: u32, pub name: String, pub grade: RareGrade, pub exp_id: u32, /** In seconds. */ pub cooldown: u32, pub icon: String }
#[derive(Clone, Debug, PartialEq)]
pub struct Monster { pub zone: u32, pub template: u32, pub name: String, pub max_hp: i64, pub is_boss: bool, pub is_hidden: bool, pub species: Species }
/// One entry of `monsters-override.xml`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Override { pub is_boss: Option<bool>, pub is_hidden: Option<bool>, /** Attributes TCC only passes through. */ pub other: Vec<(String, String)> }
#[derive(Clone, Debug, Default, PartialEq)]
pub struct World { pub id: u32, pub name_id: u32, pub guards: BTreeMap<u32, Guard> }
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Guard { pub id: u32, pub name_id: u32, pub continent: u32, pub sections: BTreeMap<u32, Section> }
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Section { pub id: u32, pub name_id: u32, pub map: String, pub is_dungeon: bool, pub top: f64, pub left: f64, pub width: f64, pub height: f64 }
#[derive(Clone, Debug, PartialEq)]
pub struct SystemMessageData { pub template: String, pub channel: i32 }
#[derive(Clone, Debug, PartialEq)]
pub struct Dungeon {
    pub id: u32, pub name: String, pub short_name: String, pub cost: i32, pub reset_mode: ResetMode, pub max_base_runs: i32,
    pub item_level: i32, pub show: bool, pub doubles_on_elite: bool, pub index: i32, pub icon: String, pub has_def: bool,
}
impl Dungeon {
    pub fn new(id: u32, name: &str) -> Self {
        Self { id, name: name.into(), short_name: String::new(), cost: 0, reset_mode: ResetMode::Weekly, max_base_runs: 1, item_level: 0, show: false,
            doubles_on_elite: false, index: -1, icon: String::new(), has_def: false }
    }
    pub fn max_entries(&self, elite: bool) -> i32 { self.max_base_runs * if elite && self.doubles_on_elite { 2 } else { 1 } }
}
impl Db {
    pub fn shrink_to_fit(&mut self) {
        self.abnormalities.shrink_to_fit();
        self.items.shrink_to_fit();
        for item in self.items.values_mut() {
            item.name.shrink_to_fit();
            item.icon.shrink_to_fit();
        }
        self.skills.shrink_to_fit();
        for skills in self.skills.values_mut() {
            for skill in skills.values_mut() {
                skill.name.shrink_to_fit();
                skill.tooltip.shrink_to_fit();
                skill.icon.shrink_to_fit();
                skill.detail.shrink_to_fit();
            }
        }
        self.monsters.shrink_to_fit();
        for monster in self.monsters.values_mut() {
            monster.name.shrink_to_fit();
        }
        self.zones.shrink_to_fit();
        self.regions.shrink_to_fit();
        self.messages.shrink_to_fit();
        self.quests.shrink_to_fit();
        self.guild_quests.shrink_to_fit();
        self.social.shrink_to_fit();
        self.benefits.shrink_to_fit();
        self.achievements.shrink_to_fit();
        self.achievement_grades.shrink_to_fit();
        self.item_exp.shrink_to_fit();
        for inner in self.item_exp.values_mut() {
            inner.shrink_to_fit();
        }
        self.achievement_names.shrink_to_fit();
        self.servers.shrink_to_fit();
    }
    pub fn is_loaded(&self) -> bool { !self.language.is_empty() }
    pub fn abnormality(&self, id: u32) -> Option<&Arc<Abnormality>> { self.abnormalities.get(&id) }
    /// The effect of a passive ability as a skill (`TryGetPassivitySkill`).
    pub fn passivity_skill(&self, id: u32) -> Option<Skill> {
        self.abnormalities.get(&id).map(|effect| Skill::new(id, Class::Common, &effect.name, "", &effect.icon))
    }

    pub fn item(&self, id: u32) -> Option<&Item> { self.items.get(&id) }
    pub fn item_name(&self, id: u32) -> &str { self.items.get(&id).map_or("Unknown", |item| &item.name) }
    /// An item with a cooldown, as a skill (`TryGetItemSkill`).
    pub fn item_skill(&self, id: u32) -> Option<Skill> { self.items.get(&id).map(|item| Skill::new(id, Class::Common, &item.name, "", &item.icon)) }
    /// The experience an item needs for its next level; 0 when it doesn't gain any (`GetItemMaxExp`).
    pub fn item_max_exp(&self, id: u32, enchant: i32) -> i32 {
        self.items.get(&id).filter(|item| item.exp_id != 0).and_then(|item| self.item_exp.get(&item.exp_id)?.get(&enchant)).copied().unwrap_or(0)
    }

    pub fn skill(&self, id: u32, class: Class) -> Option<&Skill> { self.skills.get(&class)?.get(&id) }
    pub fn skill_by_icon(&self, icon: &str, class: Class) -> Option<&Skill> { self.skills.get(&class)?.values().find(|skill| skill.icon == icon) }
    /// The skills to pick from in the skill settings: one per picture, without plain attacks (`SkillsForClass`).
    pub fn skills_for_class(&self, class: Class, with_common: bool) -> Vec<&Skill> {
        let (own, common) = (self.skills.get(&class), self.skills.get(&Class::Common).filter(|_| with_common));
        let mut seen = HashSet::new();
        own.into_iter().flat_map(|skills| skills.values()).filter(|skill| !extra::is_plain_attack(skill) && seen.insert(&skill.icon))
            .chain(common.into_iter().flat_map(|skills| skills.values()).filter(|skill| !matches!(skill.detail.as_str(), "mount" | "eventseed"))).collect()
    }
    /// The skill, item or passive effect behind a cooldown (`GetSkillFromId`).
    pub fn cooldown_skill(&self, id: u32, class: Class, kind: CooldownType) -> Option<Skill> {
        match kind {
            CooldownType::Skill => self.skill(id, class).cloned(),
            CooldownType::Item => self.item_skill(id),
            CooldownType::Passive => self.passivity_skill(id),
        }
    }

    /// Hidden monsters are found too: look at `is_hidden`, or use [`Db::shown_monster`].
    pub fn monster(&self, template: u32, zone: u32) -> Option<&Monster> { self.monsters.get(&(zone, template)) }
    /// `TryGetMonster`, which treats monsters the player hid as unknown.
    pub fn shown_monster(&self, template: u32, zone: u32) -> Option<&Monster> { self.monster(template, zone).filter(|m| !m.is_hidden) }
    pub fn monster_name(&self, template: u32, zone: u32) -> &str { self.monster(template, zone).map_or("Unknown", |m| &m.name) }
    /// `GetMonsterName`: says which one it is when the name is not known.
    pub fn npc_name(&self, template: u32, zone: u32) -> String {
        self.shown_monster(template, zone).map_or_else(|| format!("Unknown npc ({zone}, {template})"), |m| m.name.clone())
    }
    /// `GetBlacklistedMonsters`, sorted by zone and number.
    pub fn hidden_monsters(&self) -> Vec<&Monster> {
        let mut hidden: Vec<_> = self.monsters.values().filter(|m| m.is_hidden).collect();
        hidden.sort_by_key(|m| (m.zone, m.template));
        hidden
    }
    /// The name of a hunting zone, from the monster table (`MonsterDatabase.GetZoneName`).
    pub fn zone_name(&self, zone: u32) -> String { self.zones.get(&zone).cloned().unwrap_or_else(|| format!("Unknown zone ({zone})")) }
    /// The name of a region or section by its name number (`RegionsDatabase.GetZoneName`).
    pub fn region_name(&self, id: u32) -> String { self.regions.get(&id).cloned().unwrap_or_else(|| format!("Unknown ({id})")) }

    pub fn dungeon(&self, id: u32) -> Option<&Dungeon> { self.dungeons.get(&id) }
    /// `GetDungeonNameOrOpenWorld`.
    pub fn dungeon_or_open_world(&self, continent: u32) -> &str { self.dungeons.get(&continent).map_or("Open world", |d| &d.name) }
    /// The region around a dungeon's entrance (`GetDungeonGuardName`).
    pub fn dungeon_region(&self, dungeon: u32) -> String {
        let guard = self.worlds.get(&9999).and_then(|w| w.guards.values().find(|g| g.sections.contains_key(&dungeon)));
        guard.and_then(|g| self.worlds.get(&1)?.guards.get(&g.id)).map_or_else(|| "Unknown".into(), |g| self.region_name(g.name_id))
    }
    /// `MapDatabase.IsDungeon`: a zone that is a dungeon on some map.
    pub fn is_dungeon(&self, zone: u32) -> bool {
        self.guards().any(|guard| guard.sections.get(&zone).is_some_and(|s| s.is_dungeon))
    }
    pub fn section(&self, world: u32, guard: u32, section: u32) -> Option<&Section> { self.worlds.get(&world)?.guards.get(&guard)?.sections.get(&section) }
    /// `MapDatabase.IsDungeon` for a place on the map.
    pub fn is_dungeon_section(&self, world: u32, guard: u32, section: u32) -> bool {
        world == 9999 || self.section(world, guard, section).is_some_and(|s| s.is_dungeon)
    }
    /// `GetSectionName`.
    pub fn section_name(&self, guard: u32, section: u32) -> String {
        self.worlds.values().find_map(|w| w.guards.get(&guard)?.sections.get(&section)).map_or_else(|| "Unknown".into(), |s| self.region_name(s.name_id))
    }
    /// The dungeon or the region a continent belongs to (`TryGetGuardOrDungeonNameFromContinentId`).
    pub fn continent_name(&self, continent: u32) -> Option<String> {
        if let Some(dungeon) = self.dungeons.get(&continent) { return Some(dungeon.name.clone()); }
        self.worlds.get(&1)?.guards.values().find(|g| g.continent == continent).map(|g| self.region_name(g.name_id))
    }
    fn guards(&self) -> impl Iterator<Item = &Guard> { self.worlds.values().flat_map(|w| w.guards.values()) }

    /// By its id or, failing that, by the id of its name (`TryGetAchievementName`).
    pub fn achievement_name(&self, id: u32) -> Option<&str> {
        self.achievements.get(&id).or_else(|| self.achievements.get(self.achievement_names.get(&id)?)).map(|(_, name)| name.as_str())
    }
    /// The region a language belongs to, as the server list writes it (`ServerDatabase.Language`).
    pub fn region(&self) -> &str {
        match self.language.as_str() { language if language.starts_with("EU") => "EU", "SE" => "THA", other => other }
    }
    /// A server by its number; numbers exist in more than one region.
    pub fn server(&self, id: u32) -> Option<&Server> {
        let with_id = || self.servers.iter().filter(|s| s.id == id);
        with_id().find(|s| s.region == self.region()).or_else(|| with_id().next())
    }
    pub fn server_name(&self, id: u32) -> String { self.server(id).map_or_else(|| id.to_string(), |s| s.name.clone()) }
}
/// System messages other parts of TCC deal with by themselves; the chat leaves them out (`IsHandledInternally`).
pub fn handled_internally(message: &str) -> bool { message == "SMT_FIELD_EVENT_REWARD_AVAILABLE" }

/// Put a changed copy of the data in place. Changes to dungeons and to which monsters are bosses or hidden are saved.
pub fn edit(t: &mut Tcc, change: impl FnOnce(&mut Db)) {
    let flags: HashMap<_, _> = t.db.monsters.iter().map(|(key, m)| (*key, (m.is_boss, m.is_hidden))).collect();
    let dungeons = t.db.dungeons.clone();
    let db = Arc::make_mut(&mut t.db);
    change(db);
    let mut changed = false;
    for (key, monster) in &db.monsters {
        let Some(&(boss, hidden)) = flags.get(key) else { continue };
        if (boss, hidden) == (monster.is_boss, monster.is_hidden) { continue; }
        let entry = db.overrides.entry(*key).or_default();
        if boss != monster.is_boss { entry.is_boss = Some(monster.is_boss); }
        if hidden != monster.is_hidden { entry.is_hidden = monster.is_hidden.then_some(true); }
        if entry.is_boss.is_none() && entry.is_hidden.is_none() { db.overrides.remove(key); }
        changed = true;
    }
    let results = [if changed { db.save_overrides() } else { Ok(()) }, if dungeons != db.dungeons { db.save_dungeons() } else { Ok(()) }];
    for error in results.into_iter().filter_map(Result::err) { t.log(format!("Could not save a change of the game's data: {error:#}")); }
    t.touch_all();
}
/// Count a monster as a boss or not (`ToggleOverride`).
pub fn edit_boss(t: &mut Tcc, zone: u32, template: u32, is_boss: bool) {
    edit(t, |db| if let Some(monster) = db.monsters.get_mut(&(zone, template)) { monster.is_boss = is_boss; });
}
/// Never show this monster again, or show it after all (`Blacklist`).
pub fn edit_hidden(t: &mut Tcc, zone: u32, template: u32, is_hidden: bool) {
    edit(t, |db| if let Some(monster) = db.monsters.get_mut(&(zone, template)) { monster.is_hidden = is_hidden; });
}
/// Buffs the player marked as favourites count as special ones. `applied` remembers for which that was done.
pub(crate) fn apply_favorites(t: &mut Tcc, applied: &mut Vec<u32>) {
    let wanted = &t.settings.abnormality_settings.favorites;
    if applied == wanted || !t.db.is_loaded() { return; }
    let (wanted, before) = (wanted.clone(), std::mem::replace(applied, wanted.clone()));
    let db = Arc::make_mut(&mut t.db);
    let mut turn = |id: &u32, from: AbnormalityType, to: AbnormalityType| {
        if let Some(effect) = db.abnormalities.get_mut(id).filter(|effect| effect.kind == from) { Arc::make_mut(effect).kind = to; }
    };
    for id in before.iter().filter(|id| !wanted.contains(id) && !extra::SPECIAL.contains(id)) { turn(id, AbnormalityType::Special, AbnormalityType::Buff); }
    for id in &wanted { turn(id, AbnormalityType::Buff, AbnormalityType::Special); }
    t.touch_all();
}

#[cfg(test)]
mod tests;
