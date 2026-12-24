use super::{
    notify,
    state::{id, n, State},
};
use anyhow::{ensure, Context, Result};
use serde_json::Value;
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
};
#[derive(Clone, Copy, Debug)]
pub enum Condition {
    Added,
    Removed,
    Refreshed,
    Expiring,
    Missing,
    MissingCombat,
    ExpiringCombat,
    ExpiringEnrage,
    Ready,
    ReadyCombat,
    ReadyEnrage,
    Reset,
}
#[derive(Clone, Copy, Debug)]
pub enum Target {
    SelfPlayer,
    Boss,
    Party,
    PartySelf,
    Cooldown,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Match {
    Integer(i128),
    Number(f64),
}
pub struct Event {
    pub condition: Condition,
    pub target: Target,
    pub ids: Vec<u32>,
    pub items: Vec<u32>,
    pub message: String,
    pub times: Vec<i128>,
    pub number_times: Vec<f64>,
    pub timeout: f64,
    pub stacks: f64,
    pub last: Arc<Mutex<HashMap<u64, Match>>>,
}
pub fn list(value: Option<&Value>) -> Vec<Value> {
    match value {
        None => vec![],
        Some(Value::Array(values)) => values.clone(),
        Some(value) => vec![value.clone()],
    }
}
fn ids(value: Option<&Value>) -> Vec<u32> {
    list(value).iter().map(|value| id(value) as u32).collect()
}
fn fallback<'a>(data: &'a Value, key: &str, default: &'a Value) -> &'a Value {
    data.get(key)
        .filter(|value| toolbox_plugin::settings::truthy(value))
        .unwrap_or(default)
}
fn bigint(value: &Value) -> Result<i128> {
    Ok(match value {
        Value::Number(number) => {
            let value = number.as_f64().context("Invalid BigInt number")?;
            ensure!(
                value.is_finite() && value.fract() == 0.,
                "BigInt requires an integer"
            );
            value as i128
        }
        Value::Bool(value) => i128::from(*value),
        Value::String(text) => toolbox_plugin::js_number::bigint(text)?
            .decimal
            .parse()
            .context("Notification BigInt exceeds the supported time range")?,
        _ => anyhow::bail!("Notification BigInt requires an integer, boolean or integer string"),
    })
}
fn abnormal_default<'a>(data: &'a Value, key: &str, default: &'a Value) -> &'a Value {
    data.get(key)
        .filter(|value| !value.is_number() || value.as_f64() != Some(0.))
        .unwrap_or(default)
}
impl Event {
    pub fn compile(data: &Value) -> Result<Self> {
        let kind = data["type"]
            .as_str()
            .context("Notification event needs a type")?
            .to_lowercase();
        let abnormal = toolbox_plugin::settings::truthy(&data["abnormalities"]);
        let reset = !abnormal && kind == "reset";
        let condition = match (kind.as_str(), abnormal) {
            ("added", true) => Condition::Added,
            ("removed", true) => Condition::Removed,
            ("refreshed" | "addedorrefreshed", true) => Condition::Refreshed,
            ("expiring", _) => Condition::Expiring,
            ("missing", true) => Condition::Missing,
            ("missingduringcombat", true) => Condition::MissingCombat,
            ("expiringduringcombat", false) => Condition::ExpiringCombat,
            ("expiringduringenrage", false) => Condition::ExpiringEnrage,
            ("ready", false) => Condition::Ready,
            ("readyduringcombat", false) => Condition::ReadyCombat,
            ("readyduringenrage", false) => Condition::ReadyEnrage,
            ("reset", false) => Condition::Reset,
            _ => anyhow::bail!("Unknown notification condition {kind}"),
        };
        let target = if abnormal {
            match data["target"]
                .as_str()
                .context("Abnormality event needs a target")?
                .to_lowercase()
                .as_str()
            {
                "self" => Target::SelfPlayer,
                "myboss" => Target::Boss,
                "party" => Target::Party,
                "partyincludingself" => Target::PartySelf,
                other => anyhow::bail!("Unknown abnormality target {other}"),
            }
        } else {
            ensure!(
                reset
                    || toolbox_plugin::settings::truthy(&data["skills"])
                    || toolbox_plugin::settings::truthy(&data["items"]),
                "Notification event needs abnormalities, skills or items"
            );
            Target::Cooldown
        };
        let time_default = Value::from(6);
        let time_data = if abnormal {
            abnormal_default(data, "time_remaining", &time_default)
        } else {
            fallback(data, "time_remaining", &time_default)
        };
        let times = if abnormal {
            list(Some(time_data))
                .iter()
                .map(bigint)
                .collect::<Result<_>>()?
        } else {
            vec![]
        };
        let number_times = if abnormal {
            vec![]
        } else {
            list(Some(time_data))
                .iter()
                .filter_map(Value::as_f64)
                .collect()
        };
        let timeout = if abnormal {
            bigint(abnormal_default(data, "rewarn_timeout", &Value::from(5)))? as f64
        } else {
            n(fallback(data, "rewarn_timeout", &Value::from(5)))
        };
        ensure!(
            timeout.is_finite() && (!abnormal || timeout.fract() == 0.),
            "Invalid notification rewarn timeout"
        );
        Ok(Self {
            condition,
            target,
            ids: ids(data.get(if abnormal { "abnormalities" } else { "skills" })),
            items: ids(data.get("items")),
            message: data["message"]
                .as_str()
                .context("Notification message must be text")?
                .into(),
            times,
            number_times,
            timeout,
            stacks: n(fallback(data, "required_stacks", &Value::from(1))),
            last: Arc::new(Mutex::new(HashMap::new())),
        })
    }
    pub fn targets(&self, state: &mut State) -> Vec<u64> {
        match self.target {
            Target::SelfPlayer => vec![state.me],
            Target::Boss => {
                let me = state.me;
                vec![state.entity(me).target.unwrap_or(0)]
            }
            Target::Party => state
                .party
                .values()
                .copied()
                .filter(|id| *id != 0 && *id != state.me)
                .collect(),
            Target::PartySelf => state
                .party
                .values()
                .copied()
                .filter(|id| *id != 0)
                .collect(),
            Target::Cooldown => (0..self.ids.len() + self.items.len())
                .map(|i| i as u64)
                .collect(),
        }
    }
    pub fn check(&self, state: &mut State, target: u64, now: u64) -> Option<(String, u64, Match)> {
        if matches!(self.condition, Condition::Reset) {
            return None;
        }
        let me = state.me;
        let combat = state.entity(me).combat;
        let boss = state.entity(me).target.unwrap_or(0);
        let enrage = state.entity(boss).enraged;
        if matches!(self.target, Target::Cooldown) {
            let info = if (target as usize) < self.ids.len() {
                state.skill(self.ids[target as usize]).clone()
            } else {
                state
                    .item(self.items[target as usize - self.ids.len()])
                    .clone()
            };
            let key = u64::from(info.item.or(info.skill).unwrap_or(0));
            let last = match self.last.lock().unwrap().get(&key) {
                Some(Match::Number(value)) => *value,
                _ => 0.,
            };
            let expires = info.expires.unwrap_or(0.);
            let remaining = ((expires - now as f64) / 1000. + 0.5).floor();
            let matched = match self.condition {
                Condition::Expiring | Condition::ExpiringCombat | Condition::ExpiringEnrage => {
                    if (!matches!(self.condition, Condition::Expiring) && !combat)
                        || !remaining.is_finite()
                        || !self.number_times.contains(&remaining)
                        || info.expires.is_none() && matches!(self.condition, Condition::Expiring)
                    {
                        return None;
                    }
                    expires - remaining
                }
                Condition::Ready | Condition::ReadyCombat | Condition::ReadyEnrage => {
                    if matches!(
                        self.condition,
                        Condition::ReadyCombat | Condition::ReadyEnrage
                    ) && !combat
                        || matches!(self.condition, Condition::ReadyEnrage) && !enrage
                        || now as f64 <= expires
                        || now as f64 <= last + self.timeout * 1000.
                    {
                        return None;
                    }
                    now as f64
                }
                _ => return None,
            };
            if !matched.is_finite() || matched == 0. || matched == last {
                return None;
            }
            return Some((
                notify::cooldown(&self.message, &info, now),
                key,
                Match::Number(matched),
            ));
        }
        let entity = state.entity(target).clone();
        if entity.dead {
            return None;
        }
        let last = match self.last.lock().unwrap().get(&target) {
            Some(Match::Integer(value)) => *value,
            _ => 0,
        };
        let missing = matches!(
            self.condition,
            Condition::Missing | Condition::MissingCombat
        );
        let mut all = true;
        let mut chosen = None;
        for id in &self.ids {
            let info = state.abnormal(target, *id).clone();
            let value = match self.condition {
                Condition::Added => info.added.unwrap_or(0),
                Condition::Removed => info.removed.unwrap_or(0),
                Condition::Refreshed => {
                    if f64::from(info.stacks.unwrap_or(0)) > self.stacks {
                        info.refreshed.or(info.added).unwrap_or(0)
                    } else {
                        0
                    }
                }
                Condition::Expiring => {
                    let seconds = notify::seconds(info.expires.unwrap_or(0), now);
                    if self.times.contains(&seconds) {
                        info.refreshed.or(info.added).unwrap_or(0) + seconds
                    } else {
                        0
                    }
                }
                Condition::Missing | Condition::MissingCombat => {
                    if info.added.is_some_and(|v| v != 0)
                        || info.refreshed.is_some_and(|v| v != 0)
                        || matches!(self.condition, Condition::MissingCombat) && !combat
                        || now as f64 <= last as f64 + self.timeout * 1000.
                    {
                        0
                    } else {
                        i128::from(now)
                    }
                }
                _ => 0,
            };
            if value != 0 && value != last {
                chosen = Some((info, value));
            } else {
                all = false;
            }
        }
        if missing && !all {
            return None;
        }
        let (info, value) = chosen?;
        Some((
            notify::abnormal(&self.message, &entity, &info, now),
            target,
            Match::Integer(value),
        ))
    }
}
