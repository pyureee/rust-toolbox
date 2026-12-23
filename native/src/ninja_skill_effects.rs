//! Ninja Skill Effects: native port of june's "cute-ninja" client mod (17.0.0, pinned in
//! `docs/ninja-skill-effects-reference-17.0.0`; it grew out of "ninja-red-trial", Ninja Skill Colors
//! 13.0.0). It recolors Ninja skill effects with the colors set in the module's `config.json`, without
//! changing the game's files:
//!
//! 1. When a newly started game connects, and before the interface is told to install the session
//!    packages, the colors in `config.json` are built into `data/selected.gpk` (`colors::build`, a port
//!    of lib/colors.js), which is linked (or copied) into the session folder `S1Game\CookedPC\_RustTB`
//!    as `NinjaSkillColors.gpk` (the client must be the one the effects were built from). With every
//!    skill at "default" nothing is installed and the game keeps its own effects.
//! 2. When the interface reports `installgpksresult`, and before the game is resumed, the session
//!    copies of the package maps in that folder (`cpm`, `pm`) are rerouted so the recolored effects
//!    load from that package (`reroute`, a port of lib/session-routes.js and lib/package-map.js).
//! 3. When the game disconnects the package and the session folder are removed again.
//!
//! One deliberate difference: the Inner Harmony screen border is recolored from the game's own values
//! (`colors::border`), keeping its original look. The original used Toolbox's `_Toolbox` folder; the
//! native interface handshake uses `_RustTB`, so the package's cpm group is `_RustTB\NinjaSkillColors`.
use crate::priest_colors::{Look, PriestColors};
use anyhow::{bail, ensure, Context, Result};
use serde::Deserialize;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    fs,
    io::Write,
    path::{Path, PathBuf},
    sync::Mutex,
};

mod colors;
mod flame;
mod pkgio;
mod ui;

pub const ID: &str = "ninja-skill-effects";
/// The JavaScript mod this port replaces; its folder name is accepted by "Install mod folder".
pub const SOURCE_ID: &str = "cute-ninja";
/// The session package folder the native bridge hands to the game interface. The interface refuses
/// long package paths ("Path too long!", seen live with `_RustToolbox`), so this stays no longer than
/// the original Toolbox's `_Toolbox`.
pub const SESSION_FOLDER: &str = "_RustTB";
/// The GPKs a native profile may hold, relative to the profile's `modules` folder: the base package
/// the colors are built from, the package built from `config.json`, and the session map anchor.
pub const PROFILE_PACKAGE: &str = "ninja-skill-effects/data/NinjaSkillColors.gpk";
pub const PROFILE_SELECTED: &str = "ninja-skill-effects/data/selected.gpk";
pub const PROFILE_ANCHOR: &str = "ninja-skill-effects/data/S1UI_CardComposeWindow.gpk";
/// The selected package, next to the base package in `data`.
const SELECTED: &str = "selected.gpk";
pub(crate) const GPK_MAGIC: u32 = 0x9e2a_83c1;
const VERSION: &str = "17.0.0";

// ---------------------------------------------------------------------------------------------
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

// ---------------------------------------------------------------------------------------------
// data/routes.json

#[derive(Clone, Debug, Deserialize)]
pub struct Checked {
    pub file: String,
    pub sha256: String,
}
#[derive(Clone, Debug, Deserialize)]
pub struct Screen {
    pub logical: String,
    pub key: String,
    pub name: String,
    pub offset: usize,
    pub size: usize,
    pub original: Checked,
}
#[derive(Clone, Debug, Deserialize)]
pub struct Effect {
    pub logical: String,
    pub key: String,
    pub name: String,
    pub offset: usize,
    pub size: usize,
    pub group: String,
    pub old: String,
    /// A recolored interface package (`ui`), not an effect.
    #[serde(default)]
    pub interface: bool,
}
/// `data/routes.json`, or the session spec of a selected package (only the recolored effects, and the
/// screen border only when Inner Harmony has a color).
#[derive(Clone, Debug, Deserialize)]
pub struct Spec {
    pub package: Checked,
    pub client: Checked,
    pub screen: Option<Screen>,
    pub effects: Vec<Effect>,
}

pub(crate) fn sha256(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn check(ok: bool, message: impl Into<String>) -> Result<()> {
    if !ok {
        bail!("{}", message.into());
    }
    Ok(())
}

/// The cpm group name is the package path under CookedPC without ".gpk".
pub fn group_name(spec: &Spec, folder: &str) -> String {
    let file = &spec.package.file;
    let stem = if file.len() >= 4 && file[file.len() - 4..].eq_ignore_ascii_case(".gpk") {
        &file[..file.len() - 4]
    } else {
        file
    };
    format!("{folder}\\{stem}")
}

fn cpm_row(key: &str, name: &str, offset: usize, size: usize) -> String {
    format!("{key},{name},{offset},{size},|")
}

fn is_package_at(pkg: &[u8], offset: usize, size: usize) -> bool {
    offset
        .checked_add(size)
        .is_some_and(|end| end <= pkg.len())
        && offset + 4 <= pkg.len()
        && u32::from_le_bytes(pkg[offset..offset + 4].try_into().unwrap()) == GPK_MAGIC
}

/// Returns the new (cpm, pm) file bytes. Fails, changing nothing, if the maps are not the ones this
/// mod was built for, or if another mod already reroutes any of these effects. `folder` is the
/// session folder the package sits in (the original always used `_Toolbox`).
pub fn reroute(
    cpm_bytes: &[u8],
    pm_bytes: &[u8],
    pkg: &[u8],
    spec: &Spec,
    folder: &str,
    with_screen: bool,
) -> Result<(Vec<u8>, Vec<u8>)> {
    check(sha256(pkg) == spec.package.sha256, "Unexpected effect package")?;
    let group = group_name(spec, folder);
    let cpm = decode(cpm_bytes);
    let pm = decode(pm_bytes);
    check(
        cpm.ends_with('!') && !cpm.contains(&format!("{group}?")),
        "Unexpected Toolbox map",
    )?;

    let mut logical_map = pm.clone();
    let ui_manifest = ui::load()?;
    let mut removed = vec![];
    let mut added = String::new();
    for effect in &spec.effects {
        let direct = effect.interface && ui_manifest.packages.iter().any(|p|
            p.direct && p.logical == effect.logical && p.key == effect.key && p.old == effect.old
        );
        if effect.interface && effect.name.starts_with(ui::PRIVATE) {
            let source = spec.effects.iter().find(|r|
                r.interface && r.logical == effect.logical && r.old == effect.old && r.key != effect.key
            ).context("Missing original shortcut route")?;
            let old = format!("{},{}|", source.logical, source.key);
            let new = format!("{},{}|", effect.logical, effect.key);
            check(logical_map.matches(&old).count() == 1 && !cpm.contains(&effect.key)
                && !logical_map.contains(&effect.key) && is_package_at(pkg, effect.offset, effect.size),
                "Unexpected private interface route")?;
            logical_map = logical_map.replacen(&old, &new, 1);
            added += &cpm_row(&effect.key, &effect.name, effect.offset, effect.size);
            continue;
        }
        check(
            if direct { !pm.contains(&format!(",{}|", effect.key)) }
            else { pm.contains(&format!("{},{}|", effect.logical, effect.key)) },
            format!("Unexpected logical route {}", effect.logical),
        )?;

        let old_row = format!("{}|", effect.old);
        let at = cpm.find(&old_row);
        let key = format!("{},", effect.key);
        let only_row_for_key = at.is_some() && cpm.find(&key) == at && cpm.rfind(&key) == at;
        check(
            only_row_for_key,
            format!("Missing or duplicate {}", effect.key),
        )?;
        let at = at.unwrap();

        // `at` starts an ASCII row, so both slices end on character boundaries.
        let group_start = cpm[..at + 1].rfind('!').map_or(0, |index| index + 1);
        check(
            cpm[group_start..].starts_with(&format!("{}?", effect.group)),
            format!("Other override for {}", effect.key),
        )?;
        check(
            is_package_at(pkg, effect.offset, effect.size),
            "Bad asset range",
        )?;

        removed.push((at, old_row.len()));
        added += &cpm_row(&effect.key, &effect.name, effect.offset, effect.size);
    }

    removed.sort_by_key(|(at, _)| *at);
    let mut kept = String::with_capacity(cpm.len());
    let mut pos = 0;
    for (at, length) in removed {
        check(at >= pos, "Overlapping entries")?;
        kept += &cpm[pos..at];
        pos = at + length;
    }
    kept += &cpm[pos..];

    let mut new_pm = if logical_map == pm { pm_bytes.to_vec() } else { encode(&logical_map) };
    if let Some(screen) = spec.screen.as_ref().filter(|_| with_screen) {
        check(
            !cpm.contains(&format!("{},", screen.key))
                && !pm.contains(&format!("{},", screen.logical))
                && pm.ends_with('|'),
            "Existing screen override",
        )?;
        check(
            is_package_at(pkg, screen.offset, screen.size)
                && screen.offset + screen.size == pkg.len(),
            "Invalid overlay bounds",
        )?;
        added += &cpm_row(&screen.key, &screen.name, screen.offset, screen.size);

        let pm_text = format!("{logical_map}{},{}|", screen.logical, screen.key);
        new_pm = encode(&pm_text);
        check(decode(&new_pm) == pm_text, "Screen map round trip failed")?;
    }

    let cpm_text = format!("{kept}{group}?{added}!");
    let new_cpm = encode(&cpm_text);
    check(decode(&new_cpm) == cpm_text, "Map round trip failed")?;
    Ok((new_cpm, new_pm))
}

fn relative(base: &Path, file: &str) -> PathBuf {
    file.split('/').fold(base.to_path_buf(), |path, part| path.join(part))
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

/// The game's pm with every entry of the anchor package pointed at itself, as the interface does
/// for a session package (`Pkg.Object,Key|` becomes `Pkg.Object,Pkg.Object|`). None when the game
/// maps no object of that package.
fn anchored_pm(pm: &str) -> Option<(String, Vec<String>)> {
    redirected_pm(pm, ANCHOR)
}

fn redirected_pm(pm: &str, package: &str) -> Option<(String, Vec<String>)> {
    let prefix = format!("{package}.");
    let mut logical = vec![];
    let entries: Vec<String> = pm
        .split('|')
        .map(|entry| match entry.split_once(',') {
            Some((name, _)) if name.starts_with(&prefix) => {
                logical.push(name.to_owned());
                format!("{name},{name}")
            }
            _ => entry.to_owned(),
        })
        .collect();
    (!logical.is_empty()).then(|| (entries.join("|"), logical))
}

/// The game's maps with the packages of TCC in the session folder already put in, as the interface
/// does it: `pm` entries pointed at themselves, and the package's group added to `cpm`.
fn with_windows(session: &Path, game_cpm: &[u8], game_pm: &[u8], session_cpm: &[u8]) -> Result<(Vec<u8>, Vec<u8>)> {
    let installed: Vec<&str> = crate::tcc::files::WINDOWS.iter().map(|(name, ..)| *name)
        .filter(|name| session.join(format!("{name}.gpk")).exists()).collect();
    if installed.is_empty() { return Ok((game_cpm.to_vec(), game_pm.to_vec())); }
    let (mut cpm, mut pm, session) = (decode(game_cpm), decode(game_pm), decode(session_cpm));
    for package in installed {
        // A package the game's map doesn't know is left alone by the interface too.
        let Some((redirected, names)) = redirected_pm(&pm, package) else { continue };
        pm = redirected;
        let own = |group: &&str| names.iter().any(|name| group.contains(&format!("{name},")));
        let groups: Vec<&str> = session.split('!').filter(own).filter(|group| !cpm.contains(*group)).collect();
        check(!groups.is_empty(), format!("The interface did not install {package}"))?;
        for group in groups { cpm += group; cpm.push('!'); }
    }
    Ok((encode(&cpm), encode(&pm)))
}

fn sorted_entries(text: &str) -> Vec<&str> {
    let mut entries: Vec<&str> = text.split('|').filter(|entry| !entry.is_empty()).collect();
    entries.sort_unstable();
    entries
}

fn game_maps(cooked_pc: &Path) -> Result<(Vec<u8>, Vec<u8>)> {
    Ok((
        fs::read(cooked_pc.join("CompositePackageMapper.dat"))?,
        fs::read(cooked_pc.join("PkgMapper.dat"))?,
    ))
}

/// What became of each mod's effects. One that cannot be rerouted keeps the game's own effects and
/// does not stop the other.
struct Applied {
    /// True if the screen border was rerouted too. It is skipped when the client's screen package
    /// differs from the one the border was built from, or when something else already maps that path.
    ninja: Option<Result<bool>>,
    priest: Option<Result<()>>,
}

/// Rewrites cpm and pm in `CookedPC\<folder>`.
fn apply(
    cooked_pc: &Path,
    ninja: Option<&Spec>,
    priest: Option<(&PriestColors, Look)>,
    folder: &str,
) -> Result<Applied> {
    let session = cooked_pc.join(folder);
    let read = |name: &str| fs::read(session.join(name));
    for name in ["cpm", "pm"] {
        check(
            fs::symlink_metadata(session.join(name)).is_ok_and(|meta| meta.is_file()),
            "Expected temporary Toolbox file",
        )?;
    }

    let old_cpm = read("cpm")?;
    let old_pm = read("pm")?;

    // The session maps must be the game's own plus the anchor redirect and those of TCC's window
    // packages, and nothing else. TCC's redirects stay; only the anchor's is undone.
    let (game_cpm, game_pm) = game_maps(cooked_pc)?;
    let (game_cpm, game_pm) = with_windows(&session, &game_cpm, &game_pm, &old_cpm)?;
    let game_pm_text = decode(&game_pm);
    let (expected_pm, anchored) =
        anchored_pm(&game_pm_text).context("The game maps no longer know the anchor package")?;
    // The interface writes its maps sorted, so compare entries, not text.
    check(
        sorted_entries(&decode(&old_pm)) == sorted_entries(&expected_pm),
        "Unexpected session package map",
    )?;
    let session_cpm = decode(&old_cpm);
    check(
        anchored
            .iter()
            .all(|name| session_cpm.contains(&format!("{name},"))),
        "Unexpected session composite map",
    )?;

    let (mut cpm, mut pm) = (game_cpm, game_pm);
    let ninja = ninja.map(|spec| -> Result<bool> {
        let with_screen = match &spec.screen {
            Some(screen) => {
                let screen_file = relative(cooked_pc, &screen.original.file);
                screen_file.exists()
                    && sha256(&fs::read(&screen_file)?) == screen.original.sha256
                    && !game_pm_text.contains(&format!("{},", screen.logical))
            }
            None => false,
        };
        (cpm, pm) = reroute(&cpm, &pm, &read(&spec.package.file)?, spec, folder, with_screen)?;
        Ok(with_screen)
    });
    let priest = priest.map(|(colors, look)| -> Result<()> {
        cpm = colors.reroute(&cpm, &pm, look, folder)?;
        Ok(())
    });

    // Write to a temporary file, then swap it in, but only if nothing changed the map meanwhile.
    let replace = |name: &str, expected: &[u8], bytes: &[u8]| -> Result<()> {
        let target = session.join(name);
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |time| time.as_nanos() as u64)
            ^ (u64::from(std::process::id()) << 32);
        let temp = session.join(format!("{name}.ninja-{nonce:016x}"));
        fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temp)?
            .write_all(bytes)?;
        let result = (|| -> Result<()> {
            check(
                read(name)? == expected && fs::read(&temp)? == bytes,
                "Session cache changed",
            )?;
            fs::rename(&temp, &target)?;
            Ok(())
        })();
        if temp.exists() {
            let _ = fs::remove_file(&temp);
        }
        result?;
        check(
            read(name)? == bytes,
            format!("Session cache verification failed for {name}"),
        )
    };

    // cpm first, so the screen entry in pm never points at a row that does not exist yet. pm is
    // always written: that also undoes the anchor redirect.
    replace("cpm", &old_cpm, &cpm)?;
    replace("pm", &old_pm, &pm)?;
    Ok(Applied { ninja, priest })
}

