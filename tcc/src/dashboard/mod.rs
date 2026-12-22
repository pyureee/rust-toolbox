//! The dashboard: every character, its dungeons, dailies, items and today's events (`DashboardViewModel`).
//! What the packets say about a character is put there by `game/mod.rs`; here it is saved, reset and arranged for the windows.
use crate::{db::{self, Dungeon}, files, floating, game::{daily, Account, Character, InventoryItem, SavedBuff}, Answer, CustomLaurel, Db, Event, ItemLevelTier,
    MessageBoxType, Module, Packet, Read, ResetMode, Tcc, UiAction, WindowId};
use anyhow::{Context, Result};
use std::{collections::BTreeMap, path::PathBuf};

pub mod events;
pub use events::{DailyEvent, EventGroup};

/// The tabs of the window.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Page { #[default] General, Dungeons, Timeline }

#[derive(Clone, Debug, Default)]
pub struct State {
    pub page: Page,
    /// Whose details are open. The character stays chosen while they fade out.
    pub selected: Option<u32>,
    pub show_details: bool,
    /// Today's events, in the order of the file.
    pub event_groups: Vec<EventGroup>,
    /// Lines over all groups: the daily reset.
    pub special_events: Vec<DailyEvent>,
    file: File,
    /// Pages of items by (container, pocket, slot), until the last one arrived.
    pages: BTreeMap<(i32, i32, u32), (u32, i32)>,
    pages_done: Option<i64>,
    second: i64,
    /// The events file could not be read and the player has not answered yet.
    asked_about_events: bool,
}
/// Where the saved characters are.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum File { #[default] Unread, /** The player is asked what to do. */ Broken, Read }

pub const MODULE: Module = Module {
    packets: &["S_GET_USER_LIST", "S_ITEMLIST"],
    on_packet, on_event, on_tick, ..Module::new("dashboard")
};
/// Items come in many packets; the bag counts as complete this long after the last one.
const PAGES_MS: i64 = 1000;
const EQUIPMENT: i32 = 14;
const CHARACTERS_BROKEN: &str = "dashboard.characters";

fn on_packet(t: &mut Tcc, p: &Packet) {
    match p.name {
        // The list itself is already in place.
        "S_GET_USER_LIST" => save_characters(t),
        "S_ITEMLIST" => {
            let (container, pocket) = (p.i32("container"), p.i32("pocket"));
            if container == EQUIPMENT || t.game.account.current.is_none() { return; }
            for item in p.list("items") { t.dashboard.pages.insert((container, pocket, item.u32("slot")), (item.u32("id"), item.i32("amount"))); }
            t.dashboard.pages_done = Some(t.now + PAGES_MS);
        }
        _ => {}
    }
}
fn on_event(t: &mut Tcc, event: &Event) {
    match event {
        Event::DbLoaded => { load_characters(t); fill_dungeons(t); }
        Event::LoggedIn => { t.dashboard.pages.clear(); t.dashboard.pages_done = None; t.touch(WindowId::Dashboard); }
        Event::Disconnected => save_characters(t),
        Event::Answer { tag: CHARACTERS_BROKEN, answer, .. } => {
            if *answer != Answer::Yes { set_aside(t, characters_path(t)); }
            t.dashboard.file = File::Unread;
            load_characters(t);
        }
        Event::Answer { tag: events::BROKEN, answer, .. } => {
            t.dashboard.asked_about_events = false;
            if *answer != Answer::Yes { set_aside(t, events::path(t)); }
            load_events(t);
        }
        _ => {}
    }
}
fn on_tick(t: &mut Tcc) {
    load_characters(t);
    if t.dashboard.pages_done.is_some_and(|at| t.now >= at) { take_pages(t); }
    let second = t.now / 1000;
    let before = std::mem::replace(&mut t.dashboard.second, second);
    if before != second { remember_buffs(t); }
    // The time markers move.
    if before / 60 != second / 60 { t.touch(WindowId::Dashboard); }
    if daily::close_events_due(t) {
        let now = daily::server_time(t);
        let close = t.dashboard.event_groups.iter().filter(|group| group.events.iter().any(|event| event.is_close(now))).count();
        if close > 0 { floating::warn_close_events(t, close); }
    }
}
/// The bag as the game just sent it. The original kept only the last stack of an item; this adds them up.
fn take_pages(t: &mut Tcc) {
    t.dashboard.pages_done = None;
    let pages = std::mem::take(&mut t.dashboard.pages);
    let Some(character) = t.game.account.current_mut() else { return };
    character.inventory.clear();
    let mut places = BTreeMap::new();
    for ((_, _, slot), (id, amount)) in pages {
        let place = *places.entry(id).or_insert_with(|| { character.inventory.push(InventoryItem { slot, id, amount: 0 }); character.inventory.len() - 1 });
        character.inventory[place].amount = character.inventory[place].amount.saturating_add(amount);
    }
    t.touch(WindowId::Dashboard);
    t.touch(WindowId::MergedInventory);
}
/// `UpdateBuffs`. When the character leaves, its buffs are gone before anyone could look, so they are noted while it plays.
fn remember_buffs(t: &mut Tcc) {
    if !t.game.logged || t.game.loading_screen { return; }
    let (now, me) = (t.now, &t.game.me);
    let buffs: Vec<_> = me.buffs.iter().chain(&me.debuffs)
        .map(|b| SavedBuff { id: b.abnormality.id, duration: b.left_ms(now) as u32, stacks: b.stacks }).collect();
    if let Some(character) = t.game.account.current_mut() { character.buffs = buffs; }
}

