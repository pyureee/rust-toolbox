//! The party and raid window (`GroupWindowViewModel`): bars, effects, ready checks, rolls and aggro of every member.
//! `t.game.group` is the list as the game sends it; the members here are what the window shows of them.
use crate::{abnormality::AbnormalityDuration, buffs, chat, enums::*, game::User, Event, GameAction, Module, Packet, Read, Tcc, WindowId};

/// Player and server number: what the party packets name a member by.
pub type Id = (u32, u32);
#[derive(Clone, Debug, Default)]
pub struct State {
    pub members: Vec<User>,
    pub raid: bool,
    pub rolling: bool,
    /// The player leads the party, also when the settings keep them out of the window.
    pub leader_override: bool,
    /// Warriors in defensive stance: they stand with the tanks.
    tanks: Vec<Id>,
    /// Where the fight is, inside Harrowhold.
    harrowhold: Option<HarrowholdPhase>,
    /// A ready check runs. Its result stays for a moment after the end.
    checking: bool,
    check_ends: Option<i64>,
    /// The member under the mouse, and those it left less than a second ago: their put away effects are shown.
    hovered: Option<Id>,
    left: Vec<(Id, i64)>,
    /// The window is switched on. `None` until the first look at the settings.
    enabled: Option<bool>,
}
pub const MODULE: Module = Module {
    packets: &[
        "S_USER_EFFECT", "S_GET_USER_LIST", "S_LEAVE_PARTY", "S_BAN_PARTY", "S_LOGIN", "S_RETURN_TO_LOBBY", "S_LOAD_TOPO", "S_SPAWN_USER", "S_DESPAWN_USER",
        "S_SPAWN_NPC", "S_PARTY_MEMBER_BUFF_UPDATE", "S_PARTY_MEMBER_ABNORMAL_ADD", "S_PARTY_MEMBER_ABNORMAL_DEL", "S_PARTY_MEMBER_ABNORMAL_CLEAR",
        "S_PARTY_MEMBER_ABNORMAL_REFRESH", "S_CHANGE_PARTY_MANAGER", "S_PARTY_MEMBER_LIST", "S_LEAVE_PARTY_MEMBER", "S_BAN_PARTY_MEMBER",
        "S_LOGOUT_PARTY_MEMBER", "S_PARTY_MEMBER_CHANGE_HP", "S_PARTY_MEMBER_CHANGE_MP", "S_PARTY_MEMBER_CHANGE_STAMINA", "S_PLAYER_CHANGE_STAMINA",
        "S_PARTY_MEMBER_STAT_UPDATE", "S_PARTY_MEMBER_INTERVAL_POS_UPDATE", "S_CHECK_TO_READY_PARTY", "S_CHECK_TO_READY_PARTY_FIN", "S_ABNORMALITY_BEGIN",
        "S_ABNORMALITY_REFRESH", "S_ABNORMALITY_END", "S_ASK_BIDDING_RARE_ITEM", "S_RESULT_BIDDING_DICE_THROW", "S_RESULT_ITEM_BIDDING",
    ],
    on_packet, on_event, on_tick, ..Module::new("group")
};
/// The result of a ready check stays this long.
const READY_MS: i64 = 4000;
const CLOSE_AFTER_MS: i64 = 1000;
/// The warrior stances the game tells only to those nearby.
const STANCES: std::ops::RangeInclusive<u32> = 100_101..=100_203;
const DEFENSIVE_STANCES: std::ops::RangeInclusive<u32> = 100_200..=100_203;
/// The one debuff that matters in Harrowhold: who has to take the boss next.
const AGGRO_STACKS: u32 = 950_023;

