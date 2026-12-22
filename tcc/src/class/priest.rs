//! Priest: what its window shows and the effects that drive it (`PriestLayoutViewModel`, `PriestAbnormalityTracker`).
use super::*;
use crate::skill::SkillWithEffect;

const ENERGY_STARS: [u32; 5] = [801500, 801501, 801502, 801503, 98000107];
const GRACE: u32 = 801700;
const TRIPLE_NEMESIS: u32 = 28090;
const DIVINE_CHARGE: u32 = 805713;
const EDICT: u32 = 805800;

#[derive(Clone, Debug)]
pub struct Priest {
    pub energy_stars: SkillWithEffect,
    pub grace: SkillWithEffect,
    pub edict: SkillWithEffect,
    pub divine_charge: SkillWithEffect,
    /// Its effect is the mark on the enemies.
    pub triple_nemesis: SkillWithEffect,
}
impl Priest {
    pub fn new(t: &Tcc) -> Self {
        let own = |id| SkillWithEffect::new(skill(t, id, Class::Priest), true);
        Self { energy_stars: own(350410), grace: own(390100), edict: own(430100), divine_charge: own(280200), triple_nemesis: own(290100) }
    }
    /// Grace and the Edict don't ask to be used while their effect is on. True when that changed.
    fn update_flashes(&mut self, now: i64) -> bool {
        let mut changed = false;
        for mine in [&mut self.grace, &mut self.edict] {
            let flash = mine.effect.is_available(now);
            changed |= std::mem::replace(&mut mine.cooldown.flash_on_available, flash) != flash;
        }
        changed
    }
    fn effect_on(&mut self, t: &mut Tcc, effect: &Effect, new: bool) {
        // The first three count on anyone, as in the original.
        let mine = match effect.id {
            TRIPLE_NEMESIS => {
                if crate::npc::find(t, effect.target).is_none() { return; }
                mark(t, effect.target);
                return self.marking_refreshed(t, effect.duration as u64);
            }
            id if ENERGY_STARS.contains(&id) => &mut self.energy_stars,
            DIVINE_CHARGE => &mut self.divine_charge,
            GRACE if t.game.is_me(effect.target) => &mut self.grace,
            EDICT if t.game.is_me(effect.target) => &mut self.edict,
            _ => return,
        };
        run_effect(&mut mine.effect, effect, new, t.now);
        self.update_flashes(t.now);
        t.touch(WindowId::Class);
    }
}
impl Manager for Priest {
    fn start_skill(&mut self, t: &mut Tcc, cooldown: &Cooldown) -> bool {
        start_same([&mut self.energy_stars.cooldown, &mut self.grace.cooldown, &mut self.edict.cooldown, &mut self.divine_charge.cooldown,
            &mut self.triple_nemesis.cooldown], cooldown, t.now)
    }
    fn change_skill(&mut self, t: &mut Tcc, skill: &Skill, ms: u32) -> bool {
        let mine = same_icon(&self.edict.cooldown.skill, skill);
        if mine { self.edict.cooldown.refresh_skill(skill.id, ms as u64, CooldownMode::Normal, t.now); }
        mine
    }
    fn effect_began(&mut self, t: &mut Tcc, effect: &Effect) { self.effect_on(t, effect, true); }
    fn effect_refreshed(&mut self, t: &mut Tcc, effect: &Effect) { self.effect_on(t, effect, false); }
    fn effect_ended(&mut self, t: &mut Tcc, effect: &Effect) {
        match effect.id {
            TRIPLE_NEMESIS => {
                unmark(t, effect.target);
                if t.class.marked.is_empty() { self.marking_expired(t); }
                return;
            }
            id if ENERGY_STARS.contains(&id) => self.energy_stars.effect.stop(),
            DIVINE_CHARGE => self.divine_charge.effect.stop(),
            GRACE if t.game.is_me(effect.target) => self.grace.effect.stop(),
            EDICT if t.game.is_me(effect.target) => self.edict.effect.stop(),
            _ => return,
        }
        self.update_flashes(t.now);
        t.touch(WindowId::Class);
    }
    fn marking_refreshed(&mut self, t: &mut Tcc, ms: u64) {
        self.triple_nemesis.effect.refresh(ms, CooldownMode::Normal, t.now);
        self.triple_nemesis.cooldown.flash_on_available = false;
        t.touch(WindowId::Class);
    }
    fn marking_expired(&mut self, t: &mut Tcc) {
        self.triple_nemesis.effect.stop();
        self.triple_nemesis.cooldown.flash_on_available = true;
        t.touch(WindowId::Class);
    }
    fn tick(&mut self, t: &mut Tcc) { if self.update_flashes(t.now) { t.touch(WindowId::Class); } }
    fn animating(&self, t: &Tcc) -> Option<u64> {
        let all = [&self.energy_stars, &self.grace, &self.edict, &self.divine_charge, &self.triple_nemesis];
        redraw_ms(t, all.into_iter().flat_map(|mine| [&mine.cooldown, &mine.effect]), &[])
    }
}

