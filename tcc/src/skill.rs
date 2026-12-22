//! A skill and the countdown until it can be used again.
use crate::{abnormality::Abnormality, enums::*};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Skill {
    pub id: u32,
    pub class: Class,
    pub name: String,
    pub tooltip: String,
    /// Picture path in the game's icon set, lower case.
    pub icon: String,
    /// `mount`, `eventseed`, `off` or empty.
    pub detail: String,
}
impl Skill {
    pub fn new(id: u32, class: Class, name: &str, tooltip: &str, icon: &str) -> Self {
        Self { id, class, name: name.into(), tooltip: tooltip.into(), icon: icon.to_lowercase(), detail: String::new() }
    }
    pub fn from_abnormality(effect: &Abnormality, class: Class) -> Self {
        Self::new(effect.id, class, &effect.name, &effect.tooltip, &effect.icon)
    }
    /// The name without its level ("Backstab IX" is "Backstab").
    pub fn short_name(&self) -> &str {
        let Some((start, last)) = self.name.rsplit_once(' ') else {
            return if self.name.len() < 5 && self.name.contains(['X', 'I', 'V']) { "" } else { &self.name };
        };
        if last.chars().count() >= 5 || !last.contains(['X', 'I', 'V']) { &self.name } else { start }
    }
}

/// A countdown. It only stores when it started and ends, so reading it needs the time:
/// nothing has to tick for it to be right, and drawing it is a plain calculation.
#[derive(Clone, Debug, PartialEq)]
pub struct Cooldown {
    pub skill: Skill,
    pub kind: CooldownType,
    pub mode: CooldownMode,
    /// How long this run lasts, in ms (0 when never started or stopped).
    pub duration: u64,
    /// How long the run was when it started; a refresh keeps it.
    pub original_duration: u64,
    /// When this run started and ends, in ms since 1970.
    pub started: i64,
    pub ends: i64,
    running: bool,
    /// Blink while ready to use (still subject to the player's setting and to being in combat).
    pub flash_on_available: bool,
    /// Counts resets by a proc, so a window can play the reset animation once per change.
    pub resets: u32,
    /// Counts early ends, so a window can flash the skill even when it was already ready.
    pub stops: u32,
}
impl Default for Cooldown { fn default() -> Self { Self::new(Skill::default(), false) } }
impl Cooldown {
    const FOREVER: u64 = i32::MAX as u64;
    pub fn new(skill: Skill, flash_on_available: bool) -> Self {
        Self { skill, kind: CooldownType::Skill, mode: CooldownMode::Normal, duration: 0, original_duration: 0, started: 0, ends: 0,
            running: false, flash_on_available, resets: 0, stops: 0 }
    }
    /// One that isn't running yet, for a skill, an item or an effect.
    pub fn of(skill: Skill, kind: CooldownType) -> Self { Self { kind, ..Self::new(skill, false) } }
    /// A countdown already running. Items give their time in seconds.
    pub fn running(skill: Skill, cooldown: u64, kind: CooldownType, mode: CooldownMode, now: i64) -> Self {
        let mut this = Self { kind, ..Self::new(skill, false) };
        let cooldown = if kind == CooldownType::Item { cooldown * 1000 } else { cooldown };
        if cooldown != 0 { this.start_mode(cooldown, mode, now); }
        this
    }
    pub fn start(&mut self, ms: u64, now: i64) { self.start_mode(ms, CooldownMode::Normal, now) }
    pub fn start_mode(&mut self, ms: u64, mode: CooldownMode, now: i64) {
        if ms >= Self::FOREVER { return; }
        (self.duration, self.original_duration, self.mode) = (ms, ms, mode);
        (self.started, self.ends, self.running) = (now, now + ms as i64, true);
    }
    /// Run as `other` runs.
    pub fn start_as(&mut self, other: &Cooldown, now: i64) {
        let original = other.original_duration;
        // The countdown before the cooldown is over once the skill is really used.
        if self.mode == CooldownMode::Pre && !self.is_available(now) { self.stops += 1; }
        self.start_mode(other.duration, other.mode, now);
        if other.duration < Self::FOREVER { self.original_duration = original; }
    }
    pub fn refresh(&mut self, ms: u64, mode: CooldownMode, now: i64) {
        if ms == 0 || ms >= Self::FOREVER { return self.stop(); }
        (self.mode, self.duration) = (mode, ms);
        if self.original_duration == 0 { self.original_duration = ms; }
        (self.started, self.ends, self.running) = (now, now + ms as i64, true);
    }
    /// A refresh for skill `id`. Updates of a skill's later parts don't touch the whole skill.
    pub fn refresh_skill(&mut self, id: u32, ms: u64, mode: CooldownMode, now: i64) {
        if self.skill.id % 10 == 0 && id % 10 != 0 { return; }
        self.refresh(ms, mode, now);
    }
    pub fn stop(&mut self) { (self.duration, self.ends, self.running) = (0, 0, false); self.stops += 1; }
    pub fn proc_reset(&mut self) { self.resets += 1; }
    pub fn left_ms(&self, now: i64) -> i64 { if self.running { (self.ends - now).max(0) } else { 0 } }
    pub fn seconds(&self, now: i64) -> f64 { self.left_ms(now) as f64 / 1000. }
    pub fn is_available(&self, now: i64) -> bool { self.left_ms(now) == 0 }
    /// The part still left: 1 when just started, 0 when ready.
    pub fn factor(&self, now: i64) -> f64 {
        if self.duration == 0 { 0. } else { (self.left_ms(now) as f64 / self.duration as f64).clamp(0., 1.) }
    }
    /// How much of the dark slice is left: like `factor`, but a cooldown that was shortened starts with a smaller slice.
    pub fn slice(&self, now: i64) -> f64 {
        let start = if self.original_duration == 0 { 1. } else { (self.duration as f64 / self.original_duration as f64).min(1.) };
        self.factor(now) * start
    }
    /// True once, right after the countdown ran out. Call it from a `tick`.
    pub fn take_ended(&mut self, now: i64) -> bool {
        let ended = self.running && now >= self.ends;
        if ended { self.running = false; }
        ended
    }
    /// The time as TCC writes it on a skill (`CooldownsDecimalMode`).
    pub fn label(&self, now: i64, decimals: CooldownDecimalMode) -> String { time_label(self.seconds(now), decimals) }
}
/// Seconds the way TCC prints them on skills: `8.4`, `42`, `3m`, `2h`.
pub fn time_label(seconds: f64, decimals: CooldownDecimalMode) -> String {
    let with_decimal = match decimals {
        CooldownDecimalMode::Never => false,
        CooldownDecimalMode::LessThanOne => seconds < 1.,
        CooldownDecimalMode::LessThanTen => seconds < 10.,
    };
    if with_decimal { return format!("{seconds:.1}"); }
    // TCC rounds the last ten seconds and cuts everything above.
    crate::text::format_seconds(if seconds < 10. { (seconds + 0.5) as u64 } else { seconds as u64 })
}

