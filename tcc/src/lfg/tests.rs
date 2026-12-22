use super::*;
use crate::{testing::{self, row}, Action};
use toolbox_core::codec::FieldValue as V;

fn text(text: &str) -> V { V::String(text.into()) }
fn tcc() -> Tcc {
    let mut t = testing::tcc();
    (t.game.connected, t.game.logged, t.game.loading_screen) = (true, true, false);
    (t.game.me.player_id, t.game.me.name) = (1, "Me".into());
    t.settings.lfg_window_settings.enabled = true;
    t
}
fn listing(leader: i32, message: &str, players: i16) -> V {
    row([("leaderId", V::Int32(leader)), ("isRaid", V::Byte(0)), ("playerCount", V::Int16(players)), ("message", text(message)), ("leader", text(&format!("L{leader}")))])
}
fn page(t: &mut Tcc, current: i16, last: i16, listings: Vec<V>) {
    t.packet(&testing::packet("S_SHOW_PARTY_MATCH_INFO", 0, [("pageCurrent", V::Int16(current)), ("pageCount", V::Int16(last)), ("listings", V::Array(listings))]));
}
fn member(id: u32, leader: bool, online: bool) -> V {
    row([("playerId", V::UInt32(id)), ("class", V::UInt16(6)), ("level", V::UInt16(70)), ("worldMapGuardId", V::UInt32(2 << 24)), ("areaNameId", V::UInt32(7 << 24)),
        ("unk3", V::UInt16(0)), ("unk4", V::Byte(0)), ("unk5", V::Byte(leader.into())), ("canInvite", V::Byte(online.into())), ("name", text(&format!("P{id}")))])
}
fn members(t: &mut Tcc, members: Vec<V>) { t.packet(&testing::packet("S_PARTY_MEMBER_INFO", 0, [("members", V::Array(members))])); }
fn sent(t: &mut Tcc) -> Vec<GameAction> { t.take_actions().into_iter().filter_map(|a| if let Action::Game(a) = a { Some(a) } else { None }).collect() }
fn order(t: &Tcc) -> Vec<u32> { sorted(t).iter().map(|l| l.leader_id).collect() }

