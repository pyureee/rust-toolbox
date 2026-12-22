//! The buff window, and what the player chose to see (`AbnormalityWindowViewModel`, the effects and shields of `Player.cs`).
//! The effects themselves are in `t.game.me`: `buffs`, `debuffs`, `inf_buffs`, `debuff_ids`, `shields`.
use crate::{abnormality::{Abnormality, AbnormalityDuration, ENDLESS_MS}, chat, db, enums::*, Event, Module, Packet, Read, Tcc, UiAction, WindowId};
use std::{collections::HashSet, sync::Arc};

#[derive(Clone, Debug, Default)]
pub struct State {
    /// The mouse is on the window, or left it less than a second ago: effects that are usually put away are shown.
    pub open: bool,
    pub mouse_inside: bool,
    pub left_at: i64,
    /// The player whose aura is worn while they are near (a joke of TCC's author).
    foglio: u64,
}
pub const MODULE: Module = Module {
    packets: &["S_ABNORMALITY_BEGIN", "S_ABNORMALITY_REFRESH", "S_ABNORMALITY_END", "S_ABNORMALITY_DAMAGE_ABSORB", "S_SPAWN_USER", "S_DESPAWN_USER",
        "S_LOGIN", "S_LOAD_TOPO", "S_RETURN_TO_LOBBY", "S_GET_USER_LIST"],
    on_packet, on_event, on_tick, ..Module::new("buffs")
};
pub const CLOSE_AFTER_MS: i64 = 1000;
const FOGLIO_AURA: u32 = 10241024;
const COOLDOWN_BOMB: u32 = 303401008;
/// What the EP perk makes of a sorcerer's shield, by its level (`EpDataProvider`).
const MANA_BARRIER: [f64; 21] = [1.00, 1.11, 1.14, 1.17, 1.20, 1.23, 1.25, 1.28, 1.31, 1.34, 1.37, 1.39, 1.42, 1.45, 1.48, 1.51, 1.53, 1.56, 1.59, 1.62, 1.65];

// ---- reading
/// Every effect on the player, also the ones put away.
pub fn mine(t: &Tcc) -> impl Iterator<Item = &AbnormalityDuration> {
    let me = &t.game.me;
    me.inf_buffs.iter().chain(&me.buffs).chain(&me.debuffs)
}
pub fn find(t: &Tcc, id: u32) -> Option<&AbnormalityDuration> { mine(t).find(|effect| effect.abnormality.id == id) }
pub fn has(t: &Tcc, id: u32) -> bool { find(t, id).is_some() }
/// One row of the window: without what is put away, special ones first, then in the order they came.
pub fn row(effects: &[AbnormalityDuration]) -> Vec<&AbnormalityDuration> {
    let mut shown: Vec<_> = effects.iter().filter(|effect| !effect.is_hidden).collect();
    shown.sort_by_key(|effect| (-effect.abnormality.kind.id(), effect.can_be_hidden, effect.arrived));
    shown
}

