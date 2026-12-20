//! Interface colors, a native addition (the JavaScript mod has none): the Ninja Chi bar of the
//! character window and the glow frames the skill bars draw around a slot (chained skills, Inner
//! Harmony's Harmonious skills, toggled buffs such as Focus), recolored with the colors in
//! `config.json`.
//!
//! `assets/ninja-skill-effects/ui.json` (built by `docs/ninja-skill-effects-ui/build-ui.cjs`) lists
//! the game's interface packages involved and where their colors sit. At launch the packages are
//! read from the client and checked against the recorded checksums; the copies with the new colors
//! join the selected package and are rerouted like the effects. Only DXT5 color endpoints and a few
//! ActionScript color constants change, so shapes, alpha and animation stay the game's.
//!
//! The slot glow frames are shared by every class and every glowing slot: one color for all of them.
use super::{colors::INNER_HARMONY, pkgio, sha256, Effect};
use anyhow::{ensure, Context, Result};
use indexmap::IndexMap;
use serde::Deserialize;
use serde_json::Value;
use std::{
    fs::File,
    io::{Read, Seek, SeekFrom},
    path::Path,
};

pub const CHI_BAR: &str = "Chi Bar";
pub const SKILL_BORDERS: &str = "Skill Borders";
/// The `config.json` names of the interface parts.
pub const NAMES: [&str; 2] = [CHI_BAR, SKILL_BORDERS];

const UI_JSON: &str = include_str!("../../assets/ninja-skill-effects/ui.json");

#[derive(Clone, Debug, Deserialize)]
pub struct Ui {
    pub packages: Vec<Package>,
}

/// One interface package of the game, as the client holds it.
#[derive(Clone, Debug, Deserialize)]
pub struct Package {
    /// The `config.json` name whose color it takes.
    pub part: String,
    #[serde(default)]
    pub direct: bool,
    pub logical: String,
    pub key: String,
    pub name: String,
    pub group: String,
    /// The game's cpm row: `key,name,offset,size,`.
    pub old: String,
    pub sha256: String,
    pub size: usize,
    /// The character window package is stored uncompressed.
    pub compressed: bool,
    pub textures: Vec<Texture>,
    pub constants: Vec<Constant>,
}

