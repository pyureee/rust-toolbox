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
//!
//! The app does the parts that aren't only this mod's: the session folder and writing the maps.
use crate::ID;
use anyhow::{bail, ensure, Context, Result};
use serde::Deserialize;
use std::{
    collections::HashMap,
    fs,
    io::Write,
    path::{Path, PathBuf},
    sync::Mutex,
};
use toolbox_gpk::{decode, encode, install_anchor, install_package, read_anchor, sha256, MAGIC};
use toolbox_plugin::launch::{Effects, Game, Maps, Say, Staged};

mod colors;
mod flame;
mod pkgio;
mod ui;

/// The selected package, next to the base package in `data`.
const SELECTED: &str = "selected.gpk";
const VERSION: &str = "17.0.0";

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
        && u32::from_le_bytes(pkg[offset..offset + 4].try_into().unwrap()) == MAGIC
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

/// Reroutes the effects of `spec`, whose package is in the session folder. True if the screen border
/// was rerouted too. It is skipped when the client's screen package differs from the one the border
/// was built from, or when something else already maps that path.
fn route(spec: &Spec, maps: &mut Maps) -> Result<bool> {
    let with_screen = match &spec.screen {
        Some(screen) => {
            let screen_file = relative(maps.cooked_pc, &screen.original.file);
            screen_file.exists()
                && sha256(&fs::read(&screen_file)?) == screen.original.sha256
                && !decode(&maps.pm).contains(&format!("{},", screen.logical))
        }
        None => false,
    };
    let package = fs::read(maps.cooked_pc.join(maps.folder).join(&spec.package.file))?;
    (maps.cpm, maps.pm) = reroute(&maps.cpm, &maps.pm, &package, spec, maps.folder, with_screen)?;
    Ok(with_screen)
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

fn is_compatible_x64(bytes: &[u8]) -> bool {
    bytes.len() >= 6
        && u32::from_le_bytes(bytes[0..4].try_into().unwrap()) == MAGIC
        && u16::from_le_bytes(bytes[4..6].try_into().unwrap()) >= 897
}

pub struct NinjaEffects {
    module: PathBuf,
    spec: Spec,
    /// The session spec of the package that each game waiting for its maps got.
    pending: Mutex<HashMap<u64, Spec>>,
    /// What became of it.
    routed: Mutex<HashMap<u64, (Spec, Result<bool>)>>,
}

impl NinjaEffects {
    /// Reads the mod's data from the profile's `modules\ninja-skill-effects`.
    pub fn load(root: &Path) -> Result<Self> {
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
        Ok(Self { module, spec, pending: Default::default(), routed: Default::default() })
    }

    fn log(&self, say: Say, error: bool, text: String) {
        let stamp = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
        if let Ok(mut file) = fs::OpenOptions::new().create(true).append(true).open(self.module.join("launch.log")) {
            let _ = writeln!(file, "{stamp} {text}");
        }
        say(error, text);
    }

    fn stage(&self, game: &Game, staged: &mut Staged, say: Say) -> Result<String> {
        let spec = &self.spec;
        let Some(cooked) = game.cooked_pc.filter(|_| game.metadata["arch"] == "x64") else {
            return Ok("Skipped: this mod is built for the TERA Asura x64 client.".into());
        };
        let client_file = relative(cooked, &spec.client.file);
        if !client_file.is_file() || sha256(&fs::read(&client_file)?) != spec.client.sha256 {
            return Ok("Skipped: the game files differ from the ones these effects were built from (client patch?). The effects need rebuilding.".into());
        }
        let folder = cooked.join(game.folder);
        let target = folder.join(&spec.package.file);
        let Some((selected_spec, selected)) = self.prepare(cooked, &target, say)? else {
            return Ok("Using original game effects. No overrides installed.".into());
        };
        let package = fs::read(&selected)?;

        let anchor = read_anchor(&self.module)?;

        // GPKManager.install: a symbolic link to the selected package, or a copy when Windows
        // refuses the link (like the original's fallback).
        ensure!(
            is_compatible_x64(&package),
            "Trying to install incompatible GPK file: {}",
            target.display()
        );
        if game.shared && target.is_file() {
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
        staged.installed = true;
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
        self.pending.lock().unwrap().insert(game.client, selected_spec);
        staged.waiting = true;
        Ok(message)
    }

    /// lib/colors.js `prepare`: builds the colors set in `config.json` into `data/selected.gpk`
    /// (rewritten only when the selection changed) and returns its session spec, or None when every
    /// skill keeps the game's colors. `target` is the package's place in the session folder. The
    /// interface colors (`ui`) are built from the client's own interface packages in `cooked`.
    fn prepare(&self, cooked: &Path, target: &Path, say: Say) -> Result<Option<(Spec, PathBuf)>> {
        let data = self.module.join("data");
        let raw = match fs::read(self.module.join("config.json")) {
            Ok(bytes) => String::from_utf8_lossy(&bytes).into_owned(),
            Err(error) => {
                self.log(say, false, format!("Cannot read config.json. Using defaults. {error}"));
                "{}".into()
            }
        };
        let base = fs::read(data.join(&self.spec.package.file))
            .with_context(|| format!("data/{} is missing", self.spec.package.file))?;
        let palette: colors::Palette = serde_json::from_slice(
            &fs::read(data.join("palette.json")).context("data/palette.json is missing")?,
        )
        .context("data/palette.json is invalid")?;
        let (mut messages, mut interface_messages) = (vec![], vec![]);
        let built = colors::build(
            &self.spec,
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
            self.log(say, false, message);
        }
        let (bytes, spec) = built?;
        let Some(bytes) = bytes else {
            for message in interface_messages {
                self.log(say, false, message);
            }
            return Ok(None);
        };
        // Never change the bytes a running client's link points at.
        let cache = data.join(SELECTED);
        if fs::read(&cache).map_or(true, |old| sha256(&old) != spec.package.sha256) {
            ensure!(!target.exists(), "Close all TERA clients before switching colors.");
            replace_file(&cache, &bytes)?;
        }
        self.log(say, false, "Custom skill colors applied from config.json.".into());
        for message in interface_messages {
            self.log(say, false, message);
        }
        Ok(Some((spec, cache)))
    }

    fn applied(&self, say: Say, spec: &Spec, screen: bool) {
        self.log(say,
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
            self.log(say, false, if screen {
                "Inner Harmony screen border rerouted.".into()
            } else {
                "Inner Harmony screen border skipped (different screen package, or another mod already changes it).".into()
            });
        }
    }

}

impl Effects for NinjaEffects {
    fn start(&self, game: &Game, say: Say) -> Staged {
        let mut staged = Staged::default();
        self.log(say, false, format!("Ninja Skill Effects {VERSION} loaded."));
        match self.stage(game, &mut staged, say) {
            Ok(message) => self.log(say, message.starts_with("Skipped"), message),
            Err(error) => self.log(say, true, format!("Install error: {error:#}")),
        }
        staged
    }
    fn reroute(&self, client: u64, maps: &mut Maps) {
        let Some(spec) = self.pending.lock().unwrap().remove(&client) else { return };
        let result = route(&spec, maps);
        self.routed.lock().unwrap().insert(client, (spec, result));
    }
    fn done(&self, client: u64, error: Option<&str>, say: Say) {
        self.pending.lock().unwrap().remove(&client);
        let routed = self.routed.lock().unwrap().remove(&client);
        match (error, routed) {
            (Some(error), _) => self.log(say, true, format!("Reroute error: {error}")),
            (None, Some((spec, Ok(screen)))) => self.applied(say, &spec, screen),
            (None, Some((_, Err(error)))) => self.log(say, true, format!("Reroute error: {error:#}. Effects stay unchanged.")),
            (None, None) => {}
        }
    }
    fn restored(&self, error: Option<&str>, say: Say) {
        match error {
            None => self.log(say, false, "Session maps set back to the game's own; effects stay unchanged.".into()),
            Some(error) => self.log(say, true, format!("Could not set the session maps back: {error}")),
        }
    }
    fn end(&self, client: u64, folder: Option<&Path>) {
        self.pending.lock().unwrap().remove(&client);
        self.routed.lock().unwrap().remove(&client);
        if let Some(folder) = folder {
            let _ = fs::remove_file(folder.join(&self.spec.package.file));
        }
    }
}

#[cfg(test)]
mod tests;
