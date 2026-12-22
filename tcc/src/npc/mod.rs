//! Bosses and other enemies (`NpcWindowViewModel`), Harrowhold's dragons and guild towers included.
//!
//! In a raid the health of a boss changes hundreds of times a second. A new value only waits in its [`Npc`]; it is
//! shown twice a second, or at once when the player's own hit caused it.
use crate::{abnormality::{Abnormality, ENDLESS_MS}, civil_unrest, db, enums::*, group, Event, Module, Packet, Read, Tcc, UiAction, WindowId};
use std::{collections::HashMap, sync::Arc};

mod model;
#[cfg(test)]
mod tests;
pub use model::*;

#[derive(Clone, Debug, Default)]
pub struct State {
    /// Every enemy around, shown or not, in the order they came.
    pub list: Vec<Npc>,
    /// Harrowhold's dragons wait here until all four are known.
    held: Vec<Npc>,
    pub phase: HarrowholdPhase,
    /// The dragon in whose corner the player stands.
    pub selected_dragon: Option<u64>,
    tower_names: HashMap<u64, String>,
    pub guild_ids: HashMap<u64, u32>,
    /// The health of enemies that went out of sight.
    saved_hp: HashMap<u64, f64>,
    /// Effects on enemies TCC doesn't know yet.
    pending: Vec<Pending>,
    flushed_at: i64,
}
impl Default for HarrowholdPhase { fn default() -> Self { Self::None } }
#[derive(Clone, Debug)]
struct Pending { target: u64, abnormality: Arc<Abnormality>, ends: i64, endless: bool, stacks: i32 }

pub const MODULE: Module = Module {
    packets: &["S_SPAWN_NPC", "S_DESPAWN_NPC", "S_BOSS_GAGE_INFO", "S_CREATURE_CHANGE_HP", "S_SHOW_HP", "S_NPC_STATUS", "S_USER_EFFECT",
        "S_ABNORMALITY_BEGIN", "S_ABNORMALITY_REFRESH", "S_ABNORMALITY_END", "S_GUILD_TOWER_INFO", "S_DUNGEON_EVENT_MESSAGE", "C_PLAYER_LOCATION",
        "S_LOAD_TOPO", "S_SPAWN_ME", "S_LOGIN", "S_RETURN_TO_LOBBY", "S_GET_USER_LIST"],
    on_packet, on_event, on_tick, ..Module::new("npc")
};
const REFRESH_MS: i64 = 500;
/// Above this many small enemies each is only an icon.
const COMPACT_ABOVE: usize = 6;
/// The order of the dragons in the window.
const DRAGONS: [Dragon; 4] = [Dragon::Umbradrax, Dragon::Ignidrax, Dragon::Terradrax, Dragon::Aquadrax];

// ---- reading
pub fn find(t: &Tcc, entity: u64) -> Option<&Npc> { t.npc.list.iter().find(|npc| npc.entity == entity) }
fn by_hp<'a>(npcs: impl Iterator<Item = &'a Npc>) -> Vec<&'a Npc> {
    let mut npcs: Vec<_> = npcs.collect();
    npcs.sort_by(|a, b| a.hp.total_cmp(&b.hp));
    npcs
}
/// The big gauges (`Bams`), the weakest first.
pub fn bosses(t: &Tcc) -> Vec<&Npc> { by_hp(t.npc.list.iter().filter(|npc| npc.visible && npc.is_boss && !npc.is_tower())) }
/// The small ones (`Mobs`), the weakest first.
pub fn mobs(t: &Tcc) -> Vec<&Npc> { by_hp(t.npc.list.iter().filter(|npc| npc.visible && !npc.is_boss && !npc.is_tower())) }
pub fn towers(t: &Tcc) -> Vec<&Npc> { by_hp(t.npc.list.iter().filter(|npc| npc.is_tower())) }
pub fn dragons(t: &Tcc) -> impl Iterator<Item = &Npc> { t.npc.list.iter().filter(|npc| npc.is_dragon()) }
/// `IsCompact`: too many small enemies for a bar each.
pub fn is_compact(t: &Tcc) -> bool { t.npc.list.iter().filter(|npc| npc.visible && !npc.is_boss).count() > COMPACT_ABOVE }
pub fn guild_of(t: &Tcc, tower: u64) -> u32 { t.npc.guild_ids.get(&tower).copied().unwrap_or(0) }
/// `EntityIdToNameConverter`, `EntityIdToClassConverter`: who a boss looks at.
pub fn target_of<'a>(t: &'a Tcc, npc: &Npc) -> (&'a str, Class) {
    if npc.target == 0 { ("", Class::None) }
    else if t.game.is_me(npc.target) { (&t.game.me.name, t.game.me.class) }
    else if t.game.is_spawned(npc.target) { (t.game.entity_name(npc.target), t.game.entity_class(npc.target)) }
    else { ("", Class::None) }
}

