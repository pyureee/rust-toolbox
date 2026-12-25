//! Skill colors from `config.json`: a port of cute-ninja 17.0.0's `lib/colors.js` (pinned in
//! `docs/ninja-skill-effects-reference-17.0.0`), byte-for-byte the same selected package, except for the
//! Inner Harmony screen border. The original recolors the border values an older preset left in the
//! package; those made the glow about twice as bright as the game's and turned the sharp, flame-like
//! frame into a soft colored blur. `border` starts from the game's own values and changes only the hue
//! (reference: `docs/ninja-skill-effects-parity-17.0.0/border-stock.cjs`). Burning Heart's seven flame
//! packages come from `flame` instead of `tint` (a native addition: the palette left most of their
//! flame colors orange), and `flame::layers` corrects layers of other packages after the tint:
//! Quick Attack's smoke (the tint kept its ink cloud and hit ash from breaking up, lit its dark smoke
//! trail and made them several times the game's brightness), Inner Harmony's cast fire (orange and
//! yellow at about two hundred times the game's brightness) and the streaks of Quick Attack's and
//! Boomerang Shuriken's hits (solid black with light colors and reds).
use super::{pkgio, Checked, Effect, Spec};
use toolbox_gpk::sha256;
use anyhow::{bail, ensure, Context, Result};
use indexmap::IndexMap;
use serde::Deserialize;
use serde_json::{value::RawValue, Value};
use std::collections::HashSet;

