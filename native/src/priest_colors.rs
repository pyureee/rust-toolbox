//! Priest Colors by Litok (0.1.5): recolored packages for 153 Priest skill effects, in two palettes.
//!
//! The packages are ready made. This picks the one chosen in the module's `config.json`, checks that
//! the game's own effects are the ones it was made from, and points the session copy of the game's
//! package map at it. `ninja_skill_effects::Packages` runs it when a game starts, in the same session
//! folder and the same maps as Ninja Skill Effects and TCC. No game file is changed.
use crate::ninja_skill_effects::{decode, encode, install_package, sha256, SESSION_FOLDER};
use anyhow::{ensure, Context, Result};
use serde::Deserialize;
use std::{
    collections::{BTreeMap, HashMap},
    fs,
    io::{Read, Seek, SeekFrom},
    path::{Path, PathBuf},
};

pub const ID: &str = "priest-colors";
pub const SETTINGS: &str = include_str!("../../release/modules/priest-colors/config.json");
/// Off: Celestial Gold. On: Sakura Contrast.
pub const SAKURA: &str = "sakuraContrast";
/// The chosen package's name in the session folder, and its group in the package map.
pub(crate) const PACKAGE: &str = "PriestColors.gpk";
const GROUP: &str = "PriestColors";
/// The GPKs in a profile's `modules` folder that belong to this mod.
pub(crate) const PROFILE_PACKAGES: [&str; 3] = [
    "priest-colors/data/celestial-gold.gpk",
    "priest-colors/data/sakura.gpk",
    "priest-colors/data/S1UI_CardComposeWindow.gpk",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Look {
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
    pub(crate) fn name(self) -> &'static str {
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

pub(crate) struct PriestColors {
    pub(crate) module: PathBuf,
    index: Index,
}
impl PriestColors {
    pub(crate) fn load(root: &Path) -> Result<Self> {
        Ok(Self {
            module: root.join("modules").join(ID),
            index: serde_json::from_str(include_str!("priest_colors/index.json"))?,
        })
    }

    pub(crate) fn effects(&self) -> usize {
        self.index.entries.len()
    }

    /// Puts the chosen package into the session folder.
    pub(crate) fn install(&self, cooked: &Path) -> Result<Look> {
        let config = fs::read(self.module.join("config.json")).context("config.json is missing")?;
        let config: serde_json::Value =
            serde_json::from_slice(config.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&config))
                .context("config.json is not valid")?;
        let look = if config[SAKURA] == true { Look::Sakura } else { Look::Gold };
        let source = self.module.join("data").join(format!("{}.gpk", look.key()));
        let package = fs::read(&source).with_context(|| format!("data/{}.gpk is missing", look.key()))?;
        let expected = &self.index.palettes.get(look.key()).context("Unknown look")?.sha256;
        ensure!(sha256(&package) == *expected, "data/{}.gpk is damaged", look.key());
        self.check_game(cooked)?;

        let folder = cooked.join(SESSION_FOLDER);
        let target = folder.join(PACKAGE);
        if target.exists() {
            // Another game is using it. Never change the bytes it reads.
            ensure!(sha256(&fs::read(&target)?) == *expected, "Close every TERA window before changing the look");
        } else {
            fs::create_dir_all(&folder)?;
            install_package(&source, &target, &package)?;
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
    pub(crate) fn reroute(&self, cpm: &[u8], pm: &[u8], look: Look, folder: &str) -> Result<Vec<u8>> {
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
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::ninja_skill_effects::GPK_MAGIC;

    fn package(fill: u8) -> Vec<u8> {
        let mut bytes = GPK_MAGIC.to_le_bytes().to_vec();
        bytes.extend(900u16.to_le_bytes());
        bytes.resize(40, fill);
        bytes
    }

    /// Two small effects in a made-up game folder, with both looks in the profile.
    pub(crate) fn small(root: &Path, cooked: &Path) -> PriestColors {
        let module = root.join("modules").join(ID);
        fs::create_dir_all(module.join("data")).unwrap();
        fs::create_dir_all(cooked).unwrap();
        fs::write(module.join("config.json"), SETTINGS).unwrap();
        let (gold, sakura) = (package(1), package(2));
        fs::write(module.join("data/celestial-gold.gpk"), &gold).unwrap();
        fs::write(module.join("data/sakura.gpk"), &sakura).unwrap();
        fs::write(cooked.join("big_1.gpk"), b"..heal....").unwrap();
        fs::write(cooked.join("big_2.gpk"), b"smite").unwrap();
        let entry = |name: &str, group: &str, offset: u64, original: &[u8], at: usize| Entry {
            name: format!("FX_Priest.{name}"),
            key: format!("k_{name}.{name}_dup"),
            package: format!("k_{name}"),
            original: Original { group: group.into(), offset, size: original.len(), sha256: sha256(original) },
            gold: Span { offset: at, size: 20 },
            sakura: Span { offset: at, size: 20 },
        };
        PriestColors {
            module,
            index: Index {
                entries: vec![entry("Heal", "big_1", 2, b"heal", 0), entry("Smite", "big_2", 0, b"smite", 20)],
                palettes: [("celestial-gold", &gold), ("sakura", &sakura)]
                    .map(|(name, bytes)| (name.to_owned(), Package { sha256: sha256(bytes) }))
                    .into(),
            },
        }
    }
    pub(crate) const CPM: &str = "big_1?k_Heal.Heal_dup,k_Heal,2,4,|k_Other.Other_dup,k_Other,6,4,|!big_2?k_Smite.Smite_dup,k_Smite,0,5,|!";
    pub(crate) const PM: &str = "FX_Priest.Heal,k_Heal.Heal_dup|FX_Priest.Smite,k_Smite.Smite_dup|FX.Other,k_Other.Other_dup|";
    pub(crate) const ROUTED: &str = "PriestColors?k_Heal.Heal_dup,k_Heal,0,20,|k_Smite.Smite_dup,k_Smite,20,20,|!";

    #[test]
    fn the_shipped_list_matches_the_mod() {
        let mod_ = PriestColors::load(Path::new("nowhere")).unwrap();
        assert_eq!(mod_.effects(), 153);
        for look in [Look::Gold, Look::Sakura] {
            // Back to back, so no effect reads into the next one.
            let mut end = 0;
            for entry in &mod_.index.entries {
                assert_eq!(entry.span(look).offset, end, "{}", entry.name);
                end += entry.span(look).size;
            }
            assert!(mod_.index.palettes.contains_key(look.key()));
        }
        let config: serde_json::Value = serde_json::from_str(SETTINGS).unwrap();
        assert_eq!(config, serde_json::json!({ SAKURA: false }));
    }

    #[test]
    fn only_the_priest_effects_move() {
        let temp = tempfile::tempdir().unwrap();
        let mod_ = small(temp.path(), &temp.path().join("game"));
        let route = |cpm: &str, pm: &str| {
            mod_.reroute(&encode(cpm), &encode(pm), Look::Gold, "_X").map(|bytes| decode(&bytes))
        };
        let routed = route(CPM, PM).unwrap();
        assert_eq!(routed, format!("big_1?k_Other.Other_dup,k_Other,6,4,|!big_2?!_X\\{ROUTED}"));
        // Already changed, moved by something else, or not in the game: nothing is touched.
        assert!(route(&routed, PM).is_err());
        assert!(route(&CPM.replace("k_Heal,2,4", "k_Heal,9,4"), PM).is_err());
        assert!(route(&CPM.replace("big_2?", "other?"), PM).is_err());
        assert!(route("big_1?!", PM).is_err());
        assert!(route(CPM, &PM.replace("FX_Priest.Heal,k_Heal.Heal_dup", "FX_Priest.Heal,FX_Priest.Heal")).is_err());
        assert!(route(CPM, "FX.Other,k_Other.Other_dup|").is_err());
    }

    #[test]
    fn a_changed_game_or_a_damaged_file_installs_nothing() {
        let temp = tempfile::tempdir().unwrap();
        let cooked = temp.path().join("game");
        let mod_ = small(temp.path(), &cooked);
        let folder = cooked.join(SESSION_FOLDER);
        fs::write(cooked.join("big_2.gpk"), b"other").unwrap();
        assert!(format!("{:#}", mod_.install(&cooked).unwrap_err()).contains("FX_Priest.Smite effect has changed"));
        fs::remove_file(cooked.join("big_2.gpk")).unwrap();
        assert!(format!("{:#}", mod_.install(&cooked).unwrap_err()).contains("FX_Priest.Smite effect has changed"));
        fs::write(cooked.join("big_2.gpk"), b"smite").unwrap();
        fs::write(mod_.module.join("data/sakura.gpk"), b"broken").unwrap();
        fs::write(mod_.module.join("config.json"), r#"{"sakuraContrast":true}"#).unwrap();
        assert_eq!(mod_.install(&cooked).unwrap_err().to_string(), "data/sakura.gpk is damaged");
        fs::write(mod_.module.join("config.json"), "{").unwrap();
        assert!(mod_.install(&cooked).is_err());
        assert!(!folder.exists());
        fs::write(mod_.module.join("config.json"), SETTINGS).unwrap();
        assert_eq!(mod_.install(&cooked).unwrap(), Look::Gold);
        assert_eq!(fs::read(folder.join(PACKAGE)).unwrap(), package(1));
    }

    /// With the real game (only read): it has every original effect, and both looks fit its maps.
    #[test]
    fn the_installed_game_accepts_both_looks() {
        let Some(cooked) = crate::test_env::game_cooked_pc() else { return };
        let mod_ = PriestColors::load(Path::new("nowhere")).unwrap();
        let (Ok(cpm), Ok(pm)) = (
            fs::read(cooked.join("CompositePackageMapper.dat")),
            fs::read(cooked.join("PkgMapper.dat")),
        ) else {
            eprintln!("Game maps not present; skipped");
            return;
        };
        let started = std::time::Instant::now();
        mod_.check_game(&cooked).unwrap();
        eprintln!("Checking the game took {:?}", started.elapsed());
        for look in [Look::Gold, Look::Sakura] {
            let started = std::time::Instant::now();
            let routed = decode(&mod_.reroute(&cpm, &pm, look, SESSION_FOLDER).unwrap());
            eprintln!("Rerouting took {:?}", started.elapsed());
            let ours = &routed[routed.find("PriestColors?").unwrap()..];
            assert_eq!(ours.matches('|').count(), 153);
            for entry in &mod_.index.entries {
                assert_eq!(routed.matches(&format!("{},", entry.key)).count(), 1, "{}", entry.name);
            }
        }
    }
}
