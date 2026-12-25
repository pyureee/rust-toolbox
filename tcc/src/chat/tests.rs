use super::*;
use crate::{db::{self, SystemMessageData}, game::{Character, Server}, settings::TabInfo, testing::{self, packet, row}, Action, GameAction, HttpRequest, WindowId};
use std::sync::Arc;
use toolbox_core::codec::FieldValue as V;

type Field = (&'static str, V);
fn s(value: &str) -> V { V::String(value.into()) }
fn send(t: &mut Tcc, name: &'static str, fields: impl IntoIterator<Item = Field>) { let now = t.now; t.packet(&packet(name, now, fields)); }
fn wait(t: &mut Tcc, ms: i64) { let now = t.now + ms; t.tick(now); }

thread_local! { static FOLDER: tempfile::TempDir = tempfile::tempdir().unwrap(); }
/// The first start makes a chat window and saves it, so these tests need a folder of their own.
fn tcc() -> Tcc {
    let mut t = testing::tcc();
    t.folder = FOLDER.with(|folder| folder.path().into());
    let db = Arc::make_mut(&mut t.db);
    for (id, name, grade) in [(89607, "Blade", RareGrade::Superior), (7, "Potion", RareGrade::Uncommon)] {
        db.items.insert(id, db::Item { id, name: name.into(), grade, exp_id: 0, cooldown: 0, icon: String::new() });
    }
    db.monsters.insert((26, 5001), db::Monster { zone: 26, template: 5001, name: "Ortan".into(), max_hp: 1, is_boss: true, is_hidden: false, species: Species::Unknown });
    db.regions.extend([(213, "Val Tirkai".to_owned()), (10, "Arcadia".into()), (11, "Velika".into())]);
    db.social.insert(3, "{Name} dances.".into());
    db.quests.insert(5, "A quest".into());
    let section = db::Section { id: 7, name_id: 11, ..Default::default() };
    let guard = db::Guard { id: 2, name_id: 10, sections: [(7, section)].into(), ..Default::default() };
    db.worlds.insert(1, db::World { id: 1, guards: [(2, guard)].into(), ..Default::default() });
    db.servers.push(Server { id: 9, name: "Other".into(), region: "EU".into() });
    t.settings.mention_mode = MentionMode::Current;
    t.game.me.name = "Hero".into();
    (t.game.me.entity_id, t.game.me.server_id, t.game.me.level) = (77, 1, 65);
    wait(&mut t, 0);
    assert!(t.settings.chat_enabled(), "the first start makes a window");
    t.take_dirty();
    t
}
fn template(t: &mut Tcc, name: &str, text: &str, channel: ChatChannel) {
    Arc::make_mut(&mut t.db).messages.insert(name.into(), SystemMessageData { template: text.into(), channel: channel.id() });
}
fn say(t: &mut Tcc, channel: ChatChannel, author: &str, text: &str) {
    send(t, "S_CHAT", [("channel", V::Int32(channel.id())), ("gameId", V::UInt64(5)), ("gm", V::Bool(false)), ("name", s(author)), ("message", s(text))]);
}
fn texts(t: &Tcc) -> Vec<&str> { t.chat.messages.iter().map(|m| m.plain.as_str()).collect() }
fn pieces(message: &ChatMessage) -> Vec<(&str, &str)> { message.pieces.iter().map(|p| (p.text.as_str(), p.color.as_str())).collect() }

#[test]
fn a_message_is_taken_apart() {
    let mut t = tcc();
    let raw = "<FONT>Hi &lt;3 HERO </FONT><FONT COLOR='#F93ECE'><ChatLinkAction param=\"1#####89607@55@Foo\">&lt;Blade&gt;</ChatLinkAction></FONT>";
    say(&mut t, ChatChannel::Say, "Foo", raw);
    let m = &t.chat.messages[0];
    assert_eq!((m.author.as_str(), m.plain.as_str(), m.contains_player_name), ("Foo", "Hi <3 HERO <Blade>", true));
    assert_eq!(pieces(m), [("Hi <3 HERO ", ""), ("<Blade>", "F28730")]);
    assert_eq!(m.pieces[1].kind, PieceKind::Link("1#####89607@55@Foo".into()));
    // The point on the map is named by its region and section; an unknown one keeps its text.
    let map = |at: &str| format!("<FONT COLOR='#1'><ChatLinkAction param=\"3#####{at}@7001@1,2,3\">map</ChatLinkAction></FONT>");
    assert_eq!(create(&mut t, ChatChannel::Say, "Foo", &map("1_2_9")).plain, "<Arcadia - Velika>");
    assert_eq!(create(&mut t, ChatChannel::Say, "Foo", &map("1_2_999")).plain, "map");
    assert_eq!(create(&mut t, ChatChannel::Emote, "Foo", "@social:3").plain, "Foo dances.");
    assert_eq!(create(&mut t, ChatChannel::Emote, "Foo", "waves").plain, "Foo waves");
    assert_eq!(create(&mut t, ChatChannel::Greet, "Foo", "<b> &amp;").plain, "<b> &");
}
#[test]
fn addresses_and_gold_are_pieces() {
    let mut t = tcc();
    let m = create(&mut t, ChatChannel::Say, "Foo", "see https://a.com/?x=1 or discord.gg/abc");
    assert_eq!(m.pieces.iter().map(|p| p.kind.clone()).collect::<Vec<_>>(),
        [PieceKind::Text, PieceKind::Url("https://a.com/?x=1".into()), PieceKind::Text, PieceKind::Url("https://discord.gg/abc".into())]);
    say(&mut t, ChatChannel::Global, "Foo", "<FONT>WTS Blade 15k or 500g ok</FONT>");
    let m = &t.chat.messages[0];
    assert_eq!((m.channel, m.plain.as_str()), (ChatChannel::TradeRedirect, "WTS Blade 15k or 500g ok"));
    let gold = |gold| PieceKind::Money(Money { gold, silver: 0, copper: 0 });
    assert_eq!(m.pieces.iter().map(|p| p.kind.clone()).collect::<Vec<_>>(), [PieceKind::Text, gold(15_000), PieceKind::Text, gold(500), PieceKind::Text]);
    assert_eq!(create(&mut t, ChatChannel::Say, "Foo", "15k").pieces[0].kind, PieceKind::Text);
}
#[test]
fn templates_become_messages() {
    let mut t = tcc();
    let mut make = |template: &str, parameters: &str| create_system(&mut t, parameters, &SystemMessageData { template: template.into(), channel: 302 }, ChatChannel::System, "System");
    let m = make("<font color='#cccccc'>{UserName} got {ItemName}{@select:{Amount}/s//s}.</font><BR>Next", "@1\u{b}UserName\u{b}Foo\u{b}ItemName\u{b}@item:89607?dbid:5?enchantCount:9\u{b}Amount\u{b}2");
    assert_eq!(m.plain, "Foo got <+9 Blade>s.\nNext");
    assert_eq!(m.pieces[2], Piece { kind: PieceKind::Link("1#####89607@5".into()), text: "<+9 Blade>s".into(), color: "EEBE00".into(), ..Piece::default() });
    assert!(m.pieces.last().unwrap().new_line && !m.pieces[0].new_line);
    let m = make("Paid {Money@money}", "@1\u{b}Money\u{b}1020003");
    assert_eq!((m.channel, m.plain.as_str()), (ChatChannel::Money, "Paid 102g 3c"));
    assert_eq!(make("{a} {b} {c} {d}", "@1\u{b}a\u{b}@creature:26#5001\u{b}b\u{b}@rgn:213\u{b}c\u{b}@quest:5\u{b}d\u{b}@quest:6").plain, "Ortan Val Tirkai A quest 6");
    let m = make("<font color='#ff0000'>Only text {x}</font>", "@1");
    assert_eq!((m.plain.as_str(), m.raw.as_str(), m.pieces[0].color.as_str()), ("Only text {x}", "Only text {x}", "ff0000"));
    assert_eq!(make("<img src='img://__Icon_Items.A'>x", "@1\u{b}a\u{b}b").pieces[0].kind, PieceKind::Icon("icon_items.a".into()));
}
#[test]
fn filters_stop_blocked_and_repeated_messages() {
    let mut t = tcc();
    t.game.block_list.push("Bad".into());
    say(&mut t, ChatChannel::Say, "Bad", "hello");
    for _ in 0..3 { say(&mut t, ChatChannel::Say, "Foo", "spam"); }
    say(&mut t, ChatChannel::Say, "Bar", "spam");
    for _ in 0..2 { say(&mut t, ChatChannel::Party, "Foo", "again"); }
    say(&mut t, ChatChannel::Say, "Foo", "spam");
    assert_eq!(texts(&t), ["spam", "again", "again", "spam", "spam"], "only the last two are compared");
    t.settings.max_messages = 3;
    say(&mut t, ChatChannel::Say, "Foo", "new");
    assert_eq!(texts(&t), ["new", "spam", "again"]);
    t.settings.set_chat_enabled(false);
    say(&mut t, ChatChannel::Say, "Foo", "off");
    assert_eq!(t.chat.messages.len(), 3);
}
#[test]
fn waiting_messages_come_in_when_reading_ends() {
    let mut t = tcc();
    say(&mut t, ChatChannel::Say, "Foo", "1");
    pause_window(&mut t, 0, true);
    for text in ["2", "3", "4", "4"] { say(&mut t, ChatChannel::Say, "Foo", text); }
    assert_eq!((texts(&t), t.chat.queue.len()), (vec!["1"], 3));
    take_from_queue(&mut t, 1);
    assert_eq!(texts(&t), ["2", "1"]);
    assert!(find(&t, t.chat.queue[0].id).is_some());
    set_paused(&mut t, false);
    assert_eq!((texts(&t), t.chat.queue.len(), t.chat.windows[0].paused), (vec!["4", "3", "2", "1"], 0, false));
    clear(&mut t);
    assert!(t.chat.messages.is_empty());
}
#[test]
fn tabs_show_what_their_filters_let_through() {
    let mut t = tcc();
    let m = ChatMessage { channel: ChatChannel::Guild, author: "Foo".into(), plain: "Need a Tank".into(), ..ChatMessage::default() };
    let tab = |change: &dyn Fn(&mut TabInfo)| { let mut tab = TabInfo::default(); change(&mut tab); shows(&tab, &m) };
    assert!(tab(&|_| {}) && tab(&|x| x.showed_channels = vec![ChatChannel::Guild]) && tab(&|x| x.showed_keywords = vec!["x".into(), "tank".into()]));
    assert!(!tab(&|x| x.showed_channels = vec![ChatChannel::Say]) && !tab(&|x| x.hidden_channels = vec![ChatChannel::Guild]));
    assert!(!tab(&|x| x.showed_authors = vec!["Bar".into()]) && !tab(&|x| x.hidden_authors = vec!["Foo".into()]));
    assert!(!tab(&|x| x.showed_keywords = vec!["heal".into()]) && !tab(&|x| x.hidden_keywords = vec!["x".into(), "TANK".into()]));

    // A mention is marked in every tab that shows it, and in none once it was looked at.
    say(&mut t, ChatChannel::Guild, "Foo", "hey hero");
    let id = t.chat.messages[0].id;
    let marked = |t: &Tcc| t.chat.windows[0].tabs.iter().map(|tab| tab.important.len()).collect::<Vec<_>>();
    assert_eq!(marked(&t), [1, 1, 0, 0, 0]);
    windows::remove_important(&mut t, id);
    assert_eq!(marked(&t), [0; 5]);
    // A message no open tab shows redraws nothing.
    t.take_dirty();
    t.say("System only");
    assert!(!t.is_dirty());
    windows::select_tab(&mut t, 0, 4);
    t.take_dirty();
    t.say("Now shown");
    assert_eq!(t.take_dirty(), Some([WindowId::Chat(0)].into()));
    windows::toggle_pin(&mut t, 0, id);
    assert_eq!(t.chat.windows[0].tabs[4].pinned, Some(id));
    t.settings.max_messages = 1;
    t.say("Pushes the pinned one out");
    assert_eq!(t.chat.windows[0].tabs[4].pinned, None);
}
#[test]
fn windows_fade_and_collapse() {
    let mut t = tcc();
    wait(&mut t, 9_000);
    assert!(t.chat.windows[0].visible);
    windows::set_mouse_over(&mut t, 0, true);
    wait(&mut t, 20_000);
    assert!(t.chat.windows[0].visible);
    windows::set_mouse_over(&mut t, 0, false);
    wait(&mut t, 10_000);
    assert!(!t.chat.windows[0].visible);
    say(&mut t, ChatChannel::Say, "Foo", "back");
    assert!(t.chat.windows[0].visible);
    assert!(!t.chat.windows[0].collapsed);
    t.event(Event::InGameUi(false));
    assert!(t.chat.windows[0].collapsed);
    t.event(Event::InGameChat(true));
    assert!(!t.chat.windows[0].collapsed);
    t.edit_settings(|s| s.chat_windows_settings[0].stays_collapsed = true);
    t.event(Event::InGameChat(true));
    assert_eq!((t.chat.windows[0].collapsed, t.settings.chat_windows_settings[0].h), (true, windows::COLLAPSED_HEIGHT));
    t.edit_settings(|s| s.chat_windows_settings.push(windows::new_window(0., 0., vec![TabInfo::default()])));
    assert_eq!((t.chat.windows.len(), t.chat.windows[1].tabs.len()), (2, 1));
}
#[test]
fn private_channels_get_what_came_before_them() {
    let mut t = tcc();
    let from_mod = |message: &str| Event::ChatMessage { author: "undefined".into(), channel: 50, message: message.into() };
    t.event(from_mod("early"));
    assert!(t.chat.messages.is_empty());
    send(&mut t, "S_JOIN_PRIVATE_CHANNEL", [("index", V::Int32(7)), ("channelId", V::Int32(50)), ("name", s("toolbox"))]);
    t.event(from_mod("late <font color='#112233'>x</font>"));
    assert_eq!(texts(&t), ["late x", "early"]);
    assert_eq!((t.chat.messages[0].channel, t.chat.messages[0].author.as_str(), pieces(&t.chat.messages[0])), (ChatChannel::Private8, "System", vec![("late ", ""), ("x", "112233")]));
    send(&mut t, "S_JOIN_PRIVATE_CHANNEL", [("index", V::Int32(1)), ("channelId", V::Int32(60)), ("name", s("Global.EU"))]);
    let line = |id| [("channel", V::UInt32(id)), ("authorID", V::UInt64(1)), ("authorName", s("Foo")), ("message", s("hi"))];
    send(&mut t, "S_PRIVATE_CHAT", line(60));
    send(&mut t, "S_PRIVATE_CHAT", line(50));
    assert_eq!((t.chat.messages.len(), t.chat.messages[0].channel), (3, ChatChannel::Private2));
    send(&mut t, "S_LEAVE_PRIVATE_CHANNEL", [("channelId", V::Int32(60))]);
    assert!(!t.chat.private_channels[1].joined && t.chat.private_channels[7].joined);
}
#[test]
fn whispers_and_players_of_other_servers() {
    let mut t = tcc();
    let whisper = |from, to| [("gameId", V::UInt64(1)), ("gm", V::Bool(true)), ("name", s(from)), ("recipient", s(to)), ("message", s("<FONT>hi</FONT>")), ("senderServerId", V::UInt32(9))];
    send(&mut t, "S_WHISPER", whisper("Hero", "Foo"));
    send(&mut t, "S_WHISPER", whisper("Foo", "Hero"));
    let m = &t.chat.messages[0];
    assert_eq!((m.channel, m.author.as_str(), m.shown_author.as_str(), m.is_gm), (ChatChannel::ReceivedWhisper, "Foo", "Foo@(EU)-Other", true));
    assert_eq!(m.pieces[0].color, "FFB033");
    assert_eq!((t.chat.messages[1].channel, t.chat.messages[1].author.as_str()), (ChatChannel::SentWhisper, "Foo"));
    assert_eq!(t.chat.windows[0].tabs[3].important.len(), 1);
}
#[test]
fn translations_join_their_original() {
    let mut t = tcc();
    say(&mut t, ChatChannel::Say, "Foo", "<FONT>ciao</FONT>");
    say(&mut t, ChatChannel::Say, "Bar", "<FONT>other</FONT>");
    let translated = |t: &mut Tcc, author: &str| t.event(Event::TranslatedMessage { author: author.into(), channel: 0, message: "<FONT>(Translated) hello</FONT>".into(), gm: false });
    translated(&mut t, "Foo");
    assert_eq!(t.chat.messages.len(), 2);
    let m = &t.chat.messages[1];
    let (first, second) = m.sides(TranslationMode::MergedTranslationFirst);
    assert_eq!((first.plain.as_str(), second.unwrap().plain.as_str()), ("hello", "ciao"));
    assert_eq!(m.sides(TranslationMode::MergedOriginalFirst).0.plain, "ciao");
    translated(&mut t, "Nobody");
    assert_eq!(texts(&t)[0], "(Translated) hello");
    t.settings.translation_mode = TranslationMode::Separated;
    translated(&mut t, "Bar");
    assert_eq!((t.chat.messages.len(), t.chat.messages[0].author.as_str()), (4, "Bar"));
}
#[test]
fn offers_applications_and_parties() {
    let mut t = tcc();
    send(&mut t, "S_TRADE_BROKER_DEAL_SUGGESTED", [("playerId", V::UInt32(1)), ("listing", V::UInt32(2)), ("item", V::Int32(7)), ("amount", V::Int64(3)),
        ("sellerPrice", V::Int64(20_000)), ("offeredPrice", V::Int64(10_101)), ("name", s("Foo"))]);
    let m = &t.chat.messages[0];
    let Body::Broker { item, offered_price, handled: false, .. } = &m.body else { panic!() };
    assert_eq!((m.plain.as_str(), item[0].color.as_str(), offered_price.to_string().as_str()), ("<Potion>", "4DCB30", "1g 1s 1c"));
    let id = m.id;
    set_handled(&mut t, id);
    assert!(matches!(t.chat.messages[0].body, Body::Broker { handled: true, .. }));
    send(&mut t, "S_OTHER_USER_APPLY_PARTY", [("pid", V::Int32(4)), ("class", V::Int16(6)), ("level", V::Int16(70)), ("name", s("Healer"))]);
    assert_eq!(t.chat.messages[0].body, Body::Apply { player_id: 4, server_id: 0, class: Class::Priest, level: 70, handled: false });

    t.settings.disable_lfg_chat_messages = false;
    let party = |text| [("id", V::Int32(9)), ("raid", V::Byte(0)), ("name", s("Lead")), ("message", s(text))];
    send(&mut t, "S_PARTY_MATCH_LINK", party("wts stuff"));
    assert!(t.chat.lfgs.is_empty());
    send(&mut t, "S_PARTY_MATCH_LINK", party("RKH &lt;fast&gt;"));
    assert_eq!((t.chat.messages[0].plain.as_str(), t.chat.lfgs[0].dungeon.as_str()), ("RKH <fast>", "RKH"));
    let members = [true, false].map(|leader| row([("playerId", V::UInt32(if leader { 9 } else { 8 })), ("unk5", V::Byte(leader.into()))]));
    send(&mut t, "S_PARTY_MEMBER_INFO", [("members", V::Array(members.into()))]);
    assert_eq!(t.chat.lfgs[0].members, 2);
    // Its listing is looked for a while.
    assert_eq!(t.chat.unlinked.len(), 1);
    t.lfg.listings.push(crate::lfg::Listing { leader_id: 9, leader_name: "Lead".into(), ..Default::default() });
    assert!(listing_of(&t, &t.chat.messages[0]).is_some());
    wait(&mut t, 1500);
    assert!(t.chat.unlinked.is_empty());
    wait(&mut t, LFG_MS);
    assert!(t.chat.lfgs.is_empty());
}
#[test]
fn damage_and_experience() {
    let mut t = tcc();
    template(&mut t, "TCC_DAMAGE_RECEIVED_CRIT", "{Amount} ({Perc}) from {Source}", ChatChannel::Damage);
    t.game.nearby_npcs.insert(5, "Ortan".into());
    let hit = |source: u64, diff: i64| [("target", V::UInt64(77)), ("source", V::UInt64(source)), ("diff", V::Int64(diff)), ("curHp", V::Int64(900)), ("maxHp", V::Int64(1000)), ("crit", V::Byte(1))];
    for (source, diff) in [(5, -125), (5, 10), (6, -5), (77, -5), (0, -5)] { send(&mut t, "S_CREATURE_CHANGE_HP", hit(source, diff)); }
    assert_eq!((texts(&t), t.chat.messages[0].channel), (vec!["125 (12.50%) from Ortan"], ChatChannel::Damage));
    let xp = |rest| [("gainedXp", V::UInt64(1_234_567)), ("usedRestBonusXp", V::UInt64(rest)), ("levelXp", V::UInt64(5_000_000)), ("totalLevelXp", V::UInt64(10_000_000))];
    send(&mut t, "S_PLAYER_CHANGE_EXP", xp(567));
    assert_eq!(texts(&t)[0], "You gained 1,234,000 + 567 (12.346%) XP. Total: 50.000%.");
    t.game.me.level = 70;
    send(&mut t, "S_PLAYER_CHANGE_EXP", xp(0));
    assert_eq!(t.chat.messages.len(), 2);
}
#[test]
fn the_number_is_read_like_from_the_whole_list_of_names() {
    for (raw, number) in [("@123\u{b}a\u{b}b", Some(123)), ("@ 7 ", Some(7)), ("@+7", Some(7)), ("@65535", Some(65535)), ("@65536", None), ("@-1", None),
        ("@7?SMT_X\u{b}a", None), ("@", None), ("", None), ("7", None), ("@SMT_X", None)] { assert_eq!(system::number(raw), number, "{raw}"); }
}
#[test]
fn system_messages_find_their_name_and_channel() {
    let mut t = tcc();
    t.game.message_names = Arc::new([(123, "SMT_ACCEPT_QUEST".to_owned()), (124, "SMT_FIELD_EVENT_REWARD_AVAILABLE".into())].into());
    template(&mut t, "SMT_ACCEPT_QUEST", "Got {QuestName}", ChatChannel::System);
    template(&mut t, "SMT_FIELD_EVENT_REWARD_AVAILABLE", "Cleared", ChatChannel::System);
    for raw in ["@123\u{b}QuestName\u{b}@quest:5", "@999\u{b}a\u{b}b", "", "@", "x", "@124", "@7?SMT_ACCEPT_QUEST\u{b}QuestName\u{b}B"] { system::analyze_raw(&mut t, raw); }
    assert_eq!((texts(&t), t.chat.messages[0].channel), (vec!["Got B", "Got A quest"], ChatChannel::Quest));
    t.settings.user_excluded_sys_msg.push("SMT_ACCEPT_QUEST".into());
    system::analyze_raw(&mut t, "@123\u{b}QuestName\u{b}@quest:5");
    assert_eq!(t.chat.messages.len(), 2);
    // TCC counts the guardian missions itself.
    t.game.account.characters.push(Character { id: 1, ..Character::default() });
    t.game.account.log_in(1);
    for cleared in [5, 100] {
        t.game.account.current_mut().unwrap().guardian_info.cleared = cleared;
        system::analyze(&mut t, "@0", "SMT_FIELD_EVENT_REWARD_AVAILABLE");
    }
    assert_eq!(&texts(&t)[..2], ["Cleared (100/100)", "Cleared (5/100)"]);
    assert!(t.chat.messages[0].contains_player_name && !t.chat.messages[1].contains_player_name);
    template(&mut t, "SMT_FRIEND_IS_CONNECTED", "{UserName} is here", ChatChannel::System);
    system::analyze(&mut t, "@0\u{b}UserName\u{b}Pal", "SMT_FRIEND_IS_CONNECTED");
    assert_eq!((t.chat.messages[0].author.as_str(), t.chat.messages[0].channel), ("Pal", ChatChannel::Friend));
    template(&mut t, "SMT_BATTLE_PARTY_DIE", "<font color='#ff0000'>{PartyPlayerName}</font> died", ChatChannel::System);
    system::analyze(&mut t, "@0\u{b}PartyPlayerName\u{b}Pal", "SMT_BATTLE_PARTY_DIE");
    assert_eq!((texts(&t)[0], t.chat.messages[0].channel), ("Pal died", ChatChannel::Death));
}
#[test]
fn some_system_messages_do_more() {
    let mut t = tcc();
    let web = |t: &mut Tcc| t.take_actions().into_iter().filter(|a| matches!(a, Action::Http { .. })).count();
    (t.settings.webhook_enabled_field_boss, t.settings.webhook_url_field_boss) = (true, "https://discord.com/x".into());
    template(&mut t, "SMT_FIELDBOSS_APPEAR", "{npcName} in {regionName}", ChatChannel::WorldBoss);
    // The notification and the message to Discord come without the chat, too.
    t.settings.set_chat_enabled(false);
    web(&mut t);
    system::analyze(&mut t, "@4157\u{b}regionName\u{b}@rgn:213\u{b}npcName\u{b}@creature:26#5001", "SMT_FIELDBOSS_APPEAR");
    let shown = |t: &Tcc| t.notifications.shown.iter().chain(&t.notifications.queue).any(|n| n.title == "Field Boss" && n.text == "Ortan in Val Tirkai");
    assert!(shown(&t) && t.chat.messages.is_empty());
    let asked: Vec<HttpRequest> = t.take_actions().into_iter().filter_map(|a| if let Action::Http { request, .. } = a { Some(request) } else { None }).collect();
    assert_eq!(asked.len(), 1);
    t.settings.set_chat_enabled(true);

    template(&mut t, "SMT_GQUEST_URGENT_NOTIFY", "BAM", ChatChannel::GuildNotice);
    system::analyze(&mut t, "@0\u{b}a\u{b}b", "SMT_GQUEST_URGENT_NOTIFY");
    assert_eq!((t.daily.guild_bam, web(&mut t)), (Some(t.now), 1));

    template(&mut t, "SMT_GRANT_DUNGEON_COOLTIME_AND_COUNT", "Entered {DungeonName}", ChatChannel::System);
    t.game.account.characters.push(Character { id: 1, ..Character::default() });
    t.game.account.log_in(1);
    let list = |t: &mut Tcc| std::mem::take(&mut t.game.account.current_mut().unwrap().dungeon_info.dungeon_list);
    t.game.account.current_mut().unwrap().dungeon_info.dungeon_list.push(crate::game::DungeonCooldown { id: 9781, entries: 2, ..Default::default() });
    system::analyze(&mut t, "@0\u{b}DungeonName\u{b}@dungeon:9781", "SMT_GRANT_DUNGEON_COOLTIME_AND_COUNT");
    assert_eq!((list(&mut t)[0].entries, texts(&t)[0]), (1, "Entered 9781"));

    template(&mut t, "SMT_CHAT_LINKTEXT_DISCONNECT", "Gone", ChatChannel::System);
    t.chat.lfgs = vec![Lfg { id: 1, ..Lfg::default() }, Lfg { id: 2, ..Lfg::default() }];
    t.chat.last_clicked_lfg = Some(1);
    system::analyze(&mut t, "@0", "SMT_CHAT_LINKTEXT_DISCONNECT");
    assert_eq!((t.chat.lfgs.len(), t.chat.lfgs[0].id, t.chat.last_clicked_lfg), (1, 2, None));
    assert!(!t.take_actions().contains(&Action::Game(GameAction::RemoveListing)));
}
