//! Quick Attack's explicit resolver and projectile compensation. Retry/local
//! ownership is installed with the emulation actor; these are not a JS VM.
use super::skills::{metadata::Tables, resolve::Plan};
use serde_json::{json, Value};
use std::collections::BTreeMap;
pub fn supported(skill: u32) -> bool {
    skill / 10000 == 19 && [0, 30].contains(&(skill % 100))
        || [220110, 220120, 220130, 220140, 220150, 220160].contains(&skill)
}
pub fn resolve(
    tables: &Tables,
    enabled: bool,
    in_action: bool,
    special: bool,
    previous: u32,
    requested: u32,
    harmony: bool,
    resolved_supported: impl Fn(u32) -> bool,
) -> Option<Plan> {
    if !enabled
        || !supported(requested)
        || special
        || !in_action
        || previous == 0
        || tables.info(previous).is_none()
    {
        return None;
    }
    if previous / 10000 == requested / 10000 {
        return Some(
            Plan::new(requested)
                .flag("failed", true)
                .flag("ninjaQA", true),
        );
    }
    let resolved = if requested / 10000 == 19 {
        requested - requested % 100 + 30
    } else {
        match (previous / 10000 == 19, harmony) {
            (true, true) => 220160,
            (true, false) => 220130,
            (false, true) => 220150,
            (false, false) => 220120,
        }
    };
    if tables.info(resolved).is_none() || !resolved_supported(resolved) {
        return None;
    }
    Some(
        Plan::new(resolved)
            .flag("chain", true)
            .kind(4)
            .time(0.)
            .flag("ninjaQA", true),
    )
}
pub fn animation_length(enabled: bool, skill: u32, stage: u32, duration: f64, speed: f64) -> f64 {
    if !enabled || !supported(skill) || duration < 0. {
        duration
    } else {
        duration
            + if skill / 10000 == 19 && stage == 0 {
                1. / speed
            } else {
                0.
            }
    }
}
pub fn direct(skill: u32, chain: bool, by_grant: bool) -> bool {
    chain && !by_grant && [220150, 220160].contains(&skill)
}
pub fn projectile(
    skill: u32,
    ping: f64,
    speed: Option<f64>,
    projectile_speed: Option<f64>,
) -> (Option<f64>, Option<f64>) {
    let travel = if skill == 220199 { 605. } else { 600. };
    let ping = if ping.is_nan() { 0. } else { ping.max(0.) };
    let speed = speed.map(|speed| {
        if speed > 0. {
            speed * ((1. + ping / travel) * 1.25)
        } else {
            speed
        }
    });
    let projectile_speed = projectile_speed.map(|speed| {
        if speed > 0. {
            speed * ((1. + ping * speed / travel) * 1.25)
        } else {
            speed
        }
    });
    (speed, projectile_speed)
}