// ---- what the player does
/// Copy the health of everything shown (a double click on the window).
pub fn copy_hp(t: &mut Tcc) {
    let text: String = t.npc.list.iter().filter(|npc| npc.visible).map(|npc| format!("{}: {:.0}%\\", npc.name, npc.percentage())).collect();
    if !text.is_empty() { t.ui(UiAction::Copy(text)); }
}
/// Show this kind of enemy with a big gauge, or with a small one (`Npc.Override`).
pub fn toggle_boss(t: &mut Tcc, entity: u64) {
    let Some((zone, template, boss)) = find(t, entity).map(|npc| (npc.zone, npc.template, !npc.is_boss)) else { return };
    db::edit_boss(t, zone, template, boss);
    for npc in t.npc.list.iter_mut().filter(|npc| (npc.zone, npc.template) == (zone, template)) { npc.is_boss = boss; }
    t.touch(WindowId::Boss);
}
/// Never show this kind of enemy again (`Npc.Blacklist`). The settings can bring it back.
pub fn blacklist(t: &mut Tcc, entity: u64) {
    let Some((zone, template)) = find(t, entity).map(|npc| (npc.zone, npc.template)) else { return };
    db::edit_hidden(t, zone, template, true);
    t.npc.list.retain(|npc| (npc.zone, npc.template) != (zone, template));
    t.touch(WindowId::Boss);
}

