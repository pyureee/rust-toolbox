use super::state::{Abnormal, Cooldown, Entity};
use anyhow::Result;
use indexmap::IndexSet;
use serde_json::json;
use toolbox_plugin::Dispatch;
#[derive(Clone)]
pub struct Styling {
    pub chat: bool,
    pub alert: bool,
    pub notice: bool,
    pub prepend: String,
}
impl Default for Styling {
    fn default() -> Self {
        Self {
            chat: true,
            alert: true,
            notice: false,
            prepend: color("#ee1c24"),
        }
    }
}
fn color(hex: &str) -> String {
    format!("</FONT><FONT COLOR=\"{hex}\">")
}
pub fn known(tag: &str) -> Option<&'static str> {
    Some(match tag {
        "red" => "#ee1c24",
        "green" => "#40fb40",
        "blue" => "#44ddff",
        "darkblue" => "#0196ff",
        "lightblue" => "#00ffff",
        "violet" => "#ff7eff",
        "white" => "#ffffff",
        "yellow" => "#ffcc00",
        "orange" => "#ff7d00",
        "grey" | "gray" => "#c8c8b6",
        _ => return None,
    })
}
pub fn tags(message: &str) -> Vec<String> {
    let mut tags = vec![];
    let mut at = 0;
    while let Some(start) = message[at..].find('{') {
        let start = at + start;
        let mut end = None;
        for (offset, c) in message[start + 1..].char_indices() {
            if matches!(c, '\n' | '\r' | '\u{2028}' | '\u{2029}') {
                break;
            }
            if c == '}' {
                end = Some(start + 1 + offset + 1);
                break;
            }
        }
        if let Some(end) = end {
            tags.push(message[start..end].to_owned());
            at = end;
        } else {
            at = start + 1;
        }
    }
    tags
}
pub fn process(message: &str) -> (String, IndexSet<String>, Vec<String>) {
    let mut output = message.to_owned();
    let mut types = IndexSet::new();
    let mut warnings = vec![];
    for raw in tags(message) {
        let tag = raw.replace(['{', '}'], "").to_lowercase();
        let replace = if let Some(hex) = known(&tag) {
            color(hex)
        } else if tag.contains('#') {
            let hex = tag.find('#').and_then(|at| {
                let s = &tag[at..];
                let chars: Vec<_> = s.chars().take(7).collect();
                (chars.len() == 7
                    && !chars
                        .iter()
                        .any(|c| matches!(c, '\n' | '\r' | '\u{2028}' | '\u{2029}')))
                .then(|| chars.into_iter().collect::<String>())
            });
            color(hex.as_deref().unwrap_or("null"))
        } else if matches!(tag.as_str(), "notice" | "chat" | "alert") {
            types.insert(tag);
            String::new()
        } else {
            warnings.push(format!(
                "[battle-notify] warning: unhandled or unknown tag \"{raw}\nmessage: {message}"
            ));
            String::new()
        };
        output = output.replacen(&raw, &replace, 1);
    }
    (output, types, warnings)
}
impl Styling {
    pub fn set(&mut self, text: &str) -> Vec<String> {
        if text.is_empty() {
            return vec![];
        }
        let (message, types, warnings) = process(text);
        self.chat = types.contains("chat");
        self.alert = types.contains("alert");
        self.notice = types.contains("notice");
        self.prepend = message;
        warnings
    }
    pub fn send(&self, dispatch: &mut Dispatch, text: &str) -> Result<Vec<String>> {
        let (message, mut types, warnings) = process(text);
        if types.is_empty() {
            for (kind, enabled) in [
                ("chat", self.chat),
                ("alert", self.alert),
                ("notice", self.notice),
            ] {
                if enabled {
                    types.insert(kind.into());
                }
            }
        }
        let message = self.prepend.clone() + &message;
        for kind in types {
            let (name, version, event) = match kind.as_str() {
                "notice" => (
                    "S_CHAT",
                    3,
                    json!({"channel":21,"name":"","message":message}),
                ),
                "chat" => (
                    "S_CHAT",
                    3,
                    json!({"channel":203,"name":"","message":message}),
                ),
                _ => (
                    "S_DUNGEON_EVENT_MESSAGE",
                    2,
                    json!({"type":51,"chat":false,"channel":0,"message":message}),
                ),
            };
            let event = toolbox_plugin::packet::event(dispatch, name, version, &event)?;
            dispatch.write_message(false, name, Some(version), &event)?;
        }
        Ok(warnings)
    }
}
// JS source truncates BigInt division toward zero and then adds one for every
// nonzero remainder, including negative durations. Preserve that exact rule.
pub fn seconds(expires: i128, now: u64) -> i128 {
    let diff = expires - i128::from(now);
    diff / 1000 + i128::from(diff % 1000 != 0)
}
pub fn abnormal(message: &str, entity: &Entity, info: &Abnormal, now: u64) -> String {
    message
        .replacen(
            "{duration}",
            &info
                .expires
                .map(|e| format!("{}s", seconds(e, now)))
                .unwrap_or_else(|| "0".into()),
            1,
        )
        .replacen(
            "{stacks}",
            &info
                .stacks
                .map(|s| s.to_string())
                .unwrap_or_else(|| "undefined".into()),
            1,
        )
        .replacen("{icon}", &info.icon, 1)
        .replacen("{name}", entity.name.as_deref().unwrap_or("undefined"), 1)
        .replacen(
            "{nextEnrage}",
            &entity
                .next_enrage
                .map(|v| format!("{v}%"))
                .unwrap_or_else(|| "undefined%".into()),
            1,
        )
}
pub fn cooldown(message: &str, info: &Cooldown, now: u64) -> String {
    let remaining = info
        .expires
        .map(|expires| ((expires - now as f64) / 1000. + 0.5).floor())
        .unwrap_or(f64::NAN);
    message
        .replacen(
            "{duration}",
            &format!("{}s", toolbox_plugin::js_number::display(remaining)),
            1,
        )
        .replacen("{icon}", &info.icon, 1)
}
