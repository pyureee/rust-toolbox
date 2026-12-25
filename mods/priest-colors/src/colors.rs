//! Priest Colors by Litok (0.1.5): recolored packages for 153 Priest skill effects, in two palettes.
//!
//! The packages are ready made. This picks the one chosen in the module's `config.json`, checks that
//! the game's own effects are the ones it was made from, and points the session copy of the game's
//! package map at it. The app has the session folder and writes the maps. No game file is changed.
use crate::{ID, SAKURA};
use anyhow::{anyhow, ensure, Context, Result};
use serde::Deserialize;
use std::{
    collections::{BTreeMap, HashMap},
    fs,
    io::{Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    sync::Mutex,
};
use toolbox_gpk::{
    decode, encode, install_anchor, install_package_file, read_anchor, sha256, sha256_file, ANCHOR,
};
use toolbox_plugin::launch::{Effects, Game, Maps, Say, Staged};

/// The chosen package's name in the session folder, and its group in the package map.
const PACKAGE: &str = "PriestColors.gpk";
const GROUP: &str = "PriestColors";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Look {
    Gold,
    Sakura,
}
impl Look {
    fn key(self) -> &'static str {
        match self {
            Self::Gold => "celestial-gold",
            Self::Sakura => "sakura",
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Self::Gold => "Celestial Gold",
            Self::Sakura => "Sakura Contrast",
        }
    }
}

#[derive(Deserialize)]
struct Index {
    entries: Vec<Entry>,
    palettes: BTreeMap<String, Package>,
}
#[derive(Deserialize)]
struct Package {
    sha256: String,
}
#[derive(Deserialize)]
struct Entry {
    name: String,
    key: String,
    package: String,
    original: Original,
    #[serde(rename = "celestial-gold")]
    gold: Span,
    sakura: Span,
}
#[derive(Deserialize)]
struct Original {
    group: String,
    offset: u64,
    size: usize,
    sha256: String,
}
#[derive(Deserialize)]
struct Span {
    offset: usize,
    size: usize,
}
impl Entry {
    fn span(&self, look: Look) -> &Span {
        match look {
            Look::Gold => &self.gold,
            Look::Sakura => &self.sakura,
        }
    }
}

pub struct PriestColors {
    module: PathBuf,
    index: Index,
    /// The look of each game that waits for its maps.
    pending: Mutex<HashMap<u64, Look>>,
    /// What became of it.
    routed: Mutex<HashMap<u64, (Look, Result<()>)>>,
}
impl PriestColors {
    pub fn load(root: &Path) -> Result<Self> {
        Ok(Self {
            module: root.join("modules").join(ID),
            index: serde_json::from_str(include_str!("../assets/index.json"))?,
            pending: Default::default(),
            routed: Default::default(),
        })
    }

    pub fn effects(&self) -> usize {
        self.index.entries.len()
    }

    /// Puts the chosen package into the session folder.
    pub fn install(&self, cooked: &Path, folder: &str) -> Result<Look> {
        let config = fs::read(self.module.join("config.json")).context("config.json is missing")?;
        let config: serde_json::Value =
            serde_json::from_slice(config.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&config))
                .context("config.json is not valid")?;
        let look = if config[SAKURA] == true { Look::Sakura } else { Look::Gold };
        let source = self.module.join("data").join(format!("{}.gpk", look.key()));
        let expected = &self.index.palettes.get(look.key()).context("Unknown look")?.sha256;
        let actual = sha256_file(&source).with_context(|| format!("data/{}.gpk is missing", look.key()))?;
        ensure!(actual == *expected, "data/{}.gpk is damaged", look.key());
        self.check_game(cooked)?;

