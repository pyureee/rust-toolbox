use serde_json::Value;
use toolbox_core::FieldValue;

pub const MIN_RESISTANCE: i32 = -33333;
pub const MAX_PIERCE_RATE: f64 = 0.8;
pub const PIERCE_SCALE: f64 = 10000.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StaticFallback {
    pub phys: i32,
    pub mag: i32,
    pub stackable: bool,
}

/// Fallback flat resistance modifiers when an abnormality lacks 1003/1004 entries in client DC.
pub const STATIC_ABNORM_FALLBACK: &[(u32, StaticFallback)] = &[
    (18852, StaticFallback { phys: -5000, mag: -5000, stackable: false }),
    (18824, StaticFallback { phys: -94, mag: -94, stackable: true }),
    (99003800, StaticFallback { phys: 10000, mag: 0, stackable: true }),
    (99003900, StaticFallback { phys: 0, mag: 10000, stackable: true }),
    (31083060, StaticFallback { phys: -5000, mag: 10000, stackable: true }),
    (31083061, StaticFallback { phys: 10000, mag: -5000, stackable: true }),
];

/// Dynamic shred abnormalities whose tooltip may report only one effect type despite reducing both resistances.
pub const DUAL_SHRED_IDS: &[u32] = &[203, 204, 200302];

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AbnMeta {
    pub phys_flat: f64,
    pub mag_flat: f64,
    pub phys_mult: f64,
    pub mag_mult: f64,
    pub dynamic: bool,
    pub stackable: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TooltipValues {
    pub phys: i32,
    pub mag: i32,
}

pub fn static_abnorm_fallback(id: u32) -> Option<StaticFallback> {
    STATIC_ABNORM_FALLBACK
        .iter()
        .find_map(|&(entry_id, fb)| (entry_id == id).then_some(fb))
}

/// Matches ECMAScript `Math.round(x)` (ties round toward `+Infinity`).
pub fn js_round_f64(value: f64) -> f64 {
    if !value.is_finite() {
        return 0.0;
    }
    let floor = value.floor();
    if value - floor >= 0.5 {
        floor + 1.0
    } else {
        floor
    }
}

pub fn js_round(value: f64) -> i32 {
    js_round_f64(value) as i32
}

pub fn to_finite(value: Option<&Value>, fallback: f64) -> f64 {
    let Some(value) = value else {
        return fallback;
    };
    let n = crate::js_number::number(value);
    if n.is_finite() {
        n
    } else {
        fallback
    }
}

pub fn field_number(field: Option<&FieldValue>) -> f64 {
    let Some(field) = field else {
        return f64::NAN;
    };
    match field {
        FieldValue::Bool(v) => {
            if *v {
                1.0
            } else {
                0.0
            }
        }
        FieldValue::Byte(v) => f64::from(*v),
        FieldValue::Int16(v) => f64::from(*v),
        FieldValue::UInt16(v) => f64::from(*v),
        FieldValue::Int32(v) => f64::from(*v),
        FieldValue::UInt32(v) => f64::from(*v),
        FieldValue::Int64(v) => *v as f64,
        FieldValue::UInt64(v) => *v as f64,
        FieldValue::Float(v) => f64::from(*v),
        FieldValue::Double(v) | FieldValue::Angle(v) => *v,
        FieldValue::String(s) => crate::js_number::number_string(s),
        _ => f64::NAN,
    }
}

pub fn field_to_finite(field: Option<&FieldValue>, fallback: f64) -> f64 {
    let n = field_number(field);
    if n.is_finite() {
        n
    } else {
        fallback
    }
}

pub fn pierce_rate(piercing: f64) -> f64 {
    if !piercing.is_finite() || piercing <= 0.0 {
        return 0.0;
    }
    let rate = piercing / (piercing + PIERCE_SCALE);
    if rate >= MAX_PIERCE_RATE {
        MAX_PIERCE_RATE
    } else {
        rate
    }
}

pub fn personal_drop(base_res: f64, rate: f64, flat_ignore: f64) -> f64 {
    let base_part = if base_res > 0.0 { base_res * rate } else { 0.0 };
    let ignore_part = if flat_ignore > 0.0 { flat_ignore } else { 0.0 };
    base_part + ignore_part
}

pub fn effective_resistance(server_res: f64, drop: f64) -> i32 {
    let value = server_res - drop;
    if value <= f64::from(MIN_RESISTANCE) {
        MIN_RESISTANCE
    } else {
        js_round(value)
    }
}

#[cfg(test)]
pub fn compute_true_resistance(
    server_res: f64,
    base_res: f64,
    rate: f64,
    flat_ignore: f64,
) -> i32 {
    effective_resistance(server_res, personal_drop(base_res, rate, flat_ignore))
}

pub fn parse_abnormality_effects_slice(id: u32, effects: Option<&[Value]>) -> Option<AbnMeta> {
    let mut phys_flat = 0.0;
    let mut mag_flat = 0.0;
    let mut phys_mult = 1.0;
    let mut mag_mult = 1.0;
    let mut dynamic = false;
    let mut touches = false;

    if let Some(effects) = effects {
        for effect in effects {
            let abn_type = effect
                .get("type")
                .map(crate::js_number::number)
                .unwrap_or(f64::NAN);
            if abn_type != 1003.0 && abn_type != 1004.0 {
                continue;
            }
            let tick_val = effect
                .get("tickInterval")
                .filter(|v| crate::settings::truthy(v))
                .or_else(|| effect.get("tick").filter(|v| crate::settings::truthy(v)));
            if tick_val.is_some_and(|v| crate::js_number::number(v) > 0.0) {
                continue;
            }

            touches = true;
            let method = effect
                .get("method")
                .map(crate::js_number::number)
                .unwrap_or(f64::NAN);
            let value = effect
                .get("value")
                .map(crate::js_number::number)
                .unwrap_or(f64::NAN);

            if method == 2.0 {
                if value == 0.0 {
                    dynamic = true;
                } else if value.is_finite() {
                    if abn_type == 1003.0 {
                        phys_flat += value;
                    } else {
                        mag_flat += value;
                    }
                }
            } else if method == 3.0 && value.is_finite() && value > 0.0 && value != 1.0 {
                if abn_type == 1003.0 {
                    phys_mult *= value;
                } else {
                    mag_mult *= value;
                }
            }
        }
    }

    if !touches {
        return static_abnorm_fallback(id).map(|fb| AbnMeta {
            phys_flat: f64::from(fb.phys),
            mag_flat: f64::from(fb.mag),
            phys_mult: 1.0,
            mag_mult: 1.0,
            dynamic: false,
            stackable: fb.stackable,
        });
    }

    Some(AbnMeta {
        phys_flat,
        mag_flat,
        phys_mult,
        mag_mult,
        dynamic,
        stackable: true,
    })
}

#[cfg(test)]
pub fn parse_abnormality_effects(id: u32, abn: Option<&Value>) -> Option<AbnMeta> {
    let effects = abn
        .and_then(|v| v.get("effects"))
        .and_then(Value::as_array)
        .map(Vec::as_slice);
    parse_abnormality_effects_slice(id, effects)
}

fn extract_tooltip_pairs(
    abn_id: Option<u32>,
    pairs: impl Iterator<Item = (f64, f64)>,
) -> Option<TooltipValues> {
    let mut phys: Option<i32> = None;
    let mut mag: Option<i32> = None;

    for (entry_type, val) in pairs {
        if entry_type != 1003.0 && entry_type != 1004.0 {
            continue;
        }
        if !val.is_finite() {
            continue;
        }
        let truncated = val.trunc() as i32;
        if entry_type == 1003.0 {
            phys = Some(truncated);
        } else {
            mag = Some(truncated);
        }
    }

    if phys.is_none() && mag.is_none() {
        return None;
    }

    if abn_id.is_some_and(|id| DUAL_SHRED_IDS.contains(&id)) {
        if phys.is_some() && mag.is_none() {
            mag = phys;
        } else if mag.is_some() && phys.is_none() {
            phys = mag;
        }
    }

    Some(TooltipValues {
        phys: phys.unwrap_or(0),
        mag: mag.unwrap_or(0),
    })
}

pub fn extract_tooltip_values_field(
    values: Option<&FieldValue>,
    abn_id: Option<u32>,
) -> Option<TooltipValues> {
    let Some(FieldValue::Array(items)) = values else {
        return None;
    };
    if items.is_empty() {
        return None;
    }
    extract_tooltip_pairs(
        abn_id,
        items.iter().map(|entry| {
            let Some(map) = entry.as_object() else {
                return (f64::NAN, f64::NAN);
            };
            (
                field_number(map.get("type")),
                field_number(map.get("value")),
            )
        }),
    )
}

#[cfg(test)]
pub fn extract_tooltip_values(values: Option<&Value>, abn_id: Option<u32>) -> Option<TooltipValues> {
    let Some(Value::Array(items)) = values else {
        return None;
    };
    if items.is_empty() {
        return None;
    }
    extract_tooltip_pairs(
        abn_id,
        items.iter().map(|entry| {
            let entry_type = entry
                .get("type")
                .map(crate::js_number::number)
                .unwrap_or(f64::NAN);
            let val = entry
                .get("value")
                .map(crate::js_number::number)
                .unwrap_or(f64::NAN);
            (entry_type, val)
        }),
    )
}
