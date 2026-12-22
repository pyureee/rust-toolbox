//! The player, the party, the guild and everything else TCC knows about the running game (`Game.cs`).
//!
//! This module sees each packet before all others and brings `t.game` up to date; what follows from it
//! is told with events. It also does all that `Game.cs` does with chat and system packets (mentions,
//! handing system messages to `chat::system`), so the chat itself must not do those again. Two things of
//! `Game.cs` are elsewhere: effects and shields of the player in `buffs`, shared webhooks in `interop::firebase`.
use crate::{abnormality::AbnormalityDuration, chat, dashboard, enums::*, interop::discord, notifications, packet::{Packet, Read},
    settings, text, Event, GameAction, Module, Tcc, UiAction, WindowId};
use sha2::{Digest, Sha256};
use std::{collections::{BTreeMap, HashMap}, sync::Arc};

pub mod account;
pub mod daily;
pub mod ep;
pub mod user;
pub use account::*;
pub use user::*;

pub const MODULE: Module = Module {
    packets: &[
        "C_CHECK_VERSION", "C_LOGIN_ARBITER", "S_GET_USER_LIST", "S_LOGIN", "S_RETURN_TO_LOBBY", "S_LOAD_TOPO", "S_SPAWN_ME",
        "S_PLAYER_STAT_UPDATE", "S_CREATURE_LIFE", "S_CREATURE_CHANGE_HP", "S_PLAYER_CHANGE_MP", "S_PLAYER_CHANGE_STAMINA", "S_USER_STATUS",
        "S_BOSS_GAGE_INFO", "S_START_COOLTIME_SKILL", "S_START_COOLTIME_ITEM", "S_RESET_EP_PERK", "S_LEARN_EP_PERK", "S_LOAD_EP_INFO",
        "S_SPAWN_NPC", "S_DESPAWN_NPC", "S_SPAWN_USER", "S_DESPAWN_USER",
        "S_PARTY_MEMBER_LIST", "S_LEAVE_PARTY", "S_BAN_PARTY", "S_CHANGE_PARTY_MANAGER", "S_LEAVE_PARTY_MEMBER", "S_BAN_PARTY_MEMBER",
        "S_GUILD_MEMBER_LIST", "S_CHANGE_GUILD_CHIEF", "S_NOTIFY_GUILD_QUEST_URGENT", "S_GET_USER_GUILD_LOGO",
        "S_FRIEND_LIST", "S_UPDATE_FRIEND_INFO", "S_CHANGE_FRIEND_STATE", "S_NOTIFY_TO_FRIENDS_WALK_INTO_SAME_AREA", "S_USER_BLOCK_LIST",
        "S_ACCOUNT_PACKAGE_LIST", "S_NPCGUILD_LIST", "S_UPDATE_NPCGUILD", "S_AVAILABLE_EVENT_MATCHING_LIST", "S_DUNGEON_COOL_TIME_LIST",
        "S_DUNGEON_CLEAR_COUNT_LIST", "S_FIELD_POINT_INFO", "S_FIELD_EVENT_ON_ENTER", "S_FIELD_EVENT_ON_LEAVE",
        "S_CHAT", "S_PRIVATE_CHAT", "S_WHISPER", "S_SYSTEM_MESSAGE", "S_SYSTEM_MESSAGE_LOOT_ITEM", "S_ACCOMPLISH_ACHIEVEMENT",
        "S_FIN_INTER_PARTY_MATCH", "S_BATTLE_FIELD_ENTRANCE_INFO", "S_BEGIN_THROUGH_ARBITER_CONTRACT", "S_TRADE_BROKER_DEAL_SUGGESTED",
    ],
    on_packet, on_event, on_tick, ..Module::new("game")
};
/// The world appears this long after the character did.
const LOADING_MS: i64 = 2000;

