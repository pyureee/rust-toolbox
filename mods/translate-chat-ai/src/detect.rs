//! Finds out which language a text is in: a port of ELD (Efficient Language Detector) by Nito T.M.
//! `data/languages.bin` holds its letters and the parts of words that are common in 60 languages.
use std::{collections::BTreeSet, sync::LazyLock};

static DATA: &[u8] = include_bytes!("../data/languages.bin");
/// In the order that `languages.bin` counts them.
const LANGUAGES: [&str; 60] = [
    "am", "ar", "az", "be", "bg", "bn", "ca", "cs", "da", "de", "el", "en", "es", "et", "eu", "fa", "fi", "fr", "gu",
    "he", "hi", "hr", "hu", "hy", "is", "it", "ja", "ka", "kn", "ko", "ku", "lo", "lt", "lv", "ml", "mr", "ms", "nl",
    "no", "or", "pa", "pl", "pt", "ro", "ru", "sk", "sl", "sq", "sr", "sv", "ta", "te", "th", "tl", "tr", "uk", "ur",
    "vi", "yo", "zh",
];
/// The longest part of a word, with the spaces around it.
const PART: usize = 6;

struct Tables {
    bytes: &'static [u8],
    letters: &'static [u8],
    parts: &'static [u8],
    ends: &'static [u8],
    scores: &'static [u8],
}
fn number(bytes: &[u8], at: usize) -> usize {
    u32::from_le_bytes(bytes[at * 4..at * 4 + 4].try_into().expect("Four bytes")) as usize
}
static TABLES: LazyLock<Tables> = LazyLock::new(|| {
    let (ranges, parts) = (number(DATA, 0), number(DATA, 1));
    let mut rest = &DATA[8..];
    let mut next = |length: usize| {
        let (part, after) = rest.split_at(length);
        rest = after;
        part
    };
    Tables {
        bytes: next(256),
        letters: next(ranges * 4),
        parts: next(parts * PART),
        ends: next(parts * 4),
        scores: rest,
    }
});

