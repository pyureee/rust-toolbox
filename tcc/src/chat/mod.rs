//! TCC's own chat: messages, tabs, private channels, system messages (`ChatManager`, `ChatMessageFactory`).
//!
//! `pieces` builds messages, `system` decides about the game's own ones, `windows` keeps what each window shows.
//! Mentions, party invites and the like are told to a player who is away by `game`, not here.
use crate::{enums::*, lfg::Listing, packet::{Packet, Read}, text, Event, Module, Tcc};
use std::collections::VecDeque;
mod markup;
pub mod model;
mod pieces;
pub mod system;
pub mod tabs;
pub mod windows;
pub use model::*;
pub use pieces::grade_color;

#[derive(Clone, Debug, Default)]
pub struct State {
    /// Newest first, as TCC keeps them.
    pub messages: VecDeque<ChatMessage>,
    /// Messages that arrived while a window is scrolled up, oldest first.
    pub queue: VecDeque<ChatMessage>,
    /// Some window is paused.
    pub paused: bool,
    pub private_channels: [PrivateChannel; 8],
    /// LFG entries shown on top of the chat window.
    pub lfgs: Vec<Lfg>,
    pub windows: Vec<WindowState>,
    next_message: u64,
    /// The LFG entry on top of a chat window that was clicked last, by its `id`. It goes away when the game says it is dead.
    pub last_clicked_lfg: Option<u32>,
    started: bool,
    /// Messages of other mods for a private channel that was not joined yet: channel, author, text.
    early: VecDeque<(u32, String, String)>,
    /// LFG messages whose listing is not known yet.
    unlinked: Vec<Unlinked>,
}
/// `LfgMessage` while it looks for its listing.
#[derive(Clone, Debug)]
struct Unlinked { author: String, message: String, next: i64, tries: u8 }
pub const MODULE: Module = Module {
    packets: &["S_CHAT", "S_PRIVATE_CHAT", "S_WHISPER", "S_JOIN_PRIVATE_CHANNEL", "S_LEAVE_PRIVATE_CHANNEL", "S_TRADE_BROKER_DEAL_SUGGESTED",
        "S_OTHER_USER_APPLY_PARTY", "S_PARTY_MATCH_LINK", "S_PARTY_MEMBER_INFO", "S_CREATURE_CHANGE_HP", "S_PLAYER_CHANGE_EXP"],
    on_packet, on_event, on_tick, ..Module::new("chat")
};
/// How long an LFG entry stays without being published again.
const LFG_MS: i64 = 3 * 60 * 1000;
const LINK_EVERY_MS: i64 = 1500;
const LINK_TRIES: u8 = 10;
/// A translation belongs to one of the newest messages.
const TRANSLATED_AMONG: usize = 10;
const MAX_EARLY: usize = 500;

// ---- making messages
/// Who wrote a message, as far as the packet says it.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Sender { pub game_id: u64, pub player_id: u32, pub server_id: u32, pub gm: bool }

fn next_id(t: &mut Tcc) -> u64 { t.chat.next_message += 1; t.chat.next_message }
/// `Log.Chat`: a line from TCC itself.
pub fn add_tcc_message(t: &mut Tcc, text: &str) {
    if !t.settings.chat_enabled() { return; }
    let message = create(t, ChatChannel::TCC, "System", &text::with_font_tags(text));
    add_message(t, message);
}
/// `ChatMessageFactory.CreateMessage`: take a message apart into pieces, ready to show.
pub fn create(t: &mut Tcc, channel: ChatChannel, author: &str, raw: &str) -> ChatMessage { create_from(t, channel, author, raw, Sender::default()) }
pub fn create_from(t: &mut Tcc, channel: ChatChannel, author: &str, raw: &str, sender: Sender) -> ChatMessage {
    let id = next_id(t);
    pieces::player_message(t, id, channel, author, raw, sender)
}
/// `ChatMessageFactory.CreateSystemMessage`: fill in a system message's template.
pub fn create_system(t: &mut Tcc, parameters: &str, template: &crate::db::SystemMessageData, channel: ChatChannel, author: &str) -> ChatMessage {
    let id = next_id(t);
    pieces::system_message(t, id, parameters, template, channel, author)
}
/// Channels TCC has no name for look like the game's general messages.
fn channel_from(id: i32) -> ChatChannel {
    // 212 is a second number for emotes.
    if id == 212 { ChatChannel::Emote } else { ChatChannel::from_i32(id).unwrap_or(ChatChannel::SystemDefault) }
}
fn private(index: usize) -> ChatChannel { ChatChannel::from_i32(ChatChannel::Private1.id() + index as i32).unwrap_or(ChatChannel::Private1) }

