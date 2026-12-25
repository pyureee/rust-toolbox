//! Whether and how much a model thinks before it answers. `data/thinking.json` knows which models
//! can do that, and what each service calls it.
use crate::services::{Provider, Service};
use anyhow::{bail, Result};
use regex::{Regex, RegexBuilder};
use serde_json::{json, Map, Value};
use std::{
    collections::HashMap,
    sync::LazyLock,
};

pub const DEFAULT: &str = "default";

struct Rules {
    file: Value,
    /// Model names that are written out, and the rule they belong to.
    models: HashMap<String, usize>,
    patterns: Vec<Vec<Regex>>,
    hosts: Vec<Vec<Regex>>,
}
fn list(value: &Value) -> impl Iterator<Item = &Value> {
    value.as_array().into_iter().flatten()
}
fn texts(value: &Value) -> impl Iterator<Item = &str> {
    list(value).filter_map(Value::as_str)
}
fn patterns(value: &Value) -> Vec<Regex> {
    texts(value)
        .map(|pattern| RegexBuilder::new(pattern).case_insensitive(true).build().expect("The thinking patterns are valid"))
        .collect()
}
static RULES: LazyLock<Rules> = LazyLock::new(|| {
    let file: Value = serde_json::from_str(include_str!("../data/thinking.json")).expect("thinking.json is valid");
    let mut models = HashMap::new();
    for (at, rule) in list(&file["rules"]).enumerate() {
        for model in texts(&rule["models"]) {
            models.entry(model_name(model)).or_insert(at);
        }
    }
    let patterns_of = |key: &str, field: &str| list(&file[key]).map(|item| patterns(&item[field])).collect();
    Rules { models, patterns: patterns_of("rules", "patterns"), hosts: patterns_of("interfaces", "hostPatterns"), file }
});
fn model_name(model: &str) -> String {
    model.trim().to_lowercase().rsplit('/').next().unwrap_or_default().to_owned()
}
fn rule(model: &str) -> Option<&'static Value> {
    let name = model_name(model);
    let at = RULES.models.get(&name).copied().or_else(|| {
        let fits = |patterns: &Vec<Regex>| patterns.iter().any(|pattern| pattern.is_match(&name));
        (!name.is_empty()).then(|| RULES.patterns.iter().position(fits)).flatten()
    })?;
    RULES.file["rules"].get(at)
}
/// The kind of service behind an address, if it is a known one.
fn interface(url: &str) -> Option<&'static Value> {
    let host = reqwest::Url::parse(url).ok()?.host_str()?.to_lowercase();
    let all = RULES.file["interfaces"].as_array()?;
    let named = |item: &&Value| texts(&item["hosts"]).any(|known| known.eq_ignore_ascii_case(&host));
    all.iter().find(named).or_else(|| {
        let at = RULES.hosts.iter().position(|patterns| patterns.iter().any(|pattern| pattern.is_match(&host)))?;
        all.get(at)
    })
}

