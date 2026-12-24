use super::*;
use serde_json::{json, Value};
use std::sync::OnceLock;
use toolbox_gpk::{ANCHOR, ANCHOR_SHA256};
use toolbox_mod_priest_colors::{Look, PriestColors};
use toolbox_native::packages::{anchored_pm, apply, game_maps, restore_game_maps, write_small_game, write_test_maps, Line, Packages, SESSION_FOLDER};

fn packages(root: &Path, profile: &[toolbox_native::profile::Module]) -> Result<Packages> {
    toolbox_native::plugins::use_built_in_entries(&[(toolbox_plugin::launch::symbol(ID), &crate::LAUNCH)]);
    Packages::load(root, profile)
}

// Ninja Skill Colors 13.0.0 (ninja-red-trial): the package map code.
fn reference() -> Option<PathBuf> {
    toolbox_native::test_env::docs_path("ninja-skill-effects-reference-13.0.0")
}
fn parity_dir() -> Option<PathBuf> {
    toolbox_native::test_env::docs_path("ninja-skill-effects-parity-13.0.0")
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
    toolbox_native::test_env::docs_path("ninja-skill-effects-reference-17.0.0")
}
fn parity17_dir() -> Option<PathBuf> {
    toolbox_native::test_env::docs_path("ninja-skill-effects-parity-17.0.0")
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

#[test]
fn the_anchor_is_nothing_that_this_mod_colors() {
    let Some(parity_dir) = parity_dir() else { return; };
    let Some(spec17) = spec17() else { return; };
    let Some(palette17) = palette17() else { return; };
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
    let Some(game) = toolbox_native::test_env::game_cooked_pc() else { return; };
    let Some(snapshot) = toolbox_native::test_env::skill_snapshot_dir() else { return; };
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
    let mut screen = false;
    apply(cooked, SESSION_FOLDER, &mut |maps| screen = route(&spec, maps).unwrap()).unwrap();
    assert!(screen, "screen border rerouted too");
    let (game_cpm, game_pm) = game_maps(cooked).unwrap();
    let expected = reroute(&game_cpm, &game_pm, &package, &spec, SESSION_FOLDER, true).unwrap();
    assert_eq!(fs::read(session.join("cpm")).unwrap(), expected.0);
    assert_eq!(fs::read(session.join("pm")).unwrap(), expected.1);
    fs::copy(snapshot.join("snapshot-pm"), session.join("pm")).unwrap();
    fs::copy(snapshot.join("snapshot-cpm"), session.join("cpm")).unwrap();
    let mut pm = decode(&fs::read(session.join("pm")).unwrap());
    pm = pm.replacen("|", "|Other.Thing,Other.Thing|", 1);
    fs::write(session.join("pm"), encode(&pm)).unwrap();
    assert_eq!(apply(cooked, SESSION_FOLDER, &mut |_| panic!("not these maps")).err().unwrap().to_string(), "Unexpected session package map");
    assert!(restore_game_maps(cooked, SESSION_FOLDER).unwrap());
    assert_eq!(fs::read(session.join("pm")).unwrap(), game_pm);
    assert_eq!(fs::read(session.join("cpm")).unwrap(), game_cpm);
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
    let Some(cooked) = toolbox_native::test_env::game_cooked_pc() else { return; };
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
    let Some(cooked) = toolbox_native::test_env::game_cooked_pc() else { return; };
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
    let Some(flame_path) = toolbox_native::test_env::docs_path("ninja-skill-effects-flame/parity.json") else { return; };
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
    let Some(cooked) = toolbox_native::test_env::game_cooked_pc() else { return; };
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
    let bytes = toolbox_native::test_env::game_cooked_pc()
        .and_then(|dir| fs::read(relative(&dir, &spec.client.file)).ok())
        .unwrap_or_default();
    fs::write(&client, bytes).unwrap();
    Some((cooked, json!({"arch":"x64","path":binaries.to_string_lossy()})))
}

fn profile_with_module(root: &Path, config: &str) -> Option<Vec<toolbox_native::profile::Module>> {
    let reference17 = reference17()?;
    let parity_dir = parity_dir()?;
    let module = root.join("modules").join(ID);
    fs::create_dir_all(module.join("data")).unwrap();
    for file in ["data/routes.json", "data/NinjaSkillColors.gpk", "data/palette.json", "data/extra.bin"] {
        fs::copy(reference17.join(file), module.join(file)).unwrap();
    }
    fs::copy(parity_dir.join("S1UI_CardComposeWindow.gpk"), module.join("data/S1UI_CardComposeWindow.gpk")).unwrap();
    fs::write(module.join("config.json"), config).unwrap();
    Some(vec![toolbox_native::profile::Module {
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
    let packages = packages(&root, &profile).unwrap();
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
    let packages = packages(&root, &profile).unwrap();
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
    let packages = packages(&root, &profile).unwrap();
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
    let packages = packages(&root, &profile).unwrap();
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

    let Some(game_dir) = toolbox_native::test_env::game_cooked_pc() else { return; };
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
    use toolbox_mod_priest_colors::fixture::{CPM, PM};
    let cpm = format!("{CPM}big_3?k_Nin.Nin_dup,k_Nin,0,4,|!");
    write_small_game(cooked, &cpm, &format!("{PM}FX.Nin,k_Nin.Nin_dup|"))
}

/// Both mods on the same maps, and what became of each.
fn both(cooked: &Path, spec: &Spec, priest: &PriestColors, look: Look) -> (Result<bool>, Result<()>) {
    let (mut ninja, mut colors) = (None, None);
    apply(cooked, SESSION_FOLDER, &mut |maps| {
        ninja = Some(route(spec, maps));
        colors = Some(priest.reroute(&maps.cpm, &maps.pm, look, maps.folder).map(|cpm| maps.cpm = cpm));
    })
    .unwrap();
    (ninja.unwrap(), colors.unwrap())
}

#[test]
fn priest_and_ninja_effects_share_the_session_maps() {
    use toolbox_mod_priest_colors::fixture::{small, ROUTED};
    let temp = tempfile::tempdir().unwrap();
    let cooked = temp.path().join("CookedPC");
    let priest = small(temp.path(), &cooked);
    let (cpm, pm, interface) = small_game(&cooked);
    let folder = &cooked.join(SESSION_FOLDER);
    fs::create_dir_all(&folder).unwrap();
    let package = MAGIC.to_le_bytes();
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
    let done = both(&cooked, &spec, &priest, Look::Gold);
    assert!(done.0.is_ok() && done.1.is_ok());
    assert!(read("cpm").ends_with(&format!("{ninja_group}{priest_group}")), "{}", read("cpm"));
    assert!(read("cpm").contains("k_Card.Card_dup,k_Card,0,4,|"), "the anchor stays out");
    assert_eq!(read("pm"), pm);

    // One that doesn't fit the game leaves the other working.
    spec.effects[0].old = "k_Nin.Nin_dup,k_Nin,7,4,".into();
    interface();
    let done = both(&cooked, &spec, &priest, Look::Gold);
    assert!(done.0.is_err() && done.1.is_ok());
    assert!(read("cpm").ends_with(&priest_group) && !read("cpm").contains("NinjaSkillColors"));

    // Neither: exactly the game's own maps.
    interface();
    apply(&cooked, SESSION_FOLDER, &mut |_| {}).unwrap();
    assert_eq!((read("cpm"), read("pm")), (cpm, pm));
}

/// The same with the installed game's own maps and the real Ninja colors.
#[test]
fn priest_and_ninja_effects_share_the_maps_of_the_installed_game() {
    let Some(game) = toolbox_native::test_env::game_cooked_pc() else { return; };
    let Some((Some(package), spec, _)) = build17(COLORS) else { return; };
    let Ok((game_cpm, game_pm)) = game_maps(&game) else { return; };
    let temp = tempfile::tempdir().unwrap();
    let cooked = temp.path();
    let folder = cooked.join(SESSION_FOLDER);
    fs::create_dir_all(&folder).unwrap();
    fs::write(cooked.join("CompositePackageMapper.dat"), &game_cpm).unwrap();
    fs::write(cooked.join("PkgMapper.dat"), &game_pm).unwrap();
    fs::write(folder.join(&spec.package.file), package).unwrap();
    let (pm, names) = anchored_pm(&decode(&game_pm)).unwrap();
    let rows: String = names.iter().map(|name| format!("{name},x,0,9,|")).collect();
    fs::write(folder.join("pm"), encode(&pm)).unwrap();
    fs::write(folder.join("cpm"), encode(&format!("{SESSION_FOLDER}\\{ANCHOR}?{rows}!{}", decode(&game_cpm)))).unwrap();
    let priest = PriestColors::load(temp.path()).unwrap();
    let done = both(cooked, &spec, &priest, Look::Sakura);
    done.0.unwrap();
    done.1.unwrap();
    let cpm = decode(&fs::read(folder.join("cpm")).unwrap());
    let group = |name: &str| {
        let start = cpm.find(&format!("{SESSION_FOLDER}\\{name}?")).unwrap();
        cpm[start..].split_once('!').unwrap().0.matches('|').count()
    };
    assert_eq!((group("NinjaSkillColors"), group("PriestColors")), (spec.effects.len(), priest.effects()));
    assert_eq!(cpm.matches('|').count(), decode(&game_cpm).matches('|').count(), "every effect is there once");
    assert_eq!(fs::read(folder.join("pm")).unwrap(), game_pm);
}

