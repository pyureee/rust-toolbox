//! Lancer and Berserker reply ownership. No timers or waits on the input path. Only the
//! confirmed server action ID can identify an end. A rejection has no ID,
//! so it must be attributable to one outstanding request.
use std::collections::VecDeque;

/// Local ID of a block sent without a client animation. Real IDs count up from
/// one and never reach it.
pub const GUARD: u32 = u32::MAX;

#[derive(Default)]
pub struct Prediction {
    casts: VecDeque<Cast>,
    missed: Option<Missed>,
}

struct Missed {
    request: u32,
    owner: u32,
    previous_server: u32,
    expires: u64,
}

/// Relative speed difference required before resyncing active timers.
/// Ignores f32 wire rounding (e.g. 2.653 vs 2.652 = 0.04%) while catching
/// real buff mismatches such as Root Beer (+20 ASpd ≈ 9–10%).
pub const SPEED_TOLERANCE: f64 = 0.005;

pub fn speed_differs(predicted: Option<f64>, actual: Option<f64>) -> bool {
    let (Some(predicted), Some(actual)) = (predicted, actual) else {
        return false;
    };
    predicted.is_finite()
        && predicted > 0.
        && actual.is_finite()
        && actual > 0.
        && (actual - predicted).abs() / actual > SPEED_TOLERANCE
}

struct Cast {
    local: u32,
    request: u32,
    skill: u32,
    speed: Option<f64>,
    parent: Option<u32>,
    sent: u64,
    previous_server: u32,
    server: Option<u32>,
    ended: bool,
    invalid: bool,
    rejected: bool,
}

#[derive(Debug, PartialEq)]
pub enum Stage {
    Unknown,
    Predicted,
    Speed,
    Correct,
}

impl Prediction {
    fn prune(&mut self, now: u64) {
        while self
            .casts
            .front()
            .is_some_and(|c| now.saturating_sub(c.sent) >= 3000)
        {
            self.casts.pop_front();
        }
    }

    pub fn record(
        &mut self,
        now: u64,
        request: u32,
        skill: u32,
        local: u32,
        speed: Option<f64>,
        parent: Option<u32>,
        previous_server: u32,
    ) {
        self.prune(now);
        self.missed = None;
        if self.casts.len() >= 32 {
            self.casts.pop_front();
        }
        self.casts.push_back(Cast {
            local,
            request,
            skill,
            speed,
            parent,
            sent: now,
            previous_server,
            server: None,
            ended: false,
            invalid: false,
            rejected: false,
        });
    }

    // Some locally failed inputs are still forwarded by the generic emulator.
    // The response window only bounds matching, it never postpones a cast.
    pub fn missed(&mut self, request: u32, owner: u32, previous_server: u32, expires: u64) {
        self.missed = Some(Missed {
            request,
            owner,
            previous_server,
            expires,
        });
    }

    // Entries are in send order. An accepted child stands on its own even
    // if a delayed rejection later invalidates its predicted parent.
    fn invalidate(&mut self, index: usize, current: u32) -> bool {
        self.casts[index].invalid = true;
        let mut affected = self.casts[index].local == current;
        for i in index + 1..self.casts.len() {
            let child = &self.casts[i];
            if child.server.is_none()
                && child.parent.is_some_and(|parent| {
                    self.casts
                        .range(index..i)
                        .any(|c| c.invalid && c.local == parent)
                })
            {
                affected |= child.local == current;
                self.casts[i].invalid = true;
            }
        }
        affected
    }

    pub fn reject(&mut self, now: u64, skill: u32, current: u32) -> bool {
        self.prune(now);
        if self
            .missed
            .as_ref()
            .is_some_and(|m| now <= m.expires && m.request / 10000 == skill / 10000)
        {
            self.missed = None;
            return false;
        }
        let mut candidates = self
            .casts
            .iter()
            .enumerate()
            .filter(|(_, c)| !c.ended && !c.invalid && c.request / 10000 == skill / 10000);
        let Some((index, cast)) = candidates.next() else {
            return false;
        };
        if cast.server.is_some() || candidates.next().is_some() {
            return false;
        }
        self.casts[index].rejected = true;
        self.invalidate(index, current)
    }

