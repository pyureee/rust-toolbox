//! TCC's fixed sentences and its small text helpers.
pub const UPDATING_DATABASE: &str = "Some database files are out of date, updating... Contact the developer if you see this message at every login.";
pub const BG_MATCHING_COMPLETE: &str = "Battleground matching completed";
pub const DUNG_MATCHING_COMPLETE: &str = "Dungeon matching completed";
pub const GREET_MEME: &str = "Nice TCC (° -°)";
pub const GLOBAL_SELL_ANGERY: &str = "Stop selling and buying stuff in global.\nYou nob.";
pub const CANNOT_RETRIEVE_GBAM: &str = "Failed to retrieve guild BAM info.";
pub const CANNOT_UPLOAD_GBAM: &str = "Failed to upload guild BAM info.";
pub const RESTART_TO_APPLY: &str = "TCC needs to be restarted to apply this setting. Restart now?";
pub const READY_TO_CONNECT: &str = "Ready to connect.";
pub const DISCONNECTED: &str = "Disconnected.";

/// Wrap a message in the game's colour tag.
pub fn font(message: &str, color: &str) -> String {
    let color = color.trim_start_matches('#');
    if color.is_empty() { format!("<font>{message}</font>") } else { format!("<font color=\"#{color}\">{message}</font>") }
}
/// `StringExtensions.AddFontTagsIfMissing`.
pub fn with_font_tags(message: &str) -> String {
    if message.get(..5).is_some_and(|start| start.eq_ignore_ascii_case("<font")) { message.into() } else { font(message, "") }
}
/// The game writes `&lt;` and friends inside its texts.
pub fn unescape(text: &str) -> String {
    if !text.contains('&') { return text.into(); }
    text.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&apos;", "'").replace("&#39;", "'").replace("&nbsp;", " ").replace("&amp;", "&")
}
/// A message without its tags.
pub fn plain(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find('<') {
        out.push_str(&rest[..start]);
        match rest[start..].find('>') {
            Some(end) => rest = &rest[start + end + 1..],
            None => { rest = &rest[start..]; break; }
        }
    }
    out.push_str(rest);
    unescape(&out)
}
/// `1234567` as `1.2M`, the way TCC shortens big numbers.
pub fn short_number(value: f64) -> String {
    let sign = if value < 0. { "-" } else { "" };
    let value = value.abs();
    let (scaled, unit) = match value {
        v if v >= 1e9 => (v / 1e9, "B"),
        v if v >= 1e6 => (v / 1e6, "M"),
        v if v >= 1e3 => (v / 1e3, "k"),
        v => return format!("{sign}{}", v.round()),
    };
    let text = format!("{scaled:.1}");
    format!("{sign}{}{unit}", text.strip_suffix(".0").unwrap_or(&text))
}
/// `MathUtils.FactorCalc`: a part of a whole, never above 1; a whole of 0 counts as full.
pub fn factor(value: f64, max: f64) -> f64 { if max > 0. { (value / max).min(1.) } else { 1. } }
/// `TimeUtils.FormatSeconds`: `42`, `3m`, `2h`, `5d`.
pub fn format_seconds(seconds: u64) -> String {
    match (seconds, seconds / 60, seconds / 3600) {
        (..=98, _, _) => seconds.to_string(),
        (_, minutes @ ..=98, _) => format!("{minutes}m"),
        (_, _, hours @ ..=98) => format!("{hours}h"),
        _ => format!("{}d", seconds / 86_400),
    }
}
/// `DurationToStringConverter` in its short form: seconds up to 3 minutes, minutes up to 3 hours, hours up to a day.
pub fn format_duration(ms: i64) -> String {
    let seconds = ms.max(0) / 1000;
    match (seconds / 60, seconds / 3600, seconds / 86_400) {
        (..=2, _, _) => seconds.to_string(),
        (minutes, ..=2, _) => format!("{minutes}m"),
        (_, hours, 0) => format!("{hours}h"),
        (_, _, days) => format!("{days}d"),
    }
}
/// The same converter's long form: `3d 4h 5m`.
pub fn format_duration_long(ms: i64) -> String {
    let minutes = ms.max(0) / 60_000;
    let (hours, days) = (minutes / 60, minutes / 1440);
    if minutes < 60 { return format!("{minutes}m"); }
    if hours < 24 { return format!("{hours}h {}m", minutes - hours * 60); }
    format!("{days}d {}h {}m", hours - days * 24, minutes - hours * 60)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn tags_and_escapes_are_removed() {
        assert_eq!(plain("<font color=\"#fff\">a &lt;3 b</font>"), "a <3 b");
        assert_eq!(plain("1 < 2"), "1 < 2");
        assert_eq!(with_font_tags("<FONT>x</FONT>"), "<FONT>x</FONT>");
        assert_eq!(with_font_tags("x"), "<font>x</font>");
    }
    #[test]
    fn big_numbers_are_short() {
        assert_eq!([999., 1000., 1_250_000., 3e9].map(short_number), ["999", "1k", "1.2M", "3B"]);
    }
}