// ---- reading
/// Which parts of a member are drawn: a big group hides more of them (`GroupMemberBase.Show...`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Shown { pub hp: bool, pub mp: bool, pub st: bool, pub buffs: bool, pub debuffs: bool, /** The compact look of a raid. */ pub compact: bool }
pub fn shown(t: &Tcc) -> Shown {
    let (s, size) = (&t.settings.group_window_settings, t.group.members.len() as u32);
    Shown { hp: size <= s.hide_hp_threshold, mp: size <= s.hide_mp_threshold, st: size <= s.hide_st_threshold && t.game.server.region == "EU",
        buffs: size <= s.hide_buffs_threshold, debuffs: size <= s.hide_debuffs_threshold, compact: size > s.group_size_threshold }
}
/// Whether a class has a third bar worth showing.
pub fn has_stamina(class: Class) -> bool {
    matches!(class, Class::Valkyrie | Class::Archer | Class::Brawler | Class::Gunner | Class::Lancer | Class::Ninja | Class::Warrior)
}
impl State {
    pub fn role(&self, user: &User) -> Role { if self.tanks.contains(&id(user)) { Role::Tank } else { user.role() } }
    pub fn get(&self, id: Id) -> Option<&User> { self.members.iter().find(|m| (m.player_id, m.server_id) == id) }
    fn get_mut(&mut self, id: Id) -> Option<&mut User> { self.members.iter_mut().find(|m| (m.player_id, m.server_id) == id) }
    pub fn ready_count(&self) -> usize { self.members.iter().filter(|m| m.ready == ReadyStatus::Ready).count() }
    pub fn alive_count(&self) -> usize { self.members.iter().filter(|m| m.alive).count() }
    /// The members of one role by class; for `None` everyone, healers first, then tanks.
    pub fn column(&self, role: Option<Role>) -> Vec<&User> {
        let mut column: Vec<_> = self.members.iter().filter(|m| m.visible && role.is_none_or(|role| self.role(m) == role)).collect();
        column.sort_by_key(|m| (-self.role(m).id(), m.class));
        column
    }
}
pub fn id(user: &User) -> Id { (user.player_id, user.server_id) }
/// Dice packets name someone by the entity or, since patch 108, by server and player number in the same eight bytes.
pub fn is_named(named: u64, entity: u64, (player, server): Id) -> bool {
    named != 0 && (named == entity || (named >> 32) as u32 == player && named as u32 == server)
}
pub fn am_i_leader(t: &Tcc) -> bool { t.group.leader_override || t.group.members.iter().any(|m| m.is_leader && m.name == t.game.me.name) }
fn my_id(t: &Tcc) -> Id { (t.game.me.player_id, t.game.me.server_id) }

// ---- the buttons next to the members
pub fn show_loot(t: &mut Tcc) { crate::loot::show(t, true); }
pub fn configure(t: &mut Tcc) { buffs::configure(t); }
pub fn leave(t: &mut Tcc) { t.send(GameAction::LeaveGroup); }
pub fn disband(t: &mut Tcc) { if am_i_leader(t) { t.send(GameAction::DisbandGroup); } }
pub fn reset_instance(t: &mut Tcc) { if am_i_leader(t) { t.send(GameAction::ResetInstance); } }

/// The mouse came to a member or left them: effects that are put away show meanwhile (`SetAbnormalitiesVisibility`).
pub fn hover(t: &mut Tcc, member: Id, inside: bool) {
    if inside {
        t.group.left.retain(|(id, _)| *id != member);
        if t.group.hovered.replace(member) == Some(member) { return; }
        put_away(t, member, false);
    } else if t.group.hovered == Some(member) {
        t.group.hovered = None;
        t.group.left.push((member, t.now + CLOSE_AFTER_MS));
    }
}
fn put_away(t: &mut Tcc, member: Id, away: bool) {
    let Some(user) = t.group.get_mut(member) else { return };
    let mut changed = false;
    for effect in user.buffs.iter_mut().chain(&mut user.debuffs).filter(|effect| effect.can_be_hidden && effect.is_hidden != away) {
        (effect.is_hidden, changed) = (away, true);
    }
    if changed { t.touch(WindowId::Group); }
}

