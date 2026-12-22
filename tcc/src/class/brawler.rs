//! Brawler: what its window shows and the effects that drive it (`BrawlerLayoutViewModel`, `BrawlerAbnormalityTracker`).
//! Rage is `t.class.stamina`.
use super::*;

const GROWING_FURY: u32 = 10153040;
const COUNTER_GLYPH: u32 = 31020;

#[derive(Clone, Debug)]
pub struct Brawler {
    pub growing_fury: bool,
    /// Counter can be used for this long; it is shown only then.
    pub counter: Cooldown, pub counter_proc: bool,
    pub rhythmic_blows: Cooldown, pub infuriate: Cooldown,
}
impl Brawler {
    pub fn new(t: &Tcc) -> Self {
        let own = |id, flash| Cooldown::new(skill(t, id, Class::Brawler), flash);
        Self { growing_fury: false, counter: own(21200, false), counter_proc: false, rhythmic_blows: own(260100, true), infuriate: own(140100, true) }
    }
}
impl Manager for Brawler {
    fn start_skill(&mut self, t: &mut Tcc, cooldown: &Cooldown) -> bool { start_same([&mut self.rhythmic_blows, &mut self.infuriate], cooldown, t.now) }
    fn change_skill(&mut self, t: &mut Tcc, skill: &Skill, ms: u32) -> bool {
        let ms = ms as u64;
        if same_icon(&self.rhythmic_blows.skill, skill) { self.rhythmic_blows.refresh_skill(skill.id, ms, CooldownMode::Normal, t.now); }
        else if same_icon(&self.infuriate.skill, skill) { self.infuriate.refresh(ms, CooldownMode::Normal, t.now); }
        else { return false; }
        true
    }
    fn effect_began(&mut self, t: &mut Tcc, effect: &Effect) {
        if !t.game.is_me(effect.target) { return; }
        match effect.id {
            GROWING_FURY => self.growing_fury = true,
            COUNTER_GLYPH => { self.counter.start(effect.duration as u64, t.now); self.counter_proc = true; }
            _ => return,
        }
        t.touch(WindowId::Class);
    }
    fn effect_refreshed(&mut self, t: &mut Tcc, effect: &Effect) { self.effect_began(t, effect); }
    fn effect_ended(&mut self, t: &mut Tcc, effect: &Effect) {
        if !t.game.is_me(effect.target) { return; }
        match effect.id {
            GROWING_FURY => self.growing_fury = false,
            COUNTER_GLYPH => { self.counter.stop(); self.counter_proc = false; }
            _ => return,
        }
        t.touch(WindowId::Class);
    }
    fn animating(&self, t: &Tcc) -> Option<u64> { redraw_ms(t, [&self.counter, &self.rhythmic_blows, &self.infuriate], &[]) }
}

#[cfg(test)]
mod tests {
    use super::{super::tests::*, *};
    use crate::testing::packet;
    use toolbox_core::codec::FieldValue::*;
    fn brawler(t: &Tcc) -> &Brawler { match &t.class.layout { Layout::Brawler(brawler) => brawler, other => panic!("{other:?}") } }
    #[test]
    fn the_counter_is_there_only_while_it_can_be_used() {
        let mut t = logged_in(Class::Brawler, &[(21200, "counter")], &[]);
        (begin(&mut t, COUNTER_GLYPH, 4000, 1), begin(&mut t, GROWING_FURY, 0x7FFF_FFFF, 1));
        assert_eq!((brawler(&t).counter_proc, brawler(&t).counter.seconds(t.now), brawler(&t).growing_fury), (true, 4., true));
        (end(&mut t, COUNTER_GLYPH), end(&mut t, GROWING_FURY));
        assert_eq!((brawler(&t).counter_proc, brawler(&t).counter.is_available(t.now), brawler(&t).growing_fury), (false, true, false));
    }
    #[test]
    fn later_hits_of_rhythmic_blows_dont_change_it() {
        let mut t = logged_in(Class::Brawler, &[(260100, "blows"), (260101, "blows"), (140100, "taunt")], &[]);
        (cooldown(&mut t, 260100, 20_000), cooldown(&mut t, 140100, 20_000));
        for (skill, left) in [(260101, 20.), (260100, 5.)] {
            t.packet(&packet("S_DECREASE_COOLTIME_SKILL", t.now, [("skill", UInt32(skill)), ("cooldown", UInt32(5000))]));
            assert_eq!(brawler(&t).rhythmic_blows.seconds(t.now), left);
        }
    }
}
