//! Rolling for loot (`LootDistributionViewModel`): the items to be handed out, what to do with each one, and who threw what.
use crate::{group::{is_named, Id}, interop::hotkeys::{shortcut, Shortcut}, notifications, settings::{vk, HotKey, LootWindow}, game::GroupChange,
    Class, Event, Module, NotificationTemplate, NotificationType, Packet, Read, Tcc, UiAction, WindowId};
use std::collections::{BTreeMap, HashMap};

/// What to do with an item, or what someone did (`BidAction`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Bid { #[default] Unset, Pass, Roll }
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Status { #[default] Waiting, Distributing, Distributed, Discarded }
/// One stack of an item (`LootItemViewModel`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Item {
    pub game_id: u64, pub id: u32, pub amount: u32,
    pub status: Status,
    /// What the player wants; `sent` once the game took it.
    pub intent: Bid, pub sent: bool,
    pub winner: String, pub winner_roll: i32,
    pub index: i32,
    /// When to look whether the game took it, and try again if not.
    check_at: Option<i64>,
    /// The key for it is to be pressed after a loading screen, or once the game's chat box is closed.
    after_loading: bool, after_chat: bool,
}
impl Item {
    pub fn can_bid(&self) -> bool { !self.sent && matches!(self.status, Status::Waiting | Status::Distributing) }
    fn set_status(&mut self, status: Status) {
        self.status = status;
        if status != Status::Distributing { self.check_at = None; }
    }
}
/// `LootingGroupMember`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Looter { pub id: Id, pub entity: u64, pub name: String, pub class: Class, pub is_me: bool, pub roll: i32, pub bid: Bid, pub winning: bool }

#[derive(Clone, Debug, Default)]
pub struct State {
    /// In the order they were announced; they only go away all together.
    pub items: Vec<Item>,
    /// The one being handed out, by its place in `items`.
    pub current: Option<usize>,
    /// The player first.
    pub members: Vec<Looter>,
    pub items_left: i32,
    /// Seconds left to decide.
    pub time_left: i32,
    pub list_open: bool,
    /// When the current item was offered, while the time runs.
    pub offered_at: Option<i64>,
    dropped: HashMap<u64, (u32, u32)>,
    /// How many stacks of a size were handed out already, by item and amount.
    given: HashMap<(u32, u32), usize>,
    commit_at: Option<i64>,
    clear_at: Option<i64>,
    /// When to press the key that rolls or passes.
    press_at: Option<i64>,
    /// The settings as of the last look, to notice what changed.
    seen: Option<(bool, i32, Rules)>,
}
pub const MODULE: Module = Module {
    packets: &["S_ASK_BIDDING_RARE_ITEM", "S_RESULT_BIDDING_DICE_THROW", "S_RESULT_ITEM_BIDDING", "S_SET_ITEM_BIDDING_FLAG", "S_UPDATE_BIDDING_COUNT", "S_SPAWN_DROPITEM"],
    on_packet, on_event, on_tick, ..Module::new("loot")
};
/// The game gives a minute for each item.
pub const SECONDS: i32 = 59;
const CLEAR_MS: i64 = 10_000;
const PRESS_AFTER_MS: i64 = 500;
const CHECK_MS: i64 = 1000;
/// Motes and the like: never handed out.
const NO_LOOT: std::ops::RangeInclusive<u32> = 8008..=8023;

// ---- the rules for doing it automatically
/// What the settings say about rolling and passing. The original saves the lists of items but never got to use them.
#[derive(Clone, Debug, Default, PartialEq)]
struct Rules { always_roll: bool, always_pass: bool, roll: Vec<u32>, pass: Vec<u32>, roll_except: bool, pass_except: bool }
impl Rules {
    fn of(s: &LootWindow) -> Self {
        Self { always_roll: s.always_roll, always_pass: s.always_pass, roll: s.auto_roll_items.clone(), pass: s.auto_pass_items.clone(),
            roll_except: s.auto_roll_items_blacklist_mode, pass_except: s.auto_pass_items_blacklist_mode }
    }
}
/// What to do with an item by itself. A listed item is always rolled (or passed); in blacklist mode the list
/// holds the exceptions to "always roll" (or "always pass").
pub fn automatic(s: &LootWindow, item: u32) -> Bid {
    let (roll, pass) = (s.auto_roll_items.contains(&item), s.auto_pass_items.contains(&item));
    if roll && !s.auto_roll_items_blacklist_mode { Bid::Roll }
    else if pass && !s.auto_pass_items_blacklist_mode { Bid::Pass }
    else if s.always_roll && !roll { Bid::Roll }
    else if s.always_pass && !pass { Bid::Pass }
    else { Bid::Unset }
}
fn my_rule(t: &Tcc, item: u32) -> Bid { automatic(&t.settings.loot_distribution_window_settings, item) }

