use super::*;
use crate::{abnormality::{Abnormality, AbnormalityDuration}, db::Item, game::Location, testing, Class, RareGrade};
use std::sync::Arc;
use toolbox_core::codec::FieldValue as V;

/// As TCC 1.4.166 writes it.
const SAVED: &str = r#"{
  "Characters": [
    { "Id": 7, "Position": 2, "GuildName": null, "ServerName": "Yurian", "Name": "Foglia", "Class": 11, "Laurel": 3, "Level": 70, "ItemLevel": 453.0,
      "Coins": 1000, "MaxCoins": 8000, "ElleonMarks": 5, "DragonwingScales": 0, "PiecesOfDragonScroll": 0, "LastOnline": 1700000000,
      "LastLocation": { "World": 1, "Guard": 2, "Section": 3 }, "Hidden": false,
      "GuardianInfo": { "Credits": 10, "Cleared": 20, "Claimed": 30 },
      "VanguardInfo": { "Credits": 40, "DailiesDone": 5, "WeekliesDone": 6, "WeekliesMax": 16 },
      "DungeonInfo": { "DungeonList": [ { "Id": 9781, "Entries": 2, "Clears": 0 }, { "Id": 9781, "Entries": 1, "Clears": 44 } ] },
      "Buffs": [ { "Id": 4030, "Stacks": 2, "Duration": 1234567.0 }, { "Id": 4031, "Stacks": 1, "Duration": 2147483647.0 } ],
      "Inventory": [ { "Id": 99, "Slot": 41, "Amount": 12 } ] },
    { "Id": 8, "Position": 1, "GuildName": "Guild", "ServerName": "Yurian", "Name": "Hidden one", "Class": 0, "Hidden": true }
  ],
  "IsElite": true
}"#;
fn with_file(text: &str) -> Tcc {
    let t = testing::tcc();
    std::fs::remove_dir_all(&t.folder).ok();
    std::fs::create_dir_all(t.folder.join("resources/config")).unwrap();
    std::fs::write(characters_path(&t), text).unwrap();
    t
}
fn with_dungeons(t: &mut Tcc) {
    db::edit(t, |db| {
        db.language = "EU-EN".into();
        for (id, runs, cost, mode) in [(9781, 2, 500, ResetMode::Daily), (9782, 7, 0, ResetMode::Weekly), (9783, 1, 0, ResetMode::Weekly)] {
            let shown = id != 9783;
            db.dungeons.insert(id, Dungeon { max_base_runs: runs, cost, reset_mode: mode, show: shown, has_def: shown, index: if shown { id as i32 - 9781 } else { -1 },
                ..Dungeon::new(id, "Dungeon") });
        }
    });
}

