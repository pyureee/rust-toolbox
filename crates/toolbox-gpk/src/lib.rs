//! TERA's package maps, and putting packages into the session folder of a game that starts.
use anyhow::{ensure, Result};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    io::Read,
    path::{Path, PathBuf},
};

/// How a GPK begins.
pub const MAGIC: u32 = 0x9e2a_83c1;

// lib/package-map.js: TERA's package maps are plain text scrambled with a fixed key.

const KEY: &[u8] = b"GeneratePackageMapper";
const SWAPS: [(usize, usize); 8] = [
    (0, 12),
    (1, 6),
    (2, 9),
    (3, 4),
    (5, 14),
    (7, 10),
    (8, 13),
    (11, 15),
];

fn shuffle_blocks(bytes: &mut [u8]) {
    for block in bytes.chunks_exact_mut(16) {
        for (a, b) in SWAPS {
            block.swap(a, b);
        }
    }
}

fn mirror_odd_bytes(bytes: &mut [u8]) {
    if bytes.is_empty() {
        return;
    }
    let (mut i, mut j) = (1, bytes.len() - 1);
    while i < j {
        bytes.swap(i, j);
        i += 2;
        j = j.saturating_sub(2);
    }
}

fn xor_key(bytes: &mut [u8]) {
    for (index, byte) in bytes.iter_mut().enumerate() {
        *byte ^= KEY[index % KEY.len()];
    }
}

/// File bytes to map text. Each byte is one latin1 character, as in the original.
pub fn decode(file: &[u8]) -> String {
    let mut bytes = file.to_vec();
    shuffle_blocks(&mut bytes);
    mirror_odd_bytes(&mut bytes);
    xor_key(&mut bytes);
    bytes.into_iter().map(char::from).collect()
}

/// Map text to file bytes (Node's latin1 encoding keeps the low byte of each character).
pub fn encode(text: &str) -> Vec<u8> {
    let mut bytes: Vec<u8> = text.chars().map(|c| c as u32 as u8).collect();
    xor_key(&mut bytes);
    mirror_odd_bytes(&mut bytes);
    shuffle_blocks(&mut bytes);
    bytes
}

pub fn sha256(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

/// Streams `path` through SHA-256 using a fixed 64 KiB buffer so large GPKs
/// never need to be loaded into memory just to verify their checksum.
pub fn sha256_file(path: &Path) -> Result<String> {
    let mut file = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let read = file.read(&mut buf)?;
        if read == 0 {
            break;
        }
        hasher.update(&buf[..read]);
    }
    Ok(format!("{:x}", hasher.finalize()))
}

/// The game interface writes the session maps (`cpm`, `pm`) only for a session package `X.gpk`
/// whose top-level objects `Obj` match game map entries `X.Obj` (seen live: a package under a game
/// name without those objects gets no maps). In the original Toolbox, Instant Everything's card
/// window GPK did that, and Ninja Skill Colors used those maps; the native build has no other
/// session package. So this mod installs that same GPK as an anchor (`data/S1UI_CardComposeWindow.gpk`,
/// imported from Instant Everything). The interface then writes the maps with the card window
/// redirected, and the reroute is based on the game's own maps, which undoes the redirect: the game
/// never loads the anchor.
pub const ANCHOR: &str = "S1UI_CardComposeWindow";
pub const ANCHOR_SHA256: &str = "812ce57e62351d84159bab36c44376bc3b78714f37f0dff8d03dfe2df5f21839";

/// Links `target` to `source` like Toolbox does, so the interface sees the same folder as with the
/// original; copies the file via the OS when the link cannot be made, without loading it into RAM.
pub fn install_package_file(source: &Path, target: &Path) -> Result<()> {
    #[cfg(windows)]
    if let Ok(source) = std::path::absolute(source) {
        if std::os::windows::fs::symlink_file(&source, target).is_ok() {
            return Ok(());
        }
    }
    fs::copy(source, target)?;
    Ok(())
}

/// Links `target` to `source` like Toolbox does, so the interface sees the same folder as with the
/// original; copies the file when the link cannot be made.
pub fn install_package(source: &Path, target: &Path, bytes: &[u8]) -> Result<()> {
    #[cfg(windows)]
    if let Ok(source) = std::path::absolute(source) {
        if std::os::windows::fs::symlink_file(&source, target).is_ok() {
            return Ok(());
        }
    }
    let _ = source;
    fs::write(target, bytes)?;
    Ok(())
}

/// Reads and checks a mod's own copy of the anchor (see ANCHOR).
pub fn read_anchor(module: &Path) -> Result<(PathBuf, Vec<u8>)> {
    let source = module.join("data").join(format!("{ANCHOR}.gpk"));
    let bytes = fs::read(&source).unwrap_or_default();
    ensure!(
        sha256(&bytes) == ANCHOR_SHA256,
        "data/{ANCHOR}.gpk is missing or damaged (it comes from Instant Everything's client folder)."
    );
    Ok((source, bytes))
}

/// Makes the interface write the session maps. Never loaded by the game. Both effect mods need it,
/// and writing over a link would change the file it points at, so it is only put there once.
pub fn install_anchor(folder: &Path, (source, bytes): &(PathBuf, Vec<u8>)) -> Result<()> {
    let target = folder.join(format!("{ANCHOR}.gpk"));
    if !target.exists() {
        install_package(source, &target, bytes)?;
    }
    Ok(())
}