#[derive(Clone, Debug)]
pub struct Game {
    /// The game's names for its system messages by number: `123` is `SMT_...`. The toolbox knows them for this version of the game.
    pub message_names: std::sync::Arc<std::collections::BTreeMap<u16, String>>,
    pub me: Player,
    pub group: GroupInfo,
    pub guild: GuildInfo,
    pub friends: FriendList,
    pub account: Account,
    pub block_list: Vec<String>,
    pub nearby_npcs: HashMap<u64, String>,
    pub nearby_players: HashMap<u64, (String, Class)>,
    pub server: Server,
    /// The language the game itself runs in (`EUR`, `RUS`...), empty if unknown.
    pub client_language: String,
    pub zone: i32,
    pub logged: bool,
    pub loading_screen: bool,
    pub encounter: bool,
    pub in_game_chat_open: bool,
    pub in_game_ui_on: bool,
    pub connected: bool,
    /// The account's name, turned into a number that can't be turned back.
    pub account_name_hash: String,
    pub ep: ep::State,
    /// The pictures of the guilds seen so far, by guild id.
    pub guild_logos: HashMap<u32, Arc<GuildLogo>>,
    loading_ends: Option<i64>,
    /// The first vanguard list after a login still belongs to the character before.
    skip_vanguard: bool,
    greeted: bool,
}
impl Default for Game {
    fn default() -> Self {
        Self { message_names: Default::default(), me: Player::default(), group: GroupInfo::default(), guild: GuildInfo::default(), friends: FriendList::default(),
            account: Account::default(), block_list: vec![], nearby_npcs: HashMap::new(), nearby_players: HashMap::new(),
            server: Server::default(), client_language: String::new(), zone: 0, logged: false, loading_screen: true, encounter: false, in_game_chat_open: false,
            in_game_ui_on: true, connected: false, account_name_hash: String::new(), ep: ep::State::default(), guild_logos: HashMap::new(),
            loading_ends: None, skip_vanguard: false, greeted: false }
    }
}
/// `region` is `EU`, `NA`, `RU`...
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Server { pub id: u32, pub name: String, pub region: String }
/// A guild's picture: 64 x 64 pixels of red, green, blue and alpha.
#[derive(Clone, Debug, PartialEq)]
pub struct GuildLogo { pub rgba: Vec<u8> }
impl GuildLogo {
    pub const SIZE: usize = 64;
    /// The game sends a palette followed by one byte per pixel. `None` when it doesn't look like that.
    pub fn read(bytes: &[u8]) -> Option<Self> {
        const PIXELS: usize = GuildLogo::SIZE * GuildLogo::SIZE;
        let colors = bytes.len().checked_sub(PIXELS + 0x18)? / 3;
        if !(1..=256).contains(&colors) { return None; }
        let palette = &bytes[0x14..0x14 + colors * 3];
        let rgba = bytes[bytes.len() - PIXELS..].iter()
            .flat_map(|pixel| palette.get(*pixel as usize * 3..*pixel as usize * 3 + 3).map_or([0, 0, 0, 255], |c| [c[0], c[1], c[2], 255])).collect();
        Some(Self { rgba })
    }
}
impl Game {
    pub fn is_me(&self, entity: u64) -> bool { entity == self.me.entity_id }
    pub fn is_me_id(&self, player_id: u32, server_id: u32) -> bool { player_id == self.me.player_id && server_id == self.me.server_id }
    pub fn civil_unrest_zone(&self) -> bool { self.zone == 152 }
    pub fn combat(&self) -> bool { self.me.is_in_combat }
    /// `TccUtils.GetEntityName`.
    pub fn entity_name(&self, entity: u64) -> &str {
        self.nearby_npcs.get(&entity).map(String::as_str).or_else(|| self.nearby_players.get(&entity).map(|(name, _)| name.as_str())).unwrap_or("unknown")
    }
    pub fn entity_class(&self, entity: u64) -> Class { self.nearby_players.get(&entity).map_or(Class::None, |(_, class)| *class) }
    pub fn is_spawned(&self, entity: u64) -> bool { self.nearby_npcs.contains_key(&entity) || self.nearby_players.contains_key(&entity) }
}
/// Whether the current zone is a dungeon.
pub fn is_in_dungeon(t: &Tcc) -> bool { t.db.is_dungeon(t.game.zone as u32) }

