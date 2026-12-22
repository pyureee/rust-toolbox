//! Ninja: what its window shows and the effects that drive it (`NinjaLayoutViewModel`, `NinjaAbnormalityTracker`).
//! Chi is `t.class.stamina`.
use super::*;
use crate::skill::SkillWithEffect;

const INNER_HARMONY: u32 = 10154480;

#[derive(Clone, Debug)]
pub struct Ninja { pub burning_heart: Cooldown, pub fire_avalanche: Cooldown, pub inner_harmony: SkillWithEffect }
impl Ninja {
    pub fn new(t: &Tcc) -> Self {
        let own = |id| skill(t, id, Class::Ninja);
        Self { burning_heart: Cooldown::new(own(150700), false), fire_avalanche: Cooldown::new(own(80200), false), inner_harmony: SkillWithEffect::new(own(230100), true) }
    }
    fn effect_on(&mut self, t: &mut Tcc, effect: &Effect, new: bool) {
        if !t.game.is_me(effect.target) || effect.id != INNER_HARMONY { return; }
        run_effect(&mut self.inner_harmony.effect, effect, new, t.now);
        t.touch(WindowId::Class);
    }
}
impl Manager for Ninja {
    fn start_skill(&mut self, t: &mut Tcc, cooldown: &Cooldown) -> bool {
        start_same([&mut self.fire_avalanche, &mut self.burning_heart, &mut self.inner_harmony.cooldown], cooldown, t.now)
    }
    /// The two that spend chi ask to be used when it is full (`FlashOnMaxSt`).
    fn stamina_changed(&mut self, t: &mut Tcc) {
        for mine in [&mut self.burning_heart, &mut self.fire_avalanche] { mine.flash_on_available = t.class.stamina.maxed(); }
    }
    fn effect_began(&mut self, t: &mut Tcc, effect: &Effect) { self.effect_on(t, effect, true); }
    fn effect_refreshed(&mut self, t: &mut Tcc, effect: &Effect) { self.effect_on(t, effect, false); }
    fn effect_ended(&mut self, t: &mut Tcc, effect: &Effect) {
        if !t.game.is_me(effect.target) || effect.id != INNER_HARMONY { return; }
        self.inner_harmony.effect.stop();
        t.touch(WindowId::Class);
    }
    fn animating(&self, t: &Tcc) -> Option<u64> {
        redraw_ms(t, [&self.burning_heart, &self.fire_avalanche, &self.inner_harmony.cooldown, &self.inner_harmony.effect], &[])
    }
}

#[cfg(test)]
mod tests {
    use super::{super::tests::*, *};
    fn ninja(t: &Tcc) -> &Ninja { match &t.class.layout { Layout::Ninja(ninja) => ninja, other => panic!("{other:?}") } }
    #[test]
    fn full_chi_asks_for_the_big_skills() {
        let mut t = logged_in(Class::Ninja, &[(150700, "heart"), (80200, "avalanche"), (230100, "harmony")], &[]);
        for (chi, full) in [(80, false), (100, true), (20, false)] {
            stamina(&mut t, chi, 100);
            assert_eq!((ninja(&t).burning_heart.flash_on_available, ninja(&t).fire_avalanche.flash_on_available), (full, full), "{chi}");
        }
        (cooldown(&mut t, 80200, 12_000), begin(&mut t, INNER_HARMONY, 9000, 1));
        assert_eq!((ninja(&t).fire_avalanche.seconds(t.now), ninja(&t).inner_harmony.effect.seconds(t.now)), (12., 9.));
        end(&mut t, INNER_HARMONY);
        assert!(ninja(&t).inner_harmony.effect.is_available(t.now));
    }
}