#[derive(Clone, Debug, Deserialize)]
pub struct Entry {
    pub skills: Vec<String>,
    /// Image offsets of RGB triples to recolor.
    pub vectors: Vec<usize>,
    /// Lookup tables `[offset, count]` whose min/max bounds follow the edited values.
    pub tables: Vec<(usize, usize)>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct Extra {
    pub package: Checked,
    pub effects: Vec<Effect>,
}

/// `data/palette.json`.
#[derive(Clone, Debug, Deserialize)]
pub struct Palette {
    pub sha256: String,
    pub entries: IndexMap<String, Entry>,
    pub extra: Extra,
    /// Image offsets of the seven Inner Harmony border colors in the screen package.
    pub screen: Vec<usize>,
}

impl Palette {
    pub fn skills(&self) -> HashSet<&str> {
        self.entries
            .values()
            .flat_map(|entry| entry.skills.iter().map(String::as_str))
            .collect()
    }
}

pub const INNER_HARMONY: &str = "Inner Harmony";
const HIT_EFFECT: &str = "Hit Effect";

/// `Math.pow(i / 255, 2.2)` as the original's JavaScript engine computes it, bit for bit (the
/// platform `powf` differs in the last bit for 30 of these, which can change a stored float).
/// `docs/ninja-skill-effects-parity-17.0.0/parity.json` records the same values.
#[rustfmt::skip]
const LINEAR: [u64; 256] = [
    0x0000000000000000, 0x3ed54b71665fd808, 0x3ef8761046218a54, 0x3f0dd7e8fa315a0d,
    0x3f1c1938dcfab696, 0x3f26f42f832248a6, 0x3f3123f9df4c5aaa, 0x3f380f8645a4145e,
    0x3f40236bd45ecf27, 0x3f44e97737ce0d27, 0x3f4a5df6f84d3c18, 0x3f504251cb9be4bf,
    0x3f53b075fc9ea7ef, 0x3f577b008c60c7e7, 0x3f5ba36f87788733, 0x3f6015950d996310,
    0x3f6289c1ba29e4c4, 0x3f652ede8bceba94, 0x3f68058469b058fa, 0x3f6b0e453058edfc,
    0x3f6e49ac62759428, 0x3f70dc1fe000cb2e, 0x3f72ad3fe45204f8, 0x3f749874167a2da2,
    0x3f769df818c73648, 0x3f78be058322d633, 0x3f7af8d409a8ed78, 0x3f7d4e999efb2138,
    0x3f7fbf8a92ef02d4, 0x3f8125ecd70c3a38, 0x3f8279dc254e02b1, 0x3f83dbab3551b0ec,
    0x3f854b71665fd80b, 0x3f86c9457f3d0c1d, 0x3f88553db6a49588, 0x3f89ef6fbb0cfeb6,
    0x3f8b97f0b9caa097, 0x3f8d4ed565a19711, 0x3f8f1431fcd63949, 0x3f90740d2764a0ae,
    0x3f916550e0959444, 0x3f925dedaa686ae7, 0x3f935decd5194422, 0x3f94655782ce6f47,
    0x3f957436a98d7b8f, 0x3f968a93150ff02a, 0x3f97a875687a7114, 0x3f98cde61ff8cb14,
    0x3f99faed92411f16, 0x3f9b2f93f2002c06, 0x3f9c6be14f30830c, 0x3f9dafdd985e45d3,
    0x3f9efb909bd8e67b, 0x3fa02781046a1f10, 0x3fa0d51cb83d1799, 0x3fa1869f2376f6c6,
    0x3fa23c0bf220f668, 0x3fa2f566c2b0afe3, 0x3fa3b2b326770f86, 0x3fa473f4a209de04,
    0x3fa5392eada83a11, 0x3fa60264b59a554a, 0x3fa6cf9a1a8cc07d, 0x3fa7a0d231e78def,
    0x3fa8761046218a58, 0x3fa94f57970fc8ca, 0x3faa2cab5a31b8f0, 0x3fab0e0ebaf9fb2a,
    0x3fabf384db142255, 0x3facdd10d2a78f80, 0x3fadcab5b09790d4, 0x3faebc767ac0ea0a,
    0x3fafb2562e34ea54, 0x3fb0562bdfb91872, 0x3fb0d53f0d4d9fad, 0x3fb1566611d57b8b,
    0x3fb1d9a25b538e71, 0x3fb25ef553e87e14, 0x3fb2e66061ea20ed, 0x3fb36fe4e7fa129e,
    0x3fb3fb84451b79f4, 0x3fb4893fd4c80a38, 0x3fb51918ef044946, 0x3fb5ab10e87322ff,
    0x3fb63f291268d28c, 0x3fb6d562bafd28f2, 0x3fb76dbf2d1d3874, 0x3fb8083fb09c6ba7,
    0x3fb8a4e58a450eaf, 0x3fb943b1fbe850e4, 0x3fb9e4a6446dc49c, 0x3fba87c39fe262ab,
    0x3fbb2d0b478716e9, 0x3fbbd47e71deda81, 0x3fbc7e1e52bc60e2, 0x3fbd29ec1b4f5bb2,
    0x3fbdd7e8fa315a12, 0x3fbe88161b724718, 0x3fbf3a74a8a48b68, 0x3fbfef05c8e8d57a,
    0x3fc052e5507cc60e, 0x3fc0af62299af72b, 0x3fc10cf9ffd671ef, 0x3fc16bad6213c08f,
    0x3fc1cb7cde19a0d2, 0x3fc22c690095fdca, 0x3fc28e725522c76e, 0x3fc2f199664aa938,
    0x3fc355debd8da113, 0x3fc3bb42e3657795, 0x3fc421c65f4a1ab8, 0x3fc48969b7b5dbfa,
    0x3fc4f22d7229930a, 0x3fc55c121330a5bd, 0x3fc5c7181e64f662, 0x3fc633401672b92a,
    0x3fc6a08a7d1c31a1, 0x3fc70ef7d33d58d9, 0x3fc77e8898cf6d22, 0x3fc7ef3d4cec6bfd,
    0x3fc861166dd27714, 0x3fc8d41478e724be, 0x3fc94837eababcd3, 0x3fc9bd813f0b6252,
    0x3fca33f0f0c82a9e, 0x3fcaab877a1422a7, 0x3fcb2445544942c2, 0x3fcb9e2af7fb5191,
    0x3fcc1938dcfab69b, 0x3fcc956f7a573cf6, 0x3fcd12cf4662c68e, 0x3fcd9158b6b3f076,
    0x3fce110c4028a8b2, 0x3fce91ea56e8b5db, 0x3fcf13f36e683134, 0x3fcf9727f969f345,
    0x3fd00dc43500f9d1, 0x3fd0508a98cbce0b, 0x3fd093e7607407cf, 0x3fd0d7dac40432bb,
    0x3fd11c64fb33ec59, 0x3fd161863d68f632, 0x3fd1a73ec1b8428f, 0x3fd1ed8ebee6fbcb,
    0x3fd234766b6b867e, 0x3fd27bf5fd6e7ea4, 0x3fd2c40daacbafd8, 0x3fd30cbda91308bf,
    0x3fd356062d8989df, 0x3fd39fe76d2a2fcf, 0x3fd3ea619ca6d91e, 0x3fd43574f06927ce,
    0x3fd481219c935eaf, 0x3fd4cd67d5013a94, 0x3fd51a47cd48c798, 0x3fd567c1b8bb3272,
    0x3fd5b5d5ca65960a, 0x3fd604843511c544, 0x3fd653cd2b47114f, 0x3fd6a3b0df4b0c51,
    0x3fd6f42f832248aa, 0x3fd74549489114de, 0x3fd796fe611c3439, 0x3fd7e94efe099438,
    0x3fd83c3b5060fed6, 0x3fd88fc388ecc9c4, 0x3fd8e3e7d83a82b6, 0x3fd938a86e9b98b3,
    0x3fd98e057c260290, 0x3fd9e3ff30b4e2ab, 0x3fda3a95bbe927e1, 0x3fda91c94d2a2be5,
    0x3fdae99a13a64ef6, 0x3fdb42083e539109, 0x3fdb9b13fbf02880, 0x3fdbf4bd7b03166b,
    0x3fdc4f04e9dcb861, 0x3fdca9ea76975812, 0x3fdd056e4f17b88b, 0x3fdd6190a10da13c,
    0x3fddbe5199f466da, 0x3fde1bb16713720b, 0x3fde79b0357ec416, 0x3fded84e3217796e,
    0x3fdf378b898c4a49, 0x3fdf9768685a093c, 0x3fdff7e4facc1fec, 0x3fe02c80b67e84ef,
    0x3fe05d5ef56b66b7, 0x3fe08e8d5009b976, 0x3fe0c00bdc1ebd0b, 0x3fe0f1daaf5826d4,
    0x3fe123f9df4c5aad, 0x3fe15669817aa310, 0x3fe18929ab4b686f, 0x3fe1bc3a721067b1,
    0x3fe1ef9beb04e7f7, 0x3fe2234e2b4def8b, 0x3fe2575147fa781d, 0x3fe28ba55603a23c,
    0x3fe2c04a6a4ce811, 0x3fe2f54099a44f67, 0x3fe32a87f8c29b04, 0x3fe360209c4b7b4e,
    0x3fe3960a98cdbe44, 0x3fe3cc4602c37ec8, 0x3fe402d2ee925356, 0x3fe439b1708b7c03,
    0x3fe470e19cec0fe6, 0x3fe4a86387dd29e4, 0x3fe4e037457414e2, 0x3fe5185ce9b2775c,
    0x3fe550d488867e6c, 0x3fe5899e35cb0837, 0x3fe5c2ba0547cddc, 0x3fe5fc280ab18cc4,
    0x3fe635e859aa2f6e, 0x3fe66ffb05c0f5b6, 0x3fe6aa6022729c98, 0x3fe6e517c3298565,
    0x3fe72021fb3ddc89, 0x3fe75b7eddf5bfbc, 0x3fe7972e7e8563ce, 0x3fe7d330f00f39ea,
    0x3fe80f8645a41462, 0x3fe84c2e92434b0b, 0x3fe88929e8dadf20, 0x3fe8c6785c479eb2,
    0x3fe90419ff5547b3, 0x3fe9420ee4beaa78, 0x3fe980571f2dcbf4, 0x3fe9bef2c13c0768,
    0x3fe9fde1dd722fbc, 0x3fea3d248648b067, 0x3fea7cbace27adfa, 0x3feabca4c7672641,
    0x3feafce2844f1003, 0x3feb3d7417177a5e, 0x3feb7e5991e8abd2, 0x3febbf9306db40da,
    0x3fec012087f84a3b, 0x3fec430227396ae8, 0x3fec8537f688f59c, 0x3fecc7c207c20a12,
    0x3fed0aa06cb0b1ec, 0x3fed4dd33711fd3c, 0x3fed915a78941ecc, 0x3fedd53642d687fd,
    0x3fee1966a76a0465, 0x3fee5debb7d0d513, 0x3feea2c5857ecb8d, 0x3feee7f421d9647b,
    0x3fef2d779e37e205, 0x3fef73500be365e5, 0x3fefb97d7c170b39, 0x3ff0000000000000,
];

/// The linear RGB of a validated `#RRGGBB` color.
pub(super) fn linear(hex: &str) -> [f64; 3] {
    let channel = |at: usize| f64::from_bits(LINEAR[usize::from_str_radix(&hex[at..at + 2], 16).unwrap()]);
    [channel(1), channel(3), channel(5)]
}

fn is_color(text: &str) -> bool {
    text.len() == 7 && text.starts_with('#') && text[1..].bytes().all(|byte| byte.is_ascii_hexdigit())
}

/// JavaScript's `Math.max` / `Math.min` (NaN wins; +0 is larger than -0).
pub(super) fn js_max(a: f64, b: f64) -> f64 {
    if a.is_nan() || b.is_nan() {
        f64::NAN
    } else if a > b || a == b && b.is_sign_negative() {
        a
    } else {
        b
    }
}
pub(super) fn js_min(a: f64, b: f64) -> f64 {
    if a.is_nan() || b.is_nan() {
        f64::NAN
    } else if a < b || a == b && a.is_sign_negative() {
        a
    } else {
        b
    }
}
pub(super) fn max3(v: [f64; 3]) -> f64 {
    js_max(js_max(js_max(f64::NEG_INFINITY, v[0]), v[1]), v[2])
}
pub(super) fn min3(v: [f64; 3]) -> f64 {
    js_min(js_min(js_min(f64::INFINITY, v[0]), v[1]), v[2])
}

fn read(b: &[u8], at: usize) -> Result<f64> {
    b.get(at..at + 4)
        .map(|word| f64::from(f32::from_le_bytes(word.try_into().unwrap())))
        .context("Palette offset outside the package")
}
fn write(b: &mut [u8], at: usize, value: f64) -> Result<()> {
    b.get_mut(at..at + 4)
        .context("Palette offset outside the package")?
        .copy_from_slice(&(value as f32).to_le_bytes());
    Ok(())
}

/// `settings(raw, log)`: the custom colors in `config.json` (upper case), in file order.
pub fn settings(raw: &str, known: &HashSet<&str>, log: &mut dyn FnMut(String)) -> IndexMap<String, String> {
    let mut colors = IndexMap::new();
    let raw = raw.strip_prefix('\u{feff}').unwrap_or(raw);
    let result = (|| -> Result<()> {
        let config: Value = serde_json::from_str(raw)?;
        let Value::Object(config) = config else {
            bail!("Expected an object");
        };
        match config.get("skills") {
            None => return Ok(()),
            Some(skills) => ensure!(skills.is_object(), "Expected a skills object"),
        }
        // Again, keeping the file's order (as Object.entries gives it).
        let ordered: IndexMap<String, Box<RawValue>> = serde_json::from_str(raw)?;
        let skills: IndexMap<String, Value> = serde_json::from_str(ordered["skills"].get())?;
        for (name, color) in skills {
            if !known.contains(name.as_str()) {
                log(format!("Unknown skill in config.json: {name}"));
            } else if color == "default" {
                continue;
            } else if let Some(color) = color.as_str().filter(|color| is_color(color)) {
                colors.insert(name, color.to_ascii_uppercase());
            } else {
                log(format!(
                    "Invalid color for {name}. Using default. Expected \"default\" or #RRGGBB."
                ));
            }
        }
        Ok(())
    })();
    if let Err(error) = result {
        log(format!("Invalid config.json: {error}. Using default skill colors."));
    }
    colors
}

/// The original's `tint(source, entry, hex)` up to its final repack: edits only the indexed RGB triples
/// and their lookup bounds, in the package image.
pub fn tint_image(source: &[u8], entry: &Entry, hex: &str) -> Result<Vec<u8>> {
    let rgb = linear(hex);
    let mut b = pkgio::image(source)?;
    let peak = max3(rgb);
    for &at in &entry.vectors {
        let (r, g, blue) = (read(&b, at)?, read(&b, at + 4)?, read(&b, at + 8)?);
        // Keep bright streak highlights and complementary subtraction terms.
        let white = if r > 0.0 { js_min(0.22, js_max(0.0, g / r - 0.12) * 0.55) } else { 0.0 };
        for (channel, v) in rgb.into_iter().enumerate() {
            let value = if r < 0.0 {
                blue * (1.0 - 0.75 * v / if peak == 0.0 || peak.is_nan() { 1.0 } else { peak })
            } else {
                r * (v + white * (peak - v))
            };
            write(&mut b, at + channel * 4, value)?;
        }
    }
    for &(at, count) in &entry.tables {
        let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
        for j in 2..count {
            let v = read(&b, at + j * 4)?;
            lo = js_min(lo, v);
            hi = js_max(hi, v);
        }
        write(&mut b, at, lo)?;
        write(&mut b, at + 4, hi)?;
    }
    Ok(b)
}

/// The seven border colors as the game ships them (`PostProcess_01.gpk`, `S1_AssassinAwaken00_PPMI`),
/// in `palette.screen` order: DarkFrameEmissionColor, BreathGlowColor2, BreathGlowColor and
/// AddGlowColor (the glow), then FinalColorAdj, ChromaticAberratilonColorPower and RadialBlurColorPower,
/// which filter the game view.
pub const STOCK_BORDER: [[f32; 3]; 7] = [
    [1.0, 0.0, 3.0],
    [5.0, 0.25, 2.5],
    [1.0, 0.35, 3.75],
    [0.425, 0.05, 2.0],
    [1.0, 0.8, 1.25],
    [0.75, 0.5, 1.0],
    [0.75, 0.35, 1.0],
];
const BORDER_GLOWS: usize = 4;

fn luminance(c: [f64; 3]) -> f64 {
    0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2]
}