/// The logged-in character (`Player`).
#[derive(Clone, Debug, PartialEq)]
pub struct Player {
    pub name: String,
    pub entity_id: u64,
    pub player_id: u32,
    pub server_id: u32,
    pub class: Class,
    pub laurel: Laurel,
    pub level: i32,
    pub item_level: f32,
    pub hp: f32, pub mp: f32, pub st: f32,
    pub max_hp: i64, pub max_mp: i32, pub max_st: i32,
    pub shield: f32,
    pub max_shield: u32,
    pub flight_energy: f32,
    pub magical_resistance: i32,
    pub coins: u32,
    pub max_coins: u32,
    pub is_in_combat: bool,
    pub is_alive: bool,
    pub crit_factor: f32,
    pub buffs: Vec<AbnormalityDuration>,
    pub debuffs: Vec<AbnormalityDuration>,
    pub inf_buffs: Vec<AbnormalityDuration>,
    /// Debuffs that count as "debuffed", by id.
    pub debuff_ids: Vec<u32>,
    /// What each shield still absorbs, by effect id.
    pub shields: BTreeMap<u32, u32>,
}
impl Default for Player {
    fn default() -> Self {
        Self { name: String::new(), entity_id: 0, player_id: 0, server_id: 0, class: Class::None, laurel: Laurel::None, level: 0, item_level: 0.,
            hp: 0., mp: 0., st: 0., max_hp: 0, max_mp: 0, max_st: 0, shield: 0., max_shield: 0, flight_energy: 0., magical_resistance: 0,
            coins: 0, max_coins: 0, is_in_combat: false, is_alive: true, crit_factor: 0., buffs: vec![], debuffs: vec![], inf_buffs: vec![],
            debuff_ids: vec![], shields: BTreeMap::new() }
    }
}
impl Player {
    pub fn hp_factor(&self) -> f64 { part(self.hp as f64, self.max_hp as f64, 1.) }
    pub fn mp_factor(&self) -> f64 { part(self.mp as f64, self.max_mp as f64, 1.) }
    pub fn st_factor(&self) -> f64 { part(self.st as f64, self.max_st as f64, 1.) }
    pub fn shield_factor(&self) -> f64 { part(self.shield as f64, self.max_shield as f64, 0.) }
    pub fn has_shield(&self) -> bool { self.shield_factor() > 0. }
    pub fn total_hp(&self) -> f32 { self.hp + self.shield }
    pub fn coins_factor(&self) -> f64 { text::factor(self.coins as f64, self.max_coins as f64) }
    pub fn is_debuffed(&self) -> bool { !self.debuff_ids.is_empty() }
}
fn part(value: f64, max: f64, empty: f64) -> f64 { if max > 0. { value / max } else { empty } }

// ---- asked by the other parts
/// The language of names and texts, e.g. `EU-EN`. Load these tables when `t.db.language` is another one.
pub fn language(t: &Tcc) -> &str { match t.settings.language() { "" => "EU-EN", language => language } }
/// `TccUtils.CheckMention`: whether a text names the player's character, or any of them, as the settings say.
pub fn is_mention(t: &Tcc, text: &str) -> bool {
    let text = text.to_lowercase();
    let named = |name: &str| !name.is_empty() && text.contains(&name.to_lowercase());
    match t.settings.mention_mode {
        MentionMode::Disabled => false,
        MentionMode::Current => named(&t.game.me.name),
        MentionMode::All => t.game.account.characters.iter().any(|c| !c.hidden && named(&c.name)),
    }
}
/// `TccUtils.ChatChannelToName`.
pub fn channel_name(t: &Tcc, channel: ChatChannel) -> String {
    use ChatChannel::*;
    match channel {
        PartyNotice | RaidNotice => "Notice", GuildAdvertising => "PvP", Notify => "Info", Error => "Alert", GuildNotice => "Guild",
        GroupAlerts => "Group", TradeRedirect => "Global", Enchant => "Gear", RaidLeader => "Leader", Bargain => "Offer", WorldBoss => "WB",
        MysteryMerchant => "MM", SystemDefault => "System", Damage => "Dmg", Guardian => "GL", ReceivedWhisper => "Whisper",
        Private1 | Private2 | Private3 | Private4 | Private5 | Private6 | Private7 | Private8 =>
            &t.chat.private_channels[(channel.id() - Private1.id()) as usize].name,
        other => other.name(),
    }.to_owned()
}
/// `RegionsDatabase.GetZoneName` for a place on the map; the section's number when it is not known.
pub fn section_name(t: &Tcc, world: u32, guard: u32, section: u32) -> String {
    let found = t.db.worlds.get(&world).and_then(|w| w.guards.get(&guard)).and_then(|g| g.sections.get(&section));
    found.map_or_else(|| section.to_string(), |s| t.db.regions.get(&s.name_id).cloned().unwrap_or_else(|| format!("Unknown ({})", s.name_id)))
}

// ---- told from outside
/// The game reached a server. `region` as in TCC's server list: `EU`, `RU`...
pub fn connect(t: &mut Tcc, server: Server) {
    t.game.server = server;
    if !std::mem::replace(&mut t.game.connected, true) { t.event(Event::Connected); }
}
pub fn disconnect(t: &mut Tcc) { if t.game.connected { t.event(Event::Disconnected); } }
/// The game's own chat box opened or closed.
pub fn set_chat_open(t: &mut Tcc, open: bool) { if t.game.in_game_chat_open != open { t.event(Event::InGameChat(open)); } }
/// The game's own windows took the mouse, or gave it back.
pub fn set_ui_on(t: &mut Tcc, on: bool) { if t.game.in_game_ui_on != on { t.event(Event::InGameUi(on)); } }

