//! Camera Control: camera distance, field of view and camera shaking.
use anyhow::{bail, ensure, Context, Result};
use serde_json::{json, Value};
use toolbox_plugin::settings::Settings;

#[cfg(feature = "mod")]
mod engine;

pub const ID: &str = "camera-control";
pub const VERSION: f64 = 2.0;
/// The mod says this when the game should shake differently: `enabled`, `power` and `speed`.
/// The app passes it on to the part of Toolbox inside the game.
pub const SHAKE: &str = "toolbox.camera.shake";

pub fn defaults() -> Value {
    json!({"shakeEnabled":true,"shakePower":1,"shakeSpeed":1,
        "fovEnabled":false,"fovValue":71,"distanceEnabled":false,"distanceValue":170})
}

pub fn validate(data: &Value) -> Result<()> {
    ensure!(data.is_object(), "Camera settings data must be an object");
    for key in ["shakeEnabled", "fovEnabled", "distanceEnabled"] {
        ensure!(data[key].is_boolean(), "Camera {key} must be a boolean");
    }
    for key in ["shakePower", "shakeSpeed", "fovValue", "distanceValue"] {
        ensure!(
            data[key].as_f64().is_some_and(f64::is_finite),
            "Camera {key} must be a finite number"
        );
    }
    Ok(())
}

/// Turns the settings of version 1, which only had the shaking, into today's.
pub fn migrate(previous: f64, data: Value) -> Result<Value> {
    ensure!(previous == 1.0, "Unsupported camera settings version");
    let Value::Object(mut data) = data else { bail!("Invalid v1 camera data") };
    for (old, new) in [("enabled", "shakeEnabled"), ("power", "shakePower"), ("speed", "shakeSpeed")] {
        if let Some(value) = data.remove(old) {
            data.insert(new.into(), value);
        } else {
            data.remove(new);
        }
    }
    let standard = defaults();
    for key in ["fovEnabled", "fovValue", "distanceEnabled", "distanceValue"] {
        data.insert(key.into(), standard[key].clone());
    }
    Ok(Value::Object(data))
}

fn change(settings: &Settings, values: &[(&str, Value)]) -> Result<()> {
    settings.mutate(true, |data| {
        for (key, value) in values {
            data[*key] = value.clone();
        }
        validate(data)
    })
}

/// A change on the settings page, within the ranges of the original mod's page. The chat command
/// may go beyond them, as it always could.
pub fn set(settings: &Settings, key: &str, value: Value) -> Result<()> {
    match key {
        "shakeEnabled" | "fovEnabled" | "distanceEnabled" => ensure!(value.is_boolean(), "Expected a boolean"),
        "shakePower" | "shakeSpeed" => bounded(&value, 0.0, 100.0)?,
        "fovValue" => bounded(&value, 30.0, 120.0)?,
        "distanceValue" => bounded(&value, 10.0, 1000.0)?,
        _ => bail!("Unknown camera setting: {key}"),
    }
    change(settings, &[(key, value)])
}

/// What follows `camera` in the chat. The answer is what to say, or nothing without arguments.
pub fn command(settings: &Settings, args: &[String]) -> Result<Option<String>> {
    let Some(command) = args.first() else { return Ok(None) };
    match command.as_str() {
        "shake" => {
            let enabled = args.get(1).context("camera shake requires on or off")?.eq_ignore_ascii_case("on");
            let power = number_or(args.get(2), 1.0)?;
            let speed = number_or(args.get(3), 1.0)?;
            change(settings, &[("shakeEnabled", json!(enabled)), ("shakePower", json!(power)), ("shakeSpeed", json!(speed))])?;
            Ok(Some(format!("Shaking {}!", if enabled { "enabled" } else { "disabled" })))
        }
        "fov" | "distance" => {
            let (switch, key, fallback, label) = if command == "fov" {
                ("fovEnabled", "fovValue", 71.0, "FOV")
            } else {
                ("distanceEnabled", "distanceValue", 170.0, "Distance")
            };
            if args.get(1).is_some_and(|value| value == "disable") {
                change(settings, &[(switch, json!(false))])?;
                return Ok(Some(format!("{label} disabled!")));
            }
            let value = number_or(args.get(1), fallback)?;
            change(settings, &[(switch, json!(true)), (key, json!(value))])?;
            Ok(Some(format!("{label} set to {value}!")))
        }
        _ => bail!("Unknown camera command: {command}"),
    }
}

fn bounded(value: &Value, min: f64, max: f64) -> Result<()> {
    let number = value.as_f64().context("Expected a number")?;
    ensure!(
        number.is_finite() && (min..=max).contains(&number),
        "Value must be within {min} to {max}"
    );
    Ok(())
}

