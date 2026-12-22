//! Buffs and debuffs, and how long one of them still lasts.
use crate::enums::AbnormalityType;
use std::sync::Arc;

#[derive(Clone, Debug, PartialEq)]
pub struct Abnormality {
    pub id: u32,
    pub name: String,
    pub tooltip: String,
    /// Picture path in the game's icon set, lower case.
    pub icon: String,
    pub is_buff: bool,
    pub is_show: bool,
    pub infinity: bool,
    pub kind: AbnormalityType,
    pub shield_size: u32,
    pub is_shield: bool,
}
impl Default for Abnormality {
    fn default() -> Self {
        Self { id: 0, name: "Unknown".into(), tooltip: String::new(), icon: String::new(), is_buff: true, is_show: false, infinity: false,
            kind: AbnormalityType::Buff, shield_size: 0, is_shield: false }
    }
}
impl Abnormality {
    pub fn is_debuff(&self) -> bool { matches!(self.kind, AbnormalityType::DOT | AbnormalityType::Stun | AbnormalityType::Debuff) }
    pub fn can_show(&self) -> bool {
        self.is_show && !self.tooltip.contains("BTS") && !self.name.contains("BTS") && !self.name.contains("(Hidden)")
            && self.name != "Unknown" && !self.name.is_empty()
    }
}

/// An effect on someone. Like a cooldown it stores when it ends, not a ticking number.
#[derive(Clone, Debug, PartialEq)]
pub struct AbnormalityDuration {
    pub abnormality: Arc<Abnormality>,
    pub target: u64,
    pub stacks: i32,
    /// How long it lasts, in ms.
    pub duration: u32,
    pub started: i64,
    pub ends: i64,
    /// When it first showed up; refreshes keep it.
    pub arrived: i64,
    pub animated: bool,
    pub can_be_hidden: bool,
    pub is_hidden: bool,
    /// Goes up with every refresh, so a window can restart its arc.
    pub refreshes: u32,
}
impl AbnormalityDuration {
    pub fn new(abnormality: Arc<Abnormality>, duration: u32, stacks: i32, target: u64, animated: bool, can_be_hidden: bool, now: i64) -> Self {
        Self { abnormality, target, stacks, duration, started: now, ends: now + duration as i64, arrived: now, animated, can_be_hidden,
            is_hidden: can_be_hidden, refreshes: 0 }
    }
    pub fn refresh(&mut self, duration: u32, stacks: i32, now: i64) {
        (self.duration, self.stacks, self.started, self.ends) = (duration, stacks, now, now + duration as i64);
        self.refreshes += 1;
    }
    pub fn left_ms(&self, now: i64) -> i64 { (self.ends - now).clamp(0, self.duration as i64) }
    /// The part still left: 1 when fresh, 0 when over.
    pub fn factor(&self, now: i64) -> f64 { if self.duration == 0 { 0. } else { self.left_ms(now) as f64 / self.duration as f64 } }
    pub fn endless(&self) -> bool { self.abnormality.infinity || self.duration >= ENDLESS_MS }
}
/// The game has no "forever": it sends the longest time it can. Anything above half of that counts.
pub const ENDLESS_MS: u32 = i32::MAX as u32 / 2;

/// How a piece of a tooltip is coloured.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tint { Plain, Good, Bad, Rgb(u32) }

/// Take a tooltip apart into coloured pieces (`TooltipParser`). `$BR` starts a new line, `$H_W_GOOD` and `$H_W_BAD`
/// (or a font tag) colour the text up to `$COLOR_END`.
pub fn parse_tooltip(text: &str) -> Vec<(String, Tint)> {
    const GOOD: &str = "H_W_GOOD";
    const BAD: &str = "H_W_BAD";
    const END: &str = "COLOR_END";
    let text = text.replace("$BR", "\n").replace("<br>", "\n").replace("color = ", "color=");
    // Pieces between the marks: each one with the mark in front of it.
    let mut marks: Vec<(Option<Tint>, &str)> = vec![];
    let mut rest = text.as_str();
    let mut mark = None;
    while !rest.is_empty() {
        let next = rest.char_indices().find_map(|(at, c)| {
            let tail = &rest[at..];
            match c {
                '$' => [(GOOD, Tint::Good), (BAD, Tint::Bad), (END, Tint::Plain)].into_iter()
                    .find(|(word, _)| tail[1..].starts_with(word)).map(|(word, tint)| (at, 1 + word.len(), tint)),
                '<' if tail.starts_with("</font>") => Some((at, 7, Tint::Plain)),
                '<' if tail.starts_with("<font") => {
                    let length = tail.find('>')? + 1;
                    let color = tail[..length].split_once('#').and_then(|(_, hex)| u32::from_str_radix(hex.get(..6)?, 16).ok());
                    Some((at, length, color.map_or(Tint::Plain, Tint::Rgb)))
                }
                _ => None,
            }
        });
        let (at, length, tint) = next.unwrap_or((rest.len(), 0, Tint::Plain));
        marks.push((mark, &rest[..at]));
        (mark, rest) = (Some(tint), &rest[at + length..]);
    }
    // Some of the game's texts have the two marks swapped: `$COLOR_END10%$H_W_GOOD`.
    for i in 0..marks.len().saturating_sub(1) {
        let coloured = |mark: Option<Tint>| matches!(mark, Some(Tint::Good | Tint::Bad));
        if marks[i].0 == Some(Tint::Plain) && coloured(marks[i + 1].0) && !(i > 0 && marks[i - 1].0.is_some_and(|m| m != Tint::Plain)) {
            (marks[i].0, marks[i + 1].0) = (marks[i + 1].0, marks[i].0);
        }
    }
    let mut pieces: Vec<(String, Tint)> = vec![];
    for (mark, piece) in marks {
        let tint = mark.unwrap_or(Tint::Plain);
        match pieces.last_mut() {
            _ if piece.is_empty() => {}
            Some((last, same)) if *same == tint => last.push_str(piece),
            _ => pieces.push((piece.into(), tint)),
        }
    }
    pieces
}

#[cfg(test)]
mod tests {
    use super::*;
    fn parts(text: &str) -> Vec<(String, Tint)> { parse_tooltip(text) }
    #[test]
    fn tooltips_are_coloured() {
        assert_eq!(parts("Up by $H_W_GOOD25%$COLOR_END.$BRDown by $H_W_BAD4%$COLOR_END"),
            [("Up by ".into(), Tint::Plain), ("25%".into(), Tint::Good), (".\nDown by ".into(), Tint::Plain), ("4%".into(), Tint::Bad)]);
        assert_eq!(parts("in <font color='#fcee49'>zone</font>!"), [("in ".into(), Tint::Plain), ("zone".into(), Tint::Rgb(0xFCEE49)), ("!".into(), Tint::Plain)]);
        assert_eq!(parts("<font color = \"#0a0b0c\">x</font>"), [("x".into(), Tint::Rgb(0x0A0B0C))]);
        assert_eq!(parts("5 $ and < 3"), [("5 $ and < 3".into(), Tint::Plain)]);
        assert!(parts("").is_empty());
    }
    #[test]
    fn swapped_marks_are_put_right() {
        assert_eq!(parts("by $COLOR_END10%$H_W_GOOD now"), [("by ".into(), Tint::Plain), ("10%".into(), Tint::Good), (" now".into(), Tint::Plain)]);
        // A second coloured word right after the first is not a swap.
        assert_eq!(parts("$H_W_GOODa$COLOR_END b $H_W_BADc$COLOR_END"), [("a".into(), Tint::Good), (" b ".into(), Tint::Plain), ("c".into(), Tint::Bad)]);
    }
}
