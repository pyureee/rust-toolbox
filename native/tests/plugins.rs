//! A profile with a downloaded mod whose file isn't there.
use serde_json::json;
use std::fs;
use toolbox_native::{frontend::Controller, mod_store, profile::Profile};

#[test]
fn a_mod_without_its_file_says_so_and_can_be_turned_off_or_removed() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let release = concat!(env!("CARGO_MANIFEST_DIR"), "/../release");
    for name in ["camera-control.json", "module-catalog.json", "desktop-ui.json", "game-client.json", "fast-connect.json"] {
        fs::copy(format!("{release}/defaults/{name}"), root.join(name)).unwrap();
    }
    // From before AFKer was a download, with it on.
    let mut profile: Profile = serde_json::from_str(&fs::read_to_string(format!("{release}/defaults/profile.json")).unwrap()).unwrap();
    profile.modules.retain(|module| module.enabled || module.id == "afker");
    profile.modules.iter_mut().for_each(|module| module.enabled = true);
    fs::write(root.join("profile.json"), serde_json::to_vec(&profile).unwrap()).unwrap();
    fs::create_dir_all(root.join("modules/afker")).unwrap();
    let saved = json!({"version":81.3,"data":{"enabled":true,"logs":false}}).to_string();
    fs::write(root.join("modules/afker/config.json"), &saved).unwrap();

    let mut ui = Controller::open(root).unwrap();
    let view = ui.snapshot();
    assert!(view.startup_blocker.is_none(), "Toolbox still starts");
    assert!(view.incomplete.contains_key("afker") && view.mod_updates.is_empty());
    assert_eq!(ui.mod_downloads("afker"), ["plugin:afker"]);
    assert!(ui.add_mod("afker").is_err());
    ui.tidy_mod_files().unwrap();
    assert_eq!(fs::read_to_string(root.join("modules/afker/config.json")).unwrap(), saved);
    ui.set_module_enabled("afker", false).unwrap();
    ui.remove_module("afker").unwrap();
    let offer = ui.snapshot().offers.iter().find(|offer| offer.id == "afker").cloned().unwrap();
    assert!(offer.plugin);
    assert_eq!(mod_store::downloads_of(root, &Profile::load(root).unwrap(), "afker"), ["plugin:afker"]);
}

#[test]
fn ping_remover_is_a_starter_plugin_that_reports_missing_file_cleanly() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let release = concat!(env!("CARGO_MANIFEST_DIR"), "/../release");
    for name in ["camera-control.json", "module-catalog.json", "desktop-ui.json", "game-client.json", "fast-connect.json"] {
        fs::copy(format!("{release}/defaults/{name}"), root.join(name)).unwrap();
    }
    let profile = mod_store::starter_profile();
    fs::write(root.join("profile.json"), serde_json::to_vec(&profile).unwrap()).unwrap();
    fs::create_dir_all(root.join("modules")).unwrap();

    let mut ui = Controller::open(root).unwrap();
    let view = ui.snapshot();
    assert!(view.startup_blocker.is_none(), "Toolbox still starts without Ping Remover DLL");
    assert!(view.incomplete.contains_key("ping-remover-legacy"));
    assert_eq!(
        ui.mod_downloads("ping-remover-legacy"),
        ["plugin:ping-remover-legacy", "ping-remover-legacy"]
    );
    assert!(ui.add_mod("ping-remover-legacy").is_err());
    let offer = view.offers.iter().find(|offer| offer.id == "ping-remover-legacy").unwrap();
    assert!(offer.plugin);
    assert!(!offer.installed);
}

#[test]
fn a_game_starts_without_tccs_file_and_says_so() {
    let temp = tempfile::tempdir().unwrap();
    let shipped: Profile = serde_json::from_str(include_str!("../../release/defaults/profile.json")).unwrap();
    let mut tcc = shipped.modules.into_iter().find(|module| module.id == "tcc").unwrap();
    tcc.enabled = true;
    let lines = toolbox_native::packages::Packages::load(temp.path(), &[tcc]).unwrap().launch(1, &json!({"arch":"x64"}));
    assert_eq!(lines.len(), 1);
    assert!(lines[0].from == "tcc" && lines[0].error && lines[0].text.contains("Its file is missing"), "{}", lines[0].text);
}

