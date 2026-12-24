//! The settings in `config.json` (index.js validateConfig).
use anyhow::{bail, ensure, Context, Result};
use serde_json::{json, Value};
use std::collections::HashSet;

/// `Number.isInteger(value) ? value : None`.
pub fn js_int(value: &Value) -> Option<i64> {
    if let Some(value) = value.as_i64() {
        return Some(value);
    }
    if let Some(value) = value.as_u64() {
        return i64::try_from(value).ok();
    }
    value
        .as_f64()
        .filter(|value| value.is_finite() && value.fract() == 0.0 && value.abs() < 9.0e15)
        .map(|value| value as i64)
}
#[derive(Clone, Debug, PartialEq)]
pub struct Effect {
    pub key: String,
    pub skill_id: u32,
    pub buff_id: u32,
    pub cooldown_id: u32,
}
#[derive(Clone, Debug)]
pub struct Config {
    pub raw: Value,
    pub enabled: bool,
    pub first: String,
    pub hide_auto_animation: bool,
    pub dungeon_only: bool,
    pub acknowledgement_ms: u64,
    pub retry_delay_ms: u64,
    pub fast_enabled: bool,
    pub fast_delay_ms: u64,
    pub cancel_after_buff: bool,
    pub cancel_type: i64,
    pub block_enabled: bool,
    pub block_delay_ms: u64,
    pub effects: Vec<Effect>,
}
impl Config {
    pub fn effect_for_skill(&self, id: Option<u32>) -> Option<&Effect> {
        let id = id?;
        self.effects.iter().find(|effect| effect.skill_id == id)
    }
    pub fn tracks(&self, id: u64) -> bool {
        self.effects
            .iter()
            .any(|effect| u64::from(effect.buff_id) == id || u64::from(effect.cooldown_id) == id)
    }
    /// The saved document: unknown keys are kept, command-changed keys updated.
    pub fn value(&self) -> Value {
        let mut value = self.raw.clone();
        let object = value.as_object_mut().expect("validated config object");
        object.insert("enabled".into(), json!(self.enabled));
        object.insert("hideAutoAnimation".into(), json!(self.hide_auto_animation));
        object.insert("dungeonOnly".into(), json!(self.dungeon_only));
        if let Some(fast) = object
            .get_mut("fastTransition")
            .and_then(Value::as_object_mut)
        {
            fast.insert("enabled".into(), json!(self.fast_enabled));
            fast.insert("cancelAfterBuff".into(), json!(self.cancel_after_buff));
        }
        value
    }
}
pub fn validate_config_value(data: Value) -> Result<()> {
    validate_config(data).map(|_| ())
}
pub fn validate_config(mut data: Value) -> Result<Config> {
    let invalid = || anyhow::anyhow!("Invalid Lotus Cycle config.");
    let object = data.as_object_mut().ok_or_else(invalid)?;
    let enabled = object.get("enabled").and_then(Value::as_bool).ok_or_else(invalid)?;
    let effects_raw = object
        .get("effects")
        .and_then(Value::as_array)
        .filter(|effects| effects.len() == 2)
        .ok_or_else(invalid)?
        .clone();
    let first = object.get("first").cloned().unwrap_or(Value::Null);
    ensure!(
        effects_raw.iter().all(Value::is_object)
            && effects_raw.iter().any(|effect| effect["key"] == first),
        "Invalid Lotus Cycle config."
    );
    let mut ids = HashSet::new();
    let mut keys = HashSet::new();
    let mut effects = vec![];
    for effect in &effects_raw {
        let key = effect["key"]
            .as_str()
            .filter(|key| !keys.contains(*key))
            .context("Invalid Lotus keys.")?
            .to_owned();
        keys.insert(key.clone());
        let mut values = [0u32; 3];
        for (slot, field) in ["skillId", "buffId", "cooldownId"].into_iter().enumerate() {
            let id = js_int(&effect[field])
                .filter(|id| *id > 0 && !ids.contains(id))
                .and_then(|id| u32::try_from(id).ok().map(|value| (id, value)))
                .context("Invalid/duplicate Lotus ID.")?;
            ids.insert(id.0);
            values[slot] = id.1;
        }
        effects.push(Effect {
            key,
            skill_id: values[0],
            buff_id: values[1],
            cooldown_id: values[2],
        });
    }
    let mut timings = [0u64; 2];
    for (slot, key) in ["acknowledgementMs", "retryDelayMs"].into_iter().enumerate() {
        timings[slot] = object
            .get(key)
            .and_then(js_int)
            .filter(|value| (500..=5000).contains(value))
            .with_context(|| format!("Invalid {key}."))? as u64;
    }
    object.remove("maxAttempts");
    for key in ["hideAutoAnimation", "dungeonOnly"] {
        if object.get(key).is_none_or(Value::is_null) {
            object.insert(key.into(), json!(key == "hideAutoAnimation"));
        }
    }
    let dungeon_only = object["dungeonOnly"]
        .as_bool()
        .context("Invalid dungeonOnly.")?;
    let hide_auto_animation = object["hideAutoAnimation"]
        .as_bool()
        .context("Invalid hideAutoAnimation.")?;
    if object.get("fastTransition").is_none_or(Value::is_null) {
        object.insert(
            "fastTransition".into(),
            json!({"enabled":true,"delayAfterBuffMs":0}),
        );
    }
    let fast = object
        .get_mut("fastTransition")
        .and_then(Value::as_object_mut)
        .context("Invalid fastTransition settings.")?;
    for (key, default) in [
        ("cancelAfterBuff", json!(true)),
        ("cancelType", json!(0)),
        ("blockCancel", json!({"enabled":true,"delayAfterBuffMs":100})),
    ] {
        if fast.get(key).is_none_or(Value::is_null) {
            fast.insert(key.into(), default);
        }
    }
    let block = &fast["blockCancel"];
    let block_enabled = block["enabled"].as_bool();
    let block_delay = js_int(&block["delayAfterBuffMs"]).filter(|value| (0..=400).contains(value));
    let (Some(block_enabled), Some(block_delay)) = (block_enabled, block_delay) else {
        bail!("Invalid blockCancel settings.");
    };
    let fast_enabled = fast.get("enabled").and_then(Value::as_bool);
    let fast_delay = fast
        .get("delayAfterBuffMs")
        .and_then(js_int)
        .filter(|value| (0..=400).contains(value));
    let cancel_after_buff = fast.get("cancelAfterBuff").and_then(Value::as_bool);
    let cancel_type = fast
        .get("cancelType")
        .and_then(js_int)
        .filter(|value| (0..=2147483647).contains(value));
    let (Some(fast_enabled), Some(fast_delay), Some(cancel_after_buff), Some(cancel_type)) =
        (fast_enabled, fast_delay, cancel_after_buff, cancel_type)
    else {
        bail!("Invalid fastTransition settings.");
    };
    let first = first.as_str().unwrap_or_default().to_owned();
    Ok(Config {
        raw: data,
        enabled,
        first,
        hide_auto_animation,
        dungeon_only,
        acknowledgement_ms: timings[0],
        retry_delay_ms: timings[1],
        fast_enabled,
        fast_delay_ms: fast_delay as u64,
        cancel_after_buff,
        cancel_type,
        block_enabled,
        block_delay_ms: block_delay as u64,
        effects,
    })
}
