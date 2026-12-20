use serde::{Deserialize, Serialize};
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Message {
    /// Monotonic within the current session. Unlike a row index this survives deque eviction.
    #[serde(default, skip)]
    pub sequence: u64,
    pub time: i64,
    pub channel: i32,
    pub sender: String,
    pub text: String,
}
impl Message {
    pub fn local_clock(&self) -> String {
        let seconds = self
            .time
            .saturating_sub(crate::UNIX_EPOCH_TICKS)
            .div_euclid(crate::TICKS_PER_SECOND);
        chrono::DateTime::from_timestamp(seconds, 0).map_or_else(
            || "--:--:--".into(),
            |time| {
                time.with_timezone(&chrono::Local)
                    .format("%H:%M:%S")
                    .to_string()
            },
        )
    }
    pub fn transcript_line(&self) -> String {
        format!(
            "{} [{}] {}: {}",
            self.local_clock(),
            channel(self.channel).0,
            self.sender,
            self.text
        )
    }
}
pub fn clean(text: &str) -> String {
    let mut out = String::new();
    let mut tag = false;
    for ch in text.chars() {
        match ch {
            '<' => tag = true,
            '>' => tag = false,
            _ if !tag => out.push(ch),
            _ => {}
        }
    }
    out.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&apos;", "'")
        .replace("&amp;", "&")
}
pub fn channel(channel: i32) -> (&'static str, &'static str) {
    match channel {
        0 => ("Say", "say"),
        1 => ("Party", "group"),
        2 => ("Guild", "guild"),
        3 => ("Area", "area"),
        4 => ("Trading", "trading"),
        7 => ("Whisper", "whisper"),
        9 => ("Greetings", ""),
        19 => ("Bargain", ""),
        20 => ("LFG", ""),
        22 => ("TeamAlert", ""),
        24 => ("System", ""),
        26 => ("Emotes", "emotes"),
        27 => ("General", "general"),
        28 => ("Alliance", "alliance"),
        29 => ("Echelon", ""),
        30 => ("Vanarch", ""),
        32 => ("Raid", "raid"),
        212 => ("RP", ""),
        -1 => ("Private", "private_channel"),
        _ => ("Other", ""),
    }
}