fn number_or(value: Option<&String>, fallback: f64) -> Result<f64> {
    let Some(value) = value else {
        return Ok(fallback);
    };
    let text =
        value.trim_matches(|character: char| character.is_whitespace() || character == '\u{feff}');
    let radix = [
        ("0x", 16),
        ("0X", 16),
        ("0b", 2),
        ("0B", 2),
        ("0o", 8),
        ("0O", 8),
    ]
    .into_iter()
    .find_map(|(prefix, radix)| text.strip_prefix(prefix).map(|digits| (digits, radix)));
    let number = if text.is_empty() {
        0.0
    } else if let Some((digits, radix)) = radix {
        if digits.is_empty() {
            f64::NAN
        } else {
            digits
                .chars()
                .try_fold(0.0, |number, digit| {
                    digit
                        .to_digit(radix)
                        .filter(|_| digit.is_ascii())
                        .map(|digit| number * f64::from(radix) + f64::from(digit))
                })
                .unwrap_or(f64::NAN)
        }
    } else {
        // Rust also accepts spellings such as "inf" that JS Number rejects.
        let number = text.parse::<f64>().unwrap_or(f64::NAN);
        if number.is_infinite()
            && text
                .chars()
                .any(|character| character.is_alphabetic() && !matches!(character, 'e' | 'E'))
            && !matches!(text, "Infinity" | "+Infinity" | "-Infinity")
        {
            f64::NAN
        } else {
            number
        }
    };
    if number.is_nan() || number == 0.0 {
        return Ok(fallback);
    }
    // JSON and the native settings contract cannot persist Infinity. Reject it
    // rather than silently changing the requested setting to null.
    ensure!(number.is_finite(), "Camera command number must be finite");
    Ok(number)
}

#[cfg(feature = "mod")]
toolbox_plugin::export!("camera-control", toolbox_plugin_camera_control, engine::install);

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, path::Path, sync::Arc};

    fn load(path: &Path) -> Result<Arc<toolbox_native::settings::Settings>> {
        toolbox_native::settings::Settings::load(path, ID)
    }

    #[test]
    fn old_settings_are_kept_with_everything_in_them() {
        let temporary = tempfile::tempdir().unwrap();
        let path = temporary.path().join("camera-control.json");
        fs::write(&path, r#"{"version":1,"rootExtra":"keep","data":{"enabled":false,"power":2,"speed":3,"custom":"keep","fovEnabled":true}}"#).unwrap();
        let settings = load(&path).unwrap();
        let data = settings.data();
        assert_eq!((&data["shakeEnabled"], &data["shakePower"], &data["shakeSpeed"]), (&json!(false), &json!(2), &json!(3)));
        assert_eq!(data["fovEnabled"], false);
        assert_eq!(data["custom"], "keep");
        assert!(data.get("enabled").is_none());
        set(&*settings, "fovValue", json!(90)).unwrap();
        let saved: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        assert_eq!(saved["version"], json!(2.0));
        assert_eq!(saved["rootExtra"], "keep");
        assert_eq!(saved["data"]["custom"], "keep");
        assert_eq!(load(&path).unwrap().data()["fovValue"], 90);
        fs::write(&path, r#"{"shakeEnabled":false,"fovValue":88,"unknown":1}"#).unwrap();
        let data = load(&path).unwrap().data();
        assert_eq!((&data["fovValue"], &data["unknown"], &data["distanceValue"]), (&json!(88), &json!(1), &json!(170)));
        for unsupported in [r#"{"version":3,"data":{}}"#, r#"{"version":2,"data":{"fovValue":"wide"}}"#] {
            fs::write(&path, unsupported).unwrap();
            assert!(load(&path).is_err());
            assert_eq!(fs::read_to_string(&path).unwrap(), unsupported);
        }
    }

    #[test]
    fn commands_follow_number_fallbacks_and_the_page_keeps_its_bounds() {
        let temporary = tempfile::tempdir().unwrap();
        let settings = load(&temporary.path().join("camera-control.json")).unwrap();
        let settings: &Settings = &*settings;
        let command = |args: &[&str]| command(settings, &args.iter().map(|item| item.to_string()).collect::<Vec<_>>());
        assert_eq!(command(&[]).unwrap(), None);
        assert_eq!(command(&["shake", "ON", "0", "bad"]).unwrap().unwrap(), "Shaking enabled!");
        assert_eq!((&settings.data()["shakePower"], &settings.data()["shakeSpeed"]), (&json!(1.0), &json!(1.0)));
        assert_eq!(command(&["fov", "0x60"]).unwrap().unwrap(), "FOV set to 96!");
        assert_eq!(settings.data()["fovValue"], 96.0);
        assert_eq!(command(&["fov", "disable"]).unwrap().unwrap(), "FOV disabled!");
        assert_eq!((&settings.data()["fovEnabled"], &settings.data()["fovValue"]), (&json!(false), &json!(96.0)));
        command(&["distance", "-1.5"]).unwrap();
        assert_eq!(settings.data()["distanceValue"], -1.5);
        assert!(set(settings, "distanceValue", json!(-1.5)).is_err());
        assert!(set(settings, "unknown", json!(true)).is_err());
        assert!(command(&["fov", "Infinity"]).is_err());
        assert!(command(&["shake"]).is_err() && command(&["zoom"]).is_err());
        set(settings, "shakePower", json!(0)).unwrap();
        assert_eq!(settings.data()["shakePower"], 0);
    }
}
