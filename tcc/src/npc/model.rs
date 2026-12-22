//! One enemy: its health, when it rages, its timer and its effects (`Npc`, `BossViewModel`, `EnragePattern`, `TimerPattern`).
use crate::{abnormality::{Abnormality, AbnormalityDuration}, enums::*, text};
use std::sync::Arc;

/// How long a boss that died or left stays in the window before it fades out, and how long that takes.
pub const LEAVE_AFTER_MS: i64 = 5000;
pub const FADE_MS: i64 = 250;
pub const SHRINK_MS: i64 = 200;
/// How long the shield of Harrowhold's four dragons holds, and how long a broken one is shown.
pub const DRAGON_SHIELD_MS: i64 = 16_000;
const BROKEN_SHIELD_MS: i64 = 5000;

/// `TccUtils.IsPhase1Dragon`.
pub fn is_dragon(zone: u32, template: u32) -> bool { zone == 950 && (1100..=1103).contains(&template) }
/// `TccUtils.IsGuildTower`.
pub fn is_guild_tower(zone: u32, template: u32) -> bool { (zone, template) == (152, 5001) }
/// `TccUtils.IsFieldBoss`.
pub fn is_field_boss(zone: u32, template: u32) -> bool { matches!((zone, template), (39, 501) | (26, 5001) | (51, 4001)) }

/// When a boss rages: each time it lost `percentage` of its health, for `duration` seconds.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EnragePattern { pub percentage: f64, pub duration: i32, /** It never calms down. */ pub stays: bool, flat_hp: Option<f64> }
impl EnragePattern {
    const NEVER: Self = Self::new(0., 0);
    const fn new(percentage: f64, duration: i32) -> Self { Self { percentage, duration, stays: false, flat_hp: None } }
    const fn forever(percentage: f64) -> Self { Self { stays: true, ..Self::new(percentage, i32::MAX) } }
    /// Bosses that rage after losing a fixed amount of health.
    fn flat(hp: f64, max_hp: f64, duration: i32) -> Self {
        let mut pattern = Self { flat_hp: Some(hp), ..Self::new(0., duration) };
        pattern.set_max_hp(max_hp);
        pattern
    }
    fn set_max_hp(&mut self, max_hp: f64) {
        if let Some(hp) = self.flat_hp.filter(|_| max_hp > 0.) { self.percentage = hp / max_hp * 100.; }
    }
    /// `Npc.SetEnragePattern`. In ethical mode TCC says nothing about raging.
    fn of(zone: u32, template: u32, max_hp: f64, ethical: bool) -> Self {
        if ethical || is_field_boss(zone, template) { return Self::NEVER; }
        match (zone, template) {
            _ if is_dragon(zone, template) => Self::new(14., 50),
            (950, _) | (713, 81312) | (628, 1000) => Self::NEVER,
            (450, 1003) => Self::flat(600_000_000., max_hp, 72),
            // Ghillieglade
            (713, 81301) => Self::forever(100. - 65.),
            (713, 81398 | 81399) => Self::forever(100. - 25.),
            (620, 1000) => Self::flat(420_000_000., max_hp, 36),
            (622, 1000) => Self::flat(480_000_000., max_hp, 36),
            _ => Self::new(10., 36),
        }
    }
}

