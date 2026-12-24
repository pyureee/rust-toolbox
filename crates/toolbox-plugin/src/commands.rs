//! Argument parsing for the existing command service, including linked HTML.
use anyhow::{bail, Result};

pub fn parse_args(line: &str) -> Result<Vec<String>> {
    if !line.contains(['<', '\\', '\'', '"']) {
        return Ok(line
            .split(' ')
            .filter(|part| !part.is_empty())
            .map(str::to_owned)
            .collect());
    }
    let mut base = 0;
    let mut chars = line.char_indices();
    let mut args = Vec::new();
    let mut arg = String::new();
    let mut quote = None;
    while let Some((offset, character)) = chars.next() {
        match character {
            '<' => {
                let rest = chars.as_str();
                let Some(end) = rest
                    .find("</")
                    .and_then(|start| rest[start + 2..].find('>').map(|tail| start + 2 + tail))
                else {
                    bail!("HTML parsing failure")
                };
                // Offset arithmetic uses ASCII delimiter positions and therefore
                // keeps every slice on a UTF-8 boundary.
                let start = base + offset;
                base = start + end + 2;
                arg.push_str(&line[start..base]);
                chars = line[base..].char_indices();
            }
            '\\' => {
                let Some((_, character)) = chars.next() else {
                    bail!("Unexpected end of line");
                };
                arg.push(character);
            }
            '\'' | '"' => {
                if arg.is_empty() && quote.is_none() {
                    quote = Some(character);
                } else if quote == Some(character) {
                    quote = None;
                } else {
                    arg.push(character);
                }
            }
            ' ' if quote.is_none() => {
                if !arg.is_empty() {
                    args.push(std::mem::take(&mut arg));
                }
            }
            _ => arg.push(character),
        }
    }
    if !arg.is_empty() {
        if let Some(quote) = quote {
            bail!("Expected {quote}")
        }
        args.push(arg);
    }
    Ok(args)
}

pub fn strip_outer_html(line: &str) -> String {
    let mut result = line.to_owned();
    if result.starts_with('<') {
        if let Some(end) = result.find('>') {
            result.drain(..=end);
        }
    }
    let mut offset = 0;
    while let Some(relative) = result[offset..].find("</") {
        let start = offset + relative;
        let Some(end) = result[start..]
            .find('>')
            .map(|relative| start + relative + 1)
        else {
            break;
        };
        if end == result.len() {
            result.truncate(start);
            break;
        }
        if result[end..].starts_with('<') && !result[end..].starts_with("</") {
            if let Some(next_end) = result[end..].find('>').map(|relative| end + relative + 1) {
                result.replace_range(start..next_end, "");
                offset = start;
                continue;
            }
        }
        offset = end;
        if offset == result.len() {
            break;
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn quoting_escaping_html_unicode_and_invalid_input_match_reference() {
        assert_eq!(
            parse_args(r#"CaMeRa fov '95' \"x\" "#).unwrap(),
            vec!["CaMeRa", "fov", "95", "\"x\""]
        );
        assert_eq!(
            parse_args("cmd \"hello world\" 跳躍😀").unwrap(),
            vec!["cmd", "hello world", "跳躍😀"]
        );
        assert_eq!(
            parse_args("cmd <FONT color=\"red\">two words</FONT>").unwrap(),
            vec!["cmd", "<FONT color=\"red\">two words</FONT>"]
        );
        assert!(parse_args(concat!("cmd ", "\\")).is_err());
        assert!(parse_args("cmd 'unfinished").is_err());
        assert!(parse_args("<broken>").is_err());
        assert_eq!(parse_args("\"").unwrap(), Vec::<String>::new());
        assert_eq!(parse_args("a\tb").unwrap(), vec!["a\tb"]);
        assert_eq!(
            strip_outer_html("<FONT>camera</FONT><FONT> fov 95</FONT>"),
            "camera fov 95"
        );
    }
}
