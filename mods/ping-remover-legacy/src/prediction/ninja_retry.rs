//! Source-derived Ninja retry profiles and timing policy. The live retry
//! actor owns cancellation and is installed with the emulation pipeline.
use serde::Deserialize;
use serde_json::{json, Value};
use std::{collections::BTreeMap, sync::OnceLock};
#[derive(Clone, Debug, Deserialize)]
pub struct Profile {
    #[serde(rename = "PST")]
    pub pst: f64,
    #[serde(default, rename = "noRetry")]
    pub no_retry: bool,
    #[serde(default, rename = "fixedRetry")]
    pub fixed_retry: Option<u32>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    None,
    Fixed,
    Confirmation,
}
#[derive(Clone, Copy, Debug)]
pub struct Policy {
    pub mode: Mode,
    pub maximum: Option<u32>,
    pub late_window: Option<f64>,
}
static PROFILES: OnceLock<BTreeMap<String, Profile>> = OnceLock::new();
pub fn profiles() -> &'static BTreeMap<String, Profile> {
    PROFILES.get_or_init(|| {
        serde_json::from_str(include_str!("../../assets/ninja-retry-profiles.json"))
            .expect("Compiled Ninja profiles")
    })
}
pub fn enabled(skill: u32, job: u32, alive: bool, supported: bool, closed: bool) -> bool {
    !closed
        && job == 11
        && alive
        && ![1, 7, 15, 19, 22].contains(&(skill / 10000))
        && supported
}
pub fn policy(skill: u32, active: bool, kind: &str, length: f64) -> Option<Policy> {
    if !active {
        return None;
    }
    let profile = profiles().get(&skill.to_string())?;
    if profile.no_retry {
        return Some(Policy {
            mode: Mode::None,
            maximum: None,
            late_window: None,
        });
    }
    if !["normal", "connect"].contains(&kind) || length <= 0. {
        return None;
    }
    Some(Policy {
        mode: if profile.fixed_retry.is_some() {
            Mode::Fixed
        } else {
            Mode::Confirmation
        },
        maximum: profile.fixed_retry,
        late_window: if [13, 14, 17].contains(&(skill / 10000)) {
            Some((profile.pst - 50.).max(0.))
        } else {
            None
        },
    })
}
pub fn latency(ping: f64, jitter: f64) -> f64 {
    let value = |value: f64| if value.is_nan() { 0. } else { value.max(0.) };
    value(ping) + value(jitter)
}
pub fn third_quartile(samples: Option<&[f64]>, ping: f64, jitter: f64) -> f64 {
    let Some(samples) = samples else {
        return latency(ping, jitter);
    };
    let mut samples: Vec<_> = samples
        .iter()
        .copied()
        .filter(|value| value.is_finite() && *value >= 0.)
        .collect();
    samples.sort_by(f64::total_cmp);
    if samples.is_empty() {
        latency(ping, jitter)
    } else {
        samples[((samples.len() - 1) as f64 * 0.75).floor() as usize]
    }
}
pub fn late_deadline(
    started: f64,
    policy: Policy,
    speed: f64,
    source: Option<(u32, Option<f64>, f64)>,
    quartile: f64,
) -> f64 {
    let Some(window) = policy.late_window else {
        return f64::INFINITY;
    };
    let mut origin = started;
    if let Some((skill, Some(confirmed), source_speed)) = source {
        if source_speed > 0. {
            if let Some(profile) = profiles()
                .get(&skill.to_string())
                .filter(|profile| profile.pst != 0.)
            {
                origin = origin.max(confirmed + profile.pst / source_speed - quartile);
            }
        }
    }
    origin + window / speed
}

