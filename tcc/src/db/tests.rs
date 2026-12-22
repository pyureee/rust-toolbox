use super::{update::*, *};
use crate::testing;
use std::path::Path;

fn write(folder: &Path, name: &str, text: &str) {
    let path = folder.join(name);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}
/// A small set of tables, with a few broken lines among them.
fn tables() -> tempfile::TempDir {
    let folder = tempfile::tempdir().unwrap();
    let effect = |id, what, kind, buff, time, amount| format!("{id}\t{what}\t{kind}\t{buff}\tset\t{time}\t0\t{amount}\tName {id}\t\t\tTip 60\tx\tIcon_{id}\tTrue\r\n");
    write(folder.path(), "hotdot/hotdot-EU-EN.tsv", &["\u{feff}".into(), effect(5, "Power", "Buff", "True", 1000, "1"), effect(5, "Absorb", "Buff", "True", 1000, "1500.7"),
        effect(6, "Power", "Buff", "True", 0, "1"), effect(6, "Power", "Debuff", "False", 5, "1"), "7\tbroken\r\n".into(), effect(781066, "x", "Buff", "True", 1, "1")].concat());
    write(folder.path(), "items/items-EU-EN.tsv", "1\t3\tBlade\t9\t0\tIcon_Items.Blade\r\n2\t1\tPotion\t30\ticon_items.potion\n");
    write(folder.path(), "equip_exp/equip_exp-EU-EN.xml", "<A><EquipmentExp id=\"9\"><Exp enchantStep=\"3\" maxExp=\"700\"/></EquipmentExp></A>");
    write(folder.path(), "skills/skills-EU-EN.tsv", "\u{feff}10100\tCommon\tCommon\tArcher\tArrow I\tFalse\t\ticon_skills.arrowshot_tex\n\
        20100\tCommon\tCommon\tArcher\tMulti I\tFalse\t\ticon_skills.multi_tex\n20200\tCommon\tCommon\tArcher\tMulti II\tFalse\t\ticon_skills.multi_tex\n\
        900\tCommon\tCommon\tCommon\tHorse\tFalse\tMount\ticon_skills.horse\n901\tCommon\tCommon\tCommon\tRest\tFalse\t\ticon_skills.rest\n");
    write(folder.path(), "monsters/monsters-EU-EN.xml", "<Zones><Zone id=\"26\" name=\"Harbor\"><Monster name=\"Hazard\" id=\"5001\" isBoss=\"True\" hp=\"500\" speciesId=\"1\"/>\
        <Monster name=\"Rat\" id=\"7\" isBoss=\"False\" hp=\"5\" speciesId=\"0\"/></Zone><Zone id=\"27\" name=\"\"><Monster id=\"1\"/></Zone></Zones>");
    write(folder.path(), "monsters/monsters-override.xml", "<Zones><!-- x --><Zone id=\"26\"><Monster id=\"7\" isBoss=\"True\" /></Zone><Zone id=\"99\"><Monster id=\"1\" isBoss=\"True\" name=\"A &amp; B\"/></Zone></Zones>");
    write(folder.path(), "regions/regions-EU-EN.tsv", "201\tVelika\n63\tCity\n900\tDeep\n");
    write(folder.path(), "world_map/world_map-EU-EN.xml", "<WorldMap><World id=\"1\"><Guard id=\"1\" nameId=\"201\" continentId=\"7005\"><Section id=\"1\" mapId=\"City\" nameId=\"63\"/></Guard></World>\
        <World id=\"9999\"><Guard id=\"1\" continentId=\"5\"><Section id=\"9001\" mapId=\"Deep\" nameId=\"900\" type=\"dungeon\"/></Guard></World></WorldMap>");
    write(folder.path(), "dungeons/dungeons-EU-EN.tsv", "9001\tThe Deep\t45\n9002\tThe Dark\n");
    write(folder.path(), "default-dungeon-defs.tsv", "# comment\n9001\tDP\t2\t412\tTrue\t3\tDaily\n9002\tDK\t1\t\tFalse\t1\tWeekly\n");
    write(folder.path(), "section_images.tsv", "9999\t1\t9001\tdeep_picture\n");
    write(folder.path(), "sys_msg/sys_msg-EU-EN.tsv", "302\tSMT_MAX_ENCHANT_SUCCEED\tWow\n205\tSMT_GUILD_MEMBER_LOGOUT\t{UserName} left&#xAnow\nbad line\n");
    write(folder.path(), "achievements/achievements-EU-EN.tsv", "10\t77\tHero\n");
    write(folder.path(), "servers.txt", "1.2.3.4 NA 13 Mount Tyrannas\n1.2.3.5 EU 13 Yurian\n1.2.3.6 EU  Proxy\n");
    folder
}