// ---- the list of messages
/// Put a message into the chat unless a filter or the spam check stops it.
pub fn add_message(t: &mut Tcc, message: ChatMessage) {
    if filtered(t, &message) { return; }
    if matches!(message.body, Body::Lfg { .. }) && !t.settings.disable_lfg_chat_messages { link_listing(t, &message); }
    if !t.chat.paused { return insert(t, message); }
    t.chat.queue.push_back(message);
    // More than this would push each other out anyway.
    if t.chat.queue.len() > max_messages(t) { t.chat.queue.pop_front(); }
    windows::touch(t);
}
fn max_messages(t: &Tcc) -> usize { t.settings.max_messages.max(1) as usize }
fn insert(t: &mut Tcc, message: ChatMessage) {
    windows::arrived(t, &message);
    t.chat.messages.push_front(message);
    trim(t);
}
fn trim(t: &mut Tcc) {
    let max = max_messages(t);
    while t.chat.messages.len() > max {
        if let Some(old) = t.chat.messages.pop_back() { windows::forget(&mut t.chat.windows, old.id); }
    }
}
fn newest(t: &Tcc) -> impl Iterator<Item = &ChatMessage> { t.chat.queue.iter().rev().chain(&t.chat.messages) }
/// `Filtered`: the chat is off, the player blocked its author, or it says what was just said.
fn filtered(t: &Tcc, message: &ChatMessage) -> bool {
    if !t.settings.chat_enabled() { return true; }
    if !matches!(message.body, Body::Lfg { .. }) && t.game.block_list.contains(&message.author) { return true; }
    if message.author == "System" || message.author == t.game.me.name || may_repeat(message.channel) { return false; }
    newest(t).take(t.settings.spam_threshold.max(0) as usize).any(|old| {
        old.raw == message.raw && old.author == message.author && !(message.channel == ChatChannel::ReceivedWhisper && old.channel == ChatChannel::SentWhisper)
    })
}
fn may_repeat(channel: ChatChannel) -> bool {
    use ChatChannel::*;
    matches!(channel, Exp | Group | Party | PartyNotice | Raid | RaidLeader | RaidNotice | GroupAlerts | Money | Loot | Bargain | Damage | Private7 | Private8 | TCC
        | Guardian | Apply | Death | Ress | WorldBoss | MysteryMerchant | Enchant | Friend | Laurel | GuildNotice | SentWhisper)
}
/// A message by its number, waiting ones too.
pub fn find(t: &Tcc, id: u64) -> Option<&ChatMessage> { newest(t).find(|message| message.id == id) }
/// An offer or application was answered: its buttons go away.
pub fn set_handled(t: &mut Tcc, id: u64) {
    let Some(message) = t.chat.queue.iter_mut().chain(&mut t.chat.messages).find(|message| message.id == id) else { return };
    if let Body::Broker { handled, .. } | Body::Apply { handled, .. } = &mut message.body { *handled = true; }
    windows::touch(t);
}
/// Hold new messages back while someone reads older ones, and let them in again.
pub fn set_paused(t: &mut Tcc, paused: bool) {
    for window in &mut t.chat.windows { window.paused = paused; }
    pause_changed(t, paused);
}
/// The same for one window; messages come in again once no window is paused.
pub fn pause_window(t: &mut Tcc, index: usize, paused: bool) {
    let Some(window) = t.chat.windows.get_mut(index) else { return };
    if std::mem::replace(&mut window.paused, paused) == paused { return; }
    let any = t.chat.windows.iter().any(|window| window.paused);
    pause_changed(t, any);
}
fn pause_changed(t: &mut Tcc, paused: bool) {
    if std::mem::replace(&mut t.chat.paused, paused) != paused { windows::touch(t); }
    if !paused { take_from_queue(t, usize::MAX); }
}
/// `AddFromQueue`: let some of the waiting messages in, the oldest first.
pub fn take_from_queue(t: &mut Tcc, count: usize) {
    if t.chat.queue.is_empty() { return; }
    for _ in 0..count {
        let Some(message) = t.chat.queue.pop_front() else { break };
        insert(t, message);
    }
    windows::touch(t);
}
pub fn clear(t: &mut Tcc) {
    t.chat.messages.clear();
    t.chat.queue.clear();
    for tab in t.chat.windows.iter_mut().flat_map(|window| &mut window.tabs) { *tab = TabState::default(); }
    windows::touch(t);
}

