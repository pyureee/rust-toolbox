//! Language codes, chat texts and the mod's own words in each interface language.
use crate::AUTO;
use regex::{Captures, Regex};
use serde_json::{Map, Value};
use std::{
    collections::HashMap,
    sync::{LazyLock, OnceLock},
};

/// Older names for Chinese.
pub fn code(language: &str) -> &str {
    match language {
        "zh" => "zh-Hans",
        "zh-TW" => "zh-Hant",
        other => other,
    }
}
pub fn is_chinese(language: &str) -> bool {
    matches!(code(language), "zh-Hans" | "zh-Hant")
}

/// What is left of a chat message without the game's markup.
pub fn plain(message: &str) -> String {
    static TAGS: LazyLock<Regex> = LazyLock::new(|| Regex::new("<(.+?)>|&rt;|&lt;|&gt;").unwrap());
    TAGS.replace_all(message, "").trim_end().to_owned()
}
/// The text without tags and entities, to see how a message ends.
pub fn shown(message: &str) -> String {
    static TAGS: LazyLock<Regex> = LazyLock::new(|| Regex::new("<[^>]*>").unwrap());
    static ENTITIES: LazyLock<Regex> = LazyLock::new(|| Regex::new("(?i)&[a-z]+;").unwrap());
    ENTITIES.replace_all(&TAGS.replace_all(message, ""), "").into_owned()
}
/// Only letters that the North American game can show.
pub fn plain_letters(text: &str) -> String {
    static TABLE: LazyLock<HashMap<char, &str>> = LazyLock::new(|| {
        include_str!("../data/plain-letters.txt")
            .lines()
            .filter_map(|line| {
                let (from, to) = line.split_once('\t')?;
                Some((from.chars().next()?, to))
            })
            .collect()
    });
    let mut out = String::with_capacity(text.len());
    for letter in text.chars() {
        match TABLE.get(&letter) {
            Some(plain) => out.extend(plain.chars().filter(char::is_ascii)),
            None if letter.is_ascii() => out.push(letter),
            None => {}
        }
    }
    out.trim_end().to_owned()
}

pub fn escape_html(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for letter in text.chars() {
        match letter {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            other => out.push(other),
        }
    }
    out
}
pub fn decode_html(text: &str) -> String {
    static ENTITY: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)&(#x[\da-f]+|#[0-9]+|amp|lt|gt|quot|apos|nbsp);").unwrap());
    ENTITY
        .replace_all(text, |found: &Captures| {
            let name = found[1].to_lowercase();
            let letter = match name.as_str() {
                "amp" => Some('&'),
                "lt" => Some('<'),
                "gt" => Some('>'),
                "quot" => Some('"'),
                "apos" => Some('\''),
                "nbsp" => Some('\u{a0}'),
                number => match number.strip_prefix("#x") {
                    Some(hex) => u32::from_str_radix(hex, 16),
                    None => number[1..].parse(),
                }
                .ok()
                .filter(|number| *number != 0)
                .and_then(char::from_u32),
            };
            letter.map_or_else(|| found[0].to_owned(), String::from)
        })
        .into_owned()
}

/// The name of a model, short enough for a chat line.
pub fn short_model(model: &str) -> String {
    static ENDINGS: LazyLock<[Regex; 6]> = LazyLock::new(|| {
        ["(?i)-chat$", "(?i)-turbo$", "(?i)-latest$", r"-[0-9]{4}-[0-9]{2}-[0-9]{2}$", "-[0-9]{8}$", "-[0-9]{4}$"]
            .map(|ending| Regex::new(ending).unwrap())
    });
    const MOST: usize = 18;
    if model.is_empty() {
        return "Google".into();
    }
    let mut name = model.rsplit('/').next().unwrap_or_default().to_owned();
    for ending in ENDINGS.iter() {
        name = ending.replace(&name, "").into_owned();
    }
    if name.chars().count() > MOST {
        name = name.chars().take(MOST - 2).chain("..".chars()).collect();
    }
    name
}