#[test]
fn a_file_of_the_original_is_read_and_written_back() {
    let mut t = with_file(SAVED);
    with_dungeons(&mut t);
    t.tick(t.now + 100);
    let c = t.game.account.character(7).unwrap();
    assert_eq!((c.name.as_str(), c.class, c.guild_name.as_str(), c.item_level), ("Foglia", Class::Ninja, "", 453.));
    assert_eq!(c.last_location, Location { world: 1, guard: 2, section: 3 });
    assert_eq!(c.buffs, [SavedBuff { id: 4030, duration: 1_234_567, stacks: 2 }, SavedBuff { id: 4031, duration: 2_147_483_647, stacks: 1 }]);
    // The second entry of a dungeon is the saved one, and coins count at once.
    let dungeon = &c.dungeon_info.dungeon_list[0];
    assert_eq!((dungeon.entries, dungeon.clears, dungeon.available_entries(&t.db.dungeons[&9781])), (1, 44, 1));
    assert_eq!(c.dungeon_info.dungeon_list.len(), 2);
    assert_eq!((characters(&t, false).len(), characters(&t, true).len(), t.game.account.is_elite), (1, 1, true));
    save_characters(&mut t);
    let text = std::fs::read_to_string(characters_path(&t)).unwrap();
    assert_eq!(read_account(&text).unwrap().characters.len(), 2);
    for field in ["\"Characters\": [", "\"IsElite\": true", "\"ItemLevel\": 453.0", "\"DungeonList\": [", "\"WeekliesMax\": 16", "\"PiecesOfDragonScroll\": 0"] { assert!(text.contains(field), "{field}"); }
}
#[test]
fn an_unreadable_file_is_not_lost() {
    for keep in [true, false] {
        let mut t = with_file("{ broken");
        t.tick(t.now + 100);
        t.tick(t.now + 100);
        assert_eq!(t.questions.len(), 1);
        t.game.account.characters.push(Character { id: 1, ..Character::default() });
        save_characters(&mut t);
        assert_eq!(std::fs::read_to_string(characters_path(&t)).unwrap(), "{ broken");
        if keep { std::fs::write(characters_path(&t), SAVED).unwrap(); }
        t.answer(if keep { Answer::Yes } else { Answer::No });
        save_characters(&mut t);
        assert_eq!(t.game.account.characters.len(), if keep { 3 } else { 1 });
        assert_eq!(read_account(&std::fs::read_to_string(characters_path(&t)).unwrap()).unwrap().characters.len(), if keep { 3 } else { 1 });
        assert_eq!(t.folder.join("resources/config/characters.broken.json").exists(), !keep);
    }
}
#[test]
fn stacks_of_an_item_are_added_up_once_all_pages_are_there() {
    let mut t = testing::tcc();
    t.game.account.characters.push(Character { id: 1, inventory: vec![InventoryItem { slot: 1, id: 5, amount: 5 }], ..Character::default() });
    t.game.account.current = Some(1);
    let page = |t: &mut Tcc, container: i32, pocket: i32, items: &[(u32, i32, i32)]| {
        let items = items.iter().map(|(slot, id, amount)| testing::row([("slot", V::UInt32(*slot)), ("id", V::Int32(*id)), ("amount", V::Int32(*amount))])).collect();
        t.packet(&testing::packet("S_ITEMLIST", t.now, [("container", V::Int32(container)), ("pocket", V::Int32(pocket)), ("items", V::Array(items))]));
    };
    page(&mut t, 0, 0, &[(40, 77, 10), (41, 78, 1)]);
    page(&mut t, 14, 0, &[(1, 1, 1)]);
    t.tick(t.now + 900);
    page(&mut t, 0, 1, &[(40, 77, 5)]);
    // The same page again is not counted twice.
    page(&mut t, 0, 0, &[(40, 77, 10), (41, 78, 1)]);
    t.tick(t.now + 900);
    assert_eq!(t.game.account.current().unwrap().inventory.len(), 1);
    t.tick(t.now + 200);
    assert_eq!(t.game.account.current().unwrap().inventory, [InventoryItem { slot: 40, id: 77, amount: 15 }, InventoryItem { slot: 41, id: 78, amount: 1 }]);
}
#[test]
fn buffs_are_noted_while_playing() {
    let mut t = testing::tcc();
    t.game.account.characters.push(Character { id: 1, ..Character::default() });
    (t.game.account.current, t.game.logged, t.game.loading_screen) = (Some(1), true, false);
    t.game.me.buffs.push(AbnormalityDuration::new(Arc::new(Abnormality { id: 4030, ..Abnormality::default() }), 60_000, 3, 0, true, false, t.now));
    t.tick(t.now + 10_000);
    t.game.me.buffs.clear();
    t.packet(&testing::packet("S_RETURN_TO_LOBBY", t.now, []));
    t.tick(t.now + 5000);
    assert_eq!(t.game.account.characters[0].buffs, [SavedBuff { id: 4030, duration: 50_000, stacks: 3 }]);
}
#[test]
fn resets_give_back_what_they_should() {
    let mut t = with_file(SAVED);
    with_dungeons(&mut t);
    t.tick(t.now + 100);
    let entries = |t: &Tcc| t.game.account.character(7).unwrap().dungeon_info.dungeon_list.iter().map(|d| d.entries).collect::<Vec<_>>();
    t.game.account.character_mut(7).unwrap().dungeon_info.dungeon_list[1].entries = 0;
    reset_daily(&mut t);
    assert_eq!(entries(&t), [2, 0]);
    let c = t.game.account.character(7).unwrap();
    assert_eq!((c.vanguard_info.dailies_done, c.vanguard_info.weeklies_done, c.guardian_info.claimed, c.guardian_info.cleared), (0, 6, 0, 20));
    reset_weekly_dungeons(&mut t);
    reset_weekly_vanguard(&mut t);
    assert_eq!((entries(&t), t.game.account.character(7).unwrap().vanguard_info.weeklies_done), (vec![2, 7], 0));
}
#[test]
fn the_dungeon_table_can_be_changed_and_is_saved() {
    let mut t = with_file(SAVED);
    with_dungeons(&mut t);
    db::edit(&mut t, |db| db.folder = std::path::PathBuf::from("C:/does/not/matter"));
    Arc::make_mut(&mut t.db).folder = t.folder.clone();
    t.tick(t.now + 100);
    let order = |t: &Tcc| dungeons(&t.db).iter().map(|d| d.id).collect::<Vec<_>>();
    add_dungeon(&mut t, 9783);
    assert_eq!(order(&t), [9781, 9782, 9783]);
    assert!(t.game.account.character(7).unwrap().dungeon_info.dungeon_list.iter().any(|d| d.id == 9783));
    move_dungeon(&mut t, 9783, 0);
    assert_eq!(order(&t), [9783, 9781, 9782]);
    edit_dungeon(&mut t, 9781, |d| d.short_name = "AB".into());
    remove_dungeon(&mut t, 9782);
    assert_eq!(order(&t), [9783, 9781]);
    let saved = std::fs::read_to_string(t.folder.join("dungeon-defs.tsv")).unwrap();
    assert_eq!(saved.lines().collect::<Vec<_>>(), ["9781\tAB\t2\t0\tFalse\t1\tDaily", "9783\t\t1\t0\tTrue\t0\tWeekly"]);
}
#[test]
fn inventories_are_filtered_and_merged() {
    let mut t = with_file(SAVED);
    db::edit(&mut t, |db| for (id, name, grade) in [(99, "Golden Plate", RareGrade::Rare), (50, "Plate", RareGrade::Superior), (70, "Bead", RareGrade::Common)] {
        db.items.insert(id, Item { id, name: name.into(), grade, exp_id: 0, cooldown: 0, icon: String::new() });
    });
    t.tick(t.now + 100);
    let bag = |ids: &[(u32, i32)]| ids.iter().map(|(id, amount)| InventoryItem { slot: 0, id: *id, amount: *amount }).collect::<Vec<_>>();
    t.game.account.character_mut(7).unwrap().inventory = bag(&[(50, 1), (99, 2), (70, 3), (1234, 1)]);
    t.game.account.characters.push(Character { id: 9, name: "Other".into(), inventory: bag(&[(99, 8)]), ..Character::default() });
    t.game.account.character_mut(8).unwrap().inventory = bag(&[(99, 100)]);
    let ids = |filter: &str| inventory(t.game.account.character(7).unwrap(), &t.db, filter).iter().map(|i| i.id).collect::<Vec<_>>();
    assert_eq!((ids(""), ids("PLATE")), (vec![70, 1234, 99, 50], vec![99, 50]));
    let merged = merged_inventory(&t, "golden");
    // In the order of the character list; the hidden one is left out.
    assert_eq!(merged, [MergedItem { id: 99, owners: vec![("Other".into(), 8), ("Foglia".into(), 2)] }]);
    assert_eq!(merged[0].total(), 10);
}
#[test]
fn close_events_warn_and_the_guild_bam_gets_its_real_time() {
    let mut t = with_file(SAVED);
    std::fs::create_dir_all(t.folder.join("resources/config/events")).unwrap();
    std::fs::write(t.folder.join("resources/config/events/events-EU.xml"), r#"<Events>
        <EventGroup name="Guild BAM" remote="true"><Event name="Guild BAM" days="*" start="12:00" duration="6:00"/></EventGroup>
        <EventGroup name="Other"><Event name="a" days="*" start="12:10"/><Event name="b" days="*" start="12:14"/></EventGroup></Events>"#).unwrap();
    t.settings.last_language = "EU-EN".into();
    // 12:00 there, on a tick at which close events are due.
    t.now = 1_715_162_400_000;
    db::edit(&mut t, |db| db.language = "EU-EN".into());
    t.event(Event::DbLoaded);
    assert_eq!((t.dashboard.event_groups.len(), t.dashboard.special_events[0].tooltip().as_str()), (2, "Reset 06:00"));
    t.tick(t.now);
    assert_eq!(t.floating.pending, Some(1));
    // A time from the day before says nothing about today.
    t.daily.guild_bam = Some(t.now - 86_400_000);
    guild_bam_changed(&mut t);
    assert_eq!(t.dashboard.event_groups[0].events[0].tooltip(), "Guild BAM 12:00 to 18:00");
    t.now += 3_600_000;
    daily::guild_bam_spawned(&mut t);
    assert_eq!(t.dashboard.event_groups[0].events[0].tooltip(), "Guild BAM 13:00");
}
#[test]
fn an_unreadable_events_file_is_put_aside_or_read_again() {
    let mut t = with_file(SAVED);
    std::fs::create_dir_all(t.folder.join("resources/config/events")).unwrap();
    let file = events::path(&t);
    std::fs::write(&file, "<Events>").unwrap();
    load_events(&mut t);
    load_events(&mut t);
    assert_eq!((t.questions.len(), t.dashboard.event_groups.len()), (1, 0));
    t.answer(Answer::No);
    assert_eq!((t.questions.len(), t.dashboard.event_groups.len()), (0, 1));
    assert!(file.with_extension("broken.xml").exists());
}
#[test]
fn laurels_go_around() {
    assert_eq!(next_laurel(CustomLaurel::None, -1), CustomLaurel::WhitebyYngir);
    assert_eq!(next_laurel(CustomLaurel::WhitebyYngir, 1), CustomLaurel::None);
}
