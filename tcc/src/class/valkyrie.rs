//! Valkyrie: what its window shows and the effects that drive it (`ValkyrieLayoutViewModel`, `ValkyrieAbnormalityTracker`).
//! Ragnarok is `t.class.stamina`.
use super::*;
use crate::skill::SkillWithEffect;

const RAGNAROK: u32 = 10155130;
const GRUGNIRS_BITE: u32 = 10155530;
const GODSFALL: u32 = 10155512;
const GODSFALL_WAIT: [u32; 2] = [10155510, GODSFALL];
const TWILIGHT_WALTZ: [u32; 4] = [GRUGNIRS_BITE, 10155540, 10155541, 10155542];

#[derive(Clone, Debug)]
pub struct Valkyrie {
    pub ragnarok: SkillWithEffect,
    pub godsfall: SkillWithEffect,
    pub runemarks: Counter,
    /// How full the white ring is: it stands still while Ragnarok is on.
    pub ring: f64,
}
impl Valkyrie {
    pub fn new(t: &Tcc) -> Self {
        let own = |id| SkillWithEffect::new(skill(t, id, Class::Valkyrie), true);
        Self { ragnarok: own(120100), godsfall: own(250100), runemarks: Counter::new(7, false), ring: 0. }
    }
    fn of_effect(&mut self, id: u32) -> Option<&mut Cooldown> {
        Some(match id { RAGNAROK => &mut self.ragnarok.effect, GODSFALL => &mut self.godsfall.effect, _ => return None })
    }
    fn effect_on(&mut self, t: &mut Tcc, effect: &Effect, new: bool) {
        if !t.game.is_me(effect.target) { return; }
        let (id, ms) = (effect.id, effect.duration);
        let mut wait = |icon| precooldown(t, icon, Class::Valkyrie, ms);
        if new && id == GRUGNIRS_BITE { wait("icon_skills.halfmoon_tex"); }
        // The bite's own 7 seconds are not a wait for the waltz.
        if new && TWILIGHT_WALTZ.contains(&id) && (id, ms) != (GRUGNIRS_BITE, 7000) { wait("icon_skills.rageslash_tex"); }
        if new && GODSFALL_WAIT.contains(&id) { wait("icon_skills.warbegin_tex"); }
        let Some(mine) = self.of_effect(id) else { return };
        run_effect(mine, effect, new, t.now);
        t.touch(WindowId::Class);
    }
}
impl Manager for Valkyrie {
    fn start_skill(&mut self, t: &mut Tcc, cooldown: &Cooldown) -> bool { start_same([&mut self.ragnarok.cooldown, &mut self.godsfall.cooldown], cooldown, t.now) }
    fn stamina_changed(&mut self, t: &mut Tcc) { if self.ragnarok.effect.is_available(t.now) { self.ring = t.class.stamina.factor(); } }
    fn effect_began(&mut self, t: &mut Tcc, effect: &Effect) { self.effect_on(t, effect, true); }
    fn effect_refreshed(&mut self, t: &mut Tcc, effect: &Effect) { self.effect_on(t, effect, false); }
    fn effect_ended(&mut self, t: &mut Tcc, effect: &Effect) {
        if !t.game.is_me(effect.target) { return; }
        let Some(mine) = self.of_effect(effect.id) else { return };
        mine.stop();
        t.touch(WindowId::Class);
    }
    fn packet(&mut self, t: &mut Tcc, p: &Packet) {
        if p.name != "S_WEAK_POINT" { return; }
        let before = self.runemarks.value;
        // Despite its name this is how many there are now (`TotalRunemarks`).
        self.runemarks.set(p.i32("runemarksAdded"), t.now);
        if before != self.runemarks.value { t.touch(WindowId::Class); }
    }
    fn animating(&self, t: &Tcc) -> Option<u64> {
        // The ring of a running Ragnarok moves smoothly, however long it lasts.
        let ring = (!self.ragnarok.effect.is_available(t.now)).then_some(50);
        redraw_ms(t, [&self.godsfall.cooldown, &self.godsfall.effect], &[]).into_iter().chain(ring).min()
    }
}

#[cfg(test)]
mod tests {
    use super::{super::tests::*, *};
    use crate::testing::packet;
    use toolbox_core::codec::FieldValue::*;
    fn valkyrie(t: &Tcc) -> &Valkyrie { match &t.class.layout { Layout::Valkyrie(valkyrie) => valkyrie, other => panic!("{other:?}") } }
    fn waits(t: &Tcc) -> Vec<&str> { t.cooldowns.all().filter(|c| c.mode == CooldownMode::Pre).map(|c| c.skill.icon.as_str()).collect() }
    const SKILLS: &[(u32, &str)] = &[(120100, "rag"), (250100, "icon_skills.warbegin_tex"), (90100, "icon_skills.halfmoon_tex"), (160100, "icon_skills.rageslash_tex")];
    #[test]
    fn runemarks_and_ragnarok_follow_the_packets() {
        let mut t = logged_in(Class::Valkyrie, SKILLS, &[]);
        t.packet(&packet("S_WEAK_POINT", t.now, [("target", UInt64(5)), ("runemarksRemoved", UInt32(3)), ("runemarksAdded", UInt32(7)), ("type", UInt32(0)), ("skill", UInt32(1))]));
        assert!(valkyrie(&t).runemarks.is_maxed());
        t.tick(t.now + 60_000);
        assert_eq!(valkyrie(&t).runemarks.value, 7, "they don't run out by themselves");
        stamina(&mut t, 1000, 1000);
        begin(&mut t, RAGNAROK, 20_000, 1);
        stamina(&mut t, 300, 1000);
        assert_eq!((valkyrie(&t).ring, valkyrie(&t).ragnarok.effect.seconds(t.now)), (1., 20.));
        end(&mut t, RAGNAROK);
        stamina(&mut t, 100, 1000);
        assert_eq!(valkyrie(&t).ring, 0.1);
    }
    #[test]
    fn each_effect_announces_its_skill() {
        for (id, ms, skills) in [(GODSFALL, 5000, &["icon_skills.warbegin_tex"][..]), (10155541, 5000, &["icon_skills.rageslash_tex"]),
            (GRUGNIRS_BITE, 7000, &["icon_skills.halfmoon_tex"]), (GRUGNIRS_BITE, 3000, &["icon_skills.halfmoon_tex", "icon_skills.rageslash_tex"])] {
            let mut t = logged_in(Class::Valkyrie, SKILLS, &[]);
            begin(&mut t, id, ms, 1);
            let mut found = waits(&t);
            found.sort();
            assert_eq!(found, skills, "{id} {ms}");
            assert_eq!(!valkyrie(&t).godsfall.effect.is_available(t.now), id == GODSFALL);
        }
    }
}