// ---- LFG
/// The listing a message in chat is about, once it is known (`LfgMessage.FindListing`).
pub fn listing_of<'a>(t: &'a Tcc, message: &ChatMessage) -> Option<&'a Listing> { find_listing(t, &message.author, &message.raw) }
fn find_listing<'a>(t: &'a Tcc, author: &str, message: &str) -> Option<&'a Listing> {
    t.lfg.listings.iter().find(|l| l.leader_name == author || l.message == message || l.players.iter().any(|p| p.name == author))
}
fn link_listing(t: &mut Tcc, message: &ChatMessage) {
    if listing_of(t, message).is_some() { return; }
    crate::lfg::request_list(t);
    t.chat.unlinked.push(Unlinked { author: message.author.clone(), message: message.raw.clone(), next: t.now + LINK_EVERY_MS, tries: LINK_TRIES });
}
fn link_listings(t: &mut Tcc) {
    if !t.chat.unlinked.iter().any(|link| t.now >= link.next) { return; }
    let mut unlinked = std::mem::take(&mut t.chat.unlinked);
    let now = t.now;
    unlinked.retain_mut(|link| {
        if now < link.next { return true; }
        (link.next, link.tries) = (now + LINK_EVERY_MS, link.tries - 1);
        let Some((leader, server)) = find_listing(t, &link.author, &link.message).map(|l| (l.leader_id, l.server_id)) else { return link.tries > 0 };
        crate::lfg::request(t, leader, server);
        windows::touch(t);
        false
    });
    t.chat.unlinked.append(&mut unlinked);
}
/// `AddOrRefreshLfg`: the entry on top of the chat windows.
fn refresh_lfg(t: &mut Tcc, id: u32, server_id: u32, name: &str, message: &str, raid: bool) {
    let lfgs = &mut t.chat.lfgs;
    // As in the original, a leader with another id gets a new entry, whatever the text.
    let known = lfgs.iter().position(|l| l.id == id).or_else(|| if lfgs.iter().any(|l| l.name == name) { None } else { lfgs.iter().position(|l| l.message == message) });
    let index = known.unwrap_or_else(|| { lfgs.push(Lfg { id, server_id, name: name.into(), raid, ..Lfg::default() }); lfgs.len() - 1 });
    let lfg = &mut lfgs[index];
    lfg.refreshed = t.now;
    lfg.message = message.into();
    let first = message.split(' ').next().unwrap_or("");
    lfg.dungeon = if first.encode_utf16().count() <= 5 { first.into() } else { "LFG".into() };
    windows::touch(t);
}
pub fn remove_lfg(t: &mut Tcc, id: u32) { t.chat.lfgs.retain(|lfg| lfg.id != id); windows::touch(t); }