// ---- the file with the characters
fn characters_path(t: &Tcc) -> PathBuf { t.folder.join("resources/config/characters.json") }
/// Read `characters.json` once. Whatever the game said before that stays.
fn load_characters(t: &mut Tcc) {
    if t.dashboard.file != File::Unread || t.folder.as_os_str().is_empty() { return; }
    t.dashboard.file = File::Read;
    let path = characters_path(t);
    if !path.is_file() { return; }
    match std::fs::read_to_string(&path).context("Opening the file").and_then(|text| read_account(&text)) {
        Ok(saved) => {
            let now = std::mem::replace(&mut t.game.account, saved);
            let account = &mut t.game.account;
            (account.is_elite, account.current) = (account.is_elite || now.is_elite, now.current);
            for character in now.characters {
                match account.character_mut(character.id) {
                    Some(old) => {
                        (old.name, old.guild_name, old.server_name) = (character.name, character.guild_name, character.server_name);
                        (old.laurel, old.position, old.level) = (character.laurel, character.position, character.level);
                        (old.last_location, old.last_online) = (character.last_location, character.last_online);
                    }
                    None => account.characters.push(character),
                }
            }
            fill_dungeons(t);
            t.touch(WindowId::Dashboard);
        }
        Err(error) => {
            t.dashboard.file = File::Broken;
            t.log(format!("Cannot read characters file: {error:#}"));
            t.ask(CHARACTERS_BROKEN, 0, "TCC", "There was an error while reading characters file (more info in the log). \nManually correct the error and press Yes to try \
                again, else press No to start with an empty one. The old file is kept next to it.", MessageBoxType::ConfirmationWithYesNo);
        }
    }
}
/// `characters.json` as TCC writes it: times of buffs are fractions, names may be `null`, and a dungeon can be in the list twice
/// (first with full runs, then as it was saved).
pub(crate) fn read_account(text: &str) -> Result<Account> {
    use serde_json::Value;
    fn without_nulls(value: &mut Value) {
        match value {
            Value::Object(fields) => { fields.retain(|_, v| !v.is_null()); fields.values_mut().for_each(without_nulls); }
            Value::Array(items) => { items.retain(|v| !v.is_null()); items.iter_mut().for_each(without_nulls); }
            _ => {}
        }
    }
    let mut value: Value = serde_json::from_str(text.trim_start_matches('\u{feff}'))?;
    anyhow::ensure!(value.is_object(), "It is empty");
    without_nulls(&mut value);
    for character in value.get_mut("Characters").and_then(Value::as_array_mut).into_iter().flatten() {
        for buff in character.get_mut("Buffs").and_then(Value::as_array_mut).into_iter().flatten() {
            if let Some(time) = buff.get_mut("Duration") { *time = (time.as_f64().unwrap_or(0.).clamp(0., u32::MAX as f64) as u32).into(); }
        }
    }
    let mut account: Account = serde_json::from_value(value)?;
    for character in &mut account.characters { keep_last(&mut character.dungeon_info.dungeon_list, |d| d.id); }
    Ok(account)
}
fn keep_last<T, K: PartialEq>(list: &mut Vec<T>, key: impl Fn(&T) -> K) {
    let mut at = list.len();
    while at > 0 {
        at -= 1;
        if list[at + 1..].iter().any(|later| key(later) == key(&list[at])) { list.remove(at); }
    }
}
/// Write `characters.json`.
pub fn save_characters(t: &mut Tcc) {
    load_characters(t);
    if t.dashboard.file != File::Read { return; }
    let path = characters_path(t);
    if t.game.account.characters.is_empty() && !path.exists() { return; }
    let saved = serde_json::to_vec_pretty(&t.game.account).context("Writing it down").and_then(|text| files::write(&path, &text));
    if let Err(error) = saved { t.log(format!("Could not save the characters: {error:#}")); }
}
/// Keep a file nobody can read under another name instead of deleting it, as the original does.
fn set_aside(t: &mut Tcc, path: PathBuf) {
    let extension = path.extension().map_or(String::new(), |e| e.to_string_lossy().into_owned());
    if let Err(error) = std::fs::rename(&path, path.with_extension(format!("broken.{extension}"))) { t.log(format!("Could not put {} aside: {error}", path.display())); }
}

