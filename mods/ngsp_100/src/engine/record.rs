//! How a recording is written: one packet as a line of text, the time, and which file names are fine.
//! The same as Ping Remover's `pr save`, so both kinds of recordings read alike.
use serde_json::{json, Value};
use std::collections::BTreeMap;
use toolbox_plugin::{game_model, js_number, FieldValue as F, Name};

pub(crate) fn valid_name(name: &str) -> bool {
    if name.is_empty() || name.chars().any(|c| c < ' ' || "<>:\"/\\|?*".contains(c)) {
        return false;
    }
    let lower = name.to_ascii_lowercase();
    let first = lower.split('.').next().unwrap_or("");
    !["con", "prn", "aux", "nul"].contains(&first)
        && !((first.starts_with("com") || first.starts_with("lpt"))
            && first.len() == 4
            && (b'1'..=b'9').contains(&first.as_bytes()[3]))
}
pub(crate) fn time_string(timestamp: u64) -> String {
    use chrono::{Datelike, Timelike};
    let Some(time) = i64::try_from(timestamp)
        .ok()
        .and_then(chrono::DateTime::from_timestamp_millis)
        .map(|date| date.with_timezone(&chrono::Local))
    else {
        return timestamp.to_string();
    };
    #[cfg(windows)]
    {
        use windows_sys::Win32::{Foundation::SYSTEMTIME, Globalization::GetTimeFormatEx};
        let system = SYSTEMTIME {
            wYear: time.year() as u16,
            wMonth: time.month() as u16,
            wDayOfWeek: time.weekday().num_days_from_sunday() as u16,
            wDay: time.day() as u16,
            wHour: time.hour() as u16,
            wMinute: time.minute() as u16,
            wSecond: time.second() as u16,
            wMilliseconds: 0,
        };
        let mut output = [0u16; 128];
        let length = unsafe {
            GetTimeFormatEx(
                std::ptr::null(),
                0,
                &system,
                std::ptr::null(),
                output.as_mut_ptr(),
                output.len() as i32,
            )
        };
        if length > 0 {
            return String::from_utf16_lossy(&output[..length as usize - 1]);
        }
    }
    time.format("%H:%M:%S").to_string()
}
fn text(value: &Value) -> String {
    match value {
        Value::Null => "null".into(),
        Value::String(value) => value.clone(),
        Value::Number(value) => value
            .as_u64()
            .map(|value| value.to_string())
            .or_else(|| value.as_i64().map(|value| value.to_string()))
            .unwrap_or_else(|| js_number::display(value.as_f64().unwrap_or(f64::NAN))),
        Value::Bool(value) => value.to_string(),
        value if value.get("__PR_BIGINT").is_some() => {
            value["__PR_BIGINT"].as_str().unwrap_or("").into()
        }
        value => value.to_string(),
    }
}
/// One packet as a line of the log, or nothing when the list leaves it out.
pub(crate) fn packet_line(
    name: &str,
    spec: &Value,
    fields: &BTreeMap<Name, F>,
    fake: bool,
) -> Option<String> {
    let values = format_values(&Value::Array(selected_debug_values(fields, spec)?));
    let origin = if fake { "F" } else { "R" };
    let direction = if name.starts_with('C') {
        format!("{origin}->")
    } else {
        format!("<-{origin}")
    };
    let line = spec["fields"]
        .as_array()?
        .iter()
        .filter_map(Value::as_str)
        .zip(values.as_array()?)
        .map(|(key, value)| {
            let label = spec["fieldRename"][key].as_str().unwrap_or(key);
            format!("{label}:{}", text(value))
        })
        .collect::<Vec<_>>()
        .join(" ");
    Some(format!("{direction} {line}"))
}
fn selected_debug_values(
    fields: &BTreeMap<Name, F>,
    spec: &Value,
) -> Option<Vec<Value>> {
    // The history schema selects a few fields, often from a nested reaction.
    // Do not copy unrelated packet arrays just to discard them immediately.
    let event = match spec["overrideEvent"].as_str() {
        Some(key) => fields.get(key).and_then(|field| {
            if let F::Object(value) = field {
                Some(value)
            } else {
                None
            }
        }),
        None => Some(fields),
    };
    let get = |key: &str| {
        event
            .and_then(|event| event.get(key))
            .map(debug_value)
            .unwrap_or(Value::Null)
    };
    for (key, value) in spec["requiresValue"].as_object().into_iter().flatten() {
        if get(key) != *value {
            return None;
        }
    }
    Some(
        spec["fields"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(|key| {
                let mut value = get(key);
                if let Some(selector) = spec["fieldSelector"][key].as_str() {
                    value = value
                        .get_mut(selector)
                        .map(Value::take)
                        .unwrap_or(Value::Null);
                }
                value
            })
            .collect(),
    )
}
fn debug_value(field: &F) -> Value {
    match field {
        F::UInt64(value) => json!({"__PR_BIGINT":value.to_string()}),
        F::Int64(value) => json!({"__PR_BIGINT":value.to_string()}),
        F::Array(values) => Value::Array(values.iter().map(debug_value).collect()),
        F::Object(values) => Value::Object(
            values
                .iter()
                .map(|(key, value)| (key.to_string(), debug_value(value)))
                .collect(),
        ),
        value => game_model::value(value),
    }
}
fn bigints(value: Value) -> Value {
    match value {
        Value::Object(mut values) => {
            if let Some(Value::String(value)) = values.remove("__PR_BIGINT") {
                return json!(format!("BI/-{value}"));
            }
            Value::Object(
                values
                    .into_iter()
                    .map(|(key, value)| (key, bigints(value)))
                    .collect(),
            )
        }
        Value::Array(values) => Value::Array(values.into_iter().map(bigints).collect()),
        value => value,
    }
}
fn fixed_three(value: f64) -> f64 {
    if !value.is_finite() || value.abs() >= 1e21 {
        return value;
    }
    let bits = value.abs().to_bits();
    let exponent = ((bits >> 52) & 0x7ff) as i32;
    let mantissa = (bits & 0x000f_ffff_ffff_ffff) | if exponent == 0 { 0 } else { 1u64 << 52 };
    let shift = if exponent == 0 {
        -1074
    } else {
        exponent - 1023 - 52
    };
    let numerator = u128::from(mantissa) * 1000;
    let rounded = if shift >= 0 {
        numerator << shift
    } else {
        let shift = (-shift) as u32;
        if shift >= 128 {
            0
        } else {
            let integer = numerator >> shift;
            let mask = (1u128 << shift) - 1;
            integer + u128::from((numerator & mask) >= (1u128 << (shift - 1)))
        }
    };
    (rounded as f64 / 1000.).copysign(value)
}
fn format_values(value: &Value) -> Value {
    if value.get("__PR_BIGINT").is_some() {
        return value.clone();
    }
    if value.is_object() && ["x", "y", "z"].iter().all(|key| value.get(*key).is_some()) {
        return json!(["x", "y", "z"]
            .iter()
            .map(|key| js_number::display((n(&value[*key]) + 0.5).floor()))
            .collect::<Vec<_>>()
            .join(":"));
    }
    let format = |value: &Value| match value {
        Value::Number(value) => json!(fixed_three(value.as_f64().unwrap_or(f64::NAN))),
        Value::Bool(value) => json!(u8::from(*value)),
        Value::Array(_) | Value::Object(_) => {
            if value.get("__PR_BIGINT").is_some() {
                return value.clone();
            }
            let formatted = format_values(value);
            if formatted.is_string() {
                formatted
            } else {
                json!(bigints(formatted).to_string())
            }
        }
        value => value.clone(),
    };
    match value {
        Value::Array(values) => Value::Array(values.iter().map(format).collect()),
        Value::Object(values) => Value::Object(
            values
                .iter()
                .map(|(key, value)| (key.clone(), format(value)))
                .collect(),
        ),
        value => value.clone(),
    }
}
fn n(value: &Value) -> f64 {
    if value.is_null() { f64::NAN } else { js_number::number(value) }
}
