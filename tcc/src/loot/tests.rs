use super::*;
use crate::{game::GroupMember, testing::{self, packet}, Action};
use toolbox_core::codec::FieldValue as V;

const SWORD: u32 = 500;
fn party() -> Tcc {
    let mut t = testing::tcc();
    t.game.loading_screen = false;
    (t.game.me.name, t.game.me.player_id, t.game.me.server_id, t.game.me.entity_id) = ("Me".into(), 1, 9, 101);
    let members = ["Other", "Me", "Third"].iter().zip([2, 1, 3]).map(|(name, id)| GroupMember { name: (*name).into(),
        player_id: id, server_id: 9, entity_id: 100 + id as u64, ..Default::default() }).collect();
    t.game.group.update(members, false);
    t.event(Event::Group(GroupChange::Created));
    t.tick(t.now);
    t.take_actions();
    t
}
fn send(t: &mut Tcc, name: &'static str, fields: Vec<(&'static str, V)>) { let p = packet(name, t.now, fields); t.packet(&p); }
fn drop_item(t: &mut Tcc, game_id: u64, item: u32, amount: i32) {
    send(t, "S_SPAWN_DROPITEM", vec![("gameId", V::UInt64(game_id)), ("item", V::Int32(item as i32)), ("amount", V::Int32(amount))]);
    send(t, "S_SET_ITEM_BIDDING_FLAG", vec![("gameId", V::UInt64(game_id)), ("flag", V::Bool(true))]);
}
fn offer(t: &mut Tcc, item: u32, amount: i32) { send(t, "S_ASK_BIDDING_RARE_ITEM", vec![("index", V::Int32(1)), ("item", V::UInt32(item)),
    ("unk3", V::Int32(amount))]); }
fn dice(t: &mut Tcc, id: u64, roll: i32) { send(t, "S_RESULT_BIDDING_DICE_THROW", vec![("id", V::UInt64(id)), ("roll", V::Int32(roll))]); }
fn result(t: &mut Tcc) { send(t, "S_RESULT_ITEM_BIDDING", vec![("id", V::UInt32(1))]); }
fn left(t: &mut Tcc, count: i32) { send(t, "S_UPDATE_BIDDING_COUNT", vec![("id", V::UInt64(count as u64)), ("count", V::Int32(0))]); }
/// The keys pressed for the game up to `ms` from now.
fn keys(t: &mut Tcc, ms: i64) -> Vec<u32> {
    let start = t.now;
    for step in 1..=ms / 100 { t.tick(start + step * 100); }
    t.take_actions().into_iter().filter_map(|a| if let Action::Ui(UiAction::PressKey(key)) = a { Some(key.key) } else { None }).collect()
}
fn visible(t: &Tcc) -> bool { t.settings.loot_distribution_window_settings.visible }