// ---- changing
/// The player got an effect, or it was renewed (`Player.UpdateAbnormality`). `duration` decides whether it is endless.
pub fn update(t: &mut Tcc, id: u32, duration: u32, stacks: i32) {
    let Some(known) = t.db.abnormality(id).cloned() else { return };
    if !known.can_show() || !t.settings.abnormality_settings.own.can_show(id, t.game.me.class) { return; }
    let endless = duration >= ENDLESS_MS;
    let ab = if known.infinity == endless { known } else { Arc::new(Abnormality { infinity: endless, ..(*known).clone() }) };
    let (now, collapsible, open) = (t.now, t.settings.abnormality_settings.own.can_collapse(id), t.buffs.open);
    let me = &mut t.game.me;
    let (list, others) = match (ab.is_debuff(), endless) {
        (true, _) => (&mut me.debuffs, None),
        (_, true) => (&mut me.inf_buffs, Some(&mut me.buffs)),
        (_, false) => (&mut me.buffs, Some(&mut me.inf_buffs)),
    };
    // An effect that stopped (or started) being endless moves to the other row and keeps its age.
    let moved = others.and_then(|others| others.iter().position(|e| e.abnormality.id == id).map(|at| others.remove(at)));
    let new = moved.is_none() && !list.iter().any(|e| e.abnormality.id == id);
    if let Some(moved) = moved { list.push(moved); }
    if let Some(effect) = list.iter_mut().find(|e| e.abnormality.id == id) {
        effect.refresh(duration, stacks, now);
        effect.abnormality = ab.clone();
    } else {
        let mut effect = AbnormalityDuration::new(ab.clone(), duration, stacks, me.entity_id, true, collapsible, now);
        effect.is_hidden = collapsible && !open;
        list.push(effect);
        if ab.is_debuff() && !ab.is_buff && !me.debuff_ids.contains(&id) { me.debuff_ids.push(id); t.touch(WindowId::Character); }
    }
    if new && ab.is_shield { add_shield(t, &ab); }
    t.touch(WindowId::Buffs);
}
/// An effect of the player is over (`Player.EndAbnormality`).
pub fn end(t: &mut Tcc, id: u32) {
    let me = &mut t.game.me;
    let mut found = false;
    for list in [&mut me.buffs, &mut me.inf_buffs, &mut me.debuffs] {
        if let Some(at) = list.iter().position(|effect| effect.abnormality.id == id) { list.remove(at); found = true; }
    }
    if !found { return; }
    let debuffed = me.debuff_ids.len();
    me.debuff_ids.retain(|debuff| *debuff != id);
    let mut character = debuffed != me.debuff_ids.len();
    if me.shields.remove(&id).is_some() { refresh_shield(t); character = true; }
    if character { t.touch(WindowId::Character); }
    t.touch(WindowId::Buffs);
}
/// Nothing is on the player any more: another place, another character, or no game.
pub fn clear(t: &mut Tcc) {
    let me = &mut t.game.me;
    for list in [&mut me.buffs, &mut me.debuffs, &mut me.inf_buffs] { list.clear(); }
    me.debuff_ids.clear();
    me.shields.clear();
    (me.shield, me.max_shield) = (0., 0);
    t.touch(WindowId::Buffs);
    t.touch(WindowId::Character);
}
fn add_shield(t: &mut Tcc, ab: &Abnormality) {
    let (size, resistance) = (ab.shield_size, t.game.me.magical_resistance.max(0) as u32);
    let size = match (t.game.me.class, ab.id) {
        (Class::Sorcerer, _) => (MANA_BARRIER[(t.game.ep.mana_barrier_level as usize).min(20)] * size as f64).round() as u32,
        (Class::Mystic, 702001) => size + resistance * 50 / 100,
        (Class::Priest, 800304) => size + resistance * 65 / 100,
        (_, 702001 | 800304) => size + 25_000,
        _ => size,
    };
    let me = &mut t.game.me;
    me.shields.insert(ab.id, size);
    // As in the original, the maximum grows with every shield until none is left.
    me.max_shield = me.shields.values().fold(me.max_shield, |sum, shield| sum.saturating_add(*shield));
    refresh_shield(t);
    t.touch(WindowId::Character);
}
fn refresh_shield(t: &mut Tcc) {
    let me = &mut t.game.me;
    me.shield = me.shields.values().map(|shield| *shield as f32).sum();
    if me.shields.is_empty() { me.max_shield = 0; }
}
/// A shield took a hit meant for the player (`Player.DamageShield`).
pub fn damage_shield(t: &mut Tcc, damage: u32) {
    let Some(mut first) = t.game.me.shields.first_entry() else { return };
    let left = first.get().saturating_sub(damage);
    first.insert(left);
    refresh_shield(t);
    t.touch(WindowId::Character);
}

/// The mouse came to the window or left it (`OnWindowMouseEnter`, `OnWindowMouseLeave`).
pub fn hover(t: &mut Tcc, inside: bool) {
    if std::mem::replace(&mut t.buffs.mouse_inside, inside) == inside { return; }
    if inside { set_open(t, true); } else { t.buffs.left_at = t.now; }
    t.touch(WindowId::Buffs);
}
fn set_open(t: &mut Tcc, open: bool) {
    t.buffs.open = open;
    let me = &mut t.game.me;
    for effect in me.buffs.iter_mut().chain(&mut me.inf_buffs).chain(&mut me.debuffs).filter(|effect| effect.can_be_hidden) { effect.is_hidden = !open; }
    t.touch(WindowId::Buffs);
}
/// Mark an effect as a favourite or not (`MarkAsFavorite`): it gets a golden edge and comes first.
pub fn toggle_favorite(t: &mut Tcc, id: u32) {
    if !t.db.abnormality(id).is_some_and(|ab| can_be_favorite(ab)) { return; }
    let on = !t.settings.abnormality_settings.is_favorite(id);
    t.edit_settings(|s| {
        let favorites = &mut s.abnormality_settings.favorites;
        if on { favorites.push(id) } else { favorites.retain(|favorite| *favorite != id) }
    });
    let kind = if on { AbnormalityType::Special } else { AbnormalityType::Buff };
    db::edit(t, |db| if let Some(ab) = db.abnormalities.get_mut(&id) { Arc::make_mut(ab).kind = kind });
}
pub fn can_be_favorite(ab: &Abnormality) -> bool { ab.is_buff && matches!(ab.kind, AbnormalityType::Buff | AbnormalityType::Special) }
/// Favourites are drawn as special ones; the tables are fresh after a change of language.
fn adopt_favorites(t: &mut Tcc) {
    let favorites: HashSet<u32> = t.settings.abnormality_settings.favorites.iter().copied()
        .filter(|id| t.db.abnormality(*id).is_some_and(|ab| ab.kind == AbnormalityType::Buff)).collect();
    if favorites.is_empty() { return; }
    db::edit(t, |db| for id in favorites { if let Some(ab) = db.abnormalities.get_mut(&id) { Arc::make_mut(ab).kind = AbnormalityType::Special; } });
}
/// "Configure buffs": the button, the shortcut and the settings open the same window.
pub fn configure(t: &mut Tcc) { t.ui(UiAction::Show(WindowId::SelfAbnormalConfig)); }