// ---- resets
/// The server's day began: dailies count from zero again.
pub fn reset_daily(t: &mut Tcc) {
    let (db, elite) = (t.db.clone(), t.game.account.is_elite);
    for character in &mut t.game.account.characters {
        character.vanguard_info.dailies_done = 0;
        character.guardian_info.claimed = 0;
        character.dungeon_info.reset_all(ResetMode::Daily, &db, elite);
    }
    t.touch(WindowId::Dashboard);
    t.say("Daily data has been reset.");
}
pub fn reset_weekly_dungeons(t: &mut Tcc) {
    let (db, elite) = (t.db.clone(), t.game.account.is_elite);
    for character in &mut t.game.account.characters { character.dungeon_info.reset_all(ResetMode::Weekly, &db, elite); }
    t.touch(WindowId::Dashboard);
    t.say("Weekly dungeon entries have been reset.");
}
pub fn reset_weekly_vanguard(t: &mut Tcc) {
    for character in &mut t.game.account.characters { character.vanguard_info.weeklies_done = 0; }
    t.touch(WindowId::Dashboard);
    t.say("Weekly vanguard data has been reset.");
}

// ---- events
/// The day or the region changed: read the list of timed events again.
pub fn load_events(t: &mut Tcc) { events::load(t); }
/// The time of the guild BAM is known (or changed).
pub fn guild_bam_changed(t: &mut Tcc) { events::place_guild_bam(t); }

// ---- characters for the windows
/// Characters of the list, or the ones taken off it, in the order of the game's character list.
pub fn characters(t: &Tcc, hidden: bool) -> Vec<&Character> {
    let mut found: Vec<_> = t.game.account.characters.iter().filter(|c| c.hidden == hidden).collect();
    found.sort_by_key(|c| c.position);
    found
}
pub fn selected(t: &Tcc) -> Option<&Character> { t.game.account.character(t.dashboard.selected?) }
/// `SelectCharacter`: open the details of a character.
pub fn select_character(t: &mut Tcc, id: u32) { (t.dashboard.selected, t.dashboard.show_details) = (Some(id), true); t.touch(WindowId::Dashboard); }
/// Turn to a page, away from the details.
pub fn show_page(t: &mut Tcc, page: Page) { (t.dashboard.page, t.dashboard.show_details) = (page, false); t.touch(WindowId::Dashboard); }
pub fn hide_details(t: &mut Tcc) { if std::mem::take(&mut t.dashboard.show_details) { t.touch(WindowId::Dashboard); } }
/// Take a character off the list (`RemoveCharacterCommand`) or put it back (`UnhideCommand`).
pub fn set_hidden(t: &mut Tcc, id: u32, hidden: bool) {
    if hidden { t.dashboard.show_details = false; }
    if let Some(character) = t.game.account.character_mut(id) { character.hidden = hidden; }
    save_characters(t);
    t.touch(WindowId::Dashboard);
    t.touch(WindowId::MergedInventory);
}
/// Elleon marks only exist in Europe.
pub fn show_elleon_marks(t: &Tcc) -> bool { t.settings.last_language.contains("EU") }
/// The sum of a number over all characters, hidden ones included.
pub fn total(t: &Tcc, number: impl Fn(&Character) -> i32) -> i64 { t.game.account.characters.iter().map(|c| number(c) as i64).sum() }
/// A character's items with a text in their name, by rarity and number.
pub fn inventory<'a>(character: &'a Character, db: &Db, filter: &str) -> Vec<&'a InventoryItem> {
    let filter = filter.to_lowercase();
    let mut found: Vec<_> = character.inventory.iter().filter(|item| named(db, item.id, &filter)).collect();
    found.sort_by_key(|item| (db.item(item.id).map_or(0, |i| i.grade.id()), item.id));
    found
}
fn named(db: &Db, item: u32, filter: &str) -> bool { filter.is_empty() || db.item(item).is_some_and(|i| i.name.to_lowercase().contains(filter)) }
/// One kind of item and who has how many of it (`MergedInventoryItem`).
#[derive(Clone, Debug, PartialEq)]
pub struct MergedItem { pub id: u32, pub owners: Vec<(String, i32)> }
impl MergedItem { pub fn total(&self) -> i64 { self.owners.iter().map(|(_, amount)| *amount as i64).sum() } }
/// The items of all shown characters together.
pub fn merged_inventory(t: &Tcc, filter: &str) -> Vec<MergedItem> {
    let filter = filter.to_lowercase();
    let mut all: BTreeMap<u32, MergedItem> = BTreeMap::new();
    for character in characters(t, false) {
        for item in character.inventory.iter().filter(|item| named(&t.db, item.id, &filter)) {
            all.entry(item.id).or_insert_with(|| MergedItem { id: item.id, owners: vec![] }).owners.push((character.name.clone(), item.amount));
        }
    }
    all.into_values().collect()
}
/// The laurel chosen for the character window.
pub fn set_custom_laurel(t: &mut Tcc, laurel: CustomLaurel) {
    t.edit_settings(|s| s.character_window_settings.custom_laurel = laurel);
    save_characters(t);
    t.ui(UiAction::Hide(WindowId::LaurelSelection));
}
/// `CurrentLaurel` one back or one on, around the end.
pub fn next_laurel(laurel: CustomLaurel, step: isize) -> CustomLaurel {
    let all = CustomLaurel::ALL;
    let at = all.iter().position(|l| *l == laurel).unwrap_or(0) as isize;
    all[(at + step).rem_euclid(all.len() as isize) as usize]
}