mod session {
    use super::*;
    use std::{collections::BTreeMap, path::Path, sync::{atomic::{AtomicU64, Ordering}, Arc}};
    use toolbox_core::{FieldValue, PaddingTable, ProtocolCatalog, ProxyConnection};
    use toolbox_native::{profile::Module, session::ModSession, transport::ConnectionHandler};

    fn open(source: &Path, root: &Path, ids: &[&str], time: &Arc<AtomicU64>) -> ModSession {
        let catalog = Arc::new(ProtocolCatalog::load(&source.join("data"), "pc", 100).unwrap());
        let padding = source.join("node_modules/tera-network-proxy/lib/connection/integrity/data/padding.json");
        let padding = Arc::new(PaddingTable::load_from_file(&padding).unwrap());
        let mut connection = ProxyConnection::new(catalog, padding, 376012, 100, 2, "pc", true);
        connection.state = 2;
        let module = |id: &&str| Module {
            id: (*id).into(), enabled: true, implementation: "native-fixture".into(), source_hash: String::new(),
            settings_hash: String::new(), dependencies: vec![], conflicts: vec![], reason: String::new(),
            command_prefix: String::new(), reloadable: true,
        };
        let profile = Profile {
            format_version: 2, interface_listen: "127.0.0.1:0".parse().unwrap(), protocol_version: 376012,
            major_patch_version: 100, minor_patch_version: 2, platform: "pc".into(), camera_enabled: false,
            modules: ids.iter().map(module).collect(), camera_settings: "camera-control.json".into(), check_integrity: true,
        };
        for (id, saved) in [
            ("command", json!({"version":3,"data":{"silent_mode":false,"login_message":false,"private_channel_name":"Toolbox","public_enable":true,"hide_module_names":false}})),
            ("afker", json!({"version":81.3,"data":{"enabled":true,"logs":false}})),
        ] {
            fs::create_dir_all(root.join("modules").join(id)).unwrap();
            fs::write(root.join(format!("modules/{id}/config.json")), saved.to_string()).unwrap();
        }
        let (a, b) = (time.clone(), time.clone());
        ModSession::with_clock(
            root, &profile, connection, Arc::new(|_| Ok(())), "eme", "live",
            Arc::new(move || a.load(Ordering::Acquire)), Arc::new(move || 1_700_000_000_000 + b.load(Ordering::Acquire)),
        )
        .unwrap()
    }
    /// Whether the message that leaves for character select gets through.
    fn leaves(session: &mut ModSession) -> bool {
        let dispatch = &mut session.connection().dispatch;
        let raw = dispatch.write_packet_bytes("C_RETURN_TO_LOBBY", None, &BTreeMap::new()).unwrap();
        dispatch.handle(raw, false, false).unwrap().is_some()
    }

    #[test]
    fn a_missing_mod_does_not_stop_the_others() {
        let Some(source) = toolbox_native::test_env::reference_dir() else { return };
        let temp = tempfile::tempdir().unwrap();
        let mut session = open(&source, temp.path(), &["command", "afker", "library"], &Arc::default());
        assert_eq!(session.active_modules(), ["library"]);
        assert!(session.runtime_errors().iter().any(|error| error.contains("AFKer is off for now: Its file is missing")), "{:?}", session.runtime_errors());
        assert!(leaves(&mut session));
        drop(session);
    }

