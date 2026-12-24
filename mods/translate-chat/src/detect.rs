//! The installed trigram detector, including UTF-16 iteration, numeric JS
//! property ordering, Unicode narrowing and locale-aware tie breaking.
use anyhow::{Context, Result};
use icu_collator::{Collator, CollatorBorrowed};
use indexmap::{IndexMap, IndexSet};
use serde::Deserialize;
use serde_json::Value;
use std::{collections::{BTreeMap, HashMap}, path::Path};
#[derive(Deserialize)]
struct Database {
    trigram: IndexMap<String, HashMap<Box<str>, Rank>>,
    #[serde(rename = "trigram-unicodemap")]
    unicode: IndexMap<String, IndexMap<String, serde::de::IgnoredAny>>,
}
/// Where a letter group stands in a language; the file has it as text. There are
/// thousands, so only the number is kept.
#[derive(Clone, Copy, Deserialize)]
#[serde(from = "Value")]
struct Rank(Option<f64>);
impl From<Value> for Rank {
    fn from(value: Value) -> Self {
        Self(toolbox_plugin::settings::truthy(&value).then(|| toolbox_plugin::js_number::number(&value)))
    }
}
pub struct Detector {
    db: Database,
    blocks: Vec<(u16, u32, String)>,
    iso: Value,
    collator: CollatorBorrowed<'static>,
}
fn numeric(key: &[u16]) -> Option<u32> {
    let text = String::from_utf16(key).ok()?;
    let number = text.parse::<u32>().ok()?;
    (number != u32::MAX && number.to_string() == text).then_some(number)
}
fn js_keys<V>(map: &IndexMap<Vec<u16>, V>) -> Vec<Vec<u16>> {
    let mut keys: Vec<_> = map.keys().cloned().collect();
    keys.sort_by(|a, b| match (numeric(a), numeric(b)) {
        (Some(a), Some(b)) => a.cmp(&b),
        (Some(_), None) => std::cmp::Ordering::Less,
        (None, Some(_)) => std::cmp::Ordering::Greater,
        _ => std::cmp::Ordering::Equal,
    });
    keys
}
impl Detector {
    pub fn load(root: &Path) -> Result<Self> {
        Self::with_locale(root, &system_locale())
    }
    pub fn with_locale(root: &Path, locale: &str) -> Result<Self> {
        let db = serde_json::from_slice(&std::fs::read(
            root.join("lib/language-detector/data/lang.json"),
        )?)?;
        let blocks: Vec<Value> = serde_json::from_slice(&std::fs::read(
            root.join("lib/language-detector/data/unicode_blocks.json"),
        )?)?;
        let mut parsed = vec![];
        for block in blocks {
            let number = |at: usize| -> Result<u32> {
                Ok(toolbox_plugin::js_number::number_string(
                    block[at].as_str().context("Invalid Unicode block")?,
                ) as u32)
            };
            parsed.push((
                u16::try_from(number(0)?).unwrap_or(u16::MAX),
                number(1)?,
                block[2]
                    .as_str()
                    .context("Missing Unicode block name")?
                    .into(),
            ));
        }
        let constants: Value =
            serde_json::from_str(include_str!("../../../native/assets/translation-constants.json"))?;
        Ok(Self {
            db,
            blocks: parsed,
            iso: constants["iso2"].clone(),
            collator: Collator::try_new(
                locale
                    .parse::<icu_locale_core::Locale>()
                    .map_err(|error| anyhow::anyhow!("Translation locale: {error}"))?
                    .into(),
                Default::default(),
            )
            .map_err(|error| anyhow::anyhow!("Translation collation: {error}"))?,
        })
    }
    pub fn detect(&self, text: &str) -> Vec<(Option<String>, f64)> {
        let original: Vec<_> = text.encode_utf16().collect();
        if original.len() < 3 {
            return vec![];
        }
        let punctuation = "~!@#$%^&*()_|+-=?;:\",.<>{}[]\\/";
        let mut chars = vec![];
        for unit in original {
            let unit =
                if unit < 128 && punctuation.contains(char::from_u32(u32::from(unit)).unwrap()) {
                    32
                } else {
                    unit
                };
            let lower = char::from_u32(u32::from(unit))
                .map(|c| {
                    c.to_lowercase()
                        .collect::<String>()
                        .encode_utf16()
                        .collect()
                })
                .unwrap_or_else(|| vec![unit]);
            chars.push(lower);
        }
        let (mut a, mut b) = (vec![32], vec![32]);
        let mut trigrams = IndexMap::<Vec<u16>, u32>::new();
        let mut unicode = IndexMap::<Vec<u16>, u32>::new();
        for c in &chars {
            if !(b == [32] && (a == [32] || c == &[32])) {
                let key = [a.as_slice(), b.as_slice(), c.as_slice()].concat();
                *trigrams.entry(key).or_default() += 1;
            }
            a = b;
            b = c.clone();
            let first = c[0];
            let matches = c.iter().any(|unit| matches!(unit,32|65..=90|97..=122));
            let nonletter = first < 65 || first > 122 || (first > 90 && first < 97);
            if !(matches && nonletter && c != &[39]) {
                *unicode.entry(c.clone()).or_default() += 1;
            }
        }
        if b != [32] {
            *trigrams
                .entry([a.as_slice(), b.as_slice(), &[32]].concat())
                .or_default() += 1;
        }
        if trigrams.is_empty() {
            return vec![];
        }
        let mut sorted: Vec<_> = js_keys(&trigrams)
            .into_iter()
            .map(|key| {
                let count = trigrams[&key];
                (key, count)
            })
            .collect();
        sorted
            .sort_by(|(a, ac), (b, bc)| bc.cmp(ac).then_with(|| self.collator.compare_utf16(a, b)));
        let mut sorted_map = IndexMap::new();
        for (key, count) in sorted {
            sorted_map.insert(key, count);
        }
        let keys = js_keys(&sorted_map);
        let ranks: Vec<_> = keys
            .into_iter()
            .take(300)
            .enumerate()
            .map(|(rank, key)| (key, rank as f64))
            .collect();
        let mut blocks = IndexMap::<String, u32>::new();
        for key in js_keys(&unicode).into_iter().rev() {
            let unit = key[0];
            let block = self
                .blocks
                .iter()
                .find(|(start, end, _)| unit >= *start && u32::from(unit) <= *end)
                .map(|(_, _, name)| name.as_str())
                .unwrap_or("[Malformatted]");
            *blocks.entry(block.into()).or_default() += unicode[&key];
        }
        let mut candidates = IndexSet::new();
        for block in blocks.keys().rev() {
            if let Some(languages) = self.db.unicode.get(block) {
                for language in languages.keys() {
                    candidates.insert(language.clone());
                }
            }
        }
        let mut scores = vec![];
        for language in candidates.into_iter().rev() {
            let Some(database) = self.db.trigram.get(&language) else {
                continue;
            };
            let mut sum = 0.0;
            for (key, rank) in ranks.iter().rev() {
                let value = String::from_utf16(key)
                    .ok()
                    .and_then(|key| database.get(key.as_str())?.0);
                sum += value
                    .map(|reference| (rank - reference).abs())
                    .unwrap_or(300.0);
            }
            let score = 1.0 - sum / ranks.len() as f64 / 300.0;
            if !score.is_nan() && score != 0.0 {
                scores.push((
                    self.iso[language.to_lowercase()]
                        .as_str()
                        .map(str::to_owned),
                    score,
                ));
            }
        }
        scores.sort_by(|(_, a), (_, b)| b.total_cmp(a));
        scores
    }
    pub fn same_language(&self, text: &str, target: &str) -> bool {
        self.detect(text)
            .first()
            .is_some_and(|(language, _)| language.as_deref() == Some(target))
    }
}
pub fn whitespace(c: char) -> bool {
    matches!(c,'\u{9}'..='\u{d}'|' '| '\u{a0}'|'\u{1680}'|'\u{2000}'..='\u{200a}'|'\u{2028}'|'\u{2029}'|'\u{202f}'|'\u{205f}'|'\u{3000}'|'\u{feff}')
}
pub fn sanitize(message: &str) -> String {
    let mut out = String::new();
    let mut at = 0;
    while let Some(offset) = message[at..].find('<') {
        let start = at + offset;
        out.push_str(&message[at..start]);
        let tail = &message[start + 1..];
        let end = tail
            .char_indices()
            .skip(1)
            .find(|(_, c)| *c == '>')
            .map(|(at, _)| at);
        let newline = tail.find(['\n', '\r', '\u{2028}', '\u{2029}']);
        if let Some(end) = end.filter(|end| newline.is_none_or(|line| line > *end)) {
            at = start + end + 2;
        } else {
            out.push('<');
            at = start + 1;
        }
    }
    out.push_str(&message[at..]);
    let out = out
        .replace("&rt;", "")
        .replace("&lt;", "")
        .replace("&gt;", "");
    out.trim_end_matches(whitespace).into()
}
pub fn normalize_na(text: &str) -> String {
    static TABLE: std::sync::OnceLock<BTreeMap<String, String>> = std::sync::OnceLock::new();
    let table = TABLE.get_or_init(|| {
        let data: Value =
            serde_json::from_str(include_str!("../../../native/assets/translation-constants.json")).unwrap();
        data["normalization"]
            .as_object()
            .unwrap()
            .iter()
            .map(|(key, value)| (key.clone(), value.as_str().unwrap().into()))
            .collect()
    });
    let mut out = String::new();
    for c in text.chars() {
        let key = c.to_string();
        let replacement = table.get(&key).map(String::as_str).unwrap_or(&key);
        out.extend(replacement.chars().filter(char::is_ascii));
    }
    out.trim_end_matches(whitespace).into()
}

#[cfg(windows)]
pub fn system_locale() -> String {
    let mut name = [0u16; 85];
    let n = unsafe {
        windows_sys::Win32::Globalization::GetUserDefaultLocaleName(
            name.as_mut_ptr(),
            name.len() as i32,
        )
    };
    if n > 1 {
        String::from_utf16_lossy(&name[..n as usize - 1])
    } else {
        "en-US".into()
    }
}
#[cfg(not(windows))]
pub fn system_locale() -> String {
    std::env::var("LC_ALL")
        .or_else(|_| std::env::var("LANG"))
        .ok()
        .and_then(|name| name.split('.').next().map(|name| name.replace('_', "-")))
        .filter(|name| name != "C")
        .unwrap_or_else(|| "en-US".into())
}