/// What can be chosen for a model at a service.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Choice {
    /// Whether this model is known at all.
    pub known: bool,
    pub options: Vec<String>,
    /// The chosen one, or the default if it can't be used.
    pub mode: String,
    /// A text of the mod about it, or nothing.
    pub note: String,
    control: Option<Map<String, Value>>,
}
pub fn choice(service: &Service, model: &str, mode: &str) -> Choice {
    let none = |note: &str| Choice { mode: DEFAULT.into(), note: note.into(), ..Choice::default() };
    match service.provider {
        Provider::DeepL => return none("thinkingInterfaceUnsupportedNote"),
        Provider::Ai => {}
        _ => return none(""),
    }
    let Some(rule) = rule(model) else { return none("") };
    let asked = Some(mode.trim().to_lowercase()).filter(|mode| !mode.is_empty()).unwrap_or_else(|| DEFAULT.into());
    let fixed = || Choice {
        known: true,
        options: vec![DEFAULT.into()],
        ..none(if asked == DEFAULT { "thinkingInterfaceUnsupportedNote" } else { "thinkingModeUnsupportedNote" })
    };
    let api = interface(&service.url);
    let own = api.and_then(|api| rule["overrides"].get(api["id"].as_str()?));
    if let Some(api) = api {
        let native = api["id"] == rule["interface"]
            && api["families"].as_array().is_none_or(|families| families.contains(&rule["family"]));
        if !native && own.is_none() {
            return fixed();
        }
    }
    // The way of a service replaces the maker's; only what is set for both comes before it.
    let mut control = rule.as_object().cloned().unwrap_or_default();
    if let Some(own) = own {
        if let Some(name) = own["profile"].as_str() {
            let Some(profile) = RULES.file["profiles"][name].as_object() else { return fixed() };
            control.extend(profile.clone());
        }
        control.extend(own.as_object().cloned().unwrap_or_default());
    }
    let field = |name: &str| control.get(name).unwrap_or(&Value::Null);
    let mut options = vec![DEFAULT.to_owned()];
    for option in texts(field("options")) {
        if !options.iter().any(|known| known == option) && field("parameters")[option].is_object() {
            options.push(option.into());
        }
    }
    let can = options.contains(&asked);
    Choice {
        known: true,
        note: if can { field("note").as_str().unwrap_or_default().into() } else { "thinkingModeUnsupportedNote".into() },
        mode: if can { asked } else { DEFAULT.into() },
        options,
        control: Some(control),
    }
}