#[derive(Clone, Debug)]
pub struct Cast {
    pub key: u64,
    pub skill: u32,
    pub packet: String,
    pub event: Value,
    pub started: u64,
    pub previous_server: Option<u32>,
    pub retries: u32,
    pub deadline: f64,
    pub direct: bool,
    pub confirmed: bool,
    pub local_id: Option<u32>,
    pub origin: Option<Value>,
}
pub struct View {
    pub now: u64,
    pub enabled: bool,
    pub can_cast: bool,
    pub special: bool,
    pub in_action: bool,
    pub local_id: Option<u32>,
    pub location: Option<Value>,
    pub server_id: Option<u32>,
    pub ping: f64,
    pub jitter: f64,
    pub cooldown: Option<(f64, f64)>,
}
pub enum Tick {
    Idle,
    Wait(u64),
    Send {
        packet: String,
        events: Vec<Value>,
        delay: u64,
    },
    Stop(Cast),
}
#[derive(Default)]
pub struct Actor {
    pub current: Option<Cast>,
    pub confirmed_start: Option<(u32, Option<Value>)>,
    sent: Vec<u64>,
    arrows: BTreeMap<u32, f64>,
    next: u64,
    closed: bool,
}
impl Actor {
    pub fn reset(&mut self) {
        self.current = None;
    }
    pub fn session_reset(&mut self) {
        self.reset();
        self.confirmed_start = None;
        self.sent.clear();
        self.arrows.clear();
    }
    pub fn close(&mut self) {
        self.closed = true;
        self.session_reset();
    }
    fn owns(cast: &Cast, view: &View) -> bool {
        cast.local_id.is_some() && cast.local_id == view.local_id
    }
    fn valid(&self, cast: &Cast, view: &View) -> bool {
        !self.closed
            && view.enabled
            && view.can_cast
            && !view.special
            && Self::owns(cast, view)
            && view.in_action
    }
    pub fn prepare(
        &mut self,
        packet: &str,
        event: &Value,
        plan: &Plan,
        result: Option<i32>,
        view: &View,
    ) -> Option<u64> {
        let skill = plan.skill?;
        if self.closed
            || !view.enabled
            || !supported(skill)
            || packet != "C_START_SKILL"
            || result.is_some_and(|value| value < -2)
            || plan.has("cancel")
            || plan.has("charge")
        {
            return None;
        }
        self.reset();
        self.next = self
            .next
            .checked_add(1)
            .expect("Ninja QA ownership exhausted");
        self.current = Some(Cast {
            key: self.next,
            skill,
            packet: packet.into(),
            event: event.clone(),
            started: view.now,
            previous_server: view.server_id,
            retries: 0,
            deadline: view.now as f64
                + (super::ninja_retry::latency(view.ping, view.jitter) + 540.) * 4.,
            direct: direct(skill, plan.has("chain"), event["continue"] == true),
            confirmed: false,
            local_id: None,
            origin: None,
        });
        Some(self.next)
    }
    fn continuation(cast: &Cast) -> Value {
        let mut event = cast.event.clone();
        event["skill"]["id"] = json!(cast.skill);
        event["moving"] = json!(false);
        event["continue"] = json!(true);
        event
    }
    pub fn direct(&mut self, key: u64, now: u64) -> Option<(String, Value)> {
        let cast = self
            .current
            .as_ref()
            .filter(|cast| cast.key == key && cast.direct)?;
        self.arrows.insert(cast.skill, cast.deadline);
        self.sent.push(now);
        Some((cast.packet.clone(), Self::continuation(cast)))
    }
    pub fn start(&mut self, key: u64, view: &View) -> bool {
        let Some(cast) = self.current.as_mut().filter(|cast| cast.key == key) else {
            return false;
        };
        cast.local_id = view.local_id;
        cast.origin = view
            .location
            .clone()
            .or_else(|| cast.event.get("loc").cloned());
        self.sent.push(view.now);
        true
    }
    pub fn before_input(&self, skill: u32, by_grant: bool, view: &View) -> bool {
        self.current.as_ref().is_some_and(|cast| {
            cast.direct
                && view.enabled
                && by_grant
                && skill == cast.skill
                && Self::owns(cast, view)
                && view.in_action
        })
    }
    pub fn tick(&mut self, view: &View) -> Tick {
        let Some(cast) = self.current.as_ref() else {
            return Tick::Idle;
        };
        if cast.confirmed {
            return Tick::Idle;
        }
        if !self.valid(cast, view) {
            self.reset();
            return Tick::Idle;
        }
        if view.now as f64 >= cast.deadline {
            let cast = self.current.take().unwrap();
            return Tick::Stop(cast);
        }
        if view
            .cooldown
            .is_some_and(|(time, cooldown)| time >= cast.started as f64 && cooldown > 0.)
        {
            self.current.as_mut().unwrap().confirmed = true;
            return Tick::Idle;
        }
        let maximum = cast.skill / 10000 == 19 && cast.retries >= 5;
        let delay = if maximum {
            (cast.deadline - view.now as f64).min(50.).max(0.) as u64
        } else {
            10
        };
        self.sent
            .retain(|time| view.now.saturating_sub(*time) <= 50);
        let count = if cast.direct { 2 } else { 1 };
        if maximum || self.sent.len() + count > 4 {
            return Tick::Wait(delay);
        }
        let cast = self.current.as_mut().unwrap();
        let mut event = cast.event.clone();
        if cast.direct {
            event["continue"] = json!(false);
        }
        let mut events = vec![event];
        self.sent.push(view.now);
        if cast.direct {
            self.arrows.insert(cast.skill, cast.deadline);
            events.push(Self::continuation(cast));
            self.sent.push(view.now);
        }
        cast.retries += 1;
        Tick::Send {
            packet: cast.packet.clone(),
            events,
            delay,
        }
    }
    /// Returns the previous prediction when the server selected a different variant.
    pub fn server_stage(
        &mut self,
        skill: u32,
        id: u32,
        stage: u32,
        loc: &Value,
        view: &View,
    ) -> Option<Cast> {
        if stage != 0 {
            return None;
        }
        let matches = self.current.as_ref().is_some_and(|cast| {
            Some(id) != cast.previous_server && skill / 10000 == cast.skill / 10000
        });
        self.confirmed_start = Some((
            skill,
            if matches {
                let cast = self.current.as_ref().unwrap();
                cast.origin
                    .clone()
                    .or_else(|| cast.event.get("loc").cloned())
            } else {
                Some(loc.clone())
            },
        ));
        if !matches {
            return None;
        }
        let cast = self.current.as_mut().unwrap();
        cast.confirmed = true;
        if skill != cast.skill && Self::owns(cast, view) && view.in_action {
            self.current.take()
        } else {
            None
        }
    }
    pub fn local_stage(&mut self, id: u32) {
        if self
            .current
            .as_ref()
            .is_some_and(|cast| cast.local_id.is_some() && cast.local_id != Some(id))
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
    pub fn suppress_arrow(&self, skill: u32, view: &View) -> bool {
        view.enabled && view.now as f64 <= self.arrows.get(&skill).copied().unwrap_or(0.)
    }
    pub fn suppress_failure(&self, skill: u32, view: &View) -> bool {
        self.current.as_ref().is_some_and(|cast| {
            !cast.confirmed
                && self.valid(cast, view)
                && skill / 10000 == cast.skill / 10000
                && (view.now as f64) < cast.deadline
        })
    }
    pub fn cancel(&mut self, skill: u32) {
        if self
            .current
            .as_ref()
            .is_some_and(|cast| skill / 10000 == cast.skill / 10000)
        {
            self.reset();
        }
    }
    pub fn projectile_origin(&self, enabled: bool) -> Option<Value> {
        self.confirmed_start
            .as_ref()
            .filter(|(skill, _)| enabled && skill / 10000 == 22)
            .and_then(|(_, location)| location.clone())
    }
}