/// The time left to kill a boss, counted from the moment its health falls below `start_at` (`HpTriggeredTimerPattern`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TimerPattern { pub seconds: i32, pub start_at: f64, pub started: Option<i64> }
impl TimerPattern {
    /// `Npc.SetTimerPattern`.
    fn of(zone: u32, template: u32, ethical: bool) -> Option<Self> {
        let (minutes, start_at) = match (zone, template) {
            _ if ethical => return None,
            (950, 4000) => (10, 1.),                          // Vergos, last phase
            (982, 3000) => (8, 0.9),                          // Nightmare Kylos
            (920, 3000) => (5, 0.5),                          // Nightmare Antaroth
            (444, 2000) => (5, 0.3),                          // Bahaar
            (434, 1000 | 2000 | 3000 | 4000 | 5000 | 6000 | 7000 | 8000 | 9000 | 10000) => (10, 1.), // Dreadspire
            (3201, 2000) => (10, 0.75),                       // Nightmare Gossamer Regent
            (3202, 1000) => (10, 1.),                         // Nightmare Commander Kalligar
            _ => return None,
        };
        Some(Self { seconds: minutes * 60, start_at, started: None })
    }
    /// The bar under the boss's health: it starts where the health was, so the shorter of the two is losing.
    pub fn factor(&self, now: i64) -> Option<f64> {
        let part = 1. - (now - self.started?) as f64 / (self.seconds as f64 * 1000.);
        Some(self.start_at * part.clamp(0., 1.))
    }
    fn follow(&mut self, hp_factor: f64, now: i64) {
        if hp_factor >= self.start_at { self.started = None; } else if self.started.is_none() { self.started = Some(now); }
    }
    /// True when the time ran out just now.
    fn run_out(&mut self, now: i64) -> bool { self.started.take_if(|at| now - *at >= self.seconds as i64 * 1000).is_some() }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Npc {
    pub entity: u64, pub zone: u32, pub template: u32, pub name: String, pub species: Species,
    pub is_boss: bool,
    /// Enemies are known from when they appear, but shown only once their health changes.
    pub visible: bool,
    pub hp: f64, pub max_hp: f64,
    /// Health that will be shown with the next refresh.
    pub(super) waiting_hp: Option<f64>,
    pub(super) has_gage: bool,
    pub target: u64, pub aggro: AggroCircle,
    pub effects: Vec<AbnormalityDuration>,

    pub enraged: bool, pub pattern: EnragePattern,
    /// The percentage of health at which it rages next.
    pub next_enrage: f64,
    /// Parts of the health bar during which it raged, as percentages `(start, end)`.
    pub history: Vec<(f64, f64)>,
    /// The next loss of health starts a new part of `history`.
    open_history: bool,
    /// The game said how long this rage lasts.
    server_sent: bool,
    last_remaining: i32,
    /// Seconds left at `counting`, from when they go down.
    enrage_seconds: i32, counting: Option<i64>,
    /// When the red bar started to shrink, and for how many seconds.
    bar: Option<(i64, i32)>,

    pub timer: Option<TimerPattern>,
    /// It died or went out of sight then.
    pub leaving: Option<i64>,

    /// Harrowhold's dragons: whether the player stands in its corner, and its shield.
    pub selected: bool, pub shield: ShieldStatus, pub shield_since: i64,
}
impl Npc {
    pub fn new(entity: u64, zone: u32, template: u32, monster: Option<&crate::db::Monster>, is_boss: bool, visible: bool, ethical: bool) -> Self {
        let max_hp = monster.map_or(0, |m| m.max_hp) as f64;
        let pattern = EnragePattern::of(zone, template, max_hp, ethical);
        Self {
            entity, zone, template, name: monster.map_or_else(|| "Unknown".into(), |m| m.name.clone()), species: monster.map_or(Species::Unknown, |m| m.species),
            is_boss, visible, hp: max_hp, max_hp, waiting_hp: None, has_gage: false, target: 0, aggro: AggroCircle::None, effects: vec![],
            enraged: false, pattern, next_enrage: 100. - pattern.percentage, history: vec![], open_history: true, server_sent: false, last_remaining: 0,
            enrage_seconds: pattern.duration, counting: None, bar: None, timer: TimerPattern::of(zone, template, ethical), leaving: None,
            selected: true, shield: ShieldStatus::Off, shield_since: 0,
        }
    }
    pub fn is_tower(&self) -> bool { is_guild_tower(self.zone, self.template) }
    pub fn is_dragon(&self) -> bool { is_dragon(self.zone, self.template) }
    /// Field bosses don't tell their health.
    pub fn shows_hp(&self) -> bool { !is_field_boss(self.zone, self.template) }
    /// Whether a change of it can be seen.
    pub(super) fn drawn(&self) -> bool { self.visible || self.is_tower() || self.is_dragon() }
    pub fn hp_factor(&self) -> f64 { text::factor(self.hp, self.max_hp) }
    pub fn percentage(&self) -> f64 { self.hp_factor() * 100. }

