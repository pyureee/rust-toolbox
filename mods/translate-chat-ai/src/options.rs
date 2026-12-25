//! The settings: what a new user has, how older files are read, and which values are allowed.
use crate::{
    context,
    services::{self, Refused, Way},
    text::{self, code},
    thinking, AUTO,
};
use serde_json::{json, Map, Value};

pub const VERSION: f64 = 3.0;
pub fn defaults() -> Value {
    json!({
        "enabled": true,
        "sourceLang": "auto",
        "targetLang": "en",
        "sendMode": true,
        "sendLang": "en",
        "useCache": true,
        "interfaceLanguage": "en",
        "endpoints": {},
        "receive": {"endpoint":"google","model":""},
        "send": {"endpoint":"google","model":""},
        "fallback": {"endpoint":"google","model":""},
        "thinking": {"receiveMode":"default","sendMode":"default","fallbackMode":"default"},
        "cache": {"maxSize":20000,"autoSaveInterval":10,"writeThreshold":100,"cleanupPercentage":0.2},
        "context": {"receiveMaxMessages":0,"sendMaxMessages":0,"includeOriginal":true},
    })
}
/// Reads settings of this or any older version, also from the original mod.
pub fn migrate_settings(version: f64, saved: Value) -> Value {
    let saved = saved.as_object().cloned().unwrap_or_default();
    let mut data = defaults();
    let known = data.as_object_mut().expect("The defaults are an object");
    for (key, value) in &saved {
        match (known.get_mut(key), value) {
            (Some(Value::Object(into)), Value::Object(from)) if key != "endpoints" => into.extend(from.clone()),
            // A group that isn't one any more stays as it is by default.
            (Some(Value::Object(_)), from) if !from.is_object() => {}
            _ => {
                known.insert(key.clone(), value.clone());
            }
        }
    }
    known.shift_remove("receiveChannel");
    let empty = Map::new();
    let old = saved.get("context").and_then(Value::as_object).unwrap_or(&empty);
    let context = known["context"].as_object_mut().expect("It is an object");
    for key in ["receiveMaxMessages", "sendMaxMessages"] {
        if old.get("enabled") == Some(&json!(false)) {
            context[key] = 0.into();
        } else if let Some(both) = old.get("maxMessages").filter(|_| version < 2. && !old.contains_key(key)) {
            context[key] = both.clone();
        }
        context[key] = context::count(&context[key]).into();
    }
    context.shift_remove("maxMessages");
    context.shift_remove("enabled");
    if !context["includeOriginal"].is_boolean() {
        context["includeOriginal"] = true.into();
    }
    let used = known["cache"].as_object_mut().and_then(|cache| cache.shift_remove("enabled"));
    if let Some(Value::Bool(used)) = used.filter(|_| !saved.get("useCache").is_some_and(Value::is_boolean)) {
        known["useCache"] = used.into();
    }
    for (key, value) in defaults().as_object().into_iter().flatten() {
        // Wrong kinds of values would stop the mod.
        if std::mem::discriminant(&known[key]) != std::mem::discriminant(value) {
            known[key] = value.clone();
        }
    }
    for key in ["sourceLang", "targetLang", "sendLang", "interfaceLanguage"] {
        let language = known[key].as_str().map(|language| code(language).to_owned()).unwrap_or_default();
        known[key] = language.into();
    }
    if !text::INTERFACE.iter().any(|(language, _)| known["interfaceLanguage"] == *language) {
        known["interfaceLanguage"] = "en".into();
    }
    services::tidy(&mut data);
    data
}