// ---- enemies come and go
fn at(t: &Tcc, entity: u64) -> Option<usize> { t.npc.list.iter().position(|npc| npc.entity == entity) }
/// `AddNPC`. Gives its place in the list, unless it is not to be shown or has to wait.
fn add(t: &mut Tcc, entity: u64, zone: u32, template: u32, is_boss: bool, visible: bool) -> Option<usize> {
    if template == 0 || zone == 0 || zone == 1023 || !is_boss && t.settings.npc_window_settings.hide_adds { return None; }
    let monster = t.db.monster(template, zone);
    if monster.is_some_and(|monster| monster.is_hidden) { return None; }
    let mut npc = Npc::new(entity, zone, template, monster, is_boss, visible, t.settings.ethical_mode);
    let now = t.now;
    t.npc.pending.retain(|pending| {
        if pending.target != entity { return true; }
        let left = pending.ends - now;
        if pending.endless || left > 0 { npc.affect(pending.abnormality.clone(), if pending.endless { i32::MAX as u32 } else { left as u32 }, pending.stacks, now); }
        false
    });
    if let Some(hp) = t.npc.saved_hp.get(&entity) { npc.hp = *hp; }
    if npc.is_tower() {
        npc.is_boss = true;
        npc.visible = true;
        if let Some(name) = t.npc.tower_names.get(&entity).cloned() {
            npc.name.clone_from(&name);
            civil_unrest::set_guild_name(t, guild_of(t, entity), &name);
        }
    } else if npc.is_dragon() {
        hold_dragon(t, npc);
        return at(t, entity);
    }
    let drawn = npc.drawn();
    t.npc.list.push(npc);
    if drawn { t.touch(WindowId::Boss); }
    Some(t.npc.list.len() - 1)
}
/// The dragons are shown together, always in the same order (`HandleNewPh1Dragon`).
fn hold_dragon(t: &mut Tcc, dragon: Npc) {
    let state = &mut t.npc;
    if state.held.iter().any(|held| held.template == dragon.template) { return; }
    state.held.push(dragon);
    let order = |npc: &Npc| DRAGONS.iter().position(|dragon| dragon.id() as u32 == npc.template);
    if state.held.len() + state.list.iter().filter(|npc| npc.is_dragon()).count() < DRAGONS.len() { return; }
    state.list.append(&mut state.held);
    state.list.sort_by_key(order);
    t.touch(WindowId::Boss);
}
fn clear(t: &mut Tcc) {
    t.npc.held.clear();
    t.npc.selected_dragon = None;
    if t.npc.list.is_empty() { return; }
    t.npc.list.clear();
    t.touch(WindowId::Boss);
}
/// Show all health that waited (`FlushCache`).
fn flush(t: &mut Tcc) {
    t.npc.flushed_at = t.now;
    let mut changed = false;
    for npc in &mut t.npc.list { changed |= npc.flush(t.now) && npc.drawn(); }
    if changed { t.touch(WindowId::Boss); }
}
#[derive(Clone, Copy, PartialEq)]
enum Source { Gage, Me, Other }
/// Someone's health changed: from now on it is shown (`AddOrUpdateNpc`, `SetHP`).
fn set_hp(t: &mut Tcc, index: usize, max_hp: i64, hp: i64, source: Source) {
    let now = t.now;
    let npc = &mut t.npc.list[index];
    let mut changed = npc.set_max_hp(max_hp as f64, now);
    npc.has_gage |= source == Source::Gage;
    // A boss with a gage of its own tells its health better than a hit does.
    if source != Source::Me || !npc.has_gage { npc.waiting_hp = Some(hp as f64); }
    let appeared = !npc.visible;
    if appeared { npc.appear(); }
    if appeared || source == Source::Me { changed |= npc.flush(now); }
    if appeared || changed && npc.drawn() { t.touch(WindowId::Boss); }
}
fn on_spawn(t: &mut Tcc, p: &Packet) {
    if p.bool("villager") { return; }
    let (entity, zone, template) = (p.u64("gameId"), p.u32("huntingZoneId"), p.u32("templateId"));
    check_phase(t, zone, template);
    let Some((is_boss, max_hp)) = t.db.shown_monster(template, zone).map(|monster| (monster.is_boss, monster.max_hp as f64)) else { return };
    if !is_boss && t.settings.npc_window_settings.hide_adds { return; }
    let visible = is_boss && is_field_boss(zone, template);
    let known = match at(t, entity) {
        // It left a moment ago and is back: the one that is fading out would take the new one with it.
        Some(index) if t.npc.list[index].leaving.is_some() => { t.npc.list.remove(index); t.touch(WindowId::Boss); None }
        known => known,
    };
    let Some(index) = known.or_else(|| add(t, entity, zone, template, is_boss, visible)) else { return };
    let (now, npc) = (t.now, &mut t.npc.list[index]);
    npc.set_remaining(p.i32("remainingEnrageTime"), now);
    if known.is_some() {
        npc.set_max_hp(max_hp, now);
        npc.waiting_hp = Some(max_hp);
        if !npc.is_tower() && std::mem::replace(&mut npc.visible, visible) != visible { t.touch(WindowId::Boss); }
    }
}
fn on_despawn(t: &mut Tcc, p: &Packet) {
    let entity = p.u64("gameId");
    let Some(index) = at(t, entity) else { return };
    flush(t);
    let now = t.now;
    let npc = &mut t.npc.list[index];
    let out_of_view = p.i32("type") == DespawnType::OutOfView.id();
    if out_of_view { t.npc.saved_hp.insert(entity, npc.hp); } else { t.npc.saved_hp.remove(&entity); }
    let drawn = npc.drawn();
    if !npc.visible || npc.is_tower() || npc.is_dragon() { t.npc.list.remove(index); }
    else if npc.leaving.is_none() {
        npc.leaving = Some(now);
        npc.effects.clear();
    }
    if t.npc.selected_dragon == Some(entity) { t.npc.selected_dragon = None; }
    if drawn { t.touch(WindowId::Boss); }
    // `Game.Encounter`: no enemy is left standing, so the fight is over.
    if !t.npc.list.iter().any(|npc| npc.visible && npc.hp > 0.) && std::mem::take(&mut t.game.encounter) { t.emit(Event::Encounter(false)); }
}

