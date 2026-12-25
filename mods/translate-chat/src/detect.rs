//! The installed trigram detector, including UTF-16 iteration, numeric JS
//! property ordering, Unicode narrowing and locale-aware tie breaking.
use anyhow::{Context, Result};
use icu_collator::{Collator, CollatorBorrowed};
use indexmap::IndexMap;
use serde::Deserialize;
use serde_json::Value;
use std::{
    cmp::Ordering,
    collections::{BTreeMap, HashMap},
    hash::{Hash, Hasher},
    path::Path,
};

#[derive(Deserialize)]
struct RawDatabase {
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
        Self(
            toolbox_plugin::settings::truthy(&value)
                .then(|| toolbox_plugin::js_number::number(&value)),
        )
    }
}

/// Small inline UTF-16 sequence for single lowered characters (1-2 units) and
/// trigrams (3-6 units), avoiding per-character/per-trigram heap allocations.
#[derive(Clone)]
enum Utf16Key {
    Inline { buf: [u16; 6], len: u8 },
    Heap(Box<[u16]>),
}
impl Utf16Key {
    #[inline]
    fn single(unit: u16) -> Self {
        let mut buf = [0u16; 6];
        buf[0] = unit;
        Self::Inline { buf, len: 1 }
    }
    #[inline]
    fn from_lowered_unit(unit: u16) -> Self {
        if unit < 128 {
            let mapped = if is_ascii_punct_space(unit as u8) {
                32
            } else if (b'A' as u16..=b'Z' as u16).contains(&unit) {
                unit + 32
            } else {
                unit
            };
            return Self::single(mapped);
        }
        let Some(c) = char::from_u32(u32::from(unit)) else {
            return Self::single(unit);
        };
        let mut buf = [0u16; 6];
        let mut len = 0usize;
        let mut overflow: Option<Vec<u16>> = None;
        let mut tmp = [0u16; 2];
        for lower in c.to_lowercase() {
            let encoded = lower.encode_utf16(&mut tmp);
            if let Some(vec) = overflow.as_mut() {
                vec.extend_from_slice(encoded);
            } else if len + encoded.len() <= buf.len() {
                buf[len..len + encoded.len()].copy_from_slice(encoded);
                len += encoded.len();
            } else {
                let mut vec = Vec::with_capacity(len + encoded.len());
                vec.extend_from_slice(&buf[..len]);
                vec.extend_from_slice(encoded);
                overflow = Some(vec);
            }
        }
        match overflow {
            Some(vec) => Self::Heap(vec.into_boxed_slice()),
            None => Self::Inline { buf, len: len as u8 },
        }
    }
    #[inline]
    fn concat3(a: &[u16], b: &[u16], c: &[u16]) -> Self {
        let total = a.len() + b.len() + c.len();
        if total <= 6 {
            let mut buf = [0u16; 6];
            buf[..a.len()].copy_from_slice(a);
            buf[a.len()..a.len() + b.len()].copy_from_slice(b);
            buf[a.len() + b.len()..total].copy_from_slice(c);
            Self::Inline { buf, len: total as u8 }
        } else {
            let mut vec = Vec::with_capacity(total);
            vec.extend_from_slice(a);
            vec.extend_from_slice(b);
            vec.extend_from_slice(c);
            Self::Heap(vec.into_boxed_slice())
        }
    }
    #[inline]
    fn as_slice(&self) -> &[u16] {
        match self {
            Self::Inline { buf, len } => &buf[..usize::from(*len)],
            Self::Heap(slice) => slice,
        }
    }
    #[inline]
    fn is_space(&self) -> bool {
        self.as_slice() == [32]
    }
}
impl PartialEq for Utf16Key {
    #[inline]
    fn eq(&self, other: &Self) -> bool {
        self.as_slice() == other.as_slice()
    }
}
impl Eq for Utf16Key {}
impl Hash for Utf16Key {
    #[inline]
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.as_slice().hash(state);
    }
}

#[inline]
fn is_ascii_punct_space(byte: u8) -> bool {
    matches!(
        byte,
        b'~' | b'!' | b'@' | b'#' | b'$' | b'%' | b'^' | b'&' | b'*' | b'(' | b')' | b'_'
            | b'|' | b'+' | b'-' | b'=' | b'?' | b';' | b':' | b'"' | b',' | b'.' | b'<'
            | b'>' | b'{' | b'}' | b'[' | b']' | b'\\' | b'/'
    )
}