fn on_event(t: &mut Tcc, event: &Event) {
    #[cfg(test)]
    tests::hear(event);
    match event {
        Event::Connected => t.game.connected = true,
        Event::Disconnected => {
            if std::mem::take(&mut t.game.connected) { t.notify("TCC", text::DISCONNECTED, NotificationType::None); }
            log_out(t);
            set_loading(t, true);
            t.save_settings();
        }
        Event::InGameChat(open) => t.game.in_game_chat_open = *open,
        Event::InGameUi(on) => t.game.in_game_ui_on = *on,
        Event::DbLoaded if !std::mem::replace(&mut t.game.greeted, true) => {
            if !t.game.connected { t.notify("TCC", text::READY_TO_CONNECT, NotificationType::None); }
            t.say(&format!("{} ready.", settings::VERSION));
        }
        _ => {}
    }
}
fn on_tick(t: &mut Tcc) {
    if t.game.loading_ends.is_some_and(|at| t.now >= at) { set_loading(t, false); }
}

// ---- what changes the state and tells the others
fn set_loading(t: &mut Tcc, on: bool) {
    t.game.loading_ends = None;
    if std::mem::replace(&mut t.game.loading_screen, on) != on { t.emit(Event::LoadingScreen(on)); }
}
/// `SetEncounter`: someone who is hurt means a fight; it ends when someone is whole again, or with the zone.
fn set_encounter(t: &mut Tcc, on: bool) {
    if std::mem::replace(&mut t.game.encounter, on) != on { t.emit(Event::Encounter(on)); }
}
fn encounter_from_hp(t: &mut Tcc, hp: i64, max: i64) {
    if max > hp { set_encounter(t, true); } else if max == hp || hp == 0 { set_encounter(t, false); }
}
fn set_combat(t: &mut Tcc, on: bool) {
    if std::mem::replace(&mut t.game.me.is_in_combat, on) != on { t.emit(Event::Combat(on)); }
}
fn set_alive(t: &mut Tcc, alive: bool) {
    if std::mem::replace(&mut t.game.me.is_alive, alive) != alive { t.emit(Event::Alive(alive)); }
}
fn group_changed(t: &mut Tcc, change: GroupChange, new_leader: bool) {
    if new_leader { t.emit(Event::LeaderChanged); }
    t.emit(Event::Group(change));
}
fn disband(t: &mut Tcc) {
    let old = std::mem::take(&mut t.game.group);
    if old.in_group { group_changed(t, GroupChange::Disbanded, old.leader.is_some()); }
}
fn log_out(t: &mut Tcc) {
    if !std::mem::take(&mut t.game.logged) { return; }
    t.game.loading_ends = None;
    set_combat(t, false);
    disband(t);
    t.emit(Event::LoggedOut);
}
/// `HashUtils.GenerateHash`.
fn hash(text: &str) -> String { format!("{:x}", Sha256::digest(text.encode_utf16().map(|c| c as u8).collect::<Vec<_>>())) }
/// `CheckWindowNotify` and `CheckDiscordNotify`: things the player should know of while the game is in the background.
fn tell_away(t: &mut Tcc, message: &str, title: &str, discord_message: &str, discord_name: &str) {
    discord::notify_background(t, message, title);
    discord::notify_mention(t, discord_message, discord_name);
}
fn check_mention(t: &mut Tcc, message: &str, author: &str, channel: impl FnOnce(&Tcc) -> String) {
    let message = text::plain(message);
    if !is_mention(t, &message) { return; }
    let channel = channel(t);
    tell_away(t, &message, &format!("{author} - {channel}"), &format!("`{channel}` {message}"), author);
}
fn channel_of(t: &Tcc, id: i32) -> String { ChatChannel::from_i32(id).map_or_else(|| id.to_string(), |channel| channel_name(t, channel)) }

