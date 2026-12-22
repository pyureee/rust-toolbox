//! Warrior: what its window shows and the effects that drive it (`WarriorLayoutViewModel`, `WarriorAbnormalityTracker`).
use super::*;
use crate::skill::SkillWithEffect;

const DEADLY_GAMBLE: u32 = 100801;
const ASSAULT: [u32; 4] = [100100, 100101, 100102, 100103];
const DEFENSIVE: [u32; 4] = [100200, 100201, 100202, 100203];
const TRAVERSE_CUT: u32 = 101300;
const BLADE_WALTZ: u32 = 104100;
const SWIFT: [u32; 2] = [21010, 21070];

#[derive(Clone, Debug)]
pub struct Warrior {
    pub deadly_gamble: SkillWithEffect,
    pub adrenaline_rush: SkillWithEffect,
    pub swift: SkillWithEffect,
    pub infuriate: Cooldown,
    pub traverse_cut: Stacks,
    pub edge: Counter,
    pub stance: WarriorStance,
}
impl Warrior {
    pub fn new(t: &Tcc) -> Self {
        let swift = t.db.abnormality(SWIFT[0]).map(|ab| Skill::from_abnormality(ab, Class::None)).unwrap_or_default();
        Self {
            deadly_gamble: SkillWithEffect::new(skill(t, 200200, Class::Warrior), true),
            adrenaline_rush: SkillWithEffect::new(skill(t, 170250, Class::Lancer), false),
            swift: SkillWithEffect::new(swift, false),
            infuriate: Cooldown::new(skill(t, 350100, Class::Warrior), true),
            traverse_cut: Stacks::new(13), edge: Counter::new(10, true), stance: WarriorStance::None,
        }
    }
    /// In a fight without a stance (`CheckStanceWarning`).
    pub fn warning_stance(&self, t: &Tcc) -> bool { self.stance == WarriorStance::None && t.game.combat() }
    /// Something makes the attacks faster (`AtkSpeedProc`).
    pub fn attack_speed_proc(&self, now: i64) -> bool { !(self.swift.effect.is_available(now) && self.adrenaline_rush.effect.is_available(now)) }

    /// An effect came or was renewed; only the gamble tells the two apart.
    fn effect_on(&mut self, t: &mut Tcc, effect: &Effect, new: bool) {
        let (now, ms) = (t.now, effect.duration as u64);
        match effect.id {
            id if ASSAULT.contains(&id) => return self.set_stance(t, WarriorStance::Assault),
            id if DEFENSIVE.contains(&id) => return self.set_stance(t, WarriorStance::Defensive),
            DEADLY_GAMBLE if new => self.deadly_gamble.effect.start(ms, now),
            DEADLY_GAMBLE => self.deadly_gamble.effect.refresh(ms, CooldownMode::Normal, now),
            TRAVERSE_CUT => self.traverse_cut.run(effect.stacks, effect.duration, now),
            BLADE_WALTZ if new => {
                let waltz = t.db.skill_by_icon("icon_skills.doublesworddance_tex", Class::Warrior).cloned();
                if let Some(waltz) = waltz { crate::cooldowns::start_precooldown(t, &waltz, effect.duration); }
                return;
            }
            id if SWIFT.contains(&id) => run_or_stop(&mut self.swift.effect, ms, now),
            _ if has_icon(t, effect, lancer::ADRENALINE_RUSH_ICON) => run_or_stop(&mut self.adrenaline_rush.effect, ms, now),
            _ => return,
        }
        t.touch(WindowId::Class);
    }
    fn set_stance(&mut self, t: &mut Tcc, stance: WarriorStance) {
        if std::mem::replace(&mut self.stance, stance) == stance { return; }
        t.touch(WindowId::Class);
        t.touch(WindowId::Character);
    }
}
/// `SetSwift`, `SetArush`.
fn run_or_stop(effect: &mut Cooldown, ms: u64, now: i64) { if ms == 0 { effect.stop(); } else { effect.start(ms, now); } }
impl Manager for Warrior {
    fn start_skill(&mut self, t: &mut Tcc, cooldown: &Cooldown) -> bool {
        for mine in [&mut self.deadly_gamble.cooldown, &mut self.infuriate] {
            if same_icon(&mine.skill, &cooldown.skill) { mine.start(cooldown.duration, t.now); return true; }
        }
        false
    }
    fn effect_began(&mut self, t: &mut Tcc, effect: &Effect) { if t.game.is_me(effect.target) { self.effect_on(t, effect, true); } }
    fn effect_refreshed(&mut self, t: &mut Tcc, effect: &Effect) { if t.game.is_me(effect.target) { self.effect_on(t, effect, false); } }
    fn effect_ended(&mut self, t: &mut Tcc, effect: &Effect) {
        if !t.game.is_me(effect.target) { return; }
        match effect.id {
            id if ASSAULT.contains(&id) || DEFENSIVE.contains(&id) => return self.set_stance(t, WarriorStance::None),
            DEADLY_GAMBLE => self.deadly_gamble.effect.stop(),
            TRAVERSE_CUT => self.traverse_cut.stop(),
            id if SWIFT.contains(&id) => self.swift.effect.stop(),
            _ if has_icon(t, effect, lancer::ADRENALINE_RUSH_ICON) => self.adrenaline_rush.effect.stop(),
            _ => return,
        }
        t.touch(WindowId::Class);
    }
    fn died(&mut self, _: &mut Tcc) { self.deadly_gamble.effect.stop(); }
    fn tick(&mut self, t: &mut Tcc) { if self.edge.expire(t.now) { show_edge(t); } }
    fn packet(&mut self, t: &mut Tcc, p: &Packet) {
        if p.name != "S_PLAYER_STAT_UPDATE" { return; }
        let before = self.edge.value;
        self.edge.set(p.i32("edge"), t.now);
        if before != self.edge.value { show_edge(t); }
    }
    fn animating(&self, t: &Tcc) -> Option<u64> {
        redraw_ms(t, [&self.deadly_gamble.cooldown, &self.deadly_gamble.effect, &self.adrenaline_rush.effect, &self.swift.effect, &self.infuriate], &[&self.traverse_cut])
    }
}
fn show_edge(t: &mut Tcc) { t.touch(WindowId::Class); t.touch(WindowId::Character); }