// ---- changing
/// Mark who the boss is looking at (0 for nobody).
pub fn set_aggro(t: &mut Tcc, target: u64) {
    let mut changed = false;
    for member in &mut t.group.members {
        let aggro = target != 0 && member.alive && member.entity_id == target;
        changed |= std::mem::replace(&mut member.has_aggro, aggro) != aggro;
    }
    if changed { t.touch(WindowId::Group); }
}
/// Change someone's bars, and draw again only when that can be seen.
fn change_bars(t: &mut Tcc, member: Id, change: impl FnOnce(&mut User)) {
    let shown = shown(t);
    let amount = t.settings.group_window_settings.hp_label_mode == GroupHpLabelMode::Amount;
    let look = |u: &User| {
        let part = |on: bool, factor: f64| if on { (factor * 200.) as i32 } else { 0 };
        (part(shown.hp, u.hp_factor()), part(shown.mp, u.mp_factor()), part(shown.st, u.st_factor()), if shown.hp && amount {
            u.hp } else { 0 }, u.level, u.alive, u.has_aggro)
    };
    let Some(user) = t.group.get_mut(member) else { return };
    let before = look(user);
    change(user);
    if before != look(user) { t.touch(WindowId::Group); }
}
/// Someone got an effect, or it was renewed (`BeginOrRefreshAbnormality`).
fn add_effect(t: &mut Tcc, member: Id, effect: u32, duration: u32, stacks: i32) {
    let Some(ab) = t.db.abnormality(effect).filter(|ab| ab.can_show()).cloned() else { return };
    let (now, shown, lists, size) = (t.now, shown(t), &t.settings.abnormality_settings.group, t.group.members.len() as u32);
    let (allowed, collapsible) = (lists.can_show(effect, t.game.me.class), lists.can_collapse(effect));
    let settings = &t.settings.group_window_settings;
    let animated = size < settings.disable_abnormalities_animation_threshold;
    let debuff = ab.is_debuff();
    if debuff && effect != AGGRO_STACKS && settings.show_only_aggro_stacks && t.group.harrowhold.is_some_and(|phase| phase >= HarrowholdPhase::Phase2) { return; }
    let open = t.group.hovered == Some(member) || t.group.left.iter().any(|(id, _)| *id == member);
    let Some(user) = t.group.get_mut(member) else { return };
    let mut visible = if debuff { shown.debuffs } else { shown.buffs && allowed };
    if debuff && !ab.is_buff && !user.debuff_ids.contains(&effect) {
        visible |= shown.hp && user.debuff_ids.is_empty();
        user.debuff_ids.push(effect);
    }
    let stance = user.class == Class::Warrior && DEFENSIVE_STANCES.contains(&effect);
    // The whitelist is about buffs only.
    if debuff || allowed {
        let (entity, list) = (user.entity_id, if debuff { &mut user.debuffs } else { &mut user.buffs });
        if let Some(old) = list.iter_mut().find(|e| e.abnormality.id == effect) {
            old.refresh(duration, stacks, now);
        } else {
            let mut new = AbnormalityDuration::new(ab, duration, stacks, entity, animated, collapsible, now);
            new.is_hidden = collapsible && !open;
            list.push(new);
        }
    }
    if stance && !t.group.tanks.contains(&member) { t.group.tanks.push(member); visible = true; }
    if visible { t.touch(WindowId::Group); }
}
fn end_effect(t: &mut Tcc, member: Id, effect: u32) {
    let shown = shown(t);
    let Some(user) = t.group.get_mut(member) else { return };
    let had = (user.buffs.len(), user.debuffs.len(), user.is_debuffed());
    user.buffs.retain(|e| e.abnormality.id != effect);
    user.debuffs.retain(|e| e.abnormality.id != effect);
    user.debuff_ids.retain(|debuff| *debuff != effect);
    let mut visible = shown.buffs && had.0 != user.buffs.len() || shown.debuffs && had.1 != user.debuffs.len() || shown.hp && had.2 != user.is_debuffed();
    if DEFENSIVE_STANCES.contains(&effect) {
        let tanks = t.group.tanks.len();
        t.group.tanks.retain(|tank| *tank != member);
        visible |= tanks != t.group.tanks.len();
    }
    if visible { t.touch(WindowId::Group); }
}
fn clear_effects(user: &mut User) { user.buffs.clear(); user.debuffs.clear(); user.debuff_ids.clear(); }
fn clear_all_effects(t: &mut Tcc) {
    if t.group.members.is_empty() { return; }
    t.group.members.iter_mut().for_each(clear_effects);
    t.touch(WindowId::Group);
}
fn clear(t: &mut Tcc) {
    let state = &mut t.group;
    let had = !std::mem::take(&mut state.members).is_empty();
    (state.raid, state.rolling, state.leader_override) = (false, false, false);
    (state.checking, state.check_ends, state.hovered) = (false, None, None);
    state.tanks.clear();
    state.left.clear();
    if had { t.touch(WindowId::Group); }
}

