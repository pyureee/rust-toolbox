//! Reaper: what its window shows and the effects that drive it (`ReaperLayoutViewModel`, `ReaperAbnormalityTracker`).
use super::*;
use crate::skill::SkillWithEffect;

const SHADOW_REAPING: u32 = 10151010;
const SHADOW_STEP: u32 = 10151000;
const DEATH_SPIRAL: u32 = 10151131;
const ASSASSINATE: u32 = 10151192;
const POWERLINKED_DEATH_SPIRAL: u32 = 29112;
const POWERLINKED_DOUBLE_SHEAR: u32 = 29020;

#[derive(Clone, Debug)]
pub struct Reaper {
    pub shadow_reaping: SkillWithEffect,
    pub shrouded_escape: SkillWithEffect,
    /// Of these two only the effect is shown.
    pub death_spiral: SkillWithEffect,
    pub double_shear: SkillWithEffect,
}
impl Reaper {
    pub fn new(t: &Tcc) -> Self {
        let own = |id, flash| SkillWithEffect::new(skill(t, id, Class::Reaper), flash);
        Self { shadow_reaping: own(160100, true), shrouded_escape: own(180100, true), death_spiral: own(60100, false), double_shear: own(30100, false) }
    }
    fn of_effect(&mut self, id: u32) -> Option<&mut Cooldown> {
        Some(match id {
            SHADOW_REAPING => &mut self.shadow_reaping.effect, ASSASSINATE => &mut self.shrouded_escape.effect,
            POWERLINKED_DEATH_SPIRAL => &mut self.death_spiral.effect, POWERLINKED_DOUBLE_SHEAR => &mut self.double_shear.effect, _ => return None,
        })
    }
    fn effect_on(&mut self, t: &mut Tcc, effect: &Effect, new: bool) {
        if !t.game.is_me(effect.target) { return; }
        match effect.id {
            SHADOW_STEP if new => return precooldown(t, "icon_skills.instantleap_tex", Class::Reaper, effect.duration),
            DEATH_SPIRAL if new => return precooldown(t, "icon_skills.chainbrandish_tex", Class::Reaper, effect.duration),
            _ => {}
        }
        let Some(mine) = self.of_effect(effect.id) else { return };
        run_effect(mine, effect, new, t.now);
        t.touch(WindowId::Class);
    }
}
impl Manager for Reaper {
    fn start_skill(&mut self, t: &mut Tcc, cooldown: &Cooldown) -> bool {
        start_same([&mut self.shadow_reaping.cooldown, &mut self.shrouded_escape.cooldown], cooldown, t.now)
    }
    fn effect_began(&mut self, t: &mut Tcc, effect: &Effect) { self.effect_on(t, effect, true); }
    fn effect_refreshed(&mut self, t: &mut Tcc, effect: &Effect) { self.effect_on(t, effect, false); }
    fn effect_ended(&mut self, t: &mut Tcc, effect: &Effect) {
        if !t.game.is_me(effect.target) { return; }
        let Some(mine) = self.of_effect(effect.id) else { return };
        mine.stop();
        t.touch(WindowId::Class);
    }
    fn animating(&self, t: &Tcc) -> Option<u64> {
        redraw_ms(t, [&self.shadow_reaping.cooldown, &self.shadow_reaping.effect, &self.shrouded_escape.cooldown, &self.shrouded_escape.effect,
            &self.death_spiral.effect, &self.double_shear.effect], &[])
    }
}

#[cfg(test)]
mod tests {
    use super::{super::tests::*, *};
    fn reaper(t: &Tcc) -> &Reaper { match &t.class.layout { Layout::Reaper(reaper) => reaper, other => panic!("{other:?}") } }
    #[test]
    fn effects_run_and_the_step_starts_a_precooldown() {
        let mut t = logged_in(Class::Reaper, &[(160100, "reaping"), (60100, "spiral"), (40100, "icon_skills.instantleap_tex")], &[]);
        (begin(&mut t, SHADOW_REAPING, 20_000, 1), begin(&mut t, POWERLINKED_DEATH_SPIRAL, 4000, 1), cooldown(&mut t, 160100, 120_000), cooldown(&mut t, 60100, 9000));
        let class = reaper(&t);
        assert_eq!((class.shadow_reaping.effect.seconds(t.now), class.shadow_reaping.cooldown.seconds(t.now), class.death_spiral.effect.seconds(t.now)), (20., 120., 4.));
        assert!(class.death_spiral.cooldown.is_available(t.now), "its cooldown isn't shown here");
        end(&mut t, POWERLINKED_DEATH_SPIRAL);
        assert!(reaper(&t).death_spiral.effect.is_available(t.now));
        begin(&mut t, SHADOW_STEP, 3000, 1);
        let step = t.cooldowns.all().find(|c| c.skill.icon == "icon_skills.instantleap_tex").expect("in the cooldown window");
        assert_eq!((step.mode, step.seconds(t.now)), (CooldownMode::Pre, 3.));
    }
}