#[test]
fn items_are_handed_out_one_after_the_other() {
    let mut t = party();
    assert_eq!(t.loot.members.iter().map(|m| m.name.as_str()).collect::<Vec<_>>(), ["Me", "Other", "Third"]);
    for id in [1, 2] { drop_item(&mut t, id, SWORD, 1); }
    drop_item(&mut t, 3, 8010, 1);
    assert_eq!(t.loot.items.iter().map(|i| i.id).collect::<Vec<_>>(), [SWORD, SWORD, 0], "motes are not known as loot");
    left(&mut t, 1);
    assert_eq!(t.loot.items_left, 2);
    offer(&mut t, SWORD, 1);
    assert!(visible(&t) && t.loot.current == Some(0));
    dice(&mut t, 2 << 32 | 9, 80);
    dice(&mut t, 103, -1);
    assert!(t.loot.members[1].winning && t.loot.members[2].bid == Bid::Pass);
    result(&mut t);
    assert_eq!((t.loot.items[0].status, t.loot.items[0].winner.as_str(), t.loot.items[0].winner_roll, t.loot.items_left),
        (Status::Distributed, "Other", 80, 1));
    // The second equal stack, which nobody wants.
    offer(&mut t, SWORD, 1);
    assert_eq!((t.loot.current, t.loot.members[1].roll), (Some(1), 0));
    result(&mut t);
    assert_eq!(t.loot.items[1].status, Status::Discarded);
    let now = t.now;
    t.tick(now + 9900);
    assert!(visible(&t));
    t.tick(now + 10_000);
    assert!(!visible(&t) && t.loot.items.is_empty());
}
#[test]
fn a_choice_presses_the_key_until_the_game_takes_it() {
    let mut t = party();
    offer(&mut t, SWORD, 1);
    choose(&mut t, 0, Bid::Roll);
    assert!(keys(&mut t, 400).is_empty());
    assert_eq!(keys(&mut t, 100), [vk::PAGE_UP]);
    assert_eq!(keys(&mut t, 1000), [vk::PAGE_UP]);
    // Taking it back in time presses nothing.
    choose(&mut t, 0, Bid::Roll);
    assert!(keys(&mut t, 2000).is_empty());
    choose(&mut t, 0, Bid::Roll);
    dice(&mut t, 101, 55);
    assert!(t.loot.items[0].sent && !t.loot.items[0].can_bid());
    assert!(keys(&mut t, 3000).is_empty());
    choose(&mut t, 0, Bid::Pass);
    assert_eq!(t.loot.items[0].intent, Bid::Roll);
}
#[test]
fn it_waits_for_the_chat_box_and_loading_screens() {
    let mut t = party();
    offer(&mut t, SWORD, 1);
    t.event(Event::InGameChat(true));
    choose(&mut t, 0, Bid::Pass);
    assert!(keys(&mut t, 2000).is_empty());
    t.event(Event::InGameChat(false));
    assert_eq!(keys(&mut t, 600), [vk::PAGE_DOWN]);
}
#[test]
fn the_rules_decide_after_the_delay() {
    let mut t = party();
    t.edit_settings(|s| { s.loot_distribution_window_settings.set_always_roll(true); s.loot_distribution_window_settings.autoroll_delay_sec = 5; });
    offer(&mut t, SWORD, 1);
    assert_eq!(t.loot.items[0].intent, Bid::Roll);
    assert!(keys(&mut t, 5000).is_empty());
    assert_eq!(keys(&mut t, 500), [vk::PAGE_UP]);
    t.edit_settings(|s| s.loot_distribution_window_settings.set_always_pass(true));
    assert_eq!(t.loot.items[0].intent, Bid::Pass);
    // Another setting leaves what the player chose alone.
    choose(&mut t, 0, Bid::Roll);
    t.edit_settings(|s| s.loot_distribution_window_settings.scale = 1.5);
    assert_eq!(t.loot.items[0].intent, Bid::Roll);
}
#[test]
fn listed_items_have_their_own_rule() {
    let mut s = LootWindow { always_pass: true, auto_roll_items: vec![1], auto_pass_items: vec![2], ..Default::default() };
    assert_eq!([1, 2, 3].map(|id| automatic(&s, id)), [Bid::Roll, Bid::Pass, Bid::Pass]);
    s.auto_pass_items_blacklist_mode = true;
    assert_eq!([1, 2, 3].map(|id| automatic(&s, id)), [Bid::Roll, Bid::Unset, Bid::Pass]);
    s.set_always_roll(true);
    s.auto_roll_items_blacklist_mode = true;
    assert_eq!([1, 2, 3].map(|id| automatic(&s, id)), [Bid::Unset, Bid::Roll, Bid::Roll]);
    assert_eq!(automatic(&LootWindow::default(), 1), Bid::Unset);
}
#[test]
fn shortcuts_choose_for_all_of_a_kind() {
    let mut t = party();
    for id in [1, 2] { drop_item(&mut t, id, SWORD, 1); }
    drop_item(&mut t, 3, 501, 1);
    offer(&mut t, SWORD, 1);
    t.event(Event::HotKey(HotKey::new(vk::PAGE_UP, HotKey::SHIFT)));
    assert_eq!(t.loot.items.iter().map(|i| i.intent).collect::<Vec<_>>(), [Bid::Roll, Bid::Roll, Bid::Unset]);
    t.event(Event::HotKey(HotKey::new(vk::PAGE_DOWN, HotKey::SHIFT | HotKey::CONTROL)));
    assert!(t.loot.items.iter().all(|i| i.intent == Bid::Unset));
    t.game.group = Default::default();
    t.event(Event::Group(GroupChange::Disbanded));
    assert!(t.loot.items.is_empty() && t.loot.members.is_empty() && !visible(&t));
}