/// One border color in the configured hue. The saturation is the game's scaled by the configured
/// color's (white gives a neutral border); the luminance stays the game's and no channel goes above the
/// game's brightest one, so the frame keeps its detail and opacity. Glow colors also follow the
/// configured color's brightness; view filters keep the game's, so they can never darken the screen.
pub fn border_color(stock: [f32; 3], target: [f64; 3], glow: bool) -> [f64; 3] {
    let stock = stock.map(f64::from);
    let (tmax, tmin) = (max3(target), min3(target));
    let (cmax, cmin) = (max3(stock), min3(stock));
    let saturation = (if tmax > 0.0 { (tmax - tmin) / tmax } else { 0.0 }) * ((cmax - cmin) / cmax);
    let unit = target.map(|v| {
        1.0 - saturation + saturation * if tmax > tmin { (v - tmin) / (tmax - tmin) } else { 0.0 }
    });
    let scale = js_min(luminance(stock) / luminance(unit), cmax) * if glow { tmax } else { 1.0 };
    unit.map(|v| v * scale)
}

/// The Inner Harmony screen border recolored from the game's own values; alpha and everything else
/// stay as the game ships them.
pub fn border(source: &[u8], palette: &Palette, hex: &str) -> Result<Vec<u8>> {
    ensure!(palette.screen.len() == STOCK_BORDER.len(), "Unexpected screen palette");
    let target = linear(hex);
    let mut b = pkgio::image(source)?;
    for (index, &at) in palette.screen.iter().enumerate() {
        let color = border_color(STOCK_BORDER[index], target, index < BORDER_GLOWS);
        for (channel, value) in color.into_iter().enumerate() {
            write(&mut b, at + channel * 4, value)?;
        }
    }
    pkgio::repack(source, &b)
}

