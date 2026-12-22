//! Archer: what its window shows and the effects that drive it (`ArcherLayoutViewModel`, `ArcherAbnormalityTracker`).
use super::*;
use crate::skill::SkillWithEffect;

const FOCUS: u32 = 601400;
const FOCUS_X: u32 = 601450;
const WINDSONG: [u32; 2] = [602101, 602221];
const WIND_WALK: [u32; 2] = [602102, 602103];

#[derive(Clone, Debug)]
pub struct Archer {
    pub thunderbolt: Cooldown, pub windsong: SkillWithEffect, pub wind_walk: Cooldown, pub wind_walk_proc: bool,
    /// Its time is that of the empowered Focus; the plain one shows only its stacks.
    pub focus: Stacks,
}
impl Archer {
    pub fn new(t: &Tcc) -> Self {
        Self { thunderbolt: Cooldown::new(skill(t, 290100, Class::Archer), true), windsong: SkillWithEffect::new(skill(t, 350100, Class::Archer), true),
            wind_walk: Cooldown::new(skill(t, 340100, Class::Archer), false), wind_walk_proc: false, focus: Stacks::new(10) }
    }
    fn effect_on(&mut self, t: &mut Tcc, effect: &Effect, new: bool) {
        if !t.game.is_me(effect.target) { return; }
        let (ms, now) = (effect.duration as u64, t.now);
        match effect.id {
            FOCUS => self.focus.count = if new { 1 } else { effect.stacks },
            FOCUS_X => self.focus.run(10, effect.duration, now),
            id if WINDSONG.contains(&id) && new => self.windsong.effect.start(ms, now),
            id if WINDSONG.contains(&id) => self.windsong.effect.refresh(ms, CooldownMode::Normal, now),
            id if WIND_WALK.contains(&id) => {
                if new { self.wind_walk.start(ms, now); } else { self.wind_walk.refresh(ms, CooldownMode::Normal, now); }
                self.wind_walk_proc = true;
            }
            _ => return,
        }
        t.touch(WindowId::Class);
    }
}
impl Manager for Archer {
    fn start_skill(&mut self, t: &mut Tcc, cooldown: &Cooldown) -> bool {
        for mine in [&mut self.thunderbolt, &mut self.windsong.cooldown] {
            if same_icon(&mine.skill, &cooldown.skill) { mine.start(cooldown.duration, t.now); return true; }
        }
        false
    }
    fn change_skill(&mut self, t: &mut Tcc, skill: &Skill, ms: u32) -> bool {
        let mine = same_icon(&self.thunderbolt.skill, skill);
        if mine { self.thunderbolt.refresh(ms as u64, CooldownMode::Normal, t.now); }
        mine
    }
    fn reset_skill(&mut self, _: &mut Tcc, skill: &Skill) -> bool {
        let mine = same_icon(&self.thunderbolt.skill, skill);
        if mine { self.thunderbolt.stop(); }
        mine
    }
    fn effect_began(&mut self, t: &mut Tcc, effect: &Effect) { self.effect_on(t, effect, true); }
    fn effect_refreshed(&mut self, t: &mut Tcc, effect: &Effect) { self.effect_on(t, effect, false); }
    fn effect_ended(&mut self, t: &mut Tcc, effect: &Effect) {
        if !t.game.is_me(effect.target) { return; }
        match effect.id {
            // The empowered one may have begun already.
            FOCUS => self.focus.count = 0,
            FOCUS_X => self.focus.stop(),
            id if WINDSONG.contains(&id) => self.windsong.effect.stop(),
            id if WIND_WALK.contains(&id) => { self.wind_walk.stop(); self.wind_walk_proc = false; }
            _ => return,
        }
        t.touch(WindowId::Class);
    }
    fn animating(&self, t: &Tcc) -> Option<u64> { redraw_ms(t, [&self.thunderbolt, &self.windsong.cooldown, &self.windsong.effect, &self.wind_walk], &[&self.focus]) }
}

#[cfg(test)]
mod tests {
    use super::{super::tests::*, *};
    use crate::testing::packet;
    use toolbox_core::codec::FieldValue::*;
    fn archer(t: &Tcc) -> &Archer { match &t.class.layout { Layout::Archer(archer) => archer, other => panic!("{other:?}") } }
    #[test]
    fn focus_builds_up_until_it_is_empowered() {
        let mut t = logged_in(Class::Archer, &[], &[]);
        begin(&mut t, FOCUS, 10_000, 4);
        assert_eq!(archer(&t).focus.count, 1);
        refresh(&mut t, FOCUS, 10_000, 9);
        assert_eq!((archer(&t).focus.factor(), archer(&t).focus.left(t.now)), (0.9, 0.));
        begin(&mut t, FOCUS_X, 8000, 1);
        assert_eq!((archer(&t).focus.count, archer(&t).focus.left(t.now + 2000)), (10, 0.75));
        end(&mut t, FOCUS_X);
        assert_eq!(archer(&t).focus.count, 0);
    }
    #[test]
    fn a_reset_makes_thunderbolt_ready() {
        let mut t = logged_in(Class::Archer, &[(290100, "bolt"), (290130, "bolt")], &[]);
        cooldown(&mut t, 290130, 120_000);
        assert_eq!(archer(&t).thunderbolt.seconds(t.now), 120.);
        let crest = |kind| packet("S_CREST_MESSAGE", 0, [("unk", UInt32(0)), ("type", UInt32(kind)), ("skill", UInt32(290130))]);
        t.packet(&crest(1));
        assert!(!archer(&t).thunderbolt.is_available(t.now));
        t.packet(&crest(6));
        assert!(archer(&t).thunderbolt.is_available(t.now));
    }
}