        let folder = cooked.join(folder);
        let target = folder.join(PACKAGE);
        if target.exists() {
            // Another game is using it. Never change the bytes it reads.
            ensure!(sha256_file(&target)? == *expected, "Close every TERA window before changing the look");
        } else {
            fs::create_dir_all(&folder)?;
            install_package_file(&source, &target)?;
        }
        Ok(look)
    }

    /// The effects in the game must be the ones the packages were made from.
    fn check_game(&self, cooked: &Path) -> Result<()> {
        let mut files: HashMap<&str, fs::File> = HashMap::new();
        let mut bytes = vec![];
        for entry in &self.index.entries {
            let original = &entry.original;
            let changed = || format!("the game's {} effect has changed, so the mod needs an update", entry.name);
            let file = match files.entry(&original.group) {
                std::collections::hash_map::Entry::Occupied(file) => file.into_mut(),
                std::collections::hash_map::Entry::Vacant(place) => {
                    place.insert(fs::File::open(cooked.join(format!("{}.gpk", original.group))).with_context(changed)?)
                }
            };
            file.seek(SeekFrom::Start(original.offset))?;
            bytes.resize(original.size, 0);
            file.read_exact(&mut bytes).with_context(changed)?;
            ensure!(sha256(&bytes) == original.sha256, changed());
        }
        Ok(())
    }

    /// The composite map with every Priest effect loading from the installed package. Fails, changing
    /// nothing, when the maps don't have an effect exactly where it was, or something else moved it.
    /// Reads each map once: looking up 153 effects one by one would keep the game waiting.
    pub fn reroute(&self, cpm: &[u8], pm: &[u8], look: Look, folder: &str) -> Result<Vec<u8>> {
        let (cpm, pm) = (decode(cpm), decode(pm));
        let group = format!("{folder}\\{GROUP}?");
        ensure!(cpm.ends_with('!') && !cpm.contains(&group), "Unexpected package map");
        let entries = &self.index.entries;

        let mut names: HashMap<&str, &str> =
            entries.iter().map(|entry| (entry.name.as_str(), entry.key.as_str())).collect();
        for row in pm.split('|') {
            let Some((name, key)) = row.split_once(',') else { continue };
            if let Some(expected) = names.remove(name) {
                ensure!(key == expected, "Something else already changes {name}");
            }
        }
        ensure!(names.is_empty(), "The game no longer has {} of the effects", names.len());

        let mut waiting: HashMap<&str, &Entry> =
            entries.iter().map(|entry| (entry.key.as_str(), entry)).collect();
        let mut result = String::with_capacity(cpm.len() + entries.len() * 120);
        for block in cpm.split_terminator('!') {
            let (name, rows) = block.split_once('?').context("Unexpected package map")?;
            result += name;
            result.push('?');
            for row in rows.split_inclusive('|') {
                let entry = row.split_once(',').and_then(|(key, _)| waiting.remove(key));
                let Some(entry) = entry else {
                    result += row;
                    continue;
                };
                let old = &entry.original;
                ensure!(
                    name == old.group
                        && row == format!("{},{},{},{},|", entry.key, entry.package, old.offset, old.size),
                    "Something else already changes {}",
                    entry.name
                );
            }
            result.push('!');
        }
        ensure!(waiting.is_empty(), "The game no longer has {} of the effects", waiting.len());
        result += &group;
        for entry in entries {
            let span = entry.span(look);
            result += &format!("{},{},{},{},|", entry.key, entry.package, span.offset, span.size);
        }
        result.push('!');
        let bytes = encode(&result);
        ensure!(decode(&bytes) == result, "Package map round trip failed");
        Ok(bytes)
    }

    pub fn stage(&self, client: u64, cooked: &Path, folder: &str, anchor: &(PathBuf, Vec<u8>)) -> Result<Look> {
        let look = self.install(cooked, folder)?;
        install_anchor(&cooked.join(folder), anchor)?;
        self.pending.lock().unwrap().insert(client, look);
        Ok(look)
    }
}

fn failed(error: &str) -> String {
    format!("Using the game's own colors: {error}")
}
impl Effects for PriestColors {
    fn start(&self, game: &Game, say: Say) -> Staged {
        let look = (|| {
            let cooked = game.cooked_pc.filter(|_| game.metadata["arch"] == "x64");
            let cooked = cooked.context("this mod is made for the 64-bit TERA")?;
            let anchor = read_anchor(&self.module).map_err(|_| anyhow!("data/{ANCHOR}.gpk is missing or damaged"))?;
            self.stage(game.client, cooked, game.folder, &anchor)
        })();
        match look {
            Ok(look) => {
                say(false, format!("{} is ready.", look.name()));
                Staged { installed: true, waiting: true }
            }
            Err(error) => {
                say(true, failed(&format!("{error:#}")));
                let own = game.cooked_pc.map(|cooked| cooked.join(game.folder).join(PACKAGE));
                Staged { installed: own.is_some_and(|own| own.exists()), waiting: false }
            }
        }
    }
    fn reroute(&self, client: u64, maps: &mut Maps) {
        let Some(look) = self.pending.lock().unwrap().remove(&client) else { return };
        let result = PriestColors::reroute(self, &maps.cpm, &maps.pm, look, maps.folder).map(|cpm| maps.cpm = cpm);
        self.routed.lock().unwrap().insert(client, (look, result));
    }
    fn done(&self, client: u64, error: Option<&str>, say: Say) {
        let waited = self.pending.lock().unwrap().remove(&client).is_some();
        let routed = self.routed.lock().unwrap().remove(&client);
        match (error, routed) {
            (Some(error), routed) if waited || routed.is_some() => say(true, failed(error)),
            (None, Some((look, Ok(())))) => say(false, format!("{} is on ({} effects).", look.name(), self.effects())),
            (None, Some((_, Err(error)))) => say(true, failed(&format!("{error:#}"))),
            _ => {}
        }
    }
    fn restored(&self, error: Option<&str>, say: Say) {
        if let Some(error) = error {
            say(true, format!("Could not set the session maps back: {error}"));
        }
    }
    fn end(&self, client: u64, folder: Option<&Path>) {
        self.pending.lock().unwrap().remove(&client);
        self.routed.lock().unwrap().remove(&client);
        if let Some(folder) = folder {
            let _ = fs::remove_file(folder.join(PACKAGE));
        }
    }
}

/// A made-up game that this mod fits, for tests.
#[cfg(any(test, feature = "fixtures"))]
pub mod fixture;

#[cfg(test)]
mod tests;
