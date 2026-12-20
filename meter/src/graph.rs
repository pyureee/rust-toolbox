//! RealtimeChartViewModel and DpsSource sampling, with an injected wall clock.
use std::sync::Arc;
use crate::{
    aggregate::Summary,
    entity::PlayerKey,
    preferences::{GraphMode, GraphOptions},
    presentation,
};
use serde::Serialize;
use std::collections::{BTreeMap, VecDeque};
#[derive(Clone, Debug, Serialize)]
pub struct Point {
    pub x: f64,
    pub y: f64,
}
#[derive(Clone, Debug, Serialize)]
pub struct Series {
    pub key: PlayerKey,
    pub name: String,
    pub class: u8,
    pub own: bool,
    pub points: VecDeque<Point>,
}
#[derive(Clone, Debug, Serialize)]
pub struct EnrageSection {
    pub begin: f64,
    pub end: f64,
}
#[derive(Default)]
pub struct Source {
    previous: i128,
    sum: f64,
    interval: i64,
    values: VecDeque<(f64, i64)>,
    pub dps: f64,
}
impl Source {
    pub fn new(seconds: u32) -> Self {
        Self {
            interval: i64::from(seconds) * 10_000_000,
            ..Default::default()
        }
    }
    pub fn average(&self) -> f64 {
        if self.values.is_empty() {
            self.sum
        } else {
            self.sum * 10_000_000. / self.interval as f64
        }
    }
    pub fn update(&mut self, amount: i128, interval: i64, now: i64, options: &GraphOptions) {
        match options.mode {
            GraphMode::CMA => {
                let damage = (amount - self.previous) as f64;
                self.sum += damage;
                self.values.push_back((damage, now));
                self.previous = amount;
                if self.values.len() >= options.cma_seconds as usize {
                    while self
                        .values
                        .front()
                        .is_some_and(|(_, time)| *time < now - self.interval)
                    {
                        let (value, _) = self.values.pop_front().unwrap();
                        self.sum -= value;
                    }
                }
            }
            GraphMode::DPS => self.dps = presentation::per_second(amount, interval) as f64,
        }
    }
}
pub struct Chart {
    /// For rendering transitions only; never changes combat sample times or DPS values.
    pub last_sample_at: Option<std::time::Instant>,
    time: i64,
    target: Option<u64>,
    samples: usize,
    values: usize,
    only_me: bool,
    enraged: bool,
    sources: BTreeMap<PlayerKey, Source>,
    pub series: Arc<Vec<Series>>,
    pub enrage: Arc<Vec<EnrageSection>>,
}
impl Default for Chart {
    fn default() -> Self {
        Self {
            last_sample_at: None,
            time: -1,
            target: None,
            samples: 0,
            values: 0,
            only_me: false,
            enraged: false,
            sources: BTreeMap::new(),
            series: Arc::default(),
            enrage: Arc::default(),
        }
    }
}
impl Chart {
    pub fn visible(&self) -> bool {
        !self.series.is_empty() && self.samples != 0
    }
    pub fn reset(&mut self) -> bool {
        // The meter polls while the graph is disabled. A pristine chart
        // already owns empty shared buffers; do not reallocate them per poll.
        if self.time == -1 && self.samples == 0 && self.target.is_none()
            && self.sources.is_empty() && self.series.is_empty() && self.enrage.is_empty()
            && self.last_sample_at.is_none() && self.values == 0 && !self.only_me && !self.enraged
        {
            return false;
        }
        *self = Self::default();
        true
    }
    pub fn update(
        &mut self,
        summary: &Summary,
        target: Option<u64>,
        own: Option<PlayerKey>,
        enraged: bool,
        now: i64,
        options: &GraphOptions,
    ) -> bool {
        if self.time == summary.interval() {
            return false;
        }
        self.samples += 1;
        if summary.players.is_empty()
            || summary.interval() < self.time
            || target.is_none()
            || target != self.target
        {
            self.reset();
        }
        let maximum = if options.displayed_interval == 0 {
            usize::MAX
        } else {
            options.displayed_interval
        };
        self.values = (self.values + 1).min(maximum);
        self.target = target;
        if !self.only_me && summary.players.len() > 35 {
            self.only_me = true;
            Arc::make_mut(&mut self.series).retain(|series| Some(series.key) == own);
            self.sources.retain(|key, _| Some(*key) == own);
        }
        if enraged {
            if !self.enraged || self.enrage.is_empty() {
                Arc::make_mut(&mut self.enrage).push(EnrageSection {
                    begin: self.time as f64 / 10_000_000.,
                    end: self.time as f64 / 10_000_000.,
                });
            } else {
                Arc::make_mut(&mut self.enrage).last_mut().unwrap().end = self.time as f64 / 10_000_000.;
            }
        }
        self.enraged = enraged;
        for player in &summary.players {
            if self.only_me && Some(player.key) != own {
                continue;
            }
            let source = self
                .sources
                .entry(player.key)
                .or_insert_with(|| Source::new(options.cma_seconds));
            source.update(player.damage.amount, summary.interval(), now, options);
            let value = match options.mode {
                GraphMode::CMA => source.average(),
                GraphMode::DPS => source.dps,
            };
            let point = Point {
                x: self.time as f64 / 10_000_000.,
                y: value,
            };
            if let Some(series) = Arc::make_mut(&mut self.series).iter_mut()
                .find(|series| series.name == player.name)
            {
                series.points.push_back(point);
                while series.points.len() >= self.values {
                    series.points.pop_front();
                }
            } else {
                Arc::make_mut(&mut self.series).push(Series {
                    key: player.key,
                    name: player.name.clone(),
                    class: player.class,
                    own: Some(player.key) == own,
                    points: VecDeque::from([point]),
                });
            }
        }
        self.time = summary.interval();
        self.last_sample_at = Some(std::time::Instant::now());
        true
    }
}
