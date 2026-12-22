//! The LFG list (`LfgListViewModel`, `Listing`, `ApplyCommand`).
use crate::{actions::{UiAction, WindowId}, chat, game::{self, User}, interop::input, packet::{Packet, Read, Row}, Event, GameAction, Module, Tcc};
use std::{cmp::Ordering, collections::VecDeque};

/// Requests to the game go out one a second.
const REQUEST_EVERY_MS: i64 = 1000;
/// The game needs a moment before a new message is in its list.
const RELOAD_AFTER_POST_MS: i64 = 200;
pub const APPLY_COOLDOWN_MS: i64 = 5000;
const FIRST_MESSAGE: &str = "Looking for group members!";

/// The columns the list can be sorted by.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Sort { #[default] Message, Time, Leader, Count }
#[derive(Clone, Debug, Default)]
pub struct State {
    pub listings: Vec<Listing>,
    /// The listing that opens when its details arrive, by leader and server.
    pub last_clicked: Option<(u32, u32)>,
    /// How many listings the game has, also those that are filtered out.
    pub total: usize,
    pub sort: Sort,
    pub descending: bool,
    /// Whether the window is open: only then every change of the party asks for a new list.
    pub visible: bool,
    /// False while auto-publicize runs on until its next turn and then ends.
    pub auto_publicize: bool,
    /// When the message is announced next; `None` while auto-publicize is off.
    publicize_at: Option<i64>,
    /// Listings and lists `(0, 0)` still to ask for.
    queue: VecDeque<(u32, u32)>,
    next_request: i64,
    reload_at: Option<i64>,
    /// The pages of the list that came so far.
    pages: Vec<Listing>,
    trades_hidden: bool,
}
/// One entry of the list (`Listing`).
#[derive(Clone, Debug, PartialEq)]
pub struct Listing {
    pub leader_id: u32, pub server_id: u32, pub leader_name: String, pub message: String, pub is_raid: bool, pub player_count: i32,
    pub is_expanded: bool, pub is_popup_open: bool, pub temp: bool, pub is_my_lfg: bool, pub can_apply: bool, pub is_full_offline: bool,
    pub players: Vec<User>, pub applicants: Vec<User>, pub created: i64,
    /// When the player may apply again.
    pub apply_at: i64,
}
impl Default for Listing {
    fn default() -> Self {
        Self { leader_id: 0, server_id: 0, leader_name: String::new(), message: String::new(), is_raid: false, player_count: 0, is_expanded: false,
            is_popup_open: false, temp: false, is_my_lfg: false, can_apply: true, is_full_offline: false, players: vec![], applicants: vec![], created: 0, apply_at: 0 }
    }
}
impl Listing {
    fn says(&self, word: &str) -> bool { self.message.as_bytes().windows(word.len()).any(|part| part.eq_ignore_ascii_case(word.as_bytes())) }
    pub fn is_trade(&self) -> bool { ["wts", "wtb", "wtt"].iter().any(|word| self.says(word)) }
    pub fn is_twitch(&self) -> bool { self.says("twitch.tv") }
    pub fn max_count(&self) -> i32 { if self.is_raid { 30 } else { 5 } }
    /// The channel named in the message. Only its name is taken over, never a whole address.
    pub fn twitch_link(&self) -> String {
        let link = self.message.split(' ').map(str::to_lowercase).find(|word| word.contains("twitch.tv")).unwrap_or_default();
        let name = link.split_once("twitch.tv/").map_or("", |(_, rest)| rest);
        format!("https://www.twitch.tv/{}", name.split(|c: char| !c.is_ascii_alphanumeric() && c != '_').next().unwrap_or(""))
    }
    pub fn key(&self) -> (u32, bool) { (self.leader_id, self.temp) }
}
pub const MODULE: Module = Module {
    packets: &["S_SHOW_PARTY_MATCH_INFO", "S_OTHER_USER_APPLY_PARTY", "S_PARTY_MEMBER_LIST", "S_PARTY_MEMBER_INFO", "S_SHOW_CANDIDATE_LIST"],
    on_packet, on_event, on_tick, ..Module::new("lfg")
};

