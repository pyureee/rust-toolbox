use super::*;
use crate::{db, testing::{self, packet, row}, Abnormality, Action};
use std::sync::Arc;
use toolbox_core::codec::FieldValue as V;

const SERVER: u32 = 2800;
/// A party of these classes; the first one is the player and leads it. Player numbers count from 1, entities from 101.
fn party(classes: &[Class], raid: bool) -> Tcc {
    let mut t = testing::tcc();
    let me = &mut t.game.me;
    (me.name, me.player_id, me.server_id, me.entity_id, me.class) = ("P1".into(), 1, SERVER, 101, classes[0]);
    t.settings.abnormality_settings.group.show_all = true;
    db::edit(&mut t, |db| for (id, kind) in [(1, AbnormalityType::Buff), (2, AbnormalityType::Debuff), (950_023, AbnormalityType::Debuff),
        (100_200, AbnormalityType::Buff)] {
        db.abnormalities.insert(id, Arc::new(Abnormality { id, name: format!("E{id}"),
            kind, is_buff: kind == AbnormalityType::Buff, is_show: true, ..Default::default() }));
    });
    t.tick(t.now);
    list(&mut t, classes, raid);
    t
}
fn list(t: &mut Tcc, classes: &[Class], raid: bool) {
    let members = classes.iter().zip(1u32..).map(|(class, n)| row([("serverId", V::UInt32(SERVER)), ("playerId", V::UInt32(n)), ("level", V::UInt32(70)),
        ("class", V::UInt32(class.id() as u32)), ("online", V::Bool(true)), ("gameId", V::UInt64(100 + n as u64)), ("name", V::String(format!("P{n}"))),
        ("slot", V::Int32(n as i32)), ("canInvite", V::Bool(true)), ("laurel", V::UInt32(0)), ("awakeningLevel", V::Int32(1))])).collect();
    send(t, "S_PARTY_MEMBER_LIST", vec![("raid", V::Bool(raid)), ("leader", row([("serverId", V::UInt32(SERVER)), ("playerId", V::UInt32(1))])),
        ("members", V::Array(members))]);
}
fn send(t: &mut Tcc, name: &'static str, fields: Vec<(&'static str, V)>) { let p = packet(name, t.now, fields); t.packet(&p); }
fn to(t: &mut Tcc, name: &'static str, player: u32, mut fields: Vec<(&'static str, V)>) {
    fields.extend([("serverId", V::UInt32(SERVER)), ("playerId", V::UInt32(player))]);
    send(t, name, fields);
}
fn effect(t: &mut Tcc, player: u32, id: u32) { to(t, "S_PARTY_MEMBER_ABNORMAL_ADD", player, vec![("id", V::UInt32(id)), ("duration", V::Int32(9000)),
    ("stacks", V::Int32(1))]); }
fn names(users: Vec<&User>) -> Vec<&str> { users.iter().map(|u| u.name.as_str()).collect() }
/// Whether the window is drawn again because of what `change` does.
fn redrawn(t: &mut Tcc, change: impl FnOnce(&mut Tcc)) -> bool {
    t.take_dirty();
    change(t);
    t.take_dirty().is_none_or(|windows| windows.contains(&WindowId::Group))
}
const FIVE: [Class; 5] = [Class::Warrior, Class::Lancer, Class::Priest, Class::Archer, Class::Slayer];

