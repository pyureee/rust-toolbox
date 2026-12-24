//! Knows when you are fighting a boss, and keeps the pings of that fight.
use std::collections::HashMap;

/// A boss that is gone or healed may come right back, for example in its next phase. Unless it died,
/// the fight goes on when that takes no longer than this.
const COMES_BACK_MS: u64 = 10_000;
/// You leave combat when you die, but your party may fight on. When nothing hurts the boss for this
/// long while you are out of combat, the fight is over.
const QUIET_MS: u64 = 20_000;

struct Fight {
    started: u64,
    /// The last time you were in combat or the boss was hurt.
    active: u64,
    ended: Option<u64>,
    /// It can't go on anymore: the boss died, or you left.
    over: bool,
    /// When each ping was sent and how long it took.
    pings: Vec<(u64, u64)>,
}
#[derive(Default)]
pub(crate) struct Tracker {
    pub me: u64,
    pub combat: bool,
    /// The health of the bosses around you, and their full health.
    bosses: HashMap<u64, (i64, i64)>,
    fight: Option<Fight>,
}
/// A finished fight.
#[derive(Debug, PartialEq)]
pub(crate) struct Finished {
    pub ms: u64,
    pub pings: Vec<u64>,
}
impl Tracker {
    pub fn combat(&mut self, on: bool, now: u64) {
        if self.combat || on {
            self.touch(now);
        }
        self.combat = on;
        self.update(false, now);
    }
    pub fn boss(&mut self, id: u64, hp: i64, full: i64, now: u64) {
        if hp <= 0 {
            return self.gone(id, true, now);
        }
        if self.bosses.insert(id, (hp, full)).is_some_and(|(before, _)| before != hp) {
            self.touch(now);
        }
        self.update(false, now);
    }
    pub fn gone(&mut self, id: u64, died: bool, now: u64) {
        if self.bosses.remove(&id).is_some() {
            self.update(died, now);
        }
    }
    /// You are in a loading screen.
    pub fn left(&mut self, now: u64) {
        self.bosses.clear();
        self.combat = false;
        self.update(true, now);
    }
    /// Forgets the fight without a result.
    pub fn forget(&mut self) {
        self.fight = None;
    }
    pub fn ping(&mut self, sent: u64, ms: u64) {
        if let Some(fight) = &mut self.fight {
            fight.pings.push((sent, ms));
        }
    }
    /// The last fight, once it is over for good.
    pub fn finished(&mut self, now: u64) -> Option<Finished> {
        let fight = self.fight.as_mut()?;
        if fight.ended.is_none() && !self.combat && now.saturating_sub(fight.active) > QUIET_MS {
            (fight.ended, fight.over) = (Some(fight.active), true);
            // What is known about them is too old to start another fight with.
            self.bosses.clear();
        }
        let ended = fight.ended?;
        if !fight.over && now.saturating_sub(ended) <= COMES_BACK_MS {
            return None;
        }
        let fight = self.fight.take()?;
        let pings = fight.pings.into_iter().filter(|(sent, _)| *sent <= ended).map(|(_, ms)| ms).collect();
        Some(Finished { ms: ended.saturating_sub(fight.started), pings })
    }
    fn touch(&mut self, now: u64) {
        if let Some(fight) = &mut self.fight {
            fight.active = now;
        }
    }
    fn update(&mut self, over: bool, now: u64) {
        let hurt = self.bosses.values().any(|(hp, full)| hp < full);
        match &mut self.fight {
            None if hurt && self.combat => {
                self.fight = Some(Fight { started: now, active: now, ended: None, over: false, pings: Vec::new() });
            }
            Some(fight) if fight.ended.is_none() && !hurt => (fight.ended, fight.over) = (Some(now), over),
            Some(fight) if fight.ended.is_some() && over && !hurt => fight.over = true,
            Some(fight) if fight.ended.is_some() && !fight.over && hurt && self.combat => {
                (fight.ended, fight.active) = (None, now);
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const BOSS: u64 = 7;

    /// In combat with a boss that was just hurt, ten seconds in.
    fn fighting() -> Tracker {
        let mut fight = Tracker::default();
        fight.boss(BOSS, 100, 100, 0);
        fight.combat(true, 5_000);
        assert!(fight.fight.is_none(), "The boss is not hurt yet");
        fight.boss(BOSS, 99, 100, 10_000);
        fight.ping(11_000, 50);
        fight
    }
    fn done(ms: u64, pings: &[u64]) -> Option<Finished> {
        Some(Finished { ms, pings: pings.to_vec() })
    }

    #[test]
    fn a_fight_lasts_from_the_first_hit_until_the_boss_dies() {
        let mut fight = fighting();
        assert_eq!(fight.finished(60_000), None);
        fight.boss(BOSS, 0, 100, 70_000);
        // Sent before the boss died, and after.
        fight.ping(69_500, 900);
        fight.ping(71_000, 20);
        assert_eq!(fight.finished(71_000), done(60_000, &[50, 900]));
        assert_eq!(fight.finished(99_000), None, "Only told once");
        // Its body disappears later.
        fight.gone(BOSS, true, 100_000);
        assert_eq!(fight.finished(200_000), None);
    }
    #[test]
    fn all_hurt_bosses_have_to_die() {
        let mut fight = fighting();
        fight.boss(8, 50, 100, 20_000);
        fight.gone(BOSS, true, 30_000);
        assert_eq!(fight.finished(31_000), None);
        fight.gone(8, true, 40_000);
        assert_eq!(fight.finished(41_000), done(30_000, &[50]));
    }
    #[test]
    fn a_boss_that_comes_back_is_the_same_fight() {
        let mut fight = fighting();
        fight.gone(BOSS, false, 20_000);
        assert_eq!(fight.finished(25_000), None);
        fight.boss(8, 50, 100, 29_000);
        assert_eq!(fight.finished(60_000), None);
        fight.boss(8, 0, 100, 70_000);
        assert_eq!(fight.finished(71_000), done(60_000, &[50]));
    }
    #[test]
    fn a_wipe_ends_the_fight_too() {
        // The boss heals, and nobody comes back.
        let mut fight = fighting();
        fight.combat(false, 20_000);
        fight.boss(BOSS, 100, 100, 25_000);
        assert_eq!(fight.finished(35_000), None);
        assert_eq!(fight.finished(35_001), done(15_000, &[50]));
        // You are sent somewhere else.
        let mut fight = fighting();
        fight.left(20_000);
        assert_eq!(fight.finished(20_001), done(10_000, &[50]));
    }
    #[test]
    fn your_death_does_not_end_the_fight_while_the_party_goes_on() {
        let mut fight = fighting();
        fight.combat(false, 20_000);
        for second in 21..100 {
            fight.boss(BOSS, 99 - second / 2, 100, second as u64 * 1000);
            assert_eq!(fight.finished(second as u64 * 1000), None);
        }
        fight.boss(BOSS, 0, 100, 100_000);
        assert_eq!(fight.finished(101_000), done(90_000, &[50]));
        // Nothing happens anymore: it was over when you left combat.
        let mut fight = fighting();
        fight.combat(false, 20_000);
        assert_eq!(fight.finished(40_000), None);
        assert_eq!(fight.finished(40_001), done(10_000, &[50]));
        fight.combat(true, 50_000);
        assert!(fight.fight.is_none(), "Fighting something else");
    }
}
