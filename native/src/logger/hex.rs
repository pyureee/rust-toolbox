use serde_json::{json, Value};
fn whitespace(c: char) -> bool {
    matches!(
        c,
        '\t' | '\n' | '\u{b}' | '\u{c}' | '\r' | ' ' | '\u{a0}' | '\u{1680}' | '\u{2000}'
            ..='\u{200a}'
                | '\u{2028}'
                | '\u{2029}'
                | '\u{202f}'
                | '\u{205f}'
                | '\u{3000}'
                | '\u{feff}'
    )
}
/// ECMAScript's decimal/exponent presentation boundaries, using serde's native
/// shortest-roundtrip float conversion. No JS numeric interpreter is embedded.
pub fn number(value: f64) -> String {
    if value == 0. {
        return "0".into();
    }
    if value.is_nan() {
        return "NaN".into();
    }
    if value.is_infinite() {
        return if value > 0. { "Infinity" } else { "-Infinity" }.into();
    }
    let negative = value < 0.;
    let raw = serde_json::to_string(&value.abs()).unwrap();
    let (coefficient, exponent) = raw
        .split_once(['e', 'E'])
        .map(|(a, b)| (a, b.parse::<i32>().unwrap()))
        .unwrap_or((&raw, 0));
    let point = coefficient.find('.').unwrap_or(coefficient.len()) as i32;
    let mut digits = coefficient.replace('.', "");
    while digits.len() > 1 && digits.ends_with('0') {
        digits.pop();
    }
    let position = point + exponent;
    let mut result = if position > 0 && position <= 21 {
        if position as usize >= digits.len() {
            digits.clone() + &"0".repeat(position as usize - digits.len())
        } else {
            let at = position as usize;
            format!("{}.{}", &digits[..at], &digits[at..])
        }
    } else if position <= 0 && position > -6 {
        format!("0.{}{}", "0".repeat((-position) as usize), digits)
    } else {
        let tail = if digits.len() > 1 {
            format!(".{}", &digits[1..])
        } else {
            String::new()
        };
        let exponent = position - 1;
        format!(
            "{}{tail}e{}{exponent}",
            &digits[..1],
            if exponent >= 0 { "+" } else { "" }
        )
    };
    if negative {
        result.insert(0, '-');
    }
    result
}
#[derive(Clone, Debug)]
pub struct Decoded {
    pub value: Value,
    pub string_units: Vec<u16>,
}
pub fn read(text: &str) -> Decoded {
    let mut text: String = text.chars().filter(|c| !whitespace(*c)).collect();
    if text.len() % 2 != 0 {
        text.insert(0, '0');
    }
    if text.is_empty() || text.len() > 510 || !text.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Decoded {
            value: json!("invalid hex"),
            string_units: vec![],
        };
    }
    let bytes: Vec<_> = (0..text.len())
        .step_by(2)
        .map(|at| u8::from_str_radix(&text[at..at + 2], 16).unwrap())
        .collect();
    let mut padded = [0u8; 8];
    let length = bytes.len().min(8);
    padded[..length].copy_from_slice(&bytes[..length]);
    let units: Vec<_> = bytes
        .chunks_exact(2)
        .map(|chunk| u16::from_le_bytes([chunk[0], chunk[1]]))
        .collect();
    let length = bytes.len();
    let numeric = |width: usize, value: String| {
        if length > width {
            "overflow".into()
        } else {
            value
        }
    };
    Decoded {
        value: json!({"int16":numeric(2,i16::from_le_bytes(padded[..2].try_into().unwrap()).to_string()),"int32":numeric(4,i32::from_le_bytes(padded[..4].try_into().unwrap()).to_string()),"int64":numeric(8,i64::from_le_bytes(padded).to_string()),"float":numeric(4,number(f64::from(f32::from_le_bytes(padded[..4].try_into().unwrap())))),"double":numeric(8,number(f64::from_le_bytes(padded))),"string":String::from_utf16_lossy(&units)}),
        string_units: units,
    }
}
#[inline]
fn push_byte(out: &mut String, byte: u8) {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    out.push(char::from(DIGITS[usize::from(byte >> 4)]));
    out.push(char::from(DIGITS[usize::from(byte & 0x0f)]));
}

pub(crate) fn encode(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for &byte in bytes {
        push_byte(&mut out, byte);
    }
    out
}

pub fn view(bytes: &[u8]) -> (String, String) {
    let breaks = bytes.len().saturating_sub(1) / 20;
    let mut hex = String::with_capacity(bytes.len() * 2 + bytes.len().div_ceil(4) + breaks);
    let mut ascii = String::with_capacity(bytes.len() + breaks);
    for (at, line) in bytes.chunks(20).enumerate() {
        if at != 0 {
            hex.push('\n');
            ascii.push('\n');
        }
        for chunk in line.chunks(4) {
            for &byte in chunk {
                push_byte(&mut hex, byte);
                ascii.push(if byte.is_ascii_graphic() { char::from(byte) } else { '.' });
            }
            hex.push(' ');
        }
    }
    (hex, ascii)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn compact_and_grouped_hex_match_reference_at_every_byte_and_line_boundary() {
        let bytes: Vec<u8> = (0..=255).collect();
        for len in 0..=bytes.len() {
            let input = &bytes[..len];
            let expected = input.iter().map(|b| format!("{b:02x}")).collect::<String>();
            assert_eq!(encode(input), expected);
            let (hex, ascii) = view(input);
            let mut grouped = String::new();
            let mut readable = String::new();
            for (index, &byte) in input.iter().enumerate() {
                if index != 0 && index % 20 == 0 {
                    grouped.push('\n');
                    readable.push('\n');
                }
                grouped.push_str(&format!("{byte:02x}"));
                if index % 4 == 3 || index + 1 == len {
                    grouped.push(' ');
                }
                readable.push(if (33..127).contains(&byte) { char::from(byte) } else { '.' });
            }
            assert_eq!((hex, ascii), (grouped, readable));
        }
    }
}
