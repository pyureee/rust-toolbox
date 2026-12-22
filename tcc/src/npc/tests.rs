use super::*;
use crate::{db::{Db, Monster}, testing::{self, packet}, Action};
use toolbox_core::codec::{FieldValue as V, Vec3};

const ME: u64 = 77;
const BOSS: u64 = 1;
type Field = (&'static str, V);
fn send(t: &mut Tcc, name: &'static str, fields: impl IntoIterator<Item = Field>) { let now = t.now; t.packet(&packet(name, now, fields)); }
fn wait(t: &mut Tcc, ms: i64) { let now = t.now + ms; t.tick(now); }
fn tcc(monsters: &[(u32, u32, bool, i64)]) -> Tcc {
    let mut t = testing::tcc();
    let mut db = Db::default();
    for (zone, template, is_boss, max_hp) in monsters.iter().copied() {
        db.monsters.insert((zone, template), Monster { zone, template, name: format!("{zone}.{template}"), max_hp, is_boss, is_hidden: false, species: Species::Giant });
    }
    let ab = |id: u32| Arc::new(Abnormality { id, name: format!("effect {id}"), is_show: true, ..Default::default() });
    for id in [5, 6] { db.abnormalities.insert(id, ab(id)); }
    t.db = Arc::new(db);
    t.game.me.entity_id = ME;
    t
}
fn spawn(t: &mut Tcc, entity: u64, zone: u32, template: u32) {
    send(t, "S_SPAWN_NPC", [("gameId", V::UInt64(entity)), ("huntingZoneId", V::UInt16(zone as u16)), ("templateId", V::UInt32(template))]);
}
fn despawn(t: &mut Tcc, entity: u64, kind: DespawnType) { send(t, "S_DESPAWN_NPC", [("gameId", V::UInt64(entity)), ("type", V::UInt32(kind.id() as u32))]); }
fn hit(t: &mut Tcc, entity: u64, hp: u64, max: u64, by: u64) {
    send(t, "S_CREATURE_CHANGE_HP", [("target", V::UInt64(entity)), ("source", V::UInt64(by)), ("curHp", V::UInt64(hp)), ("maxHp", V::UInt64(max))]);
}
fn gage(t: &mut Tcc, entity: u64, zone: u32, template: u32, hp: i64, max: i64) {
    send(t, "S_BOSS_GAGE_INFO", [("id", V::UInt64(entity)), ("huntingZoneId", V::UInt32(zone)), ("templateId", V::UInt32(template)), ("curHp", V::Int64(hp)), ("maxHp", V::Int64(max))]);
}
fn status(t: &mut Tcc, entity: u64, enraged: bool, remaining: i32, target: u64) {
    send(t, "S_NPC_STATUS", [("gameId", V::UInt64(entity)), ("enraged", V::Bool(enraged)), ("remainingEnrageTime", V::Int32(remaining)), ("target", V::UInt64(target))]);
}
fn effect(t: &mut Tcc, target: u64, id: u32, duration: i64) {
    send(t, "S_ABNORMALITY_BEGIN", [("target", V::UInt64(target)), ("id", V::UInt32(id)), ("duration", V::Int64(duration)), ("stacks", V::Int32(1))]);
}
fn npc(t: &Tcc, entity: u64) -> &Npc { find(t, entity).unwrap() }
fn dirty(t: &mut Tcc) -> bool { t.take_dirty().is_none_or(|windows| windows.contains(&WindowId::Boss)) }

#[test]
fn enemies_show_up_when_their_health_changes() {
    let mut t = tcc(&[(1, 1, true, 1000), (1, 2, false, 100)]);
    spawn(&mut t, BOSS, 1, 1);
    spawn(&mut t, 2, 1, 2);
    spawn(&mut t, 3, 1, 9); // not in the table
    assert_eq!((t.npc.list.len(), bosses(&t).len(), mobs(&t).len()), (2, 0, 0));
    hit(&mut t, BOSS, 900, 1000, 5);
    hit(&mut t, 2, 50, 100, 5);
    hit(&mut t, 99, 50, 100, 5);
    assert_eq!((bosses(&t)[0].hp, mobs(&t)[0].hp), (900., 50.));
    // Other people's hits wait for the next refresh, the player's own don't.
    dirty(&mut t);
    hit(&mut t, BOSS, 800, 1000, 5);
    assert_eq!((npc(&t, BOSS).hp, dirty(&mut t)), (900., false));
    wait(&mut t, 600);
    assert_eq!((npc(&t, BOSS).hp, dirty(&mut t)), (800., true));
    hit(&mut t, BOSS, 700, 1000, ME);
    assert_eq!(npc(&t, BOSS).hp, 700.);
    // A gage knows better than the player's hits.
    gage(&mut t, BOSS, 1, 1, 650, 1000);
    hit(&mut t, BOSS, 690, 1000, ME);
    assert_eq!(npc(&t, BOSS).hp, 650.);
}
#[test]
fn field_bosses_show_at_once_and_strangers_with_a_gage_too() {
    let mut t = tcc(&[(39, 501, true, 1000)]);
    spawn(&mut t, BOSS, 39, 501);
    assert!(npc(&t, BOSS).visible && !npc(&t, BOSS).shows_hp());
    gage(&mut t, 2, 5, 5, 10, 20);
    assert_eq!((npc(&t, 2).name.as_str(), npc(&t, 2).is_boss), ("Unknown", true));
    gage(&mut t, 3, 1023, 5, 10, 20);
    assert!(find(&t, 3).is_none());
}
#[test]
fn small_enemies_can_be_left_out_or_blacklisted() {
    let mut t = tcc(&[(1, 1, true, 1000), (1, 2, false, 100)]);
    for entity in 10..17 { spawn(&mut t, entity, 1, 2); hit(&mut t, entity, 50, 100, 5); }
    assert!(is_compact(&t));
    toggle_boss(&mut t, 10);
    assert_eq!((bosses(&t).len(), t.db.monster(2, 1).unwrap().is_boss), (7, true));
    toggle_boss(&mut t, 10);
    spawn(&mut t, BOSS, 1, 1);
    t.edit_settings(|s| s.npc_window_settings.hide_adds = true);
    assert_eq!(t.npc.list.len(), 1);
    spawn(&mut t, 30, 1, 2);
    assert_eq!(t.npc.list.len(), 1);
    blacklist(&mut t, BOSS);
    spawn(&mut t, BOSS, 1, 1);
    gage(&mut t, BOSS, 1, 1, 10, 1000);
    assert!(t.npc.list.is_empty());
}
#[test]
fn a_boss_rages_every_ten_percent() {
    let mut t = tcc(&[(1, 1, true, 1000)]);
    spawn(&mut t, BOSS, 1, 1);
    gage(&mut t, BOSS, 1, 1, 950, 1000);
    let boss = npc(&t, BOSS);
    assert_eq!((boss.next_enrage, boss.enrage_bar(t.now)), (90., 0.5));
    assert_eq!((boss.enrage_label(EnrageLabelMode::Next, t.now), boss.enrage_label(EnrageLabelMode::Remaining, t.now)), ("90%".into(), "5%".into()));
    gage(&mut t, BOSS, 1, 1, 895, 1000);
    wait(&mut t, 500);
    status(&mut t, BOSS, true, 30_000, 5);
    wait(&mut t, 10_000);
    let boss = npc(&t, BOSS);
    assert_eq!((boss.pattern.duration, boss.enrage_timer(t.now)), (30, "20".into()));
    assert!((boss.enrage_bar(t.now) - 2. / 3.).abs() < 1e-9);
    gage(&mut t, BOSS, 1, 1, 800, 1000);
    wait(&mut t, 500);
    assert_eq!(npc(&t, BOSS).history, [(89.5, 80.)]);
    // The game sends more time: the bar starts over.
    status(&mut t, BOSS, true, 25_000, 5);
    assert_eq!((npc(&t, BOSS).enrage_timer(t.now), npc(&t, BOSS).enrage_bar(t.now)), ("25".into(), 1.));
    status(&mut t, BOSS, false, 0, 5);
    let boss = npc(&t, BOSS);
    assert_eq!((boss.next_enrage, boss.enrage_timer(t.now), boss.enrage_mark(), boss.history.len()), (70., String::new(), 70., 1));
}
#[test]
fn some_bosses_rage_differently() {
    let mut t = tcc(&[(620, 1000, true, 4_200_000_000), (713, 81301, true, 1000), (950, 3000, true, 1000)]);
    for (entity, zone, template) in [(1, 620, 1000), (2, 713, 81301), (3, 950, 3000)] { spawn(&mut t, entity, zone, template); }
    assert_eq!(npc(&t, 1).next_enrage, 90.);
    gage(&mut t, 1, 620, 1000, 2_100_000_000, 2_100_000_000);
    wait(&mut t, 500);
    assert_eq!(npc(&t, 1).next_enrage, 80.);
    status(&mut t, 2, true, 0, 0);
    assert_eq!((npc(&t, 2).next_enrage, npc(&t, 2).enrage_timer(t.now), npc(&t, 2).enrage_bar(t.now + 99_000)), (65., "∞".into(), 1.));
    status(&mut t, 3, true, 0, 0);
    assert_eq!(npc(&t, 3).enrage_timer(t.now), "-");
}
#[test]
fn the_fight_timer_runs_below_its_health() {
    let mut t = tcc(&[(982, 3000, true, 1000)]);
    spawn(&mut t, BOSS, 982, 3000);
    hit(&mut t, BOSS, 950, 1000, ME);
    assert_eq!(npc(&t, BOSS).timer.unwrap().factor(t.now), None);
    hit(&mut t, BOSS, 890, 1000, ME);
    assert_eq!(npc(&t, BOSS).timer.unwrap().factor(t.now + 240_000), Some(0.45));
    hit(&mut t, BOSS, 1000, 1000, ME);
    assert_eq!(npc(&t, BOSS).timer.unwrap().started, None);
    hit(&mut t, BOSS, 800, 1000, ME);
    wait(&mut t, 480_000);
    assert_eq!(npc(&t, BOSS).timer.unwrap().started, None);
    let mut t = tcc(&[(982, 3000, true, 1000)]);
    t.settings.ethical_mode = true;
    spawn(&mut t, BOSS, 982, 3000);
    assert!(npc(&t, BOSS).timer.is_none() && npc(&t, BOSS).pattern.duration == 0);
}
#[test]
fn the_dead_stay_a_moment_and_end_the_fight() {
    let mut t = tcc(&[(1, 1, true, 1000), (1, 2, false, 100)]);
    spawn(&mut t, BOSS, 1, 1);
    hit(&mut t, BOSS, 400, 1000, ME);
    effect(&mut t, BOSS, 5, 60_000);
    assert!(t.game.encounter);
    despawn(&mut t, BOSS, DespawnType::OutOfView);
    assert!(t.game.encounter && npc(&t, BOSS).effects.is_empty());
    // It comes back before it is gone, with the health it had.
    wait(&mut t, 3000);
    spawn(&mut t, BOSS, 1, 1);
    assert_eq!((t.npc.list.len(), npc(&t, BOSS).hp, npc(&t, BOSS).visible), (1, 400., false));
    wait(&mut t, 6000);
    hit(&mut t, BOSS, 0, 1000, 5);
    t.game.encounter = true;
    despawn(&mut t, BOSS, DespawnType::Dead);
    assert!(!t.game.encounter);
    wait(&mut t, LEAVE_AFTER_MS + 100);
    assert!(npc(&t, BOSS).farewell(t.now) > 0.3);
    wait(&mut t, 200);
    assert!(t.npc.list.is_empty());
}
#[test]
fn effects_wait_for_their_enemy() {
    let mut t = tcc(&[(1, 1, true, 1000)]);
    for id in [5, 6] { effect(&mut t, BOSS, id, 10_000); }
    effect(&mut t, BOSS, 5, i32::MAX as i64);
    effect(&mut t, ME, 5, 10_000);
    send(&mut t, "S_ABNORMALITY_END", [("target", V::UInt64(BOSS)), ("id", V::UInt32(6))]);
    effect(&mut t, BOSS, 6, 8_000);
    wait(&mut t, 3000);
    spawn(&mut t, BOSS, 1, 1);
    let effects: Vec<_> = npc(&t, BOSS).effects.iter().map(|e| (e.abnormality.id, e.endless(), e.left_ms(t.now))).collect();
    assert_eq!((effects.len(), effects[0].0, effects[0].1, effects[1]), (2, 5, true, (6, false, 5000)));
    assert!(t.npc.pending.is_empty());
}
#[test]
fn harrowhold_shows_its_dragons_in_order() {
    let mut t = tcc(&[(950, 1100, true, 1000), (950, 1101, true, 1000), (950, 1102, true, 1000), (950, 1103, true, 1000)]);
    for (entity, template) in [(1, 1100), (2, 1101), (3, 1102)] { spawn(&mut t, entity, 950, template); }
    assert_eq!((t.npc.phase, dragons(&t).count()), (HarrowholdPhase::Phase1, 0));
    spawn(&mut t, 4, 950, 1103);
    assert_eq!(dragons(&t).map(|npc| npc.template).collect::<Vec<_>>(), [1102, 1100, 1101, 1103]);
    let go = |t: &mut Tcc, x: f64, y: f64| send(t, "C_PLAYER_LOCATION", [("loc", V::Vec3(Vec3::new(x, y, 0.)))]);
    go(&mut t, -7672. + 1000., -84453.);
    assert_eq!((t.npc.selected_dragon, npc(&t, 1).selected, npc(&t, 2).selected), (Some(2), false, true));
    go(&mut t, -7672., -84453. + 1000.);
    assert_eq!(t.npc.selected_dragon, Some(4));
    let say = |t: &mut Tcc, id: u32| send(t, "S_DUNGEON_EVENT_MESSAGE", [("message", V::String(format!("@dungeon:{id}")))]);
    say(&mut t, 9950045);
    say(&mut t, 9950115);
    assert_eq!((npc(&t, 1).shield, npc(&t, 2).shield), (ShieldStatus::Broken, ShieldStatus::On));
    wait(&mut t, 5000);
    assert_eq!(npc(&t, 1).shield, ShieldStatus::Off);
    send(&mut t, "S_LOAD_TOPO", [("zone", V::Int32(1))]);
    assert_eq!(t.npc.phase, HarrowholdPhase::None);
}
#[test]
fn towers_carry_the_name_of_their_guild() {
    let mut t = tcc(&[(152, 5001, false, 1000)]);
    let info = |t: &mut Tcc, tower: u64, name: &str| send(t, "S_GUILD_TOWER_INFO", [("towerId", V::UInt64(tower)), ("guildName", V::String(name.into())), ("guildId", V::UInt32(8))]);
    info(&mut t, 1, "First");
    spawn(&mut t, 1, 152, 5001);
    spawn(&mut t, 2, 152, 5001);
    info(&mut t, 2, "Second");
    assert_eq!(towers(&t).iter().map(|npc| npc.name.as_str()).collect::<Vec<_>>(), ["First", "Second"]);
    assert_eq!((guild_of(&t, 2), bosses(&t).len()), (8, 0));
    despawn(&mut t, 1, DespawnType::Dead);
    assert_eq!(towers(&t).len(), 1);
}
#[test]
fn a_double_click_copies_the_health() {
    let mut t = tcc(&[(1, 1, true, 1000)]);
    spawn(&mut t, BOSS, 1, 1);
    hit(&mut t, BOSS, 456, 1000, ME);
    t.take_actions();
    copy_hp(&mut t);
    assert_eq!(t.take_actions(), [Action::Ui(UiAction::Copy("1.1: 46%\\".into()))]);
    assert_eq!((grouped(1234567.), grouped(999.), one_decimal(12.34), one_decimal(12.04)), ("1,234,567".into(), "999".into(), "12.3".into(), "12".into()));
}