/// A DXT5 texture: its mips (image offsets) and the rectangles to recolor (empty: all of it), in
/// pixels of the first mip.
#[derive(Clone, Debug, Deserialize)]
pub struct Texture {
    pub name: String,
    pub mips: Vec<Mip>,
    pub rects: Vec<[usize; 4]>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct Mip {
    pub at: usize,
    pub width: usize,
    pub height: usize,
}

/// An ActionScript color: three pushed integers (red, green, blue) or one (0xRRGGBB).
#[derive(Clone, Debug, Deserialize)]
pub struct Constant {
    pub at: Vec<usize>,
    #[serde(rename = "type")]
    pub kind: u8,
    pub stock: String,
}

pub fn load() -> Result<Ui> {
    serde_json::from_str(UI_JSON).context("Invalid interface color data")
}

pub fn rgb(hex: &str) -> Result<[u8; 3]> {
    ensure!(hex.len() == 7 && hex.starts_with('#'), "Invalid color {hex}");
    let value = u32::from_str_radix(&hex[1..], 16).with_context(|| format!("Invalid color {hex}"))?;
    Ok([(value >> 16) as u8, (value >> 8) as u8, value as u8])
}

/// The color of each interface part: its own entry in `config.json` (`"default"`, or an invalid
/// color, keeps the game's), or Inner Harmony's color when the file has no entry for it. `colors`
/// are the valid custom colors `settings` read from the same file.
pub fn targets(raw: &str, colors: &IndexMap<String, String>) -> Vec<(&'static str, String)> {
    let skills = serde_json::from_str::<Value>(raw.strip_prefix('\u{feff}').unwrap_or(raw))
        .ok()
        .and_then(|config| config.get("skills").filter(|skills| skills.is_object()).cloned());
    NAMES
        .into_iter()
        .filter_map(|name| {
            let own = skills.as_ref().is_some_and(|skills| skills.get(name).is_some());
            let color = if own { colors.get(name) } else { colors.get(INNER_HARMONY) };
            color.map(|hex| (name, hex.clone()))
        })
        .collect()
}

/// A game color in the configured color: the brightest and the dimmest channel stay the game's
/// (brightness and whiteness), and the difference between them takes the configured color's hue and
/// saturation. Grays stay as they are.
pub fn recolor(color: [u8; 3], target: [u8; 3]) -> [u8; 3] {
    let high = *color.iter().max().unwrap();
    let low = *color.iter().min().unwrap();
    let peak = *target.iter().max().unwrap();
    if high == low {
        return color;
    }
    target.map(|channel| {
        let share = if peak == 0 { 0.0 } else { f64::from(channel) / f64::from(peak) };
        (f64::from(low) + f64::from(high - low) * share).round() as u8
    })
}

fn expand565(value: u16) -> [u8; 3] {
    let (r, g, b) = ((value >> 11) & 31, (value >> 5) & 63, value & 31);
    [((r << 3) | (r >> 2)) as u8, ((g << 2) | (g >> 4)) as u8, ((b << 3) | (b >> 2)) as u8]
}

fn pack565(color: [u8; 3]) -> u16 {
    let scale = |value: u8, max: u32| ((u32::from(value) * max + 127) / 255) as u16;
    (scale(color[0], 31) << 11) | (scale(color[1], 63) << 5) | scale(color[2], 31)
}

/// Recolors the color endpoints of every 4x4 DXT5 block that touches `rects` (in this mip's
/// pixels; empty: every block). DXT5 always interpolates four colors, so the order of the
/// endpoints does not matter; alpha blocks stay as they are. Returns the blocks changed.
fn dxt5(image: &mut [u8], mip: &Mip, rects: &[[usize; 4]], target: [u8; 3]) -> Result<usize> {
    let (columns, rows) = (mip.width.div_ceil(4), mip.height.div_ceil(4));
    let end = mip.at.checked_add(columns * rows * 16).context("Bad texture range")?;
    ensure!(end <= image.len(), "Bad texture range");
    let mut changed = 0;
    for row in 0..rows {
        for column in 0..columns {
            let (x, y) = (column * 4, row * 4);
            let touches = |&[rx, ry, rw, rh]: &[usize; 4]| x < rx + rw && rx < x + 4 && y < ry + rh && ry < y + 4;
            if !rects.is_empty() && !rects.iter().any(touches) {
                continue;
            }
            let block = mip.at + (row * columns + column) * 16 + 8;
            let mut edited = false;
            for endpoint in [block, block + 2] {
                let old = u16::from_le_bytes([image[endpoint], image[endpoint + 1]]);
                let new = pack565(recolor(expand565(old), target));
                if new != old {
                    image[endpoint..endpoint + 2].copy_from_slice(&new.to_le_bytes());
                    edited = true;
                }
            }
            changed += usize::from(edited);
        }
    }
    Ok(changed)
}

fn read_int(image: &[u8], at: usize) -> Result<i32> {
    image
        .get(at..at + 4)
        .map(|bytes| i32::from_le_bytes(bytes.try_into().unwrap()))
        .context("Bad constant offset")
}

fn constant(image: &mut [u8], item: &Constant, target: [u8; 3]) -> Result<()> {
    ensure!(item.kind == 7, "Unsupported constant type {}", item.kind);
    let stock = rgb(&item.stock)?;
    let new = recolor(stock, target);
    match item.at.as_slice() {
        [r, g, b] => {
            for (index, &at) in [*r, *g, *b].iter().enumerate() {
                ensure!(read_int(image, at)? == i32::from(stock[index]), "Unexpected interface constant");
                image[at..at + 4].copy_from_slice(&i32::from(new[index]).to_le_bytes());
            }
        }
        [at] => {
            let packed = |c: [u8; 3]| (i32::from(c[0]) << 16) | (i32::from(c[1]) << 8) | i32::from(c[2]);
            ensure!(read_int(image, *at)? == packed(stock), "Unexpected interface constant");
            image[*at..*at + 4].copy_from_slice(&packed(new).to_le_bytes());
        }
        _ => anyhow::bail!("Bad constant"),
    }
    Ok(())
}

/// The package with its colors in `target`. `file` must be the game's own copy.
pub fn part(file: &[u8], package: &Package, target: [u8; 3]) -> Result<Vec<u8>> {
    ensure!(
        file.len() == package.size && sha256(file) == package.sha256,
        "{} differs from the game files the interface colors were built for",
        package.logical
    );
    let mut image = if package.compressed { pkgio::image(file)? } else { file.to_vec() };
    for texture in &package.textures {
        let base = texture.mips.first().context("Texture without mips")?.width;
        for mip in &texture.mips {
            let rects: Vec<[usize; 4]> = texture
                .rects
                .iter()
                .map(|r| {
                    let scale = |v: usize, round_up: bool| {
                        let n = v * mip.width;
                        if round_up { n.div_ceil(base) } else { n / base }
                    };
                    let (x0, y0) = (scale(r[0], false), scale(r[1], false));
                    let (x1, y1) = (scale(r[0] + r[2], true), scale(r[1] + r[3], true));
                    [x0, y0, x1 - x0, y1 - y0]
                })
                .collect();
            dxt5(&mut image, mip, &rects, target).with_context(|| format!("Texture {}", texture.name))?;
        }
    }
    for item in &package.constants {
        constant(&mut image, item, target)?;
    }
    if package.compressed {
        pkgio::repack(file, &image)
    } else {
        Ok(image)
    }
}

/// The game's own copy of `package`: its bytes in the composite file the game's map names.
pub fn stock(cooked_pc: &Path, package: &Package) -> Result<Vec<u8>> {
    let fields: Vec<&str> = package.old.split(',').collect();
    ensure!(fields.len() == 5 && fields[0] == package.key && fields[1] == package.name, "Bad interface row");
    let offset: u64 = fields[2].parse().context("Bad interface row")?;
    let size: usize = fields[3].parse().context("Bad interface row")?;
    ensure!(size == package.size, "Bad interface row");
    let mut file = File::open(cooked_pc.join(format!("{}.gpk", package.group)))?;
    file.seek(SeekFrom::Start(offset))?;
    let mut bytes = vec![0; size];
    file.read_exact(&mut bytes)?;
    Ok(bytes)
}

// Keep the original texture redirects working, but let the logical shortcut paths
// select a separate copy that cannot share a stock package's cached object name.
pub const PRIVATE: &str = "NinjaUI_";
fn private_copy(row: &Effect, bytes: &[u8]) -> Result<(Effect, Vec<u8>)> {
    let mut image = pkgio::image(bytes)?;
    let original = row.name.as_bytes();
    let tail = row.name.get(PRIVATE.len()..).context("Short interface package name")?;
    let name = format!("{PRIVATE}{tail}");
    let mut indices = image.windows(original.len()).enumerate()
        .filter_map(|(at, value)| (value == original).then_some(at));
    let at = indices.next().context("Missing interface package name")?;
    ensure!(indices.next().is_none() && at >= 4
        && image[at - 4..at] == ((original.len() + 1) as u32).to_le_bytes()
        && image.get(at + original.len()) == Some(&0), "Unexpected UI name table");
    image[at..at + original.len()].copy_from_slice(name.as_bytes());
    let renamed = pkgio::repack(bytes, &image)?;
    let key = row.key.replacen(&row.name, &name, 1);
    Ok((Effect { key, name, size: renamed.len(), ..row.clone() }, renamed))
}

/// The recolored interface packages for `targets`, as rows (offsets from 0, in order) and bytes,
/// and the parts done. A part whose game packages differ from the recorded ones is left out with a
/// message.
pub fn build(
    cooked_pc: &Path,
    targets: &[(&'static str, String)],
    log: &mut dyn FnMut(String),
) -> Result<(Vec<(Effect, Vec<u8>)>, Vec<&'static str>)> {
    let ui = load()?;
    let (mut out, mut done) = (vec![], vec![]);
    for (name, hex) in targets {
        let target = rgb(hex)?;
        let packages: Vec<&Package> = ui.packages.iter().filter(|package| package.part == *name).collect();
        let built: Result<Vec<(Effect, Vec<u8>)>> = packages
            .iter()
            .map(|package| {
                let bytes = part(&stock(cooked_pc, package)?, package, target)?;
                let row = Effect {
                    logical: package.logical.clone(),
                    key: package.key.clone(),
                    name: package.name.clone(),
                    offset: 0,
                    size: bytes.len(),
                    group: package.group.clone(),
                    old: package.old.clone(),
                    interface: true,
                };
                Ok((row, bytes))
            })
            .collect();
        match built {
            Ok(parts) => {
                if *name == SKILL_BORDERS {
                    for (row, bytes) in &parts {
                        // The current quick-slot packages use direct mapped keys like Chi.
                        if !row.logical.starts_with("S1UI_TestQuickSlot") {
                            out.push(private_copy(row, bytes)?);
                        }
                    }
                }
                out.extend(parts);
                done.push(*name);
            }
            Err(error) => log(format!(
                "{name} color skipped: the game's interface files differ from the ones it was built for (client patch?). {error:#}"
            )),
        }
    }
    Ok((out, done))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recolor_keeps_brightness_and_whiteness() {
        let orange = rgb("#FF6300").unwrap();
        // The slot glow's cyan becomes orange; its white core stays whitish.
        assert_eq!(recolor([0, 200, 255], orange), [255, 99, 0]);
        assert_eq!(recolor([180, 255, 255], orange), [255, 209, 180]);
        // The Chi bar's colors (the movie's tint, text and glow).
        assert_eq!(recolor([0x8F, 0x60, 0xFF], orange), [255, 158, 96]);
        assert_eq!(recolor([0x51, 0x35, 0xFF], orange), [255, 131, 53]);
        // Grays, black and white stay; the configured hue keeps its own saturation.
        for gray in [[0, 0, 0], [128, 128, 128], [255, 255, 255]] {
            assert_eq!(recolor(gray, orange), gray);
        }
        assert_eq!(recolor([0, 0, 255], rgb("#FFFFFF").unwrap()), [255, 255, 255]);
        assert_eq!(recolor([0, 0, 200], rgb("#000000").unwrap()), [0, 0, 0]);
        assert_eq!(recolor([20, 40, 200], rgb("#804020").unwrap()), [200, 110, 65]);
    }

    #[test]
    fn rgb565_round_trips() {
        for value in 0..=u16::MAX {
            assert_eq!(pack565(expand565(value)), value);
        }
    }

    #[test]
    fn dxt5_recolors_only_the_blocks_in_the_rectangles() {
        // 8x8 texture: four blocks, all cyan to white, with alpha.
        let mut image = vec![0u8; 4 + 64];
        let cyan = pack565([0, 200, 255]);
        let white = pack565([255, 255, 255]);
        for block in 0..4 {
            let at = 4 + block * 16;
            image[at..at + 8].copy_from_slice(&[255, 0, 1, 2, 3, 4, 5, 6]);
            image[at + 8..at + 10].copy_from_slice(&cyan.to_le_bytes());
            image[at + 10..at + 12].copy_from_slice(&white.to_le_bytes());
            image[at + 12..at + 16].copy_from_slice(&[0x1b; 4]);
        }
        let before = image.clone();
        let mip = Mip { at: 4, width: 8, height: 8 };
        // Only the top right block.
        let changed = dxt5(&mut image, &mip, &[[5, 1, 2, 2]], rgb("#FF6300").unwrap()).unwrap();
        assert_eq!(changed, 1);
        let differs: Vec<usize> = (0..image.len()).filter(|&i| image[i] != before[i]).collect();
        assert!(differs.iter().all(|&i| (4 + 16 + 8..4 + 16 + 10).contains(&i)), "{differs:?}");
        assert_eq!(u16::from_le_bytes([image[28], image[29]]), pack565([255, 99, 0]));
        // Every block, when no rectangles are given; the white endpoint never changes.
        assert_eq!(dxt5(&mut image, &mip, &[], rgb("#FF6300").unwrap()).unwrap(), 3);
        assert!(dxt5(&mut image, &Mip { at: 8, width: 8, height: 8 }, &[], [0; 3]).is_err());
    }

    #[test]
    fn constants_are_checked_then_recolored() {
        let mut image = vec![0u8; 16];
        image[0..4].copy_from_slice(&0x8f_i32.to_le_bytes());
        image[4..8].copy_from_slice(&0x60_i32.to_le_bytes());
        image[8..12].copy_from_slice(&0xff_i32.to_le_bytes());
        image[12..16].copy_from_slice(&0x5135ff_i32.to_le_bytes());
        let orange = rgb("#FF6300").unwrap();
        let tint = Constant { at: vec![0, 4, 8], kind: 7, stock: "#8F60FF".into() };
        let glow = Constant { at: vec![12], kind: 7, stock: "#5135FF".into() };
        constant(&mut image, &tint, orange).unwrap();
        constant(&mut image, &glow, orange).unwrap();
        assert_eq!([read_int(&image, 0).unwrap(), read_int(&image, 4).unwrap(), read_int(&image, 8).unwrap()], [255, 158, 96]);
        assert_eq!(read_int(&image, 12).unwrap(), 0xff8335);
        // Not the game's value any more: refused.
        assert!(constant(&mut image, &glow, orange).is_err());
        assert!(constant(&mut image, &Constant { at: vec![12], kind: 6, stock: "#FF8335".into() }, orange).is_err());
    }

    #[test]
    fn parts_follow_inner_harmony_unless_set() {
        let colors: IndexMap<String, String> = [("Inner Harmony", "#FF6300"), ("Chi Bar", "#00FF00")]
            .into_iter()
            .map(|(a, b)| (a.to_owned(), b.to_owned()))
            .collect();
        let own = r##"{"skills":{"Inner Harmony":"#ff6300","Chi Bar":"#00ff00"}}"##;
        assert_eq!(targets(own, &colors), [(CHI_BAR, "#00FF00".into()), (SKILL_BORDERS, "#FF6300".into())]);
        // "default" (or an invalid color, which settings leaves out) keeps the game's colors.
        let default = r##"{"skills":{"Inner Harmony":"#ff6300","Chi Bar":"default","Skill Borders":"blue"}}"##;
        let only_harmony: IndexMap<String, String> = [("Inner Harmony".to_owned(), "#FF6300".to_owned())].into_iter().collect();
        assert!(targets(default, &only_harmony).is_empty());
        // Nothing custom: nothing to do.
        assert!(targets(r#"{"skills":{}}"#, &IndexMap::new()).is_empty());
        assert!(targets("not json", &IndexMap::new()).is_empty());
    }

    /// Every package in ui.json, from the installed client when this machine has it: only the
    /// recorded color bytes change, the constants get the new colors and the package still reads.
    #[test]
    fn real_interface_packages_change_only_their_colors() {
        let Some(cooked) = crate::test_env::game_cooked_pc() else { return; };
        let ui = load().unwrap();
        assert_eq!(ui.packages.len(), 21);
        let quick: Vec<_> = ui.packages.iter().filter(|p| p.logical.starts_with("S1UI_TestQuickSlot")).collect();
        assert_eq!(quick.len(), 6);
        for package in quick {
            assert_eq!(package.part, SKILL_BORDERS);
            assert_eq!(package.textures.len(), 1);
            let atlas = &package.textures[0];
            let mip = &atlas.mips[0];
            assert_eq!(atlas.rects.len(), 35);
            assert!(atlas.rects.iter().all(|&[x,y,w,h]| w == 64 && h == 64 && x+w <= mip.width && y+h <= mip.height));
        }
        let target = rgb("#FF6300").unwrap();
        for package in &ui.packages {
            let Ok(file) = stock(&cooked, package) else {
                eprintln!("Client not present; skipped {}", package.logical);
                continue;
            };
            let before = if package.compressed { pkgio::image(&file).unwrap() } else { file.clone() };
            let built = part(&file, package, target).unwrap();
            // For a look at the result: NINJA_UI_DUMP=<folder> writes each recolored package there.
            if let Some(folder) = std::env::var_os("NINJA_UI_DUMP") {
                std::fs::write(Path::new(&folder).join(format!("{}.pkg", package.logical)), &built).unwrap();
            }
            let after = if package.compressed { pkgio::image(&built).unwrap() } else { built.clone() };
            assert_eq!(after.len(), before.len());
            // A compressed package's summary holds its new chunk sizes; the rest is the image.
            let start = if package.compressed { pkgio::summary(&file).unwrap()[0].uoff } else { 0 };
            let allowed = |at: usize| {
                package.textures.iter().flat_map(|t| &t.mips).any(|mip| {
                    let blocks = mip.width.div_ceil(4) * mip.height.div_ceil(4);
                    at >= mip.at && at < mip.at + blocks * 16 && (at - mip.at) % 16 >= 8 && (at - mip.at) % 16 < 12
                }) || package.constants.iter().flat_map(|c| &c.at).any(|&c| at >= c && at < c + 4)
            };
            let changed: Vec<usize> = (start..after.len()).filter(|&at| after[at] != before[at]).collect();
            assert!(!changed.is_empty() && changed.iter().all(|&at| allowed(at)), "{}", package.logical);
            for item in &package.constants {
                let new = recolor(rgb(&item.stock).unwrap(), target);
                if item.at.len() == 3 {
                    for (index, &at) in item.at.iter().enumerate() {
                        assert_eq!(read_int(&after, at).unwrap(), i32::from(new[index]));
                    }
                } else {
                    let packed = (i32::from(new[0]) << 16) | (i32::from(new[1]) << 8) | i32::from(new[2]);
                    assert_eq!(read_int(&after, item.at[0]).unwrap(), packed);
                }
            }
            // A changed client is refused.
            let mut other = file.clone();
            other[file.len() - 1] ^= 1;
            assert!(part(&other, package, target).is_err());
        }
    }
}