// ---- reading
impl State { pub fn current(&self) -> Option<&Item> { self.items.get(self.current?) } }
/// The part of the time after which the choice is sent by itself.
pub fn delay_factor(t: &Tcc) -> f32 { t.settings.loot_distribution_window_settings.autoroll_delay_sec as f32 / SECONDS as f32 }
/// The stacks of each item, rare ones first.
pub fn groups(t: &Tcc) -> Vec<(u32, Vec<usize>)> {
    let mut groups: BTreeMap<_, Vec<usize>> = BTreeMap::new();
    for (at, item) in t.loot.items.iter().enumerate() {
        let grade = t.db.item(item.id).map_or(0, |known| known.grade.id());
        groups.entry((-grade, item.id)).or_default().push(at);
    }
    groups.into_iter().map(|((_, id), stacks)| (id, stacks)).collect()
}

// ---- done by the player
pub fn show(t: &mut Tcc, on: bool) {
    if t.settings.loot_distribution_window_settings.visible == on { return; }
    t.edit_window(WindowId::LootDistribution, |w, _| w.visible = on);
    t.touch_all();
}
pub fn toggle_list(t: &mut Tcc) { t.loot.list_open ^= true; t.touch(WindowId::LootDistribution); }
/// Choose for one stack; choosing the same again takes it back.
pub fn choose(t: &mut Tcc, at: usize, bid: Bid) {
    let Some(item) = t.loot.items.get_mut(at).filter(|item| item.can_bid()) else { return };
    item.intent = if item.intent == bid { Bid::Unset } else { bid };
    t.touch(WindowId::LootDistribution);
    commit(t, at);
}
/// Choose for every stack of an item. `Unset` waits.
pub fn choose_all(t: &mut Tcc, id: u32, bid: Bid) {
    for at in 0..t.loot.items.len() {
        let item = &mut t.loot.items[at];
        if item.id != id || item.sent { continue; }
        item.intent = bid;
        if bid != Bid::Unset && item.status == Status::Distributing { commit(t, at); }
    }
    t.touch(WindowId::LootDistribution);
}
/// Press the key that rolls or passes in the game's own window (`CommitIntent`).
fn commit(t: &mut Tcc, at: usize) {
    let (loading, typing, now) = (t.game.loading_screen, t.game.in_game_chat_open, t.now);
    let Some(item) = t.loot.items.get_mut(at) else { return };
    // The game takes no keys during a loading screen, and its chat box would swallow them.
    item.after_loading = loading;
    if loading { return; }
    item.after_chat = typing;
    if typing {
        notifications::add(t, "Auto-loot", "Cannot send roll/pass action while chat input is open. Trying again when chat input will be closed.",
            NotificationType::Warning, 5000, NotificationTemplate::Default, -1);
        return;
    }
    if item.status != Status::Distributing { return; }
    if item.intent == Bid::Unset { return; }
    item.check_at = Some(now + CHECK_MS);
    t.loot.press_at = Some(now + PRESS_AFTER_MS);
}

