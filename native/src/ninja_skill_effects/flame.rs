//! Burning Heart flames (a native addition). The palette recolors only some starting colors of
//! Burning Heart's seven effect packages (Burning Heart and Harmonious Burning Heart), so their flames
//! kept the game's orange: it comes from fade-out color curves and starting colors the palette leaves
//! alone, from material colors (the flame cores and the breath cylinder take no particle color at all)
//! and from a fire texture its material only half desaturates. And the palette's recolor brightens
//! dim red edges as much as the yellow cores, which blurs the flames' shape.
//!
//! `docs/ninja-skill-effects-flame/build-flame.cjs` reads those packages from the game and records
//! in `assets/ninja-skill-effects/flame.json`, against the module's base package: the edits each one
//! needs (child material instances with the color parameters, DesaturationValue 1 on the fire texture,
//! the emitters pointed at them; added the way the original module adds its own instances), and every
//! color value with the game's own value and how it follows the configured color. At launch each
//! package is built from the module's base package (`recolor`): the edits applied, then every color
//! recomputed (`hue_scale`) and the lookup bounds updated, as `tint` does.
//!
//! The configured hue replaces the game's orange everywhere. Every layer keeps the brightness the game
//! gives it (the luminance of what is drawn: particle color times its material's texture hue), so the
//! flames keep the game's bright cores and darker edges, which is what shows their shape; pale layers
//! stay pale. Streaks and trails are a little brighter and glows softer than the game's, so the shape
//! stands out (`Gains`). Fade-out curves and colors that multiply a recolored color become neutral
//! with the same brightness effect; colors that a material uses as a brightness or shape control keep
//! the game's values. Sizes, timing, alpha and textures stay the game's. `docs/.../parity.json`
//! records the JavaScript result for a few colors; the tests check this code gives the same bytes.
//!
//! The same file records layers of other packages that the palette's tint gets wrong (`layers`, also
//! native additions), written over that tint:
//! - Quick Attack's smoke: layers whose materials read the particle color as a control, not as a
//!   color. The "Light" ink cloud of its cast trail and of its hits (Hit Effect's color) opens holes
//!   with the particle green as it fades; the smoke trail of one dash takes its brightness from the
//!   particle red, which the game keeps slightly negative (a dark trail); the hit ash breaks up as the
//!   particle blue falls. The tint kept the ink and the ash whole for their whole life, turned the dark
//!   trail bright and colored their material colors several times brighter than the game's: with
//!   white, a blinding wall. These layers get the game's particle colors back, and their material
//!   colors the configured hue at half the game's luminance (`Gains::smoke`).
//! - Inner Harmony's cast fire: its material multiplies the particle color by a strong orange, which
//!   the game cancels with a deep blue particle color. The tint made that particle color white, so the
//!   fire showed the orange (yellow at its brightest) at about two hundred times the game's
//!   brightness. Its start color gets the configured hue divided by the material's hue, with the
//!   compensation that takes (`Color::Hue::compensation`), at about the game's luminance.
//! - The streak burst of Quick Attack's and Boomerang Shuriken's hits: the particle red blends its two
//!   material colors, and the tint pushes it past the point where the blend's light reaches zero for
//!   light colors and reds, so the streaks drew solid black (negative light) for their whole life.
//!   When the tinted values do that (`Dark`), the streaks get the game's particle colors with no light
//!   of their own and at most half opacity: see-through black streaks that fade like the game's.
//!   Colors that keep the blend lit keep the palette's streaks.
use super::{colors, pkgio, sha256};
use anyhow::{ensure, Context, Result};
use serde::Deserialize;
use std::sync::OnceLock;

const LUMA: [f64; 3] = [0.2126, 0.7152, 0.0722];

#[derive(Debug, Deserialize)]
struct Flame {
    skill: String,
    /// sha256 of the module's base package the packages are recorded against (tests).
    #[cfg_attr(not(test), allow(dead_code))]
    base: String,
    gains: Gains,
    /// How much a channel the texture dims may be raised to reach the configured hue.
    compensation: f64,
    /// The largest luminance correction a saturated color gets.
    #[serde(rename = "saturationCap")]
    saturation_cap: f64,
    packages: Vec<Package>,
    layers: Vec<Layers>,
}

/// Brightness by layer role: body (flames, cores), edge (streaks, trails, sparks), halo (glows,
/// smoke, dust) and Quick Attack's smoke layers.
#[derive(Debug, Deserialize)]
struct Gains {
    body: f64,
    edge: f64,
    halo: f64,
    smoke: f64,
}