    // ---- health
    pub fn set_max_hp(&mut self, max_hp: f64, now: i64) -> bool {
        if self.max_hp == max_hp { return false; }
        let before = self.hp_factor();
        self.max_hp = max_hp;
        self.pattern.set_max_hp(max_hp);
        if self.hp_factor() != before { self.hp_moved(now); }
        if self.hp_factor() == 1. { self.next_enrage = 100. - self.pattern.percentage; }
        true
    }
    /// Take over the health that waited (`FlushCache`). True when it changed.
    pub fn flush(&mut self, now: i64) -> bool {
        let Some(hp) = self.waiting_hp.take().filter(|hp| *hp != self.hp) else { return false };
        let before = self.hp_factor();
        self.hp = hp;
        if self.hp_factor() != before { self.hp_moved(now); }
        true
    }
    fn hp_moved(&mut self, now: i64) {
        let (factor, percentage) = (self.hp_factor(), self.percentage());
        if let Some(timer) = &mut self.timer { timer.follow(factor, now); }
        if !self.enraged || self.leaving.is_some() { return; }
        if std::mem::take(&mut self.open_history) { self.history.push((percentage, percentage)); }
        if let Some(last) = self.history.last_mut() { last.1 = percentage; }
    }
    /// It is shown from now on: what was guessed about its health before doesn't belong in the history.
    pub fn appear(&mut self) {
        self.visible = true;
        self.history.clear();
        self.open_history = true;
    }

    // ---- rage
    pub fn set_enraged(&mut self, on: bool, now: i64) -> bool {
        if self.leaving.is_some() || std::mem::replace(&mut self.enraged, on) == on { return false; }
        if on {
            self.history.push((self.percentage(), self.percentage()));
            self.open_history = false;
            self.counting = Some(now);
            self.bar = Some((now, self.pattern.duration));
        } else {
            self.open_history = true;
            self.server_sent = false;
            (self.counting, self.bar) = (None, None);
            self.next_enrage = (self.percentage() - self.pattern.percentage).max(0.);
            self.enrage_seconds = self.pattern.duration;
        }
        true
    }
    /// The game says how long the rage still lasts. The first time it does so tells the whole length.
    pub fn set_remaining(&mut self, ms: i32, now: i64) -> bool {
        if ms <= 0 || self.leaving.is_some() || std::mem::replace(&mut self.last_remaining, ms) == ms { return false; }
        let seconds = ms / 1000;
        if !self.server_sent && seconds != 0 { (self.pattern.duration, self.server_sent) = (seconds, true); }
        if self.enrage_left(now) < seconds as i64 { self.bar = Some((now, self.pattern.duration)); }
        (self.enrage_seconds, self.counting) = (seconds, Some(now));
        true
    }
    /// Seconds until it calms down. Below zero when it should have long ago.
    pub fn enrage_left(&self, now: i64) -> i64 {
        self.enrage_seconds as i64 - self.counting.map_or(0, |at| (self.leaving.unwrap_or(now) - at).max(0) / 1000)
    }
    /// The number inside the rhomb (`RhombEnrageTimerText`).
    pub fn enrage_timer(&self, now: i64) -> String {
        match self.pattern { _ if !self.enraged => String::new(), p if p.stays => "∞".into(), p if p.duration == 0 => "-".into(), _ => self.countdown(now) }
    }
    fn countdown(&self, now: i64) -> String { text::format_seconds(self.enrage_left(now).unsigned_abs()) }
    /// The text next to the small bar (`EnrageTBtext`).
    pub fn enrage_label(&self, mode: EnrageLabelMode, now: i64) -> String {
        if self.enraged { return if self.pattern.stays { "∞".into() } else { self.countdown(now) }; }
        match mode { EnrageLabelMode::Next => percent(self.next_enrage), EnrageLabelMode::Remaining => percent(self.percentage() - self.next_enrage) }
    }
    /// How much of the small bar is left: blue until the next rage, red during one.
    pub fn enrage_bar(&self, now: i64) -> f64 {
        if !self.enraged {
            let part = (self.percentage() - self.next_enrage) / self.pattern.percentage;
            return if part > 0. { part.min(1.) } else { 0. };
        }
        // As in the original it is full again when the time is over and the boss still rages.
        match self.rage_left(now) { part if part > 0. => part, _ => 1. }
    }
    /// The part of the rage that is left, 0 to 1.
    pub fn rage_left(&self, now: i64) -> f64 {
        match self.bar { Some((at, seconds)) if seconds > 0 && !self.pattern.stays => (1. - (now - at) as f64 / (seconds as f64 * 1000.)).clamp(0., 1.), _ => 1. }
    }
    /// Where the mark on the health bar belongs, in percent.
    pub fn enrage_mark(&self) -> f64 { if self.enraged { self.percentage() } else { self.next_enrage } }