// ---- asked by the other parts
/// Ask the game for the details of a listing (`EnqueueRequest`).
pub fn request(t: &mut Tcc, player_id: u32, server_id: u32) {
    if (game::is_in_dungeon(t) || t.game.civil_unrest_zone()) && t.game.combat() { return; }
    enqueue(t, (player_id, server_id));
}
/// Ask for a new list soon (`EnqueueListRequest`).
pub fn request_list(t: &mut Tcc) { enqueue(t, (0, 0)); }
fn enqueue(t: &mut Tcc, wanted: (u32, u32)) {
    if t.lfg.queue.back().is_none_or(|last| last.0 != wanted.0) { t.lfg.queue.push_back(wanted); }
}
/// The game refused to announce the group: stop doing it by itself (`ForceStopPublicize`).
pub fn force_stop_publicize(t: &mut Tcc) { if t.lfg.publicize_at.take().is_some() { touch(t); } }
/// The listing of this leader, if it is known.
pub fn find(t: &Tcc, leader_id: u32, server_id: u32) -> Option<&Listing> {
    t.lfg.listings.iter().find(|l| l.leader_id == leader_id && l.server_id == server_id)
}
/// Add a listing seen in chat, or bring a known one up to date.
pub fn add_or_refresh(t: &mut Tcc, mut listing: Listing) {
    listing.message = listing.message.replace("&gt;", ">").replace("&lt;", "<");
    let (leader, server) = (listing.leader_id, listing.server_id);
    if let Some(known) = t.lfg.listings.iter_mut().find(|l| l.leader_id == leader) {
        (known.server_id, known.message, known.is_raid, known.leader_name) = (server, listing.message, listing.is_raid, listing.leader_name);
        // The new number of players comes with their names.
        if known.player_count != listing.player_count { request(t, leader, server); }
    } else {
        if listing.is_trade() && t.settings.lfg_window_settings.hide_trade_listings || is_blacklisted(t, &listing.message) { return; }
        listing.created = t.now;
        t.lfg.listings.push(listing);
        request(t, leader, server);
    }
    mark_mine(t);
    touch(t);
}

// ---- what the window shows
/// The group the player is in, or their own message (`MyLfg`).
pub fn mine(t: &Tcc) -> Option<&Listing> {
    let me = t.game.me.player_id;
    t.lfg.listings.iter().find(|l| l.leader_id == me || l.players.iter().any(|p| p.player_id == me) || t.game.group.has_id(l.leader_id))
}
fn mine_mut(t: &mut Tcc) -> Option<&mut Listing> { let key = mine(t)?.key(); t.lfg.listings.iter_mut().find(|l| l.key() == key) }
pub fn am_i_leader(t: &Tcc) -> bool { t.game.group.am_i_leader(&t.game.me.name) || mine(t).is_some_and(|l| l.leader_id == t.game.me.player_id) }
/// In the order of the window (`SortCommand`): streams, empty groups and trades last, the player's own first.
pub fn sorted(t: &Tcc) -> Vec<&Listing> {
    let text = |a: &str, b: &str| a.chars().flat_map(char::to_lowercase).cmp(b.chars().flat_map(char::to_lowercase));
    let class = |l: &Listing| (l.is_twitch(), l.is_full_offline, l.is_trade(), !l.is_my_lfg);
    let mut all: Vec<_> = t.lfg.listings.iter().map(|l| (class(l), l)).collect();
    all.sort_by(|(class_a, a), (class_b, b)| class_a.cmp(class_b).then_with(|| {
        let order: Ordering = match t.lfg.sort {
            Sort::Message => text(&a.message, &b.message), Sort::Leader => text(&a.leader_name, &b.leader_name),
            Sort::Time => b.created.cmp(&a.created), Sort::Count => a.player_count.cmp(&b.player_count),
        };
        if t.lfg.descending { order.reverse() } else { order }
    }));
    all.into_iter().map(|(_, l)| l).collect()
}
pub fn is_auto_publicizing(t: &Tcc) -> bool { t.lfg.publicize_at.is_some() }
pub fn can_create(t: &Tcc) -> bool { mine(t).is_none() && !t.lfg.listings.iter().any(|l| l.temp) }
fn can_toggle_auto(t: &Tcc) -> bool {
    t.game.connected && (t.lfg.auto_publicize && is_auto_publicizing(t) || !t.game.loading_screen && t.game.logged && !game::is_in_dungeon(t))
}