// ---- translations and other mods
/// `HandleTranslation`: a message in the player's language, on its own or joined with the original.
fn translated(t: &mut Tcc, author: &str, channel: u32, message: &str, gm: bool) {
    if !t.settings.chat_enabled() { return; }
    let channel = channel_from(channel as i32);
    let message = if matches!(channel, ChatChannel::Greet | ChatChannel::Angler) {
        let open = message.get(..6).is_some_and(|start| start.eq_ignore_ascii_case("<font>"));
        let without = |text: &str, tag| markup::replace_any_case(text, tag, "").unwrap_or_else(|| text.into());
        if open { without(&without(message, "<font>"), "</font>") } else { message.into() }
    } else { font_tags(message) };
    let sender = Sender { gm, ..Sender::default() };
    if t.settings.translation_mode != TranslationMode::Separated {
        let translation = create_from(t, channel, author, &message.replace("(Translated) ", ""), sender);
        if filtered(t, &translation) { return; }
        let fits = |old: &ChatMessage| old.author == translation.author && old.channel == translation.channel;
        if let Some(original) = t.chat.queue.iter_mut().rev().chain(&mut t.chat.messages).take(TRANSLATED_AMONG).find(|old| fits(old)) {
            original.translation = Some(Box::new(translation));
            return windows::touch(t);
        }
    }
    let message = create_from(t, channel, author, &message, sender);
    add_message(t, message);
}
/// `AddFontTagsIfMissing`: text before the first tag gets its own, so the colours after it stay.
fn font_tags(message: &str) -> String {
    let start = message.to_ascii_lowercase().find("<font");
    let mut text = match start { Some(0) => message.to_owned(), Some(at) => format!("<font>{}</font>{}", &message[..at], &message[at..]), None => text::font(message, "") };
    if message.matches("<font").count() > message.matches("</font>").count() { text += "</font>"; }
    text
}
/// A line of another mod for a private channel. It waits until the game joined that channel.
fn from_mod(t: &mut Tcc, author: &str, channel: u32, message: &str) {
    if !t.settings.chat_enabled() { return; }
    let author = if matches!(author, "" | "undefined") { "System" } else { author };
    match t.chat.private_channels.iter().position(|c| c.joined && c.id == channel) {
        Some(index) => {
            let message = create(t, private(index), author, &font_tags(message));
            add_message(t, message);
        }
        None => {
            if t.chat.early.len() >= MAX_EARLY { t.chat.early.pop_front(); }
            t.chat.early.push_back((channel, author.into(), message.into()));
        }
    }
}
fn joined(t: &mut Tcc, index: usize, id: u32, name: &str) {
    let Some(channel) = t.chat.private_channels.get_mut(index) else { return };
    *channel = PrivateChannel { id, name: name.into(), joined: true };
    let (mine, rest) = std::mem::take(&mut t.chat.early).into_iter().partition(|(channel, ..)| *channel == id);
    t.chat.early = rest;
    let mine: VecDeque<_> = mine;
    for (_, author, message) in mine { from_mod(t, &author, id, &message); }
    windows::touch(t);
}