    // ---- effects
    /// `AddorRefreshAbnormality`: endless ones come first.
    pub fn affect(&mut self, ab: Arc<Abnormality>, duration: u32, stacks: i32, now: i64) {
        if let Some(effect) = self.effects.iter_mut().find(|effect| effect.abnormality.id == ab.id) {
            effect.refresh(duration, stacks, now);
            effect.abnormality = ab;
            return;
        }
        let effect = AbnormalityDuration::new(ab, duration, stacks, self.entity, true, false, now);
        if effect.endless() { self.effects.insert(0, effect); } else { self.effects.push(effect); }
    }

    // ---- time
    pub fn gone_after(&self) -> i64 { LEAVE_AFTER_MS + if self.is_boss { FADE_MS } else { SHRINK_MS } }
    pub(super) fn is_gone(&self, now: i64) -> bool { self.leaving.is_some_and(|at| now - at >= self.gone_after()) }
    /// How much of the farewell is over: 0 until it starts to fade or shrink, 1 at its end.
    pub fn farewell(&self, now: i64) -> f64 {
        self.leaving.map_or(0., |at| ((now - at - LEAVE_AFTER_MS) as f64 / (self.gone_after() - LEAVE_AFTER_MS) as f64).clamp(0., 1.))
    }
    /// What time alone changes. True when it can be seen.
    pub(super) fn tick(&mut self, now: i64) -> bool {
        let healed = self.shield == ShieldStatus::Broken && now - self.shield_since >= BROKEN_SHIELD_MS;
        if healed { self.shield = ShieldStatus::Off; }
        self.timer.as_mut().is_some_and(|timer| timer.run_out(now)) || healed
    }
    pub fn set_shield(&mut self, shield: ShieldStatus, now: i64) { (self.shield, self.shield_since) = (shield, now); }
}
/// `0.#%`: one decimal, but not for whole numbers.
fn percent(value: f64) -> String { format!("{}%", one_decimal(value)) }
pub fn one_decimal(value: f64) -> String {
    let rounded = (value * 10.).round() / 10.;
    if rounded.fract() == 0. { format!("{}", rounded as i64) } else { format!("{rounded:.1}") }
}
/// `N0`: whole numbers with commas.
pub fn grouped(value: f64) -> String {
    let digits = format!("{}", value.round().abs() as u64);
    let mut out = String::with_capacity(digits.len() * 4 / 3 + 1);
    if value.round() < 0. { out.push('-'); }
    for (at, digit) in digits.chars().enumerate() {
        if at > 0 && (digits.len() - at) % 3 == 0 { out.push(','); }
        out.push(digit);
    }
    out
}
