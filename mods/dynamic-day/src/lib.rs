//! Dynamic Day: native clock/timezone selection, aero data and owned timers.
use anyhow::{ensure, Result};
use serde_json::{json, Map, Value};
use std::sync::atomic::Ordering;
use toolbox_plugin::settings::{Bank, Settings};

#[cfg(feature = "mod")]
mod engine;

pub const ID: &str = "dynamic-day";
/// The names of two numbers the mod and the app share, see [`Bank::number`].
/// Odd: a Random choice that is only for this session.
pub const ROLL: &str = "dynamic-day.roll";
/// Another number after every change of the settings by [`update`].
pub const REVISION: &str = "dynamic-day.revision";

pub fn defaults() -> Value {
    json!({"enabled":false,"timeType":"local","staticTime":"night","useWeather":false,
        "updateTryDelay":1800000,"delayAtSpawn":3000,"transitionTime":5})
}

pub fn validate_setting(key: &str, value: &Value) -> Result<()> {
    let valid = match key {
        "enabled" | "useWeather" => value.is_boolean(),
        "timeType" => matches!(value.as_str(), Some("local" | "static")),
        "staticTime" => matches!(
            value.as_str(),
            Some(
                "night"
                    | "night-weather"
                    | "morning"
                    | "morning-weather"
                    | "day"
                    | "day-weather"
                    | "evening"
                    | "evening-weather"
            )
        ),
        "updateTryDelay" => value
            .as_u64()
            .is_some_and(|n| (1000..=86_400_000).contains(&n)),
        "delayAtSpawn" => value.as_u64().is_some_and(|n| n <= 60_000),
        "transitionTime" => value.as_f64().is_some_and(|n| (0.0..=60.0).contains(&n)),
        _ => false,
    };
    ensure!(valid, "Invalid Dynamic Day setting: {key}");
    Ok(())
}

/// Changes the settings file: everything at once, or nothing if one value is wrong.
pub fn update_settings(settings: &Settings, changes: Map<String, Value>) -> Result<()> {
    for (key, value) in &changes {
        validate_setting(key, value)?;
    }
    settings.mutate(true, |data| {
        for (key, value) in changes {
            data[key] = value;
        }
        Ok(())
    })
}
/// The same while Toolbox runs: the mod sees it at once.
pub fn update(bank: &Bank, changes: Map<String, Value>) -> Result<()> {
    let settings = bank.get(ID)?;
    let resume_mode =
        changes.contains_key("timeType") || changes.get("enabled") == Some(&Value::Bool(false));
    update_settings(&*settings, changes)?;
    if resume_mode {
        let _ = bank
            .number(ROLL)
            .fetch_update(Ordering::AcqRel, Ordering::Acquire, |n| {
                is_random(n).then(|| n.wrapping_add(1))
            });
    }
    bank.number(REVISION).fetch_add(1, Ordering::Release);
    bank.wake_all();
    Ok(())
}
/// Another look right now, out of all of them.
pub fn request_roll(bank: &Bank) -> Result<()> {
    ensure!(
        bank.get(ID)?.data_shared()["enabled"] == true,
        "Enable the Dynamic Day effect first"
    );
    let _ = bank
        .number(ROLL)
        .fetch_update(Ordering::AcqRel, Ordering::Acquire, |n| {
            Some(n.wrapping_add(2) | 1)
        });
    bank.wake_all();
    Ok(())
}
pub fn random_active(bank: &Bank) -> bool {
    is_random(bank.number(ROLL).load(Ordering::Acquire))
}
fn is_random(roll: u64) -> bool {
    roll & 1 != 0
}

#[cfg(feature = "mod")]
toolbox_plugin::export!("dynamic-day", toolbox_plugin_dynamic_day, engine::install);

#[cfg(test)]
mod tests {
    use super::*;

    fn changes(value: Value) -> Map<String, Value> {
        value.as_object().unwrap().clone()
    }

    #[test]
    fn a_change_is_saved_whole_or_not_at_all() {
        let temp = tempfile::tempdir().unwrap();
        let bank = toolbox_native::settings::Bank::new(temp.path());
        let bank: &Bank = &*bank;
        let settings = bank.get(ID).unwrap();
        let before = settings.data();
        assert!(update(bank, changes(json!({"enabled":true,"transitionTime":61}))).is_err());
        assert!(update(bank, changes(json!({"enabled":true,"other":1}))).is_err());
        assert_eq!(settings.data(), before);
        assert_eq!(bank.number(REVISION).load(Ordering::Acquire), 0);

        update(bank, changes(json!({"enabled":true,"timeType":"static"}))).unwrap();
        assert_eq!(bank.number(REVISION).load(Ordering::Acquire), 1);
        let saved = toolbox_native::settings::Bank::new(temp.path()).get(ID).unwrap().data();
        assert_eq!((&saved["enabled"], &saved["timeType"]), (&json!(true), &json!("static")));
        assert_eq!(saved["delayAtSpawn"], before["delayAtSpawn"]);
    }

    #[test]
    fn random_lasts_until_a_mode_is_chosen_or_it_is_turned_off() {
        let temp = tempfile::tempdir().unwrap();
        let bank = toolbox_native::settings::Bank::new(temp.path());
        let bank: &Bank = &*bank;
        assert!(request_roll(bank).is_err(), "it is off");
        update(bank, changes(json!({"enabled":true}))).unwrap();
        for end in [json!({"timeType":"local"}), json!({"enabled":false})] {
            let before = bank.number(ROLL).load(Ordering::Acquire);
            request_roll(bank).unwrap();
            request_roll(bank).unwrap();
            assert!(random_active(bank));
            assert!(bank.number(ROLL).load(Ordering::Acquire) >= before + 3);
            update(bank, changes(json!({"delayAtSpawn":1,"enabled":true}))).unwrap();
            assert!(random_active(bank));
            update(bank, changes(end)).unwrap();
            assert!(!random_active(bank));
        }
    }
}
