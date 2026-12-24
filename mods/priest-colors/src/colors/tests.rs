use super::{fixture::*, *};
use crate::SETTINGS;
use serde_json::json;
use toolbox_native::packages::{write_small_game, Line, Packages, SESSION_FOLDER};
use std::sync::Arc;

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
    assert!(format!("{:#}", mod_.install(&cooked, SESSION_FOLDER).unwrap_err()).contains("FX_Priest.Smite effect has changed"));
    fs::remove_file(cooked.join("big_2.gpk")).unwrap();
    assert!(format!("{:#}", mod_.install(&cooked, SESSION_FOLDER).unwrap_err()).contains("FX_Priest.Smite effect has changed"));
    fs::write(cooked.join("big_2.gpk"), b"smite").unwrap();
    fs::write(mod_.module.join("data/sakura.gpk"), b"broken").unwrap();
    fs::write(mod_.module.join("config.json"), r#"{"sakuraContrast":true}"#).unwrap();
    assert_eq!(mod_.install(&cooked, SESSION_FOLDER).unwrap_err().to_string(), "data/sakura.gpk is damaged");
    fs::write(mod_.module.join("config.json"), "{").unwrap();
    assert!(mod_.install(&cooked, SESSION_FOLDER).is_err());
    assert!(!folder.exists());
    fs::write(mod_.module.join("config.json"), SETTINGS).unwrap();
    assert_eq!(mod_.install(&cooked, SESSION_FOLDER).unwrap(), Look::Gold);
    assert_eq!(fs::read(folder.join(PACKAGE)).unwrap(), package(1));
}

/// With the real game (only read): it has every original effect, and both looks fit its maps.
#[test]
fn the_installed_game_accepts_both_looks() {
    let Some(cooked) = toolbox_native::test_env::game_cooked_pc() else { return };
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

#[test]
fn priest_colors_install_reroute_and_clean_up_without_ninja() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("profile");
    let cooked = temp.path().join("TERA/S1Game/CookedPC");
    let metadata = json!({"arch":"x64","path":temp.path().join("TERA/Binaries").to_string_lossy()});
    let colors = Arc::new(small(&root, &cooked));
    let packages = Packages::with(vec![(ID, Box::new(colors.clone()))]);
    let (cpm, pm, interface) = write_small_game(&cooked, CPM, PM);
    let (folder, module) = (cooked.join(SESSION_FOLDER), root.join("modules").join(ID));
    let line = |error: bool, text: &str| vec![Line { from: ID, error, text: text.into() }];
    let missing = "Using the game's own colors: data/S1UI_CardComposeWindow.gpk is missing or damaged";
    assert_eq!(packages.launch(1, &metadata), line(true, missing));
    assert!(!folder.exists());
    assert!(packages.packages_ready(1, &json!({"success":true}), false).is_empty());

    // The real anchor isn't in the source, so the rest runs with it already in place.
    let anchor = (module.join("data/none"), b"anchor".to_vec());
    let launch = |client: u64| -> Result<Look> {
        let look = colors.stage(client, &cooked, SESSION_FOLDER, &anchor)?;
        packages.mark(client, &cooked, Staged { installed: true, waiting: true });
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
