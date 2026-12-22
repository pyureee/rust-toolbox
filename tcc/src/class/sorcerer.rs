//! Sorcerer: what its window shows and the effects that drive it (`SorcererLayoutViewModel`, `SorcererAbnormalityTracker`).
use super::*;
use crate::skill::SkillWithEffect;

const MANA_BOOST: [u32; 3] = [500150, 501602, 503061];
const FLAME_BOOST: u32 = 502070;
const FROST_BOOST: u32 = 502071;
const ARCANE_BOOST: u32 = 502072;
const FIRE_ICE_FUSION: u32 = 502020;

#[derive(Clone, Debug)]
pub struct Sorcerer {
    pub mana_boost: SkillWithEffect,
    /// Shows the fusion that the current elements give.
    pub fusion: Cooldown,
    pub elements: FusionElements,
    pub boosts: FusionElements,
    prime_flame: Skill, iceberg: Skill, arcane_storm: Skill, fusion_skill: Skill, fusion_boosted: Skill,
    latest_cooldown: i64,
    /// When the fusion was last used, and how long ago that was when the wait before Prime Flame's cooldown ended.
    used_at: Option<i64>, waited: i64,
}
impl Sorcerer {
    pub fn new(t: &Tcc) -> Self {
        let own = |id| skill(t, id, Class::Sorcerer);
        Self { mana_boost: SkillWithEffect::new(own(340200), true), fusion: Cooldown::new(own(360100), false), elements: FusionElements::default(), boosts: FusionElements::default(),
            prime_flame: own(360200), iceberg: own(360400), arcane_storm: own(360300), fusion_skill: own(360100), fusion_boosted: own(360600),
            latest_cooldown: 0, used_at: None, waited: 0 }
    }
    /// `CurrentFusionSkill`.
    fn current_fusion(&self) -> &Skill {
        match self.elements {
            FusionElements { flame: true, frost: true, arcane: false } => &self.prime_flame,
            FusionElements { flame: false, frost: true, arcane: true } => &self.iceberg,
            FusionElements { flame: true, frost: false, arcane: true } => &self.arcane_storm,
            _ => &self.fusion_skill,
        }
    }
    pub fn set_elements(&mut self, elements: FusionElements) {
        self.elements = elements;
        if self.fusion.skill != *self.current_fusion() { self.fusion.skill = self.current_fusion().clone(); }
    }
    /// The time to use Prime Flame is over: show what is left of its real cooldown (`EndFireIcePre`).
    fn end_fire_ice_wait(&mut self, now: i64) {
        if let Some(at) = self.used_at.take() { self.waited = now - at; }
        let left = self.latest_cooldown - self.waited;
        self.fusion.start(if left > 0 { left } else { self.latest_cooldown } as u64, now);
    }
    fn set_boosts(&mut self, t: &mut Tcc, boosts: FusionElements) {
        if std::mem::replace(&mut self.boosts, boosts) != boosts { show_elements(t); }
    }
    fn effect_on(&mut self, t: &mut Tcc, effect: &Effect, new: bool) {
        if !t.game.is_me(effect.target) { return; }
        match effect.id {
            FIRE_ICE_FUSION if new => {
                let fusion = t.db.abnormality(FIRE_ICE_FUSION).map(|ab| Skill::from_abnormality(ab, Class::Sorcerer));
                if let Some(fusion) = fusion { crate::cooldowns::start_precooldown(t, &fusion, effect.duration); }
            }
            id if MANA_BOOST.contains(&id) => {
                let (mine, ms) = (&mut self.mana_boost.effect, effect.duration as u64);
                if new { mine.start(ms, t.now); } else { mine.refresh(ms, CooldownMode::Normal, t.now); }
                t.touch(WindowId::Class);
            }
            FLAME_BOOST => self.set_boosts(t, FusionElements { flame: true, ..FusionElements::default() }),
            FROST_BOOST => self.set_boosts(t, FusionElements { frost: true, ..FusionElements::default() }),
            ARCANE_BOOST => self.set_boosts(t, FusionElements { arcane: true, ..FusionElements::default() }),
            _ => {}
        }
    }
}
fn show_elements(t: &mut Tcc) { t.touch(WindowId::Class); t.touch(WindowId::Character); }
impl Manager for Sorcerer {
    fn start_skill(&mut self, t: &mut Tcc, cooldown: &Cooldown) -> bool {
        if same_icon(&self.mana_boost.cooldown.skill, &cooldown.skill) {
            self.mana_boost.cooldown.start(cooldown.duration, t.now);
            return true;
        }
        let used = |this: &mut Self, now: i64| {
            this.fusion.start_mode(cooldown.duration, cooldown.mode, now);
            (this.latest_cooldown, this.used_at) = (cooldown.original_duration as i64, Some(now));
        };
        if same_icon(&self.prime_flame, &cooldown.skill) {
            self.fusion.skill = self.prime_flame.clone();
            if cooldown.mode == CooldownMode::Normal { used(self, t.now); } else { self.fusion.start_mode(cooldown.duration, cooldown.mode, t.now); }
            return true;
        }
        let fusion = if self.mana_boost.effect.is_available(t.now) { &self.fusion_skill } else { &self.fusion_boosted };
        if same_icon(fusion, &cooldown.skill) { used(self, t.now); t.touch(WindowId::Class); }
        false
    }
    fn effect_began(&mut self, t: &mut Tcc, effect: &Effect) { self.effect_on(t, effect, true); }
    fn effect_refreshed(&mut self, t: &mut Tcc, effect: &Effect) { self.effect_on(t, effect, false); }
    fn effect_ended(&mut self, t: &mut Tcc, effect: &Effect) {
        if !t.game.is_me(effect.target) { return; }
        match effect.id {
            id if MANA_BOOST.contains(&id) => self.mana_boost.effect.stop(),
            FLAME_BOOST | FROST_BOOST | ARCANE_BOOST => return self.set_boosts(t, FusionElements::default()),
            FIRE_ICE_FUSION => self.end_fire_ice_wait(t.now),
            _ => return,
        }
        t.touch(WindowId::Class);
    }
    fn packet(&mut self, t: &mut Tcc, p: &Packet) {
        if p.name != "S_PLAYER_STAT_UPDATE" { return; }
        // An element that is ready is told with a 4.
        let on = |name| p.u32(name) == 4;
        let elements = FusionElements { flame: on("fireEdge"), frost: on("iceEdge"), arcane: on("lightningEdge") };
        if elements != self.elements { self.set_elements(elements); show_elements(t); }
    }
    fn animating(&self, t: &Tcc) -> Option<u64> { redraw_ms(t, [&self.mana_boost.cooldown, &self.mana_boost.effect, &self.fusion], &[]) }
}