fn whole(value: &Value) -> Option<u64> {
    value.as_u64().or_else(|| value.as_f64().filter(|n| *n >= 0. && n.fract() == 0. && *n < 9e15).map(|n| n as u64))
}
/// Changes one value, `group.name` for one in a group, if it is allowed.
pub fn set(data: &mut Value, key: &str, value: Value) -> Result<(), Refused> {
    let shown = value.as_str().map_or_else(|| value.to_string(), str::to_owned);
    let no = |why: &'static str| Err((why, vec![shown.clone()]));
    match key {
        "enabled" | "sendMode" | "useCache" | "context.includeOriginal" if !value.is_boolean() => return no("valueError"),
        "sourceLang" | "targetLang" | "sendLang" => {
            let language = code(value.as_str().unwrap_or_default());
            if key == "targetLang" && language == AUTO {
                return no("targetLanguageAuto");
            }
            if !crate::is_language(language) {
                return no("invalidLanguage");
            }
            data[key] = language.into();
            if key == "sendLang" {
                data["sendMode"] = true.into();
            }
            return Ok(());
        }
        "interfaceLanguage" if !text::INTERFACE.iter().any(|(known, _)| value == *known) => return no("invalidLanguage"),
        "cache.maxSize" if whole(&value).is_none_or(|n| n == 0) => return no("positiveInteger"),
        "cache.autoSaveInterval" => {
            let Some(minutes) = value.as_f64().filter(|n| *n >= 0.) else { return no("nonNegativeNumber") };
            if minutes > 1440. {
                data["cache"]["autoSaveInterval"] = 1440.into();
                return Ok(());
            }
        }
        "cache.writeThreshold" if value.as_f64().is_none_or(|n| n <= 0.) => return no("positiveNumber"),
        "cache.cleanupPercentage" if value.as_f64().is_none_or(|n| n <= 0. || n > 1.) => return no("percentageRange"),
        "enabled" | "sendMode" | "useCache" | "interfaceLanguage" | "context.includeOriginal" | "cache.maxSize"
        | "cache.writeThreshold" | "cache.cleanupPercentage" => {}
        _ => {
            let (group, name) = key.split_once('.').unwrap_or_default();
            let way = Way::ALL.into_iter().find(|way| match group {
                "thinking" => way.thinking_key() == name,
                "context" => way.context_keys().is_some_and(|(now, _)| now == name),
                _ => false,
            });
            let Some(way) = way else { return Err(("invalidKey", vec![key.into()])) };
            let pick = services::pick(data, way);
            if group == "thinking" {
                let mode = value.as_str().unwrap_or_default();
                let choice = thinking::choice(&pick.service, &pick.model, mode);
                if mode != thinking::DEFAULT && !choice.options.iter().any(|option| option == mode) {
                    return no("thinkingModeInvalid");
                }
            } else {
                let Some(count) = whole(&value).filter(|count| *count <= context::MOST as u64) else {
                    return no("contextSizeRange");
                };
                let reads = pick.service.provider.reads_context();
                if count > 0 && !reads {
                    return Err(("uiContextUnsupported", vec![pick.service.title().into()]));
                }
                data[group][name] = count.into();
                if let (Some((_, before)), Some(context)) = (way.context_keys(), data[group].as_object_mut()) {
                    if reads {
                        context.shift_remove(before);
                    } else {
                        context.insert(before.into(), 0.into());
                    }
                }
                return Ok(());
            }
        }
    }
    match key.split_once('.') {
        Some((group, name)) => data[group][name] = value,
        None => data[key] = value,
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_of_the_original_are_read() {
        assert_eq!(migrate_settings(3., defaults()), {
            let mut data = defaults();
            // Google can't look at earlier messages.
            data["context"]["receiveSavedMaxMessages"] = 0.into();
            data["context"]["sendSavedMaxMessages"] = 0.into();
            data
        });
        let old = json!({
            "sourceLang":"zh","targetLang":"zh-TW","sendMode":false,"receiveChannel":3,"mine":1,
            "endpoints":{"a":{"url":"https://a.b","key":"k","models":["m"],"remoteModels":["m","n"]}},
            "receive":{"endpoint":"A","model":"m"},
            "context":{"maxMessages":-1,"sendMaxMessages":5},
            "cache":{"enabled":false,"maxSize":7},
        });
        let data = migrate_settings(1., old.clone());
        assert_eq!((&data["sourceLang"], &data["targetLang"], &data["sendMode"], &data["mine"]), (&json!("zh-Hans"), &json!("zh-Hant"), &json!(false), &json!(1)));
        assert!(data.get("receiveChannel").is_none() && data["endpoints"]["a"].get("remoteModels").is_none());
        assert_eq!(data["receive"], json!({"endpoint":"a","model":"m"}));
        assert_eq!(data["context"], json!({"receiveMaxMessages":2000,"sendMaxMessages":0,"includeOriginal":true,"sendSavedMaxMessages":5}));
        assert_eq!((&data["useCache"], &data["cache"]["maxSize"], &data["cache"]["writeThreshold"]), (&json!(false), &json!(7), &json!(100)));
        assert!(data["cache"].get("enabled").is_none());
        // Reading it again changes nothing.
        assert_eq!(migrate_settings(3., data.clone()), data);
        assert_eq!(migrate_settings(3., json!({"enabled":"x","cache":4,"interfaceLanguage":"xx"}))["enabled"], true);
    }
    #[test]
    fn only_allowed_values_are_saved() {
        let mut data = migrate_settings(3., Value::Null);
        for (key, value, why) in [
            ("targetLang", json!("auto"), "targetLanguageAuto"),
            ("sendLang", json!("xx"), "invalidLanguage"),
            ("interfaceLanguage", json!("ja"), "invalidLanguage"),
            ("cache.maxSize", json!(0), "positiveInteger"),
            ("cache.autoSaveInterval", json!(-1), "nonNegativeNumber"),
            ("cache.writeThreshold", json!(0), "positiveNumber"),
            ("cache.cleanupPercentage", json!(1.1), "percentageRange"),
            ("context.receiveMaxMessages", json!(3), "uiContextUnsupported"),
            ("context.receiveMaxMessages", json!(2001), "contextSizeRange"),
            ("thinking.sendMode", json!("high"), "thinkingModeInvalid"),
            ("enabled", json!(1), "valueError"),
            ("nothing", json!(1), "invalidKey"),
            ("endpoints.a", json!(1), "invalidKey"),
        ] {
            let before = data.clone();
            assert_eq!(set(&mut data, key, value).unwrap_err().0, why, "{key}");
            assert_eq!(data, before);
        }
        set(&mut data, "sendMode", json!(false)).unwrap();
        set(&mut data, "sendLang", json!("zh")).unwrap();
        assert_eq!((&data["sendMode"], &data["sendLang"]), (&json!(true), &json!("zh-Hans")));
        set(&mut data, "cache.autoSaveInterval", json!(5000)).unwrap();
        assert_eq!(data["cache"]["autoSaveInterval"], 1440);
        services::choose(&mut data, Way::Receive, "index-translate", "").unwrap();
        set(&mut data, "context.receiveMaxMessages", json!(3)).unwrap();
        assert_eq!(data["context"]["receiveMaxMessages"], 3);
    }
}
