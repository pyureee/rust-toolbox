//! What the settings page can change, saved the same way as the in-game Guide menu.
use super::{data, speech::Speech, system_culture};
use anyhow::{ensure, Context as _, Result};
use serde_json::{json, Value};

pub const VOLUMES: [u8; 4] = [25, 50, 75, 100];
/// (chat command, name, shown color)
pub const COLORS: [(&str, &str, u32); 13] = [
    ("cr", "Red", 0xff0000),
    ("co", "Orange", 0xff7700),
    ("cy", "Yellow", 0xffff00),
    ("cg", "Green", 0x00ff00),
    ("clb", "Light Blue", 0x00ffff),
    ("cb", "Blue", 0x0077ff),
    ("cdb", "Dark Blue", 0x2727ff),
    ("cv", "Violet", 0x7700ff),
    ("cp", "Pink", 0xff00ff),
    ("clp", "Light Pink", 0xff77ff),
    ("cw", "White", 0xffffff),
    ("cgr", "Gray", 0x777777),
    ("cbl", "Black", 0x000000),
];
pub const LANGUAGES: [(&str, &str); 3] =
    [("auto", "Automatic"), ("en", "English"), ("ru", "Русский")];

#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    /// `lNotice`, `gNotice`, `spawnObject` or `stream`.
    Switch(&'static str, bool),
    Speak(bool),
    Gender(&'static str),
    Speed(u8),
    Volume(u8),
    Color(&'static str),
    Language(&'static str),
    /// `verbose` or `spawnObject`, for every dungeon in the list.
    Dungeons(&'static str, Vec<String>, bool),
}

/// The saved text for one message color.
pub fn color(command: &str) -> &'static str {
    data()["colors"][command].as_str().unwrap_or_default()
}

/// The guides' names, so that the page doesn't need the guides.
static DUNGEONS: std::sync::LazyLock<indexmap::IndexMap<String, String>> = std::sync::LazyLock::new(|| {
    serde_json::from_str(include_str!("../assets/dungeons.json")).expect("dungeons.json is valid")
});
/// Every dungeon that has a guide, with its built-in name.
pub fn dungeons() -> impl Iterator<Item = (&'static str, &'static str)> {
    DUNGEONS.iter().map(|(id, title)| (id.as_str(), title.as_str()))
}

pub fn apply(cfg: &mut Value, action: &Action) -> Result<()> {
    match action {
        Action::Switch(key, on) => {
            ensure!(cfg[*key].is_boolean(), "This setting is missing from the saved file");
            cfg[*key] = json!(on);
        }
        Action::Speak(on) => cfg["speech"]["enabled"] = json!(on),
        Action::Gender(gender) => cfg["speech"]["gender"] = json!(gender),
        Action::Speed(speed) => cfg["speech"]["rate"] = json!(speed),
        Action::Volume(volume) => cfg["speech"]["volume"] = json!(volume),
        Action::Color(command) => cfg["cc"] = json!([color(command)]),
        Action::Language(language) => cfg["language"] = json!(language),
        Action::Dungeons(key, ids, on) => {
            if !cfg["dungeons"].is_object() {
                cfg["dungeons"] = json!({});
            }
            for id in ids {
                let (_, title) = dungeons().find(|(known, _)| known == id).context("Unknown dungeon")?;
                let row = &mut cfg["dungeons"][id.as_str()];
                if !row.is_object() {
                    *row = json!({"name": title, "verbose": true, "spawnObject": true});
                }
                row[*key] = json!(on);
            }
        }
    }
    Ok(())
}

fn language(cfg: &Value) -> String {
    match cfg["language"].as_str() {
        Some(language) if !language.is_empty() && language != "auto" => language.into(),
        _ => system_culture().split('-').next().unwrap_or("en").into(),
    }
}

/// Lets the settings page play the same voice test as the in-game menu.
pub struct Voice(Speech);
impl Voice {
    pub fn new(audible: bool) -> Self {
        Self(Speech::new(audible))
    }
    /// Whether Windows has both a female and a male voice for the chosen language.
    pub fn has_both(&self, cfg: &Value) -> bool {
        let voices = self.0.voices(&language(cfg));
        voices["male"].is_string() && voices["female"].is_string()
    }
    pub fn test(&self, cfg: &Value) {
        let language = language(cfg);
        let strings = &data()["languages"];
        let text = strings[&language]["voicetest"]
            .as_str()
            .or_else(|| strings["en"]["voicetest"].as_str())
            .unwrap_or_default();
        self.0.say(text, &cfg["speech"], &language);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_color_and_language_matches_the_guide() {
        for (command, name, shown) in COLORS {
            assert_eq!(color(command), format!("</font><font color=\"#{shown:06x}\">"), "{name}");
        }
        for (language, _) in &LANGUAGES[1..] {
            assert!(data()["languages"][*language].is_object(), "{language}");
        }
    }

    #[test]
    fn dungeons_are_places_and_new_ones_keep_their_name() {
        let ids: Vec<_> = dungeons().map(|(id, _)| id).collect();
        assert!(ids.len() > 90 && ids.contains(&"9034") && !ids.contains(&"9034_asura"));
        assert!(dungeons().all(|(_, title)| !title.trim().is_empty()));
        let mut cfg = json!({"dungeons":{"3101":{"name":"Vault","verbose":true,"spawnObject":true,"extra":1}}});
        apply(&mut cfg, &Action::Dungeons("verbose", vec!["3101".into(), "3102".into()], false)).unwrap();
        assert_eq!(cfg["dungeons"]["3101"], json!({"name":"Vault","verbose":false,"spawnObject":true,"extra":1}));
        assert_eq!(cfg["dungeons"]["3102"], json!({"name":"Draakon Arena","verbose":false,"spawnObject":true}));
        assert!(apply(&mut cfg, &Action::Dungeons("verbose", vec!["1".into()], false)).is_err());
    }
}
