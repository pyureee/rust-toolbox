//! The account's characters and what the dashboard remembers about them.
//! Saved in `characters.json`, in the shape TCC always used.
use crate::{db::{Db, Dungeon}, enums::*, packet::{Read, Row}, text::factor};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct Account {
    pub characters: Vec<Character>,
    pub is_elite: bool,
    /// Which of `characters` is in the world now.
    #[serde(skip)] pub current: Option<u32>,
}
impl Account {
    pub fn character(&self, id: u32) -> Option<&Character> { self.characters.iter().find(|c| c.id == id) }
    pub fn character_mut(&mut self, id: u32) -> Option<&mut Character> { self.characters.iter_mut().find(|c| c.id == id) }
    pub fn current(&self) -> Option<&Character> { self.character(self.current?) }
    pub fn current_mut(&mut self) -> Option<&mut Character> { self.character_mut(self.current?) }
    /// `LoginCharacter`: nobody is current when the character is not known.
    pub fn log_in(&mut self, id: u32) { self.current = self.character(id).map(|c| c.id); }
    /// The characters of the account, as `S_GET_USER_LIST` shows them. What the dashboard saved about them stays.
    pub fn set_characters(&mut self, rows: &[Row], server: &str, db: &Db) {
        let mut rows: Vec<&Row> = rows.iter().collect();
        rows.sort_by_key(|row| row.i32("position"));
        for row in rows {
            let id = row.u32("id");
            let index = self.characters.iter().position(|c| c.id == id).unwrap_or_else(|| {
                let mut dungeon_info = DungeonInfo::default();
                dungeon_info.fill(db, self.is_elite);
                self.characters.push(Character { id, class: row.class("class"), dungeon_info, ..Character::default() });
                self.characters.len() - 1
            });
            let character = &mut self.characters[index];
            (character.name, character.guild_name, character.server_name) = (row.string("name"), row.string("guildName"), server.into());
            (character.laurel, character.position, character.level) = (row.laurel("laurel"), row.i32("position"), row.i32("level"));
            character.last_location = Location { world: row.u32("worldId"), guard: row.u32("guardId"), section: row.u32("sectionId") };
            character.last_online = row.i64("lastLogoutTime");
        }
    }
}
/// `S_ACCOUNT_PACKAGE_LIST`: the packages that make an account elite.
pub const ELITE_PACKAGES: [u32; 3] = [333, 433, 533];
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct Character {
    pub id: u32,
    pub position: i32,
    pub guild_name: String,
    pub server_name: String,
    pub name: String,
    pub class: Class,
    pub laurel: Laurel,
    pub level: i32,
    pub item_level: f32,
    pub coins: u32,
    pub max_coins: u32,
    pub elleon_marks: i32,
    pub dragonwing_scales: i32,
    pub pieces_of_dragon_scroll: i32,
    pub last_online: i64,
    pub last_location: Location,
    pub hidden: bool,
    pub guardian_info: GuardianInfo,
    pub vanguard_info: VanguardInfo,
    pub dungeon_info: DungeonInfo,
    pub buffs: Vec<SavedBuff>,
    pub inventory: Vec<InventoryItem>,
}
impl Default for Character {
    fn default() -> Self {
        Self { id: 0, position: 0, guild_name: String::new(), server_name: String::new(), name: String::new(), class: Class::None, laurel: Laurel::None,
            level: 0, item_level: 0., coins: 0, max_coins: 0, elleon_marks: 0, dragonwing_scales: 0, pieces_of_dragon_scroll: 0, last_online: 0,
            last_location: Location::default(), hidden: false, guardian_info: GuardianInfo::default(), vanguard_info: VanguardInfo::default(),
            dungeon_info: DungeonInfo::default(), buffs: vec![], inventory: vec![] }
    }
}
impl Character {
    pub fn elleon_marks_factor(&self) -> f64 { factor(self.elleon_marks as f64, 1000.) }
    pub fn dragonwing_scales_factor(&self) -> f64 { factor(self.dragonwing_scales as f64, 10.) }
    pub fn dragon_scroll_factor(&self) -> f64 { factor(self.pieces_of_dragon_scroll as f64, 40.) }
    pub fn coins_factor(&self) -> f64 { factor(self.coins as f64, self.max_coins as f64) }
    pub fn item_level_tier(&self) -> ItemLevelTier {
        ItemLevelTier::ALL.iter().rev().copied().find(|tier| self.item_level >= tier.id() as f32).unwrap_or(ItemLevelTier::Tier0)
    }
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct Location { pub world: u32, pub guard: u32, pub section: u32 }
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct GuardianInfo { pub credits: i32, pub cleared: i32, pub claimed: i32 }
impl GuardianInfo { pub const MAX_CREDITS: i32 = 100_000; pub const MAX_DAILIES: i32 = 100; }
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct VanguardInfo { pub credits: i32, pub dailies_done: i32, pub weeklies_done: i32, pub weeklies_max: i32 }
impl VanguardInfo { pub const MAX_CREDITS: i32 = 100_000; pub const MAX_DAILIES: i32 = 8; }
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct DungeonInfo { pub dungeon_list: Vec<DungeonCooldown> }
impl DungeonInfo {
    /// Every dungeon of the player's table has an entry, with all its runs left until the game says otherwise.
    pub fn fill(&mut self, db: &Db, elite: bool) {
        for dungeon in db.dungeons.values().filter(|d| d.has_def) {
            if self.dungeon_list.iter().any(|d| d.id == dungeon.id) { continue; }
            self.dungeon_list.push(DungeonCooldown { id: dungeon.id, entries: dungeon.max_entries(elite), ..DungeonCooldown::default() });
        }
    }
    /// `UpdateEntries`: the runs left, by dungeon. The ones the game leaves out are untouched, so they have all their runs.
    pub fn update_entries(&mut self, entries: &[(u32, i32)], db: &Db, elite: bool) {
        self.fill(db, elite);
        for (id, _) in entries {
            if !self.dungeon_list.iter().any(|d| d.id == *id) { self.dungeon_list.push(DungeonCooldown { id: *id, ..DungeonCooldown::default() }); }
        }
        for dungeon in &mut self.dungeon_list {
            dungeon.entries = entries.iter().find(|(id, _)| *id == dungeon.id).map_or_else(|| max_entries(db, dungeon.id, elite), |(_, left)| *left);
        }
    }
    pub fn update_clears(&mut self, id: u32, clears: i32) {
        if let Some(dungeon) = self.dungeon_list.iter_mut().find(|d| d.id == id) { dungeon.clears = clears; }
    }
    /// The character just used up a run (`Engage`).
    pub fn engage(&mut self, id: u32, db: &Db, elite: bool) {
        let Some(dungeon) = self.dungeon_list.iter_mut().find(|d| d.id == id) else { return };
        if dungeon.entries == 0 { dungeon.entries = max_entries(db, id, elite); }
        dungeon.entries -= 1;
    }
    pub fn reset_all(&mut self, mode: ResetMode, db: &Db, elite: bool) {
        for dungeon in &mut self.dungeon_list {
            // A dungeon that is not in the table counts as a weekly one, as in the original.
            if db.dungeon(dungeon.id).map_or(ResetMode::Weekly, |d| d.reset_mode) == mode { dungeon.entries = max_entries(db, dungeon.id, elite); }
        }
    }
    pub fn update_available_entries(&mut self, coins: u32, max_coins: u32) {
        for dungeon in &mut self.dungeon_list { (dungeon.coins, dungeon.max_coins) = (coins, max_coins); }
    }
}
fn max_entries(db: &Db, id: u32, elite: bool) -> i32 { db.dungeon(id).map_or(1, |d| d.max_entries(elite)) }
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct DungeonCooldown {
    pub id: u32, pub entries: i32, pub clears: i32,
    #[serde(skip)] pub coins: u32,
    #[serde(skip)] pub max_coins: u32,
}
impl DungeonCooldown {
    /// The runs the character's adventure coins still pay for.
    pub fn available_entries(&self, dungeon: &Dungeon) -> i32 {
        if dungeon.cost <= 0 { self.entries } else { self.entries.min(self.coins as i32 / dungeon.cost) }
    }
    pub fn max_available_entries(&self, dungeon: &Dungeon, elite: bool) -> i32 {
        let max = dungeon.max_entries(elite);
        if dungeon.cost <= 0 { return max; }
        let paid = self.max_coins as i32 / dungeon.cost;
        if dungeon.reset_mode == ResetMode::Daily { paid.min(max) } else { paid }
    }
}
/// A buff a character had when it left (`AbnormalityData`).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct SavedBuff { pub id: u32, pub duration: u32, pub stacks: i32 }
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct InventoryItem { pub slot: u32, pub id: u32, pub amount: i32 }
