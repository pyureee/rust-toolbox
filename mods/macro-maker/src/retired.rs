//! Recognize only the old generated helper templates. Store their canonical
//! fingerprints, never retain or execute their AutoHotkey source in a profile.
use anyhow::{ensure, Result};
use sha2::{Digest, Sha256};
pub fn fingerprint(bytes: &[u8]) -> Result<String> {
    let text = std::str::from_utf8(bytes)?.replace("\r\n", "\n");
    let mut normalized = String::new();
    let mut labels = false;
    for line in text.split('\n') {
        if let Some(key) = line
            .strip_prefix("$~")
            .and_then(|line| line.strip_suffix("::"))
        {
            toolbox_input::Binding::from_source_name(key)?;
            if !labels {
                normalized.push_str("<keys>\n");
                labels = true;
            }
            continue;
        }
        labels = false;
        let mut line = line.to_owned();
        if let Some(key) = line.strip_suffix("::Enabled := !Enabled") {
            toolbox_input::Binding::from_source_name(key)?;
            line = "<toggle>::Enabled := !Enabled".into();
        }
        if matches!(line.as_str(), "Enabled := true" | "Enabled := false") {
            line = "Enabled := <enabled>".into();
        }
        let mut at = 0;
        while let Some(offset) = line[at..].find("ahk_pid ") {
            let start = at + offset + 8;
            let count = line[start..].bytes().take_while(u8::is_ascii_digit).count();
            ensure!(count > 0, "Generated helper is missing its game PID");
            line.replace_range(start..start + count, "<pid>");
            at = start + 5;
        }
        normalized.push_str(&line);
        normalized.push('\n');
    }
    Ok(format!("{:x}", Sha256::digest(normalized.as_bytes())))
}
pub fn role(path: &str) -> Option<&'static str> {
    let filename = path.strip_prefix("ahk/")?.strip_suffix(".ahk")?;
    let parts: Vec<_> = filename.split('_').collect();
    if parts.len() != 3
        || parts[1..]
            .iter()
            .any(|part| part.is_empty() || !part.bytes().all(|b| b.is_ascii_digit()))
    {
        return None;
    }
    match parts[0] {
        "input" => Some("input"),
        "output" => Some("output"),
        "repeater" => Some("repeater"),
        _ => None,
    }
}
pub fn recognized(path: &str, bytes: &[u8], revision: &serde_json::Value) -> bool {
    let Some(role) = role(path) else { return false };
    fingerprint(bytes)
        .ok()
        .is_some_and(|hash| revision["generatedHelpers"][role].as_str() == Some(&hash))
}