#[inline]
fn numeric(key: &[u16]) -> Option<u32> {
    if key.is_empty() || key.len() > 10 {
        return None;
    }
    if key.len() == 1 {
        let d = key[0];
        return (b'0' as u16..=b'9' as u16)
            .contains(&d)
            .then_some(u32::from(d - b'0' as u16));
    }
    if !(b'1' as u16..=b'9' as u16).contains(&key[0]) {
        return None;
    }
    let mut value = 0u64;
    for &unit in key {
        if !(b'0' as u16..=b'9' as u16).contains(&unit) {
            return None;
        }
        value = value * 10 + u64::from(unit - b'0' as u16);
    }
    (value < u64::from(u32::MAX)).then_some(value as u32)
}

#[inline]
fn js_key_order(a: &[u16], b: &[u16]) -> Ordering {
    match (numeric(a), numeric(b)) {
        (Some(a), Some(b)) => a.cmp(&b),
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        _ => Ordering::Equal,
    }
}

/// Encodes a valid UTF-16 slice into a stack UTF-8 buffer when possible (99.9%+ of trigrams).
#[inline]
fn encode_utf8_stack<'a>(key: &[u16], stack: &'a mut [u8; 32], heap: &'a mut String) -> Option<&'a str> {
    let mut len = 0usize;
    let mut used_heap = false;
    let mut tmp = [0u8; 4];
    for decoded in char::decode_utf16(key.iter().copied()) {
        let ch = decoded.ok()?;
        let s = ch.encode_utf8(&mut tmp);
        if used_heap {
            heap.push_str(s);
        } else if len + s.len() <= stack.len() {
            stack[len..len + s.len()].copy_from_slice(s.as_bytes());
            len += s.len();
        } else {
            heap.clear();
            heap.push_str(std::str::from_utf8(&stack[..len]).ok()?);
            heap.push_str(s);
            used_heap = true;
        }
    }
    if used_heap {
        Some(heap.as_str())
    } else {
        std::str::from_utf8(&stack[..len]).ok()
    }
}

pub struct Detector {
    /// Pre-resolved ISO2 code for each language ID (`0..languages.len()`).
    languages: Vec<Option<Box<str>>>,
    /// Inverted trigram index: trigram UTF-8 -> (start, count) slice in `postings`.
    trigrams: HashMap<Box<str>, (u32, u16)>,
    /// Flat `(lang_id, reference_rank)` postings shared across all languages.
    postings: Vec<(u16, f64)>,
    /// Unicode ranges `(start, end, block_id)`.
    blocks: Vec<(u16, u32, u16)>,
    /// For each distinct Unicode block name (including `[Malformatted]`), candidate language IDs
    /// in the database's exact insertion order.
    block_langs: Vec<Box<[u16]>>,
    malformatted_block: u16,
    collator: CollatorBorrowed<'static>,
}