fn read<'a>(body: &'a Value, path: &str) -> Option<&'a Value> {
    path.split('.').try_fold(body, |value, part| value.as_object()?.get(part))
}
fn set(body: &mut Value, path: &str, value: &Value) {
    let (parents, leaf) = path.rsplit_once('.').unwrap_or(("", path));
    let mut at = body;
    for part in parents.split('.').filter(|part| !part.is_empty()) {
        let next = &mut at[part];
        if !next.is_object() {
            *next = json!({});
        }
        at = next;
    }
    at[leaf] = value.clone();
}
/// Takes a value out, and what it was in if nothing else is left there.
fn take(body: &mut Value, path: &str) {
    let Some(map) = body.as_object_mut() else { return };
    let Some((first, rest)) = path.split_once('.') else {
        map.shift_remove(path);
        return;
    };
    let Some(inner) = map.get_mut(first) else { return };
    let had = read(inner, rest).is_some();
    take(inner, rest);
    if had && inner.as_object().is_some_and(Map::is_empty) {
        map.shift_remove(first);
    }
}
fn thinks(body: &Value, control: &Map<String, Value>) -> bool {
    let empty = Map::new();
    let of = |option: &Value| option.as_object().cloned().unwrap_or_default();
    let options = control.get("parameters").and_then(Value::as_object).unwrap_or(&empty);
    let matches = |values: &Map<String, Value>| {
        !values.is_empty() && values.iter().all(|(path, value)| read(body, path) == Some(value))
    };
    let off = options.get("off").map(of).unwrap_or_default();
    if matches(&off) {
        return false;
    }
    let on = options.iter().filter(|(name, _)| !matches!(name.as_str(), DEFAULT | "off")).any(|(_, values)| {
        let values = of(values);
        // What both ways set tells them apart, whatever budget it has.
        let shared: Map<_, _> = values.iter().filter(|(path, _)| off.contains_key(*path)).map(|(a, b)| (a.clone(), b.clone())).collect();
        matches(if shared.is_empty() { &values } else { &shared })
    });
    on || control.get("defaultThinking") == Some(&Value::Bool(true))
}
/// Thinking uses up a part of the longest answer, so that has to be long enough.
fn leave_room(body: &mut Value, limit: &Value, mode: &str) -> Result<()> {
    if !texts(&limit["options"]).any(|option| option == mode) {
        return Ok(());
    }
    let least = limit["minimumExclusive"].as_i64().unwrap_or_default();
    let mut found = false;
    for field in texts(&limit["fields"]) {
        let Some(value) = read(body, field) else { continue };
        found = true;
        if value.as_i64().is_none_or(|value| value <= least) {
            bail!("Thinking budget requires {field} to be an integer greater than {least}");
        }
    }
    if let Some(field) = limit["defaultField"].as_str().filter(|_| !found) {
        set(body, field, &limit["defaultValue"]);
    }
    Ok(())
}
/// Changes a request so that the model thinks as chosen.
pub fn apply(mut body: Value, service: &Service, model: &str, mode: &str) -> Result<Value> {
    let choice = choice(service, model, mode);
    let Some(control) = choice.control else { return Ok(body) };
    let field = |name: &str| control.get(name).unwrap_or(&Value::Null);
    let thinks = if choice.mode == DEFAULT { thinks(&body, &control) } else { choice.mode != "off" };
    if choice.mode != DEFAULT {
        texts(field("clearPaths")).for_each(|path| take(&mut body, path));
        for (path, value) in field("parameters")[&choice.mode].as_object().into_iter().flatten() {
            set(&mut body, path, value);
        }
        leave_room(&mut body, field("outputLimit"), &choice.mode)?;
    }
    texts(field("omitAlways")).for_each(|path| take(&mut body, path));
    if thinks {
        texts(field("omitWhenThinking")).for_each(|path| take(&mut body, path));
    }
    for (there, paths) in field("omitWhenPresent").as_object().into_iter().flatten() {
        if read(&body, there).is_some() {
            texts(paths).for_each(|path| take(&mut body, path));
        }
    }
    Ok(body)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(url: &str) -> Service {
        Service { url: url.into(), ..Service::custom("mine", Provider::Ai) }
    }
    #[test]
    fn each_service_gets_its_own_words_for_thinking() -> Result<()> {
        let body = || json!({"model":"m","temperature":1});
        let claude = "anthropic/claude-sonnet-4.5";
        let own = at("https://api.anthropic.com/v1");
        let on = apply(body(), &own, claude, "on")?;
        assert_eq!(on, json!({"model":"m","thinking":{"type":"enabled","budget_tokens":1024},"max_tokens":4096}));
        assert_eq!(apply(body(), &own, claude, "off")?["thinking"], json!({"type":"disabled"}));
        assert_eq!(apply(body(), &own, claude, "default")?, body());
        let router = at("https://openrouter.ai/api/v1");
        assert_eq!(apply(body(), &router, claude, "on")?["reasoning"], json!({"enabled":true}));
        // A limit that is too small is an error, not a silent change.
        assert!(apply(json!({"max_tokens":100}), &own, claude, "on").is_err());
        // What the user set by hand counts as well.
        let manual = apply(json!({"temperature":1,"thinking":{"type":"enabled","budget_tokens":9000}}), &own, claude, "default")?;
        assert_eq!(manual, json!({"thinking":{"type":"enabled","budget_tokens":9000}}));
        Ok(())
    }
    #[test]
    fn unknown_models_and_modes_change_nothing() {
        let service = at("https://api.example.com/v1");
        assert!(!choice(&service, "my-model", "high").known);
        let known = choice(&service, "claude-sonnet-4-5", "max");
        assert_eq!((known.mode.as_str(), known.note.as_str()), (DEFAULT, "thinkingModeUnsupportedNote"));
        assert_eq!(known.options, ["default", "off", "on"]);
        assert_eq!(choice(&Service::custom("d", Provider::DeepL), "claude-sonnet-4-5", "on").options, Vec::<String>::new());
    }
    #[test]
    fn values_are_taken_out_with_what_they_leave_empty() {
        let mut body = json!({"a":{"b":{"c":1}},"d":{"e":1,"f":2}});
        take(&mut body, "a.b.c");
        take(&mut body, "d.e");
        take(&mut body, "d.x.y");
        assert_eq!(body, json!({"d":{"f":2}}));
    }
    #[test]
    fn every_pattern_in_the_file_works() {
        assert!(RULES.patterns.len() > 40);
        assert!(RULES.file["rules"].as_array().unwrap().iter().all(|rule| rule["parameters"].is_object() || rule["options"].is_array()));
    }
}