#[derive(Clone, Copy, Debug)]
pub struct Source {
    pub skill: u32,
    pub local_time: f64,
    pub confirmed_at: Option<f64>,
    pub speed: f64,
}
#[derive(Clone, Debug)]
pub struct Cast {
    pub policy: Policy,
    pub name: String,
    pub event: Value,
    pub skill: u32,
    pub source: Option<Source>,
    pub previous_server: Option<u32>,
    pub started: u64,
    pub deadline: f64,
    pub retries: u32,
    pub local_id: Option<u32>,
    pub speed: f64,
}
pub struct View<'a> {
    pub now: u64,
    pub active: bool,
    pub can_cast: bool,
    pub in_action: bool,
    pub special: bool,
    pub local_id: Option<u32>,
    pub local_skill: u32,
    pub local_time: f64,
    pub speed: f64,
    pub server_id: Option<u32>,
    pub server_skill: u32,
    pub server_time: f64,
    pub server_speed: f64,
    pub ping: f64,
    pub jitter: f64,
    pub samples: Option<&'a [f64]>,
    pub cooldown: Option<(f64, f64)>,
}
#[derive(Clone, Debug, Default)]
pub struct Stats {
    pub no_retry: u64,
    pub tracked: u64,
    pub retries: u64,
    pub confirmed: u64,
    pub cutoff: u64,
}
impl Stats {
    pub fn value(&self) -> Value {
        json!({"noRetry":self.no_retry,"tracked":self.tracked,"retries":self.retries,"confirmed":self.confirmed,"cutoff":self.cutoff})
    }
}
pub struct Actor {
    pub current: Option<Cast>,
    pub stats: Stats,
    sent: Vec<u64>,
    closed: bool,
}
pub enum Tick {
    Idle,
    Wait,
    Send { packet: String, events: Vec<Value> },
}
impl Default for Actor {
    fn default() -> Self {
        Self {
            current: None,
            stats: Stats::default(),
            sent: vec![],
            closed: false,
        }
    }
}
impl Actor {
    pub fn reset(&mut self) {
        self.current = None;
    }
    pub fn session_reset(&mut self) {
        self.reset();
        self.sent.clear();
    }
    pub fn close(&mut self) {
        self.closed = true;
        self.session_reset();
    }
    pub fn capture(
        name: &str,
        event: &Value,
        skill: u32,
        policy: Option<Policy>,
        result: Option<i32>,
        cancel: bool,
        charge: bool,
        view: &View,
    ) -> Option<Cast> {
        let policy = policy?;
        if !view.active
            || name != "C_START_SKILL"
            || result.is_some_and(|result| result < -2)
            || cancel
            || charge
        {
            return None;
        }
        if policy.mode != Mode::None && view.in_action && view.local_skill == skill {
            return None;
        }
        let source = if view.in_action {
            Some(Source {
                skill: view.local_skill,
                local_time: view.local_time,
                confirmed_at: if view.server_skill == view.local_skill
                    && view.server_time >= view.local_time
                {
                    Some(view.server_time)
                } else {
                    None
                },
                speed: if view.server_skill == view.local_skill
                    && view.server_time >= view.local_time
                {
                    view.server_speed
                } else {
                    f64::NAN
                },
            })
        } else {
            None
        };
        Some(Cast {
            policy,
            name: name.into(),
            event: event.clone(),
            skill,
            source,
            previous_server: view.server_id,
            started: view.now,
            deadline: view.now as f64 + (latency(view.ping, view.jitter) + 540.) * 4.,
            retries: 0,
            local_id: None,
            speed: f64::NAN,
        })
    }
    pub fn start(&mut self, cast: Option<Cast>, view: &View) -> bool {
        let Some(mut cast) = cast.filter(|_| view.active && !self.closed) else {
            return false;
        };
        self.reset();
        if cast.policy.mode == Mode::None {
            self.stats.no_retry += 1;
            return true;
        }
        if view.local_skill != cast.skill || !view.in_action {
            return false;
        }
        cast.local_id = view.local_id;
        cast.speed = view.speed;
        if !(cast.speed > 0.) {
            return false;
        }
        self.current = Some(cast);
        self.stats.tracked += 1;
        true
    }
    fn owns(cast: &Cast, view: &View) -> bool {
        view.in_action && !view.special && view.local_id == cast.local_id
    }
    fn late(cast: &Cast, view: &View) -> f64 {
        late_deadline(
            cast.started as f64,
            cast.policy,
            cast.speed,
            cast.source
                .map(|source| (source.skill, source.confirmed_at, source.speed)),
            third_quartile(view.samples, view.ping, view.jitter),
        )
    }
    pub fn observe_send(&mut self, now: u64) {
        self.sent.retain(|time| now.saturating_sub(*time) <= 50);
        self.sent.push(now);
    }
    pub fn tick(&mut self, view: &View, result: Option<i32>) -> Tick {
        let Some(cast) = self.current.as_ref() else {
            return Tick::Idle;
        };
        if self.closed || !view.active || !Self::owns(cast, view) || !view.can_cast {
            self.reset();
            return Tick::Idle;
        }
        if view.now as f64 >= cast.deadline
            || view.now as f64 >= Self::late(cast, view)
            || cast
                .policy
                .maximum
                .is_some_and(|maximum| cast.retries >= maximum)
        {
            self.stats.cutoff += 1;
            self.reset();
            return Tick::Idle;
        }
        if view
            .cooldown
            .is_some_and(|(time, cooldown)| time >= cast.started as f64 && cooldown > 0.)
        {
            self.stats.confirmed += 1;
            self.reset();
            return Tick::Idle;
        }
        if result.is_some_and(|result| result < -2 && result != -12) {
            self.reset();
            return Tick::Idle;
        }
        self.sent
            .retain(|time| view.now.saturating_sub(*time) <= 50);
        let cast = self.current.as_mut().unwrap();
        let grant = cast.event["continue"] == true;
        let count = if grant { 2 } else { 1 };
        if self.sent.len() + count > 4 {
            return Tick::Wait;
        }
        let mut events = vec![];
        if grant {
            let mut first = cast.event.clone();
            first["continue"] = json!(false);
            events.push(first);
            let mut next = cast.event.clone();
            next["skill"]["id"] = json!(cast.skill);
            next["moving"] = json!(false);
            next["continue"] = json!(true);
            events.push(next);
        } else {
            events.push(cast.event.clone());
        }
        cast.retries += 1;
        self.stats.retries += 1;
        Tick::Send {
            packet: cast.name.clone(),
            events,
        }
    }
    pub fn server_stage(&mut self, now: u64, skill: u32, id: u32, stage: u32, speed: f64) {
        let Some(cast) = self.current.as_mut() else {
            return;
        };
        if stage != 0 {
            return;
        }
        if let Some(source) = cast.source.as_mut() {
            if source.confirmed_at.is_none() && source.skill == skill && speed > 0. {
                source.confirmed_at = Some(now as f64);
                source.speed = speed;
            }
        }
        let avalanche = [80251, 80252].contains(&cast.skill) && [80251, 80252].contains(&skill);
        if Some(id) != cast.previous_server && (skill == cast.skill || avalanche) {
            self.stats.confirmed += 1;
            self.reset();
        }
    }
    pub fn local_stage(&mut self, id: u32) {
        if self
            .current
            .as_ref()
            .is_some_and(|cast| cast.local_id != Some(id))
        {
            self.reset();
        }
    }
    pub fn local_end(&mut self, id: u32) {
        if self
            .current
            .as_ref()
            .is_some_and(|cast| cast.local_id == Some(id))
        {
            self.reset();
        }
    }
    pub fn suppress_failure(&self, skill: u32, view: &View) -> bool {
        self.current.as_ref().is_some_and(|cast| {
            view.active
                && Self::owns(cast, view)
                && cast.event["skill"]["id"].as_u64() == Some(u64::from(skill))
                && (view.now as f64) < cast.deadline.min(Self::late(cast, view))
        })
    }
    pub fn real_input(&mut self, skill: u32) {
        if [2, 10].contains(&(skill / 10000)) {
            self.reset();
        }
    }
}