/// Values written over the palette's tint of one package.
#[derive(Debug, Deserialize)]
struct Layers {
    logical: String,
    /// sha256 of the package as stored in the module's base package.
    asset: String,
    /// Length of its image (`pkgio::image`).
    size: usize,
    /// What the entry corrects: "smoke", "fire" and/or "streak" (tests).
    #[cfg_attr(not(test), allow(dead_code))]
    fixes: Vec<String>,
    colors: Vec<Color>,
    /// Lookup tables `[offset, count]` whose min/max bounds follow the edited values.
    tables: Vec<(usize, usize)>,
    /// Values written only when the tint turns a streak black.
    #[serde(default)]
    dark: Option<Dark>,
}

/// A streak whose color blends `lerp[0]` into `lerp[1]` (LinearColor parameters: RGB times A) by a
/// factor, the product of one value from each `alpha` group (R channels the tint wrote; all
/// non-negative): when the blend's luminance falls below zero for some factor, the streak draws
/// negative light, and `colors` (with `tables`) are written.
#[derive(Debug, Deserialize)]
struct Dark {
    lerp: (usize, usize),
    alpha: Vec<Vec<usize>>,
    colors: Vec<Color>,
    tables: Vec<(usize, usize)>,
}

#[derive(Debug, Deserialize)]
struct Package {
    logical: String,
    /// sha256 of the package as stored in the module's base package.
    asset: String,
    /// Length of its image (`pkgio::image`).
    size: usize,
    /// `[offset, hex bytes]` written over the image.
    patches: Vec<(usize, String)>,
    /// Hex bytes appended to the image: moved objects and the new material instances.
    tail: String,
    colors: Vec<Color>,
    /// Lookup tables `[offset, count]` whose min/max bounds follow the edited values.
    tables: Vec<(usize, usize)>,
    /// sha256 of the edited image with the game's colors (tests).
    #[cfg_attr(not(test), allow(dead_code))]
    image: String,
}

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Role {
    Body,
    Edge,
    Halo,
    Smoke,
}

impl Gains {
    fn of(&self, role: Role) -> f64 {
        match role {
            Role::Body => self.body,
            Role::Edge => self.edge,
            Role::Halo => self.halo,
            Role::Smoke => self.smoke,
        }
    }
}

/// One set of RGB triples (`[offset, r, g, b]`, the game's values) that change together.
#[derive(Debug, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
enum Color {
    /// Takes the configured hue. `hue` is the material's texture hue (max 1), `saturation` the
    /// game's saturation of the layer; `compensation`, when given, replaces `Flame::compensation`
    /// (a material whose color the game itself cancels with a strongly tinted particle color).
    Hue {
        role: Role,
        hue: [f64; 3],
        saturation: f64,
        #[serde(default)]
        compensation: Option<f64>,
        values: Vec<(usize, f64, f64, f64)>,
    },
    /// Becomes neutral; `weights` give the luminance it had on the layer's recolored color.
    Gray { weights: [f64; 3], values: Vec<(usize, f64, f64, f64)> },
    /// Fixed values: the game's, or values recorded for the layer (a neutral scale, a streak with no
    /// light of its own).
    Keep { values: Vec<(usize, f64, f64, f64)> },
}

fn data() -> &'static Flame {
    static DATA: OnceLock<Flame> = OnceLock::new();
    DATA.get_or_init(|| {
        serde_json::from_str(include_str!("../../assets/ninja-skill-effects/flame.json")).expect("flame.json")
    })
}

fn unhex(text: &str) -> Result<Vec<u8>> {
    ensure!(text.len() % 2 == 0 && text.is_ascii(), "Bad hex in flame.json");
    (0..text.len())
        .step_by(2)
        .map(|at| u8::from_str_radix(&text[at..at + 2], 16).context("Bad hex in flame.json"))
        .collect()
}

fn write(image: &mut [u8], at: usize, value: f64) -> Result<()> {
    image
        .get_mut(at..at + 4)
        .context("Flame offset outside the package")?
        .copy_from_slice(&(value as f32).to_le_bytes());
    Ok(())
}