/// A skill together with the effect it gives (`SkillWithEffect`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SkillWithEffect { pub cooldown: Cooldown, pub effect: Cooldown }
impl SkillWithEffect {
    pub fn new(skill: Skill, can_flash: bool) -> Self {
        Self { cooldown: Cooldown::new(skill.clone(), can_flash), effect: Cooldown::new(skill, false) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_countdown_runs_out_and_says_so_once() {
        let mut cooldown = Cooldown::new(Skill::new(10, Class::Archer, "Rapid Fire IX", "", "A"), true);
        assert!(cooldown.is_available(0));
        cooldown.start(2000, 1000);
        assert_eq!((cooldown.seconds(2000), cooldown.factor(2000)), (1., 0.5));
        assert!(!cooldown.take_ended(2999));
        assert!(cooldown.take_ended(3000));
        assert!(!cooldown.take_ended(3001));
        assert!(cooldown.is_available(3001));
        cooldown.refresh_skill(11, 500, CooldownMode::Normal, 4000);
        assert!(cooldown.is_available(4000), "a later part of the skill must not restart it");
    }
    #[test]
    fn names_lose_their_level() {
        let name = |text: &str| Skill::new(1, Class::Common, text, "", "").short_name().to_owned();
        assert_eq!(name("Rapid Fire IX"), "Rapid Fire");
        assert_eq!(name("Radiant Arrow"), "Radiant Arrow");
        assert_eq!(name("Backstab"), "Backstab");
    }
    #[test]
    fn a_shortened_cooldown_keeps_its_place_on_the_circle() {
        let mut cooldown = Cooldown::new(Skill::default(), false);
        cooldown.start(10_000, 0);
        cooldown.refresh(4000, CooldownMode::Normal, 1000);
        assert_eq!((cooldown.slice(1000), cooldown.slice(3000), cooldown.slice(5000)), (0.4, 0.2, 0.));
        cooldown.refresh(20_000, CooldownMode::Normal, 5000);
        assert_eq!(cooldown.slice(5000), 1.);
        cooldown.refresh(0, CooldownMode::Normal, 6000);
        assert_eq!((cooldown.is_available(6000), cooldown.stops), (true, 1));
    }
    #[test]
    fn times_are_written_like_tcc_does() {
        use CooldownDecimalMode::*;
        let label = |seconds| [Never, LessThanOne, LessThanTen].map(|mode| time_label(seconds, mode));
        assert_eq!(label(0.44), ["0", "0.4", "0.4"]);
        assert_eq!(label(7.52), ["8", "8", "7.5"]);
        assert_eq!(label(42.9), ["42", "42", "42"]);
        assert_eq!(label(185.), ["3m", "3m", "3m"]);
    }
}
