//! Byte ranges into the displayed log text. Offsets remain valid through Unicode lowercase expansion.
use std::ops::Range;

#[derive(Default)]
pub(crate) struct SearchScratch {
    folded: String,
    positions: Vec<(usize, Range<usize>)>,
}

impl SearchScratch {
    pub(crate) fn matches(&mut self, text: &str, needle: &str, mut emit: impl FnMut(Range<usize>)) {
        if needle.is_empty() { return; }
        self.folded.clear();
        if text.is_ascii() {
            if !needle.is_ascii() { return; }
            self.folded.push_str(text);
            self.folded.make_ascii_lowercase();
            let mut at = 0;
            while let Some(offset) = self.folded[at..].find(needle) {
                let begin = at + offset;
                emit(begin..begin + needle.len());
                at = begin + 1;
            }
            return;
        }

        // Most rows don't match. Don't allocate or fill the offset map until
        // there is a match that actually needs mapping back to display bytes.
        self.folded.extend(text.chars().flat_map(char::to_lowercase));
        let Some(mut begin) = self.folded.find(needle) else { return; };
        self.positions.clear();
        let mut folded_offset = 0;
        for (start, ch) in text.char_indices() {
            self.positions.push((folded_offset, start..start + ch.len_utf8()));
            folded_offset += ch.to_lowercase().map(char::len_utf8).sum::<usize>();
        }
        loop {
            let end = begin + needle.len();
            let a = self.positions.partition_point(|(offset, _)| *offset <= begin) - 1;
            let b = self.positions.partition_point(|(offset, _)| *offset < end) - 1;
            emit(self.positions[a].1.start..self.positions[b].1.end);
            let at = begin + self.folded[begin..].chars().next().unwrap().len_utf8();
            let Some(offset) = self.folded[at..].find(needle) else { break; };
            begin = at + offset;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn search_preserves_overlaps_original_utf8_and_empty_queries() {
        let mut scratch = SearchScratch::default();
        let mut find = |text, needle| {
            let mut got = Vec::new();
            scratch.matches(text, needle, |range| got.push(range));
            got
        };
        assert_eq!(find("AaAA", "aa"), vec![0..2, 1..3, 2..4]);
        assert_eq!(find("İXé", "\u{307}x"), vec![0..3]);
        assert_eq!(find("ÉxÉ", "é"), vec![0..2, 3..5]);
        assert!(find("ascii", "é").is_empty());
        assert!(find("text", "").is_empty());
    }
}