fn on_event(t: &mut Tcc, event: &Event) {
    match event {
        Event::DbLoaded => windows::start(t),
        Event::Connected => {
            let name = t.game.server.name.clone();
            t.say(&format!("Connected to {}.", if name.is_empty() { "the server" } else { &name }));
        }
        Event::Disconnected => t.say("Disconnected from the server."),
        Event::InGameChat(_) | Event::InGameUi(_) => windows::check_collapsed(t),
        Event::Settings => {
            windows::sync(t);
            let now = t.now;
            for window in &mut t.chat.windows { window.last_active = now; }
            trim(t);
        }
        Event::ChatMessage { author, channel, message } => from_mod(t, author, *channel, message),
        Event::TranslatedMessage { author, channel, message, gm } => translated(t, author, *channel, message, *gm),
        _ => {}
    }
}
fn on_tick(t: &mut Tcc) {
    windows::start(t);
    windows::on_tick(t);
    link_listings(t);
    let now = t.now;
    if t.chat.lfgs.iter().any(|lfg| now - lfg.refreshed >= LFG_MS) {
        t.chat.lfgs.retain(|lfg| now - lfg.refreshed < LFG_MS);
        windows::touch(t);
    }
}
/// Fields only newer versions of the game send: players of other servers in the same places.
fn newer(p: &Packet, name: &str) -> u32 { if p.has(name) { match p.u32(name) { u32::MAX => 0, id => id } } else { 0 } }