fn is_letter(unit: u16) -> bool {
    let letters = TABLES.letters;
    let edge = |at: usize| u16::from_le_bytes([letters[at], letters[at + 1]]);
    let (mut low, mut high) = (0, letters.len() / 4);
    while low < high {
        let middle = (low + high) / 2;
        if edge(middle * 4 + 2) < unit { low = middle + 1 } else { high = middle }
    }
    low < letters.len() / 4 && edge(low * 4) <= unit
}
/// Lowercase words with one space between them.
fn words_only(text: &str) -> String {
    let units: Vec<u16> = text.encode_utf16().take(1000).collect();
    let mut kept: Vec<u16> = Vec::with_capacity(units.len());
    let mut at = 0;
    while at < units.len() {
        let end = at + units[at..].iter().take_while(|unit| !is_letter(**unit)).count();
        if end == at {
            kept.push(units[at]);
            at += 1;
            continue;
        }
        // Apostrophes right before a letter belong to the word.
        let quote = |unit: &&u16| matches!(**unit, 0x27 | 0x60 | 0x2019);
        let quotes = units[at..end].iter().rev().take_while(quote).count();
        if quotes < end - at {
            kept.push(0x20);
        }
        kept.extend(&units[end - quotes..end]);
        at = end;
    }
    String::from_utf16_lossy(&kept).trim().to_lowercase()
}
fn words(text: &str) -> Vec<Vec<u8>> {
    let (mut words, mut word, mut length) = (vec![], vec![], 0);
    for letter in text.chars() {
        if letter == ' ' {
            if !word.is_empty() {
                words.push(std::mem::take(&mut word));
            }
            if length > 350 {
                break;
            }
            length += 1;
        } else if letter.is_ascii() {
            word.push(letter as u8);
            length += 1;
        } else {
            let mut bytes = [0; 4];
            let bytes = letter.encode_utf8(&mut bytes).as_bytes();
            word.extend(bytes.iter().map(|byte| TABLES.bytes[*byte as usize]));
            length += bytes.len();
        }
        if length > 380 {
            break;
        }
    }
    if !word.is_empty() {
        words.push(word);
    }
    words
}
fn parts(words: &[Vec<u8>]) -> BTreeSet<[u8; PART]> {
    let mut parts = BTreeSet::new();
    let mut add = |before: bool, bytes: &[u8], after: bool| {
        let length = usize::from(before) + bytes.len() + usize::from(after);
        // Longer than any known one.
        if length > PART {
            return;
        }
        let mut part = [0; PART];
        let start = usize::from(before);
        if before {
            part[0] = b' ';
        }
        part[start..start + bytes.len()].copy_from_slice(bytes);
        if after {
            part[length - 1] = b' ';
        }
        parts.insert(part);
    };
    for word in words {
        let length = word.len().min(70);
        let mut at = 0;
        while at + 4 < length {
            add(at == 0, &word[at..at + 4], false);
            at += 3;
        }
        let tail = if length == 3 { 0 } else { length.saturating_sub(4) };
        add(at == 0, &word[tail..], true);
    }
    parts
}
/// The code of the language, or nothing when it can't be told.
pub fn detect(text: &str) -> Option<&'static str> {
    if text.encode_utf16().take(3).count() < 3 {
        return None;
    }
    let tables = &*TABLES;
    let mut scores = [0u32; LANGUAGES.len()];
    for part in parts(&words(&words_only(text))) {
        let (mut low, mut high) = (0, tables.parts.len() / PART);
        while low < high {
            let middle = (low + high) / 2;
            if tables.parts[middle * PART..][..PART] < part[..] { low = middle + 1 } else { high = middle }
        }
        if tables.parts.get(low * PART..low * PART + PART) != Some(&part[..]) {
            continue;
        }
        let start = if low == 0 { 0 } else { number(tables.ends, low - 1) };
        for score in tables.scores[start * 2..number(tables.ends, low) * 2].chunks_exact(2) {
            scores[score[0] as usize] += u32::from(score[1]) + 53;
        }
    }
    let best = scores.iter().copied().max().filter(|best| *best > 0)?;
    let language = LANGUAGES[scores.iter().position(|score| *score == best)?];
    if language != "zh" {
        return Some(language);
    }
    const TRADITIONAL: &str = include_str!("../data/traditional.txt");
    static KNOWN: LazyLock<BTreeSet<char>> = LazyLock::new(|| TRADITIONAL.trim().chars().collect());
    Some(if text.chars().any(|letter| KNOWN.contains(&letter)) { "zh-Hant" } else { "zh-Hans" })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_knows_what_people_write() {
        for (text, language) in [
            ("looking for a healer to run this dungeon", Some("en")),
            ("какой это язык", Some("ru")),
            ("Wo ist der nächste Boss und wer kommt mit?", Some("de")),
            ("je cherche un groupe pour le donjon", Some("fr")),
            ("busco grupo para la mazmorra, falta un sanador", Some("es")),
            ("你好,有人一起打副本吗", Some("zh-Hans")),
            ("請問有人要一起打副本嗎", Some("zh-Hant")),
            ("こんにちは、一緒に行きませんか", Some("ja")),
            ("안녕하세요 같이 던전 가실 분", Some("ko")),
            ("hi", None),
            ("12345 !!! ???", None),
            ("", None),
        ] {
            assert_eq!(detect(text), language, "{text}");
        }
    }
    #[test]
    fn apostrophes_stay_with_their_word() {
        assert_eq!(words_only(" It's 5 'O’Neil' -- ok😀yes"), "it's 'o’neil ok yes");
    }
    #[test]
    fn long_texts_are_fine() {
        detect(&"x".repeat(5000));
        detect(&"слово ".repeat(5000));
        assert_eq!(detect(&"the quick brown fox jumps over the lazy dog ".repeat(100)), Some("en"));
    }
}