/// For a `Hue` set: the per-channel factors and the luminance weights, so that a value `c` becomes
/// `unit * (weights . c)`. What is drawn (`c` times the texture hue) then has the configured hue (as
/// far as `compensation` lets a dim texture channel be raised), the game's saturation scaled by the
/// configured color's, and the game's luminance times the role gain and the configured color's peak
/// channel (its brightness).
fn hue_scale(
    flame: &Flame,
    role: Role,
    hue: [f64; 3],
    saturation: f64,
    compensation: Option<f64>,
    target: [f64; 3],
) -> ([f64; 3], [f64; 3]) {
    let peak = colors::max3(target);
    if !(peak > 0.0) {
        return ([0.0; 3], [0.0; 3]);
    }
    let compensation = compensation.unwrap_or(flame.compensation);
    let unit = target.map(|v| 1.0 - saturation * (1.0 - v / peak));
    let comp: [f64; 3] = std::array::from_fn(|k| unit[k] / colors::js_max(hue[k], 1.0 / compensation));
    let fin: [f64; 3] = std::array::from_fn(|k| comp[k] * hue[k]);
    let top = colors::max3(fin);
    let shown = fin.map(|v| v / top);
    let uc = comp.map(|v| v / top);
    let y = LUMA[0] * shown[0] + LUMA[1] * shown[1] + LUMA[2] * shown[2];
    let scale = colors::js_min(1.0 / y, flame.saturation_cap) * flame.gains.of(role) * peak;
    (uc.map(|v| v * scale), std::array::from_fn(|k| LUMA[k] * hue[k]))
}

/// The module's base package of `package` with the recorded edits and the game's color values.
fn edited(package: &Package, asset: &[u8]) -> Result<Vec<u8>> {
    ensure!(sha256(asset) == package.asset, "the module's package is not the one the flames were built from");
    let mut image = pkgio::image(asset)?;
    ensure!(image.len() == package.size, "unexpected package image");
    for (at, hex) in &package.patches {
        let bytes = unhex(hex)?;
        image
            .get_mut(*at..at + bytes.len())
            .context("Flame patch outside the package")?
            .copy_from_slice(&bytes);
    }
    image.extend(unhex(&package.tail)?);
    Ok(image)
}

/// Writes `colors` for the configured color `hex`, then the bounds of `tables`.
fn write_colors(flame: &Flame, colors: &[Color], tables: &[(usize, usize)], image: &mut [u8], hex: &str) -> Result<()> {
    let target = colors::linear(hex);
    for color in colors {
        match color {
            Color::Keep { values } => {
                for &(at, r, g, b) in values {
                    for (channel, value) in [r, g, b].into_iter().enumerate() {
                        write(image, at + 4 * channel, value)?;
                    }
                }
            }
            Color::Hue { values, .. } | Color::Gray { values, .. } => {
                let (unit, weights) = match *color {
                    Color::Hue { role, hue, saturation, compensation, .. } => {
                        hue_scale(flame, role, hue, saturation, compensation, target)
                    }
                    Color::Gray { weights, .. } => ([1.0; 3], weights),
                    Color::Keep { .. } => unreachable!(),
                };
                for &(at, r, g, b) in values {
                    let y = weights[0] * r + weights[1] * g + weights[2] * b;
                    for (channel, factor) in unit.into_iter().enumerate() {
                        write(image, at + 4 * channel, factor * y)?;
                    }
                }
            }
        }
    }
    for &(at, count) in tables {
        let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
        for j in 2..count {
            let word = image.get(at + 4 * j..at + 4 * j + 4).context("Flame table outside the package")?;
            let v = f64::from(f32::from_le_bytes(word.try_into().unwrap()));
            lo = colors::js_min(lo, v);
            hi = colors::js_max(hi, v);
        }
        write(image, at, lo)?;
        write(image, at + 4, hi)?;
    }
    Ok(())
}

fn apply(flame: &Flame, package: &Package, asset: &[u8], hex: &str) -> Result<Vec<u8>> {
    let mut image = edited(package, asset)?;
    write_colors(flame, &package.colors, &package.tables, &mut image, hex)?;
    pkgio::repack(asset, &image)
}

fn read(image: &[u8], at: usize) -> Result<f64> {
    let word = image.get(at..at + 4).context("Flame offset outside the package")?;
    Ok(f64::from(f32::from_le_bytes(word.try_into().unwrap())))
}

/// Whether `image` (the palette's tint) makes the streak draw negative light: the blend's luminance
/// is linear in its factor, so its lowest value is at the smallest or the largest factor.
fn is_dark(dark: &Dark, image: &[u8]) -> Result<bool> {
    let luminance = |at: usize| -> Result<f64> {
        let alpha = read(image, at + 12)?;
        let mut sum = 0.0;
        for (k, weight) in LUMA.into_iter().enumerate() {
            sum += weight * read(image, at + 4 * k)? * alpha;
        }
        Ok(sum)
    };
    let (from, to) = (luminance(dark.lerp.0)?, luminance(dark.lerp.1)?);
    let (mut lo, mut hi) = (1.0, 1.0);
    for group in &dark.alpha {
        let (mut min, mut max) = (f64::INFINITY, f64::NEG_INFINITY);
        for &at in group {
            let value = read(image, at)?;
            min = colors::js_min(min, value);
            max = colors::js_max(max, value);
        }
        lo *= min;
        hi *= max;
    }
    Ok(from + (to - from) * lo < 0.0 || from + (to - from) * hi < 0.0)
}