    /// Runs real files made by `scripts/make-mods.ps1`, signed with the real key:
    /// `TOOLBOX_MODS=<its output folder> cargo test --test plugins -- --ignored --nocapture`
    #[test]
    #[ignore = "needs TOOLBOX_MODS"]
    fn the_built_file_works_in_a_session() {
        let source = toolbox_native::test_env::reference_dir().unwrap();
        let mods = std::path::PathBuf::from(std::env::var("TOOLBOX_MODS").unwrap());
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        fs::create_dir_all(root.join("mod-packs")).unwrap();
        for file in fs::read_dir(&mods).unwrap().flatten() {
            fs::copy(file.path(), root.join("mod-packs").join(file.file_name())).unwrap();
        }
        let all: Vec<String> = toolbox_native::plugins::IDS.iter().map(|id| format!("plugin:{id}")).collect();
        let from = std::time::Instant::now();
        mod_store::download(root, "0.4.0", &all, &mut |_, _| {}).unwrap();
        println!("ALL {} together: {:?}", all.len(), from.elapsed());
        assert!(all.iter().all(|name| !mod_store::is_missing(root, name)));
        let time = Arc::new(AtomicU64::new(0));
        let mut session = open(&source, root, &["command", "afker"], &time);
        assert_eq!(session.active_modules(), ["afker"], "{:?}", session.runtime_errors());
        assert!(leaves(&mut session));
        time.store(3_600_000, Ordering::Release);
        assert!(!leaves(&mut session));
        assert!(session.execute("afker").unwrap());
        assert!(leaves(&mut session));
        assert!(session.execute("afker").unwrap() && !leaves(&mut session));
        // Moving starts the hour again.
        let dispatch = &mut session.connection().dispatch;
        let raw = dispatch.write_packet_bytes("C_PLAYER_LOCATION", Some(5), &BTreeMap::from([("type".into(), FieldValue::UInt32(1))])).unwrap();
        dispatch.handle(raw.clone(), false, false).unwrap();
        assert!(leaves(&mut session));
        let mut best = f64::MAX;
        let dispatch = &mut session.connection().dispatch;
        for _ in 0..20 {
            let from = std::time::Instant::now();
            for _ in 0..100_000 {
                std::hint::black_box(dispatch.handle(raw.clone(), false, false).unwrap());
            }
            best = best.min(from.elapsed().as_nanos() as f64 / 100_000.);
        }
        println!("SPEED with the downloaded AFKer: {best:.1} ns a message");
        assert!(session.runtime_errors().is_empty() && session.connection().dispatch.hook_errors.is_empty());
        // A newer version can be fetched while this one is in use. The next Start has it.
        if let Ok(next) = std::env::var("TOOLBOX_MODS_NEXT") {
            for file in fs::read_dir(next).unwrap().flatten() {
                fs::copy(file.path(), root.join("mod-packs").join(file.file_name())).unwrap();
            }
            mod_store::download(root, "0.4.0", &["plugin:afker".into()], &mut |_, _| {}).unwrap();
            assert_ne!(toolbox_native::updates::plugins::installed(root, "afker").unwrap().version, "1.0.0");
            assert!(leaves(&mut session));
            println!("UPDATED while in use");
        }
        assert!(session.execute("toolbox unload afker").unwrap() && leaves(&mut session));
        let from = std::time::Instant::now();
        assert!(session.execute("toolbox load afker").unwrap());
        println!("LOAD again: {:?}", from.elapsed());
        drop(session);
        let session = open(&source, root, &["command", "afker"], &time);
        assert_eq!(session.active_modules(), ["afker"], "{:?}", session.runtime_errors());
        drop(session);
        // Removed while Windows still has it loaded: gone at once, and it works after getting it again.
        let kept = tempfile::tempdir().unwrap();
        fs::rename(root.join("mod-packs"), kept.path().join("mod-packs")).unwrap();
        toolbox_native::updates::plugins::delete(root, "afker");
        assert!(toolbox_native::updates::plugins::installed(root, "afker").is_none());
        assert!(toolbox_native::updates::plugins::waiting(root, "afker").is_some());
        fs::rename(kept.path().join("mod-packs"), root.join("mod-packs")).unwrap();
        mod_store::download(root, "0.4.0", &["plugin:afker".into()], &mut |_, _| {}).unwrap();
        let session = open(&source, root, &["command", "afker"], &time);
        assert_eq!(session.active_modules(), ["afker"], "{:?}", session.runtime_errors());
        drop(session);
        println!("REMOVED and back");
        // A changed file is refused, also if it is as long as the real one.
        let other = tempfile::tempdir().unwrap();
        fs::create_dir_all(other.path().join("plugins")).unwrap();
        for name in fs::read_dir(root.join("plugins")).unwrap().flatten() {
            let mut bytes = fs::read(name.path()).unwrap();
            if name.path().extension().is_some_and(|kind| kind == "dll") {
                let last = bytes.len() - 1;
                bytes[last] ^= 1;
            }
            fs::write(other.path().join("plugins").join(name.file_name()), bytes).unwrap();
        }
        let file = toolbox_native::updates::plugins::installed(other.path(), "afker").unwrap();
        assert!(file.open_checked().is_err());
        let from = std::time::Instant::now();
        toolbox_native::updates::plugins::installed(root, "afker").unwrap().open_checked().unwrap();
        println!("CHECKING the file: {:?}", from.elapsed());
    }

