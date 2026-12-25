use super::*;
mod actions;
use crate::macro_maker::definition::Definition;
use std::collections::BTreeMap;
use std::sync::LazyLock;

// Base skill IDs from the bundled skill tables and original class macro comments.
// Class availability and user-defined bindings always come from the active profile.
pub(super) static NAMES: LazyLock<BTreeMap<String, BTreeMap<u32, String>>> = LazyLock::new(|| {
    serde_json::from_str(crate::macro_maker::SKILL_NAMES).unwrap()
});

/// Maps a TERA job index (`(templateId - 10101) % 100`) to its Macro Maker profile name.
pub(super) fn class_for_job(job: u32) -> Option<&'static str> {
    const CLASSES: [&str; 13] = [
        "Warrior",
        "Lancer",
        "Slayer",
        "Berserker",
        "Sorcerer",
        "Archer",
        "Priest",
        "Mystic",
        "Reaper",
        "Gunner",
        "Brawler",
        "Ninja",
        "Valkyrie",
    ];
    CLASSES.get(job as usize).copied()
}

// Existing combat-only profiles already ignore the toggle key at runtime.
// Materialize that choice before editing so leaving combat mode cannot enable a key.
pub(super) fn normalize_options(config: &mut Value) {
    let options = config.as_object_mut().unwrap();
    options.entry("repeaterEnabled").or_insert(json!(true));
    options
        .entry("repeaterOnlyInCombat")
        .or_insert(json!(false));
    options
        .entry("toggleRepeaterKeyEnabled")
        .or_insert(json!(true));
    if config["repeaterOnlyInCombat"] == true {
        config["toggleRepeaterKeyEnabled"] = json!(false);
    }
}

impl Controller {
    pub fn macro_classes(&self) -> Vec<String> {
        NAMES
            .keys()
            .filter(|class| self.macro_path(class).is_ok())
            .cloned()
            .collect()
    }

    fn macro_path(&self, class: &str) -> Result<PathBuf> {
        anyhow::ensure!(NAMES.contains_key(class), "Unknown class");
        let dir = self.root.join("modules/macro-maker/macros");
        let path = dir.join(format!("{class}.json"));
        anyhow::ensure!(
            path.is_file() && path.canonicalize()?.starts_with(dir.canonicalize()?),
            "Class macro unavailable"
        );
        Ok(path)
    }

    pub fn macro_fields(&self, class: &str) -> Result<Value> {
        let doc = Self::read_separate_mod_config(&self.macro_path(class)?)?;
        let skills = doc["skills"].as_object().context("Missing class skills")?;
        let mut names = NAMES[class].clone();
        for key in skills.keys() {
            if let Ok(id) = key.parse::<u32>() {
                names.entry(id).or_insert_with(|| format!("Skill {id}"));
            }
        }
        let mut fields = json!({
            "macro.enabled": doc["enabled"] == true,
            "macro.toggle": doc["toggleRepeaterKey"].as_str().unwrap_or("\\"),
            "macro.names": names,
            // Saved macros that cannot run while the class switch is off.
            "macro.idle": doc["enabled"] != true && has_macros(&doc)
        });
        for id in names.keys() {
            let skill = &doc["skills"][id.to_string()];
            let actions = actions::rows(skill);
            fields[format!("macro.active.{id}")] = json!(
                skill["macroEnabled"] != false
                    && (skill["enabled"] == true || actions.as_array().unwrap().is_empty())
            );
            fields[format!("macro.actions.{id}")] = actions;
            fields[format!("macro.key.{id}")] = json!(skill["key"].as_str().unwrap_or_default());
            fields[format!("macro.repeat.{id}")] = json!(
                (skill["enabled"] == true || skill["repeaterOnly"] == true)
                    && skill["repeater"] == true
            );
        }
        Ok(fields)
    }

    pub fn set_macro_field(&mut self, class: &str, field: &str, value: Value) -> Result<Value> {
        anyhow::ensure!(
            self.profile.modules.iter().any(|m| m.id == "macro-maker"),
            "Macro Maker unavailable"
        );
        let _lock = if self.engine.is_none() {
            Some(crate::desktop::lock(&self.root)?)
        } else {
            None
        };
        let path = self.macro_path(class)?;
        let mut doc = Self::read_separate_mod_config(&path)?;
        match field {
            "macro.enabled" if value.is_boolean() => doc["enabled"] = value,
            "macro.toggle" => {
                anyhow::ensure!(
                    self.read_settings("macro-maker")?["toggleRepeaterKeyEnabled"] != false,
                    "Enable the repeater toggle key before editing it."
                );
                doc["toggleRepeaterKey"] = binding(&value)?;
            }
            _ => {
                let (kind, id) = field.rsplit_once('.').context("Invalid skill field")?;
                let base = id.parse::<u32>()?;
                let first_macro = !has_macros(&doc);
                let mut enable_class = false;
                let skills = doc["skills"]
                    .as_object_mut()
                    .context("Missing class skills")?;
                anyhow::ensure!(
                    NAMES[class].contains_key(&base) || skills.contains_key(id),
                    "Unknown skill"
                );
                let skill = skills.entry(id).or_insert(json!(false));
                if *skill == false || skill.is_null() {
                    *skill = json!({"enabled":false,"repeater":false});
                }
                anyhow::ensure!(skill.is_object(), "Unsupported skill definition");
                match kind {
                    "macro.active" if value.is_boolean() => {
                        if value == true && skill["enabled"] != true {
                            actions::enable_skill(skill);
                        }
                        skill["macroEnabled"] = value;
                    }
                    "macro.actions" => {
                        actions::edit(skill, &value)?;
                        // The first macro of a class would otherwise be saved but never run.
                        if first_macro && !actions::rows(skill).as_array().unwrap().is_empty() {
                            enable_class = true;
                        }
                    }
                    "macro.key" => skill["key"] = binding(&value)?,
                    "macro.bind" | "macro.repeat" if kind == "macro.bind" || value.is_boolean() => {
                        // Validate and save the first key and its enabled flag together.
                        let value = if kind == "macro.bind" {
                            skill["key"] = binding(&value)?;
                            json!(true)
                        } else {
                            value
                        };
                        if value == true {
                            anyhow::ensure!(
                                skill["key"].as_str().is_some_and(|s| !s.is_empty()),
                                "Set the in-game key first."
                            );
                            // A repeater edit must never opt this skill into macro actions.
                            if skill["enabled"] != true {
                                skill["repeaterOnly"] = json!(true);
                            }
                        }
                        skill["repeater"] = value;
                    }
                    _ => anyhow::bail!("Unknown skill setting"),
                }
                if enable_class {
                    doc["enabled"] = json!(true);
                }
            }
        }
        Definition::compile(doc.clone())?;
        crate::desktop::write_json(&path, &doc)?;
        if let Some(engine) = &self.engine {
            engine.settings.request_macro_config_reload();
        }
        self.macro_fields(class)
    }
}

/// Whether the class file has any scripted action, on skills or on plain hotkeys.
fn has_macros(doc: &Value) -> bool {
    ["skills", "hotkeys"].iter().any(|group| {
        doc[*group]
            .as_object()
            .is_some_and(|entries| entries.values().any(|entry| actions::rows(entry) != json!([])))
    })
}

fn binding(value: &Value) -> Result<Value> {
    let key = value.as_str().context("Expected a key")?.trim();
    crate::input::Binding::parse(key)?;
    Ok(json!(key))
}
