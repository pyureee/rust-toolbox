//! The mod's two languages. The Russian text is the key, like in the original.
use super::words::ENGLISH;
use std::{collections::HashMap, fmt::Display, sync::OnceLock};

/// Code and own name of each language.
pub const LANGUAGES: [(&str, &str); 2] = [("ru", "Русский"), ("en", "English")];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Language {
    Russian,
    English,
}
impl Language {
    pub fn of(code: Option<&str>) -> Self {
        if code == Some("en") { Self::English } else { Self::Russian }
    }
    /// The text in this language.
    pub fn text<'a>(self, key: &'a str) -> &'a str {
        static WORDS: OnceLock<HashMap<&str, &str>> = OnceLock::new();
        if self == Self::Russian {
            return key;
        }
        WORDS.get_or_init(|| ENGLISH.iter().copied().collect()).get(key).copied().unwrap_or(key)
    }
    /// The same, with every `{name}` replaced.
    pub fn fill(self, key: &str, values: &[(&str, &dyn Display)]) -> String {
        let text = self.text(key);
        let mut filled = String::with_capacity(text.len());
        let mut rest = text;
        while let Some(start) = rest.find('{') {
            filled.push_str(&rest[..start]);
            rest = &rest[start..];
            let value = rest.find('}').and_then(|end| {
                let (_, value) = values.iter().find(|(name, _)| *name == &rest[1..end])?;
                Some((end + 1, value))
            });
            let taken = match value {
                Some((end, value)) => {
                    filled.push_str(&value.to_string());
                    end
                }
                None => {
                    filled.push('{');
                    1
                }
            };
            rest = &rest[taken..];
        }
        filled + rest
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn texts_are_filled_once_and_unknown_ones_stay() {
        let english = Language::English;
        assert_eq!(english.fill("Пресет «{name}» сохранён.", &[("name", &"{name}")]), "Preset \"{name}\" saved.");
        assert_eq!(Language::Russian.fill("{part}: ок ({n})", &[("part", &"а"), ("n", &2)]), "а: ок (2)");
        assert_eq!(english.text("нет такого"), "нет такого");
        assert_eq!(english.fill("{a} {", &[]), "{a} {");
    }
    /// A text with a typo in its key would show up in Russian.
    #[test]
    fn every_russian_text_in_the_code_has_an_english_one() {
        let folder = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let gui = folder.join("../../crates/toolbox-native-gui/src/preset_switch");
        let (own, engine) = (folder.join("src"), folder.join("src/engine"));
        let mut missing = Vec::new();
        for file in [own, engine, gui].iter().filter_map(|folder| std::fs::read_dir(folder).ok()).flatten() {
            let path = file.unwrap().path();
            if path.file_name().is_some_and(|name| name == "words.rs") || path.is_dir() {
                continue;
            }
            let code = std::fs::read_to_string(&path).unwrap();
            let code = code.split("#[cfg(test)]").next().unwrap();
            for line in code.lines().filter(|line| !line.trim_start().starts_with("//")) {
                for text in line.split('"').skip(1).step_by(2) {
                    let russian = text.chars().any(|letter| ('а'..='я').contains(&letter) || ('А'..='Я').contains(&letter));
                    if russian && !ENGLISH.iter().any(|(key, _)| *key == text) {
                        missing.push(format!("{}: {text}", path.file_name().unwrap().to_string_lossy()));
                    }
                }
            }
        }
        let names = ["text.rs: Русский", "commands.rs: ", "view.rs: танк", "view.rs: дд", "view.rs: дпс"];
        missing.retain(|text| !names.iter().any(|known| text.starts_with(known)));
        assert_eq!(missing, Vec::<String>::new());
    }
}