#[cfg(test)]
mod tests {
    use super::{super::tests::*, *};
    use crate::testing::packet;
    use toolbox_core::codec::FieldValue::*;
    fn warrior(t: &Tcc) -> &Warrior { match &t.class.layout { Layout::Warrior(warrior) => warrior, other => panic!("{other:?}") } }
    #[test]
    fn stance_edge_and_effects_follow_the_packets() {
        let mut t = logged_in(Class::Warrior, &[(200200, "gamble"), (200230, "gamble"), (350100, "infuriate"), (10, "other")], &[(21010, "swift"), (55, lancer::ADRENALINE_RUSH_ICON)]);
        begin(&mut t, 100201, 0x7FFF_FFFF, 1);
        assert_eq!(warrior_stance(&t), WarriorStance::Defensive);
        begin(&mut t, 100103, 0x7FFF_FFFF, 1);
        end(&mut t, 100103);
        assert_eq!(warrior_stance(&t), WarriorStance::None);
        assert!(!warrior(&t).warning_stance(&t));
        t.packet(&packet("S_USER_STATUS", t.now, [("gameId", UInt64(ME)), ("status", Int32(1))]));
        assert!(warrior(&t).warning_stance(&t));

        begin(&mut t, 55, 5000, 1);
        begin(&mut t, 101300, 8000, 7);
        assert!(warrior(&t).attack_speed_proc(t.now) && !warrior(&t).attack_speed_proc(t.now + 5000));
        assert_eq!((warrior(&t).traverse_cut.count, warrior(&t).traverse_cut.left(t.now + 4000)), (7, 0.5));
        assert_eq!(warrior(&t).animating(&t), Some(50));
        (end(&mut t, 55), end(&mut t, 101300));
        assert_eq!((warrior(&t).attack_speed_proc(t.now), warrior(&t).traverse_cut.count, warrior(&t).animating(&t)), (false, 0, None));

        cooldown(&mut t, 200230, 60_000);
        cooldown(&mut t, 10, 60_000);
        assert_eq!((warrior(&t).deadly_gamble.cooldown.seconds(t.now), warrior(&t).infuriate.is_available(t.now)), (60., true));
        begin(&mut t, DEADLY_GAMBLE, 20_000, 1);
        t.packet(&packet("S_CREATURE_LIFE", t.now, [("gameId", UInt64(ME)), ("alive", Bool(false))]));
        assert!(warrior(&t).deadly_gamble.effect.is_available(t.now), "death ends the gamble");
    }
    #[test]
    fn edge_is_forgotten_after_nine_seconds() {
        let mut t = logged_in(Class::Warrior, &[], &[]);
        t.packet(&packet("S_PLAYER_STAT_UPDATE", t.now, [("edge", Int32(8))]));
        assert_eq!(warrior(&t).edge.value, 8);
        t.tick(t.now + 8900);
        assert_eq!(warrior(&t).edge.value, 8);
        t.tick(t.now + 200);
        assert_eq!(warrior(&t).edge.value, 0);
    }
}
