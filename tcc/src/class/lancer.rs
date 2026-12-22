//! Lancer: what its window shows and the effects that drive it (`LancerLayoutViewModel`, `LancerAbnormalityTracker`).
use super::*;
use crate::skill::SkillWithEffect;

pub const ADRENALINE_RUSH_ICON: &str = "icon_skills.fightingwill_tex";
/// Adrenaline Rush as other classes see it on themselves.
pub const ADRENALINE_RUSH: [u32; 3] = [200700, 200701, 200731];
const GUARDIAN_SHOUT: [u32; 3] = [200200, 200201, 200202];
const LINE_HELD: u32 = 201701;

#[derive(Clone, Debug)]
pub struct Lancer { pub guardian_shout: SkillWithEffect, pub adrenaline_rush: SkillWithEffect, pub infuriate: Cooldown, pub line_held: Stacks }
impl Lancer {
    pub fn new(t: &Tcc) -> Self {
        Self {
            guardian_shout: SkillWithEffect::new(skill(t, 70300, Class::Lancer), true),
            adrenaline_rush: SkillWithEffect::new(skill(t, 170200, Class::Lancer), true),
            infuriate: Cooldown::new(skill(t, 120100, Class::Lancer), true), line_held: Stacks::new(5),
        }
    }
    fn effect_on(&mut self, t: &mut Tcc, effect: &Effect, stacks: i32) {
        if !t.game.is_me(effect.target) { return; }
        match effect.id {
            id if GUARDIAN_SHOUT.contains(&id) => self.guardian_shout.effect.start(effect.duration as u64, t.now),
            LINE_HELD if stacks == 0 => self.line_held.stop(),
            LINE_HELD => self.line_held.run(stacks, effect.duration, t.now),
            _ if has_icon(t, effect, ADRENALINE_RUSH_ICON) => self.adrenaline_rush.effect.start(effect.duration as u64, t.now),
            _ => return,
        }
        t.touch(WindowId::Class);
    }
}
impl Manager for Lancer {
    fn start_skill(&mut self, t: &mut Tcc, cooldown: &Cooldown) -> bool {
        for mine in [&mut self.guardian_shout.cooldown, &mut self.adrenaline_rush.cooldown, &mut self.infuriate] {
            if same_icon(&mine.skill, &cooldown.skill) { mine.start(cooldown.duration, t.now); return true; }
        }
        false
    }
    // A new Line Held always counts as one stack.
    fn effect_began(&mut self, t: &mut Tcc, effect: &Effect) { self.effect_on(t, effect, 1); }
    fn effect_refreshed(&mut self, t: &mut Tcc, effect: &Effect) { self.effect_on(t, effect, effect.stacks); }
    fn effect_ended(&mut self, t: &mut Tcc, effect: &Effect) {
        if !t.game.is_me(effect.target) { return; }
        match effect.id {
            id if GUARDIAN_SHOUT.contains(&id) => self.guardian_shout.effect.stop(),
            LINE_HELD => self.line_held.stop(),
            _ if has_icon(t, effect, ADRENALINE_RUSH_ICON) => self.adrenaline_rush.effect.stop(),
            _ => return,
        }
        t.touch(WindowId::Class);
    }
    fn died(&mut self, _: &mut Tcc) {
        self.line_held.stop();
        self.guardian_shout.effect.stop();
        self.adrenaline_rush.effect.stop();
    }
    fn animating(&self, t: &Tcc) -> Option<u64> {
        let (shout, rush) = (&self.guardian_shout, &self.adrenaline_rush);
        redraw_ms(t, [&shout.cooldown, &shout.effect, &rush.cooldown, &rush.effect, &self.infuriate], &[&self.line_held])
    }
}

#[cfg(test)]
mod tests {
    use super::{super::tests::*, *};
    fn lancer(t: &Tcc) -> &Lancer { match &t.class.layout { Layout::Lancer(lancer) => lancer, other => panic!("{other:?}") } }
    #[test]
    fn line_held_counts_up_and_ends() {
        let mut t = logged_in(Class::Lancer, &[(170200, ADRENALINE_RUSH_ICON)], &[(55, ADRENALINE_RUSH_ICON)]);
        begin(&mut t, LINE_HELD, 5000, 3);
        assert_eq!(lancer(&t).line_held.count, 1);
        t.now += 2000;
        refresh(&mut t, LINE_HELD, 5000, 4);
        assert_eq!((lancer(&t).line_held.count, lancer(&t).line_held.left(t.now)), (4, 1.));
        (begin(&mut t, 200201, 30_000, 1), begin(&mut t, 55, 10_000, 1), cooldown(&mut t, 170200, 90_000));
        let rush = &lancer(&t).adrenaline_rush;
        assert_eq!((rush.effect.seconds(t.now), rush.cooldown.seconds(t.now), lancer(&t).guardian_shout.effect.seconds(t.now)), (10., 90., 30.));
        t.event(Event::Alive(false));
        assert_eq!((lancer(&t).line_held.count, lancer(&t).guardian_shout.effect.is_available(t.now)), (0, true));
    }
}