// ---- driven by the game
fn clear(t: &mut Tcc) {
    let state = &mut t.loot;
    state.items.clear();
    state.dropped.clear();
    state.given.clear();
    (state.current, state.offered_at, state.commit_at, state.press_at) = (None, None, None, None);
    (state.time_left, state.items_left) = (SECONDS, 0);
    t.touch(WindowId::LootDistribution);
}
fn on_packet(t: &mut Tcc, p: &Packet) {
    if !t.settings.loot_distribution_window_settings.enabled { return; }
    match p.name {
        "S_SPAWN_DROPITEM" => {
            let item = p.u32("item");
            if t.game.group.in_group && !NO_LOOT.contains(&item) { t.loot.dropped.insert(p.u64("gameId"), (item, p.u32("amount"))); }
            return;
        }
        "S_SET_ITEM_BIDDING_FLAG" => {
            if !p.bool("flag") { return; }
            let game_id = p.u64("gameId");
            if let Some(at) = t.loot.items.iter().position(|item| item.game_id == game_id) {
                let rule = my_rule(t, t.loot.items[at].id);
                let item = &mut t.loot.items[at];
                item.set_status(Status::Waiting);
                if rule != Bid::Unset { item.intent = rule; }
            } else {
                let (id, amount) = t.loot.dropped.get(&game_id).copied().unwrap_or_default();
                let intent = my_rule(t, id);
                t.loot.items.push(Item { game_id, id, amount, intent, index: -1, winner_roll: -1, ..Item::default() });
            }
        }
        "S_ASK_BIDDING_RARE_ITEM" => on_offer(t, p.u32("item"), p.u32("unk3"), p.i32("index")),
        // TCC reads the number from the front of the packet, where the toolbox's layout has an id. Take it there when it looks like a number.
        "S_UPDATE_BIDDING_COUNT" => {
            let front = p.u64("id") as u32;
            t.loot.items_left = (if front < 1000 { front as i32 } else { p.i32("count") }).max(-1) + 1;
        }
        "S_RESULT_BIDDING_DICE_THROW" => on_dice(t, p.u64("id"), p.i32("roll")),
        "S_RESULT_ITEM_BIDDING" => on_result(t),
        _ => return,
    }
    t.touch(WindowId::LootDistribution);
}
/// The next item is being handed out.
fn on_offer(t: &mut Tcc, id: u32, amount: u32, index: i32) {
    t.loot.clear_at = None;
    for member in &mut t.loot.members { (member.roll, member.bid, member.winning) = (0, Bid::Unset, false); }
    // Of several equal stacks the ones handed out before come first.
    let equal: Vec<usize> = t.loot.items.iter().enumerate().filter(|(_, item)| item.id == id && item.amount == amount).map(|(at, _)| at).collect();
    let before = t.loot.given.get(&(id, amount)).copied().unwrap_or(0);
    let at = equal.get(before).or(equal.first()).copied().unwrap_or_else(|| {
        t.loot.items.push(Item { id, amount, winner_roll: -1, ..Item::default() });
        t.loot.items.len() - 1
    });
    let rule = my_rule(t, id);
    let item = &mut t.loot.items[at];
    item.set_status(Status::Distributing);
    item.index = index;
    if item.intent == Bid::Unset { item.intent = rule; }
    let s = &t.settings.loot_distribution_window_settings;
    let (delay, pop_up) = (s.autoroll_delay_sec as i64 * 1000, s.auto_show_upon_roll);
    (t.loot.current, t.loot.time_left, t.loot.offered_at, t.loot.commit_at) = (Some(at), SECONDS, Some(t.now), Some(t.now + delay));
    if pop_up { show(t, true); }
}
/// Someone rolled or passed.
fn on_dice(t: &mut Tcc, named: u64, roll: i32) {
    // Passing is -1, in older versions the highest number there is.
    let roll = if roll == i32::MAX { -1 } else { roll };
    let bid = if roll == -1 { Bid::Pass } else { Bid::Roll };
    let me = &t.game.me;
    if is_named(named, me.entity_id, (me.player_id, me.server_id)) {
        if let Some(item) = t.loot.current.and_then(|at| t.loot.items.get_mut(at)) { (item.intent, item.sent, item.check_at) = (bid, true, None); }
        t.loot.commit_at = None;
    }
    let members = &mut t.loot.members;
    if let Some(member) = members.iter_mut().find(|m| is_named(named, m.entity, m.id)) { (member.roll, member.bid) = (roll, bid); }
    let best = members.iter().map(|m| m.roll).max().unwrap_or(0);
    if best < 1 { return; }
    let winner = members.iter().position(|m| m.roll == best);
    for (at, member) in members.iter_mut().enumerate() { member.winning = Some(at) == winner; }
}
/// The current item found its new owner, or none.
fn on_result(t: &mut Tcc) {
    let state = &mut t.loot;
    if state.members.iter().all(|m| m.roll < 1) { for member in &mut state.members { member.bid = Bid::Pass; } }
    let winner = state.members.iter().find(|m| m.winning && m.roll > 0);
    if let Some(item) = state.current.and_then(|at| state.items.get_mut(at)) {
        if let Some(winner) = winner { (item.winner, item.winner_roll) = (winner.name.clone(), winner.roll); }
        item.set_status(if winner.is_some() { Status::Distributed } else { Status::Discarded });
        *state.given.entry((item.id, item.amount)).or_default() += 1;
    }
    state.offered_at = None;
    state.items_left = (state.items_left - 1).max(0);
    if state.items_left == 0 { state.clear_at = Some(t.now + CLEAR_MS); }
}
/// `UpdateGroupMembers`: whoever stays keeps their roll.
fn follow_group(t: &mut Tcc) {
    let mut old = std::mem::take(&mut t.loot.members);
    let mut members: Vec<Looter> = t.game.group.members.iter().map(|m| {
        let id = (m.player_id, m.server_id);
        let known = old.iter().position(|o| o.id == id).map(|at| old.swap_remove(at));
        Looter { id, entity: m.entity_id, name: m.name.clone(), class: m.class, is_me: t.game.is_me_id(id.0, id.1), ..known.unwrap_or_default() }
    }).collect();
    members.sort_by_key(|m| !m.is_me);
    t.loot.members = members;
    t.touch(WindowId::LootDistribution);
}
fn on_event(t: &mut Tcc, event: &Event) {
    match event {
        Event::Group(GroupChange::Disbanded) => {
            show(t, false);
            clear(t);
            t.loot.clear_at = None;
            t.loot.members.clear();
        }
        Event::Group(_) => follow_group(t),
        Event::LoggedOut => { show(t, false); clear(t); t.loot.members.clear(); }
        Event::LoadingScreen(_) | Event::InGameChat(_) => {
            let loading = matches!(event, Event::LoadingScreen(_));
            for at in 0..t.loot.items.len() {
                let item = &t.loot.items[at];
                if if loading { item.after_loading } else { item.after_chat } { commit(t, at); }
            }
        }
        Event::HotKey(key) => {
            let bid = match shortcut(t, *key) {
                Some(Shortcut::LootRoll) => Bid::Roll, Some(Shortcut::LootPass) => Bid::Pass,
                Some(Shortcut::LootWait) => Bid::Unset, _ => return,
            };
            if let Some(id) = t.loot.current().map(|item| item.id) { choose_all(t, id, bid); }
        }
        Event::Settings => on_settings(t),
        _ => {}
    }
}
fn on_settings(t: &mut Tcc) {
    let s = &t.settings.loot_distribution_window_settings;
    let now = (s.enabled, s.autoroll_delay_sec, Rules::of(s));
    let Some(before) = t.loot.seen.replace(now.clone()) else { return };
    if before.0 && !now.0 { show(t, false); clear(t); }
    if before.1 != now.1 && t.loot.commit_at.is_some() { t.loot.commit_at = Some(t.now + now.1 as i64 * 1000); }
    if before.2 != now.2 {
        for at in 0..t.loot.items.len() {
            let rule = my_rule(t, t.loot.items[at].id);
            let item = &mut t.loot.items[at];
            if !item.sent { item.intent = rule; }
        }
    }
}
fn on_tick(t: &mut Tcc) {
    if t.loot.seen.is_none() {
        on_settings(t);
        // It never opens by itself when TCC starts.
        show(t, false);
        t.loot.time_left = SECONDS;
    }
    if let Some(offered) = t.loot.offered_at {
        let left = (SECONDS as i64 - (t.now - offered) / 1000).max(0) as i32;
        if std::mem::replace(&mut t.loot.time_left, left) != left { t.touch(WindowId::LootDistribution); }
    }
    let due = |at: Option<i64>| at.is_some_and(|at| t.now >= at);
    let (clear_now, commit_now, press_now) = (due(t.loot.clear_at), due(t.loot.commit_at), due(t.loot.press_at));
    if clear_now { t.loot.clear_at = None; show(t, false); clear(t); }
    if commit_now {
        t.loot.commit_at = None;
        if let Some(at) = t.loot.current { commit(t, at); }
    }
    if press_now {
        t.loot.press_at = None;
        // The choice may have changed since.
        let key = t.loot.current().filter(|item| item.can_bid() && item.status == Status::Distributing).and_then(|item| match item.intent {
            Bid::Unset => None, Bid::Pass => Some(vk::PAGE_DOWN), Bid::Roll => Some(vk::PAGE_UP),
        });
        if let Some(key) = key { t.ui(UiAction::PressKey(HotKey::new(key, 0))); }
    }
    let Some(at) = t.loot.current else { return };
    let item = &mut t.loot.items[at];
    if item.check_at.is_some_and(|when| t.now >= when) { item.check_at = None; if !item.sent { commit(t, at); } }
}

#[cfg(test)]
mod tests;