/// For the packages with layers the palette's tint gets wrong (None for others): writes their values
/// over `image`, the palette's tint of `asset` (`colors::tint_image`), for the color `hex` the package
/// was tinted with. An error means the module's package is not the expected one; `image` may then be
/// partly written, and the caller tints it again.
pub fn layers(logical: &str, asset: &[u8], image: &mut [u8], hex: &str) -> Option<Result<()>> {
    let flame = data();
    let layers = flame.layers.iter().find(|layers| layers.logical == logical)?;
    Some((|| {
        ensure!(sha256(asset) == layers.asset, "the module's package is not the one the layers were built from");
        ensure!(image.len() == layers.size, "unexpected package image");
        let dark = match &layers.dark {
            Some(dark) if is_dark(dark, image)? => Some(dark),
            _ => None,
        };
        write_colors(flame, &layers.colors, &layers.tables, image, hex)?;
        if let Some(dark) = dark {
            write_colors(flame, &dark.colors, &dark.tables, image, hex)?;
        }
        Ok(())
    })())
}

/// `logical`'s package recolored for `hex`, when it is one of `skill`'s flame packages (None
/// otherwise). An error means the module's package is not the expected one: the caller then uses the
/// palette colors.
pub fn recolor(logical: &str, skill: &str, asset: &[u8], hex: &str) -> Option<Result<Vec<u8>>> {
    let flame = data();
    if skill != flame.skill {
        return None;
    }
    let package = flame.packages.iter().find(|package| package.logical == logical)?;
    Some(apply(flame, package, asset, hex))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;
    use std::{collections::HashSet, fs};

    fn docs() -> Option<std::path::PathBuf> {
        crate::test_env::docs_dir()
    }
    fn skill() -> &'static str {
        &data().skill
    }
    fn base() -> Option<&'static [u8]> {
        static BASE: OnceLock<Option<Vec<u8>>> = OnceLock::new();
        BASE.get_or_init(|| Some(fs::read(docs()?.join("ninja-skill-effects-reference-17.0.0/data/NinjaSkillColors.gpk")).unwrap())).as_deref()
    }
    fn routes() -> Option<Value> {
        Some(serde_json::from_slice(&fs::read(docs()?.join("ninja-skill-effects-reference-17.0.0/data/routes.json")).unwrap()).unwrap())
    }
    fn palette() -> Option<colors::Palette> {
        Some(serde_json::from_slice(&fs::read(docs()?.join("ninja-skill-effects-reference-17.0.0/data/palette.json")).unwrap()).unwrap())
    }
    fn asset(logical: &str) -> Option<&'static [u8]> {
        let routes = routes()?;
        let row = routes["effects"].as_array().unwrap().iter().find(|row| row["logical"] == logical).unwrap();
        let (offset, size) = (row["offset"].as_u64().unwrap() as usize, row["size"].as_u64().unwrap() as usize);
        Some(&base()?[offset..offset + size])
    }
    /// The recorded packages are exactly the ones only Burning Heart owns, against this base package.
    #[test]
    fn the_packages_are_burning_hearts() {
        let Some(palette) = palette() else { return; };
        let Some(base) = base() else { return; };
        assert_eq!(data().base, palette.sha256);
        assert_eq!(sha256(base), palette.sha256);
        let owned: HashSet<&str> = palette
            .entries
            .iter()
            .filter(|(_, entry)| entry.skills == [data().skill.as_str()])
            .map(|(logical, _)| logical.as_str())
            .collect();
        let recorded: HashSet<&str> = data().packages.iter().map(|package| package.logical.as_str()).collect();
        assert_eq!(recorded, owned);
        assert_eq!(recorded.len(), 7);
        for package in &data().packages {
            assert_eq!(sha256(asset(&package.logical).unwrap()), package.asset, "{}", package.logical);
        }
    }

    /// Applying the edits to the module's package and writing the game's colors gives the image
    /// build-flame.cjs made and checked against the game's files.
    #[test]
    fn edits_give_the_recorded_image() {
        if base().is_none() { return; }
        for package in &data().packages {
            let mut image = edited(package, asset(&package.logical).unwrap()).unwrap();
            for color in &package.colors {
                let (Color::Hue { values, .. } | Color::Gray { values, .. } | Color::Keep { values }) = color;
                for &(at, r, g, b) in values {
                    for (channel, value) in [r, g, b].into_iter().enumerate() {
                        write(&mut image, at + 4 * channel, value).unwrap();
                    }
                }
            }
            // Lookup bounds from those values are the game's bounds (the recorded image has the game's).
            for &(at, count) in &package.tables {
                let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
                for j in 2..count {
                    let v = f64::from(f32::from_le_bytes(image[at + 4 * j..at + 4 * j + 4].try_into().unwrap()));
                    lo = colors::js_min(lo, v);
                    hi = colors::js_max(hi, v);
                }
                write(&mut image, at, lo).unwrap();
                write(&mut image, at + 4, hi).unwrap();
            }
            assert_eq!(sha256(&image), package.image, "{}", package.logical);
        }
    }

    /// The packages are byte for byte build-flame.cjs's for the recorded colors.
    #[test]
    fn colors_match_the_reference_math() {
        let Some(docs) = docs() else { return; };
        let parity: Value = serde_json::from_slice(&fs::read(docs.join("ninja-skill-effects-flame/parity.json")).unwrap()).unwrap();
        let mut checked = 0;
        for (logical, cases) in parity["packages"].as_object().unwrap() {
            for (hex, expected) in cases.as_object().unwrap() {
                let part = recolor(logical, skill(), asset(logical).unwrap(), hex).unwrap().unwrap();
                assert_eq!(part.len() as u64, expected["size"].as_u64().unwrap(), "{logical} {hex}");
                assert_eq!(sha256(&part), expected["sha256"], "{logical} {hex}");
                checked += 1;
            }
        }
        assert_eq!(checked, 7 * parity["colors"].as_array().unwrap().len());
    }

    /// Recolored layers take the configured hue with the game's brightness times the role gain;
    /// neutral colors and kept colors stay neutral or the game's.
    #[test]
    fn hue_follows_the_color_and_brightness_stays_the_games() {
        let flame = data();
        let lum = |c: [f64; 3]| LUMA[0] * c[0] + LUMA[1] * c[1] + LUMA[2] * c[2];
        for hex in ["#FF0000", "#0099FF", "#F5F8F8", "#4B671F"] {
            let target = colors::linear(hex);
            let peak = colors::max3(target);
            for package in &flame.packages {
                for color in &package.colors {
                    let Color::Hue { role, hue, saturation, compensation, values } = color else { continue };
                    let (unit, weights) = hue_scale(flame, *role, *hue, *saturation, *compensation, target);
                    let gain = flame.gains.of(*role);
                    for &(_, r, g, b) in values {
                        let stock = [r * hue[0], g * hue[1], b * hue[2]];
                        if lum(stock) <= 1e-6 {
                            continue;
                        }
                        let y = weights[0] * r + weights[1] * g + weights[2] * b;
                        let drawn: [f64; 3] = std::array::from_fn(|k| unit[k] * y * hue[k]);
                        let ratio = lum(drawn) / lum(stock);
                        assert!(ratio <= gain * peak * 1.000001, "{hex} {} brighter than the game", package.logical);
                        // Saturated targets on dim texture channels give up some luminance (capped).
                        assert!(ratio >= gain * peak / flame.saturation_cap.max(1.0) * 0.2, "{hex} {} too dark", package.logical);
                        // The drawn hue's dominant channel is the target's (within the compensation).
                        let top = colors::max3(drawn);
                        let tmax = colors::max3(target);
                        for k in 0..3 {
                            if target[k] == tmax && *saturation > 0.5 {
                                assert!(drawn[k] >= top * 0.5, "{hex} {} channel {k}", package.logical);
                            }
                        }
                    }
                }
            }
        }
        // Near-white makes every recolored layer near-neutral.
        let target = colors::linear("#F5F8F8");
        for package in &flame.packages {
            for color in &package.colors {
                let Color::Hue { role, hue, saturation, compensation, .. } = color else { continue };
                let (unit, _) = hue_scale(flame, *role, *hue, *saturation, *compensation, target);
                let drawn: [f64; 3] = std::array::from_fn(|k| unit[k] * hue[k]);
                let (hi, lo) = (colors::max3(drawn), colors::min3(drawn));
                assert!(lo / hi > 0.9, "{} not neutral: {drawn:?}", package.logical);
            }
        }
    }

    /// A different package in the module (a new module version) is refused, so the caller can fall
    /// back to the palette colors; other skills and packages are not handled here.
    #[test]
    fn other_packages_are_left_to_the_palette() {
        let Some(palette) = palette() else { return; };
        let logical = &data().packages[0].logical;
        let Some(sample) = asset(logical) else { return; };
        let mut damaged = sample.to_vec();
        let last = damaged.len() - 1;
        damaged[last] ^= 1;
        assert!(recolor(logical, skill(), &damaged, "#FF0000").unwrap().is_err());
        assert!(recolor(logical, "Skyfall", sample, "#FF0000").is_none());
        assert!(recolor("FX_Awaken_Assassin.PS.Assassin_Shot_04_ps", skill(), sample, "#FF0000").is_none());
        // Corrected layers: only their nine packages, and only the expected package.
        let mut image = colors::tint_image(sample, &palette.entries[logical.as_str()], "#FF0000").unwrap();
        assert!(layers(logical, sample, &mut image, "#FF0000").is_none());
        for entry in &data().layers {
            let logical = &entry.logical;
            let raw = asset(logical).unwrap();
            let mut damaged = raw.to_vec();
            let last = damaged.len() - 1;
            damaged[last] ^= 1;
            let mut image = colors::tint_image(raw, &palette.entries[logical.as_str()], "#FF0000").unwrap();
            assert!(layers(logical, &damaged, &mut image, "#FF0000").unwrap().is_err(), "{logical}");
        }
    }

    /// The packages with corrected layers, against this base package: Quick Attack's smoke (its cast
    /// trail, and its hits, which take Hit Effect's color), Inner Harmony's cast fire, and the streak
    /// burst of Quick Attack's and Boomerang Shuriken's hits (Hit Effect's color).
    #[test]
    fn layer_packages_are_the_ones_the_tint_gets_wrong() {
        let Some(palette) = palette() else { return; };
        let mut names: Vec<(&str, Vec<&str>)> = data()
            .layers
            .iter()
            .map(|entry| (entry.logical.rsplit('.').next().unwrap(), entry.fixes.iter().map(String::as_str).collect()))
            .collect();
        names.sort_unstable();
        assert_eq!(
            names,
            [
                ("Assassin_Gidong_011_ps", vec!["smoke"]),
                ("Assassin_Gidong_020_ps", vec!["smoke"]),
                ("Assassin_Gidong_021_ps", vec!["smoke"]),
                ("Assassin_powerUp_01_ps", vec!["fire"]),
                ("Hit_Light_001_ps", vec!["smoke", "streak"]),
                ("Hit_Light_002_ps", vec!["smoke", "streak"]),
                ("Hit_Normal_004_PS", vec!["streak"]),
                ("Hit_nomal_001_ps", vec!["smoke", "streak"]),
                ("Hit_normal_003_PS", vec!["streak"]),
            ]
        );
        for entry in &data().layers {
            let skills = &palette.entries[entry.logical.as_str()].skills;
            assert_ne!(skills, &[skill()], "{}: Burning Heart's own packages are recolor's", entry.logical);
            for fix in &entry.fixes {
                let owner = match fix.as_str() {
                    "smoke" => "Quick Attack",
                    "fire" => "Inner Harmony",
                    "streak" => "Hit Effect",
                    other => panic!("{other}"),
                };
                assert!(skills.iter().any(|name| name == owner), "{} {fix}", entry.logical);
            }
            assert_eq!(entry.dark.is_some(), entry.fixes.iter().any(|fix| fix == "streak"), "{}", entry.logical);
            let raw = asset(&entry.logical).unwrap();
            assert_eq!(sha256(raw), entry.asset, "{}", entry.logical);
            assert_eq!(pkgio::image(raw).unwrap().len(), entry.size, "{}", entry.logical);
        }
    }

    /// The palette's tint plus `layers` is byte for byte build-flame.cjs's, for its colors and the
    /// colors the original's recorded selections give these packages.
    #[test]
    fn layers_match_the_reference_math() {
        let Some(docs) = docs() else { return; };
        let Some(palette) = palette() else { return; };
        let parity: Value = serde_json::from_slice(&fs::read(docs.join("ninja-skill-effects-flame/parity.json")).unwrap()).unwrap();
        let colors_count = parity["colors"].as_array().unwrap().len();
        let packages = parity["layers"].as_object().unwrap();
        assert_eq!(packages.len(), data().layers.len());
        let mut dark = 0;
        for (logical, cases) in packages {
            let cases = cases.as_object().unwrap();
            assert!(cases.len() > colors_count, "{logical}: the 17.0.0 selections' colors too");
            let entry = data().layers.iter().find(|entry| entry.logical == *logical).unwrap();
            for (hex, expected) in cases {
                let asset = asset(logical).unwrap();
                let mut image = colors::tint_image(asset, &palette.entries[logical.as_str()], hex).unwrap();
                dark += usize::from(entry.dark.as_ref().is_some_and(|set| is_dark(set, &image).unwrap()));
                layers(logical, asset, &mut image, hex).unwrap().unwrap();
                let part = pkgio::repack(asset, &image).unwrap();
                assert_eq!(part.len() as u64, expected["size"].as_u64().unwrap(), "{logical} {hex}");
                assert_eq!(sha256(&part), expected["sha256"], "{logical} {hex}");
            }
        }
        // Both kinds of streak colors are covered: #F5F8F8 and #FF0000 turn the five streaks black.
        assert_eq!(dark, 2 * 5);
    }

    /// The smoke layers' particle colors are the game's again (the palette's tint had changed them),
    /// and their material colors are the configured hue at half the game's luminance as drawn (after
    /// the texture's hue): for white, well under the palette's.
    #[test]
    fn smoke_is_the_games_and_dimmer() {
        let Some(palette) = palette() else { return; };
        let flame = data();
        let lum = |c: [f64; 3]| LUMA[0] * c[0] + LUMA[1] * c[1] + LUMA[2] * c[2];
        let read3 = |image: &[u8], at: usize| -> [f64; 3] { std::array::from_fn(|k| read(image, at + 4 * k).unwrap()) };
        let smoke: Vec<&Layers> = flame.layers.iter().filter(|entry| entry.fixes.iter().any(|fix| fix == "smoke")).collect();
        assert_eq!(smoke.len(), 6);
        for smoke_data in smoke {
            let Color::Keep { values } = &smoke_data.colors[0] else { panic!("keep first") };
            for hex in ["#F5F8F8", "#FF0000", "#0099FF", "#4B671F"] {
                let asset = asset(&smoke_data.logical).unwrap();
                let tinted = colors::tint_image(asset, &palette.entries[smoke_data.logical.as_str()], hex).unwrap();
                let mut image = tinted.clone();
                layers(&smoke_data.logical, asset, &mut image, hex).unwrap().unwrap();
                let mut changed = 0;
                for &(at, r, g, b) in values {
                    let game = [r, g, b].map(|v| f64::from(v as f32));
                    assert_eq!(read3(&image, at), game, "{}", smoke_data.logical);
                    changed += usize::from(read3(&tinted, at) != game);
                }
                assert!(changed * 2 > values.len(), "{} {hex}: the palette's tint changed few of them", smoke_data.logical);
                let peak = colors::max3(colors::linear(hex));
                let mut hues = 0;
                for color in &smoke_data.colors {
                    let Color::Hue { role: Role::Smoke, hue, values, .. } = color else { continue };
                    let shown = |c: [f64; 3]| lum([c[0] * hue[0], c[1] * hue[1], c[2] * hue[2]]);
                    for &(at, r, g, b) in values {
                        let game = shown([r, g, b]);
                        let now = shown(read3(&image, at));
                        assert!(now <= flame.gains.smoke * peak * game * 1.000_01, "{} {hex} brighter than half the game's", smoke_data.logical);
                        if hex == "#F5F8F8" {
                            assert!(now < shown(read3(&tinted, at)) / 3.0, "{} white not well under the palette's", smoke_data.logical);
                        }
                        hues += 1;
                    }
                }
                assert!(hues >= 1, "{}", smoke_data.logical);
            }
            // Near-white: half the game's luminance times white's brightness.
            let target = colors::linear("#F5F8F8");
            for color in &smoke_data.colors {
                let Color::Hue { role, hue, saturation, compensation, values } = color else { continue };
                let (unit, weights) = hue_scale(flame, *role, *hue, *saturation, *compensation, target);
                let shown = |c: [f64; 3]| lum([c[0] * hue[0], c[1] * hue[1], c[2] * hue[2]]);
                for &(_, r, g, b) in values {
                    let y = weights[0] * r + weights[1] * g + weights[2] * b;
                    let ratio = shown(unit.map(|factor| factor * y)) / shown([r, g, b]);
                    assert!((ratio - 0.5 * colors::max3(target)).abs() < 1e-6, "{ratio}");
                }
            }
        }
    }

    /// Inner Harmony's cast fire: its start color times the material's hue (the constant scale now
    /// 1/1/1, the fade-out the game's gray curve) has the configured hue, at the game's saturation, and
    /// the game's luminance times the color's brightness (less for saturated colors, as for the flames).
    #[test]
    fn fire_takes_the_color_at_the_games_brightness() {
        let Some(palette) = palette() else { return; };
        let flame = data();
        let lum = |c: [f64; 3]| LUMA[0] * c[0] + LUMA[1] * c[1] + LUMA[2] * c[2];
        let read3 = |image: &[u8], at: usize| -> [f64; 3] { std::array::from_fn(|k| read(image, at + 4 * k).unwrap()) };
        let fire = flame.layers.iter().find(|entry| entry.fixes == ["fire"]).unwrap();
        assert!(fire.dark.is_none());
        let [Color::Keep { values: keep }, Color::Hue { role: Role::Body, hue, saturation, compensation: Some(compensation), values }] =
            &fire.colors[..]
        else {
            panic!("the kept scale and fade-out, then the start color's hue")
        };
        // No channel of the material's hue is clamped. What the particles use at run time (the lookup
        // tables) is a neutral scale and a gray fade-out (the curve's keys lock their axes to red).
        assert!(*compensation > 1.0 / colors::min3(*hue));
        let in_table = |at: usize| fire.tables.iter().any(|&(table, count)| at >= table + 8 && at < table + 4 * count);
        let runtime: Vec<[f64; 3]> = keep.iter().filter(|value| in_table(value.0)).map(|&(_, r, g, b)| [r, g, b]).collect();
        assert!(runtime.contains(&[1.0; 3]) && runtime.len() > 10);
        for [r, g, b] in runtime {
            assert!(r == g && g == b && r >= 0.0, "{r} {g} {b}");
        }
        let asset = asset(&fire.logical).unwrap();
        for hex in ["#F5F8F8", "#FFFFFF", "#FF0000", "#0099FF", "#4B671F", "#6E06E4"] {
            let target = colors::linear(hex);
            let peak = colors::max3(target);
            let unit = target.map(|v| 1.0 - saturation * (1.0 - v / peak));
            let unit_top = colors::max3(unit);
            let mut image = colors::tint_image(asset, &palette.entries[fire.logical.as_str()], hex).unwrap();
            layers(&fire.logical, asset, &mut image, hex).unwrap().unwrap();
            for &(at, r, g, b) in keep {
                assert_eq!(read3(&image, at), [r, g, b].map(|v| f64::from(v as f32)), "{hex}");
            }
            for &(at, r, g, b) in values {
                let game = lum([r * hue[0], g * hue[1], b * hue[2]]);
                let start = read3(&image, at);
                let now: [f64; 3] = std::array::from_fn(|k| start[k] * hue[k]);
                let ratio = lum(now) / game;
                assert!(ratio <= flame.gains.body * peak * 1.000_01, "{hex}: {ratio} brighter than the game's");
                assert!(ratio >= flame.gains.body * peak * 0.5, "{hex}: {ratio} too dark");
                let top = colors::max3(now);
                for k in 0..3 {
                    assert!((now[k] / top - unit[k] / unit_top).abs() < 1e-4, "{hex}: {now:?} is not {unit:?}");
                }
            }
        }
    }

    /// The hit streaks: the palette's tint turns them black (negative light) for light colors and
    /// reds; those get see-through black streaks with the game's fade (no light of their own, at most
    /// half opacity, a blend the light never goes negative in), and other colors keep the palette's.
    #[test]
    fn streaks_are_see_through_only_where_the_tint_turns_them_black() {
        let Some(palette) = palette() else { return; };
        let streaks: Vec<&Layers> = data().layers.iter().filter(|entry| entry.dark.is_some()).collect();
        assert_eq!(streaks.len(), 5);
        for entry in streaks {
            let dark = entry.dark.as_ref().unwrap();
            let [Color::Keep { values: keep }] = &dark.colors[..] else { panic!("one kept set") };
            assert_eq!(dark.alpha.len(), 2);
            let asset = asset(&entry.logical).unwrap();
            for (hex, black) in [
                ("#F5F8F8", true),
                ("#FFFFFF", true),
                ("#FF0000", true),
                ("#0099FF", false),
                ("#4B671F", false),
                ("#000000", false),
                ("#00FF00", false),
            ] {
                let tinted = colors::tint_image(asset, &palette.entries[entry.logical.as_str()], hex).unwrap();
                assert_eq!(is_dark(dark, &tinted).unwrap(), black, "{} {hex}", entry.logical);
                let mut image = tinted.clone();
                layers(&entry.logical, asset, &mut image, hex).unwrap().unwrap();
                for &(at, r, g, b) in keep {
                    let now: [f64; 3] = std::array::from_fn(|k| read(&image, at + 4 * k).unwrap());
                    let expected = if black {
                        [r, g, b].map(|v| f64::from(v as f32))
                    } else {
                        std::array::from_fn(|k| read(&tinted, at + 4 * k).unwrap())
                    };
                    assert_eq!(now, expected, "{} {hex}", entry.logical);
                }
                if black {
                    assert!(!is_dark(dark, &image).unwrap(), "{} {hex}", entry.logical);
                    // Every start color times every scale: no light (green), at most half opacity (blue).
                    for &start in &dark.alpha[0] {
                        for &scale in &dark.alpha[1] {
                            let green = read(&image, start + 4).unwrap() * read(&image, scale + 4).unwrap();
                            let opacity = read(&image, start + 8).unwrap() * read(&image, scale + 8).unwrap();
                            assert_eq!(green, 0.0, "{} {hex}", entry.logical);
                            assert!((0.0..=0.5 + 1e-6).contains(&opacity), "{} {hex}: opacity {opacity}", entry.logical);
                        }
                    }
                }
            }
        }
    }
}