// ---- what happens to them
fn set_target(t: &mut Tcc, entity: u64, target: u64) -> Option<&Npc> {
    let index = at(t, entity)?;
    let npc = &mut t.npc.list[index];
    if (npc.target, npc.aggro) != (target, AggroCircle::Main) {
        (npc.target, npc.aggro) = (target, AggroCircle::Main);
        if npc.visible { t.touch(WindowId::Boss); }
    }
    Some(&t.npc.list[index])
}
fn on_status(t: &mut Tcc, p: &Packet) {
    let (entity, target) = (p.u64("gameId"), p.u64("target"));
    let Some(index) = at(t, entity) else { return };
    let (now, npc) = (t.now, &mut t.npc.list[index]);
    let timed = npc.set_remaining(p.i32("remainingEnrageTime"), now);
    if (npc.set_enraged(p.bool("enraged"), now) || timed) && npc.drawn() { t.touch(WindowId::Boss); }
    // The original hands over the boss instead of its target, which takes the mark off everyone until the next change.
    // In Harrowhold nobody is marked, there the members' aggro stacks tell.
    if set_target(t, entity, target).is_some_and(|npc| npc.visible && npc.is_boss) {
        let target = if t.npc.phase == HarrowholdPhase::None { target } else { 0 };
        group::set_aggro(t, target);
    }
}
fn on_effect(t: &mut Tcc, p: &Packet) {
    let (target, id) = (p.u64("target"), p.u32("id"));
    if t.game.is_me(target) { return; }
    let index = at(t, target);
    if index.is_none() && t.game.nearby_players.contains_key(&target) { return; }
    let Some(known) = t.db.abnormality(id).filter(|ab| ab.can_show()).cloned() else { return };
    let (duration, stacks, now) = (p.i64("duration").clamp(0, u32::MAX as i64) as u32, p.i32("stacks"), t.now);
    let endless = duration >= ENDLESS_MS;
    let abnormality = if known.infinity == endless { known } else { Arc::new(Abnormality { infinity: endless, ..(*known).clone() }) };
    match index {
        Some(index) if t.npc.list[index].leaving.is_none() => {
            t.npc.list[index].affect(abnormality, duration, stacks, now);
            if t.npc.list[index].drawn() { t.touch(WindowId::Boss); }
        }
        Some(_) => {}
        None => {
            t.npc.pending.retain(|p| (p.endless || p.ends > now) && (p.target, p.abnormality.id) != (target, id));
            t.npc.pending.push(Pending { target, abnormality, ends: now + duration as i64, endless, stacks });
        }
    }
}
fn on_effect_end(t: &mut Tcc, target: u64, id: u32) {
    let Some(index) = at(t, target) else { return t.npc.pending.retain(|p| (p.target, p.abnormality.id) != (target, id)) };
    let npc = &mut t.npc.list[index];
    let before = npc.effects.len();
    npc.effects.retain(|effect| effect.abnormality.id != id);
    if npc.effects.len() != before && npc.drawn() { t.touch(WindowId::Boss); }
}

// ---- Harrowhold
/// `CheckHarrowholdPhase`: who appears tells which part of the fight this is.
fn check_phase(t: &mut Tcc, zone: u32, template: u32) {
    if zone != 950 { return; }
    let phase = match template {
        1100..=1103 => HarrowholdPhase::Phase1, 1000 => HarrowholdPhase::Phase2, 2000 => HarrowholdPhase::Balistas,
        3000 => HarrowholdPhase::Phase3, 4000 => HarrowholdPhase::Phase4, _ => return,
    };
    if std::mem::replace(&mut t.npc.phase, phase) != phase { t.touch(WindowId::Boss); }
}
/// The four dragons share the room; the player fights the one in whose quarter they stand (`CheckCurrentDragon`).
fn dragon_at(x: f64, y: f64) -> Dragon {
    let (x, y) = (x + 7672., y + 84453.);
    match (y > 0.8 * x - 78., y > -1.3 * x - 94.) {
        (true, true) => Dragon::Aquadrax, (true, false) => Dragon::Umbradrax, (false, true) => Dragon::Terradrax, (false, false) => Dragon::Ignidrax,
    }
}
fn select_dragon(t: &mut Tcc, dragon: Dragon) {
    let mut changed = false;
    for npc in t.npc.list.iter_mut().filter(|npc| npc.is_dragon()) {
        let selected = npc.template == dragon.id() as u32;
        changed |= std::mem::replace(&mut npc.selected, selected) != selected;
        if selected { changed |= t.npc.selected_dragon.replace(npc.entity) != Some(npc.entity); }
    }
    if changed { t.touch(WindowId::Boss); }
}
/// The dragons raise their shields together, and lose them one by one (`OnDungeonEventMessage`).
fn on_dungeon_message(t: &mut Tcc, message: &str) {
    let (wanted, shield) = match message.strip_prefix("@dungeon:").and_then(|id| id.parse().ok()) {
        Some(9950045) => (None, ShieldStatus::On),
        Some(9950113) => (Some(Dragon::Aquadrax), ShieldStatus::Broken),
        Some(9950114) => (Some(Dragon::Umbradrax), ShieldStatus::Broken),
        Some(9950115) => (Some(Dragon::Ignidrax), ShieldStatus::Broken),
        Some(9950116) => (Some(Dragon::Terradrax), ShieldStatus::Broken),
        _ => return,
    };
    let now = t.now;
    for npc in t.npc.list.iter_mut().filter(|npc| npc.is_dragon() && wanted.is_none_or(|dragon| dragon.id() as u32 == npc.template)) { npc.set_shield(shield, now); }
    t.touch(WindowId::Boss);
}