// ---- lines in the chat, as the game words them
fn tell(t: &mut Tcc, name: &str, party: &str, raid: &str) {
    if t.group.raid { chat::system::analyze(t, &format!("@0\u{b}PartyPlayerName\u{b}{name}"), raid) }
    else { chat::system::analyze(t, &format!("@0\u{b}PartyPlayerName\u{b}{name}\u{b}party\u{b}party"), party) }
}
fn tell_online(t: &mut Tcc, name: &str, online: bool) {
    chat::system::analyze(t, &format!("@0\u{b}UserName\u{b}{name}"), if online { "TCC_PARTY_MEMBER_LOGON" } else { "TCC_PARTY_MEMBER_LOGOUT" });
}

/// Bring the members in line with the game's list (`AddOrUpdateMember`). `quiet` when the list is not news.
fn adopt_list(t: &mut Tcc, quiet: bool) {
    let list = t.game.group.members.clone();
    t.group.raid = t.game.group.is_raid;
    let (me, my_server) = (t.game.me.name.clone(), t.game.me.server_id);
    for new in &list {
        let is_me = new.name == me;
        let visible = !(is_me && t.settings.group_window_settings.ignore_me);
        if !visible { t.group.leader_override = new.is_leader; }
        if let Some(old) = t.group.get_mut((new.player_id, new.server_id)) {
            let came_or_went = old.online != new.online;
            if came_or_went { old.set_online(new.online); }
            (old.entity_id, old.is_leader, old.order, old.awakened, old.visible) = (new.entity_id, new.is_leader, new.order, new.awakened, visible);
            (old.max_st, old.st) = (new.max_st, new.st);
            if came_or_went { tell_online(t, &new.name, new.online); }
            continue;
        }
        let mut user = User { visible, in_range: is_me || t.game.nearby_players.contains_key(&new.entity_id),
            location: t.db.section_name(new.guard_id, new.section_id), ..User::from(new) };
        if user.server_id == 0 { user.server_id = my_server; }
        t.group.members.push(user);
        if !quiet { tell(t, &new.name, "SMT_JOIN_PARTY_PARTYPLAYER", "SMT_JOIN_UNIONPARTY_PARTYPLAYER"); }
    }
    t.touch(WindowId::Group);
}
fn remove(t: &mut Tcc, member: Id, kicked: bool) {
    let Some(at) = t.group.members.iter().position(|m| id(m) == member) else { return };
    let user = t.group.members.remove(at);
    t.group.tanks.retain(|tank| *tank != member);
    t.touch(WindowId::Group);
    if !kicked { tell(t, &user.name, "SMT_LEAVE_PARTY_PARTYPLAYER", "SMT_LEAVE_UNIONPARTY_PARTYPLAYER"); }
}

fn start_roll(t: &mut Tcc) {
    t.group.rolling = true;
    for member in &mut t.group.members { member.is_rolling = true; }
    t.touch(WindowId::Group);
}
fn set_roll(t: &mut Tcc, named: u64, result: i32) {
    // Someone who passes throws the highest number there is.
    let result = if result == i32::MAX { -1 } else { result };
    let members = &mut t.group.members;
    if let Some(member) = members.iter_mut().find(|m| is_named(named, m.entity_id, id(m))) {
        member.roll_result = result;
        if result == -1 { member.is_rolling = false; }
    }
    let best = members.iter().map(|m| m.roll_result).max();
    let winner = members.iter().position(|m| Some(m.roll_result) == best);
    for (at, member) in members.iter_mut().enumerate() { member.is_winning = Some(at) == winner && member.roll_result != -1; }
    t.touch(WindowId::Group);
}
fn end_roll(t: &mut Tcc) {
    t.group.rolling = false;
    for member in &mut t.group.members { (member.is_rolling, member.is_winning, member.roll_result) = (false, false, 0); }
    t.touch(WindowId::Group);
}
/// An answer to the ready check (`SetReadyStatus`). The first one starts it: everyone else is still to answer.
fn on_ready(t: &mut Tcc, p: &Packet) {
    for row in p.list("members") {
        if !std::mem::replace(&mut t.group.checking, true) {
            t.group.check_ends = None;
            for member in &mut t.group.members { member.ready = ReadyStatus::Undefined; }
        }
        if let Some(member) = t.group.get_mut((row.u32("playerId"), row.u32("serverId"))) {
            member.ready = if row.u32("status") == 1 { ReadyStatus::Ready } else { ReadyStatus::NotReady };
        }
    }
    t.touch(WindowId::Group);
}