#[cfg(test)]
mod tests {
    use super::{super::tests::*, *};
    use crate::testing::packet;
    use toolbox_core::codec::FieldValue::*;
    fn priest(t: &Tcc) -> &Priest { match &t.class.layout { Layout::Priest(priest) => priest, other => panic!("{other:?}") } }
    #[test]
    fn grace_asks_for_attention_only_without_its_effect() {
        let mut t = logged_in(Class::Priest, &[(390100, "grace"), (430100, "edict"), (430110, "edict")], &[]);
        assert!(priest(&t).grace.cooldown.flash_on_available);
        begin(&mut t, GRACE, 5000, 1);
        cooldown(&mut t, 390100, 60_000);
        assert_eq!((priest(&t).grace.effect.seconds(t.now), priest(&t).grace.cooldown.flash_on_available), (5., false));
        t.tick(t.now + 5000);
        assert!(priest(&t).grace.cooldown.flash_on_available, "it ran out by itself");
        cooldown(&mut t, 430110, 60_000);
        t.packet(&packet("S_DECREASE_COOLTIME_SKILL", t.now, [("skill", UInt32(430110)), ("cooldown", UInt32(9000))]));
        assert_eq!(priest(&t).edict.cooldown.seconds(t.now), 9.);
    }
    #[test]
    fn only_grace_and_the_edict_must_be_on_me() {
        let mut t = logged_in(Class::Priest, &[], &[]);
        for id in [GRACE, EDICT, DIVINE_CHARGE, 801502] {
            with_manager(&mut t, |manager, t| manager.effect_began(t, &Effect { id, target: 5, duration: 9000, ..Effect::default() }));
        }
        let on = |mine: &SkillWithEffect| !mine.effect.is_available(t.now);
        assert_eq!([on(&priest(&t).grace), on(&priest(&t).edict), on(&priest(&t).divine_charge), on(&priest(&t).energy_stars)], [false, false, true, true]);
    }
    #[test]
    fn nemesis_lasts_until_the_last_marked_enemy() {
        let mut t = logged_in(Class::Priest, &[], &[]);
        let mark_on = |t: &mut Tcc, target| with_manager(t, |manager, t| manager.effect_began(t, &Effect { id: TRIPLE_NEMESIS, target, duration: 9000, ..Effect::default() }));
        mark_on(&mut t, 5);
        assert!(priest(&t).triple_nemesis.effect.is_available(t.now), "an unknown enemy doesn't count");
        for entity in [5, 6] { t.npc.list.push(crate::npc::Npc::new(entity, 1, 1, None, false, false, false)); }
        (mark_on(&mut t, 5), mark_on(&mut t, 6));
        t.packet(&packet("S_ABNORMALITY_END", t.now, [("target", UInt64(5)), ("id", UInt32(TRIPLE_NEMESIS))]));
        assert_eq!((priest(&t).triple_nemesis.effect.seconds(t.now), priest(&t).triple_nemesis.cooldown.flash_on_available), (9., false));
        t.packet(&packet("S_DESPAWN_NPC", t.now, [("gameId", UInt64(6))]));
        assert!(priest(&t).triple_nemesis.effect.is_available(t.now) && priest(&t).triple_nemesis.cooldown.flash_on_available);
    }
}
