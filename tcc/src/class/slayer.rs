//! Slayer: what its window shows and the effects that drive it (`SlayerLayoutViewModel`, `SlayerAbnormalityTracker`).
use super::*;
use crate::skill::SkillWithEffect;

const IN_COLD_BLOOD: [u32; 3] = [300800, 300801, 300805];

#[derive(Clone, Debug)]
pub struct Slayer { pub in_cold_blood: SkillWithEffect, pub overhand_strike: Cooldown }
impl Slayer {
    pub fn new(t: &Tcc) -> Self {
        Self { in_cold_blood: SkillWithEffect::new(skill(t, 200200, Class::Slayer), true), overhand_strike: Cooldown::new(skill(t, 80900, Class::Slayer), false) }
    }
}
impl Manager for Slayer {
    fn start_skill(&mut self, t: &mut Tcc, cooldown: &Cooldown) -> bool {
        for mine in [&mut self.in_cold_blood.cooldown, &mut self.overhand_strike] {
            if same_icon(&mine.skill, &cooldown.skill) { mine.start(cooldown.duration, t.now); return true; }
        }
        false
    }
    fn effect_began(&mut self, t: &mut Tcc, effect: &Effect) {
        if !t.game.is_me(effect.target) || !IN_COLD_BLOOD.contains(&effect.id) { return; }
        self.in_cold_blood.effect.start(effect.duration as u64, t.now);
        t.touch(WindowId::Class);
    }
    fn effect_refreshed(&mut self, t: &mut Tcc, effect: &Effect) { self.effect_began(t, effect); }
    fn effect_ended(&mut self, t: &mut Tcc, effect: &Effect) {
        if !t.game.is_me(effect.target) || !IN_COLD_BLOOD.contains(&effect.id) { return; }
        self.in_cold_blood.effect.stop();
        t.touch(WindowId::Class);
    }
    fn animating(&self, t: &Tcc) -> Option<u64> { redraw_ms(t, [&self.in_cold_blood.cooldown, &self.in_cold_blood.effect, &self.overhand_strike], &[]) }
}

#[cfg(test)]
mod tests {
    use super::{super::tests::*, *};
    fn slayer(t: &Tcc) -> &Slayer { match &t.class.layout { Layout::Slayer(slayer) => slayer, other => panic!("{other:?}") } }
    #[test]
    fn only_the_own_cold_blood_counts() {
        let mut t = logged_in(Class::Slayer, &[(200200, "icb"), (80900, "ohs"), (80901, "ohs")], &[]);
        let other = Effect { id: 300801, target: 5, duration: 9000, ..Effect::default() };
        with_manager(&mut t, |manager, t| manager.effect_began(t, &other));
        assert!(slayer(&t).in_cold_blood.effect.is_available(t.now));
        begin(&mut t, 300801, 9000, 1);
        cooldown(&mut t, 80901, 14_000);
        assert_eq!((slayer(&t).in_cold_blood.effect.seconds(t.now), slayer(&t).overhand_strike.seconds(t.now)), (9., 14.));
        end(&mut t, 300801);
        assert!(slayer(&t).in_cold_blood.effect.is_available(t.now));
    }
}