// ---- driven by the game
fn on_packet(t: &mut Tcc, p: &Packet) {
    match p.name {
        "S_ABNORMALITY_BEGIN" | "S_ABNORMALITY_REFRESH" if t.game.is_me(p.u64("target")) => {
            let id = p.u32("id");
            update(t, id, p.i64("duration").clamp(0, u32::MAX as i64) as u32, p.i32("stacks"));
            if p.name == "S_ABNORMALITY_BEGIN" && id == COOLDOWN_BOMB { bombed(t, p.u64("source")); }
        }
        "S_ABNORMALITY_END" if t.game.is_me(p.u64("target")) => end(t, p.u32("id")),
        "S_ABNORMALITY_DAMAGE_ABSORB" if t.game.is_me(p.u64("target")) => damage_shield(t, p.u32("damage")),
        "S_SPAWN_USER" if matches!(p.str("name"), "Foglio" | "Folyemi") && p.u32("serverId") == 2800 && !t.game.civil_unrest_zone() => {
            t.buffs.foglio = p.u64("gameId");
            update(t, FOGLIO_AURA, i32::MAX as u32, 1);
            let Some(name) = t.db.abnormality(FOGLIO_AURA).map(|ab| ab.name.clone()) else { return };
            chat::system::analyze(t, &format!("@0\u{b}AbnormalName\u{b}{name}"), "SMT_BATTLE_BUFF_DEBUFF");
        }
        "S_DESPAWN_USER" if t.buffs.foglio != 0 && p.u64("gameId") == t.buffs.foglio => { t.buffs.foglio = 0; end(t, FOGLIO_AURA); }
        "S_LOGIN" | "S_LOAD_TOPO" | "S_RETURN_TO_LOBBY" | "S_GET_USER_LIST" => clear(t),
        _ => {}
    }
}
/// Someone threw a cooldown bomb at the player: say who (`AddCooldownBombMessage`).
fn bombed(t: &mut Tcc, by: u64) {
    if t.game.is_me(by) { return; }
    let user = t.game.nearby_players.get(&by).map_or("An unknown player", |(name, _)| name);
    let Some(item) = t.db.item(281026) else { return };
    let parameters = format!("@0\u{b}UserName\u{b}{user}\u{b}ItemName\u{b}<{}>", item.name);
    chat::system::analyze(t, &parameters, "TCC_MT_USER_THROW_BOMB");
}
fn on_event(t: &mut Tcc, event: &Event) {
    match event {
        Event::Disconnected => clear(t),
        Event::DbLoaded => adopt_favorites(t),
        Event::HotKey(key) if *key == t.settings.abnormal_settings_hotkey => configure(t),
        _ => {}
    }
}
fn on_tick(t: &mut Tcc) {
    if t.buffs.open && !t.buffs.mouse_inside && t.now - t.buffs.left_at >= CLOSE_AFTER_MS { set_open(t, false); }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing;
    use toolbox_core::codec::FieldValue as V;

    const ME: u64 = 7;
    fn ab(id: u32, kind: AbnormalityType, shield: u32) -> (u32, Arc<Abnormality>) {
        (id, Arc::new(Abnormality { id, name: format!("Effect {id}"), kind, is_buff: matches!(kind, AbnormalityType::Buff | AbnormalityType::Special), is_show: true,
            is_shield: shield > 0, shield_size: shield, ..Default::default() }))
    }
    fn tcc() -> Tcc {
        let mut t = testing::tcc();
        t.game.me.entity_id = ME;
        t.settings.abnormality_settings.own.show_all = true;
        db::edit(&mut t, |db| db.abnormalities.extend([ab(1, AbnormalityType::Buff, 0), ab(2, AbnormalityType::Special, 0), ab(3, AbnormalityType::Debuff, 0),
            ab(4, AbnormalityType::Buff, 1000), ab(5, AbnormalityType::Buff, 500), ab(702001, AbnormalityType::Buff, 100)]));
        t
    }
    fn send(t: &mut Tcc, name: &'static str, target: u64, id: u32, duration: i64) {
        let now = t.now;
        t.packet(&testing::packet(name, now, [("target", V::UInt64(target)), ("source", V::UInt64(1)), ("id", V::UInt32(id)), ("duration", V::Int64(duration)), ("stacks", V::Int32(2))]));
    }
    fn ids(list: &[AbnormalityDuration]) -> Vec<u32> { row(list).iter().map(|e| e.abnormality.id).collect() }

    #[test]
    fn effects_go_to_their_rows_in_order() {
        let mut t = tcc();
        send(&mut t, "S_ABNORMALITY_BEGIN", ME, 1, 5000);
        send(&mut t, "S_ABNORMALITY_BEGIN", ME, 2, 5000);
        send(&mut t, "S_ABNORMALITY_BEGIN", ME, 3, 5000);
        send(&mut t, "S_ABNORMALITY_BEGIN", 99, 4, 5000);
        send(&mut t, "S_ABNORMALITY_BEGIN", ME, 12345, 5000);
        assert_eq!((ids(&t.game.me.buffs), ids(&t.game.me.debuffs), ids(&t.game.me.inf_buffs)), (vec![2, 1], vec![3], vec![]));
        assert!(t.game.me.is_debuffed());
        // Renewed without an end: it changes the row and is not doubled.
        send(&mut t, "S_ABNORMALITY_REFRESH", ME, 1, i32::MAX as i64);
        assert_eq!((ids(&t.game.me.buffs), ids(&t.game.me.inf_buffs)), (vec![2], vec![1]));
        assert!(find(&t, 1).unwrap().endless());
        send(&mut t, "S_ABNORMALITY_END", ME, 1, 0);
        send(&mut t, "S_ABNORMALITY_END", ME, 3, 0);
        assert!(!has(&t, 1) && !t.game.me.is_debuffed());
        let load = testing::packet("S_LOAD_TOPO", t.now, []);
        t.packet(&load);
        assert_eq!(mine(&t).count(), 0);
    }
    #[test]
    fn only_chosen_effects_are_shown() {
        let mut t = tcc();
        t.settings.abnormality_settings.own.show_all = false;
        t.game.me.class = Class::Archer;
        t.settings.abnormality_settings.own.list_mut(Class::Archer).push(1);
        t.settings.abnormality_settings.own.list_mut(Class::Priest).push(2);
        for id in [1, 2, 3] { update(&mut t, id, 1000, 1); }
        assert_eq!(mine(&t).map(|e| e.abnormality.id).collect::<Vec<_>>(), [1]);
    }
    #[test]
    fn shields_add_up_and_take_damage() {
        let mut t = tcc();
        update(&mut t, 4, 5000, 1);
        assert_eq!((t.game.me.shield, t.game.me.max_shield), (1000., 1000));
        update(&mut t, 5, 5000, 1);
        assert_eq!((t.game.me.shield, t.game.me.max_shield), (1500., 2500));
        let hit = testing::packet("S_ABNORMALITY_DAMAGE_ABSORB", t.now, [("target", V::UInt64(ME)), ("damage", V::UInt32(300))]);
        t.packet(&hit);
        assert_eq!(t.game.me.shield, 1200.);
        damage_shield(&mut t, 5000);
        assert_eq!(t.game.me.shield, 500.);
        end(&mut t, 4);
        end(&mut t, 5);
        assert_eq!((t.game.me.shield, t.game.me.max_shield), (0., 0));
        update(&mut t, 702001, 5000, 1);
        assert_eq!(t.game.me.shield, 25_100.);
        clear(&mut t);
        (t.game.me.class, t.game.me.magical_resistance) = (Class::Mystic, 1000);
        update(&mut t, 702001, 5000, 1);
        assert_eq!(t.game.me.shield, 600.);
    }
    #[test]
    fn put_away_effects_show_while_the_mouse_is_there() {
        let mut t = tcc();
        t.settings.abnormality_settings.own.collapsible.push(1);
        update(&mut t, 1, 50_000, 1);
        update(&mut t, 2, 50_000, 1);
        assert_eq!(ids(&t.game.me.buffs), [2]);
        hover(&mut t, true);
        assert_eq!(ids(&t.game.me.buffs), [2, 1]);
        hover(&mut t, false);
        let now = t.now;
        t.tick(now + 900);
        assert_eq!(ids(&t.game.me.buffs), [2, 1]);
        t.tick(now + 1000);
        assert_eq!(ids(&t.game.me.buffs), [2]);
    }
    #[test]
    fn favorites_become_special() {
        let mut t = tcc();
        toggle_favorite(&mut t, 1);
        toggle_favorite(&mut t, 3);
        assert_eq!(t.settings.abnormality_settings.favorites, [1]);
        assert_eq!(t.db.abnormality(1).unwrap().kind, AbnormalityType::Special);
        toggle_favorite(&mut t, 1);
        assert_eq!(t.db.abnormality(1).unwrap().kind, AbnormalityType::Buff);
    }
}