/// After a failed reroute: puts the game's own maps into the session maps, so the anchor redirect
/// never reaches the game. Returns false when there were no session maps to fix.
pub fn restore_game_maps(cooked_pc: &Path, folder: &str) -> Result<bool> {
    let session = cooked_pc.join(folder);
    let exists = |name: &str| {
        fs::symlink_metadata(session.join(name)).is_ok_and(|meta| meta.is_file())
    };
    if !exists("cpm") && !exists("pm") {
        return Ok(false);
    }
    let (cpm, pm) = game_maps(cooked_pc)?;
    // TCC's windows stay hidden when that is still possible.
    let (cpm, pm) = fs::read(session.join("cpm")).ok().and_then(|now| with_windows(&session, &cpm, &pm, &now).ok()).unwrap_or((cpm, pm));
    fs::write(session.join("cpm"), &cpm)?;
    fs::write(session.join("pm"), &pm)?;
    check(
        fs::read(session.join("cpm"))? == cpm && fs::read(session.join("pm"))? == pm,
        "Session map restore verification failed",
    )?;
    Ok(true)
}

// ---------------------------------------------------------------------------------------------
// index.js and Toolbox's GPKManager, for the native bridge.

/// One line for the Toolbox log; errors are shown as errors.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Line {
    /// The mod it is about.
    pub from: &'static str,
    pub error: bool,
    pub text: String,
}

fn priest_line(error: bool, text: String) -> Line {
    Line { from: crate::priest_colors::ID, error, text }
}
fn priest_failed(error: &anyhow::Error) -> Line {
    priest_line(true, format!("Using the game's own colors: {error:#}"))
}

struct Effects {
    module: PathBuf,
    spec: Spec,
}

#[derive(Default)]
struct Sessions {
    /// CookedPC of each connected client whose package is installed.
    installed: HashMap<u64, PathBuf>,
    /// Clients whose maps still need rerouting when their packages are ready.
    pending: HashMap<u64, Pending>,
}
#[derive(Default)]
struct Pending {
    cooked: PathBuf,
    /// The session spec of the Ninja package it got.
    ninja: Option<Spec>,
    priest: Option<Look>,
}

/// Writes `path` through a new temporary file that is then moved over it.
fn replace_file(path: &Path, bytes: &[u8]) -> Result<()> {
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |time| time.as_nanos() as u64)
        ^ (u64::from(std::process::id()) << 32);
    let temp = PathBuf::from(format!("{}.{nonce:016x}", path.display()));
    fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temp)?
        .write_all(bytes)?;
    if let Err(error) = fs::rename(&temp, path) {
        let _ = fs::remove_file(&temp);
        return Err(error.into());
    }
    Ok(())
}

/// Session package handling for the native bridge. Without the mod enabled it only clears
/// leftovers from the session folder when a game starts, like Toolbox's GPKManager.
pub struct Packages {
    effects: Option<Effects>,
    priest: Option<PriestColors>,
    /// The profile's folder while TCC is on: its packages hide the game windows it replaces.
    windows: Option<PathBuf>,
    sessions: Mutex<Sessions>,
}

fn session_folder(cooked_pc: &Path) -> PathBuf {
    cooked_pc.join(SESSION_FOLDER)
}

/// `path.resolve(info.path, '..', 'S1Game', 'CookedPC')`: info.path is the game's Binaries folder.
fn cooked_pc(metadata: &Value) -> Option<PathBuf> {
    let path = metadata["path"].as_str().filter(|path| !path.is_empty())?;
    let path = Path::new(path.trim_end_matches(['\\', '/']));
    path.is_absolute()
        .then(|| path.parent())
        .flatten()
        .map(|client| client.join("S1Game").join("CookedPC"))
}

/// "name (bytes)" for each entry of `folder`, for diagnostics.
fn listing(folder: &Path) -> String {
    let mut files: Vec<String> = fs::read_dir(folder)
        .map(|entries| {
            entries
                .filter_map(|entry| entry.ok())
                .map(|entry| {
                    let name = entry.file_name().to_string_lossy().into_owned();
                    match fs::symlink_metadata(entry.path()) {
                        Ok(meta) if meta.file_type().is_symlink() => format!("{name} (link)"),
                        Ok(meta) if meta.is_dir() => format!("{name} (folder)"),
                        Ok(meta) => format!("{name} ({} bytes)", meta.len()),
                        Err(error) => format!("{name} ({error})"),
                    }
                })
                .collect()
        })
        .unwrap_or_else(|error| vec![format!("unreadable: {error}")]);
    files.sort();
    files.join(", ")
}

/// Folders under CookedPC whose names start with "_" (session folders), for diagnostics.
fn session_folders(cooked_pc: &Path) -> String {
    let mut names: Vec<String> = fs::read_dir(cooked_pc)
        .map(|entries| {
            entries
                .filter_map(|entry| entry.ok())
                .map(|entry| entry.file_name().to_string_lossy().into_owned())
                .filter(|name| name.starts_with('_'))
                .collect()
        })
        .unwrap_or_default();
    names.sort();
    names.join(", ")
}

