use toolbox_input::{Binding, ALT};
use anyhow::{Context, Result};
use indexmap::{IndexMap, IndexSet};
use serde_json::Value;
pub struct Definition {
    pub data: Value,
    pub hotkeys: IndexMap<String, Vec<Value>>,
    pub bindings: IndexMap<String, Binding>,
    pub skill_keys: IndexMap<String, Vec<u32>>,
    pub skills: IndexMap<String, Vec<Value>>,
    pub repeaters: Vec<Binding>,
    /// Repeaters with options: what they press instead of the held key, and the extra pause in ms.
    pub repeat_as: IndexMap<String, (Binding, u64)>,
    pub toggle: Binding,
    pub use_input: bool,
}
fn actions(value: &Value) -> Vec<Value> {
    if value.is_object() {
        vec![value.clone()]
    } else {
        value.as_array().cloned().unwrap_or_default()
    }
}
fn entries(value: &Value) -> Vec<(String, Value)> {
    let mut entries: Vec<_> = value
        .as_object()
        .map(|value| {
            value
                .iter()
                .map(|(key, value)| (key.clone(), value.clone()))
                .collect()
        })
        .unwrap_or_default();
    entries.sort_by(|(a, _), (b, _)| {
        let index = |key: &str| {
            key.parse::<u32>()
                .ok()
                .filter(|n| *n != u32::MAX && n.to_string() == key)
        };
        match (index(a), index(b)) {
            (Some(a), Some(b)) => a.cmp(&b),
            (Some(_), None) => std::cmp::Ordering::Less,
            (None, Some(_)) => std::cmp::Ordering::Greater,
            _ => std::cmp::Ordering::Equal,
        }
    });
    entries
}
impl Definition {
    pub fn compile(data: Value) -> Result<Self> {
        Self::compile_with_actions(data, true)
    }