fn on_packet(t: &mut Tcc, p: &Packet) {
    match p.name {
        // ---- connection, login, zones
        "C_CHECK_VERSION" => if !std::mem::replace(&mut t.game.connected, true) { t.emit(Event::Connected); },
        "C_LOGIN_ARBITER" => {
            const ENGLISH: u32 = 6;
            t.game.account_name_hash = hash(p.str("name"));
            // English, or Russian in a Russian game. TCC could only guess that from the server, which is wrong
            // for English games on a server that counts as Russian. The settings can force another one.
            let russian = match t.game.client_language.as_str() {
                "" => p.u32("language") == ENGLISH && t.game.server.region == "RU",
                own => own.eq_ignore_ascii_case("RUS"),
            };
            let language = if russian { "RU" } else { "EU-EN" };
            let account = t.game.account_name_hash.clone();
            if (&t.settings.last_account_name_hash, t.settings.last_language.as_str()) != (&account, language) {
                t.edit_quietly(|s| (s.last_account_name_hash, s.last_language) = (account, language.into()));
            }
        }
        "S_GET_USER_LIST" => {
            log_out(t);
            let db = t.db.clone();
            let server = t.game.server.name.clone();
            t.game.account.set_characters(&p.list("characters"), &server, &db);
            t.touch(WindowId::Dashboard);
        }
        "S_LOGIN" => log_in(t, p),
        "S_RETURN_TO_LOBBY" => log_out(t),
        "S_LOAD_TOPO" => {
            set_loading(t, true);
            set_encounter(t, false);
            t.game.zone = p.i32("zone");
            t.emit(Event::Teleported);
        }
        "S_SPAWN_ME" => {
            t.game.nearby_npcs.clear();
            t.game.nearby_players.clear();
            t.game.loading_ends = Some(t.now + LOADING_MS);
            set_alive(t, p.bool("alive"));
        }

        // ---- the player
        "S_PLAYER_STAT_UPDATE" => on_stats(t, p),
        "S_CREATURE_LIFE" => if t.game.is_me(p.u64("gameId")) { set_alive(t, p.bool("alive")); },
        "S_CREATURE_CHANGE_HP" => {
            let (hp, max) = (p.i64("curHp"), p.i64("maxHp"));
            if t.game.is_me(p.u64("target")) { show(t, |me| (me.hp, me.max_hp) = (hp as f32, max)); } else { encounter_from_hp(t, hp, max); }
        }
        "S_BOSS_GAGE_INFO" => encounter_from_hp(t, p.i64("curHp"), p.i64("maxHp")),
        "S_PLAYER_CHANGE_MP" => if t.game.is_me(p.u64("target")) {
            show(t, |me| (me.mp, me.max_mp) = (p.i32("currentMp") as f32, p.i32("maxMp")));
        },
        "S_PLAYER_CHANGE_STAMINA" => show(t, |me| (me.st, me.max_st) = (p.i32("current") as f32, p.i32("max") + p.i32("unk1"))),
        "S_USER_STATUS" => if t.game.is_me(p.u64("gameId")) { set_combat(t, p.i32("status") == 1); },
        "S_START_COOLTIME_SKILL" | "S_START_COOLTIME_ITEM" => t.emit(Event::SkillStarted),
        "S_LOAD_EP_INFO" | "S_LEARN_EP_PERK" => t.game.ep.learn(&p.list("perks")),
        "S_RESET_EP_PERK" => if p.bool("success") { t.game.ep.mana_barrier_level = 0; },

        // ---- who is around
        "S_SPAWN_NPC" => {
            let name = t.db.monster(p.u32("templateId"), p.u32("huntingZoneId")).map(|monster| monster.name.clone());
            if let Some(name) = name { t.game.nearby_npcs.insert(p.u64("gameId"), name); }
        }
        "S_DESPAWN_NPC" => { t.game.nearby_npcs.remove(&p.u64("gameId")); }
        "S_SPAWN_USER" => {
            let (entity, name) = (p.u64("gameId"), p.string("name"));
            t.game.nearby_players.insert(entity, (name, Class::from_model(p.u32("templateId"))));
        }
        "S_DESPAWN_USER" => {
            t.game.nearby_players.remove(&p.u64("gameId"));
        }

        // ---- the party
        "S_PARTY_MEMBER_LIST" => {
            let leader = p.object("leader");
            let leader = (leader.u32("serverId"), leader.u32("playerId"));
            let members = p.list("members").iter().map(|row| GroupMember::read(row, leader)).collect();
            let (change, new_leader) = t.game.group.update(members, p.bool("raid"));
            group_changed(t, change, new_leader);
        }
        "S_LEAVE_PARTY" | "S_BAN_PARTY" => disband(t),
        "S_CHANGE_PARTY_MANAGER" => if t.game.group.change_leader(p.str("name")) { t.emit(Event::LeaderChanged); },
        "S_LEAVE_PARTY_MEMBER" | "S_BAN_PARTY_MEMBER" => if t.game.group.remove(p.u32("playerId"), p.u32("serverId")) {
            t.emit(Event::Group(GroupChange::Updated));
        },

        // ---- guild and friends
        "S_GUILD_MEMBER_LIST" => {
            t.game.guild.add(p.list("members").iter().map(|row| (row.u32("playerID"), row.string("name"))));
            t.game.guild.set_master(p.u32("guildMasterId"), p.string("guildMaster"), &t.game.me.name);
        }
        "S_CHANGE_GUILD_CHIEF" => {
            let id = p.u32("playerId");
            let name = t.game.guild.name_of(id).to_owned();
            chat::system::analyze(t, &format!("@0\u{b}Name\u{b}{name}"), "SMT_GC_SYSMSG_GUILD_CHIEF_CHANGED");
            t.game.guild.set_master(id, name, &t.game.me.name);
        }
        "S_NOTIFY_GUILD_QUEST_URGENT" => on_guild_quest(t, p),
        "S_GET_USER_GUILD_LOGO" => if let Some(logo) = GuildLogo::read(p.bytes("logo")) {
            t.game.guild_logos.insert(p.u32("guildId"), Arc::new(logo));
            t.touch(WindowId::Boss);
        },
        "S_FRIEND_LIST" => t.game.friends.set(&p.list("friends")),
        "S_UPDATE_FRIEND_INFO" => for name in t.game.friends.update(&p.list("friends")) {
            chat::system::analyze(t, &format!("@0\u{b}UserName\u{b}{name}"), "SMT_FRIEND_IS_CONNECTED");
        },
        "S_CHANGE_FRIEND_STATE" => t.say(&format!("Changed friend state: {} {:?}", p.u32("playerId"), FriendStatus::from_id(p.i32("state")))),
        "S_NOTIFY_TO_FRIENDS_WALK_INTO_SAME_AREA" => {
            let Some(name) = t.game.friends.by_id(p.u32("playerId")).map(|friend| friend.name.clone()) else { return };
            let area = section_name(t, p.u32("worldMapWorldId"), p.u32("campId"), p.u32("worldMapSectionId"));
            chat::system::analyze(t, &format!("@0\u{b}UserName\u{b}{name}\u{b}AreaName\u{b}{area}"), "SMT_FRIEND_WALK_INTO_SAME_AREA");
        }
        "S_USER_BLOCK_LIST" => for row in p.list("blockList") {
            let name = row.string("name");
            if !t.game.block_list.contains(&name) { t.game.block_list.push(name); }
        },

        // ---- what the dashboard remembers about the character
        "S_ACCOUNT_PACKAGE_LIST" => {
            let elite = p.list("accountBenefits").iter().any(|row| ELITE_PACKAGES.contains(&row.u32("packageId")));
            if std::mem::replace(&mut t.game.account.is_elite, elite) != elite { t.touch(WindowId::Dashboard); }
        }
        "S_NPCGUILD_LIST" => if t.game.is_me(p.u64("gameId")) {
            for row in p.list("factions") { set_credits(t, row.i32("faction"), row.i32("credits")); }
        },
        "S_UPDATE_NPCGUILD" => set_credits(t, p.i32("guild"), p.i32("credits")),
        "S_AVAILABLE_EVENT_MATCHING_LIST" => {
            if std::mem::take(&mut t.game.skip_vanguard) { return; }
            let (credits, dailies_done) = (p.i32("vanguardCredits"), p.i32("unk4"));
            let info = VanguardInfo { credits, dailies_done, weeklies_done: p.i32("unk8"), weeklies_max: p.i32("unk9") };
            edit_character(t, |c, _| c.vanguard_info = info);
            dashboard::save_characters(t);
        }
        "S_DUNGEON_COOL_TIME_LIST" => {
            let entries: Vec<_> = p.list("dungeons").iter().filter_map(|row| {
                let left = match row.i32("entriesDay") { -1 => row.i32("entriesWeek"), left => left };
                (left != -1).then_some((row.u32("id"), left))
            }).collect();
            let elite = t.game.account.is_elite;
            edit_character(t, |c, db| c.dungeon_info.update_entries(&entries, db, elite));
        }
        "S_DUNGEON_CLEAR_COUNT_LIST" => if p.u32("pid") == t.game.me.player_id {
            edit_character(t, |c, _| for row in p.list("dungeons") { c.dungeon_info.update_clears(row.u32("id"), row.i32("clears")); });
        },
        "S_FIELD_POINT_INFO" => {
            let Some(before) = t.game.account.current().map(|c| c.guardian_info.cleared) else { return };
            let (claimed, cleared) = (p.i32("claimed") + 1, p.i32("cleared"));
            edit_character(t, |c, _| (c.guardian_info.claimed, c.guardian_info.cleared) = (claimed, cleared));
            if before != cleared { chat::system::analyze(t, "@0", "SMT_FIELD_EVENT_REWARD_AVAILABLE"); }
        }
        "S_FIELD_EVENT_ON_ENTER" => guardian_mission(t, "SMT_FIELD_EVENT_ENTER", "fps mode 3"),
        "S_FIELD_EVENT_ON_LEAVE" => guardian_mission(t, "SMT_FIELD_EVENT_LEAVE", "fps mode 1"),

        // ---- chat and messages
        "S_CHAT" => on_chat(t, p),
        "S_PRIVATE_CHAT" => {
            let author = p.str("authorName");
            if t.game.block_list.iter().any(|name| name == author) { return; }
            let id = p.u32("channel");
            check_mention(t, p.str("message"), author, |t| {
                t.chat.private_channels.iter().find(|c| c.joined && c.id == id).map_or_else(|| channel_of(t, id as i32), |c| c.name.clone())
            });
        }
        "S_WHISPER" => if p.str("recipient") == t.game.me.name {
            check_mention(t, p.str("message"), p.str("name"), |t| channel_name(t, ChatChannel::ReceivedWhisper));
        },
        "S_SYSTEM_MESSAGE" => chat::system::analyze_raw(t, p.str("message")),
        "S_SYSTEM_MESSAGE_LOOT_ITEM" => chat::system::analyze_raw(t, p.str("sysmsg")),
        "S_ACCOMPLISH_ACHIEVEMENT" => {
            let parameters = format!("@0\u{b}AchievementName\u{b}@achievement:{}", p.u32("achievement"));
            chat::system::analyze(t, &parameters, "SMT_ACHIEVEMENT_GRADE0_CLEAR_MESSAGE");
        }
        "S_FIN_INTER_PARTY_MATCH" => { t.notify("Instance Matching", text::DUNG_MATCHING_COMPLETE, NotificationType::Success); }
        "S_BATTLE_FIELD_ENTRANCE_INFO" => { t.notify("Instance Matching", text::BG_MATCHING_COMPLETE, NotificationType::Success); }
        "S_BEGIN_THROUGH_ARBITER_CONTRACT" => {
            const PARTY_INVITE: u32 = 4;
            if p.u32("type") != PARTY_INVITE { return; }
            let sender = p.str("sender");
            tell_away(t, &format!("{sender} invited you to join a party"), "Party invite", &format!("**{sender}** invited you to join a party"), "TCC");
        }
        "S_TRADE_BROKER_DEAL_SUGGESTED" => {
            let (id, amount, name) = (p.u32("item"), p.i64("amount"), p.str("name"));
            let item = t.db.item(id).map_or_else(|| id.to_string(), |item| item.name.clone());
            let offer = format!("New broker offer for {amount} <{item}> from {name}");
            tell_away(t, &offer, "Broker offer", &format!("New broker offer for {amount} **<{item}>**"), name);
        }
        _ => {}
    }
}
fn log_in(t: &mut Tcc, p: &Packet) {
    if t.game.account_name_hash.is_empty() { t.game.account_name_hash = t.settings.last_account_name_hash.clone(); }
    if t.settings.last_language.is_empty() { t.edit_quietly(|s| s.last_language = "EU-EN".into()); }

    let (id, server) = (p.u32("playerId"), p.u32("serverId"));
    let game = &mut t.game;
    game.account.log_in(id);
    (game.guild, game.friends) = Default::default();
    game.block_list.clear();
    // The server is known from the connection; this is for when that was missed.
    if game.server.id != server {
        let region = Region::from_language(t.settings.language()).name().to_owned();
        game.server = Server { id: server, name: format!("Unknown [{server}]"), region };
    }
    let me = &mut game.me;
    (me.name, me.class, me.entity_id) = (p.string("name"), Class::from_model(p.u32("templateId")), p.u64("gameId"));
    (me.player_id, me.server_id, me.level) = (id, server, p.i32("level"));
    me.laurel = game.account.current().map_or(Laurel::None, |c| c.laurel);
    me.is_alive = p.bool("alive");
    let class = me.class;
    game.skip_vanguard = true;
    game.logged = true;
    disband(t);
    set_combat(t, false);
    t.ui(UiAction::ReloadPositions);
    t.emit(Event::ClassChanged(class));
    t.emit(Event::LoggedIn);
    set_loading(t, true);
    set_encounter(t, false);
}
/// Change what the character window shows; it is redrawn only if something really changed.
fn show(t: &mut Tcc, change: impl FnOnce(&mut Player)) {
    let numbers = |me: &Player| (me.hp, me.mp, me.st, me.max_hp, me.max_mp, me.max_st, me.item_level, me.level, me.crit_factor);
    let before = numbers(&t.game.me);
    change(&mut t.game.me);
    if before != numbers(&t.game.me) { t.touch(WindowId::Character); }
}
fn on_stats(t: &mut Tcc, p: &Packet) {
    let (coins, max_coins, item_level, level) = (p.u32("adventureCoins"), p.u32("adventureCoinsMax"), p.f32("itemLevel"), p.i32("level"));
    show(t, |me| {
        (me.item_level, me.level, me.crit_factor) = (item_level, level, p.f32("critRate") + p.f32("critRateBonus"));
        (me.max_hp, me.max_mp, me.max_st) = (p.i64("maxHp"), p.i32("maxMp"), p.i32("staminaMax") + p.i32("staminaBonus"));
        (me.hp, me.mp, me.st) = (p.i64("hp") as f32, p.i32("mp") as f32, p.i32("stamina") as f32);
        me.magical_resistance = p.i32("defenseMagical") + p.i32("defenseMagicalBonus");
    });
    let old = (t.game.me.coins, t.game.me.max_coins);
    (t.game.me.coins, t.game.me.max_coins) = (coins, max_coins);
    if old != (coins, max_coins) { t.emit(Event::CoinsChanged); }
    if old.0 != coins && coins == max_coins {
        const MAXED: &str = "Adventure coins maxed!";
        t.notify("TCC", MAXED, NotificationType::Info);
        let message = chat::create(t, ChatChannel::Notify, "System", MAXED);
        chat::add_message(t, message);
    }
    edit_character(t, |c, _| {
        (c.item_level, c.level) = (item_level, level);
        if (c.coins, c.max_coins) != (coins, max_coins) {
            (c.coins, c.max_coins) = (coins, max_coins);
            c.dungeon_info.update_available_entries(coins, max_coins);
        }
    });
}
/// Change what is remembered about the current character; the dashboard is redrawn if that made a difference.
fn edit_character(t: &mut Tcc, change: impl FnOnce(&mut Character, &crate::db::Db)) {
    let Some(character) = t.game.account.current_mut() else { return };
    let light = |c: &Character| (c.item_level, c.level, c.coins, c.max_coins, c.guardian_info.clone(), c.vanguard_info.clone(), c.dungeon_info.clone());
    let before = light(character);
    change(character, &t.db);
    if before != light(character) { t.touch(WindowId::Dashboard); }
}
fn set_credits(t: &mut Tcc, guild: i32, credits: i32) {
    match NpcGuild::from_i32(guild) {
        Some(NpcGuild::Vanguard) => edit_character(t, |c, _| c.vanguard_info.credits = credits),
        Some(NpcGuild::Guardian) => edit_character(t, |c, _| c.guardian_info.credits = credits),
        None => {}
    }
}
fn guardian_mission(t: &mut Tcc, message: &str, fps_command: &str) {
    chat::system::analyze(t, "", message);
    if t.settings.fps_at_guardian { t.send(GameAction::Command(fps_command.into())); }
}
fn on_guild_quest(t: &mut Tcc, p: &Packet) {
    const ANNOUNCE: i32 = 0;
    if p.i32("type") != ANNOUNCE { return; }
    // The toolbox's layout has a short zone id where TCC reads four bytes, which pushes the template id up by two.
    let zone = p.u32("zoneId") & 0xFFFF;
    let template = match p.u32("templateId") { id if id & 0xFFFF == 0 => id >> 16, id => id };
    let quest = p.str("quest").split('@').find(|part| part.starts_with("GuildQuest")).and_then(|part| part.split(':').nth(1)?.trim().parse::<u32>().ok());
    let quest = quest.and_then(|id| t.db.guild_quests.get(&id)).map_or("Defeat Guild BAM", String::as_str);
    let npc = t.db.monster(template, zone).map_or_else(|| format!("Unknown npc ({zone}, {template})"), |monster| monster.name.clone());
    let place = t.db.zones.get(&zone).cloned().unwrap_or_else(|| format!("Unknown zone ({zone})"));
    let parameters = format!("@0\u{b}questName\u{b}{quest}\u{b}npcName\u{b}{npc}\u{b}zoneName\u{b}{place}");
    chat::system::analyze(t, &parameters, "SMT_GQUEST_URGENT_NOTIFY");
}
fn on_chat(t: &mut Tcc, p: &Packet) {
    let (channel, author, message) = (p.i32("channel"), p.str("name"), p.str("message"));
    if channel == ChatChannel::Greet.id() && matches!(author, "Foglio" | "Folyemi") {
        notifications::add(t, "owo", text::GREET_MEME, NotificationType::Success, 3000, NotificationTemplate::Default, -1);
    }
    if author == t.game.me.name {
        if channel != ChatChannel::Global.id() { return; }
        let words = message.to_lowercase();
        if !["wts", "wtb", "wtt"].iter().any(|word| words.contains(word)) { return; }
        t.notify("REEEEEEEEEEEEEEEEEEEEEE", text::GLOBAL_SELL_ANGERY, NotificationType::Error);
    }
    if t.game.block_list.iter().any(|name| name == author) { return; }
    check_mention(t, message, author, |t| channel_of(t, channel));
}

#[cfg(test)]
#[path = "tests.rs"]
mod tests;