/// Links `target` to `source` like Toolbox does, so the interface sees the same folder as with the
/// original; copies the file when the link cannot be made.
pub(crate) fn install_package(source: &Path, target: &Path, bytes: &[u8]) -> Result<()> {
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
fn read_anchor(module: &Path) -> Result<(PathBuf, Vec<u8>)> {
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
fn install_anchor(folder: &Path, (source, bytes): &(PathBuf, Vec<u8>)) -> Result<()> {
    let target = folder.join(format!("{ANCHOR}.gpk"));
    if !target.exists() {
        install_package(source, &target, bytes)?;
    }
    Ok(())
}

fn is_compatible_x64(bytes: &[u8]) -> bool {
    bytes.len() >= 6
        && u32::from_le_bytes(bytes[0..4].try_into().unwrap()) == GPK_MAGIC
        && u16::from_le_bytes(bytes[4..6].try_into().unwrap()) >= 897
}

impl Packages {
    pub fn disabled() -> Self {
        Self {
            effects: None,
            priest: None,
            windows: None,
            sessions: Mutex::default(),
        }
    }

    /// Reads the enabled mod's data from the profile's `modules\ninja-skill-effects`.
    pub fn load(root: &Path, modules: &[crate::profile::Module]) -> Result<Self> {
        let on = |id| modules.iter().any(|module| module.id == id && module.enabled);
        let windows = on(crate::tcc::ID).then(|| root.to_owned());
        let priest = on(crate::priest_colors::ID).then(|| PriestColors::load(root)).transpose()?;
        if !on(ID) {
            return Ok(Self { windows, priest, ..Self::disabled() });
        }
        let module = root.join("modules").join(ID);
        let spec: Spec = serde_json::from_slice(
            &fs::read(module.join("data/routes.json"))
                .with_context(|| format!("{ID}: data/routes.json is missing"))?,
        )
        .with_context(|| format!("{ID}: data/routes.json is invalid"))?;
        ensure!(
            Path::new(&spec.package.file).components().count() == 1
                && spec.package.file.to_ascii_lowercase().ends_with(".gpk"),
            "{ID}: invalid package name"
        );
        Ok(Self {
            effects: Some(Effects { module, spec }),
            priest,
            windows,
            sessions: Mutex::default(),
        })
    }

    pub fn enabled(&self) -> bool {
        self.effects.is_some()
    }

    fn log(&self, lines: &mut Vec<Line>, error: bool, text: String) {
        if let Some(effects) = &self.effects {
            let stamp = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
            if let Ok(mut file) = fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(effects.module.join("launch.log"))
            {
                let _ = writeln!(file, "{stamp} {text}");
            }
        }
        lines.push(Line { from: ID, error, text });
    }

    /// A newly started game connected; runs before the interface is told to install packages.
    pub fn launch(&self, client: u64, metadata: &Value) -> Vec<Line> {
        let mut lines = vec![];
        let cooked = cooked_pc(metadata);
        if let Some(cooked) = &cooked {
            // GPKManager.initialize: clear leftovers unless another game uses the folder now.
            let in_use = self
                .sessions
                .lock()
                .unwrap()
                .installed
                .values()
                .any(|path| path == cooked);
            let folder = session_folder(cooked);
            if !in_use && cooked.is_dir() && folder.exists() {
                let _ = fs::remove_dir_all(&folder);
            }
        }
        if let (Some(root), Some(cooked)) = (&self.windows, cooked.as_ref().filter(|_| metadata["arch"] == "x64")) {
            for (name, bytes) in crate::tcc::files::wanted(root) {
                match self.install_window(client, cooked, name, bytes) {
                    Ok(()) => lines.push(Line { from: crate::tcc::ID, error: false, text: format!("Hiding the game's own window ({name}).") }),
                    Err(error) => lines.push(Line { from: crate::tcc::ID, error: true, text: format!("Could not hide the game's own window ({name}): {error:#}") }),
                }
            }
        }
        if let Some(effects) = &self.effects {
            self.log(&mut lines, false, format!("Ninja Skill Effects {VERSION} loaded."));
            match self.stage(client, effects, metadata, cooked.clone(), &mut lines) {
                Ok(Some(message)) => self.log(&mut lines, false, message),
                Ok(None) => {}
                Err(error) => self.log(&mut lines, true, format!("Install error: {error:#}")),
            }
            if let Some(line) = lines.last_mut() {
                line.error |= line.text.starts_with("Skipped");
            }
        }
        if let Some(priest) = &self.priest {
            lines.push(match self.stage_priest(client, priest, metadata, cooked.as_deref()) {
                Ok(look) => priest_line(false, format!("{} is ready.", look.name())),
                Err(error) => priest_failed(&error),
            });
        }
        // Whatever happened above, an anchor in the folder must be undone before the game loads.
        if let Some(cooked) = cooked {
            if session_folder(&cooked).join(format!("{ANCHOR}.gpk")).exists() {
                self.pending(client, &cooked, |_| {});
            }
        }
        lines
    }

    fn pending(&self, client: u64, cooked: &Path, set: impl FnOnce(&mut Pending)) {
        let mut sessions = self.sessions.lock().unwrap();
        let pending = sessions.pending.entry(client).or_default();
        pending.cooked = cooked.to_owned();
        set(pending);
    }

    fn stage_priest(&self, client: u64, priest: &PriestColors, metadata: &Value, cooked: Option<&Path>) -> Result<Look> {
        let cooked = cooked.filter(|_| metadata["arch"] == "x64").context("this mod is made for the 64-bit TERA")?;
        let anchor = read_anchor(&priest.module)
            .map_err(|_| anyhow::anyhow!("data/{ANCHOR}.gpk is missing or damaged"))?;
        let look = priest.install(cooked)?;
        self.sessions.lock().unwrap().installed.insert(client, cooked.to_owned());
        install_anchor(&session_folder(cooked), &anchor)?;
        self.pending(client, cooked, |pending| pending.priest = Some(look));
        Ok(look)
    }

    fn install_window(&self, client: u64, cooked: &Path, name: &str, bytes: &[u8]) -> Result<()> {
        let (folder, target) = (session_folder(cooked), session_folder(cooked).join(format!("{name}.gpk")));
        if !target.exists() {
            fs::create_dir_all(&folder)?;
            fs::write(&target, bytes)?;
        }
        self.sessions.lock().unwrap().installed.insert(client, cooked.to_owned());
        Ok(())
    }

    fn stage(
        &self,
        client: u64,
        effects: &Effects,
        metadata: &Value,
        cooked: Option<PathBuf>,
        lines: &mut Vec<Line>,
    ) -> Result<Option<String>> {
        let spec = &effects.spec;
        let Some(cooked) = cooked.filter(|_| metadata["arch"] == "x64") else {
            return Ok(Some(
                "Skipped: this mod is built for the TERA Asura x64 client.".into(),
            ));
        };
        let client_file = relative(&cooked, &spec.client.file);
        if !client_file.is_file() || sha256(&fs::read(&client_file)?) != spec.client.sha256 {
            return Ok(Some("Skipped: the game files differ from the ones these effects were built from (client patch?). The effects need rebuilding.".into()));
        }
        let folder = session_folder(&cooked);
        let target = folder.join(&spec.package.file);
        let Some((selected_spec, selected)) = self.prepare(effects, &cooked, &target, lines)? else {
            return Ok(Some("Using original game effects. No overrides installed.".into()));
        };
        let package = fs::read(&selected)?;

        let anchor = read_anchor(&effects.module)?;

        // GPKManager.install: a symbolic link to the selected package, or a copy when Windows
        // refuses the link (like the original's fallback).
        ensure!(
            is_compatible_x64(&package),
            "Trying to install incompatible GPK file: {}",
            target.display()
        );
        let shared = self
            .sessions
            .lock()
            .unwrap()
            .installed
            .values()
            .any(|path| *path == cooked);
        if shared && target.is_file() {
            ensure!(
                sha256(&fs::read(&target)?) == selected_spec.package.sha256,
                "Trying to install two different GPK files with the same name: {}",
                target.display()
            );
        } else {
            fs::create_dir_all(&folder)?;
            install_package(&selected, &target, &package)?;
        }
        install_anchor(&folder, &anchor)?;
        {
            let mut sessions = self.sessions.lock().unwrap();
            sessions.installed.insert(client, cooked.clone());
        }
        ensure!(
            sha256(&fs::read(&target)?) == selected_spec.package.sha256,
            "Installed effect package checksum mismatch."
        );
        let interface = selected_spec.effects.iter().filter(|row| row.interface).count();
        let message = if interface == 0 {
            format!("Effect package installed and verified ({} effect packages).", selected_spec.effects.len())
        } else {
            format!(
                "Effect package installed and verified ({} effect packages, {interface} interface packages).",
                selected_spec.effects.len() - interface
            )
        };
        self.pending(client, &cooked, |pending| pending.ninja = Some(selected_spec));
        Ok(Some(message))
    }

    /// lib/colors.js `prepare`: builds the colors set in `config.json` into `data/selected.gpk`
    /// (rewritten only when the selection changed) and returns its session spec, or None when every
    /// skill keeps the game's colors. `target` is the package's place in the session folder. The
    /// interface colors (`ui`) are built from the client's own interface packages in `cooked`.
    fn prepare(
        &self,
        effects: &Effects,
        cooked: &Path,
        target: &Path,
        lines: &mut Vec<Line>,
    ) -> Result<Option<(Spec, PathBuf)>> {
        let data = effects.module.join("data");
        let raw = match fs::read(effects.module.join("config.json")) {
            Ok(bytes) => String::from_utf8_lossy(&bytes).into_owned(),
            Err(error) => {
                self.log(lines, false, format!("Cannot read config.json. Using defaults. {error}"));
                "{}".into()
            }
        };
        let base = fs::read(data.join(&effects.spec.package.file))
            .with_context(|| format!("data/{} is missing", effects.spec.package.file))?;
        let palette: colors::Palette = serde_json::from_slice(
            &fs::read(data.join("palette.json")).context("data/palette.json is missing")?,
        )
        .context("data/palette.json is invalid")?;
        let (mut messages, mut interface_messages) = (vec![], vec![]);
        let built = colors::build(
            &effects.spec,
            &base,
            &raw,
            &palette,
            &mut || Ok(fs::read(data.join("extra.bin")).context("data/extra.bin is missing")?),
            &mut |colors| {
                let targets = ui::targets(&raw, colors);
                let (parts, applied) =
                    ui::build(cooked, &targets, &mut |message| interface_messages.push(message))?;
                let done: Vec<String> = targets
                    .iter()
                    .filter(|(name, _)| applied.contains(name))
                    .map(|(name, hex)| format!("{name} {hex}"))
                    .collect();
                if !done.is_empty() {
                    interface_messages.push(format!("Interface colors applied: {}.", done.join(", ")));
                }
                Ok(parts)
            },
            &mut |message| messages.push(message),
        );
        for message in messages {
            self.log(lines, false, message);
        }
        let (bytes, spec) = built?;
        let Some(bytes) = bytes else {
            for message in interface_messages {
                self.log(lines, false, message);
            }
            return Ok(None);
        };
        // Never change the bytes a running client's link points at.
        let cache = data.join(SELECTED);
        if fs::read(&cache).map_or(true, |old| sha256(&old) != spec.package.sha256) {
            ensure!(!target.exists(), "Close all TERA clients before switching colors.");
            replace_file(&cache, &bytes)?;
        }
        self.log(lines, false, "Custom skill colors applied from config.json.".into());
        for message in interface_messages {
            self.log(lines, false, message);
        }
        Ok(Some((spec, cache)))
    }

    /// `installgpksresult` arrived; runs before the game is resumed. `released` is false when the
    /// startup was already released (timed out), so the game is loading and the maps stay as they are.
    pub fn packages_ready(&self, client: u64, data: &Value, released: bool) -> Vec<Line> {
        let mut lines = vec![];
        let Some(Pending { cooked, ninja, priest }) = self.sessions.lock().unwrap().pending.remove(&client) else {
            return lines;
        };
        let priest = self.priest.as_ref().zip(priest);
        let result = (|| -> Result<Applied> {
            ensure!(
                !released,
                "the game had already continued loading (package setup timed out)."
            );
            if data["success"].as_bool() != Some(true) {
                // The interface's own reason (`data.error`, which the original Toolbox printed)
                // and what the session folder held, for diagnosis.
                let mut message = "Toolbox could not set up its session packages.".to_owned();
                if let Some(error) = data.get("error").filter(|error| !error.is_null()) {
                    let error = error.as_str().map_or_else(|| error.to_string(), str::to_owned);
                    message += &format!(" Interface error: {error}");
                }
                message += &format!(" Session folder: [{}]", listing(&session_folder(&cooked)));
                bail!("{message}");
            }
            // The interface may still be finishing the session maps when it reports; the game
            // waits for `resume`, so give them a moment to appear.
            let folder = session_folder(&cooked);
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
            while !["cpm", "pm"].iter().all(|name| {
                fs::symlink_metadata(folder.join(name)).is_ok_and(|meta| meta.is_file())
            }) && std::time::Instant::now() < deadline
            {
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
            apply(&cooked, ninja.as_ref(), priest, SESSION_FOLDER).map_err(|error| {
                error.context(format!(
                    "Session folder: [{}]; CookedPC session folders: [{}]; interface result: {data}",
                    listing(&folder),
                    session_folders(&cooked)
                ))
            })
        })();
        match result {
            Ok(Applied { ninja: ninja_result, priest: priest_result }) => {
                match ninja.as_ref().zip(ninja_result) {
                    Some((spec, Ok(screen))) => self.ninja_applied(&mut lines, spec, screen),
                    Some((_, Err(error))) => self.log(&mut lines, true, format!("Reroute error: {error:#}. Effects stay unchanged.")),
                    None => {}
                }
                match priest.zip(priest_result) {
                    Some(((colors, look), Ok(()))) => {
                        lines.push(priest_line(false, format!("{} is on ({} effects).", look.name(), colors.effects())));
                    }
                    Some((_, Err(error))) => lines.push(priest_failed(&error)),
                    None => {}
                }
            }
            Err(error) => {
                if self.effects.is_some() {
                    self.log(&mut lines, true, format!("Reroute error: {error:#}"));
                }
                if priest.is_some() {
                    lines.push(priest_failed(&error));
                }
                // Never leave the anchor redirect in maps the game is about to read.
                let restored = match restore_game_maps(&cooked, SESSION_FOLDER) {
                    Ok(true) => Some((false, "Session maps set back to the game's own; effects stay unchanged.".to_owned())),
                    Ok(false) => None,
                    Err(error) => Some((true, format!("Could not set the session maps back: {error:#}"))),
                };
                match restored {
                    Some((error, text)) if self.effects.is_some() => self.log(&mut lines, error, text),
                    Some((true, text)) => lines.push(priest_line(true, text)),
                    _ => {}
                }
            }
        }
        lines
    }

    fn ninja_applied(&self, lines: &mut Vec<Line>, spec: &Spec, screen: bool) {
        self.log(
            lines,
            false,
            match spec.effects.iter().filter(|row| row.interface).count() {
                0 => format!("Rerouted {} effects in the Toolbox session cache.", spec.effects.len()),
                interface => format!(
                    "Rerouted {} effects and {interface} interface packages in the Toolbox session cache.",
                    spec.effects.len() - interface
                ),
            },
        );
        if spec.screen.is_some() {
            self.log(lines, false, if screen {
                "Inner Harmony screen border rerouted.".into()
            } else {
                "Inner Harmony screen border skipped (different screen package, or another mod already changes it).".into()
            });
        }
    }

    /// GPKManager.uninstallAll for one game: removes the package, then the session folder once no
    /// other connected game uses it. Failures are ignored, like the original.
    pub fn disconnected(&self, client: u64) {
        let (cooked, in_use) = {
            let mut sessions = self.sessions.lock().unwrap();
            sessions.pending.remove(&client);
            let Some(cooked) = sessions.installed.remove(&client) else {
                return;
            };
            let in_use = sessions.installed.values().any(|path| *path == cooked);
            (cooked, in_use)
        };
        if in_use {
            return;
        }
        let folder = session_folder(&cooked);
        if let Some(effects) = &self.effects {
            let _ = fs::remove_file(folder.join(&effects.spec.package.file));
        }
        let _ = fs::remove_file(folder.join(crate::priest_colors::PACKAGE));
        let _ = fs::remove_dir_all(&folder);
    }

    pub fn stop(&self) {
        let clients: Vec<u64> = self
            .sessions
            .lock()
            .unwrap()
            .installed
            .keys()
            .copied()
            .collect();
        for client in clients {
            self.disconnected(client);
        }
    }
}

/// Test support: the game's maps (the parity fixture plus the anchor package) in `cooked_pc`, and
/// the session maps the interface writes from them (anchor redirected) in its session folder.
/// Returns the game's maps. The 17.0.0 fixture holds every effect a selected package can reroute.
#[cfg(test)]
pub(crate) fn write_test_maps(cooked_pc: &Path) -> Option<(Vec<u8>, Vec<u8>)> {
    let parity = crate::test_env::docs_path("ninja-skill-effects-parity-17.0.0")?;
    let cpm = decode(&fs::read(parity.join("fixture-cpm.bin")).unwrap());
    let pm = decode(&fs::read(parity.join("fixture-pm.bin")).unwrap());
    // The game's rows for the anchor's two objects, as in the installed client.
    let game_cpm = encode(&format!(
        "{cpm}c7a706fb_303?c7a706fb_15bc7856_3950.CardComposeWindow_dup,c7a706fb_15bc7856_3950,17198156,1249958,|!\
         ffe86d35_308?ffe86d35_64b35ab7_394f.SlotComponent_Master2_dup,ffe86d35_64b35ab7_394f,14952028,237130,|!"
    ));
    let game_pm_text = format!(
        "{pm}{ANCHOR}.CardComposeWindow,c7a706fb_15bc7856_3950.CardComposeWindow_dup|\
         {ANCHOR}.SlotComponent_Master2,ffe86d35_64b35ab7_394f.SlotComponent_Master2_dup|"
    );
    let game_pm = encode(&game_pm_text);
    // As the interface writes them: a new group first, the old rows gone.
    let session_cpm = encode(&format!(
        "?{ANCHOR}.CardComposeWindow,c7a706fb_15bc7856_3950,0,5804583,|\
         {ANCHOR}.SlotComponent_Master2,ffe86d35_64b35ab7_394f,0,5804583,|!{cpm}c7a706fb_303?!ffe86d35_308?!"
    ));
    // Sorted, as the interface writes it.
    let session_pm = encode(&(sorted_entries(&anchored_pm(&game_pm_text).unwrap().0).join("|") + "|"));
    let folder = cooked_pc.join(SESSION_FOLDER);
    fs::create_dir_all(&folder).unwrap();
    fs::write(cooked_pc.join("CompositePackageMapper.dat"), &game_cpm).unwrap();
    fs::write(cooked_pc.join("PkgMapper.dat"), &game_pm).unwrap();
    fs::write(folder.join("cpm"), session_cpm).unwrap();
    fs::write(folder.join("pm"), session_pm).unwrap();
    Some((game_cpm, game_pm))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::sync::OnceLock;

    // Ninja Skill Colors 13.0.0 (ninja-red-trial): the package map code.
    fn reference() -> Option<PathBuf> {
        crate::test_env::docs_path("ninja-skill-effects-reference-13.0.0")
    }
    fn parity_dir() -> Option<PathBuf> {
        crate::test_env::docs_path("ninja-skill-effects-parity-13.0.0")
    }
    fn spec() -> Option<Spec> {
        Some(serde_json::from_slice(&fs::read(reference()?.join("data/routes.json")).unwrap()).unwrap())
    }
    fn package() -> Option<Vec<u8>> {
        Some(fs::read(reference()?.join("data/NinjaSkillColors.gpk")).unwrap())
    }
    fn parity() -> Option<Value> {
        Some(serde_json::from_slice(&fs::read(parity_dir()?.join("parity.json")).unwrap()).unwrap())
    }
    fn outcome(result: Result<(Vec<u8>, Vec<u8>)>) -> Value {
        match result {
            Ok((cpm, pm)) => json!({"ok":true,"cpm":sha256(&cpm),"cpmBytes":cpm.len(),"pm":sha256(&pm),"pmBytes":pm.len()}),
            Err(error) => json!({"ok":false,"error":error.to_string()}),
        }
    }

    // cute-ninja 17.0.0: the colors.
    fn reference17() -> Option<PathBuf> {
        crate::test_env::docs_path("ninja-skill-effects-reference-17.0.0")
    }
    fn parity17_dir() -> Option<PathBuf> {
        crate::test_env::docs_path("ninja-skill-effects-parity-17.0.0")
    }
    fn spec17() -> Option<Spec> {
        Some(serde_json::from_slice(&fs::read(reference17()?.join("data/routes.json")).unwrap()).unwrap())
    }
    fn palette17() -> Option<colors::Palette> {
        Some(serde_json::from_slice(&fs::read(reference17()?.join("data/palette.json")).unwrap()).unwrap())
    }
    fn base17() -> Option<&'static [u8]> {
        static BASE: OnceLock<Option<Vec<u8>>> = OnceLock::new();
        BASE.get_or_init(|| Some(fs::read(reference17()?.join("data/NinjaSkillColors.gpk")).unwrap())).as_deref()
    }
    fn extra17() -> Option<&'static [u8]> {
        static EXTRA: OnceLock<Option<Vec<u8>>> = OnceLock::new();
        EXTRA.get_or_init(|| Some(fs::read(reference17()?.join("data/extra.bin")).unwrap())).as_deref()
    }
    fn parity17() -> Option<&'static Value> {
        static PARITY: OnceLock<Option<Value>> = OnceLock::new();
        PARITY.get_or_init(|| Some(serde_json::from_slice(&fs::read(parity17_dir()?.join("parity.json")).unwrap()).unwrap())).as_ref()
    }
    fn build17(raw: &str) -> Option<(Option<Vec<u8>>, Spec, Vec<String>)> {
        let mut logs = vec![];
        let spec = spec17()?;
        let base = base17()?;
        let palette = palette17()?;
        let extra = extra17()?;
        let (bytes, spec) = colors::build(
            &spec,
            base,
            raw,
            &palette,
            &mut || Ok(extra.to_vec()),
            &mut |_| Ok(vec![]),
            &mut |line| logs.push(line),
        )
        .unwrap();
        Some((bytes, spec, logs))
    }
    fn part(bytes: &[u8], offset: usize, size: usize) -> String {
        sha256(&bytes[offset..offset + size])
    }

    /// The interface's pm rewrite for a session package, checked on a session pm that the original
    /// Toolbox produced with Instant Everything's S1UI_CardComposeWindow.gpk (june's snapshot).
    #[test]
    fn pm_redirect_matches_a_real_interface_session_map() {
        let Some(snapshot_dir) = crate::test_env::skill_snapshot_dir() else { return; };
        let Some(game_dir) = crate::test_env::game_cooked_pc() else { return; };
        let Some(parity_dir) = parity_dir() else { return; };
        let Some(spec17) = spec17() else { return; };
        let Some(palette17) = palette17() else { return; };
        let snapshot = snapshot_dir.join("snapshot-pm");
        let game = game_dir.join("PkgMapper.dat");
        let (Ok(snapshot), Ok(game)) = (fs::read(snapshot), fs::read(game)) else {
            eprintln!("Snapshot or game map not present; skipped");
            return;
        };
        let (redirected, names) = redirected_pm(&decode(&game), "S1UI_CardComposeWindow").unwrap();
        assert_eq!(names.len(), 2);
        let snapshot = decode(&snapshot);
        assert!(sorted_entries(&redirected) == sorted_entries(&snapshot), "interface pm rewrite differs");
        let entries: Vec<&str> = snapshot.split('|').filter(|entry| !entry.is_empty()).collect();
        assert!(entries.windows(2).all(|pair| pair[0] <= pair[1]));
        let (_, anchored) = anchored_pm(&decode(&game)).unwrap();
        assert_eq!(anchored, [format!("{ANCHOR}.CardComposeWindow"), format!("{ANCHOR}.SlotComponent_Master2")]);
        let anchor = fs::read(parity_dir.join("S1UI_CardComposeWindow.gpk")).unwrap();
        assert_eq!(sha256(&anchor), ANCHOR_SHA256);
        assert!(is_compatible_x64(&anchor));
        let routed = spec17.effects.into_iter().chain(palette17.extra.effects);
        assert!(routed.into_iter().all(|effect| !effect.logical.starts_with(&format!("{ANCHOR}."))));
    }
    /// apply() on the session maps the interface really wrote for the anchor (june's snapshot from
    /// the original Toolbox), with the installed game's maps and screen package.
    #[test]
    fn apply_accepts_the_real_interface_session_maps() {
        let Some(game) = crate::test_env::game_cooked_pc() else { return; };
        let Some(snapshot) = crate::test_env::skill_snapshot_dir() else { return; };
        let Some(spec) = spec() else { return; };
        let Some(package) = package() else { return; };
        if !game.join("PkgMapper.dat").is_file() || !snapshot.join("snapshot-pm").is_file() {
            eprintln!("Game or snapshot not present; skipped");
            return;
        }
        let temp = tempfile::tempdir().unwrap();
        let cooked = temp.path();
        for file in ["PkgMapper.dat", "CompositePackageMapper.dat", spec.screen.as_ref().unwrap().original.file.as_str()] {
            let target = relative(cooked, file);
            fs::create_dir_all(target.parent().unwrap()).unwrap();
            fs::copy(relative(&game, file), target).unwrap();
        }
        let session = cooked.join(SESSION_FOLDER);
        fs::create_dir_all(&session).unwrap();
        fs::copy(snapshot.join("snapshot-cpm"), session.join("cpm")).unwrap();
        fs::copy(snapshot.join("snapshot-pm"), session.join("pm")).unwrap();
        fs::write(session.join(&spec.package.file), &package).unwrap();
        let applied = apply(cooked, Some(&spec), None, SESSION_FOLDER).unwrap();
        assert!(applied.ninja.unwrap().unwrap(), "screen border rerouted too");
        let (game_cpm, game_pm) = game_maps(cooked).unwrap();
        let expected = reroute(&game_cpm, &game_pm, &package, &spec, SESSION_FOLDER, true).unwrap();
        assert_eq!(fs::read(session.join("cpm")).unwrap(), expected.0);
        assert_eq!(fs::read(session.join("pm")).unwrap(), expected.1);
        fs::copy(snapshot.join("snapshot-pm"), session.join("pm")).unwrap();
        fs::copy(snapshot.join("snapshot-cpm"), session.join("cpm")).unwrap();
        let mut pm = decode(&fs::read(session.join("pm")).unwrap());
        pm = pm.replacen("|", "|Other.Thing,Other.Thing|", 1);
        fs::write(session.join("pm"), encode(&pm)).unwrap();
        assert_eq!(apply(cooked, Some(&spec), None, SESSION_FOLDER).err().unwrap().to_string(), "Unexpected session package map");
        assert!(restore_game_maps(cooked, SESSION_FOLDER).unwrap());
        assert_eq!(fs::read(session.join("pm")).unwrap(), game_pm);
        assert_eq!(fs::read(session.join("cpm")).unwrap(), game_cpm);
    }

    #[test]
    fn tcc_windows_keep_their_place_in_the_session_maps() {
        let session = tempfile::tempdir().unwrap();
        let game_cpm = encode("Big?S1UI_Chat2.Chat2,k1,0,10|S1UI_CardComposeWindow.X,k2,10,20|!");
        let game_pm = encode("S1UI_Chat2.Chat2,k1|S1UI_CardComposeWindow.X,k2|S1UI_Shop.Shop,k3|");
        let own = "_RustTB\\S1UI_Chat2?S1UI_Chat2.Chat2,S1UI_Chat2.Chat2,0,99|";
        let written = encode(&format!("{}{own}!_RustTB\\{ANCHOR}?{ANCHOR}.X,{ANCHOR}.X,0,5|!", decode(&game_cpm)));
        // Without TCC's file nothing changes.
        assert_eq!(with_windows(session.path(), &game_cpm, &game_pm, &written).unwrap(), (game_cpm.clone(), game_pm.clone()));
        fs::write(session.path().join("S1UI_Chat2.gpk"), b"x").unwrap();
        let (cpm, pm) = with_windows(session.path(), &game_cpm, &game_pm, &written).unwrap();
        assert_eq!(decode(&pm), "S1UI_Chat2.Chat2,S1UI_Chat2.Chat2|S1UI_CardComposeWindow.X,k2|S1UI_Shop.Shop,k3|");
        assert_eq!(decode(&cpm), format!("{}{own}!", decode(&game_cpm)), "the anchor stays out");
        assert!(with_windows(session.path(), &game_cpm, &game_pm, &game_cpm).is_err(), "the interface skipped it");
    }

    #[test]
    fn session_package_path_is_no_longer_than_the_original_toolbox_path() {
        let Some(spec17) = spec17() else { return; };
        // `_RustToolbox\NinjaSkillColors` made the interface answer "Path too long!" in game.
        assert!(group_name(&spec17, SESSION_FOLDER).len() <= group_name(&spec17, "_Toolbox").len());
        assert_ne!(SESSION_FOLDER, "_Toolbox");
    }
    #[test]
    fn codec_matches_original_vectors() {
        let Some(parity) = parity() else { return; };
        for vector in parity["vectors"].as_array().unwrap() {
            let text = vector["text"].as_str().unwrap();
            let encoded: Vec<u8> = (0..vector["encoded"].as_str().unwrap().len() / 2)
                .map(|i| u8::from_str_radix(&vector["encoded"].as_str().unwrap()[i * 2..i * 2 + 2], 16).unwrap())
                .collect();
            assert_eq!(encode(text), encoded, "{text:?}");
            assert_eq!(decode(&encoded), text);
        }
    }

    /// The 17.0.0 base package keeps the 13.0.0 routes, packed back to back, and the same screen
    /// border package. Set NINJA_EFFECTS_DATA to a release module's data directory to check it.
    #[test]
    fn palette_package_preserves_skill_bindings_and_screen() {
        let data = match std::env::var_os("NINJA_EFFECTS_DATA").map(PathBuf::from) {
            Some(dir) => dir,
            None => match reference17() {
                Some(dir) => dir.join("data"),
                None => return,
            },
        };
        let Some(baseline) = spec() else { return; };
        let Some(reference_bytes) = package() else { return; };
        let Some(parity_dir) = parity_dir() else { return; };
        let current: Spec =
            serde_json::from_slice(&fs::read(data.join("routes.json")).unwrap()).unwrap();
        let payload = fs::read(data.join(&current.package.file)).unwrap();
        assert_eq!(current.effects.len(), baseline.effects.len());
        let mut end = 0;
        for (a, b) in current.effects.iter().zip(&baseline.effects) {
            assert_eq!((&a.logical, &a.key, &a.old, &a.group, &a.name),
                       (&b.logical, &b.key, &b.old, &b.group, &b.name));
            assert_eq!(a.offset, end, "gap or overlap at {}", a.logical);
            assert!(a.size >= 4 && is_package_at(&payload, a.offset, a.size));
            end = a.offset + a.size;
        }
        let (screen, old_screen) = (current.screen.as_ref().unwrap(), baseline.screen.as_ref().unwrap());
        assert_eq!(end, screen.offset);
        assert_eq!(&payload[end..], &reference_bytes[old_screen.offset..]);
        let cpm = fs::read(parity_dir.join("fixture-cpm.bin")).unwrap();
        let pm = fs::read(parity_dir.join("fixture-pm.bin")).unwrap();
        for with_screen in [false, true] {
            let (mapped, logical) =
                reroute(&cpm, &pm, &payload, &current, SESSION_FOLDER, with_screen).unwrap();
            let text = decode(&mapped);
            for e in &current.effects {
                assert!(text.contains(&cpm_row(&e.key, &e.name, e.offset, e.size)));
            }
            assert_eq!(text.contains(&screen.key), with_screen);
            assert_eq!(decode(&logical).contains(&screen.logical), with_screen);
        }
    }

    /// Every case recorded from the original lib/session-routes.js (`harness.cjs` -> parity.json)
    /// gives byte-identical maps or the same error.
    #[test]
    fn reroute_matches_original_on_fixture_maps() {
        let Some(parity) = parity() else { return; };
        let Some(spec) = spec() else { return; };
        let Some(pkg) = package() else { return; };
        let Some(parity_dir) = parity_dir() else { return; };
        let cpm = fs::read(parity_dir.join("fixture-cpm.bin")).unwrap();
        let pm = fs::read(parity_dir.join("fixture-pm.bin")).unwrap();
        assert_eq!(sha256(&cpm), parity["fixture"]["cpm"]);
        assert_eq!(sha256(&pm), parity["fixture"]["pm"]);
        let cpm_text = decode(&cpm);
        let pm_text = decode(&pm);
        let cases = &parity["cases"];
        let run = |cpm: &[u8], pm: &[u8], screen| outcome(reroute(cpm, pm, &pkg, &spec, "_Toolbox", screen));
        assert_eq!(run(&cpm, &pm, true), cases["withScreen"]);
        assert_eq!(run(&cpm, &pm, false), cases["withoutScreen"]);
        let (once_cpm, once_pm) = reroute(&cpm, &pm, &pkg, &spec, "_Toolbox", true).unwrap();
        assert_eq!(run(&once_cpm, &once_pm, false), cases["twice"]);

        let e0 = &spec.effects[0];
        let e3 = &spec.effects[3];
        let screen = spec.screen.as_ref().unwrap();
        let inputs = &parity["inputs"];
        let missing = encode(&pm_text.replacen(
            &format!("{},{}|", e3.logical, e3.key),
            &format!("{},Other.{}|", e3.logical, e3.key),
            1,
        ));
        assert_eq!(sha256(&missing), inputs["missingLogical"]);
        assert_eq!(run(&cpm, &missing, true), cases["missingLogical"]);
        let duplicate = encode(&cpm_text.replacen(&format!("{}|", e0.old), &format!("{0}|{0}|", e0.old), 1));
        assert_eq!(sha256(&duplicate), inputs["duplicate"]);
        assert_eq!(run(&duplicate, &pm, true), cases["duplicate"]);
        let other = encode(&format!("{}Other?{}|!", cpm_text.replacen(&format!("{}|", e0.old), "", 1), e0.old));
        assert_eq!(sha256(&other), inputs["otherGroup"]);
        assert_eq!(run(&other, &pm, true), cases["otherGroup"]);
        let taken = encode(&format!("{pm_text}{},Other.Key|", screen.logical));
        assert_eq!(sha256(&taken), inputs["screenTaken"]);
        assert_eq!(run(&cpm, &taken, true), cases["screenTaken"]);
        let open = encode(&cpm_text[..cpm_text.len() - 1]);
        assert_eq!(sha256(&open), inputs["notClosed"]);
        assert_eq!(run(&open, &pm, true), cases["notClosed"]);
        assert_eq!(
            outcome(reroute(&cpm, &pm, &pkg[1..], &spec, "_Toolbox", false)),
            json!({"ok":false,"error":cases["wrongPackage"]["error"]})
        );

        // The native session folder only changes the package's group name.
        let (native, native_pm) = reroute(&cpm, &pm, &pkg, &spec, SESSION_FOLDER, true).unwrap();
        assert_eq!(native_pm, once_pm);
        assert_eq!(
            decode(&native),
            decode(&once_cpm).replace("!_Toolbox\\NinjaSkillColors?", "!_RustTB\\NinjaSkillColors?")
        );
    }

    /// The full game maps, when this machine has the client the parity data was recorded from.
    #[test]
    fn reroute_matches_original_on_installed_game_maps() {
        let Some(parity) = parity() else { return; };
        let Some(spec) = spec() else { return; };
        let Some(pkg) = package() else { return; };
        let Some(cooked) = crate::test_env::game_cooked_pc() else { return; };
        let (Ok(cpm), Ok(pm)) = (
            fs::read(cooked.join("CompositePackageMapper.dat")),
            fs::read(cooked.join("PkgMapper.dat")),
        ) else {
            eprintln!("Game maps not present; skipped");
            return;
        };
        if sha256(&cpm) != parity["game"]["cpm"] || sha256(&pm) != parity["game"]["pm"] {
            eprintln!("Game maps changed since the parity run; skipped");
            return;
        }
        let started = std::time::Instant::now();
        let result = outcome(reroute(&cpm, &pm, &pkg, &spec, "_Toolbox", true));
        eprintln!("Full map reroute took {:?}", started.elapsed());
        assert_eq!(result, parity["game"]["withScreen"]);
    }

    /// The interface colors with the installed client (skipped without it): the recolored interface
    /// packages sit between the effects and the screen border, and the game's own maps reroute them
    /// like the effects.
    #[test]
    fn interface_colors_join_the_package_and_reroute_on_installed_game_maps() {
        let Some(cooked) = crate::test_env::game_cooked_pc() else { return; };
        let Some(spec17) = spec17() else { return; };
        let Some(base17) = base17() else { return; };
        let Some(palette17) = palette17() else { return; };
        let Some(extra17) = extra17() else { return; };
        let (Ok(cpm), Ok(pm)) = (
            fs::read(cooked.join("CompositePackageMapper.dat")),
            fs::read(cooked.join("PkgMapper.dat")),
        ) else {
            eprintln!("Game maps not present; skipped");
            return;
        };
        let raw = r##"{"skills":{"Skyfall":"#ff4400","Inner Harmony":"#FF6300","Skill Borders":"#00ff00"}}"##;
        let (mut logs, mut skipped, mut applied) = (vec![], vec![], vec![]);
        let (bytes, spec) = colors::build(
            &spec17,
            base17,
            raw,
            &palette17,
            &mut || Ok(extra17.to_vec()),
            &mut |colors| {
                let targets = ui::targets(raw, colors);
                assert_eq!(targets, [(ui::CHI_BAR, "#FF6300".to_owned()), (ui::SKILL_BORDERS, "#00FF00".to_owned())]);
                let (parts, done) = ui::build(&cooked, &targets, &mut |line| skipped.push(line))?;
                applied = done;
                Ok(parts)
            },
            &mut |line| logs.push(line),
        )
        .unwrap();
        if applied.is_empty() {
            eprintln!("Interface packages not present: {skipped:?}; skipped");
            return;
        }
        assert!(logs.is_empty() && skipped.is_empty(), "{logs:?} {skipped:?}");
        assert_eq!(applied, [ui::CHI_BAR, ui::SKILL_BORDERS]);
        let bytes = bytes.unwrap();
        let (effects_only, effects_spec, _) = build17(raw).unwrap();
        let effects_only = effects_only.unwrap();
        let interface: Vec<&Effect> = spec.effects.iter().filter(|row| row.interface).collect();
        assert_eq!(interface.len(), 25);
        assert_eq!(spec.effects.len(), effects_spec.effects.len() + 25);
        let first = interface[0].offset;
        assert_eq!(bytes[..first], effects_only[..first]);
        let screen = spec.screen.as_ref().unwrap();
        let last = interface.last().unwrap();
        assert_eq!(last.offset + last.size, screen.offset);
        assert_eq!(screen.offset + screen.size, bytes.len());
        let original_screen = effects_spec.screen.as_ref().unwrap();
        assert_eq!(bytes[screen.offset..], effects_only[original_screen.offset..]);
        for row in &interface {
            assert!(row.logical.starts_with("S1UI_") && is_package_at(&bytes, row.offset, row.size), "{}", row.logical);
        }

        let (new_cpm, new_pm) = reroute(&cpm, &pm, &bytes, &spec, SESSION_FOLDER, true).unwrap();
        let text = decode(&new_cpm);
        let group = format!("{}?", group_name(&spec, SESSION_FOLDER));
        let ours = &text[text.find(&group).unwrap()..];
        for row in &interface {
            assert!(!text.contains(&format!("{}|", row.old)), "{}", row.logical);
            assert!(ours.contains(&format!("{},{},{},{},|", row.key, row.name, row.offset, row.size)), "{}", row.logical);
        }
        let mut expected = decode(&pm);
        for row in interface.iter().filter(|r| r.name.starts_with(ui::PRIVATE)) {
            let old_key = row.old.split(',').next().unwrap();
            expected = expected.replace(&format!("{},{}|", row.logical, old_key), &format!("{},{}|", row.logical, row.key));
            let image = pkgio::image(&bytes[row.offset..row.offset+row.size]).unwrap();
            assert!(image.windows(row.name.len()).any(|w| w == row.name.as_bytes()));
        }
        let (_, without_overlay) = reroute(&cpm, &pm, &bytes, &spec, SESSION_FOLDER, false).unwrap();
        assert_eq!(decode(&without_overlay), expected);
        assert_eq!(decode(&new_pm), format!("{expected}{},{}|", screen.logical, screen.key));
    }

    /// Settings that select nothing: the same log lines as the original, and no package.
    #[test]
    fn configs_without_colors_install_nothing() {
        let Some(parity17) = parity17() else { return; };
        for (name, case) in parity17["cases"].as_object().unwrap() {
            if !case["selected"].is_null() {
                continue;
            }
            let (bytes, spec, logs) = build17(case["raw"].as_str().unwrap()).unwrap();
            assert!(bytes.is_none() && spec.effects.is_empty() && spec.screen.is_none(), "{name}");
            let expected: Vec<&str> = case["logs"].as_array().unwrap().iter().map(|line| line.as_str().unwrap()).collect();
            if name == "invalidJson" {
                // The JSON parser's own message differs; the line around it does not.
                assert_eq!(logs.len(), 1, "{logs:?}");
                assert!(logs[0].starts_with("Invalid config.json: ") && logs[0].ends_with(". Using default skill colors."), "{logs:?}");
            } else {
                assert_eq!(logs, expected, "{name}");
            }
        }
    }

    /// Each selection recorded from the original lib/colors.js (`harness.cjs` -> parity.json) gives the
    /// same recolored effect packages, in the same places, and the same log lines; the screen border
    /// matches border-stock.cjs. The session maps for some of them match the original
    /// lib/session-routes.js.
    fn check_selected(name: &str) {
        let Some(parity) = parity17() else { return; };
        let Some(flame_path) = crate::test_env::docs_path("ninja-skill-effects-flame/parity.json") else { return; };
        let Some(palette) = palette17() else { return; };
        let Some(parity17_dir) = parity17_dir() else { return; };
        let case = &parity["cases"][name];
        let started = std::time::Instant::now();
        let (bytes, spec, logs) = build17(case["raw"].as_str().unwrap()).unwrap();
        let bytes = bytes.unwrap();
        eprintln!("{name}: {} effects in {:?}", spec.effects.len(), started.elapsed());
        let expected: Vec<&str> = case["logs"].as_array().unwrap().iter().map(|line| line.as_str().unwrap()).collect();
        assert_eq!(logs, expected);
        let effects = case["effects"].as_array().unwrap();
        assert_eq!(spec.effects.len(), effects.len());
        let flame: Value = serde_json::from_slice(&fs::read(flame_path).unwrap()).unwrap();
        let raw: Value = serde_json::from_str(case["raw"].as_str().unwrap().trim_start_matches('\u{feff}')).unwrap();
        let burning = raw["skills"]["Burning Heart"].as_str().map(str::to_ascii_uppercase);
        // The color a row is built with: Hit Effect's for hit packages, else its first colored owner.
        let color = |logical: &str| {
            let valid = |name: &str| {
                raw["skills"][name].as_str().is_some_and(|hex| {
                    hex.len() == 7 && hex.starts_with('#') && hex[1..].chars().all(|c| c.is_ascii_hexdigit())
                })
            };
            let skills = &palette.entries[logical].skills;
            let owner = if skills.iter().any(|name| name == "Hit Effect") {
                "Hit Effect"
            } else {
                skills.iter().map(String::as_str).find(|name| valid(name)).unwrap()
            };
            raw["skills"][owner].as_str().unwrap().to_ascii_uppercase()
        };
        let (mut shift, mut flames, mut layers) = (0i64, 0, 0);
        for (effect, expected) in spec.effects.iter().zip(effects) {
            let mut expected = expected.clone();
            expected["offset"] = json!(expected["offset"].as_i64().unwrap() + shift);
            let record = if let Some(record) = flame["packages"].get(&effect.logical) {
                flames += 1;
                Some(&record[burning.as_deref().unwrap()])
            } else if let Some(record) = flame["layers"].get(&effect.logical) {
                layers += 1;
                Some(&record[color(&effect.logical).as_str()])
            } else {
                None
            };
            if let Some(record) = record {
                shift += record["size"].as_i64().unwrap() - expected["size"].as_i64().unwrap();
                expected["size"] = record["size"].clone();
                expected["sha256"] = record["sha256"].clone();
            }
            assert_eq!(
                json!({"logical":effect.logical,"key":effect.key,"offset":effect.offset,"size":effect.size,"sha256":part(&bytes, effect.offset, effect.size)}),
                expected
            );
        }
        assert_eq!(flames, if burning.is_some() { 7 } else { 0 });
        let changed = flames + layers;
        match (&spec.screen, &case["screen"]) {
            (None, Value::Null) => {}
            (Some(screen), expected) => {
                let mut expected = expected.clone();
                expected["offset"] = json!(expected["offset"].as_i64().unwrap() + shift);
                assert_eq!(
                    json!({"logical":screen.logical,"key":screen.key,"offset":screen.offset,"size":screen.size,"sha256":part(&bytes, screen.offset, screen.size)}),
                    expected
                );
                // Not the original's border (the old preset's values, recolored).
                assert_ne!(case["originalScreen"]["sha256"], expected["sha256"]);
                assert_eq!(screen.offset + screen.size, bytes.len());
            }
            (None, _) => panic!("screen border missing"),
        }
        assert_eq!(bytes.len() as i64, case["selected"]["bytes"].as_i64().unwrap() + shift);
        if changed == 0 {
            assert_eq!(sha256(&bytes), case["selected"]["sha256"]);
        }
        assert_eq!(spec.package.sha256, sha256(&bytes));
        assert_eq!(spec.package.file, "NinjaSkillColors.gpk");
        if let Some(expected) = parity["reroutes"].get(name) {
            let cpm = fs::read(parity17_dir.join("fixture-cpm.bin")).unwrap();
            let pm = fs::read(parity17_dir.join("fixture-pm.bin")).unwrap();
            for (screen, key) in [(true, "withScreen"), (false, "withoutScreen")] {
                let result = outcome(reroute(&cpm, &pm, &bytes, &spec, "_Toolbox", screen));
                if changed == 0 {
                    assert_eq!(result, expected[key], "{key}");
                } else {
                    // The maps list the flame and corrected packages' own sizes; everything else is
                    // the original's.
                    assert_eq!(result["ok"], true, "{key}");
                    assert_eq!(result["pmBytes"], expected[key]["pmBytes"], "{key}");
                }
            }
        }
    }
    macro_rules! selected_cases {
        ($($test:ident: $case:literal,)*) => {
            $(#[test] fn $test() { check_selected($case); })*
            #[test]
            fn every_recorded_selection_is_checked() {
                let Some(parity) = parity17() else { return; };
                let Some(parity17_dir) = parity17_dir() else { return; };
                assert_eq!(sha256(&fs::read(parity17_dir.join("fixture-cpm.bin")).unwrap()), parity["fixture"]["cpm"]);
                assert_eq!(sha256(&fs::read(parity17_dir.join("fixture-pm.bin")).unwrap()), parity["fixture"]["pm"]);
                let mut recorded: Vec<&str> = parity["cases"].as_object().unwrap().iter()
                    .filter(|(_, case)| !case["selected"].is_null())
                    .map(|(name, _)| name.as_str())
                    .collect();
                let mut checked = vec![$($case),*];
                recorded.sort_unstable();
                checked.sort_unstable();
                assert_eq!(recorded, checked);
            }
        };
    }
    selected_cases! {
        selected_lowercase_with_bom: "bomLowercase",
        selected_single_skill: "single",
        selected_mixed_with_border_and_hit_effect: "mixed",
        selected_shared_effects: "shared",
        selected_black_and_white: "blackWhite",
        selected_every_skill: "all",
        selected_border_orange: "borderOrange",
        selected_border_blue: "borderBlue",
        selected_border_white: "borderWhite",
        selected_border_purple: "borderPurple",
    }
    /// The recolored border is the game's screen package with only the seven colors changed: shape,
    /// textures, alpha and every other value stay as shipped. The old preset's values are gone.
    #[test]
    fn border_changes_only_the_seven_colors() {
        let Some(spec) = spec17() else { return; };
        let Some(palette) = palette17() else { return; };
        let Some(base) = base17() else { return; };
        let original = &base[spec.screen.as_ref().unwrap().offset..];
        let before = pkgio::image(original).unwrap();
        let overlay = colors::border(original, &palette, "#FF4400").unwrap();
        let after = pkgio::image(&overlay).unwrap();
        assert_eq!(before.len(), after.len());
        let start = pkgio::summary(original).unwrap()[0].uoff;
        let colors_at = |at: usize| palette.screen.iter().any(|color| (*color..*color + 12).contains(&at));
        assert!((start..before.len()).all(|at| colors_at(at) || before[at] == after[at]));
        let float = |image: &[u8], at: usize| f32::from_le_bytes(image[at..at + 4].try_into().unwrap());
        let alphas = [0.0125f32, 1.0, 1.5, 0.15, 1.0, 0.0, 1.0];
        for (index, &at) in palette.screen.iter().enumerate() {
            assert_eq!(float(&after, at + 12), alphas[index], "alpha kept");
            assert_eq!(float(&before, at + 12), alphas[index]);
        }
        // The game's own screen package, when present, is the same as the base package's apart from
        // those colors (the old preset's), and they are the game's values in STOCK_BORDER.
        let Some(cooked) = crate::test_env::game_cooked_pc() else { return; };
        let game = cooked.join(&spec.screen.as_ref().unwrap().original.file);
        if let Ok(game) = fs::read(game) {
            assert_eq!(sha256(&game), spec.screen.as_ref().unwrap().original.sha256);
            let stock = pkgio::image(&game).unwrap();
            assert!((start..stock.len()).all(|at| colors_at(at) || stock[at] == before[at]));
            for (index, &at) in palette.screen.iter().enumerate() {
                let rgb = [float(&stock, at), float(&stock, at + 4), float(&stock, at + 8)];
                assert_eq!(rgb, colors::STOCK_BORDER[index]);
                assert_ne!([float(&before, at), float(&before, at + 4), float(&before, at + 8)], rgb);
            }
        }
    }

    fn fake_client(root: &Path) -> Option<(PathBuf, Value)> {
        let binaries = root.join("TERA/Binaries");
        let cooked = root.join("TERA/S1Game/CookedPC");
        fs::create_dir_all(&binaries).unwrap();
        let spec = spec17()?;
        let client = relative(&cooked, &spec.client.file);
        fs::create_dir_all(client.parent().unwrap()).unwrap();
        let bytes = crate::test_env::game_cooked_pc()
            .and_then(|dir| fs::read(relative(&dir, &spec.client.file)).ok())
            .unwrap_or_default();
        fs::write(&client, bytes).unwrap();
        Some((cooked, json!({"arch":"x64","path":binaries.to_string_lossy()})))
    }

    fn profile_with_module(root: &Path, config: &str) -> Option<Vec<crate::profile::Module>> {
        let reference17 = reference17()?;
        let parity_dir = parity_dir()?;
        let module = root.join("modules").join(ID);
        fs::create_dir_all(module.join("data")).unwrap();
        for file in ["data/routes.json", "data/NinjaSkillColors.gpk", "data/palette.json", "data/extra.bin"] {
            fs::copy(reference17.join(file), module.join(file)).unwrap();
        }
        fs::copy(parity_dir.join("S1UI_CardComposeWindow.gpk"), module.join("data/S1UI_CardComposeWindow.gpk")).unwrap();
        fs::write(module.join("config.json"), config).unwrap();
        Some(vec![crate::profile::Module {
                id: ID.into(),
                enabled: true,
                implementation: "native-fixture".into(),
                source_hash: String::new(),
                settings_hash: String::new(),
                dependencies: vec![],
                conflicts: vec![],
                reason: String::new(),
                command_prefix: ID.into(),
                reloadable: false,
            }])
    }

    const COLORS: &str = r##"{"skills":{"Skyfall":"#ff4400","Inner Harmony":"#FF4400","Focus":"default","Nope":"#000000"}}"##;

    fn texts(lines: &[Line]) -> Vec<&str> {
        lines.iter().map(|line| line.text.as_str()).collect()
    }

    #[test]
    fn launch_installs_the_selected_colors_reroutes_and_cleans_up() {
        let temp = tempfile::tempdir().unwrap();
        let Some((cooked, metadata)) = fake_client(&temp.path().join("game")) else { return; };
        let Some(spec) = spec17() else { return; };
        let Some(base17) = base17() else { return; };
        let Some(_reference17) = reference17() else { return; };
        if sha256(&fs::read(relative(&cooked, &spec.client.file)).unwrap()) != spec.client.sha256 {
            eprintln!("Client file not present; skipped");
            return;
        }
        let root = temp.path().join("profile");
        let Some(profile) = profile_with_module(&root, COLORS) else { return; };
        let packages = Packages::load(&root, &profile).unwrap();
        let module = root.join("modules").join(ID);
        let folder = cooked.join(SESSION_FOLDER);
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join("stale.gpk"), b"old").unwrap();
        let lines = packages.launch(7, &metadata);
        let (expected, session, _) = build17(COLORS).unwrap();
        let expected = expected.unwrap();
        assert!(lines.iter().all(|line| !line.error), "{lines:?}");
        // This fake client has no interface packages, so the interface colors (which follow Inner
        // Harmony here) are skipped and the package is the effects' alone.
        let skipped = |line: &str| line.split(": the game's interface files differ").next().unwrap().to_owned();
        assert_eq!(texts(&lines).into_iter().map(skipped).collect::<Vec<_>>(), [
            "Ninja Skill Effects 17.0.0 loaded.",
            "Unknown skill in config.json: Nope",
            "Custom skill colors applied from config.json.",
            "Chi Bar color skipped",
            "Skill Borders color skipped",
            format!("Effect package installed and verified ({} effect packages).", session.effects.len()).as_str(),
        ]);
        // Skyfall's effects and Inner Harmony's (no Hit Effect: it is independent).
        assert!(session.effects.len() > 3 && session.screen.is_some());
        assert!(!folder.join("stale.gpk").exists());
        assert_eq!(fs::read(module.join("data/selected.gpk")).unwrap(), expected);
        assert_eq!(fs::read(folder.join("NinjaSkillColors.gpk")).unwrap(), expected);
        assert!(folder.join(format!("{ANCHOR}.gpk")).is_file());

        // The interface writes the session maps with the anchor redirected.
        let (cpm, pm) = write_test_maps(&cooked).unwrap();
        assert_ne!(fs::read(folder.join("pm")).unwrap(), pm);
        // No screen package in this fake client, so pm is the game's own again.
        let lines = packages.packages_ready(7, &json!({"success":true}), false);
        assert_eq!(texts(&lines), [
            format!("Rerouted {} effects in the Toolbox session cache.", session.effects.len()).as_str(),
            "Inner Harmony screen border skipped (different screen package, or another mod already changes it).",
        ]);
        let rerouted = reroute(&cpm, &pm, &expected, &session, SESSION_FOLDER, false).unwrap();
        assert_eq!(fs::read(folder.join("cpm")).unwrap(), rerouted.0);
        assert_eq!(fs::read(folder.join("pm")).unwrap(), pm);
        // Only the recolored effects moved; every other effect keeps its game row.
        let text = decode(&rerouted.0);
        for effect in &spec.effects {
            let moved = session.effects.iter().any(|row| row.key == effect.key);
            let kept = ['?', '|'].iter().any(|before| text.contains(&format!("{before}{}|", effect.old)));
            assert_eq!(kept, !moved, "{}", effect.logical);
        }
        assert_eq!(fs::read_dir(&folder).unwrap().count(), 4, "no temporary files left");
        // A second result for the same game does nothing.
        assert!(packages.packages_ready(7, &json!({"success":true}), false).is_empty());

        // A second game from the same client shares the package; other colors must wait.
        fs::write(module.join("config.json"), r##"{"skills":{"Skyfall":"#00FF00"}}"##).unwrap();
        let lines = packages.launch(8, &metadata);
        assert_eq!(lines.last().unwrap(), &Line { from: ID, error: true, text: "Install error: Close all TERA clients before switching colors.".into() });
        assert_eq!(fs::read(module.join("data/selected.gpk")).unwrap(), expected);
        fs::write(module.join("config.json"), COLORS).unwrap();
        let lines = packages.launch(9, &metadata);
        assert!(lines.iter().all(|line| !line.error), "{lines:?}");
        packages.disconnected(9);
        assert!(folder.join("NinjaSkillColors.gpk").exists());

        let log = fs::read_to_string(module.join("launch.log")).unwrap();
        assert!(log.contains(" Ninja Skill Effects 17.0.0 loaded.\n"), "{log}");
        assert!(log.contains(" Inner Harmony screen border skipped"), "{log}");

        packages.disconnected(7);
        assert!(!folder.exists());
        assert_eq!(fs::read(module.join("data/NinjaSkillColors.gpk")).unwrap(), base17);
        assert!(cooked.join(&spec.client.file).exists());

        // With the game closed, new colors replace the selected package.
        fs::write(module.join("config.json"), r##"{"skills":{"Skyfall":"#00FF00"}}"##).unwrap();
        let lines = packages.launch(10, &metadata);
        assert!(lines.iter().all(|line| !line.error), "{lines:?}");
        let (green, _, _) = build17(r##"{"skills":{"Skyfall":"#00FF00"}}"##).unwrap();
        assert_eq!(fs::read(module.join("data/selected.gpk")).unwrap(), green.unwrap());
        packages.disconnected(10);
        assert!(!folder.exists());
        let leftovers: Vec<_> = fs::read_dir(module.join("data")).unwrap().map(|entry| entry.unwrap().file_name()).collect();
        assert_eq!(leftovers.len(), 6, "{leftovers:?}");
    }

    #[test]
    fn default_colors_install_nothing() {
        let temp = tempfile::tempdir().unwrap();
        let Some((cooked, metadata)) = fake_client(&temp.path().join("game")) else { return; };
        let Some(spec17) = spec17() else { return; };
        let Some(reference17) = reference17() else { return; };
        if sha256(&fs::read(relative(&cooked, &spec17.client.file)).unwrap()) != spec17.client.sha256 {
            eprintln!("Client file not present; skipped");
            return;
        }
        let root = temp.path().join("profile");
        let config = fs::read_to_string(reference17.join("config.json")).unwrap();
        let Some(profile) = profile_with_module(&root, &config) else { return; };
        let packages = Packages::load(&root, &profile).unwrap();
        let lines = packages.launch(1, &metadata);
        assert_eq!(texts(&lines), ["Ninja Skill Effects 17.0.0 loaded.", "Using original game effects. No overrides installed."]);
        assert!(lines.iter().all(|line| !line.error));
        assert!(!cooked.join(SESSION_FOLDER).exists());
        assert!(!root.join("modules").join(ID).join("data/selected.gpk").exists());
        assert!(packages.packages_ready(1, &json!({"success":true}), false).is_empty());
        fs::remove_file(root.join("modules").join(ID).join("config.json")).unwrap();
        let lines = packages.launch(2, &metadata);
        assert!(lines[1].text.starts_with("Cannot read config.json. Using defaults. "), "{lines:?}");
        assert_eq!(lines[2].text, "Using original game effects. No overrides installed.");
        fs::write(root.join("modules").join(ID).join("config.json"), "{\"skills\": [\"#FF0000\"]}").unwrap();
        let lines = packages.launch(3, &metadata);
        assert_eq!(texts(&lines)[1..], ["Invalid config.json: Expected a skills object. Using default skill colors.", "Using original game effects. No overrides installed."]);
        assert!(!cooked.join(SESSION_FOLDER).exists());
    }

    #[test]
    fn failed_or_late_package_setup_leaves_the_maps_alone() {
        let temp = tempfile::tempdir().unwrap();
        let Some((cooked, metadata)) = fake_client(&temp.path().join("game")) else { return; };
        let Some(spec) = spec17() else { return; };
        if sha256(&fs::read(relative(&cooked, &spec.client.file)).unwrap()) != spec.client.sha256 {
            eprintln!("Client file not present; skipped");
            return;
        }
        let root = temp.path().join("profile");
        let Some(profile) = profile_with_module(&root, COLORS) else { return; };
        let packages = Packages::load(&root, &profile).unwrap();
        let folder = cooked.join(SESSION_FOLDER);
        for (client, data, released, error) in [
            (1, json!({"success":false,"error":"Invalid GPK!"}), false, "Reroute error: Toolbox could not set up its session packages. Interface error: Invalid GPK! Session folder: [NinjaSkillColors.gpk ("),
            (2, json!({"success":true}), true, "Reroute error: the game had already continued loading (package setup timed out)."),
            (5, json!({"success":true,"tamper":true}), false, "Reroute error: Session folder: ["),
        ] {
            packages.launch(client, &metadata);
            let (cpm, pm) = write_test_maps(&cooked).unwrap();
            if data["tamper"] == true {
                fs::write(folder.join("pm"), encode(&format!("{}Other.Thing,Other.Thing|", decode(&fs::read(folder.join("pm")).unwrap())))).unwrap();
            }
            let lines = packages.packages_ready(client, &data, released);
            assert!(lines.len() == 2 && lines[0].error && lines[0].text.starts_with(error), "{lines:?}");
            assert_eq!(lines[1], Line { from: ID, error: false, text: "Session maps set back to the game's own; effects stay unchanged.".into() });
            assert_eq!(fs::read(folder.join("cpm")).unwrap(), cpm);
            assert_eq!(fs::read(folder.join("pm")).unwrap(), pm);
            packages.disconnected(client);
        }
        packages.launch(3, &metadata);
        packages.launch(4, &metadata);
        packages.disconnected(3);
        assert!(folder.join("NinjaSkillColors.gpk").exists());
        packages.disconnected(4);
        assert!(!folder.exists());
    }

    #[test]
    fn skips_other_clients_and_damaged_packages() {
        let temp = tempfile::tempdir().unwrap();
        let Some((cooked, metadata)) = fake_client(&temp.path().join("game")) else { return; };
        let Some(spec) = spec17() else { return; };
        let Some(reference17) = reference17() else { return; };
        let root = temp.path().join("profile");
        let Some(profile) = profile_with_module(&root, COLORS) else { return; };
        let packages = Packages::load(&root, &profile).unwrap();
        let data = root.join("modules").join(ID).join("data");
        let lines = packages.launch(1, &json!({"arch":"ia32","path":metadata["path"]}));
        assert_eq!(lines.last().unwrap(), &Line { from: ID, error: true, text: "Skipped: this mod is built for the TERA Asura x64 client.".into() });
        fs::write(relative(&cooked, &spec.client.file), b"patched").unwrap();
        let lines = packages.launch(2, &metadata);
        assert!(lines.last().unwrap().error);
        assert!(lines.last().unwrap().text.starts_with("Skipped: the game files differ"));
        assert!(!cooked.join(SESSION_FOLDER).exists());
        assert!(!data.join("selected.gpk").exists());
        assert!(packages.packages_ready(2, &json!({"success":true}), false).is_empty());

        let Some(game_dir) = crate::test_env::game_cooked_pc() else { return; };
        let game = relative(&game_dir, &spec.client.file);
        if let Ok(bytes) = fs::read(game) {
            fs::write(relative(&cooked, &spec.client.file), bytes).unwrap();
            fs::write(data.join("NinjaSkillColors.gpk"), b"broken").unwrap();
            let lines = packages.launch(3, &metadata);
            assert_eq!(lines.last().unwrap(), &Line { from: ID, error: true, text: "Install error: Palette and base package do not match.".into() });
            fs::copy(reference17.join("data/NinjaSkillColors.gpk"), data.join("NinjaSkillColors.gpk")).unwrap();
            fs::write(root.join("modules").join(ID).join("config.json"), r##"{"skills":{"Hit Effect":"#FF0000"}}"##).unwrap();
            fs::write(data.join("extra.bin"), b"broken").unwrap();
            let lines = packages.launch(4, &metadata);
            assert_eq!(lines.last().unwrap(), &Line { from: ID, error: true, text: "Install error: Damaged extra.bin".into() });
            fs::write(root.join("modules").join(ID).join("config.json"), COLORS).unwrap();
            fs::remove_file(data.join("S1UI_CardComposeWindow.gpk")).unwrap();
            let lines = packages.launch(5, &metadata);
            assert_eq!(lines.last().unwrap(), &Line { from: ID, error: true, text: "Install error: data/S1UI_CardComposeWindow.gpk is missing or damaged (it comes from Instant Everything's client folder).".into() });
            assert!(!cooked.join(SESSION_FOLDER).join("NinjaSkillColors.gpk").exists());
        }
    }

    /// A made-up game that Priest Colors and one Ninja effect fit, with what the interface writes.
    fn small_game(cooked: &Path) -> (String, String, impl Fn()) {
        use crate::priest_colors::tests::{CPM, PM};
        let cpm = format!("{CPM}big_3?k_Nin.Nin_dup,k_Nin,0,4,|!cards?k_Card.Card_dup,k_Card,0,4,|!");
        let pm = format!("{PM}FX.Nin,k_Nin.Nin_dup|{ANCHOR}.Card,k_Card.Card_dup|");
        fs::write(cooked.join("CompositePackageMapper.dat"), encode(&cpm)).unwrap();
        fs::write(cooked.join("PkgMapper.dat"), encode(&pm)).unwrap();
        let session_cpm = encode(&format!("{cpm}{SESSION_FOLDER}\\{ANCHOR}?{ANCHOR}.Card,k_Card,0,9,|!"));
        let session_pm = encode(&anchored_pm(&pm).unwrap().0);
        let folder = session_folder(cooked);
        (cpm, pm, move || {
            fs::write(folder.join("cpm"), &session_cpm).unwrap();
            fs::write(folder.join("pm"), &session_pm).unwrap();
        })
    }

    #[test]
    fn priest_and_ninja_effects_share_the_session_maps() {
        use crate::priest_colors::tests::{small, ROUTED};
        let temp = tempfile::tempdir().unwrap();
        let cooked = temp.path().join("CookedPC");
        let priest = small(temp.path(), &cooked);
        let (cpm, pm, interface) = small_game(&cooked);
        let folder = session_folder(&cooked);
        fs::create_dir_all(&folder).unwrap();
        let package = GPK_MAGIC.to_le_bytes();
        fs::write(folder.join("NinjaSkillColors.gpk"), package).unwrap();
        let mut spec = Spec {
            package: Checked { file: "NinjaSkillColors.gpk".into(), sha256: sha256(&package) },
            client: Checked { file: String::new(), sha256: String::new() },
            screen: None,
            effects: vec![Effect {
                logical: "FX.Nin".into(), key: "k_Nin.Nin_dup".into(), name: "k_Nin".into(), offset: 0, size: 4,
                group: "big_3".into(), old: "k_Nin.Nin_dup,k_Nin,0,4,".into(), interface: false,
            }],
        };
        let read = |name: &str| decode(&fs::read(folder.join(name)).unwrap());
        let ninja_group = format!("{SESSION_FOLDER}\\NinjaSkillColors?k_Nin.Nin_dup,k_Nin,0,4,|!");
        let priest_group = format!("{SESSION_FOLDER}\\{ROUTED}");

        interface();
        let done = apply(&cooked, Some(&spec), Some((&priest, Look::Gold)), SESSION_FOLDER).unwrap();
        assert!(done.ninja.unwrap().is_ok() && done.priest.unwrap().is_ok());
        assert!(read("cpm").ends_with(&format!("{ninja_group}{priest_group}")), "{}", read("cpm"));
        assert!(read("cpm").contains("k_Card.Card_dup,k_Card,0,4,|"), "the anchor stays out");
        assert_eq!(read("pm"), pm);

        // One that doesn't fit the game leaves the other working.
        spec.effects[0].old = "k_Nin.Nin_dup,k_Nin,7,4,".into();
        interface();
        let done = apply(&cooked, Some(&spec), Some((&priest, Look::Gold)), SESSION_FOLDER).unwrap();
        assert!(done.ninja.unwrap().is_err() && done.priest.unwrap().is_ok());
        assert!(read("cpm").ends_with(&priest_group) && !read("cpm").contains("NinjaSkillColors"));

        // Neither: exactly the game's own maps.
        interface();
        apply(&cooked, None, None, SESSION_FOLDER).unwrap();
        assert_eq!((read("cpm"), read("pm")), (cpm, pm));
    }

    /// The same with the installed game's own maps and the real Ninja colors.
    #[test]
    fn priest_and_ninja_effects_share_the_maps_of_the_installed_game() {
        let Some(game) = crate::test_env::game_cooked_pc() else { return; };
        let Some((Some(package), spec, _)) = build17(COLORS) else { return; };
        let Ok((game_cpm, game_pm)) = game_maps(&game) else { return; };
        let temp = tempfile::tempdir().unwrap();
        let cooked = temp.path();
        let folder = session_folder(cooked);
        fs::create_dir_all(&folder).unwrap();
        fs::write(cooked.join("CompositePackageMapper.dat"), &game_cpm).unwrap();
        fs::write(cooked.join("PkgMapper.dat"), &game_pm).unwrap();
        fs::write(folder.join(&spec.package.file), package).unwrap();
        let (pm, names) = anchored_pm(&decode(&game_pm)).unwrap();
        let rows: String = names.iter().map(|name| format!("{name},x,0,9,|")).collect();
        fs::write(folder.join("pm"), encode(&pm)).unwrap();
        fs::write(folder.join("cpm"), encode(&format!("{SESSION_FOLDER}\\{ANCHOR}?{rows}!{}", decode(&game_cpm)))).unwrap();
        let priest = PriestColors::load(temp.path()).unwrap();
        let done = apply(cooked, Some(&spec), Some((&priest, Look::Sakura)), SESSION_FOLDER).unwrap();
        done.ninja.unwrap().unwrap();
        done.priest.unwrap().unwrap();
        let cpm = decode(&fs::read(folder.join("cpm")).unwrap());
        let group = |name: &str| {
            let start = cpm.find(&format!("{SESSION_FOLDER}\\{name}?")).unwrap();
            cpm[start..].split_once('!').unwrap().0.matches('|').count()
        };
        assert_eq!((group("NinjaSkillColors"), group("PriestColors")), (spec.effects.len(), priest.effects()));
        assert_eq!(cpm.matches('|').count(), decode(&game_cpm).matches('|').count(), "every effect is there once");
        assert_eq!(fs::read(folder.join("pm")).unwrap(), game_pm);
    }

    #[test]
    fn priest_colors_install_reroute_and_clean_up_without_ninja() {
        use crate::priest_colors::tests::{small, ROUTED};
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("profile");
        let cooked = temp.path().join("TERA/S1Game/CookedPC");
        let metadata = json!({"arch":"x64","path":temp.path().join("TERA/Binaries").to_string_lossy()});
        let packages = Packages { priest: Some(small(&root, &cooked)), ..Packages::disabled() };
        let (cpm, pm, interface) = small_game(&cooked);
        let (folder, module) = (session_folder(&cooked), root.join("modules").join(crate::priest_colors::ID));
        let line = |error: bool, text: &str| vec![priest_line(error, text.into())];
        let missing = "Using the game's own colors: data/S1UI_CardComposeWindow.gpk is missing or damaged";
        assert_eq!(packages.launch(1, &metadata), line(true, missing));
        assert!(!folder.exists());
        assert!(packages.packages_ready(1, &json!({"success":true}), false).is_empty());

        // The real anchor isn't in the source, so the rest runs with it already in place.
        let anchor = (module.join("data/none"), b"anchor".to_vec());
        let launch = |client: u64| -> Result<Look> {
            let look = packages.priest.as_ref().unwrap().install(&cooked)?;
            packages.sessions.lock().unwrap().installed.insert(client, cooked.clone());
            install_anchor(&folder, &anchor)?;
            packages.pending(client, &cooked, |pending| pending.priest = Some(look));
            Ok(look)
        };
        let read = |name: &str| decode(&fs::read(folder.join(name)).unwrap());
        assert_eq!(launch(1).unwrap(), Look::Gold);
        interface();
        assert_eq!(packages.packages_ready(1, &json!({"success":true}), false), line(false, "Celestial Gold is on (2 effects)."));
        assert!(read("cpm").ends_with(ROUTED));
        assert_eq!(read("pm"), pm);

        // A second game can't switch the look the first one is using.
        fs::write(module.join("config.json"), r#"{"sakuraContrast":true}"#).unwrap();
        assert_eq!(launch(2).unwrap_err().to_string(), "Close every TERA window before changing the look");
        let before = fs::read(module.join("data/celestial-gold.gpk")).unwrap();
        packages.disconnected(1);
        assert!(!folder.exists());
        assert_eq!(fs::read(module.join("data/celestial-gold.gpk")).unwrap(), before, "only the session folder is removed");

        // Restarted, it uses the new look. When the interface fails, the game keeps its own maps.
        assert_eq!(launch(3).unwrap(), Look::Sakura);
        assert_eq!(fs::read(folder.join("PriestColors.gpk")).unwrap(), fs::read(module.join("data/sakura.gpk")).unwrap());
        interface();
        let lines = packages.packages_ready(3, &json!({"success":false,"error":"Nope"}), false);
        assert!(lines.len() == 1 && lines[0].error && lines[0].text.contains("Nope"), "{lines:?}");
        assert_eq!((read("cpm"), read("pm")), (cpm, pm));
        packages.stop();
        assert!(!folder.exists());
    }

    #[test]
    fn disabled_mod_only_clears_leftovers() {
        let temp = tempfile::tempdir().unwrap();
        let Some((cooked, metadata)) = fake_client(&temp.path().join("game")) else { return; };
        let folder = cooked.join(SESSION_FOLDER);
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join("NinjaSkillColors.gpk"), b"left over").unwrap();
        let packages = Packages::disabled();
        assert!(packages.launch(1, &json!({"arch":"x64"})).is_empty());
        assert!(folder.exists(), "no game path, nothing touched");
        assert!(packages.launch(1, &metadata).is_empty());
        assert!(!folder.exists());
        assert!(packages.packages_ready(1, &json!({"success":true}), false).is_empty());
    }
}