/// `build(spec, base, config, log)`: the selected package and its session spec, or no package when
/// every skill keeps the game's colors. `extra` reads `data/extra.bin` when an extra effect needs it.
/// `interface` gets the custom colors and returns the recolored interface packages (`ui::build`, a
/// native addition), which go after the effects and before the screen border; with none, the
/// package is the original's.
pub fn build(
    spec: &Spec,
    base: &[u8],
    raw: &str,
    palette: &Palette,
    extra: &mut dyn FnMut() -> Result<Vec<u8>>,
    interface: &mut dyn FnMut(&IndexMap<String, String>) -> Result<Vec<(Effect, Vec<u8>)>>,
    log: &mut dyn FnMut(String),
) -> Result<(Option<Vec<u8>>, Spec)> {
    let mut known = palette.skills();
    known.extend(super::ui::NAMES);
    let colors = settings(raw, &known, log);
    if colors.is_empty() {
        return Ok((None, Spec { effects: vec![], screen: None, ..spec.clone() }));
    }
    ensure!(
        spec.package.sha256 == palette.sha256 && sha256(base) == palette.sha256,
        "Palette and base package do not match."
    );
    let (mut effects, mut parts) = (vec![], vec![]);
    let mut offset = 0;
    let mut extra_bytes: Option<Vec<u8>> = None;
    let rows = spec
        .effects
        .iter()
        .map(|row| (row, false))
        .chain(palette.extra.effects.iter().map(|row| (row, true)));
    for (row, from_extra) in rows {
        let entry = palette
            .entries
            .get(&row.logical)
            .with_context(|| format!("The palette has no entry for {}", row.logical))?;
        // Hit Effect is independent, even if a cast has a custom color.
        let owners: Vec<&String> = if entry.skills.iter().any(|name| name == HIT_EFFECT) {
            colors.get_key_value(HIT_EFFECT).map(|(name, _)| name).into_iter().collect()
        } else {
            entry.skills.iter().filter(|name| colors.contains_key(name.as_str())).collect()
        };
        let Some(first) = owners.first() else {
            continue;
        };
        let source: &[u8] = if from_extra {
            if extra_bytes.is_none() {
                let bytes = extra()?;
                ensure!(sha256(&bytes) == palette.extra.package.sha256, "Damaged extra.bin");
                extra_bytes = Some(bytes);
            }
            extra_bytes.as_deref().unwrap()
        } else {
            base
        };
        let hex = &colors[first.as_str()];
        if owners.iter().any(|name| colors[name.as_str()] != *hex) {
            log(format!("Shared effect {} uses {first} {hex}.", row.logical));
        }
        let asset = row
            .offset
            .checked_add(row.size)
            .and_then(|end| source.get(row.offset..end))
            .with_context(|| format!("Bad asset range for {}", row.logical))?;
        // Burning Heart's flames and the layers the palette's tint gets wrong (native additions,
        // `flame`); the palette colors for everything else.
        let part = match super::flame::recolor(&row.logical, first, asset, hex) {
            None => {
                let mut image = tint_image(asset, entry, hex)?;
                if let Some(Err(error)) = super::flame::layers(&row.logical, asset, &mut image, hex) {
                    log(format!("The corrected layers in {} use the palette colors: {error:#}.", row.logical));
                    image = tint_image(asset, entry, hex)?;
                }
                pkgio::repack(asset, &image)?
            }
            Some(Ok(part)) => part,
            Some(Err(error)) => {
                log(format!("{first} flames in {} use the palette colors: {error:#}.", row.logical));
                pkgio::repack(asset, &tint_image(asset, entry, hex)?)?
            }
        };
        effects.push(Effect { offset, size: part.len(), ..row.clone() });
        offset += part.len();
        parts.push(part);
    }
    drop(extra_bytes);
    for (row, part) in interface(&colors)? {
        effects.push(Effect { offset, size: part.len(), ..row });
        offset += part.len();
        parts.push(part);
    }
    let mut screen = None;
    if let Some(hex) = colors.get(INNER_HARMONY) {
        let original = spec.screen.as_ref().context("routes.json has no screen border")?;
        let overlay = border(base.get(original.offset..).context("Bad screen range")?, palette, hex)?;
        screen = Some(super::Screen { offset, size: overlay.len(), ..original.clone() });
        parts.push(overlay);
    }
    if parts.is_empty() {
        // Only interface parts were set, and the client's interface packages are not the expected ones.
        return Ok((None, Spec { effects: vec![], screen: None, ..spec.clone() }));
    }
    let total: usize = parts.iter().map(Vec::len).sum();
    let mut bytes = Vec::with_capacity(total);
    for part in parts {
        bytes.extend_from_slice(&part);
    }
    let package = Checked { sha256: sha256(&bytes), ..spec.package.clone() };
    Ok((Some(bytes), Spec { effects, screen, package, ..spec.clone() }))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The table is the original engine's `Math.pow(i / 255, 2.2)`, recorded by harness.cjs.
    #[test]
    fn linear_table_matches_the_original_engine() {
        let Some(parity) = toolbox_native::test_env::docs_json("ninja-skill-effects-parity-17.0.0/parity.json") else {
            return;
        };
        let pow: Vec<u64> = parity["pow"]
            .as_array()
            .unwrap()
            .iter()
            .map(|bits| u64::from_str_radix(bits.as_str().unwrap(), 16).unwrap())
            .collect();
        assert_eq!(pow, LINEAR);
        // Close to the platform's (the exact bits matter only for byte parity).
        for (i, bits) in LINEAR.iter().enumerate() {
            assert!((f64::from_bits(*bits) - (i as f64 / 255.0).powf(2.2)).abs() < 1e-15);
        }
    }

    #[test]
    fn border_keeps_the_game_look_and_changes_the_hue() {
        let luma = |c: [f64; 3]| luminance(c);
        for hex in ["#FF4400", "#0066FF", "#FFFFFF", "#AA00FF", "#00FF00", "#000000", "#123456"] {
            let target = linear(hex);
            for (index, stock) in STOCK_BORDER.iter().enumerate() {
                let glow = index < BORDER_GLOWS;
                let color = border_color(*stock, target, glow);
                let stock64 = stock.map(f64::from);
                let brightness = if glow { max3(target) } else { 1.0 };
                // Never brighter than the game's color, so the frame never turns into a wash.
                assert!(luma(color) <= luma(stock64) * brightness * (1.0 + 1e-9), "{hex} {index}");
                assert!(max3(color) <= max3(stock64) * brightness * (1.0 + 1e-9), "{hex} {index}");
                assert!(color.iter().all(|v| v.is_finite() && *v >= 0.0), "{hex} {index}");
                if !glow {
                    // View filters keep the game's brightness for any color, black included.
                    assert!(luma(color) > 0.25 * luma(stock64), "{hex} {index}");
                }
            }
        }
        // The game's own hue, fully saturated, gives the game's own colors back.
        for (index, stock) in STOCK_BORDER.into_iter().enumerate() {
            let s = stock.map(f64::from);
            let (peak, low) = (max3(s), min3(s));
            let target = s.map(|v| (v - low) / (peak - low));
            let color = border_color(stock, target, index < BORDER_GLOWS);
            for channel in 0..3 {
                assert!((color[channel] - s[channel]).abs() < 1e-9, "{stock:?} {color:?}");
            }
        }
        // White is neutral; a hue keeps its dominant channel.
        let white = border_color(STOCK_BORDER[0], linear("#FFFFFF"), true);
        assert!((white[0] - white[1]).abs() < 1e-12 && (white[1] - white[2]).abs() < 1e-12);
        let orange = border_color(STOCK_BORDER[0], linear("#FF4400"), true);
        assert!(orange[0] > orange[1] && orange[1] >= orange[2]);
    }

    #[test]
    fn settings_keep_the_file_order_and_upper_case() {
        let known: HashSet<&str> = ["A", "B", "C"].into_iter().collect();
        let mut logs = vec![];
        let colors = settings(
            "\u{feff}{\"skills\":{\"C\":\"#abcdef\",\"A\":\"default\",\"B\":\"#00ff00\",\"C\":\"#111111\",\"D\":1}}",
            &known,
            &mut |line| logs.push(line),
        );
        // A repeated name keeps its first place and its last value, like JSON.parse.
        assert_eq!(colors.into_iter().collect::<Vec<_>>(), [("C".into(), "#111111".into()), ("B".into(), "#00FF00".into())]);
        assert_eq!(logs, ["Unknown skill in config.json: D"]);
    }
}