/// The languages that the mod's own chat lines come in.
pub const INTERFACE: [(&str, &str); 7] = [
    ("en", "English"),
    ("zh-Hans", "简体中文"),
    ("zh-Hant", "繁體中文"),
    ("de", "Deutsch"),
    ("es", "Español"),
    ("fr", "Français"),
    ("ru", "Русский"),
];
fn words(language: &str) -> &'static Map<String, Value> {
    static WORDS: [OnceLock<Map<String, Value>>; 7] = [const { OnceLock::new() }; 7];
    let at = INTERFACE.iter().position(|(known, _)| *known == language).unwrap_or(0);
    WORDS[at].get_or_init(|| {
        serde_json::from_str(match at {
            1 => include_str!("../data/lang/zh-Hans.json"),
            2 => include_str!("../data/lang/zh-Hant.json"),
            3 => include_str!("../data/lang/de.json"),
            4 => include_str!("../data/lang/es.json"),
            5 => include_str!("../data/lang/fr.json"),
            6 => include_str!("../data/lang/ru.json"),
            _ => include_str!("../data/lang/en.json"),
        })
        .expect("The texts of the mod are valid")
    })
}
/// One of the mod's texts, with `{0}`, `{1}`… filled in.
pub fn say(language: &str, key: &str, blanks: &[&str]) -> String {
    static BLANK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\{([0-9]+)\}").unwrap());
    let find = |language| words(language).get(key).and_then(Value::as_str).filter(|text| !text.is_empty());
    let text = find(language).or_else(|| find("en")).unwrap_or(key);
    BLANK
        .replace_all(text, |found: &Captures| {
            let blank = found[1].parse::<usize>().ok().and_then(|at| blanks.get(at));
            blank.map_or_else(|| found[0].to_owned(), |blank| (*blank).to_owned())
        })
        .into_owned()
}

/// Named as Google Translate wants it.
pub fn google_code(language: &str) -> &str {
    match code(language) {
        "zh-Hans" => "zh",
        "zh-Hant" => "zh-TW",
        other => other,
    }
}
/// `None` for a language that is found out from the text.
pub fn given(language: &str) -> Option<&str> {
    Some(code(language)).filter(|language| *language != AUTO)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn markup_is_taken_off() {
        assert_eq!(plain("<FONT>hi &lt;there&gt;</FONT>  "), "hi there");
        assert_eq!(shown("<FONT COLOR=\"#fff\">hi #</FONT>&nbsp;"), "hi #");
        assert_eq!(decode_html("&lt;b&gt; &#39;x&#x27; &amp;amp; &#0; &#xD800; &bad;"), "<b> 'x' &amp; &#0; &#xD800; &bad;");
        assert_eq!(decode_html(&escape_html("a<b> & \"c\" 'd'")), "a<b> & \"c\" 'd'");
        assert_eq!(plain_letters("Привет, naïve Æ 你好 "), "Privet, naive AE");
        assert_eq!(plain_letters("ночь"), "noch'");
    }
    #[test]
    fn model_names_get_short() {
        for (long, short) in [
            ("", "Google"),
            ("Google", "Google"),
            ("moonshotai/kimi-k2-instruct", "kimi-k2-instruct"),
            ("openai/gpt-4o-mini-2024-07-18", "gpt-4o-mini"),
            ("deepseek-chat", "deepseek"),
            ("claude-3-5-haiku-20241022", "claude-3-5-haiku"),
            ("Index-Translate-35B-A3B", "Index-Translate-.."),
        ] {
            assert_eq!(short_model(long), short);
        }
    }
    #[test]
    fn texts_fall_back_to_english_and_every_language_has_them_all() {
        assert_eq!(say("en", "translationSendFailed", &["hello {1}", "Bad"]), "Message not sent: hello {1} (Bad)");
        assert_ne!(say("de", "translationSendFailed", &["a", "b"]), say("en", "translationSendFailed", &["a", "b"]));
        assert_eq!(say("xx", "rateLimitError", &[]), "Rate limit exceeded");
        assert_eq!(say("en", "nothing", &[]), "nothing");
        for (language, _) in INTERFACE {
            assert!(words("en").keys().all(|key| words(language).contains_key(key)), "{language}");
        }
    }
}
