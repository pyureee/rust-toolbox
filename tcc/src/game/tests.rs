use super::*;
use crate::{db, testing::{self, packet, row}, Action};
use toolbox_core::codec::FieldValue as V;

type Field = (&'static str, V);
fn text(value: &str) -> V { V::String(value.into()) }
fn send(t: &mut Tcc, name: &'static str, fields: impl IntoIterator<Item = Field>) { let now = t.now; t.packet(&packet(name, now, fields)); }
fn wait(t: &mut Tcc, ms: i64) { let now = t.now + ms; t.tick(now); }

thread_local! { static FOLDER: tempfile::TempDir = tempfile::tempdir().unwrap(); }
/// Leaving the game saves the settings, so these tests need a folder of their own.
fn tcc() -> Tcc {
    let mut t = testing::tcc();
    t.folder = FOLDER.with(|folder| folder.path().into());
    t
}
const ME: u64 = 77;
fn user_list(t: &mut Tcc) {
    let character = |id: u32, name: &str, class: i32, position: i32| row([("id", V::UInt32(id)), ("name", text(name)), ("class", V::Int32(class)),
        ("position", V::Int32(position)), ("level", V::Int32(70)), ("laurel", V::Int32(3)), ("guildName", text("Guild"))]);
    send(t, "S_GET_USER_LIST", [("characters", V::Array(vec![character(2, "Second", 6, 2), character(1, "First", 4, 1)]))]);
}
fn log_in_as(t: &mut Tcc, id: u32, name: &str, template: i32) {
    send(t, "S_LOGIN", [("name", text(name)), ("templateId", V::Int32(template)), ("gameId", V::UInt64(ME)), ("serverId", V::UInt32(2800)),
        ("playerId", V::UInt32(id)), ("level", V::UInt16(70)), ("alive", V::Bool(true))]);
    send(t, "S_LOAD_TOPO", [("zone", V::Int32(7001))]);
    send(t, "S_SPAWN_ME", [("gameId", V::UInt64(ME)), ("alive", V::Bool(true))]);
}
fn member(id: u32, name: &str) -> V {
    row([("serverId", V::UInt32(2800)), ("playerId", V::UInt32(id)), ("name", text(name)), ("class", V::UInt32(1)), ("online", V::Bool(true)),
        ("gameId", V::UInt64(id as u64 + 1000))])
}
fn party(t: &mut Tcc, leader: u32, raid: bool, members: Vec<V>) {
    let leader = row([("serverId", V::UInt32(2800)), ("playerId", V::UInt32(leader))]);
    send(t, "S_PARTY_MEMBER_LIST", [("leader", leader), ("raid", V::Bool(raid)), ("members", V::Array(members))]);
}
fn hp(t: &mut Tcc, target: u64, hp: u64, max: u64) {
    send(t, "S_CREATURE_CHANGE_HP", [("curHp", V::UInt64(hp)), ("maxHp", V::UInt64(max)), ("target", V::UInt64(target))]);
}
/// Everything the other parts are told while `run` runs, in order.
fn told(t: &mut Tcc, run: impl FnOnce(&mut Tcc)) -> Vec<Event> {
    HEARD.with(|heard| heard.borrow_mut().clear());
    run(t);
    HEARD.with(|heard| std::mem::take(&mut *heard.borrow_mut()))
}
thread_local! { static HEARD: std::cell::RefCell<Vec<Event>> = const { std::cell::RefCell::new(vec![]) }; }
pub(super) fn hear(event: &Event) { HEARD.with(|heard| heard.borrow_mut().push(event.clone())); }

#[test]
fn a_day_in_the_life() {
    let mut t = tcc();
    let events = told(&mut t, |t| {
        connect(t, Server { id: 2800, name: "The Dream".into(), region: "EU".into() });
        send(t, "C_CHECK_VERSION", []);
        send(t, "C_LOGIN_ARBITER", [("name", text("account")), ("language", V::UInt32(4))]);
        user_list(t);
    });
    assert_eq!(events, [Event::Connected]);
    assert_eq!(t.game.account_name_hash.len(), 64);
    assert_eq!((language(&t), &t.settings.last_account_name_hash), ("EU-EN", &t.game.account_name_hash));
    assert_eq!(t.game.account.characters.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), ["First", "Second"]);

    let events = told(&mut t, |t| log_in_as(t, 1, "First", 10105));
    assert_eq!(events, [Event::ClassChanged(Class::Sorcerer), Event::LoggedIn, Event::Teleported], "the loading screen was on from the start");
    assert_eq!((t.game.me.name.as_str(), t.game.me.class, t.game.me.laurel), ("First", Class::Sorcerer, Laurel::Gold));
    assert_eq!((t.game.server.name.as_str(), t.game.zone), ("The Dream", 7001));
    assert!(t.game.logged && t.game.loading_screen);
    assert_eq!(told(&mut t, |t| wait(t, 1900)), []);
    assert_eq!(told(&mut t, |t| wait(t, 100)), [Event::LoadingScreen(false)]);

    // A fight, a death, a party.
    let events = told(&mut t, |t| {
        hp(t, 5, 50, 100);
        hp(t, 5, 40, 100);
        send(t, "S_USER_STATUS", [("gameId", V::UInt64(ME)), ("status", V::Int32(1))]);
        send(t, "S_START_COOLTIME_SKILL", []);
        send(t, "S_CREATURE_LIFE", [("gameId", V::UInt64(ME)), ("alive", V::Bool(false))]);
        send(t, "S_CREATURE_LIFE", [("gameId", V::UInt64(5)), ("alive", V::Bool(false))]);
    });
    assert_eq!(events, [Event::Encounter(true), Event::Combat(true), Event::SkillStarted, Event::Alive(false)]);
    let events = told(&mut t, |t| {
        party(t, 1, false, vec![member(1, "First"), member(9, "Friend")]);
        party(t, 1, true, vec![member(1, "First"), member(9, "Friend"), member(10, "Third")]);
        send(t, "S_CHANGE_PARTY_MANAGER", [("name", text("Friend"))]);
        send(t, "S_LEAVE_PARTY_MEMBER", [("serverId", V::UInt32(2800)), ("playerId", V::UInt32(10))]);
        send(t, "S_BAN_PARTY_MEMBER", [("serverId", V::UInt32(2800)), ("playerId", V::UInt32(10))]);
    });
    use GroupChange::*;
    assert_eq!(events, [Event::LeaderChanged, Event::Group(Created), Event::Group(Updated), Event::LeaderChanged, Event::Group(Updated)]);
    assert!(t.game.group.is_raid && !t.game.group.am_i_leader("First") && t.game.group.by_name("Friend").unwrap().is_leader);
    assert_eq!(t.game.group.size(), 2);

    // Back to the characters and in with another one: nothing of the first one is left.
    let events = told(&mut t, |t| send(t, "S_RETURN_TO_LOBBY", []));
    assert_eq!(events, [Event::Combat(false), Event::LeaderChanged, Event::Group(Disbanded), Event::LoggedOut]);
    let events = told(&mut t, |t| { user_list(t); log_in_as(t, 2, "Second", 10107); });
    assert_eq!(events, [Event::ClassChanged(Class::Priest), Event::LoggedIn, Event::LoadingScreen(true), Event::Encounter(false), Event::Teleported]);
    assert!(!t.game.group.in_group && t.game.me.is_alive);
    assert_eq!(t.game.account.current().map(|c| c.name.as_str()), Some("Second"));

    assert_eq!(told(&mut t, disconnect), [Event::Disconnected, Event::LoggedOut]);
    assert!(!t.game.logged && t.game.loading_screen && !t.game.connected);
    assert_eq!(told(&mut t, |t| { disconnect(t); wait(t, 5000); }), []);
}
#[test]
fn a_new_zone_starts_the_loading_time_again() {
    let mut t = tcc();
    log_in_as(&mut t, 1, "First", 10105);
    wait(&mut t, 1500);
    send(&mut t, "S_LOAD_TOPO", [("zone", V::Int32(152))]);
    wait(&mut t, 3000);
    assert!(t.game.loading_screen && t.game.civil_unrest_zone());
    send(&mut t, "S_SPAWN_ME", [("alive", V::Bool(true))]);
    wait(&mut t, 2000);
    assert!(!t.game.loading_screen);
}
#[test]
fn only_a_russian_server_changes_the_language() {
    let mut t = tcc();
    connect(&mut t, Server { id: 500, name: "Asura".into(), region: "RU".into() });
    send(&mut t, "C_LOGIN_ARBITER", [("language", V::UInt32(6))]);
    assert_eq!(language(&t), "RU");
    log_in_as(&mut t, 1, "First", 10105);
    assert_eq!((t.daily.region, t.daily.server_offset_minutes), (Region::RU, 180));
    // The game's own language counts more than the server's.
    for (own, wanted) in [("EUR", "EU-EN"), ("RUS", "RU"), ("eur", "EU-EN")] {
        t.game.client_language = own.into();
        send(&mut t, "C_LOGIN_ARBITER", [("language", V::UInt32(6))]);
        assert_eq!(language(&t), wanted, "{own}");
    }
    t.edit_settings(|s| s.language_override = LanguageOverride::JP);
    assert_eq!((language(&t), t.daily.region), ("JP", Region::JP));
}
#[test]
fn stats_reach_the_player_and_the_dashboard() {
    let mut t = tcc();
    user_list(&mut t);
    log_in_as(&mut t, 1, "First", 10105);
    let stats = || [("hp", V::Int64(50)), ("maxHp", V::Int64(200)), ("staminaMax", V::Int32(100)), ("staminaBonus", V::Int32(20)), ("stamina", V::Int32(60)),
        ("critRate", V::Float(100.)), ("critRateBonus", V::Float(23.)), ("defenseMagical", V::Int32(10)), ("defenseMagicalBonus", V::Int32(5)),
        ("itemLevel", V::Float(456.)), ("level", V::UInt16(70)), ("adventureCoins", V::UInt32(300)), ("adventureCoinsMax", V::UInt32(300))];
    assert_eq!(told(&mut t, |t| send(t, "S_PLAYER_STAT_UPDATE", stats())), [Event::CoinsChanged]);
    let me = &t.game.me;
    assert_eq!((me.hp_factor(), me.st_factor(), me.crit_factor, me.magical_resistance), (0.25, 0.5, 123., 15));
    let character = t.game.account.current().unwrap();
    assert_eq!((character.coins, character.item_level_tier()), (300, ItemLevelTier::Tier7));
    // The same again changes nothing and draws nothing.
    t.take_dirty();
    assert_eq!(told(&mut t, |t| send(t, "S_PLAYER_STAT_UPDATE", stats())), []);
    assert!(!t.is_dirty());
}
#[test]
fn dungeon_runs_and_credits_belong_to_the_current_character() {
    let mut t = tcc();
    let dungeon = |id, base, reset_mode| db::Dungeon {
        id, name: "D".into(), short_name: "D".into(), cost: 100, reset_mode, max_base_runs: base, item_level: 0, show: true,
        doubles_on_elite: true, index: 0, icon: String::new(), has_def: true };
    db::edit(&mut t, |db| db.dungeons = [(1, dungeon(1, 2, ResetMode::Daily)), (2, dungeon(2, 1, ResetMode::Weekly))].into());
    send(&mut t, "S_ACCOUNT_PACKAGE_LIST", [("accountBenefits", V::Array(vec![row([("packageId", V::UInt32(433))])]))]);
    user_list(&mut t);
    log_in_as(&mut t, 1, "First", 10105);
    let run = |id: u32, day: i16, week: i16| row([("id", V::UInt32(id)), ("entriesDay", V::Int16(day)), ("entriesWeek", V::Int16(week))]);
    send(&mut t, "S_DUNGEON_COOL_TIME_LIST", [("dungeons", V::Array(vec![run(1, 3, -1), run(3, -1, 5), run(4, -1, -1)]))]);
    let runs = |t: &Tcc| t.game.account.current().unwrap().dungeon_info.dungeon_list.iter().map(|d| (d.id, d.entries)).collect::<Vec<_>>();
    assert_eq!(runs(&t), [(1, 3), (2, 2), (3, 5)]);
    let db = t.db.clone();
    let info = &mut t.game.account.current_mut().unwrap().dungeon_info;
    info.engage(2, &db, true);
    info.reset_all(ResetMode::Daily, &db, true);
    info.update_available_entries(250, 1000);
    assert_eq!(info.dungeon_list[0].available_entries(&db.dungeons[&1]), 2);
    assert_eq!(info.dungeon_list[1].max_available_entries(&db.dungeons[&2], true), 10);
    assert_eq!(runs(&t), [(1, 4), (2, 1), (3, 5)]);

    let vanguard = |t: &mut Tcc| send(t, "S_AVAILABLE_EVENT_MATCHING_LIST",
        [("unk4", V::UInt32(3)), ("unk8", V::UInt32(5)), ("unk9", V::UInt32(16)), ("vanguardCredits", V::Int32(900))]);
    vanguard(&mut t);
    assert_eq!(t.game.account.current().unwrap().vanguard_info, VanguardInfo::default(), "the first one is the last character's");
    vanguard(&mut t);
    assert_eq!(t.game.account.current().unwrap().vanguard_info, VanguardInfo { credits: 900, dailies_done: 3, weeklies_done: 5, weeklies_max: 16 });
    send(&mut t, "S_UPDATE_NPCGUILD", [("guild", V::Int32(611)), ("credits", V::Int32(42))]);
    assert_eq!(t.game.account.current().unwrap().guardian_info.credits, 42);
}
#[test]
fn friends_announce_themselves_only_after_the_first_update() {
    let friend = |id: u32, name: &str, kind: u32| row([("playerId", V::UInt32(id)), ("name", text(name)), ("type", V::UInt32(kind)), ("class", V::Int32(0))]);
    let news = |id: u32, status: i32| row([("playerId", V::UInt32(id)), ("name", text("Pal")), ("status", V::Int32(status))]);
    let read = |list: &[V]| testing::packet("S_FRIEND_LIST", 0, [("friends", V::Array(list.to_vec()))]);
    let mut friends = FriendList::default();
    friends.set(&read(&[friend(1, "Pal", 0), friend(2, "Asker", 2)]).list("friends"));
    assert!(friends.has("Pal") && !friends.has("Asker"));
    assert!(friends.update(&read(&[news(1, 0)]).list("friends")).is_empty());
    assert!(friends.update(&read(&[news(1, 2), news(7, 0)]).list("friends")).is_empty());
    assert_eq!(friends.update(&read(&[news(1, 0)]).list("friends")), ["Pal"]);
    // The full list keeps who is online and drops who is gone.
    friends.set(&read(&[friend(1, "Pal", 0)]).list("friends"));
    assert_eq!((friends.friends.len(), friends.friends[0].status), (1, FriendStatus::Online));
}
#[test]
fn mentions_follow_the_settings() {
    let mut t = tcc();
    user_list(&mut t);
    log_in_as(&mut t, 1, "First", 10105);
    assert!(is_mention(&t, "hey SECOND!") && !is_mention(&t, "hey you"));
    t.settings.mention_mode = MentionMode::Current;
    assert!(is_mention(&t, "first") && !is_mention(&t, "second"));
    t.settings.mention_mode = MentionMode::Disabled;
    assert!(!is_mention(&t, "first"));
    t.chat.private_channels[6].name = "Global.EU".into();
    assert_eq!([ChatChannel::Private7, ChatChannel::RaidLeader, ChatChannel::Say].map(|c| channel_name(&t, c)), ["Global.EU", "Leader", "Say"]);
}
#[test]
fn a_guild_logo_is_a_palette_and_pixels() {
    let mut bytes = vec![0; 0x14];
    bytes.extend([1, 2, 3, 200, 100, 50]);
    bytes.extend([0; 4]);
    bytes.extend((0..64 * 64).map(|n| (n % 3) as u8));
    let logo = GuildLogo::read(&bytes).unwrap();
    assert_eq!(logo.rgba.len(), 64 * 64 * 4);
    assert_eq!(logo.rgba[..12], [1, 2, 3, 255, 200, 100, 50, 255, 0, 0, 0, 255]);
    assert_eq!(GuildLogo::read(&bytes[..100]), None);
}
#[test]
fn guardian_missions_change_the_fps_only_when_wanted() {
    let mut t = tcc();
    let commands = |t: &mut Tcc, name| { send(t, name, []); t.take_actions().into_iter().filter(|a| matches!(a, Action::Game(_))).collect::<Vec<_>>() };
    assert_eq!(commands(&mut t, "S_FIELD_EVENT_ON_ENTER"), [Action::Game(GameAction::Command("fps mode 3".into()))]);
    assert_eq!(commands(&mut t, "S_FIELD_EVENT_ON_LEAVE"), [Action::Game(GameAction::Command("fps mode 1".into()))]);
    t.settings.fps_at_guardian = false;
    assert!(commands(&mut t, "S_FIELD_EVENT_ON_ENTER").is_empty());
}