// ---- the window's buttons
/// The window opened or closed.
pub fn set_visible(t: &mut Tcc, visible: bool) {
    t.lfg.visible = visible;
    if visible { reload(t); }
}
/// Ask the game for the list now.
pub fn reload(t: &mut Tcc) {
    let s = &t.settings.lfg_window_settings;
    let action = GameAction::RequestListings { min_level: s.min_level.min(s.max_level).clamp(1, 70), max_level: s.max_level.clamp(1, 70) };
    t.send(action);
}
/// Sort by a column. As in TCC every click turns the order around, also one on another column.
pub fn sort_by(t: &mut Tcc, sort: Sort) {
    t.lfg.sort = sort;
    t.lfg.descending ^= true;
    touch(t);
}
/// Start a new message; it is only on this PC until it is posted (`CreateMessage`).
pub fn create(t: &mut Tcc) {
    if !can_create(t) { return; }
    let group = &t.game.group;
    let (leader_id, leader_name) = match &group.leader { Some(leader) if group.in_group => (leader.player_id, leader.name.clone()), _ => (t.game.me.player_id, t.game.me.name.clone()) };
    let player_count = if group.in_group { group.size() as i32 } else { 1 };
    t.lfg.listings.insert(0, Listing { leader_id, leader_name, message: FIRST_MESSAGE.into(), player_count, temp: true, is_my_lfg: true, created: t.now, ..Listing::default() });
    touch(t);
}
fn edit(t: &mut Tcc, key: (u32, bool), change: impl FnOnce(&mut Listing)) {
    let Some(listing) = t.lfg.listings.iter_mut().find(|l| l.key() == key) else { return };
    change(listing);
    touch(t);
}
pub fn set_message(t: &mut Tcc, key: (u32, bool), message: &str) { edit(t, key, |l| l.message = message.into()); }
pub fn set_raid(t: &mut Tcc, key: (u32, bool), raid: bool) { edit(t, key, |l| l.is_raid = raid); }
pub fn set_menu(t: &mut Tcc, key: (u32, bool), open: bool) {
    for listing in &mut t.lfg.listings { listing.is_popup_open = open && listing.key() == key; }
    touch(t);
}
/// Post the message, a new one or a changed one (`Listing.Post`).
pub fn post(t: &mut Tcc, key: (u32, bool)) {
    let Some(index) = t.lfg.listings.iter().position(|l| l.key() == key && !l.message.is_empty()) else { return };
    let (message, raid) = (t.lfg.listings[index].message.clone(), t.lfg.listings[index].is_raid);
    if t.lfg.listings[index].temp { t.lfg.listings.remove(index); }
    t.send(GameAction::RegisterListing { message, raid });
    t.lfg.reload_at = Some(t.now + RELOAD_AFTER_POST_MS);
    touch(t);
}
/// Take the player's message out of the list, or drop the one not posted yet.
pub fn remove(t: &mut Tcc, key: (u32, bool)) {
    if key.1 {
        t.lfg.listings.retain(|l| l.key() != key);
    } else {
        force_stop_publicize(t);
        t.send(GameAction::RemoveListing);
        reload(t);
    }
    touch(t);
}
/// Open or close a listing; its players are asked for when it opens.
pub fn toggle(t: &mut Tcc, key: (u32, bool)) {
    let Some(listing) = t.lfg.listings.iter_mut().find(|l| l.key() == key && !l.is_popup_open) else { return };
    listing.is_expanded ^= true;
    if listing.is_expanded {
        let (player_id, server_id) = (listing.leader_id, listing.server_id);
        t.lfg.last_clicked = Some((player_id, server_id));
        t.send(GameAction::RequestPartyInfo { player_id, server_id });
    }
    touch(t);
}
pub fn collapse_all(t: &mut Tcc) {
    for listing in t.lfg.listings.iter_mut().filter(|l| !l.is_popup_open) { listing.is_expanded = false; }
    touch(t);
}
pub fn apply(t: &mut Tcc, key: (u32, bool)) {
    let apply_at = t.now + APPLY_COOLDOWN_MS;
    let Some(listing) = t.lfg.listings.iter_mut().find(|l| l.key() == key && l.can_apply) else { return };
    (listing.can_apply, listing.apply_at) = (false, apply_at);
    let (player_id, server_id, name) = (listing.leader_id, listing.server_id, listing.leader_name.clone());
    t.send(GameAction::ApplyToGroup { player_id, server_id });
    chat::system::analyze(t, &format!("@0\u{b}UserName\u{b}{name}"), "SMT_PARTYBOARD_APPLY");
    touch(t);
}
pub fn whisper(t: &mut Tcc, name: &str) { input::type_in_game(t, &format!("/w {name} ")); }
pub fn browse_twitch(t: &mut Tcc, key: (u32, bool)) {
    let link = t.lfg.listings.iter().find(|l| l.key() == key && l.is_twitch()).map(Listing::twitch_link);
    if let Some(link) = link { t.ui(UiAction::OpenUrl(link)); }
}
pub fn refresh_applicants(t: &mut Tcc) { t.send(GameAction::RequestListingCandidates); }
pub fn inspect(t: &mut Tcc, name: &str, server_id: u32) { t.send(GameAction::InspectUser { name: name.into(), server_id }); }
pub fn accept(t: &mut Tcc, name: &str) { let raid = t.game.group.is_raid; t.send(GameAction::GroupInviteUser { name: name.into(), raid }); }
pub fn decline(t: &mut Tcc, player_id: u32, server_id: u32) {
    t.send(GameAction::DeclineUserGroupApply { player_id, server_id });
    refresh_applicants(t);
}
/// Announce the message in chat now and again and again. Turned off, it ends with the current wait (`ToggleAutoPublicize`).
pub fn toggle_auto_publicize(t: &mut Tcc) {
    if !can_toggle_auto(t) { return; }
    if is_auto_publicizing(t) { t.lfg.auto_publicize ^= true; } else if mine(t).is_some_and(|l| !l.temp) { t.lfg.auto_publicize = true; publicize(t); }
    touch(t);
}
fn publicize(t: &mut Tcc) {
    t.send(GameAction::PublicizeListing);
    t.lfg.publicize_at = Some(t.now + i64::from(t.settings.lfg_window_settings.auto_publicize_cooldown.max(1)) * 1000);
}
pub fn add_word(t: &mut Tcc, word: &str) {
    let word = word.trim();
    if word.is_empty() || t.settings.lfg_window_settings.blacklisted_words.iter().any(|w| w == word) { return; }
    t.edit_settings(|s| s.lfg_window_settings.blacklisted_words.push(word.into()));
}
pub fn remove_word(t: &mut Tcc, word: &str) { t.edit_settings(|s| s.lfg_window_settings.blacklisted_words.retain(|w| w != word)); }
/// The window with the unwanted words was closed.
pub fn filter_changed(t: &mut Tcc) {
    t.save_settings();
    let mut listings = std::mem::take(&mut t.lfg.listings);
    listings.retain(|l| l.temp || !is_blacklisted(t, &l.message));
    t.lfg.listings = listings;
    reload(t);
    touch(t);
}