    pub(super) fn compile_with_actions(data: Value, macros: bool) -> Result<Self> {
        let mut definition = Self {
            data,
            hotkeys: IndexMap::new(),
            bindings: IndexMap::new(),
            skill_keys: IndexMap::new(),
            skills: IndexMap::new(),
            repeaters: vec![],
            repeat_as: IndexMap::new(),
            toggle: Binding::parse("\\")?,
            use_input: false,
        };
        let mut repeaters = IndexSet::new();
        for (key, hotkey) in entries(&definition.data["hotkeys"]) {
            if hotkey["enabled"] != true || (!macros && !toolbox_plugin::settings::truthy(&hotkey["repeater"])) {
                continue;
            }
            let binding = Binding::parse(&key)?;
            let name = binding.source_name();
            if toolbox_plugin::settings::truthy(&hotkey["repeater"]) {
                definition.add_repeater(&mut repeaters, &binding, &hotkey["repeater"]);
            }
            let on_press = actions(&hotkey["onPress"]);
            if macros && !on_press.is_empty() {
                definition.use_input = true;
                definition
                    .hotkeys
                    .entry(name.clone())
                    .or_default()
                    .extend(on_press);
            }
            definition.bindings.insert(name, binding);
        }
        for (skill, hotkey) in entries(&definition.data["skills"]) {
            // Skill scripts and held-key repeating have independent switches.
            let skill_macros = macros && hotkey["macroEnabled"] != false;
            if hotkey["enabled"] != true {
                // Explicit opt-in without reactivating disabled onPress/onCast scripts.
                if hotkey["repeaterOnly"] == true && toolbox_plugin::settings::truthy(&hotkey["repeater"]) {
                    let binding = Binding::parse(hotkey["key"].as_str().context("Missing skill key")?)?;
                    let name = binding.source_name();
                    definition.add_repeater(&mut repeaters, &binding, &hotkey["repeater"]);
                    definition.bindings.insert(name, binding);
                }
                continue;
            }
            if !skill_macros && !toolbox_plugin::settings::truthy(&hotkey["repeater"]) {
                continue;
            }
            if let Some(key) = hotkey["key"].as_str().filter(|key| !key.is_empty()) {
                let binding = Binding::parse(key)?;
                let name = binding.source_name();
                if let Ok(base) = skill.parse::<u32>() {
                    definition
                        .skill_keys
                        .entry(name.clone())
                        .or_default()
                        .push(base);
                }
                if toolbox_plugin::settings::truthy(&hotkey["repeater"]) {
                    definition.add_repeater(&mut repeaters, &binding, &hotkey["repeater"]);
                }
                let on_press = actions(&hotkey["onPress"]);
                if skill_macros && !on_press.is_empty() {
                    definition.use_input = true;
                    definition
                        .hotkeys
                        .entry(name.clone())
                        .or_default()
                        .extend(on_press);
                }
                definition.bindings.insert(name, binding);
            }
            let on_cast = actions(&hotkey["onCast"]);
            if skill_macros && !on_cast.is_empty() {
                definition.use_input = true;
                definition.skills.entry(skill).or_default().extend(on_cast);
            }
        }
        for name in repeaters {
            definition.repeaters.push(
                definition
                    .bindings
                    .get(&name)
                    .context("Missing repeater binding")?
                    .clone(),
            );
        }
        if toolbox_plugin::settings::truthy(&definition.data["toggleRepeaterKey"]) {
            definition.toggle = Binding::parse(
                definition.data["toggleRepeaterKey"]
                    .as_str()
                    .context("Repeater toggle must be a key string")?,
            )?;
        }
        Ok(definition)
    }
    /// `true`, or `{"key": what to press instead, "interval": extra pause in ms}`. The first one
    /// of a key counts, so a hotkey goes before a skill. One with wrong options is left out.
    fn add_repeater(&mut self, repeaters: &mut IndexSet<String>, held: &Binding, options: &Value) {
        let name = held.source_name();
        if repeaters.contains(&name) {
            return;
        }
        if options.is_object() {
            let target = match &options["key"] {
                Value::Null => Some(held.clone()),
                key => key.as_str().and_then(|key| Binding::parse(key.trim()).ok()),
            };
            let interval = match &options["interval"] {
                Value::Null => Some(0),
                interval => interval.as_u64().filter(|ms| *ms <= i32::MAX as u64),
            };
            let (Some(target), Some(interval)) = (target, interval) else {
                return;
            };
            self.repeat_as.insert(name.clone(), (target, interval));
        }
        repeaters.insert(name);
    }
    /// Every key that is listened to or pressed.
    fn keys(&self) -> impl Iterator<Item = Binding> + '_ {
        let pressed = self.hotkeys.values().chain(self.skills.values()).flatten().filter_map(|action| self.key_for(action).ok().flatten());
        let held = self.bindings.values().chain(self.repeat_as.values().map(|(target, _)| target)).chain([&self.toggle]);
        held.cloned().chain(pressed)
    }
    pub fn uses_mouse(&self) -> bool {
        self.keys().any(|binding| binding.key.is_mouse())
    }
    /// Whether Alt is part of one of the player's keys.
    pub fn uses_alt(&self) -> bool {
        self.bindings.values().any(|binding| binding.modifiers & ALT != 0 || matches!(binding.key.code, 18 | 164 | 165))
    }
    pub fn key_for(&self, action: &Value) -> Result<Option<Binding>> {
        let key = if toolbox_plugin::settings::truthy(&action["skill"]) {
            let skill = action["skill"]
                .as_str()
                .map(str::to_owned)
                .unwrap_or_else(|| {
                    action["skill"]
                        .as_f64()
                        .map(toolbox_plugin::js_number::display)
                        .unwrap_or_else(|| action["skill"].to_string())
                });
            self.data["skills"][skill]
                .get("key")
                .cloned()
                .unwrap_or(Value::Null)
        } else {
            action["key"].clone()
        };
        if !toolbox_plugin::settings::truthy(&key) {
            return Ok(None);
        }
        Ok(Some(Binding::parse(
            key.as_str().context("Macro action key must be a string")?,
        )?))
    }
}
