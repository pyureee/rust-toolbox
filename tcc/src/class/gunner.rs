//! Gunner: what its window shows and the effects that drive it (`GunnerLayoutViewModel`, `GunnerAbnormalityTracker`).
//! Willpower is `t.class.stamina`.
use super::*;
use crate::skill::SkillWithEffect;

const DASHING_RELOAD: u32 = 10152354;
const LASER_TARGETING: u32 = 10152340;

#[derive(Clone, Debug)]
pub struct Gunner { pub balder: Cooldown, pub bombardment: Cooldown, pub modular_system: SkillWithEffect }
impl Gunner {
    pub fn new(t: &Tcc) -> Self {
        let own = |id| skill(t, id, Class::Gunner);
        Self { balder: Cooldown::new(own(130200), true), bombardment: Cooldown::new(own(20600), true), modular_system: SkillWithEffect::new(own(410100), true) }
    }
    fn effect_on(&mut self, t: &mut Tcc, effect: &Effect, new: bool) {
        if !t.game.is_me(effect.target) { return; }
        match effect.id {
            DASHING_RELOAD if new => for icon in ["icon_skills.airdash_tex", "icon_skills.ambushrolling_tex"] { precooldown(t, icon, Class::Gunner, effect.duration); },
            LASER_TARGETING => { run_effect(&mut self.modular_system.effect, effect, new, t.now); t.touch(WindowId::Class); }
            _ => {}
        }
    }
}
impl Manager for Gunner {
    fn start_skill(&mut self, t: &mut Tcc, cooldown: &Cooldown) -> bool {
        start_same([&mut self.balder, &mut self.bombardment, &mut self.modular_system.cooldown], cooldown, t.now)
    }
    fn change_skill(&mut self, t: &mut Tcc, skill: &Skill, ms: u32) -> bool {
        let mine = same_icon(&self.balder.skill, skill);
        if mine { self.balder.refresh(ms as u64, CooldownMode::Normal, t.now); }
        mine
    }
    fn effect_began(&mut self, t: &mut Tcc, effect: &Effect) { self.effect_on(t, effect, true); }
    fn effect_refreshed(&mut self, t: &mut Tcc, effect: &Effect) { self.effect_on(t, effect, false); }
    fn effect_ended(&mut self, t: &mut Tcc, effect: &Effect) {
        if !t.game.is_me(effect.target) || effect.id != LASER_TARGETING { return; }
        self.modular_system.effect.stop();
        t.touch(WindowId::Class);
    }
    fn animating(&self, t: &Tcc) -> Option<u64> {
        redraw_ms(t, [&self.balder, &self.bombardment, &self.modular_system.cooldown, &self.modular_system.effect], &[])
    }
}

#[cfg(test)]
mod tests {
    use super::{super::tests::*, *};
    use crate::testing::packet;
    use toolbox_core::codec::FieldValue::*;
    fn gunner(t: &Tcc) -> &Gunner { match &t.class.layout { Layout::Gunner(gunner) => gunner, other => panic!("{other:?}") } }
    #[test]
    fn balder_can_be_shortened_and_reloads_show_their_wait() {
        let mut t = logged_in(Class::Gunner, &[(130200, "balder"), (20600, "bombs"), (150100, "icon_skills.airdash_tex"), (110100, "icon_skills.ambushrolling_tex")], &[]);
        (cooldown(&mut t, 130200, 30_000), cooldown(&mut t, 20600, 30_000));
        for skill in [130200, 20600] { t.packet(&packet("S_DECREASE_COOLTIME_SKILL", t.now, [("skill", UInt32(skill)), ("cooldown", UInt32(8000))])); }
        assert_eq!((gunner(&t).balder.seconds(t.now), gunner(&t).bombardment.seconds(t.now)), (8., 30.));
        begin(&mut t, LASER_TARGETING, 9000, 1);
        assert_eq!(gunner(&t).modular_system.effect.seconds(t.now), 9.);
        begin(&mut t, DASHING_RELOAD, 2000, 1);
        assert_eq!(t.cooldowns.all().filter(|c| c.mode == CooldownMode::Pre && c.seconds(t.now) == 2.).count(), 2);
    }
}
