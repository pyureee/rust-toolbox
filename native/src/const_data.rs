//! Import the non-executable object-literal subset of legacy config scripts.
//! Expressions, calls, getters and functions are rejected, never evaluated.
use anyhow::{bail, ensure, Context, Result};
use serde_json::{Map, Value};
struct Parser {
    chars: Vec<char>,
    at: usize,
    depth: usize,
}
impl Parser {
    fn skip(&mut self) -> Result<()> {
        loop {
            while self.chars.get(self.at).is_some_and(|c| c.is_whitespace()) {
                self.at += 1;
            }
            if self.chars.get(self.at..self.at + 2) == Some(&['/', '/']) {
                while self.chars.get(self.at).is_some_and(|c| *c != '\n') {
                    self.at += 1;
                }
                continue;
            }
            if self.chars.get(self.at..self.at + 2) == Some(&['/', '*']) {
                self.at += 2;
                while self.chars.get(self.at..self.at + 2) != Some(&['*', '/']) {
                    ensure!(
                        self.at < self.chars.len(),
                        "Unterminated configuration comment"
                    );
                    self.at += 1;
                }
                self.at += 2;
                continue;
            }
            return Ok(());
        }
    }
    fn take(&mut self, expected: char) -> Result<()> {
        self.skip()?;
        ensure!(
            self.chars.get(self.at) == Some(&expected),
            "Expected {expected} in configuration data"
        );
        self.at += 1;
        Ok(())
    }
    fn word(&mut self) -> Result<String> {
        self.skip()?;
        let start = self.at;
        while self
            .chars
            .get(self.at)
            .is_some_and(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '$'))
        {
            self.at += 1;
        }
        ensure!(self.at > start, "Expected literal configuration key");
        Ok(self.chars[start..self.at].iter().collect())
    }
    fn string(&mut self) -> Result<String> {
        let quote = self.chars[self.at];
        self.at += 1;
        let mut out = String::new();
        loop {
            let c = *self
                .chars
                .get(self.at)
                .context("Unterminated configuration string")?;
            self.at += 1;
            if c == quote {
                return Ok(out);
            }
            if c == '\\' {
                let escape = *self
                    .chars
                    .get(self.at)
                    .context("Unterminated configuration escape")?;
                self.at += 1;
                out.push(match escape {
                    'n' => '\n',
                    'r' => '\r',
                    't' => '\t',
                    'b' => '\u{8}',
                    'f' => '\u{c}',
                    'v' => '\u{b}',
                    '0' => '\0',
                    'u' | 'x' => {
                        let count = if escape == 'u' { 4 } else { 2 };
                        let mut code = 0;
                        for _ in 0..count {
                            let digit = *self
                                .chars
                                .get(self.at)
                                .context("Invalid configuration escape")?;
                            self.at += 1;
                            code = code * 16 + digit.to_digit(16).context("Invalid hex escape")?;
                        }
                        char::from_u32(code)
                            .context("Unsupported surrogate escape in configuration")?
                    }
                    other => other,
                });
            } else {
                out.push(c);
            }
        }
    }
    fn value(&mut self) -> Result<Value> {
        ensure!(self.depth < 128, "Configuration nesting limit exceeded");
        self.depth += 1;
        let result = self.value_inner();
        self.depth -= 1;
        result
    }
    fn value_inner(&mut self) -> Result<Value> {
        self.skip()?;
        let c = *self
            .chars
            .get(self.at)
            .context("Missing configuration value")?;
        match c {
            '{' => {
                self.at += 1;
                let mut values = Map::new();
                loop {
                    self.skip()?;
                    if self.chars.get(self.at) == Some(&'}') {
                        self.at += 1;
                        break;
                    }
                    let key = if self
                        .chars
                        .get(self.at)
                        .is_some_and(|c| matches!(c, '\'' | '"'))
                    {
                        self.string()?
                    } else {
                        self.word()?
                    };
                    self.take(':')?;
                    let value = self.value()?;
                    values.insert(key, value);
                    self.skip()?;
                    if self.chars.get(self.at) == Some(&',') {
                        self.at += 1;
                    } else {
                        self.take('}')?;
                        break;
                    }
                }
                Ok(Value::Object(values))
            }
            '[' => {
                self.at += 1;
                let mut values = vec![];
                loop {
                    self.skip()?;
                    if self.chars.get(self.at) == Some(&']') {
                        self.at += 1;
                        break;
                    }
                    if self.chars.get(self.at) == Some(&',') {
                        values.push(Value::Null);
                        self.at += 1;
                        continue;
                    }
                    values.push(self.value()?);
                    self.skip()?;
                    if self.chars.get(self.at) == Some(&',') {
                        self.at += 1;
                    } else {
                        self.take(']')?;
                        break;
                    }
                }
                Ok(Value::Array(values))
            }
            '\'' | '"' => Ok(Value::String(self.string()?)),
            '-' | '+' | '0'..='9' => {
                let start = self.at;
                self.at += 1;
                while self
                    .chars
                    .get(self.at)
                    .is_some_and(|c| c.is_ascii_digit() || matches!(c, '.' | 'e' | 'E' | '+' | '-'))
                {
                    self.at += 1;
                }
                let number: String = self.chars[start..self.at].iter().collect();
                let number = number.strip_prefix('+').unwrap_or(&number);
                serde_json::from_str(number).context("Unsupported configuration number")
            }
            _ => match self.word()?.as_str() {
                "true" => Ok(Value::Bool(true)),
                "false" => Ok(Value::Bool(false)),
                "null" => Ok(Value::Null),
                _ => bail!("Executable expression in configuration data"),
            },
        }
    }
}
pub fn literal(source: &str) -> Result<Value> {
    ensure!(
        source.len() <= 16 * 1024 * 1024,
        "Configuration data exceeds import limit"
    );
    let source = source.trim_start_matches('\u{feff}');
    let mut parser = Parser {
        chars: source.chars().collect(),
        at: 0,
        depth: 0,
    };
    parser.skip()?;
    let prefix = "module.exports";
    for c in prefix.chars() {
        parser.take(c)?;
    }
    parser.take('=')?;
    let value = parser.value()?;
    parser.skip()?;
    if parser.chars.get(parser.at) == Some(&';') {
        parser.at += 1;
    }
    parser.skip()?;
    ensure!(
        parser.at == parser.chars.len(),
        "Trailing executable configuration code"
    );
    Ok(value)
}
pub fn object(source: &str) -> Result<Value> {
    let value = literal(source)?;
    ensure!(value.is_object(), "Configuration export must be an object");
    Ok(value)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn config_objects_accept_data_and_reject_executable_content() {
        assert_eq!(
            object(
                "// config\n module.exports = {enabled:true, radius:180, list:[1,2,], text:'hi',};"
            )
            .unwrap()["list"],
            serde_json::json!([1, 2])
        );
        for source in [
            "module.exports = {x:Date.now()};",
            "module.exports = {x:()=>1};",
            "module.exports = {}; process.exit()",
            "module.exports = {x: 1+2};",
        ] {
            assert!(object(source).is_err());
        }
    }
}
