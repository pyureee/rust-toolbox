//! Small explicit conversions used by native ports of user-facing commands.
use anyhow::{ensure, Result};
pub struct BigInteger {
    pub low: u64,
    pub decimal: String,
    pub nonzero: bool,
}
pub fn number(value: &serde_json::Value) -> f64 {
    use serde_json::Value;
    match value {
        Value::Null => 0.0,
        Value::Bool(value) => {
            if *value {
                1.0
            } else {
                0.0
            }
        }
        Value::Number(value) => value.as_f64().unwrap_or(f64::NAN),
        Value::String(value) => number_string(value),
        Value::Array(values) => {
            fn string(value: &Value) -> String {
                match value {
                    Value::Null => String::new(),
                    Value::Array(values) => values.iter().map(string).collect::<Vec<_>>().join(","),
                    Value::Object(_) => "[object Object]".into(),
                    Value::String(value) => value.clone(),
                    other => other.to_string(),
                }
            }
            number_string(&values.iter().map(string).collect::<Vec<_>>().join(","))
        }
        Value::Object(_) => f64::NAN,
    }
}
pub fn number_string(value: &str) -> f64 {
    let value =
        value.trim_matches(|character: char| character.is_whitespace() || character == '\u{feff}');
    if value.is_empty() {
        return 0.0;
    }
    for (prefix, radix) in [
        ("0x", 16),
        ("0X", 16),
        ("0b", 2),
        ("0B", 2),
        ("0o", 8),
        ("0O", 8),
    ] {
        if let Some(digits) = value.strip_prefix(prefix) {
            if digits.is_empty() {
                return f64::NAN;
            }
            return digits
                .chars()
                .try_fold(0.0, |number, character| {
                    character
                        .to_digit(radix)
                        .filter(|_| character.is_ascii())
                        .map(|digit| number * f64::from(radix) + f64::from(digit))
                })
                .unwrap_or(f64::NAN);
        }
    }
    let number = value.parse::<f64>().unwrap_or(f64::NAN);
    if number.is_infinite()
        && value
            .chars()
            .any(|character| character.is_alphabetic() && !matches!(character, 'e' | 'E'))
        && !matches!(value, "Infinity" | "+Infinity" | "-Infinity")
    {
        f64::NAN
    } else {
        number
    }
}
pub fn timeout(value: f64) -> u64 {
    if !value.is_finite() || value < 1.0 || value > 2147483647.0 {
        1
    } else {
        value.trunc() as u64
    }
}
pub fn parse_int(text: &str, radix: Option<u32>) -> f64 {
    let text = text
        .trim_start_matches(|character: char| character.is_whitespace() || character == '\u{feff}');
    let (negative, text) = if let Some(text) = text.strip_prefix('-') {
        (true, text)
    } else {
        (false, text.strip_prefix('+').unwrap_or(text))
    };
    let (hex, text) = if (radix.is_none() || radix == Some(16))
        && (text.starts_with("0x") || text.starts_with("0X"))
    {
        (true, &text[2..])
    } else {
        (false, text)
    };
    let radix = radix.unwrap_or(if hex { 16 } else { 10 });
    if !(2..=36).contains(&radix) {
        return f64::NAN;
    }
    let mut value = 0.0;
    let mut any = false;
    for character in text.chars() {
        let Some(digit) = character.to_digit(radix).filter(|_| character.is_ascii()) else {
            break;
        };
        any = true;
        value = value * f64::from(radix) + f64::from(digit);
    }
    if !any {
        f64::NAN
    } else if negative {
        -value
    } else {
        value
    }
}
pub fn display(value: f64) -> String {
    if value == 0.0 {
        "0".into()
    } else if value == f64::INFINITY {
        "Infinity".into()
    } else if value == f64::NEG_INFINITY {
        "-Infinity".into()
    } else {
        value.to_string()
    }
}
pub fn bigint(text: &str) -> Result<BigInteger> {
    let text =
        text.trim_matches(|character: char| character.is_whitespace() || character == '\u{feff}');
    let (negative, signed, digits) = if let Some(rest) = text.strip_prefix('-') {
        (true, true, rest)
    } else if let Some(rest) = text.strip_prefix('+') {
        (false, true, rest)
    } else {
        (false, false, text)
    };
    let (radix, digits, prefixed) = if let Some(rest) = digits
        .strip_prefix("0x")
        .or_else(|| digits.strip_prefix("0X"))
    {
        (16, rest, true)
    } else if let Some(rest) = digits
        .strip_prefix("0o")
        .or_else(|| digits.strip_prefix("0O"))
    {
        (8, rest, true)
    } else if let Some(rest) = digits
        .strip_prefix("0b")
        .or_else(|| digits.strip_prefix("0B"))
    {
        (2, rest, true)
    } else {
        (10, digits, false)
    };
    ensure!(!(signed && prefixed), "Invalid BigInt sign/prefix");
    ensure!(!digits.is_empty() || text.is_empty(), "Invalid BigInt");
    let mut decimal = vec![0u32];
    let mut low = 0u64;
    for character in digits.chars() {
        ensure!(character.is_ascii(), "Invalid BigInt digit");
        let digit = character
            .to_digit(radix)
            .ok_or_else(|| anyhow::anyhow!("Invalid BigInt digit"))?;
        low = low
            .wrapping_mul(u64::from(radix))
            .wrapping_add(u64::from(digit));
        let mut carry = digit;
        for value in &mut decimal {
            let next = *value * radix + carry;
            *value = next % 10;
            carry = next / 10;
        }
        while carry > 0 {
            decimal.push(carry % 10);
            carry /= 10;
        }
    }
    while decimal.len() > 1 && decimal.last() == Some(&0) {
        decimal.pop();
    }
    let nonzero = decimal.iter().any(|digit| *digit != 0);
    let mut display = decimal
        .iter()
        .rev()
        .map(|digit| char::from_digit(*digit, 10).unwrap())
        .collect::<String>();
    if negative && nonzero {
        display.insert(0, '-');
        low = low.wrapping_neg();
    }
    Ok(BigInteger {
        low,
        decimal: display,
        nonzero,
    })
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bigint_strings_keep_display_and_dataview_uint64_wrapping() {
        assert_eq!(bigint("18446744073709551616").unwrap().low, 0);
        assert_eq!(bigint("-1").unwrap().low, u64::MAX);
        assert_eq!(
            bigint("0x10000000000000001").unwrap().decimal,
            "18446744073709551617"
        );
        assert_eq!(bigint("0x10000000000000001").unwrap().low, 1);
        assert!(!bigint("").unwrap().nonzero);
        assert!(bigint("-0x1").is_err());
    }
}
