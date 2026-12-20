//! Declarative native packet construction with the installed writer's numeric
//! conversions. This reads protocol schemas, never executable definitions.
use anyhow::{Context, Result};
use serde_json::Value;
use std::collections::BTreeMap;
use toolbox_core::{
    CompiledDefinition, CompiledFieldType as Type, Customize, Dispatch, FieldValue as Field,
    SkillId, Vec3,
};
fn number(value: Option<&Value>) -> f64 {
    value.map(crate::js_number::number).unwrap_or(f64::NAN)
}
fn u32_value(value: Option<&Value>) -> u32 {
    let value = number(value);
    if value.is_finite() {
        value.trunc().rem_euclid(4294967296.0) as u32
    } else {
        0
    }
}
fn u64_value(value: Option<&Value>) -> Result<u64> {
    let Some(value) = value.filter(|value| !value.is_null()) else {
        return Ok(0);
    };
    if let Some(value) = value.as_u64() {
        return Ok(value);
    }
    if let Some(value) = value.as_i64() {
        return Ok(value as u64);
    }
    if let Some(value) = value.as_str() {
        return Ok(crate::js_number::bigint(value.strip_prefix("BI/-").unwrap_or(value))?.low);
    }
    if let Some(value) = value.as_bool() {
        return Ok(u64::from(value));
    }
    let value = number(Some(value));
    anyhow::ensure!(
        value.is_finite() && value.fract() == 0.0,
        "Noninteger packet BigInt"
    );
    Ok(value.rem_euclid(18446744073709551616.0) as u64)
}
fn merge_fields(target: &mut BTreeMap<String, Field>, incoming: BTreeMap<String, Field>) {
    for (name, value) in incoming {
        match (target.get_mut(&name), value) {
            (Some(Field::Object(existing)), Field::Object(nested)) => {
                merge_fields(existing, nested);
            }
            (_, value) => {
                target.insert(name, value);
            }
        }
    }
}
fn fields(schema: &[(String, Type)], data: &Value) -> Result<BTreeMap<String, Field>> {
    let mut out = BTreeMap::new();
    for (name, kind) in schema {
        if matches!(kind, Type::RefArray | Type::RefBytes | Type::RefString) {
            continue;
        }
        let value = convert(kind, data.get(name))?;
        match (out.get_mut(name), value) {
            (Some(Field::Object(existing)), Field::Object(nested)) => {
                merge_fields(existing, nested);
            }
            (_, value) => {
                out.insert(name.clone(), value);
            }
        }
    }
    Ok(out)
}
fn convert(kind: &Type, value: Option<&Value>) -> Result<Field> {
    Ok(match kind {
        Type::Bool => Field::Bool(value.is_some_and(crate::settings::truthy)),
        Type::Byte => Field::Byte(u32_value(value) as u8),
        Type::UInt16 => Field::UInt16(u32_value(value) as u16),
        Type::Int16 => Field::Int16(u32_value(value) as i16),
        Type::UInt32 => Field::UInt32(u32_value(value)),
        Type::Int32 => Field::Int32(u32_value(value) as i32),
        Type::UInt64 => Field::UInt64(u64_value(value)?),
        Type::Int64 => Field::Int64(u64_value(value)? as i64),
        Type::Float => Field::Float(number(value) as f32),
        Type::Double => Field::Double(number(value)),
        Type::Angle => Field::Angle(if value.is_some_and(crate::settings::truthy) {
            number(value)
        } else {
            0.0
        }),
        Type::Vec3 | Type::Vec3fa => {
            let vector = if let Some(value) = value.filter(|value| crate::settings::truthy(value)) {
                Vec3 {
                    x: number(value.get("x")),
                    y: number(value.get("y")),
                    z: number(value.get("z")),
                }
            } else {
                Vec3 {
                    x: 0.0,
                    y: 0.0,
                    z: 0.0,
                }
            };
            if *kind == Type::Vec3 {
                Field::Vec3(vector)
            } else {
                Field::Vec3fa(vector)
            }
        }
        Type::String => Field::String(value.and_then(Value::as_str).unwrap_or("").to_owned()),
        Type::Bytes => {
            let value = value.unwrap_or(&Value::Null);
            let values = value
                .as_array()
                .or_else(|| value.get("data").and_then(Value::as_array));
            Field::Bytes(
                values
                    .map(|values| {
                        values
                            .iter()
                            .map(|value| u32_value(Some(value)) as u8)
                            .collect()
                    })
                    .unwrap_or_default(),
            )
        }
        Type::SkillId | Type::SkillId32 => {
            let default = Value::Null;
            let mut value = value.unwrap_or(&default);
            if let Some(native) = value.get("SkillId").or_else(|| value.get("SkillId32")) {
                value = native;
            }
            let mut skill = SkillId::from_u64(0);
            if value.is_number() {
                skill.kind = 1;
                skill.id = u32_value(Some(value)) & 0x0fff_ffff;
            } else if value.is_object() {
                skill.npc = value.get("npc").is_some_and(crate::settings::truthy);
                skill.kind = u32_value(value.get("type").or_else(|| value.get("kind"))) as u8 & 0xf;
                skill.id = u32_value(value.get("id"))
                    & if skill.npc && skill.kind == 1 {
                        0xffff
                    } else {
                        0x0fff_ffff
                    };
                skill.hunting_zone_id = if skill.npc && skill.kind == 1 {
                    u32_value(
                        value
                            .get("huntingZoneId")
                            .or_else(|| value.get("hunting_zone_id")),
                    ) as u16
                        & 0xfff
                } else {
                    0
                };
                skill.reserved = u32_value(value.get("reserved")) & 0x7fff_ffff;
            }
            if *kind == Type::SkillId {
                Field::SkillId(skill)
            } else {
                Field::SkillId32(skill)
            }
        }
        Type::Customize => {
            let default = Value::Null;
            let mut value = value.unwrap_or(&default);
            if let Some(native) = value.get("Customize") {
                value = native;
            }
            let customize = if value.is_object() {
                let byte = |camel: &str, snake: &str| {
                    u32_value(value.get(camel).or_else(|| value.get(snake))) as u8
                };
                Customize {
                    unk: byte("unk", "unk"),
                    skin_color: byte("skinColor", "skin_color"),
                    face_style: byte("faceStyle", "face_style"),
                    face_decal: byte("faceDecal", "face_decal"),
                    hair_style: byte("hairStyle", "hair_style"),
                    hair_color: byte("hairColor", "hair_color"),
                    voice: byte("voice", "voice"),
                    tattoos: byte("tattoos", "tattoos"),
                }
            } else {
                Customize::from_u64(0)
            };
            Field::Customize(customize)
        }
        Type::Object(schema) => Field::Object(fields(schema, value.unwrap_or(&Value::Null))?),
        Type::Array {
            subtype,
            fields: schema,
            ..
        } => {
            let values = value
                .and_then(Value::as_array)
                .map(Vec::as_slice)
                .unwrap_or(&[]);
            Field::Array(
                values
                    .iter()
                    .map(|value| {
                        if let Some(kind) = subtype {
                            convert(kind, Some(value))
                        } else {
                            Ok(Field::Object(fields(schema, value)?))
                        }
                    })
                    .collect::<Result<_>>()?,
            )
        }
        Type::RefArray | Type::RefBytes | Type::RefString => unreachable!(),
    })
}
pub fn event(
    dispatch: &mut Dispatch,
    name: &str,
    version: u32,
    data: &Value,
) -> Result<BTreeMap<String, Field>> {
    let (_, definition) = dispatch.get_compiled_definition(name, Some(version))?;
    match &*definition {
        CompiledDefinition::Standard { fields: schema, .. } => fields(schema, data),
        CompiledDefinition::ChangeEquipPreset1 { .. } => {
            anyhow::bail!("Use the typed equip-preset built-in")
        }
    }
}
pub fn send_ref(dispatch: &mut Dispatch, name: &str, version: u32, data: &Value) -> Result<bool> {
    let outgoing = name.starts_with("C_");
    if let Some(opcode) = dispatch.opcode_for_name(name) {
        let (_, definition) = dispatch.get_compiled_definition(name, Some(version))?;
        if matches!(
            &*definition,
            CompiledDefinition::Standard {
                has_refs: false,
                has_interleaved: false,
                ..
            }
        ) {
            if let Some(raw) = definition
                .write_flat_with(
                    opcode,
                    |field_name, kind| Ok(Some(convert(kind, data.get(field_name))?)),
                    |_| None,
                )
                .with_context(|| format!("Constructing {name}.{version}"))?
            {
                return dispatch.write_raw_packet(outgoing, raw);
            }
        }
    }
    let values = event(dispatch, name, version, data)
        .with_context(|| format!("Constructing {name}.{version}"))?;
    dispatch.write_message(outgoing, name, Some(version), &values)
}
pub fn send(dispatch: &mut Dispatch, name: &str, version: u32, data: Value) -> Result<bool> {
    send_ref(dispatch, name, version, &data)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn split_object_fields_merge_instead_of_overwriting() {
        let schema = vec![
            (
                "reaction".to_string(),
                Type::Object(vec![
                    ("enable".to_string(), Type::Bool),
                    ("push".to_string(), Type::Bool),
                ]),
            ),
            ("damageType".to_string(), Type::Int16),
            (
                "reaction".to_string(),
                Type::Object(vec![
                    ("id".to_string(), Type::UInt32),
                    ("stage".to_string(), Type::Int32),
                ]),
            ),
        ];
        let out = fields(
            &schema,
            &json!({
                "damageType": 1,
                "reaction": {
                    "enable": true,
                    "push": false,
                    "id": 700,
                    "stage": 0
                }
            }),
        )
        .unwrap();
        let reaction = out.get("reaction").and_then(Field::as_object).unwrap();
        assert_eq!(reaction.get("enable"), Some(&Field::Bool(true)));
        assert_eq!(reaction.get("push"), Some(&Field::Bool(false)));
        assert_eq!(reaction.get("id"), Some(&Field::UInt32(700)));
        assert_eq!(reaction.get("stage"), Some(&Field::Int32(0)));
    }
}
