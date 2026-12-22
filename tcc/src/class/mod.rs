//! The class window: one layout with its own countdowns and counters per class (`ClassWindowViewModel`).
use crate::{enums::*, packet::Read, skill::{Cooldown, Skill}, Event, Module, Packet, Tcc, WindowId};
pub mod archer; pub mod berserker; pub mod brawler; pub mod gunner; pub mod lancer; pub mod mystic; pub mod ninja; pub mod priest;
pub mod reaper; pub mod slayer; pub mod sorcerer; pub mod valkyrie; pub mod warrior;

#[derive(Clone, Debug, Default)]
pub struct State {
    pub layout: Layout,
    /// Stamina, rage, willpower, ragnarok... whatever the class builds up.
    pub stamina: StatTracker,
    /// Enemies carrying this class's mark.
    pub marked: Vec<u64>,
}
/// What the current class keeps track of.
#[derive(Clone, Debug, Default)]
pub enum Layout {
    #[default] None,
    Warrior(warrior::Warrior), Lancer(lancer::Lancer), Slayer(slayer::Slayer), Berserker(berserker::Berserker), Sorcerer(sorcerer::Sorcerer),
    Archer(archer::Archer), Priest(priest::Priest), Mystic(mystic::Mystic), Reaper(reaper::Reaper), Gunner(gunner::Gunner),
    Brawler(brawler::Brawler), Ninja(ninja::Ninja), Valkyrie(valkyrie::Valkyrie),
}
impl Layout {
    /// A fresh one for a character of this class. `new` finds its skills in `t.db`.
    pub fn new(class: Class, t: &Tcc) -> Self {
        match class {
            Class::Warrior => Self::Warrior(warrior::Warrior::new(t)), Class::Lancer => Self::Lancer(lancer::Lancer::new(t)),
            Class::Slayer => Self::Slayer(slayer::Slayer::new(t)), Class::Berserker => Self::Berserker(berserker::Berserker::new(t)),
            Class::Sorcerer => Self::Sorcerer(sorcerer::Sorcerer::new(t)), Class::Archer => Self::Archer(archer::Archer::new(t)),
            Class::Priest => Self::Priest(priest::Priest::new(t)), Class::Mystic => Self::Mystic(mystic::Mystic::new(t)),
            Class::Reaper => Self::Reaper(reaper::Reaper::new(t)), Class::Gunner => Self::Gunner(gunner::Gunner::new(t)),
            Class::Brawler => Self::Brawler(brawler::Brawler::new(t)), Class::Ninja => Self::Ninja(ninja::Ninja::new(t)),
            Class::Valkyrie => Self::Valkyrie(valkyrie::Valkyrie::new(t)), _ => Self::None,
        }
    }
    pub fn manager(&mut self) -> Option<&mut dyn Manager> {
        Some(match self {
            Self::None => return None, Self::Warrior(c) => c, Self::Lancer(c) => c, Self::Slayer(c) => c, Self::Berserker(c) => c, Self::Sorcerer(c) => c,
            Self::Archer(c) => c, Self::Priest(c) => c, Self::Mystic(c) => c, Self::Reaper(c) => c, Self::Gunner(c) => c, Self::Brawler(c) => c,
            Self::Ninja(c) => c, Self::Valkyrie(c) => c,
        })
    }
    /// The same, only for looking.
    pub fn viewer(&self) -> Option<&dyn Manager> {
        Some(match self {
            Self::None => return None, Self::Warrior(c) => c, Self::Lancer(c) => c, Self::Slayer(c) => c, Self::Berserker(c) => c, Self::Sorcerer(c) => c,
            Self::Archer(c) => c, Self::Priest(c) => c, Self::Mystic(c) => c, Self::Reaper(c) => c, Self::Gunner(c) => c, Self::Brawler(c) => c,
            Self::Ninja(c) => c, Self::Valkyrie(c) => c,
        })
    }
}
/// Work on the layout with all of `t` at hand.
pub fn with_manager<R: Default>(t: &mut Tcc, run: impl FnOnce(&mut dyn Manager, &mut Tcc) -> R) -> R {
    let mut layout = std::mem::take(&mut t.class.layout);
    let result = layout.manager().map(|manager| run(manager, t)).unwrap_or_default();
    t.class.layout = layout;
    result
}
/// `MarkedTargets`: add an enemy the class marked. Tell the layout with `marking_refreshed`.
pub fn mark(t: &mut Tcc, target: u64) { if !t.class.marked.contains(&target) { t.class.marked.push(target); } }
/// `CheckMarkingOnDespawn`: also when the mark itself ends. True when no marked enemy is left.
pub fn unmark(t: &mut Tcc, target: u64) -> bool {
    let before = t.class.marked.len();
    t.class.marked.retain(|t| *t != target);
    before != 0 && before != t.class.marked.len() && t.class.marked.is_empty()
}
/// An effect that came, was renewed or went (`S_ABNORMALITY_BEGIN`, `_REFRESH`, `_END`; the end has no source, time or stacks).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Effect { pub id: u32, pub target: u64, pub source: u64, pub duration: u32, pub stacks: i32 }
/// What a class does with its skills and effects: its `...LayoutViewModel` and `...AbnormalityTracker` in one.
/// While one of these runs, the layout is taken out of `t` (`t.class.layout` is `None`), so use `self` for it.
#[allow(unused_variables)]
pub trait Manager {
    /// `StartSpecialSkill`: true when this class shows the skill in its window.
    fn start_skill(&mut self, t: &mut Tcc, cooldown: &Cooldown) -> bool { false }
    /// `ChangeSpecialSkill`: the skill needs `ms` from now on.
    fn change_skill(&mut self, t: &mut Tcc, skill: &Skill, ms: u32) -> bool { false }
    /// `ResetSpecialSkill`.
    fn reset_skill(&mut self, t: &mut Tcc, skill: &Skill) -> bool { false }
    /// `OnAbnormalityBegin`, for any target: check `t.game.is_me(effect.target)` like the original.
    fn effect_began(&mut self, t: &mut Tcc, effect: &Effect) {}
    fn effect_refreshed(&mut self, t: &mut Tcc, effect: &Effect) {}
    fn effect_ended(&mut self, t: &mut Tcc, effect: &Effect) {}
    /// `MarkingRefreshed`, `MarkingExpired`: the class marked an enemy, or no marked enemy is left.
    fn marking_refreshed(&mut self, t: &mut Tcc, ms: u64) {}
    fn marking_expired(&mut self, t: &mut Tcc) {}
    /// `t.class.stamina` has just changed.
    fn stamina_changed(&mut self, t: &mut Tcc) {}
    /// The character died: effects are gone (`Player.Death`).
    fn died(&mut self, t: &mut Tcc) {}
    /// About ten times a second: counters that run out, countdowns that just ended (`take_ended`).
    fn tick(&mut self, t: &mut Tcc) {}
    /// Any other packet the class wants (`S_PLAYER_STAT_UPDATE`, `S_WEAK_POINT`...).
    fn packet(&mut self, t: &mut Tcc, packet: &crate::Packet) {}
    /// How often its window has to be drawn now, in ms, because of what is stored here; `None` while nothing moves.
    /// Glows and gauges that move by themselves look after that on their own.
    fn animating(&self, t: &Tcc) -> Option<u64> { Some(50) }
}
/// How often a layout with these countdowns and stacks has to be drawn: a cooldown over 30 seconds moves once a second,
/// but its time must still change on time.
pub fn redraw_ms<'a>(t: &Tcc, cooldowns: impl IntoIterator<Item = &'a Cooldown>, stacks: &[&Stacks]) -> Option<u64> {
    let every = |cooldown: &Cooldown| match cooldown.seconds(t.now) {
        left if left <= 0. => None,
        left if cooldown.duration > 30_000 => Some(if left < 10. { 100 } else { 250 }),
        _ => Some(50),
    };
    let stacks = stacks.iter().filter(|stacks| stacks.left(t.now) > 0.).map(|_| 50);
    cooldowns.into_iter().filter_map(every).chain(stacks).min()
}
/// Stacks of an effect that runs out (`BaseStackBuffTracker`, and `StatTracker` with its `ToZero`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stacks { pub count: i32, pub max: i32, started: i64, ends: i64 }
impl Stacks {
    pub const fn new(max: i32) -> Self { Self { count: 0, max, started: 0, ends: 0 } }
    pub fn run(&mut self, count: i32, duration: u32, now: i64) { (self.count, self.started, self.ends) = (count, now, now + duration as i64); }
    pub fn stop(&mut self) { *self = Self::new(self.max); }
    /// How much of its time is left: 1 when just started, 0 when over.
    pub fn left(&self, now: i64) -> f64 { if now >= self.ends { 0. } else { (self.ends - now) as f64 / (self.ends - self.started) as f64 } }
    /// How full it is.
    pub fn factor(&self) -> f64 { crate::text::factor(self.count as f64, self.max as f64) }
}
/// The skill of this class, or an empty one while the tables aren't there (`TryGetSkill`).
pub fn skill(t: &Tcc, id: u32, class: Class) -> Skill { t.db.skill(id, class).cloned().unwrap_or_default() }
/// `SkillWithEffect`s and cooldowns are recognised by their picture, as every level of a skill has its own number.
pub fn same_icon(a: &Skill, b: &Skill) -> bool { a.icon == b.icon && !a.icon.is_empty() }
/// `StartSpecialSkill` for a class that shows these: starts the one with the same picture.
pub fn start_same<const N: usize>(mine: [&mut Cooldown; N], cooldown: &Cooldown, now: i64) -> bool {
    let found = mine.into_iter().find(|mine| same_icon(&mine.skill, &cooldown.skill));
    found.map(|mine| mine.start(cooldown.duration, now)).is_some()
}
/// `StartEffect` for a new effect, `RefreshEffect` for a renewed one.
pub fn run_effect(mine: &mut Cooldown, effect: &Effect, new: bool, now: i64) {
    let ms = effect.duration as u64;
    if new { mine.start(ms, now); } else { mine.refresh(ms, CooldownMode::Normal, now); }
}
/// The time before a skill's cooldown, for the cooldown window. The skill is found by its picture.
pub fn precooldown(t: &mut Tcc, icon: &str, class: Class, ms: u32) {
    if let Some(skill) = t.db.skill_by_icon(icon, class).cloned() { crate::cooldowns::start_precooldown(t, &skill, ms); }
}
/// `CheckByIconName`: for effects whose numbers change too often. Endless ones don't count.
pub fn has_icon(t: &Tcc, effect: &Effect, icon: &str) -> bool { t.db.abnormality(effect.id).is_some_and(|ab| ab.icon == icon && !ab.infinity) }
/// A value with a maximum that a class builds up (`StatTracker`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StatTracker { pub value: i32, pub max: i32, pub status: bool }
impl Default for StatTracker { fn default() -> Self { Self { value: 0, max: 1, status: false } } }
impl StatTracker {
    pub fn set_max(&mut self, max: i32) { self.max = if max != 0 { max } else { 1 }; }
    pub fn factor(&self) -> f64 { self.value as f64 / self.max as f64 }
    pub fn maxed(&self) -> bool { self.value == self.max }
}
/// A counter that may run out by itself (`Counter`): Warrior's edge, Valkyrie's runemarks.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Counter { pub value: i32, pub max: i32, pub auto_expire: bool, pub changed: i64 }
impl Counter {
    pub const fn new(max: i32, auto_expire: bool) -> Self { Self { value: 0, max, auto_expire, changed: 0 } }
    pub fn is_maxed(&self) -> bool { self.value == self.max }
    pub fn set(&mut self, value: i32, now: i64) { if self.value != value { (self.value, self.changed) = (value, now); } }
    /// Back to 0 when nothing changed for 9 seconds. Call it from a tick; true when it did.
    pub fn expire(&mut self, now: i64) -> bool {
        let over = self.auto_expire && self.value != 0 && now - self.changed >= 9000;
        if over { self.value = 0; }
        over
    }
}
pub const MODULE: Module = Module {
    packets: &["S_ABNORMALITY_BEGIN", "S_ABNORMALITY_REFRESH", "S_ABNORMALITY_END", "S_PLAYER_CHANGE_STAMINA", "S_START_COOLTIME_SKILL",
        "S_DECREASE_COOLTIME_SKILL", "S_CREST_MESSAGE", "S_PLAYER_STAT_UPDATE", "S_WEAK_POINT", "S_DESPAWN_NPC", "S_SPAWN_ME"],
    on_packet, on_event, on_tick: |t| with_manager(t, |manager, t| manager.tick(t)), ..Module::new("class")
};
fn on_packet(t: &mut Tcc, p: &Packet) {
    let effect = |p: &Packet| Effect { id: p.u32("id"), target: p.u64("target"), ..Effect::default() };
    let known = |t: &Tcc, p: &Packet| t.db.skill(p.skill("skill"), t.my_class()).cloned();
    match p.name {
        "S_ABNORMALITY_BEGIN" => {
            let effect = Effect { source: p.u64("source"), duration: p.u32("duration"), stacks: p.i32("stacks"), ..effect(p) };
            with_manager(t, |manager, t| manager.effect_began(t, &effect));
        }
        "S_ABNORMALITY_REFRESH" => {
            let effect = Effect { duration: p.u32("duration"), stacks: p.i32("stacks"), ..effect(p) };
            with_manager(t, |manager, t| manager.effect_refreshed(t, &effect));
        }
        "S_ABNORMALITY_END" => { let effect = effect(p); with_manager(t, |manager, t| manager.effect_ended(t, &effect)); }
        "S_PLAYER_CHANGE_STAMINA" => {
            let before = t.class.stamina;
            t.class.stamina.set_max(p.i32("max"));
            t.class.stamina.value = p.i32("current");
            if before != t.class.stamina {
                with_manager(t, |manager, t| manager.stamina_changed(t));
                t.touch(WindowId::Class);
            }
        }
        "S_START_COOLTIME_SKILL" => if let Some(skill) = known(t, p) {
            let cooldown = Cooldown::running(skill, p.u64("cooldown"), CooldownType::Skill, CooldownMode::Normal, t.now);
            start_special_skill(t, &cooldown);
        },
        "S_DECREASE_COOLTIME_SKILL" => if let Some(skill) = known(t, p) { change_special_skill(t, &skill, p.u32("cooldown")); },
        "S_CREST_MESSAGE" => {
            const RESET: u32 = 6;
            if p.u32("type") != RESET { return; }
            if let Some(skill) = known(t, p) { reset_special_skill(t, &skill); }
        }
        // `CheckMarkingOnDespawn`.
        "S_DESPAWN_NPC" => if unmark(t, p.u64("gameId")) { with_manager(t, |manager, t| manager.marking_expired(t)); },
        "S_SPAWN_ME" => t.class.marked.clear(),
        _ => with_manager(t, |manager, t| manager.packet(t, p)),
    }
}
fn on_event(t: &mut Tcc, event: &Event) {
    match event {
        // The skills come from the tables, so a layout made before they were loaded is made again.
        Event::LoggedIn | Event::DbLoaded => {
            t.class = State::default();
            // It also works while its window is switched off: the character and cooldown windows need what it sees.
            if t.game.logged { t.class.layout = Layout::new(t.my_class(), t); }
        }
        Event::LoggedOut => t.class = State::default(),
        Event::Alive(false) => with_manager(t, |manager, t| manager.died(t)),
        Event::Combat(_) | Event::Encounter(_) => {}
        _ => return,
    }
    t.touch(WindowId::Class);
    t.touch(WindowId::Character);
}
/// A skill's countdown started (`BaseClassLayoutViewModel.StartSpecialSkill`). True when the class window shows it.
/// This module calls these three for the game's packets; the cooldown window shows such skills too, as the original does.
pub fn start_special_skill(t: &mut Tcc, cooldown: &Cooldown) -> bool { offer(t, |manager, t| manager.start_skill(t, cooldown)) }
pub fn change_special_skill(t: &mut Tcc, skill: &Skill, ms: u32) -> bool { offer(t, |manager, t| manager.change_skill(t, skill, ms)) }
pub fn reset_special_skill(t: &mut Tcc, skill: &Skill) -> bool { offer(t, |manager, t| manager.reset_skill(t, skill)) }
fn offer(t: &mut Tcc, run: impl FnOnce(&mut dyn Manager, &mut Tcc) -> bool) -> bool {
    let taken = with_manager(t, run);
    if taken { t.touch(WindowId::Class); }
    taken
}
/// The warrior's stance, for the character window.
pub fn warrior_stance(t: &Tcc) -> WarriorStance { if let Layout::Warrior(warrior) = &t.class.layout { warrior.stance } else { WarriorStance::None } }

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::{db::Db, testing::{self, packet}, Abnormality};
    use std::sync::Arc;
    use toolbox_core::codec::FieldValue::*;
    pub const ME: u64 = 77;
    /// Logged in as this class, with these skills (`id`, `icon`) and effects (`id`, `icon`) known.
    pub fn logged_in(class: Class, skills: &[(u32, &str)], effects: &[(u32, &str)]) -> Tcc {
        let mut db = Db::default();
        db.skills.insert(class, skills.iter().map(|(id, icon)| (*id, Skill::new(*id, class, icon, "", icon))).collect());
        for (id, icon) in effects {
            db.abnormalities.insert(*id, Arc::new(Abnormality { id: *id, name: icon.to_string(), icon: icon.to_string(), is_show: true, is_buff: true, ..Default::default() }));
        }
        let mut t = testing::tcc();
        t.set_db(Arc::new(db));
        t.packet(&packet("S_LOGIN", t.now, [("gameId", UInt64(ME)), ("templateId", UInt32(10101 + class as u32)), ("name", String("Me".into())), ("alive", Bool(true))]));
        t
    }
    pub fn begin(t: &mut Tcc, id: u32, duration: i64, stacks: i32) {
        t.packet(&packet("S_ABNORMALITY_BEGIN", t.now, [("target", UInt64(ME)), ("source", UInt64(ME)), ("id", UInt32(id)), ("duration", Int64(duration)), ("stacks", Int32(stacks))]));
    }
    pub fn refresh(t: &mut Tcc, id: u32, duration: i64, stacks: i32) {
        t.packet(&packet("S_ABNORMALITY_REFRESH", t.now, [("target", UInt64(ME)), ("id", UInt32(id)), ("duration", Int64(duration)), ("stacks", Int32(stacks))]));
    }
    pub fn end(t: &mut Tcc, id: u32) { t.packet(&packet("S_ABNORMALITY_END", t.now, [("target", UInt64(ME)), ("id", UInt32(id))])); }
    pub fn cooldown(t: &mut Tcc, skill: u32, ms: i32) { t.packet(&packet("S_START_COOLTIME_SKILL", t.now, [("skill", UInt32(skill)), ("cooldown", Int32(ms))])); }
    pub fn stamina(t: &mut Tcc, value: i32, max: i32) { t.packet(&packet("S_PLAYER_CHANGE_STAMINA", t.now, [("current", Int32(value)), ("max", Int32(max))])); }
    #[test]
    fn a_layout_lives_from_login_to_logout() {
        let mut t = logged_in(Class::Slayer, &[(200200, "icb")], &[]);
        assert!(matches!(t.class.layout, Layout::Slayer(_)));
        t.packet(&packet("S_PLAYER_CHANGE_STAMINA", t.now, [("current", Int32(50)), ("max", Int32(200)), ("unk1", Int32(0))]));
        assert_eq!((t.class.stamina.factor(), t.class.stamina.maxed()), (0.25, false));
        t.packet(&packet("S_RETURN_TO_LOBBY", t.now, []));
        assert!(matches!(t.class.layout, Layout::None));
        assert_eq!(t.class.stamina, StatTracker::default());
    }
    #[test]
    fn a_mark_ends_with_the_last_marked_enemy() {
        let mut t = testing::tcc();
        (mark(&mut t, 1), mark(&mut t, 2), mark(&mut t, 2));
        assert_eq!([unmark(&mut t, 1), unmark(&mut t, 1), unmark(&mut t, 2)], [false, false, true]);
    }
    #[test]
    fn stacks_run_out() {
        let mut stacks = Stacks::new(10);
        assert_eq!((stacks.left(0), stacks.factor()), (0., 0.));
        stacks.run(5, 2000, 1000);
        assert_eq!((stacks.left(1000), stacks.left(2500), stacks.left(9000), stacks.factor()), (1., 0.25, 0., 0.5));
        stacks.stop();
        assert_eq!(stacks, Stacks::new(10));
    }
}