// ---- the dungeon table
/// The columns of the table, from left to right.
pub fn dungeons(db: &Db) -> Vec<&Dungeon> {
    let mut shown: Vec<_> = db.dungeons.values().filter(|d| d.show).collect();
    shown.sort_by_key(|d| (d.index, d.id));
    shown
}
/// Every dungeon has its runs for every character, also one that was just added.
fn fill_dungeons(t: &mut Tcc) {
    if !t.db.is_loaded() { return; }
    let (db, elite) = (t.db.clone(), t.game.account.is_elite);
    for character in &mut t.game.account.characters {
        character.dungeon_info.fill(&db, elite);
        character.dungeon_info.update_available_entries(character.coins, character.max_coins);
    }
}
/// Change a dungeon of the table. It is saved in the player's own dungeon file.
pub fn edit_dungeon(t: &mut Tcc, id: u32, change: impl FnOnce(&mut Dungeon)) {
    db::edit(t, |db| if let Some(dungeon) = db.dungeons.get_mut(&id) { change(dungeon); });
}
/// Put a dungeon at the right end of the table. Its cost stays the one of the game's data, which is also what it is after a restart
/// (the original counts it as free until then).
pub fn add_dungeon(t: &mut Tcc, id: u32) {
    let last = dungeons(&t.db).last().map_or(-1, |d| d.index);
    edit_dungeon(t, id, |d| if !d.show { (d.show, d.has_def, d.index, d.doubles_on_elite, d.item_level) = (true, true, last.saturating_add(1).max(0), true, 0); });
    fill_dungeons(t);
}
pub fn remove_dungeon(t: &mut Tcc, id: u32) { edit_dungeon(t, id, |d| d.show = false); }
/// Move a dungeon to another place in the table and number all of them anew.
pub fn move_dungeon(t: &mut Tcc, id: u32, to: usize) {
    db::edit(t, |db| {
        let mut order: Vec<u32> = dungeons(db).iter().map(|d| d.id).collect();
        let Some(from) = order.iter().position(|other| *other == id) else { return };
        order.remove(from);
        order.insert(to.min(order.len()), id);
        for (index, id) in order.iter().enumerate() { if let Some(dungeon) = db.dungeons.get_mut(id) { dungeon.index = index as i32; } }
    });
}
/// The tier an item level stands for, when it is exactly one (`ItemLevelTierToColorConverter`).
pub fn tier_of(item_level: i32) -> Option<ItemLevelTier> { ItemLevelTier::from_i32(item_level) }
/// The picture of a dungeon among TCC's files (`DungeonImageConverter`). TCC only looks into `rp`, which its icon
/// collection doesn't have: there they are in `dungeons`, by the dungeon's number.
pub fn dungeon_picture(t: &Tcc, dungeon: &Dungeon) -> Option<PathBuf> {
    let name = if dungeon.icon.is_empty() { "unknown" } else { &dungeon.icon };
    if name.contains(['/', '\\', ':']) || name.starts_with('.') { return None; }
    let folder = t.folder.join("resources/images/dungeons");
    [folder.join(format!("rp/{name}.jpg")), folder.join(format!("{name}.jpg")), folder.join(format!("{}.jpg", dungeon.id))].into_iter().find(|file| file.is_file())
}
/// The class shown while there is no character (`LaurelSelectionViewModel.ExampleClass`).
pub fn example_class(t: &Tcc) -> crate::Class { match t.my_class() { crate::Class::None | crate::Class::Common => crate::Class::Warrior, class => class } }

#[cfg(test)]
mod tests;
