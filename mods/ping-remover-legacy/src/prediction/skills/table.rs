use crate::compact_attributes::{Cell, Pool};
use aes::{
    cipher::{Block, BlockDecrypt, KeyInit},
    Aes128,
};
use anyhow::{ensure, Context, Result};
use serde_json::Value;
use std::{borrow::Cow, sync::Arc};
const KEY: [u8; 16] = [
    12, 48, 115, 43, 6, 95, 130, 113, 214, 195, 46, 139, 213, 101, 23, 128,
];
const IV: [u8; 16] = [
    103, 5, 153, 193, 201, 144, 186, 121, 247, 219, 54, 80, 215, 88, 14, 7,
];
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
fn decode_json_text(raw: &[u8]) -> Result<(Cow<'_, str>, bool)> {
    ensure!(
        raw.len() <= 16 * 1024 * 1024,
        "Skill table exceeds the import limit"
    );
    let plain = match std::str::from_utf8(raw) {
        Ok(s) => Cow::Borrowed(s),
        Err(_) => String::from_utf8_lossy(raw),
    };
    let trimmed = plain.trim_start_matches(whitespace);
    if trimmed.starts_with('{') {
        let offset = trimmed.as_ptr() as usize - plain.as_ptr() as usize;
        return Ok((
            match plain {
                Cow::Borrowed(s) => Cow::Borrowed(&s[offset..]),
                Cow::Owned(s) => Cow::Owned(s[offset..].to_owned()),
            },
            false,
        ));
    }
    ensure!(
        raw.len() >= 18,
        "Encrypted skill table has no complete block"
    );
    let cipher = Aes128::new_from_slice(&KEY)
        .map_err(|_| anyhow::anyhow!("Invalid legacy skill key"))?;
    let mut previous = IV;
    let mut decrypted = Vec::with_capacity(raw.len() - 2);
    for bytes in raw[2..].chunks_exact(16) {
        let mut block = Block::<Aes128>::clone_from_slice(bytes);
        cipher.decrypt_block(&mut block);
        for (index, value) in block.iter_mut().enumerate() {
            *value ^= previous[index];
        }
        decrypted.extend_from_slice(&block);
        previous.copy_from_slice(bytes);
    }
    decrypted.retain(|&b| b != 0);
    let text = match String::from_utf8(decrypted) {
        Ok(s) => s,
        Err(err) => String::from_utf8_lossy(err.as_bytes()).into_owned(),
    };
    Ok((Cow::Owned(text), true))
}
pub fn parse(raw: &[u8]) -> Result<Value> {
    let (text, encrypted) = decode_json_text(raw)?;
    let value: Value = serde_json::from_str(&text).context(if encrypted {
        "Invalid decrypted skill table"
    } else {
        "Invalid plain skill table"
    })?;
    ensure!(value.is_object(), "Skill table must contain an object");
    Ok(value)
}
pub fn parse_into_pool(raw: &[u8]) -> Result<(Arc<Pool>, Vec<(String, Cell)>)> {
    let (text, encrypted) = decode_json_text(raw)?;
    crate::compact_attributes::streaming::parse_top_level_object_into_pool(&text).context(
        if encrypted {
            "Invalid decrypted skill table"
        } else {
            "Invalid plain skill table"
        },
    )
}