#[test]
fn members_stand_with_their_role() {
    let mut t = party(&FIVE, false);
    assert_eq!(names(t.group.column(Some(Role::Dps))), ["P1", "P5", "P4"]);
    assert_eq!(names(t.group.column(None)), ["P3", "P2", "P1", "P5", "P4"]);
    assert!(am_i_leader(&t));
    // A warrior in defensive stance is a tank for as long as it lasts, also when the whitelist hides the effect.
    t.settings.abnormality_settings.group.show_all = false;
    effect(&mut t, 1, 100_200);
    assert_eq!(names(t.group.column(Some(Role::Tank))), ["P1", "P2"]);
    assert!(t.group.members[0].buffs.is_empty());
    to(&mut t, "S_PARTY_MEMBER_ABNORMAL_DEL", 1, vec![("id", V::UInt32(100_200))]);
    assert_eq!(names(t.group.column(Some(Role::Tank))), ["P2"]);
    t.edit_settings(|s| s.group_window_settings.ignore_me = true);
    assert_eq!(names(t.group.column(Some(Role::Dps))), ["P5", "P4"]);
    assert_eq!(t.group.members.len(), 5);
}
#[test]
fn members_come_and_go() {
    let mut t = party(&FIVE, false);
    to(&mut t, "S_LOGOUT_PARTY_MEMBER", 2, vec![]);
    assert!(!t.group.members[1].online && t.group.members[1].hp == 0);
    list(&mut t, &FIVE, false);
    assert!(t.group.members[1].online);
    to(&mut t, "S_LEAVE_PARTY_MEMBER", 2, vec![("name", V::String("P2".into()))]);
    assert_eq!(t.group.members.len(), 4);
    send(&mut t, "S_CHANGE_PARTY_MANAGER", vec![("serverId", V::UInt32(SERVER)), ("playerId", V::UInt32(3)), ("name", V::String("P3".into()))]);
    assert!(!am_i_leader(&t));
    disband(&mut t);
    assert!(!t.take_actions().iter().any(|a| matches!(a, Action::Game(_))), "only the leader can");
    send(&mut t, "S_LEAVE_PARTY", vec![]);
    assert!(t.group.members.is_empty());
}
#[test]
fn switched_off_it_keeps_nothing_and_catches_up_later() {
    let mut t = party(&FIVE, false);
    t.edit_settings(|s| s.group_window_settings.enabled = false);
    assert!(t.group.members.is_empty());
    t.edit_settings(|s| s.group_window_settings.enabled = true);
    assert_eq!(t.group.members.len(), 5);
}
#[test]
fn bars_only_redraw_when_they_are_seen_to_move() {
    let hp = |t: &mut Tcc, hp: i64| to(t, "S_PARTY_MEMBER_CHANGE_HP", 2, vec![("currentHp", V::Int64(hp)), ("maxHp", V::Int64(100_000))]);
    let mut t = party(&FIVE, false);
    assert!(redrawn(&mut t, |t| hp(t, 50_100)));
    assert!(!redrawn(&mut t, |t| hp(t, 50_050)));
    assert_eq!(t.group.members[1].hp, 50_050);
    // Bars and effects of a big group are hidden, but kept.
    let mut t = party(&[Class::Archer; 10], true);
    assert_eq!(shown(&t), Shown { hp: false, mp: false, st: false, buffs: false, debuffs: false, compact: true });
    assert!(!redrawn(&mut t, |t| { hp(t, 10); effect(t, 2, 1); effect(t, 2, 2); }));
    assert_eq!((t.group.members[1].buffs.len(), t.group.members[1].debuffs.len(), t.group.members[1].is_debuffed()), (1, 1, true));
}
#[test]
fn death_and_aggro() {
    let mut t = party(&FIVE, false);
    let stats = |t: &mut Tcc, alive: u8| to(t, "S_PARTY_MEMBER_STAT_UPDATE", 2, vec![("curHp", V::Int64(5)), ("maxHp", V::Int64(9)),
        ("curMp", V::Int32(1)), ("maxMp", V::Int32(1)),
        ("level", V::Int16(70)), ("alive", V::Byte(alive))]);
    let look = |t: &mut Tcc, target: u64| send(t, "S_USER_EFFECT", vec![("target", V::UInt64(target)), ("source", V::UInt64(1)),
        ("circle", V::Int32(2)), ("operation", V::Int32(1))]);
    stats(&mut t, 1);
    look(&mut t, 102);
    assert!(t.group.members[1].has_aggro);
    stats(&mut t, 0);
    assert_eq!((t.group.members[1].hp, t.group.members[1].has_aggro, t.group.alive_count()), (0, false, 4));
    look(&mut t, 101);
    assert!(t.group.members[0].has_aggro);
    t.event(Event::Encounter(false));
    assert!(!t.group.members[0].has_aggro);
    // The same one again after a pause.
    look(&mut t, 101);
    assert!(t.group.members[0].has_aggro);
    // Harrowhold's bosses are followed by the boss window, and only the aggro stacks count there.
    send(&mut t, "S_SPAWN_NPC", vec![("huntingZoneId", V::UInt16(950)), ("templateId", V::UInt32(1000)), ("villager", V::Bool(false)),
        ("gameId", V::UInt64(1))]);
    look(&mut t, 102);
    assert!(!t.group.members[1].has_aggro);
    effect(&mut t, 3, 2);
    effect(&mut t, 3, 950_023);
    assert_eq!(t.group.members[2].debuffs.len(), 1);
}
#[test]
fn effects_put_away_show_under_the_mouse() {
    let mut t = party(&FIVE, false);
    t.settings.abnormality_settings.group.collapsible.push(1);
    effect(&mut t, 2, 1);
    let hidden = |t: &Tcc| t.group.members[1].buffs[0].is_hidden;
    assert!(hidden(&t));
    hover(&mut t, (2, SERVER), true);
    assert!(!hidden(&t));
    hover(&mut t, (2, SERVER), false);
    let now = t.now;
    t.tick(now + 900);
    assert!(!hidden(&t));
    t.tick(now + 1000);
    assert!(hidden(&t));
}
#[test]
fn a_ready_check_shows_who_is_missing() {
    let mut t = party(&FIVE, false);
    let answer = |t: &mut Tcc, player: u32, status: u8| send(t, "S_CHECK_TO_READY_PARTY",
        vec![("members", V::Array(vec![row([("serverId", V::UInt32(SERVER)), ("playerId", V::UInt32(player)), ("status", V::Byte(status))])]))]);
    answer(&mut t, 1, 1);
    answer(&mut t, 2, 0);
    assert_eq!(t.group.members.iter().map(|m| m.ready).collect::<Vec<_>>()[..3], [ReadyStatus::Ready, ReadyStatus::NotReady, ReadyStatus::Undefined]);
    assert_eq!(t.group.ready_count(), 1);
    send(&mut t, "S_CHECK_TO_READY_PARTY_FIN", vec![]);
    let now = t.now;
    t.tick(now + 3900);
    assert_eq!(t.group.ready_count(), 1);
    t.tick(now + 4000);
    assert!(t.group.members.iter().all(|m| m.ready == ReadyStatus::None));
}
#[test]
fn dice_show_who_is_winning() {
    let mut t = party(&FIVE, false);
    let dice = |t: &mut Tcc, id: u64, roll: i32| send(t, "S_RESULT_BIDDING_DICE_THROW", vec![("id", V::UInt64(id)), ("roll", V::Int32(roll))]);
    dice(&mut t, 101, 40);
    // Newer servers name the player instead of the entity.
    dice(&mut t, 2 << 32 | SERVER as u64, 70);
    dice(&mut t, 103, i32::MAX);
    let m = &t.group.members;
    assert!(t.group.rolling && m[1].is_winning && !m[0].is_winning && !m[2].is_winning);
    assert_eq!((m[2].roll_result, m[2].is_rolling, m[3].is_rolling), (-1, false, true));
    send(&mut t, "S_RESULT_ITEM_BIDDING", vec![("id", V::UInt32(1))]);
    assert!(!t.group.rolling && t.group.members.iter().all(|m| m.roll_result == 0 && !m.is_winning));
}