impl Detector {
    pub fn load(root: &Path) -> Result<Self> {
        Self::with_locale(root, &system_locale())
    }
    pub fn with_locale(root: &Path, locale: &str) -> Result<Self> {
        let raw_db: RawDatabase = serde_json::from_slice(&std::fs::read(
            root.join("lib/language-detector/data/lang.json"),
        )?)?;
        let raw_blocks: Vec<Value> = serde_json::from_slice(&std::fs::read(
            root.join("lib/language-detector/data/unicode_blocks.json"),
        )?)?;
        let constants: Value = serde_json::from_str(include_str!(
            "../../../native/assets/translation-constants.json"
        ))?;
        let iso = &constants["iso2"];

        let mut languages: Vec<Option<Box<str>>> = Vec::with_capacity(raw_db.trigram.len());
        let mut lang_ids: HashMap<String, u16> = HashMap::with_capacity(raw_db.trigram.len());
        let mut grouped: HashMap<Box<str>, Vec<(u16, f64)>> = HashMap::new();
        for (lang_name, table) in raw_db.trigram {
            let lang_id = u16::try_from(languages.len()).context("Too many languages")?;
            let iso_code = iso[lang_name.to_lowercase()].as_str().map(Box::from);
            languages.push(iso_code);
            lang_ids.insert(lang_name, lang_id);
            for (trigram, rank) in table {
                if let Some(reference) = rank.0 {
                    grouped.entry(trigram).or_default().push((lang_id, reference));
                }
            }
        }
        let mut postings: Vec<(u16, f64)> =
            Vec::with_capacity(grouped.values().map(Vec::len).sum());
        let mut trigrams: HashMap<Box<str>, (u32, u16)> = HashMap::with_capacity(grouped.len());
        for (trigram, list) in grouped {
            let start = u32::try_from(postings.len()).context("Trigram postings limit")?;
            let count = u16::try_from(list.len()).context("Trigram language count limit")?;
            postings.extend(list);
            trigrams.insert(trigram, (start, count));
        }

        let mut block_ids: HashMap<String, u16> = HashMap::new();
        let mut block_langs: Vec<Box<[u16]>> = Vec::new();
        let mut intern_block = |name: &str| -> Result<u16> {
            if let Some(&id) = block_ids.get(name) {
                return Ok(id);
            }
            let id = u16::try_from(block_langs.len()).context("Too many Unicode blocks")?;
            let langs: Box<[u16]> = raw_db
                .unicode
                .get(name)
                .map(|map| {
                    map.keys()
                        .filter_map(|lang| lang_ids.get(lang).copied())
                        .collect()
                })
                .unwrap_or_default();
            block_ids.insert(name.to_owned(), id);
            block_langs.push(langs);
            Ok(id)
        };

        let mut blocks = Vec::with_capacity(raw_blocks.len());
        for block in raw_blocks {
            let number = |at: usize| -> Result<u32> {
                Ok(toolbox_plugin::js_number::number_string(
                    block[at].as_str().context("Invalid Unicode block")?,
                ) as u32)
            };
            let name = block[2]
                .as_str()
                .context("Missing Unicode block name")?;
            let block_id = intern_block(name)?;
            blocks.push((
                u16::try_from(number(0)?).unwrap_or(u16::MAX),
                number(1)?,
                block_id,
            ));
        }
        let malformatted_block = intern_block("[Malformatted]")?;

        Ok(Self {
            languages,
            trigrams,
            postings,
            blocks,
            block_langs,
            malformatted_block,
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

    fn score_with<F>(&self, text: &str, mut emit: F)
    where
        F: FnMut(u16, f64),
    {
        if text.encode_utf16().take(3).count() < 3 {
            return;
        }
        let mut a = Utf16Key::single(32);
        let mut b = Utf16Key::single(32);
        let est = text.len().min(256);
        let mut trigrams = IndexMap::<Utf16Key, u32>::with_capacity(est);
        let mut unicode_keys: Vec<Utf16Key> = Vec::with_capacity(est.min(64));
        let mut seen_ascii: u128 = 0;
        let mut any_unicode_numeric = false;
        let mut any_trigram_numeric = false;

        for unit in text.encode_utf16() {
            let c = Utf16Key::from_lowered_unit(unit);
            if !(b.is_space() && (a.is_space() || c.is_space())) {
                let key = Utf16Key::concat3(a.as_slice(), b.as_slice(), c.as_slice());
                if !any_trigram_numeric && numeric(key.as_slice()).is_some() {
                    any_trigram_numeric = true;
                }
                *trigrams.entry(key).or_default() += 1;
            }
            a = b;
            b = c.clone();
            let cs = c.as_slice();
            let first = cs[0];
            let matches = cs
                .iter()
                .any(|&u| matches!(u, 32 | 65..=90 | 97..=122));
            let nonletter = first < 65 || first > 122 || (first > 90 && first < 97);
            if !(matches && nonletter && cs != [39]) {
                let fresh = if cs.len() == 1 && first < 128 {
                    let bit = 1u128 << first;
                    if seen_ascii & bit == 0 {
                        seen_ascii |= bit;
                        true
                    } else {
                        false
                    }
                } else {
                    !unicode_keys.iter().any(|existing| existing.as_slice() == cs)
                };
                if fresh {
                    if !any_unicode_numeric && numeric(cs).is_some() {
                        any_unicode_numeric = true;
                    }
                    unicode_keys.push(c);
                }
            }
        }
        if !b.is_space() {
            let key = Utf16Key::concat3(a.as_slice(), b.as_slice(), &[32]);
            if !any_trigram_numeric && numeric(key.as_slice()).is_some() {
                any_trigram_numeric = true;
            }
            *trigrams.entry(key).or_default() += 1;
        }
        if trigrams.is_empty() {
            return;
        }

        let mut sorted: Vec<(Utf16Key, u32)> = trigrams.into_iter().collect();
        if any_trigram_numeric {
            sorted.sort_by(|(ka, _), (kb, _)| js_key_order(ka.as_slice(), kb.as_slice()));
        }
        sorted.sort_by(|(ka, ac), (kb, bc)| {
            bc.cmp(ac)
                .then_with(|| self.collator.compare_utf16(ka.as_slice(), kb.as_slice()))
        });
        if any_trigram_numeric {
            sorted.sort_by(|(ka, _), (kb, _)| js_key_order(ka.as_slice(), kb.as_slice()));
        }
        let ranks_len = sorted.len().min(300);

        if any_unicode_numeric {
            unicode_keys.sort_by(|ka, kb| js_key_order(ka.as_slice(), kb.as_slice()));
        }
        let mut active_blocks: Vec<u16> = Vec::with_capacity(8);
        for key in unicode_keys.iter().rev() {
            let unit = key.as_slice()[0];
            let block_id = self
                .blocks
                .iter()
                .find(|(start, end, _)| unit >= *start && u32::from(unit) <= *end)
                .map_or(self.malformatted_block, |(_, _, id)| *id);
            if !active_blocks.contains(&block_id) {
                active_blocks.push(block_id);
            }
        }

        let lang_count = self.languages.len();
        let mut seen_lang = [false; 128];
        let mut seen_lang_heap = Vec::new();
        let seen_slice: &mut [bool] = if lang_count <= seen_lang.len() {
            &mut seen_lang[..lang_count]
        } else {
            seen_lang_heap.resize(lang_count, false);
            &mut seen_lang_heap
        };

        let mut cand_buf = [0u16; 128];
        let mut cand_heap = Vec::new();
        let mut cand_len = 0usize;
        for &block_id in active_blocks.iter().rev() {
            for &lang_id in self.block_langs[usize::from(block_id)].iter() {
                let idx = usize::from(lang_id);
                if !seen_slice[idx] {
                    seen_slice[idx] = true;
                    if lang_count <= cand_buf.len() {
                        cand_buf[cand_len] = lang_id;
                        cand_len += 1;
                    } else {
                        cand_heap.push(lang_id);
                    }
                }
            }
        }
        let candidates: &[u16] = if lang_count <= cand_buf.len() {
            &cand_buf[..cand_len]
        } else {
            &cand_heap
        };
        if candidates.is_empty() {
            return;
        }

        let base_sum = 300.0 * ranks_len as f64;
        let mut sums_buf = [base_sum; 128];
        let mut sums_heap = Vec::new();
        let sums: &mut [f64] = if lang_count <= sums_buf.len() {
            &mut sums_buf[..lang_count]
        } else {
            sums_heap.resize(lang_count, base_sum);
            &mut sums_heap
        };

        let mut utf8_stack = [0u8; 32];
        let mut utf8_heap = String::new();
        for (rank_idx, (key, _)) in sorted[..ranks_len].iter().enumerate() {
            let Some(trigram) = encode_utf8_stack(key.as_slice(), &mut utf8_stack, &mut utf8_heap)
            else {
                continue;
            };
            let Some(&(start, count)) = self.trigrams.get(trigram) else {
                continue;
            };
            let rank = rank_idx as f64;
            let start = start as usize;
            let end = start + usize::from(count);
            for &(lang_id, reference) in &self.postings[start..end] {
                sums[usize::from(lang_id)] += (rank - reference).abs() - 300.0;
            }
        }

        let denom = ranks_len as f64;
        for &lang_id in candidates.iter().rev() {
            let score = 1.0 - sums[usize::from(lang_id)] / denom / 300.0;
            if !score.is_nan() && score != 0.0 {
                emit(lang_id, score);
            }
        }
    }

    pub fn detect(&self, text: &str) -> Vec<(Option<String>, f64)> {
        let mut raw_scores: Vec<(u16, f64)> = Vec::new();
        self.score_with(text, |lang_id, score| raw_scores.push((lang_id, score)));
        raw_scores.sort_by(|(_, a), (_, b)| b.total_cmp(a));
        raw_scores
            .into_iter()
            .map(|(lang_id, score)| (self.languages[usize::from(lang_id)].as_deref().map(str::to_owned), score))
            .collect()
    }

    pub fn same_language(&self, text: &str, target: &str) -> bool {
        let mut best: Option<(u16, f64)> = None;
        self.score_with(text, |lang_id, score| {
            if best.is_none_or(|(_, best_score)| score.total_cmp(&best_score) == Ordering::Greater)
            {
                best = Some((lang_id, score));
            }
        });
        best.is_some_and(|(lang_id, _)| self.languages[usize::from(lang_id)].as_deref() == Some(target))
    }
}
pub fn whitespace(c: char) -> bool {
    matches!(c,'\u{9}'..='\u{d}'|' '| '\u{a0}'|'\u{1680}'|'\u{2000}'..='\u{200a}'|'\u{2028}'|'\u{2029}'|'\u{202f}'|'\u{205f}'|'\u{3000}'|'\u{feff}')
}
pub fn sanitize(message: &str) -> String {
    let mut out = String::with_capacity(message.len());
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
    if out.contains('&') {
        out = out
            .replace("&rt;", "")
            .replace("&lt;", "")
            .replace("&gt;", "");
    }
    let trimmed_len = out.trim_end_matches(whitespace).len();
    out.truncate(trimmed_len);
    out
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
