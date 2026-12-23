//! Source-compatible stack, death and aggro intervals in .NET ticks.
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Interval {
    pub begin: i64,
    pub end: i64,
    pub stack: i32,
}
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Timeline {
    intervals: Vec<Interval>,
}
impl Timeline {
    /// AbnormalityStorage.ClearEnded keeps only the currently open span, with
    /// its original start time and stack (not the time of the meter reset).
    pub fn clear_ended(&mut self) {
        let active = self
            .intervals
            .last()
            .copied()
            .filter(|last| last.end == i64::MAX);
        self.intervals.clear();
        self.intervals.extend(active);
        // Long-lived active buffs survive reset. Their ended spans must not
        // leave a large, otherwise empty allocation behind.
        if active.is_some() && self.intervals.capacity() > 256 {
            self.intervals.shrink_to(32);
        }
    }
    pub fn start(&mut self, time: i64, stack: i32) {
        if let Some(last) = self.intervals.last_mut() {
            if last.end == i64::MAX {
                if last.stack == stack {
                    return;
                }
                if last.begin == time {
                    self.intervals.pop();
                } else {
                    last.end = time;
                }
            }
        }
        self.intervals.push(Interval {
            begin: time,
            end: i64::MAX,
            stack,
        });
    }
    pub fn end(&mut self, time: i64) {
        if let Some(last) = self.intervals.last_mut() {
            if last.end == i64::MAX {
                last.end = time;
            }
        }
    }
    pub fn ended(&self) -> bool {
        self.intervals
            .last()
            .is_none_or(|last| last.end != i64::MAX)
    }
    pub fn last_stack(&self) -> Option<i32> {
        self.intervals.last().map(|last| last.stack)
    }
    pub fn last_start(&self) -> Option<i64> {
        self.intervals.last().map(|last| last.begin)
    }
    pub fn last_end(&self) -> Option<i64> {
        self.intervals.last().map(|last| last.end)
    }
    pub fn intervals(&self) -> &[Interval] {
        &self.intervals
    }
    pub fn duration(&self, begin: i64, end: i64, stack: i32) -> i64 {
        let stack = if stack == -1 {
            self.max_stack(begin, end)
        } else {
            stack
        };
        self.intervals
            .iter()
            .filter(|x| end >= x.begin && begin <= x.end && (stack == 0 || x.stack == stack))
            .map(|x| x.end.min(end) - x.begin.max(begin))
            .sum()
    }
    pub fn count(&self, begin: i64, end: i64, stack: i32) -> usize {
        self.intervals
            .iter()
            .filter(|x| {
                (stack == 0 || x.stack == stack)
                    && (begin == 0 || end == 0 || (begin <= x.end && end >= x.begin))
            })
            .count()
    }
    pub fn max_stack(&self, begin: i64, end: i64) -> i32 {
        self.intervals
            .iter()
            .filter(|x| begin == 0 || end == 0 || (end >= x.begin && begin <= x.end))
            .map(|x| x.stack)
            .max()
            .unwrap_or(0)
    }
    pub fn stacks(&self, begin: i64, end: i64) -> Vec<i32> {
        let mut lengths = std::collections::BTreeMap::<i32, i128>::new();
        for x in self
            .intervals
            .iter()
            .filter(|x| begin == 0 || end == 0 || (begin <= x.end && end >= x.begin))
        {
            *lengths.entry(x.stack).or_default() += i128::from(x.end) - i128::from(x.begin);
        }
        lengths
            .into_iter()
            .filter_map(|(stack, length)| {
                (length >= i128::from(crate::TICKS_PER_SECOND)).then_some(stack)
            })
            .collect()
    }
    pub fn clipped(&self, begin: i64, end: i64) -> Self {
        if begin == 0 || end == 0 {
            return self.clone();
        }
        Self {
            intervals: self
                .intervals
                .iter()
                .filter(|x| x.begin < end && x.end > begin)
                .map(|x| Interval {
                    begin: x.begin.max(begin),
                    end: x.end.min(end),
                    stack: x.stack,
                })
                .collect(),
        }
    }
    /// Zero-allocation equivalent of `self.clipped(begin, end).last_end() == Some(end)`.
    pub fn active_at_end(&self, begin: i64, end: i64) -> bool {
        if begin == 0 || end == 0 {
            return self.last_end() == Some(end);
        }
        self.intervals
            .iter()
            .rev()
            .find(|x| x.begin < end && x.end > begin)
            .is_some_and(|x| x.end >= end)
    }
}

/// How long at least one of these was there. Time they share counts once.
pub fn covered<'a>(
    timelines: impl IntoIterator<Item = &'a Timeline>,
    begin: i64,
    end: i64,
) -> i64 {
    let mut spans: Vec<_> = timelines
        .into_iter()
        .flat_map(|timeline| &timeline.intervals)
        .map(|x| (x.begin.max(begin), x.end.min(end)))
        .filter(|(from, to)| from < to)
        .collect();
    spans.sort_unstable();
    let mut done = begin;
    let mut total = 0;
    for (from, to) in spans {
        total += (to - from.max(done)).max(0);
        done = done.max(to);
    }
    total
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn closed_history_storage_is_released_for_a_still_active_buff() {
        let mut timeline = Timeline::default();
        for i in 0..1000 {
            timeline.start(i, (i % 2) as i32 + 1);
        }
        assert!(timeline.intervals.capacity() >= 1000);
        timeline.clear_ended();
        assert_eq!(timeline.intervals(), &[Interval { begin: 999, end: i64::MAX, stack: 2 }]);
        assert!(timeline.intervals.capacity() <= 32);
    }
}