    pub fn stage(
        &mut self,
        now: u64,
        skill: u32,
        server: u32,
        current: u32,
        in_action: bool,
        server_speed: Option<f64>,
    ) -> Stage {
        self.prune(now);
        if self.casts.iter().any(|c| c.server == Some(server)) {
            return Stage::Predicted;
        }
        let mut candidates = self.casts.iter().enumerate().filter(|(_, c)| {
            !c.rejected
                && c.server.is_none()
                && c.previous_server != server
                && c.request / 10000 == skill / 10000
        });
        let Some((index, cast)) = candidates.next() else {
            // A successful retry can arrive after the failure of the first
            // attempt. Never resurrect a released guard or replace newer work.
            if self.casts.back().is_some_and(|c| {
                c.rejected
                    && c.local == current
                    && c.server.is_none()
                    && c.previous_server != server
                    && skill / 10000 != 2
                    && c.request / 10000 == skill / 10000
            }) {
                self.casts.back_mut().unwrap().server = Some(server);
                return Stage::Correct;
            }
            if self.missed.as_ref().is_some_and(|m| {
                now <= m.expires
                    && m.owner == current
                    && server != m.previous_server
                    && m.request / 10000 == skill / 10000
            }) {
                let missed = self.missed.take().unwrap();
                self.record(
                    now,
                    missed.request,
                    skill,
                    current,
                    server_speed,
                    None,
                    missed.previous_server,
                );
                self.casts.back_mut().unwrap().server = Some(server);
                return Stage::Correct;
            }
            return Stage::Unknown;
        };
        if candidates.next().is_some() {
            return Stage::Unknown;
        }
        let matches = cast.skill == skill && !cast.invalid;
        let speed_changed =
            matches && in_action && cast.local == current && speed_differs(cast.speed, server_speed);
        self.casts[index].server = Some(server);
        if !matches && self.invalidate(index, current) {
            Stage::Correct
        } else if speed_changed {
            self.casts[index].speed = server_speed;
            Stage::Speed
        } else {
            Stage::Predicted
        }
    }

    pub fn adopted(&mut self, server: u32, local: u32, speed: Option<f64>) {
        if let Some(c) = self.casts.iter_mut().find(|c| c.server == Some(server)) {
            c.local = local;
            c.speed = speed;
            c.invalid = false;
            c.rejected = false;
            c.parent = None;
        }
    }

    pub fn end(&mut self, server: u32) -> Option<u32> {
        let c = self.casts.iter_mut().find(|c| c.server == Some(server))?;
        c.ended = true;
        Some(c.local)
    }

    pub fn pending(&self, local: u32) -> bool {
        self.casts
            .iter()
            .any(|c| c.local == local && c.server.is_none() && !c.invalid)
    }
    pub fn retire(&mut self, local: u32) {
        if let Some(c) = self
            .casts
            .iter_mut()
            .find(|c| c.local == local && c.server.is_none())
        {
            c.invalid = true;
            c.rejected = true;
        }
    }

    pub fn invalid(&self, local: u32) -> bool {
        self.casts.iter().any(|c| c.local == local && c.invalid)
    }

    /// The local action a server action confirmed.
    pub fn local(&self, server: u32) -> Option<u32> {
        self.casts
            .iter()
            .find(|c| c.server == Some(server))
            .map(|c| c.local)
    }

    /// Whether the server still runs this cast, or may yet. None when unknown.
    pub fn running(&self, local: u32) -> Option<bool> {
        self.casts
            .iter()
            .find(|c| c.local == local)
            .map(|c| !c.ended && !c.invalid)
    }

    /// `to` is `from`, or was chained from it.
    pub fn leads_to(&self, from: u32, to: u32) -> bool {
        let mut current = to;
        for _ in 0..=self.casts.len() {
            if current == from {
                return true;
            }
            match self
                .casts
                .iter()
                .find(|c| c.local == current)
                .and_then(|c| c.parent)
            {
                Some(parent) => current = parent,
                None => return false,
            }
        }
        false
    }