#[test]
fn tables_are_read_and_broken_lines_left_out() {
    let folder = tables();
    let (db, problems) = Db::load(folder.path(), "EU-EN");
    let shield = db.abnormality(5).unwrap();
    assert_eq!((shield.is_shield, shield.shield_size, shield.infinity, shield.icon.as_str()), (true, 1500, false, "icon_5"));
    let debuff = db.abnormality(6).unwrap();
    assert_eq!((debuff.kind, debuff.is_buff, debuff.infinity), (AbnormalityType::Debuff, false, true));
    assert_eq!(db.abnormality(781066).unwrap().tooltip, "Tip 3");
    assert_eq!((db.item_name(1), db.item(1).unwrap().icon.as_str(), db.item_max_exp(1, 3), db.item_max_exp(1, 4), db.item(2).unwrap().cooldown), ("Blade", "icon_items.blade", 700, 0, 30));
    let names: Vec<_> = db.skills_for_class(Class::Archer, true).iter().map(|s| s.name.as_str()).collect();
    assert_eq!(names, ["Multi I", "Rest"]);
    assert!(db.monster(7, 26).unwrap().is_boss && db.zone_name(26) == "Harbor" && db.zone_name(27) == "Unknown zone (27)");
    assert_eq!(db.npc_name(1, 26), "Unknown npc (26, 1)");
    assert!(db.is_dungeon(9001) && !db.is_dungeon(1) && !db.is_dungeon(26));
    assert_eq!((db.section_name(1, 1).as_str(), db.dungeon_region(9001).as_str(), db.continent_name(7005).as_deref()), ("City", "Velika", Some("Velika")));
    let deep = db.dungeon(9001).unwrap();
    assert_eq!((deep.short_name.as_str(), deep.cost, deep.item_level, deep.max_entries(true), deep.reset_mode, deep.icon.as_str()), ("DP", 45, 412, 4, ResetMode::Daily, "deep_picture"));
    assert_eq!(db.messages["TCC_PARTY_MEMBER_LOGOUT"], SystemMessageData { template: "{UserName} left\nnow".into(), channel: 208 });
    assert!(db.messages["TCC_DAMAGE_RECEIVED_CRIT"].template.contains("<font color=\"#ffeebe00\"> crit</font>"));
    assert_eq!((db.achievement_name(10), db.achievement_name(77), db.achievement_name(1)), (Some("Hero"), Some("Hero"), None));
    assert_eq!((db.server_name(13), db.server_name(4), db.servers.len()), ("Yurian".into(), "4".into(), 2));
    assert!(problems.iter().any(|p| p.contains("hotdot-EU-EN.tsv: 1 lines can't be read, the first is line 5")), "{problems:?}");
    assert!(problems.iter().any(|p| p.starts_with("quests/quests-EU-EN.tsv")), "missing tables are named: {problems:?}");
}
#[test]
fn nothing_there_is_not_a_crash() {
    let (db, problems) = Db::load(Path::new("does-not-exist"), "JP");
    assert!(db.is_loaded() && db.items.len() == 2 && !problems.is_empty());
}
#[test]
fn changes_by_the_player_survive_a_restart() {
    let folder = tables();
    let mut t = testing::tcc();
    t.set_db(Arc::new(Db::load(folder.path(), "EU-EN").0));
    edit_boss(&mut t, 26, 7, false);
    edit_hidden(&mut t, 26, 5001, true);
    edit(&mut t, |db| { let d = db.dungeons.get_mut(&9001).unwrap(); d.short_name = "Mine".into(); db.dungeons.get_mut(&9002).unwrap().show = false; });
    let db = Db::load(folder.path(), "EU-EN").0;
    assert!(!db.monster(7, 26).unwrap().is_boss && db.monster(5001, 26).unwrap().is_hidden);
    assert_eq!(db.hidden_monsters().len(), 1);
    assert_eq!(db.overrides[&(99, 1)].other, [("name".to_owned(), "A & B".to_owned())], "entries of other languages stay");
    assert_eq!((db.dungeon(9001).unwrap().short_name.as_str(), db.dungeon(9002).unwrap().has_def), ("Mine", false));
    edit_hidden(&mut t, 26, 5001, false);
    let db = Db::load(folder.path(), "EU-EN").0;
    assert!(!db.monster(5001, 26).unwrap().is_hidden && !db.overrides.contains_key(&(26, 5001)));
}
#[test]
fn favourites_are_special_until_taken_back() {
    let folder = tables();
    let mut t = testing::tcc();
    t.settings.abnormality_settings.favorites = vec![5, 6];
    t.set_db(Arc::new(Db::load(folder.path(), "EU-EN").0));
    let kind = |t: &Tcc, id| t.db.abnormality(id).unwrap().kind;
    assert_eq!((kind(&t, 5), kind(&t, 6)), (AbnormalityType::Special, AbnormalityType::Debuff));
    t.edit_settings(|s| s.abnormality_settings.favorites.clear());
    assert_eq!((kind(&t, 5), kind(&t, 10241024)), (AbnormalityType::Buff, AbnormalityType::Special));
}
#[test]
fn only_missing_and_changed_tables_are_downloaded() {
    let folder = tables();
    let mut hashes: HashMap<String, String> = needed_tables("EU-EN").into_iter()
        .filter_map(|name| Some((name.clone(), sum_of(&std::fs::read(folder.path().join(&name)).ok()?).to_uppercase()))).collect();
    let text = "1\tHello\n";
    hashes.insert("social/social-EU-EN.tsv".into(), sum_of(text.as_bytes()));
    hashes.insert("items/items-EU-EN.tsv".into(), "00".into());
    hashes.insert("monsters/monsters-override.xml".into(), "00".into());
    let wanted = outdated_tables(&hashes, folder.path(), "EU-EN");
    let names: Vec<_> = wanted.iter().map(|d| d.relative.as_str()).collect();
    assert_eq!(names, ["acc_benefits/acc_benefits-EU-EN.tsv", "achi_grade/achi_grade-EU-EN.tsv", "guild_quests/guild_quests-EU-EN.tsv", "items/items-EU-EN.tsv",
        "quests/quests-EU-EN.tsv", "social/social-EU-EN.tsv"]);
    assert_eq!(wanted[3].url, "https://raw.githubusercontent.com/neowutran/TeraDpsMeterData/menma/items/items-EU-EN.tsv");
    assert_eq!(wanted[5].save(text.as_bytes()).unwrap(), Saved::Checked);
    assert!(wanted[0].save(b"<html>404</html>").is_err(), "an error page is no table");
    assert_eq!(wanted[0].save(b"1\tElite").unwrap(), Saved::Different);
    assert!(wanted[3].save(b"1\t1\tX\t1\ty").is_err(), "a working table is not replaced by an unknown one");
    assert_eq!(wanted[3].failed_text(), "Failed to download database file items-EU-EN. Try again?");
}
#[test]
fn icons_are_compared_with_their_list() {
    let folder = tempfile::tempdir().unwrap();
    assert_eq!(plan_icons("", folder.path()).unwrap(), IconPlan::Archive);
    write(folder.path(), "icon_items/a.png", "a");
    let list = |sum: &str| format!("{{\"icon_items\": {{\"a.png\": \"{sum}\"}}}}");
    assert_eq!(plan_icons(&list(&sum_of(b"a")), folder.path()).unwrap(), IconPlan::UpToDate);
    let IconPlan::Files(files) = plan_icons(&list("00"), folder.path()).unwrap() else { panic!() };
    assert_eq!(files[0].url, "https://github.com/Foglio1024/tera-used-icons/raw/master/icon_items/a.png");
    assert!(plan_icons("{\"..\": {\"a.png\": \"00\"}}", folder.path()).is_err());
    let place = |name| archived_icon(name, Path::new("images"));
    assert_eq!(place("tera-used-icons-master/icon_items/a.png"), Some(Path::new("images").join("icon_items").join("a.png")));
    assert_eq!((place("tera-used-icons-master/icon_items/"), place("x/../../a.png"), place("x/C:/a")), (None, None, None));
}
/// With real tables: `TCC_DATA` names a folder that has at least hotdot, monsters, regions, skills and world_map.
#[test]
fn real_tables_load_quickly() {
    let Some(folder) = std::env::var_os("TCC_DATA") else { return };
    let start = std::time::Instant::now();
    let (db, problems) = Db::load(Path::new(&folder), "EU-EN");
    eprintln!("{:?} for {} effects, {} monsters, {} skills, {} regions; {problems:#?}", start.elapsed(), db.abnormalities.len(), db.monsters.len(),
        db.skills.values().map(BTreeMap::len).sum::<usize>(), db.regions.len());
    assert!(db.abnormalities.len() > 5000 && db.monsters.len() > 5000 && db.regions.len() > 1000 && db.skill(10100, Class::Archer).is_some());
    assert!(problems.iter().all(|p| !p.contains("can't be read")), "{problems:#?}");
    assert!(db.is_dungeon(9095));
}