#[cfg(test)]
mod tests {
    use super::{super::tests::*, *};
    use crate::testing::packet;
    use toolbox_core::codec::FieldValue::*;
    fn sorcerer(t: &Tcc) -> &Sorcerer { match &t.class.layout { Layout::Sorcerer(sorcerer) => sorcerer, other => panic!("{other:?}") } }
    fn elements(t: &mut Tcc, [fire, ice, arcane]: [u32; 3]) {
        t.packet(&packet("S_PLAYER_STAT_UPDATE", t.now, [("fireEdge", UInt32(fire)), ("iceEdge", UInt32(ice)), ("lightningEdge", UInt32(arcane))]));
    }
    const SKILLS: &[(u32, &str)] = &[(340200, "boost"), (360100, "fusion"), (360600, "fusion2"), (360200, "flame"), (360400, "berg"), (360300, "storm")];
    #[test]
    fn the_elements_choose_the_fusion() {
        let mut t = logged_in(Class::Sorcerer, SKILLS, &[]);
        for (on, icon) in [([4, 4, 0], "flame"), ([0, 4, 4], "berg"), ([4, 0, 4], "storm"), ([4, 4, 4], "fusion"), ([1, 0, 0], "fusion")] {
            elements(&mut t, on);
            assert_eq!(sorcerer(&t).fusion.skill.icon, icon, "{on:?}");
        }
        assert!(!sorcerer(&t).elements.any(), "only a 4 means ready");
        begin(&mut t, FROST_BOOST, 5000, 1);
        assert_eq!(sorcerer(&t).boosts, FusionElements { frost: true, ..Default::default() });
        end(&mut t, FROST_BOOST);
        assert!(!sorcerer(&t).boosts.any());
    }
    #[test]
    fn prime_flame_shows_what_is_left_after_its_wait() {
        let mut t = logged_in(Class::Sorcerer, SKILLS, &[(FIRE_ICE_FUSION, "wait")]);
        cooldown(&mut t, 360200, 30_000);
        assert_eq!((sorcerer(&t).fusion.skill.icon.as_str(), sorcerer(&t).fusion.seconds(t.now)), ("flame", 30.));
        t.now += 4000;
        end(&mut t, FIRE_ICE_FUSION);
        assert_eq!(sorcerer(&t).fusion.seconds(t.now), 26.);
        // While Mana Boost is on, only the boosted fusion counts.
        begin(&mut t, 503061, 10_000, 1);
        cooldown(&mut t, 360100, 5000);
        assert_eq!(sorcerer(&t).fusion.seconds(t.now), 26.);
        cooldown(&mut t, 360600, 5000);
        assert_eq!(sorcerer(&t).fusion.seconds(t.now), 5.);
    }
}