    #[test]
    #[ignore = "needs TOOLBOX_MODS"]
    fn ping_remover_dll_installs_locally_and_runs_in_a_session() {
        let source = toolbox_native::test_env::reference_dir().unwrap();
        let mods = std::path::PathBuf::from(std::env::var("TOOLBOX_MODS").unwrap());
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        fs::create_dir_all(root.join("mod-packs")).unwrap();
        for file in fs::read_dir(&mods).unwrap().flatten() {
            fs::copy(file.path(), root.join("mod-packs").join(file.file_name())).unwrap();
        }
        toolbox_native::updates::plugins::install_local(root, &["ping-remover-legacy"]).unwrap();
        // Copy skill tables + default config so Ping Remover starts fully.
        let pr_dir = root.join("modules/ping-remover-legacy");
        fs::create_dir_all(&pr_dir).unwrap();
        let ref_pr = source.join("mods/ping-remover-legacy");
        fs::copy(ref_pr.join("skills.json"), pr_dir.join("skills.json")).unwrap();
        fs::create_dir_all(root.join("modules/command")).unwrap();
        fs::write(
            root.join("modules/command/config.json"),
            json!({"version":3,"data":{"silent_mode":false,"login_message":false,"private_channel_name":"Toolbox","public_enable":true,"hide_module_names":false}}).to_string(),
        )
        .unwrap();
        let catalog = Arc::new(ProtocolCatalog::load(&source.join("data"), "pc", 100).unwrap());
        let padding = source.join("node_modules/tera-network-proxy/lib/connection/integrity/data/padding.json");
        let padding = Arc::new(PaddingTable::load_from_file(&padding).unwrap());
        let mut connection = ProxyConnection::new(catalog, padding, 376012, 100, 2, "pc", true);
        connection.state = 2;
        let ids = ["command", "tera-game-state", "library", "ping-remover-legacy"];
        let module = |id: &&str| Module {
            id: (*id).into(), enabled: true, implementation: "native-fixture".into(), source_hash: String::new(),
            settings_hash: String::new(), dependencies: vec![], conflicts: vec![], reason: String::new(),
            command_prefix: String::new(), reloadable: true,
        };
        let profile = Profile {
            format_version: 2, interface_listen: "127.0.0.1:0".parse().unwrap(), protocol_version: 376012,
            major_patch_version: 100, minor_patch_version: 2, platform: "pc".into(), camera_enabled: false,
            modules: ids.iter().map(module).collect(), camera_settings: "camera-control.json".into(), check_integrity: true,
        };
        let queries = toolbox_native::query::Broker::new(Arc::new(|_, _, _| Ok(())), Arc::new(|| 0));
        let data = toolbox_native::client_data::ClientData::start(1, 100, queries.clone()).unwrap();
        let services = toolbox_native::session::ClientServices {
            shared: None,
            game_pid: 0,
            input: None,
            web: None,
            external: None,
            client_id: 1,
            server_id: json!(1),
            server_name: "Test".into(),
            language: "en".into(),
            queries,
            data: Some(data),
            settings: toolbox_native::settings::Bank::new(root),
            random: Arc::new(|| 0.5),
        };
        let mut session = ModSession::new_with_services(
            root, &profile, connection, Arc::new(|_| Ok(())), "eme", "live", services,
        )
        .unwrap();
        assert!(
            session.active_modules().iter().any(|id| id == "ping-remover-legacy"),
            "active={:?} errors={:?}",
            session.active_modules(),
            session.runtime_errors()
        );
        assert!(
            session.runtime_errors().is_empty(),
            "errors={:?}",
            session.runtime_errors()
        );
        assert!(session.execute("pr").unwrap());
        assert!(session.execute("toolbox unload ping-remover-legacy").unwrap());
        assert!(session.execute("toolbox load ping-remover-legacy").unwrap());
        assert!(
            session.runtime_errors().is_empty() && session.connection().dispatch.hook_errors.is_empty(),
            "runtime={:?} hooks={:?}",
            session.runtime_errors(),
            session.connection().dispatch.hook_errors
        );
    }
}
