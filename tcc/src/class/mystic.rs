//! Mystic: what its window shows and the effects that drive it (`MysticLayoutViewModel`, `MysticAbnormalityTracker`, `AurasTracker`).
use super::*;
use crate::skill::SkillWithEffect;

pub const ELEMENTALIZE_ICON: &str = "icon_skills.spiritedness_tex";
const VOW: u32 = 700100;
const VENGEANCE: u32 = 702003;
const WRATH: u32 = 702004;
const ELEMENTALIZE: u32 = 702000;

/// An aura and whether it is on.
#[derive(Clone, Debug)]
pub struct Aura { pub skill: Skill, pub on: bool, ids: &'static [u32] }
#[derive(Clone, Debug)]
pub struct Mystic {
    /// The two for attacking and the two for the group.
    pub merciless: Aura, pub swift: Aura, pub tenacious: Aura, pub unyielding: Aura,
    pub elementalize: bool,
    pub contagion: Cooldown, pub vow: SkillWithEffect, pub vengeance: SkillWithEffect, pub wrath: SkillWithEffect,
}
impl Mystic {
    pub fn new(t: &Tcc) -> Self {
        let own = |id| skill(t, id, Class::Mystic);
        let aura = |id, ids| Aura { skill: own(id), on: false, ids };
        Self {
            merciless: aura(130500, &[700600, 700601, 700602, 700603]), swift: aura(140500, &[700700, 700701]),
            tenacious: aura(160500, &[700300]), unyielding: aura(150600, &[700200, 700201, 700202, 700203]),
            elementalize: false, contagion: Cooldown::new(own(410100), true),
            // The vow doesn't blink before it was used for the first time.
            vow: SkillWithEffect::new(own(120100), false), vengeance: SkillWithEffect::new(own(331700), true), wrath: SkillWithEffect::new(own(341600), true),
        }
    }
    pub fn offense_aura(&self) -> bool { self.merciless.on || self.swift.on }
    pub fn support_aura(&self) -> bool { self.tenacious.on || self.unyielding.on }
    /// The aura or Elementalize this effect belongs to.
    fn switch(&mut self, id: u32) -> Option<&mut bool> {
        if id == ELEMENTALIZE { return Some(&mut self.elementalize); }
        [&mut self.merciless, &mut self.swift, &mut self.tenacious, &mut self.unyielding].into_iter().find(|aura| aura.ids.contains(&id)).map(|aura| &mut aura.on)
    }
    fn timed(&mut self, id: u32) -> Option<&mut SkillWithEffect> {
        Some(match id { VOW => &mut self.vow, VENGEANCE => &mut self.vengeance, WRATH => &mut self.wrath, _ => return None })
    }
    fn turn(&mut self, t: &mut Tcc, id: u32, on: bool) {
        if self.switch(id).is_some_and(|switch| std::mem::replace(switch, on) != on) { t.touch(WindowId::Class); }
    }
    fn effect_on(&mut self, t: &mut Tcc, effect: &Effect, new: bool) {
        if !t.game.is_me(effect.target) { return; }
        self.turn(t, effect.id, true);
        let Some(mine) = self.timed(effect.id) else { return };
        run_effect(&mut mine.effect, effect, new, t.now);
        mine.cooldown.flash_on_available = true;
        t.touch(WindowId::Class);
    }
}
impl Manager for Mystic {
    fn start_skill(&mut self, t: &mut Tcc, cooldown: &Cooldown) -> bool {
        start_same([&mut self.contagion, &mut self.vow.cooldown, &mut self.vengeance.cooldown, &mut self.wrath.cooldown], cooldown, t.now)
    }
    fn effect_began(&mut self, t: &mut Tcc, effect: &Effect) { self.effect_on(t, effect, true); }
    fn effect_refreshed(&mut self, t: &mut Tcc, effect: &Effect) { self.effect_on(t, effect, false); }
    fn effect_ended(&mut self, t: &mut Tcc, effect: &Effect) {
        if !t.game.is_me(effect.target) { return; }
        self.turn(t, effect.id, false);
        let Some(mine) = self.timed(effect.id) else { return };
        mine.effect.stop();
        mine.cooldown.flash_on_available = true;
        t.touch(WindowId::Class);
    }
    fn animating(&self, t: &Tcc) -> Option<u64> {
        redraw_ms(t, [&self.vow, &self.vengeance, &self.wrath].into_iter().flat_map(|mine| [&mine.cooldown, &mine.effect]).chain([&self.contagion]), &[])
    }
}

#[cfg(test)]
mod tests {
    use super::{super::tests::*, *};
    fn mystic(t: &Tcc) -> &Mystic { match &t.class.layout { Layout::Mystic(mystic) => mystic, other => panic!("{other:?}") } }
    #[test]
    fn auras_and_elementalize_follow_their_effects() {
        let mut t = logged_in(Class::Mystic, &[], &[]);
        (begin(&mut t, 700701, 0x7FFF_FFFF, 1), begin(&mut t, 700300, 0x7FFF_FFFF, 1), begin(&mut t, ELEMENTALIZE, 0x7FFF_FFFF, 1));
        assert_eq!((mystic(&t).offense_aura(), mystic(&t).support_aura(), mystic(&t).elementalize), (true, true, true));
        // Changing the aura: the new one comes before the old one goes.
        (begin(&mut t, 700602, 0x7FFF_FFFF, 1), end(&mut t, 700701), end(&mut t, 700300), end(&mut t, ELEMENTALIZE));
        assert_eq!((mystic(&t).merciless.on, mystic(&t).swift.on), (true, false));
        assert_eq!((mystic(&t).offense_aura(), mystic(&t).support_aura(), mystic(&t).elementalize), (true, false, false));
    }
    #[test]
    fn the_vow_blinks_only_after_its_first_use() {
        let mut t = logged_in(Class::Mystic, &[(120100, "vow"), (410100, "contagion")], &[]);
        assert!(!mystic(&t).vow.cooldown.flash_on_available && mystic(&t).contagion.flash_on_available);
        (begin(&mut t, VOW, 60_000, 1), cooldown(&mut t, 120100, 30_000));
        assert_eq!((mystic(&t).vow.effect.seconds(t.now), mystic(&t).vow.cooldown.seconds(t.now), mystic(&t).vow.cooldown.flash_on_available), (60., 30., true));
        end(&mut t, VOW);
        assert!(mystic(&t).vow.effect.is_available(t.now));
    }
}