// ---- driven by the game
fn on_packet(t: &mut Tcc, p: &Packet) {
    if !t.settings.group_window_settings.enabled { return; }
    let member = || (p.u32("playerId"), p.u32("serverId"));
    match p.name {
        "S_PARTY_MEMBER_CHANGE_HP" => change_bars(t, member(), |u| (u.hp, u.max_hp) = (p.i64("currentHp"), p.i64("maxHp"))),
        "S_PARTY_MEMBER_CHANGE_MP" => change_bars(t, member(), |u| (u.mp, u.max_mp) = (p.i32("currentMp"), p.i32("maxMp"))),
        "S_PARTY_MEMBER_CHANGE_STAMINA" => change_bars(t, member(), |u| (u.st, u.max_st) = (p.i32("currentRe"), p.i32("maxRe"))),
        "S_PLAYER_CHANGE_STAMINA" => {
            let (st, max) = (t.game.me.st as i32, t.game.me.max_st);
            change_bars(t, my_id(t), |u| (u.st, u.max_st) = (st, max));
        }
        "S_PARTY_MEMBER_STAT_UPDATE" => {
            let mut died = None;
            change_bars(t, member(), |u| {
                (u.hp, u.max_hp, u.mp, u.max_mp, u.level) = (p.i64("curHp"), p.i64("maxHp"), p.i32("curMp"), p.i32("maxMp"), p.u32("level"));
                let alive = p.bool("alive");
                if u.alive && !alive { died = Some(u.name.clone()); u.hp = 0; }
                u.alive = alive;
                if !alive { u.has_aggro = false; }
            });
            if let Some(name) = died { tell(t, &name, "SMT_BATTLE_PARTY_DIE", "SMT_BATTLE_PARTY_DIE"); }
        }
        "S_PARTY_MEMBER_ABNORMAL_ADD" | "S_PARTY_MEMBER_ABNORMAL_REFRESH" => add_effect(t, member(), p.u32("id"), p.i32("duration") as u32, p.i32("stacks")),
        "S_PARTY_MEMBER_ABNORMAL_DEL" => end_effect(t, member(), p.u32("id")),
        "S_PARTY_MEMBER_ABNORMAL_CLEAR" => if let Some(user) = t.group.get_mut(member()) { clear_effects(user); t.touch(WindowId::Group); },
        "S_PARTY_MEMBER_BUFF_UPDATE" => for row in p.list("abnormals") { add_effect(t, member(), row.u32("id"),
            row.i32("duration") as u32, row.i32("stacks")); },
        "S_ABNORMALITY_BEGIN" | "S_ABNORMALITY_REFRESH" => {
            let (target, effect) = (p.u64("target"), p.u32("id"));
            let to = if t.game.is_me(target) {
                if t.group.members.len() as u32 > t.settings.group_window_settings.disable_abnormalities_threshold { return; }
                my_id(t)
            } else {
                // The party packets leave out the stances of warriors.
                if p.name == "S_ABNORMALITY_REFRESH" || !STANCES.contains(&effect) { return; }
                let Some(user) = t.group.members.iter().find(|m| m.entity_id == target) else { return };
                id(user)
            };
            add_effect(t, to, effect, p.i64("duration").clamp(0, u32::MAX as i64) as u32, p.i32("stacks"));
        }
        "S_ABNORMALITY_END" => {
            let (target, effect) = (p.u64("target"), p.u32("id"));
            let of = if t.game.is_me(target) { my_id(t) } else {
                if !STANCES.contains(&effect) { return; }
                let Some(user) = t.group.members.iter().find(|m| m.entity_id == target) else { return };
                id(user)
            };
            end_effect(t, of, effect);
        }
        // Only a tooltip shows the place, and it reads it when it opens.
        "S_PARTY_MEMBER_INTERVAL_POS_UPDATE" => {
            if t.game.civil_unrest_zone() || t.group.get(member()).is_none() { return; }
            let (place, channel) = (t.db.continent_name(p.u32("zone")), p.i32("unk"));
            let place = place.map_or_else(|| "Unknown".into(), |place| if channel > 1000 { place } else { format!("{place} ch.{channel}") });
            if let Some(user) = t.group.get_mut(member()) { user.location = place; }
        }
        "S_SPAWN_USER" => if let Some(user) = t.group.get_mut(member()) {
            user.entity_id = p.u64("gameId");
            if !std::mem::replace(&mut user.in_range, true) { t.touch(WindowId::Group); }
        },
        "S_DESPAWN_USER" => {
            let (entity, me) = (p.u64("gameId"), my_id(t));
            let Some(user) = t.group.members.iter_mut().find(|m| m.entity_id == entity && id(m) != me) else { return };
            if std::mem::take(&mut user.in_range) { t.touch(WindowId::Group); }
        }
        // `CheckHarrowholdPhase` of the boss window.
        "S_SPAWN_NPC" => if p.u32("huntingZoneId") == 950 && !p.bool("villager") {
            t.group.harrowhold = match p.u32("templateId") {
                1100..=1103 => Some(HarrowholdPhase::Phase1), 1000 => Some(HarrowholdPhase::Phase2), 2000 => Some(HarrowholdPhase::Balistas),
                3000 => Some(HarrowholdPhase::Phase3), 4000 => Some(HarrowholdPhase::Phase4), _ => t.group.harrowhold,
            };
        },
        "S_USER_EFFECT" => if t.group.harrowhold.is_none() && p.i32("circle") == AggroCircle::Main.id() && p.i32("operation") == AggroAction::Add.id() {
            set_aggro(t, p.u64("target"));
        },
        "S_PARTY_MEMBER_LIST" => adopt_list(t, false),
        "S_LEAVE_PARTY_MEMBER" => remove(t, member(), false),
        "S_BAN_PARTY_MEMBER" => remove(t, member(), true),
        "S_LOGOUT_PARTY_MEMBER" => if let Some(user) = t.group.get_mut(member()) {
            let name = user.name.clone();
            user.set_online(false);
            clear_effects(user);
            t.touch(WindowId::Group);
            tell_online(t, &name, false);
        },
        "S_CHANGE_PARTY_MANAGER" => {
            let name = p.str("name");
            for member in &mut t.group.members { member.is_leader = member.name == name; }
            t.group.leader_override = name == t.game.me.name;
            t.touch(WindowId::Group);
        }
        "S_CHECK_TO_READY_PARTY" => on_ready(t, p),
        "S_CHECK_TO_READY_PARTY_FIN" => { t.group.checking = false; t.group.check_ends = Some(t.now + READY_MS); }
        "S_ASK_BIDDING_RARE_ITEM" => start_roll(t),
        "S_RESULT_BIDDING_DICE_THROW" => {
            if !t.group.rolling { start_roll(t); }
            set_roll(t, p.u64("id"), p.i32("roll"));
        }
        "S_RESULT_ITEM_BIDDING" => end_roll(t),
        "S_LOAD_TOPO" => { t.group.harrowhold = None; clear_all_effects(t); set_aggro(t, 0); }
        "S_GET_USER_LIST" | "S_LEAVE_PARTY" | "S_BAN_PARTY" | "S_LOGIN" | "S_RETURN_TO_LOBBY" => clear(t),
        _ => {}
    }
}
fn on_event(t: &mut Tcc, event: &Event) {
    match event {
        Event::Teleported => {
            let me = my_id(t);
            for member in &mut t.group.members { member.in_range = id(member) == me; }
            t.touch(WindowId::Group);
        }
        Event::Encounter(false) => set_aggro(t, 0),
        Event::Disconnected => clear_all_effects(t),
        Event::Settings => {
            let (enabled, ignore_me) = (t.settings.group_window_settings.enabled, t.settings.group_window_settings.ignore_me);
            // While it is off nothing is kept, so take over the party as it is now.
            match t.group.enabled.replace(enabled) {
                Some(true) if !enabled => clear(t),
                Some(false) if enabled => adopt_list(t, true),
                _ => {}
            }
            for member in t.group.members.iter_mut().filter(|m| m.name == t.game.me.name) { member.visible = !ignore_me; }
            t.touch(WindowId::Group);
        }
        _ => {}
    }
}
fn on_tick(t: &mut Tcc) {
    if t.group.enabled.is_none() { t.group.enabled = Some(t.settings.group_window_settings.enabled); }
    if t.group.check_ends.is_some_and(|at| t.now >= at) {
        t.group.check_ends = None;
        for member in &mut t.group.members { member.ready = ReadyStatus::None; }
        t.touch(WindowId::Group);
    }
    while let Some(at) = t.group.left.iter().position(|(_, at)| t.now >= *at) {
        let (member, _) = t.group.left.remove(at);
        put_away(t, member, true);
    }
}

#[cfg(test)]
mod tests;