// ---- inside
fn touch(t: &mut Tcc) { t.touch(WindowId::Lfg); }
fn is_blacklisted(t: &Tcc, message: &str) -> bool {
    let message = message.to_lowercase();
    t.settings.lfg_window_settings.blacklisted_words.iter().any(|word| message.contains(&word.to_lowercase()))
}
/// `UpdateIsMyLfg`.
fn mark_mine(t: &mut Tcc) {
    let me = t.game.me.player_id;
    let leader = t.game.group.leader.as_ref().map(|l| l.player_id);
    for l in &mut t.lfg.listings { l.is_my_lfg = l.leader_id == me || Some(l.leader_id) == leader || l.players.iter().any(|p| p.player_id == me); }
}
fn hide_trades(t: &mut Tcc) {
    let hide = t.settings.lfg_window_settings.hide_trade_listings;
    if std::mem::replace(&mut t.lfg.trades_hidden, hide) || !hide { return; }
    t.lfg.listings.retain(|l| l.temp || !l.is_trade());
    touch(t);
}
fn on_event(t: &mut Tcc, event: &Event) {
    match event {
        Event::LoggedIn => request_list(t),
        Event::LoggedOut | Event::Disconnected => { force_stop_publicize(t); t.lfg.queue.clear(); }
        Event::Group(_) | Event::LeaderChanged => { mark_mine(t); touch(t); }
        Event::Settings => hide_trades(t),
        _ => {}
    }
}
fn on_tick(t: &mut Tcc) {
    let now = t.now;
    if t.lfg.reload_at.is_some_and(|at| now >= at) { t.lfg.reload_at = None; reload(t); }
    if !t.lfg.queue.is_empty() && now >= t.lfg.next_request && t.settings.lfg_window_settings.enabled {
        t.lfg.next_request = now + REQUEST_EVERY_MS;
        match t.lfg.queue.pop_front() {
            Some((0, _)) => reload(t),
            Some((player_id, server_id)) => t.send(GameAction::RequestPartyInfo { player_id, server_id }),
            None => {}
        }
    }
    if t.lfg.publicize_at.is_some_and(|at| now >= at) {
        if !t.lfg.auto_publicize || game::is_in_dungeon(t) || mine(t).is_none() { force_stop_publicize(t); } else if t.game.connected { publicize(t); }
    }
    if t.lfg.listings.iter().any(|l| !l.can_apply && now >= l.apply_at) {
        for listing in t.lfg.listings.iter_mut().filter(|l| now >= l.apply_at) { listing.can_apply = true; }
        touch(t);
    }
}
fn on_packet(t: &mut Tcc, p: &Packet) {
    match p.name {
        "S_SHOW_PARTY_MATCH_INFO" => page_arrived(t, p),
        "S_PARTY_MEMBER_INFO" => members_arrived(t, &p.list("members")),
        "S_PARTY_MEMBER_LIST" => {
            if !t.settings.lfg_window_settings.enabled || !t.game.in_game_ui_on { return; }
            refresh_applicants(t);
            if t.lfg.visible { reload(t); }
        }
        "S_SHOW_CANDIDATE_LIST" => {
            let rows = p.list("candidates");
            let found: Vec<_> = rows.iter().map(|row| person(t, row, row.u32("guardId"), row.u32("sectionId"))).collect();
            let Some(listing) = mine_mut(t) else { return };
            listing.applicants.retain(|a| found.iter().any(|f| f.player_id == a.player_id));
            for user in found { if listing.applicants.iter().all(|a| a.player_id != user.player_id) { listing.applicants.push(user); } }
            touch(t);
        }
        "S_OTHER_USER_APPLY_PARTY" => {
            let server_id = if p.has("serverId") { p.u32("serverId") } else { t.game.me.server_id };
            let user = User { player_id: p.u32("pid"), server_id, class: p.class("class"), level: p.u32("level"), name: p.string("name"), online: true, ..User::default() };
            let Some(listing) = mine_mut(t) else { return };
            if listing.applicants.iter().any(|a| a.player_id == user.player_id && a.server_id == user.server_id) { return; }
            listing.applicants.push(user);
            touch(t);
        }
        _ => {}
    }
}
/// Someone in the list, in a group or applying to one.
fn person(t: &Tcc, row: &Row, guard: u32, section: u32) -> User {
    let server_id = if row.has("serverId") { row.u32("serverId") } else { t.game.me.server_id };
    User { player_id: row.u32("playerId"), server_id, class: row.class("class"), level: row.u32("level"), name: row.string("name"),
        location: t.db.section_name(guard, section), online: true, ..User::default() }
}
/// The list comes in pages, each of which has to be asked for.
fn page_arrived(t: &mut Tcc, p: &Packet) {
    let (page, last) = (p.i32("pageCurrent"), p.i32("pageCount"));
    if page == 0 { t.lfg.pages.clear(); }
    t.lfg.pages.extend(p.list("listings").iter().map(|row| Listing { leader_id: row.u32("leaderId"), leader_name: row.string("leader"), message: row.string("message"),
        server_id: if row.has("serverId") { row.u32("serverId") } else { 0 }, is_raid: row.bool("isRaid"), player_count: row.i32("playerCount"), ..Listing::default() }));
    if page < last { return t.send(GameAction::RequestListingsPage { page: page + 1 }); }
    if page > last { return; }
    let listings = std::mem::take(&mut t.lfg.pages);
    t.lfg.total = listings.len();
    t.lfg.listings.retain(|l| l.temp || listings.iter().any(|new| new.leader_id == l.leader_id));
    for listing in listings { add_or_refresh(t, listing); }
    mark_mine(t);
    touch(t);
}
/// `OnPartyMemberInfo`: who is in a group. The layout's names after `level` are off by three bytes (see `packet`):
/// what it calls `unk5` says who leads, `canInvite` who is online, and the place is spread over the fields before.
fn members_arrived(t: &mut Tcc, rows: &[Row]) {
    let leader = rows.iter().find(|row| row.bool("unk5")).map(|row| row.u32("playerId"));
    let known = |l: &Listing| Some(l.leader_id) == leader || rows.iter().any(|row| row.u32("playerId") == l.leader_id);
    let Some(index) = t.lfg.listings.iter().position(known) else { return };
    let players: Vec<_> = rows.iter().map(|row| {
        let (guard, area) = (row.u32("worldMapGuardId") >> 24 | row.u32("areaNameId") << 8, row.u32("areaNameId") >> 24 | row.u32("unk3") << 8 | row.u32("unk4") << 24);
        User { is_leader: row.bool("unk5"), online: row.bool("canInvite"), ..person(t, row, guard, area) }
    }).collect();
    let listing = &mut t.lfg.listings[index];
    let old = (listing.leader_id, listing.server_id);
    listing.is_full_offline = !players.is_empty() && players.iter().all(|p| !p.online);
    listing.player_count = players.len() as i32;
    // Those already there keep their places.
    let place = |user: &User| listing.players.iter().position(|p| p.player_id == user.player_id).unwrap_or(usize::MAX);
    let mut placed: Vec<_> = players.into_iter().map(|user| (place(&user), user)).collect();
    placed.sort_by_key(|(place, _)| *place);
    listing.players = placed.into_iter().map(|(_, user)| user).collect();
    if let Some(leader) = listing.players.iter().find(|p| p.is_leader) {
        (listing.leader_id, listing.leader_name) = (leader.player_id, leader.name.clone());
        if rows[0].has("serverId") { listing.server_id = leader.server_id; }
    }
    if t.lfg.last_clicked == Some(old) {
        listing.is_expanded = true;
        t.lfg.last_clicked = Some((listing.leader_id, listing.server_id));
    }
    mark_mine(t);
    touch(t);
    // Messages in chat show who is in the group they are about.
    for index in 0..t.settings.chat_windows_settings.len() { t.touch(WindowId::Chat(index)); }
}

#[cfg(test)]
mod tests;