    /// Still unanswered. An accepted child proves its source was accepted.
    pub fn awaiting(&self, local: u32) -> bool {
        self.pending(local)
            && !self.casts.iter().any(|c| {
                c.server.is_some() && c.local != local && self.leads_to(local, c.local)
            })
    }

    /// Give up on an unanswered cast. True when the current animation, or the
    /// chain it came from, goes with it.
    pub fn fail(&mut self, local: u32, current: u32) -> bool {
        let Some(index) = self
            .casts
            .iter()
            .position(|c| c.local == local && c.server.is_none())
        else {
            return false;
        };
        self.casts[index].rejected = true;
        self.invalidate(index, current)
    }

    pub fn missed_matches(&self, now: u64, skill: u32) -> bool {
        self.missed
            .as_ref()
            .is_some_and(|m| now <= m.expires && m.request / 10000 == skill / 10000)
    }

    pub fn confirmed(&self, skill: u32) -> bool {
        self.casts
            .iter()
            .any(|c| c.server.is_some() && c.request / 10000 == skill / 10000)
    }

    /// A block the client never shows, so its reply belongs to no animation.
    pub fn guard(&mut self, now: u64, previous_server: u32) {
        self.refuse_guard();
        let missed = self.missed.take();
        self.record(now, 20200, 20200, GUARD, None, None, previous_server);
        self.missed = missed;
    }

    /// Attribute a refusal to the outstanding hidden block.
    pub fn refuse_guard(&mut self) -> bool {
        let Some(guard) = self
            .casts
            .iter_mut()
            .rev()
            .find(|c| c.local == GUARD && c.server.is_none() && !c.invalid)
        else {
            return false;
        };
        guard.invalid = true;
        guard.rejected = true;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn speed_mismatch_on_active_matching_cast_returns_speed_without_invalidation() {
        let mut pred = Prediction::default();
        pred.record(1000, 30200, 30230, 10, Some(2.65), None, 0);
        // Significant speed mismatch (e.g. Root Beer expired: 2.65 -> 2.41) on active cast.
        assert_eq!(
            pred.stage(1160, 30230, 77, 10, true, Some(2.41)),
            Stage::Speed
        );
        assert!(!pred.pending(10));
        assert!(!pred.invalid(10));
        // Duplicate confirmation for the same server action ID is a no-op.
        assert_eq!(
            pred.stage(1180, 30230, 77, 10, true, Some(2.41)),
            Stage::Predicted
        );
        assert_eq!(pred.end(77), Some(10));
    }

    #[test]
    fn rounding_noise_inactive_cast_and_non_real_speed_return_predicted() {
        // 1. f32 rounding difference (2.653 vs 2.652 = 0.038% < 0.5%) stays Predicted.
        let mut pred = Prediction::default();
        pred.record(1000, 30200, 30230, 10, Some(2.653), None, 0);
        assert_eq!(
            pred.stage(1160, 30230, 77, 10, true, Some(2.652)),
            Stage::Predicted
        );

        // 2. Inactive or superseded cast must not resync speed.
        let mut pred = Prediction::default();
        pred.record(1000, 181100, 181100, 10, Some(2.25), None, 0);
        assert_eq!(
            pred.stage(1160, 181100, 78, 11, true, Some(1.90)),
            Stage::Predicted
        );
        let mut pred = Prediction::default();
        pred.record(1000, 181100, 181100, 10, Some(2.25), None, 0);
        assert_eq!(
            pred.stage(1160, 181100, 79, 10, false, Some(1.90)),
            Stage::Predicted
        );

        // 3. Skills where S_ACTION_STAGE.speed != speed.real pass None.
        let mut pred = Prediction::default();
        pred.record(1000, 170200, 170200, 10, None, None, 0);
        assert_eq!(
            pred.stage(1160, 170200, 80, 10, true, None),
            Stage::Predicted
        );

        // 4. Wrong skill ID still returns Correct even when speed matches.
        let mut pred = Prediction::default();
        pred.record(1000, 131100, 131130, 10, Some(2.25), None, 0);
        assert_eq!(
            pred.stage(1160, 131100, 81, 10, true, Some(2.25)),
            Stage::Correct
        );
    }
}