#[test]
fn pages_make_one_list_and_details_are_asked_for_one_by_one() {
    let mut t = tcc();
    page(&mut t, 0, 1, vec![listing(10, "RMHM &lt;fast&gt;", 2), listing(11, "wts gold", 1)]);
    assert_eq!(sent(&mut t), [GameAction::RequestListingsPage { page: 1 }]);
    assert!(t.lfg.listings.is_empty());
    page(&mut t, 1, 1, vec![listing(12, "AANM", 5)]);
    assert_eq!((t.lfg.total, order(&t)), (3, vec![12, 10]), "trades are hidden");
    assert_eq!(find(&t, 10, 0).unwrap().message, "RMHM <fast>");
    let now = t.now;
    t.tick(now + 100);
    assert_eq!(sent(&mut t), [GameAction::RequestPartyInfo { player_id: 10, server_id: 0 }]);
    t.tick(now + 600);
    assert!(sent(&mut t).is_empty());
    t.tick(now + 1100);
    assert_eq!(sent(&mut t), [GameAction::RequestPartyInfo { player_id: 12, server_id: 0 }]);
    page(&mut t, 0, 0, vec![listing(12, "AANM", 5)]);
    assert_eq!(order(&t), [12]);
    page(&mut t, 0, 0, vec![]);
    assert!(t.lfg.listings.is_empty());
}
#[test]
fn members_open_the_clicked_listing_and_follow_its_leader() {
    let mut t = tcc();
    page(&mut t, 0, 0, vec![listing(10, "RMHM", 1), listing(12, "AANM", 5)]);
    members(&mut t, vec![member(12, true, false)]);
    assert!(find(&t, 12, 0).unwrap().is_full_offline && !find(&t, 12, 0).unwrap().is_expanded);
    toggle(&mut t, (10, false));
    toggle(&mut t, (10, false));
    assert!(!find(&t, 10, 0).unwrap().is_expanded);
    members(&mut t, vec![member(10, true, true)]);
    members(&mut t, vec![member(20, true, true), member(10, false, false)]);
    let l = find(&t, 20, 0).unwrap();
    assert_eq!((l.is_expanded, l.player_count, l.leader_name.as_str(), l.is_full_offline), (true, 2, "P20", false));
    assert_eq!(l.players.iter().map(|p| (p.player_id, p.is_leader, p.online)).collect::<Vec<_>>(), [(10, false, false), (20, true, true)], "old ones keep their places");
    assert_eq!(t.lfg.last_clicked, Some((20, 0)));
    assert_eq!(order(&t), [20, 12], "empty groups come last");
}
#[test]
fn columns_sort_and_groups_stay_apart() {
    let mut t = tcc();
    t.settings.lfg_window_settings.hide_trade_listings = false;
    page(&mut t, 0, 0, vec![listing(10, "b", 1), listing(11, "a WTB", 2), listing(12, "C", 3), listing(13, "A twitch.tv/foo", 4), listing(1, "z", 5)]);
    assert_eq!(order(&t), [1, 10, 12, 11, 13]);
    sort_by(&mut t, Sort::Count);
    assert_eq!(order(&t), [1, 12, 10, 11, 13]);
    sort_by(&mut t, Sort::Count);
    assert_eq!(order(&t), [1, 10, 12, 11, 13]);
    assert_eq!(find(&t, 13, 0).unwrap().twitch_link(), "https://www.twitch.tv/foo");
    let link = |message: &str| Listing { message: message.into(), ..Listing::default() }.twitch_link();
    assert_eq!(link("see https://www.twitch.tv/Some_One?x=1 now"), "https://www.twitch.tv/some_one");
    t.edit_settings(|s| s.lfg_window_settings.hide_trade_listings = true);
    assert!(find(&t, 11, 0).is_none());
}
#[test]
fn a_message_is_written_posted_and_removed() {
    let mut t = tcc();
    create(&mut t);
    create(&mut t);
    assert_eq!((t.lfg.listings.len(), t.lfg.listings[0].player_count), (1, 1));
    set_message(&mut t, (1, true), "");
    post(&mut t, (1, true));
    assert_eq!(t.lfg.listings.len(), 1, "nothing to post");
    set_message(&mut t, (1, true), "RMHM");
    set_raid(&mut t, (1, true), true);
    post(&mut t, (1, true));
    assert!(t.lfg.listings.is_empty());
    assert_eq!(sent(&mut t), [GameAction::RegisterListing { message: "RMHM".into(), raid: true }]);
    let now = t.now;
    t.tick(now + 200);
    assert_eq!(sent(&mut t), [GameAction::RequestListings { min_level: 60, max_level: 70 }]);
    page(&mut t, 0, 0, vec![listing(1, "RMHM", 1)]);
    assert!(find(&t, 1, 0).unwrap().is_my_lfg && !can_create(&t) && am_i_leader(&t));
    remove(&mut t, (1, false));
    assert_eq!(sent(&mut t)[0], GameAction::RemoveListing);
}
#[test]
fn publicizing_repeats_until_it_is_turned_off() {
    let mut t = tcc();
    toggle_auto_publicize(&mut t);
    assert!(!is_auto_publicizing(&t), "nothing to announce");
    create(&mut t);
    toggle_auto_publicize(&mut t);
    assert!(!is_auto_publicizing(&t), "not posted yet");
    remove(&mut t, (1, true));
    page(&mut t, 0, 0, vec![listing(1, "RMHM", 1)]);
    toggle_auto_publicize(&mut t);
    let start = t.now;
    let count = |t: &mut Tcc, at| { t.tick(start + at); sent(t).iter().filter(|a| **a == GameAction::PublicizeListing).count() };
    assert_eq!((count(&mut t, 0), count(&mut t, 19_900), count(&mut t, 20_000), count(&mut t, 40_000)), (1, 0, 1, 1));
    toggle_auto_publicize(&mut t);
    assert!(is_auto_publicizing(&t) && !t.lfg.auto_publicize);
    assert_eq!(count(&mut t, 60_000), 0);
    assert!(!is_auto_publicizing(&t));
    toggle_auto_publicize(&mut t);
    t.event(Event::LoggedOut);
    assert!(!is_auto_publicizing(&t));
}
#[test]
fn applying_rests_for_five_seconds() {
    let mut t = tcc();
    page(&mut t, 0, 0, vec![listing(10, "RMHM", 1)]);
    t.take_actions();
    apply(&mut t, (10, false));
    apply(&mut t, (10, false));
    assert_eq!(sent(&mut t), [GameAction::ApplyToGroup { player_id: 10, server_id: 0 }]);
    let now = t.now;
    t.tick(now + 4900);
    assert!(!find(&t, 10, 0).unwrap().can_apply);
    t.tick(now + 5000);
    assert!(find(&t, 10, 0).unwrap().can_apply);
}
#[test]
fn applicants_belong_to_my_listing() {
    let mut t = tcc();
    let apply = |id| testing::packet("S_OTHER_USER_APPLY_PARTY", 0, [("pid", V::Int32(id)), ("class", V::Int16(6)), ("level", V::Int16(70)), ("name", text("Foo"))]);
    t.packet(&apply(30));
    page(&mut t, 0, 0, vec![listing(1, "RMHM", 1)]);
    t.packet(&apply(30));
    t.packet(&apply(30));
    t.packet(&apply(31));
    let ids = |t: &Tcc| find(t, 1, 0).unwrap().applicants.iter().map(|a| a.player_id).collect::<Vec<_>>();
    assert_eq!(ids(&t), [30, 31]);
    let candidate = |id| row([("playerId", V::UInt32(id)), ("class", V::UInt16(0)), ("level", V::UInt16(65)), ("guardId", V::UInt32(1)), ("sectionId", V::UInt32(1)), ("name", text("Bar"))]);
    t.packet(&testing::packet("S_SHOW_CANDIDATE_LIST", 0, [("candidates", V::Array(vec![candidate(32), candidate(31)]))]));
    assert_eq!(ids(&t), [31, 32]);
}
#[test]
fn unwanted_words_keep_listings_out() {
    let mut t = tcc();
    page(&mut t, 0, 0, vec![listing(10, "Selling clears", 1), listing(11, "RMHM", 1)]);
    add_word(&mut t, " selling ");
    add_word(&mut t, "selling");
    assert_eq!(t.settings.lfg_window_settings.blacklisted_words, ["selling"]);
    filter_changed(&mut t);
    assert_eq!(order(&t), [11]);
    page(&mut t, 0, 0, vec![listing(10, "Selling clears", 1), listing(11, "RMHM", 1)]);
    assert_eq!((order(&t), t.lfg.total), (vec![11], 2));
    remove_word(&mut t, "selling");
    assert!(t.settings.lfg_window_settings.blacklisted_words.is_empty());
}