fn on_packet(t: &mut Tcc, p: &Packet) {
    match p.name {
        "S_JOIN_PRIVATE_CHANNEL" => return joined(t, p.i32("index") as usize, p.u32("channelId"), p.str("name")),
        "S_LEAVE_PRIVATE_CHANNEL" => {
            let id = p.u32("channelId");
            if let Some(channel) = t.chat.private_channels.iter_mut().find(|c| c.id == id) { channel.joined = false; }
            return;
        }
        _ => {}
    }
    if !t.settings.chat_enabled() { return; }
    match p.name {
        "S_CREATURE_CHANGE_HP" => return damage_received(t, p),
        "S_PARTY_MATCH_LINK" => return published(t, p),
        "S_PARTY_MEMBER_INFO" => {
            // The layout's names are one byte off here: TCC reads "is leader" where it says `unk5`.
            let members = p.list("members");
            let Some(leader) = members.iter().find(|m| m.bool("unk5")).map(|m| m.u32("playerId")) else { return };
            let Some(lfg) = t.chat.lfgs.iter_mut().find(|lfg| lfg.id == leader) else { return };
            if std::mem::replace(&mut lfg.members, members.len() as i32) != members.len() as i32 { windows::touch(t); }
            return;
        }
        _ => {}
    }
    let message = match p.name {
        "S_CHAT" => {
            let sender = Sender { game_id: p.u64("gameId"), player_id: newer(p, "playerId"), server_id: newer(p, "serverId"), gm: p.bool("gm") };
            create_from(t, channel_from(p.i32("channel")), p.str("name"), p.str("message"), sender)
        }
        "S_PRIVATE_CHAT" => {
            let id = p.u32("channel");
            let channel = private(t.chat.private_channels.iter().position(|c| c.id == id).unwrap_or(0));
            // The toolbox's own channel comes as `Event::ChatMessage`.
            if channel == ChatChannel::Private8 { return; }
            create_from(t, channel, p.str("authorName"), p.str("message"), Sender { game_id: p.u64("authorID"), ..Sender::default() })
        }
        "S_WHISPER" => {
            let mine = p.str("name") == t.game.me.name;
            let (channel, author) = if mine { (ChatChannel::SentWhisper, p.str("recipient")) } else { (ChatChannel::ReceivedWhisper, p.str("name")) };
            create_from(t, channel, author, p.str("message"), Sender { game_id: p.u64("gameId"), player_id: 0, server_id: newer(p, "senderServerId"), gm: p.bool("gm") })
        }
        "S_TRADE_BROKER_DEAL_SUGGESTED" => {
            let item: Vec<_> = pieces::item(&t.db, p.u32("item")).into_iter().collect();
            ChatMessage { channel: ChatChannel::Bargain, contains_player_name: true, plain: item.iter().map(|piece| piece.text.as_str()).collect(),
                body: Body::Broker { player_id: p.u32("playerId"), listing_id: p.u32("listing"), item, amount: p.i64("amount"),
                    seller_price: Money::new(p.i64("sellerPrice")), offered_price: Money::new(p.i64("offeredPrice")), handled: false }, ..plain(t, p.str("name")) }
        }
        "S_OTHER_USER_APPLY_PARTY" => {
            let name = p.str("name");
            let (player_id, server_id) = (p.u32("pid"), newer(p, "serverId"));
            ChatMessage { channel: ChatChannel::Apply, plain: format!("{name} apply"), author_player_id: player_id, author_server_id: server_id,
                body: Body::Apply { player_id, server_id, class: p.class("class"), level: p.i32("level") as i16, handled: false }, ..plain(t, name) }
        }
        "S_PLAYER_CHANGE_EXP" => {
            if t.game.me.level == 70 { return; }
            let text = experience(p);
            create(t, ChatChannel::Exp, "System", &text)
        }
        _ => return,
    };
    add_message(t, message);
}
/// A message whose body is not text.
fn plain(t: &mut Tcc, author: &str) -> ChatMessage { ChatMessage { id: next_id(t), time: t.now, author: author.into(), shown_author: author.into(), ..ChatMessage::default() } }
/// `OnPartyMatchLink`: somebody published a party in chat.
fn published(t: &mut Tcc, p: &Packet) {
    let message = markup::unescape(p.str("message"));
    if pieces::is_trade(&message) { return; }
    let (id, server_id, name) = (p.u32("id"), newer(p, "serverId"), p.str("name"));
    refresh_lfg(t, id, server_id, name, &message, p.bool("raid"));
    let line = create_from(t, ChatChannel::LFG, name, p.str("message"), Sender { player_id: id, server_id, ..Sender::default() });
    add_message(t, ChatMessage { raw: message, body: Body::Lfg { author_id: id, server_id }, ..line });
}
/// `OnCreatureChangeHp`: who hurt the player, and how much.
fn damage_received(t: &mut Tcc, p: &Packet) {
    if !t.game.is_me(p.u64("target")) { return; }
    let (source, damage, max) = (p.u64("source"), -p.i64("diff"), p.i64("maxHp"));
    if damage < 0 || source == 0 || t.game.is_me(source) || !t.game.is_spawned(source) { return; }
    let name = t.game.entity_name(source);
    let mut parameters = format!("@0\u{b}Amount\u{b}{damage}\u{b}Perc\u{b}{:.2}%", if max > 0 { damage as f64 * 100. / max as f64 } else { 0. });
    if !name.is_empty() { parameters += &format!("\u{b}Source\u{b}{name}"); }
    let what = match (name.is_empty(), p.bool("crit")) {
        (false, false) => "TCC_DAMAGE_RECEIVED", (false, true) => "TCC_DAMAGE_RECEIVED_CRIT",
        (true, false) => "TCC_DAMAGE_RECEIVED_UNKNOWN", (true, true) => "TCC_DAMAGE_RECEIVED_UNKNOWN_CRIT",
    };
    system::analyze(t, &parameters, what);
}
/// `OnPlayerChangeExp`.
fn experience(p: &Packet) -> String {
    let (gained, rested, level, next) = (p.u64("gainedXp"), p.u64("usedRestBonusXp"), p.u64("levelXp"), p.u64("totalLevelXp"));
    let percent = |xp: u64| text::font(&format!("{:.3}%", if next > 0 { xp as f64 * 100. / next as f64 } else { 0. }), "FFB033");
    let gray = |s: &str| text::font(s, "");
    let bonus = if rested > 0 { gray(" + ") + &text::font(&thousands(rested), "00D8FF") } else { String::new() };
    [gray("You gained "), text::font(&thousands(gained.saturating_sub(rested)), "FFB033"), bonus, gray(" ("), percent(gained), gray(") XP. Total: "),
        percent(level), gray(".")].concat()
}
/// `1,234,567`.
fn thousands(number: u64) -> String {
    let digits = number.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index) % 3 == 0 { out.push(','); }
        out.push(digit);
    }
    out
}

#[cfg(test)]
mod tests;