// ---- driven by the game
fn on_packet(t: &mut Tcc, p: &Packet) {
    if !t.settings.npc_window_settings.enabled { return; }
    match p.name {
        "S_CREATURE_CHANGE_HP" => if let Some(index) = at(t, p.u64("target")) {
            let source = if t.game.is_me(p.u64("source")) { Source::Me } else { Source::Other };
            set_hp(t, index, p.i64("maxHp"), p.i64("curHp"), source);
        },
        "S_SHOW_HP" => if t.settings.npc_window_settings.accurate_hp {
            if let Some(index) = at(t, p.u64("gameId")) { set_hp(t, index, p.i64("maxHp"), p.i64("curHp"), Source::Other); }
        },
        "S_BOSS_GAGE_INFO" => {
            let entity = p.u64("id");
            let index = at(t, entity).or_else(|| add(t, entity, p.u32("huntingZoneId"), p.u32("templateId"), true, true));
            if let Some(index) = index { set_hp(t, index, p.i64("maxHp"), p.i64("curHp"), Source::Gage); }
        }
        "S_NPC_STATUS" => on_status(t, p),
        "S_USER_EFFECT" => { set_target(t, p.u64("source"), p.u64("target")); }
        "S_ABNORMALITY_BEGIN" | "S_ABNORMALITY_REFRESH" => on_effect(t, p),
        "S_ABNORMALITY_END" => on_effect_end(t, p.u64("target"), p.u32("id")),
        "S_SPAWN_NPC" => on_spawn(t, p),
        "S_DESPAWN_NPC" => on_despawn(t, p),
        "C_PLAYER_LOCATION" => if t.npc.phase == HarrowholdPhase::Phase1 {
            let (x, y, _) = p.vec3("loc");
            select_dragon(t, dragon_at(x, y));
        },
        "S_DUNGEON_EVENT_MESSAGE" => if t.npc.phase == HarrowholdPhase::Phase1 { on_dungeon_message(t, p.str("message")); },
        "S_GUILD_TOWER_INFO" => {
            let (tower, name) = (p.u64("towerId"), p.string("guildName"));
            t.npc.guild_ids.insert(tower, p.u32("guildId"));
            if let Some(index) = at(t, tower) { t.npc.list[index].name.clone_from(&name); t.touch(WindowId::Boss); }
            t.npc.tower_names.insert(tower, name);
        }
        "S_LOAD_TOPO" => {
            if std::mem::replace(&mut t.npc.phase, HarrowholdPhase::None) != HarrowholdPhase::None { t.touch(WindowId::Boss); }
            t.npc.tower_names.clear();
            t.npc.pending.clear();
            t.npc.saved_hp.clear();
        }
        "S_SPAWN_ME" | "S_LOGIN" | "S_RETURN_TO_LOBBY" | "S_GET_USER_LIST" => clear(t),
        _ => {}
    }
}
fn on_event(t: &mut Tcc, event: &Event) {
    match event {
        Event::Disconnected => clear(t),
        Event::Settings => {
            let settings = &t.settings.npc_window_settings;
            if !settings.enabled { clear(t); }
            else if settings.hide_adds { t.npc.list.retain(|npc| npc.is_boss); }
        }
        _ => {}
    }
}
fn on_tick(t: &mut Tcc) {
    if t.npc.list.is_empty() { return; }
    if t.now - t.npc.flushed_at >= REFRESH_MS { flush(t); }
    let (now, before) = (t.now, t.npc.list.len());
    t.npc.list.retain(|npc| !npc.is_gone(now));
    let mut changed = t.npc.list.len() != before;
    for npc in &mut t.npc.list { changed |= npc.tick(now) && npc.drawn(); }
    if changed { t.touch(WindowId::Boss); }
}
