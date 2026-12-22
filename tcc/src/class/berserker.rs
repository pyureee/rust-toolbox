//! Berserker: what its window shows and the effects that drive it (`BerserkerLayoutViewModel`, `BerserkerAbnormalityTracker`).
use super::*;
use crate::skill::SkillWithEffect;

const BLOODLUST: u32 = 400701;
const FIERY_RAGE: u32 = 400105;
const UNLEASH: u32 = 401705;
const SINISTER_DEXTER: u32 = 401706;
const RAMPAGE: u32 = 401710;

#[derive(Clone, Debug)]
pub struct Berserker {
    pub fiery_rage: SkillWithEffect, pub bloodlust: SkillWithEffect, pub unleash: SkillWithEffect, pub beast_fury: SkillWithEffect,
    /// The skills whose pictures the two stack counters show while unleashed.
    pub dexter: Skill, pub rampage: Skill,
    pub dexter_sinister_stacks: Stacks, pub rampage_stacks: Stacks,
    pub is_unleash_on: bool,
}
impl Berserker {
    pub fn new(t: &Tcc) -> Self {
        let own = |id| skill(t, id, Class::Berserker);
        let fixed = |id| SkillWithEffect::new(own(id), true);
        Self { fiery_rage: fixed(80600), bloodlust: fixed(210200), unleash: fixed(330100), beast_fury: fixed(370100), dexter: own(340100), rampage: own(360100),
            dexter_sinister_stacks: Stacks::new(10), rampage_stacks: Stacks::new(10), is_unleash_on: false }
    }
    fn effect_on(&mut self, t: &mut Tcc, effect: &Effect, new: bool) {
        if !t.game.is_me(effect.target) { return; }
        let mine = match effect.id {
            SINISTER_DEXTER => { self.dexter_sinister_stacks.run(effect.stacks, effect.duration, t.now); return t.touch(WindowId::Class); }
            RAMPAGE => { self.rampage_stacks.run(effect.stacks, effect.duration, t.now); return t.touch(WindowId::Class); }
            BLOODLUST => &mut self.bloodlust, FIERY_RAGE => &mut self.fiery_rage,
            UNLEASH => { self.is_unleash_on = true; &mut self.unleash }
            _ => return,
        };
        let ms = effect.duration as u64;
        if new { mine.effect.start(ms, t.now); } else { mine.effect.refresh(ms, CooldownMode::Normal, t.now); }
        t.touch(WindowId::Class);
    }
}
impl Manager for Berserker {
    fn start_skill(&mut self, t: &mut Tcc, cooldown: &Cooldown) -> bool {
        for mine in [&mut self.fiery_rage, &mut self.bloodlust, &mut self.unleash, &mut self.beast_fury] {
            if same_icon(&mine.cooldown.skill, &cooldown.skill) { mine.cooldown.start(cooldown.duration, t.now); return true; }
        }
        false
    }
    fn change_skill(&mut self, t: &mut Tcc, skill: &Skill, ms: u32) -> bool {
        let mine = same_icon(&self.unleash.cooldown.skill, skill);
        if mine { self.unleash.cooldown.refresh_skill(skill.id, ms as u64, CooldownMode::Normal, t.now); }
        mine
    }
    fn effect_began(&mut self, t: &mut Tcc, effect: &Effect) { self.effect_on(t, effect, true); }
    fn effect_refreshed(&mut self, t: &mut Tcc, effect: &Effect) { self.effect_on(t, effect, false); }
    fn effect_ended(&mut self, t: &mut Tcc, effect: &Effect) {
        if !t.game.is_me(effect.target) { return; }
        match effect.id {
            SINISTER_DEXTER => self.dexter_sinister_stacks.stop(), RAMPAGE => self.rampage_stacks.stop(),
            BLOODLUST => self.bloodlust.effect.stop(), FIERY_RAGE => self.fiery_rage.effect.stop(),
            UNLEASH => { self.is_unleash_on = false; self.unleash.effect.stop(); }
            _ => return,
        }
        t.touch(WindowId::Class);
    }
    fn animating(&self, t: &Tcc) -> Option<u64> {
        let skills = [&self.fiery_rage, &self.bloodlust, &self.unleash, &self.beast_fury];
        redraw_ms(t, skills.into_iter().flat_map(|skill| [&skill.cooldown, &skill.effect]), &[&self.dexter_sinister_stacks, &self.rampage_stacks])
    }
}

#[cfg(test)]
mod tests {
    use super::{super::tests::*, *};
    use crate::testing::packet;
    use toolbox_core::codec::FieldValue::*;
    fn berserker(t: &Tcc) -> &Berserker { match &t.class.layout { Layout::Berserker(berserker) => berserker, other => panic!("{other:?}") } }
    #[test]
    fn unleash_switches_the_window_and_counts_its_stacks() {
        let mut t = logged_in(Class::Berserker, &[(330100, "unleash"), (370100, "beast")], &[]);
        begin(&mut t, UNLEASH, 20_000, 1);
        begin(&mut t, SINISTER_DEXTER, 6000, 2);
        refresh(&mut t, SINISTER_DEXTER, 6000, 3);
        assert!(berserker(&t).is_unleash_on);
        assert_eq!((berserker(&t).dexter_sinister_stacks.count, berserker(&t).dexter_sinister_stacks.factor()), (3, 0.3));
        cooldown(&mut t, 330100, 100_000);
        t.packet(&packet("S_DECREASE_COOLTIME_SKILL", t.now, [("skill", UInt32(330100)), ("cooldown", UInt32(40_000))]));
        assert_eq!(berserker(&t).unleash.cooldown.seconds(t.now), 40.);
        (end(&mut t, UNLEASH), end(&mut t, SINISTER_DEXTER));
        assert_eq!((berserker(&t).is_unleash_on, berserker(&t).dexter_sinister_stacks.count), (false, 0));
    }
}
