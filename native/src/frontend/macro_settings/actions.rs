use super::*;
use anyhow::ensure;

const TRIGGERS: [&str; 2] = ["onPress", "onCast"];

// Keep the source slot and full action so changes to unrelated rules survive a save.
pub(super) fn rows(skill: &Value) -> Value {
    let mut rows = Vec::new();
    for trigger in TRIGGERS {
        let actions = &skill[trigger];
        let entries = match actions {
            Value::Object(_) => std::slice::from_ref(actions),
            Value::Array(list) => list.as_slice(),
            _ => continue,
        };
        for (index, action) in entries.iter().enumerate() {
            rows.push(json!({"trigger":trigger,"index":index,"action":action}));
        }
    }
    Value::Array(rows)
}

fn millis(value: &Value, name: &str, min: u32) -> Result<Value> {
    let raw = value[name].as_str().unwrap_or_default().trim();
    let n = raw
        .parse::<u32>()
        .ok()
        .filter(|n| (min..=i32::MAX as u32).contains(n))
        .with_context(|| format!("Enter {name} in whole milliseconds (minimum {min})."))?;
    Ok(json!(n))
}

pub(super) fn enable_skill(skill: &mut Value) {
    // Legacy disabled skills can have an inactive repeater flag still set.
    if skill["enabled"] != true && skill["repeaterOnly"] != true {
        skill["repeater"] = json!(false);
    }
    skill["enabled"] = json!(true);
}

fn set_condition(action: &mut Value, edit: &Value) -> Result<()> {
    let Some(mode) = edit.get("condition") else {
        return Ok(());
    };
    let name = mode.as_str().context("Invalid abnormality condition.")?;
    ensure!(
        matches!(name, "" | "enableIfAbnormality" | "disableIfAbnormality"),
        "Choose one abnormality condition."
    );
    let ids = if name.is_empty() {
        None
    } else {
        let ids =
            edit["abnormalityId"]
                .as_str()
                .unwrap_or_default()
                .split(',')
                .map(|id| {
                    id.trim().parse::<u32>().ok().filter(|n| *n > 0).context(
                        "Enter a positive abnormality ID. Separate multiple IDs with commas.",
                    )
                })
                .collect::<Result<Vec<_>>>()?;
        Some(if ids.len() == 1 && action[name].is_string() {
            json!(ids[0].to_string())
        } else if ids.len() == 1 {
            json!(ids[0])
        } else {
            json!(ids)
        })
    };
    let fields = action.as_object_mut().unwrap();
    fields.remove("enableIfAbnormality");
    fields.remove("disableIfAbnormality");
    if let Some(ids) = ids {
        fields.insert(name.to_owned(), ids);
    }
    Ok(())
}

pub(super) fn edit(skill: &mut Value, edit: &Value) -> Result<()> {
    ensure!(
        skill["macroEnabled"] != false,
        "Enable this skill's macro before editing."
    );
    let current = rows(skill);
    let original = &edit["original"];
    let selected = if original.is_null() {
        ensure!(
            current == json!([]),
            "Macro changed. Reload before editing."
        );
        None
    } else {
        Some(
            current
                .as_array()
                .unwrap()
                .iter()
                .find(|row| *row == original)
                .context("Macro changed. Reload before editing.")?,
        )
    };
    let mut action = selected
        .map(|row| row["action"].clone())
        .unwrap_or_else(|| json!({}));
    ensure!(action.is_object(), "Unsupported action format.");
    let destination = edit["trigger"]
        .as_str()
        .filter(|s| TRIGGERS.contains(s))
        .context("Choose onPress or onCast.")?;
    let remove = edit["remove"] == true;
    if !remove {
        if destination == "onPress" {
            ensure!(
                skill["key"].as_str().is_some_and(|k| !k.is_empty()),
                "Set the skill key above for onPress."
            );
        }
        let kind = edit["action"].as_str().context("Choose an action.")?;
        ensure!(
            matches!(kind, "keyTap" | "keyRepeat"),
            "Unsupported action."
        );
        ensure!(
            edit["stopOnNextCast"].is_boolean(),
            "Choose a stop condition."
        );
        action["action"] = json!(kind);
        action["key"] = binding(&edit["key"])?;
        action.as_object_mut().unwrap().remove("skill");
        action["stopOnNextCast"] = edit["stopOnNextCast"].clone();
        set_condition(&mut action, edit)?;
        action["delay"] = millis(edit, "delay", 0)?;
        for name in ["duration", "interval"] {
            if kind == "keyRepeat" {
                action[name] = millis(edit, name, 1)?;
            } else {
                action.as_object_mut().unwrap().remove(name);
            }
        }
        let ids = edit["skillSubId"].as_str().unwrap_or_default().trim();
        if ids.is_empty() {
            action.as_object_mut().unwrap().remove("skillSubId");
        } else {
            let values = ids
                .split(',')
                .map(|part| {
                    part.trim()
                        .parse::<u8>()
                        .ok()
                        .filter(|n| *n < 100)
                        .context("Use sub-IDs from 0 to 99, separated by commas.")
                })
                .collect::<Result<Vec<_>>>()?;
            action["skillSubId"] = json!(values);
        }
        enable_skill(skill);
    }
    if let Some(row) = selected {
        let source = row["trigger"].as_str().unwrap();
        let index = row["index"].as_u64().unwrap() as usize;
        if source == destination && !remove {
            if skill[source].is_array() {
                skill[source][index] = action;
            } else {
                skill[source] = action;
            }
            return Ok(());
        }
        if let Some(list) = skill[source].as_array_mut() {
            list.remove(index);
        } else {
            skill[source] = json!([]);
        }
    }
    if !remove {
        match &mut skill[destination] {
            Value::Null => skill[destination] = json!([action]),
            Value::Array(list) => list.push(action),
            other @ Value::Object(_) => *other = json!([other.clone(), action]),
            _ => anyhow::bail!("Unsupported trigger format."),
        }
    }
    Ok(())
}
