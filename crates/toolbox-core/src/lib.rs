pub mod catalog;
pub mod codec;
pub mod crypto;
pub mod dispatch;
pub mod management;
pub mod native_settings;
pub mod profile;
pub mod protocol;
pub mod proxy;
pub mod test_env;
pub mod wire;

pub use catalog::{
    build_inventory, compute_mod_source_hash, is_core_module_name, list_module_infos, list_modules,
    load_mod_settings_envelope, load_module_info, resolve_load_order,
    save_mod_settings_envelope_atomic, set_load_enabled, toggle_load, InventorySummary,
    LoadOrderResolution, ModInfo, ModSettingsEnvelope,
};
pub use codec::{
    build_system_message, compile_def_str, parse_system_message, CompiledDefinition,
    CompiledFieldType, Customize, FieldValue, FlatArray, FlatField, FlatFieldKind, FlatLayout,
    FlatReader, ParsedSystemMessage, SkillId, Vec3,
};
pub use crypto::{
    get_crypto, shift_key, xor_key, PacketBuffer, PacketIntegrity, PaddingTable, Session, Sha0,
    TeraCrypto,
};
pub use dispatch::{
    CowHookOutcome, Dispatch, EmittedPacket, EventMetadata, HookEntry, HookFilter, HookKind,
    HookOptions, PacketView, ParsedHookOutcome, RawHookOutcome,
};
pub use profile::{
    load_custom_ui_settings, load_toolbox_config, resolve_profile_dir, save_custom_ui_settings,
    save_toolbox_config, AppearanceSettings, CustomUiSettings, GuiConfig, ToolboxConfig,
};
pub use protocol::{
    parse_def_text, parse_definition_filename, parse_opcode_map_text, DefField, PacketDefinition,
    ParsedDefFilename, ProtocolCatalog,
};
pub use proxy::{
    is_gpk_compatible, publisher_from_language, ClientInterfaceInfo, GpkManager,
    NativeClientInterfaceServer, NullTerminatedJsonCodec, ProxyConnection,
};

pub fn version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;
    use std::fs;
    use std::path::PathBuf;

    #[allow(dead_code)]
    fn workspace_root() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .parent()
            .unwrap()
            .to_path_buf()
    }

    #[test]
    fn native_mod_settings_preserve_data_and_migrate_camera_v1() {
        use crate::native_settings::NativeSettings;
        use serde_json::json;
        let Some(baseline) = crate::test_env::reference_path("mods") else {
            return;
        };
        let tmp = tempfile::tempdir().unwrap();
        for name in ["camera-control", "instant-everything"] {
            let dest = tmp.path().join(name);
            fs::create_dir(&dest).unwrap();
            for file in [
                "module.json",
                "settings_structure.js",
                "settings_migrator.js",
            ] {
                fs::copy(baseline.join(name).join(file), dest.join(file)).unwrap();
            }
            let info = load_module_info(tmp.path(), name).unwrap();
            let empty = NativeSettings::load(&info).unwrap();
            assert!(!dest.join("config.json").exists());
            if name == "camera-control" {
                assert_eq!(empty.controls.len(), 7);
                let raw = json!({"version":1,"future":42,"data":{"enabled":false,"power":1.5,"speed":2,"custom":"BIGINT:888"}});
                fs::write(dest.join("config.json"), raw.to_string()).unwrap();
                assert!(NativeSettings::set(&info, "fovValue", json!(121)).is_err());
                assert_eq!(
                    fs::read_to_string(dest.join("config.json")).unwrap(),
                    raw.to_string()
                );
                let doc = NativeSettings::set(&info, "fovValue", json!(80))
                    .unwrap()
                    .document;
                assert_eq!(doc["future"], 42);
                assert_eq!(doc["version"], 2);
                assert_eq!(doc["data"]["custom"], "BIGINT:888");
                assert_eq!(doc["data"]["shakePower"], 1.5);
                assert_eq!(
                    NativeSettings::load(&info).unwrap().document["data"]["fovValue"],
                    80
                );
            } else {
                assert_eq!(empty.controls.len(), 5);
                assert!(NativeSettings::set(&info, "enchant", json!("off")).is_err());
                assert_eq!(
                    NativeSettings::set(&info, "enchant", json!(false))
                        .unwrap()
                        .document["data"]["enchant"],
                    false
                );
            }
        }
    }

    #[test]
    fn import_publishes_one_independent_profile_without_mutating_existing_files() {
        let tmp = tempfile::tempdir().unwrap();
        let source = tmp.path().join("original");
        let destination = tmp.path().join("copy");
        fs::create_dir_all(source.join("mods")).unwrap();
        fs::create_dir_all(source.join("data")).unwrap();
        fs::create_dir_all(source.join("userData")).unwrap();
        fs::write(source.join("data/data.json"), "{}").unwrap();
        fs::write(source.join("mods/legacy.js"), "module.exports = {}").unwrap();
        fs::create_dir_all(source.join("mods/skill-emulator/user_plugins")).unwrap();
        fs::write(
            source.join("mods/skill-emulator/user_plugins/lancer_entry_skill.js"),
            "excluded",
        )
        .unwrap();
        fs::create_dir_all(source.join("mods/renamed-emulator")).unwrap();
        fs::write(
            source.join("mods/renamed-emulator/module.json"),
            r#"{"name":"Skill-Emulator"}"#,
        )
        .unwrap();
        let ping_plugins = source.join("mods/ping-remover-legacy/libs/user_plugins");
        fs::create_dir_all(&ping_plugins).unwrap();
        fs::write(
            source.join("mods/ping-remover-legacy/module.json"),
            r#"{"name":"ping-remover-legacy"}"#,
        )
        .unwrap();
        fs::write(
            ping_plugins.join("lancer_entry_skill.js"),
            "keep ping plugin",
        )
        .unwrap();
        let meter = source.join("mods/shinra-meter-asura");
        fs::create_dir_all(meter.join("resources/config")).unwrap();
        fs::write(
            meter.join("module.json"),
            r#"{"name":"shinra-meter-asura"}"#,
        )
        .unwrap();
        fs::write(meter.join("resources/config/window.xml"),
            "<window><!-- <autoupdate>true</autoupdate> --><autoupdate> true </autoupdate><opacity>89</opacity></window>").unwrap();
        profile::import_profile(&source, &destination).unwrap();
        assert!(!destination.join("userData").exists());
        assert_eq!(build_inventory(&destination).unwrap().legacy_entries, 1);
        assert!(!destination.join("mods/skill-emulator").exists());
        assert!(!destination.join("mods/renamed-emulator").exists());
        assert_eq!(
            fs::read(
                destination
                    .join("mods/ping-remover-legacy/libs/user_plugins/lancer_entry_skill.js")
            )
            .unwrap(),
            b"keep ping plugin"
        );
        let meter_config = fs::read_to_string(
            destination.join("mods/shinra-meter-asura/resources/config/window.xml"),
        )
        .unwrap();
        assert!(meter_config.contains("<!-- <autoupdate>true</autoupdate> -->"));
        assert!(meter_config.contains("<autoupdate>false</autoupdate>"));
        assert!(meter_config.contains("<opacity>89</opacity>"));
        assert!(
            fs::read_to_string(meter.join("resources/config/window.xml"))
                .unwrap()
                .contains("<autoupdate> true </autoupdate>")
        );
        fs::write(destination.join("mods/legacy.js"), "edited").unwrap();
        assert!(profile::import_profile(&source, &destination).is_err());
        assert!(profile::import_profile(&source, &source.join("copy")).is_err());
        assert_eq!(
            fs::read_to_string(source.join("mods/legacy.js")).unwrap(),
            "module.exports = {}"
        );
        assert_eq!(
            fs::read_to_string(destination.join("mods/legacy.js")).unwrap(),
            "edited"
        );
    }

    #[test]
    fn meter_update_preference_preserves_trailing_bytes_and_rejects_invalid_settings() {
        let temp = tempfile::tempdir().unwrap();
        let meter = temp.path().join("mods/shinra-meter-asura");
        fs::create_dir_all(meter.join("resources/config")).unwrap();
        fs::write(
            meter.join("module.json"),
            r#"{"name":"shinra-meter-asura"}"#,
        )
        .unwrap();
        let file = meter.join("resources/config/window_backup.xml");
        let input =
            "\u{feff}<window><!-- </window> --><autoupdate>true</autoupdate></window>>>stale</window>";
        fs::write(&file, input).unwrap();
        assert_eq!(profile::disable_shinra_auto_update(temp.path()).unwrap(), 1);
        assert_eq!(
            fs::read_to_string(&file).unwrap(),
            input.replace("<autoupdate>true", "<autoupdate>false")
        );
        assert_eq!(profile::disable_shinra_auto_update(temp.path()).unwrap(), 0);
        for invalid in [
            "<window><autoupdate>maybe</autoupdate></window>",
            "<window><autoupdate>true</autoupdate><autoupdate>false</autoupdate></window>",
            "<window><broken><autoupdate>true</autoupdate></window>",
        ] {
            fs::write(&file, invalid).unwrap();
            assert!(profile::disable_shinra_auto_update(temp.path()).is_err());
            assert_eq!(fs::read_to_string(&file).unwrap(), invalid);
        }
    }

    #[test]
    fn legacy_update_preferences_round_trip_as_inert_data() {
        let temp = tempfile::tempdir().unwrap();
        fs::write(
            temp.path().join("config.json"),
            r#"{"noupdate":true,"noselfupdate":false,"updatelog":true}"#,
        )
        .unwrap();
        fs::write(
            temp.path().join("custom-ui-settings.json"),
            r##"{"autoUpdate":true,"appearance":{"themeColor":"#000000","transparency":37}}"##,
        )
        .unwrap();
        let config = profile::load_toolbox_config(temp.path()).unwrap().0;
        profile::save_toolbox_config(temp.path(), &config).unwrap();
        let ui = profile::load_custom_ui_settings(temp.path());
        profile::save_custom_ui_settings(temp.path(), &ui).unwrap();
        let saved: Value =
            serde_json::from_slice(&fs::read(temp.path().join("config.json")).unwrap()).unwrap();
        let saved_ui: Value =
            serde_json::from_slice(&fs::read(temp.path().join("custom-ui-settings.json")).unwrap())
                .unwrap();
        assert_eq!(saved["noupdate"], true);
        assert_eq!(saved["noselfupdate"], false);
        assert_eq!(saved["updatelog"], true);
        assert_eq!(saved_ui["autoUpdate"], true);
    }

    #[test]
    fn gpk_cleanup_retains_unowned_files_and_other_owners() {
        let tmp = tempfile::tempdir().unwrap();
        let client = tmp.path().join("client");
        let asset = tmp.path().join("asset.gpk");
        fs::write(&asset, [0xc1, 0x83, 0x2a, 0x9e, 0x84, 0x03]).unwrap();
        let mut g = GpkManager::new("_Toolbox");
        fs::create_dir_all(g.gpk_folder_path(&client)).unwrap();
        let user_asset = g.full_path(&client, "user.gpk");
        fs::write(&user_asset, b"user-owned").unwrap();
        g.initialize(&client);
        assert!(g.install(&client, "user.gpk", &asset, "x64").is_err());
        for _ in 0..2 {
            g.install(&client, "shared.gpk", &asset, "x64").unwrap();
        }
        g.uninstall_all(&client);
        assert!(g.has_installed(&client));
        g.uninstall_all(&client);
        assert!(!g.has_installed(&client));
        assert_eq!(fs::read(user_asset).unwrap(), b"user-owned");
    }

    #[test]
    fn stream_framing_rejects_short_lengths_and_handles_fragmented_handshake() {
        use crate::wire::WireSession;
        for length in 0u8..4 {
            let mut framing = PacketBuffer::new();
            framing.write(&[length]).unwrap();
            assert!(framing.write(&[0]).is_err());
        }
        let mut wire = WireSession::new(376012, 100);
        for byte in [1, 0, 0] {
            assert!(wire.feed_server(&[byte]).unwrap().is_empty());
        }
        assert_eq!(wire.feed_server(&[0]).unwrap()[0].data, [1, 0, 0, 0]);
        for (client, server) in [(0x11, 0x33), (0x22, 0x44)] {
            for _ in 0..127 {
                assert!(wire.feed_client(&[client]).unwrap().is_empty());
            }
            assert_eq!(
                wire.feed_client(&[client]).unwrap()[0].data,
                vec![client; 128]
            );
            for _ in 0..127 {
                assert!(wire.feed_server(&[server]).unwrap().is_empty());
            }
            assert_eq!(
                wire.feed_server(&[server]).unwrap()[0].data,
                vec![server; 128]
            );
        }
        assert_eq!(wire.state(), 2);
        let mut reference = Session::new(376012, 100);
        reference.client_keys = [[0x11; 128], [0x22; 128]];
        reference.server_keys = [[0x33; 128], [0x44; 128]];
        reference.init();
        let packet = [4, 0, 12, 34];
        let mut ciphertext = packet;
        reference.apply_from_server(&mut ciphertext);
        let mut decoded = vec![];
        for byte in ciphertext {
            decoded.extend(wire.feed_server(&[byte]).unwrap());
        }
        assert_eq!(decoded.len(), 1);
        assert_eq!(decoded[0].data, packet);
        assert!(!decoded[0].handshake);
    }

    #[test]
    fn stream_preserves_data_coalesced_with_final_key() {
        use crate::wire::WireSession;
        let mut wire = WireSession::new(376012, 100);
        wire.feed_server(&[1, 0, 0, 0]).unwrap();
        wire.feed_client(&[0x11; 128]).unwrap();
        wire.feed_server(&[0x33; 128]).unwrap();
        wire.feed_client(&[0x22; 128]).unwrap();
        let mut reference = Session::new(376012, 100);
        reference.client_keys = [[0x11; 128], [0x22; 128]];
        reference.server_keys = [[0x33; 128], [0x44; 128]];
        reference.init();
        let mut bytes = [4, 0, 12, 34];
        reference.apply_from_server(&mut bytes);
        let mut coalesced = vec![0x44; 128];
        coalesced.extend(bytes);
        let actions = wire.feed_server(&coalesced).unwrap();
        assert_eq!(actions.len(), 2);
        assert!(actions[0].handshake);
        assert_eq!(actions[1].data, [4, 0, 12, 34]);
    }

    #[test]
    fn test_baseline_inventory_matches_original_loader_exactly() {
        let Some(baseline_dir) = crate::test_env::reference_dir() else {
            return;
        };
        let Some(snapshot_path) = crate::test_env::docs_path("baseline-snapshot.json") else {
            return;
        };

        let inv = build_inventory(&baseline_dir).expect("build_inventory should succeed");
        assert_eq!(inv.total_entries, 42, "Expected 42 in-scope mods");
        assert_eq!(inv.enabled_entries, 41, "Expected 41 enabled mods");
        assert_eq!(inv.disabled_entries, 1, "Expected Dynamic Day disabled");
        assert_eq!(inv.legacy_entries, 3, "Expected 3 legacy mods");
        assert_eq!(inv.compatible_entries, 39, "Expected 39 compatible mods");
        assert_eq!(inv.disabled_names, vec!["dynamic-day".to_string()]);
        assert_eq!(
            inv.legacy_raw_names,
            vec![
                "barsetrum.js".to_string(),
                "ItemCacheLight".to_string(),
                "pinger.js".to_string()
            ]
        );

        // Verify NoMoreInventoryLag-master gets its ID from the folder
        let nmil = inv
            .mods
            .iter()
            .find(|m| m.raw_name == "NoMoreInventoryLag-master")
            .expect("NoMoreInventoryLag-master must exist");
        assert_eq!(nmil.name, "nomoreinventorylag-master");

        // Verify ping-remover-legacy is enabled with updater off
        let prl = inv
            .mods
            .iter()
            .find(|m| m.name == "ping-remover-legacy")
            .expect("ping-remover-legacy must exist");
        assert!(!prl.disabled);
        assert_eq!(prl.disable_auto_update, Some(true));

        // Compare field-by-field against original JS loader output in baseline-snapshot.json
        let snap_raw = fs::read_to_string(&snapshot_path).unwrap();
        let snap_val: Value = serde_json::from_str(&snap_raw).unwrap();
        // Skill Emulator was explicitly deleted from workspace references;
        // keep the original 43-entry snapshot as historical metadata only.
        let orig_mods: Vec<_> = snap_val["mods"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|module| module["name"] != "skill-emulator")
            .collect();
        assert_eq!(inv.mods.len(), orig_mods.len());

        for (rust_mod, orig_mod) in inv.mods.iter().zip(orig_mods.iter()) {
            assert_eq!(rust_mod.name, orig_mod["name"].as_str().unwrap());
            assert_eq!(rust_mod.raw_name, orig_mod["rawName"].as_str().unwrap());
            assert_eq!(rust_mod.mod_type, orig_mod["type"].as_str().unwrap());
            assert_eq!(
                rust_mod.compatibility,
                orig_mod["compatibility"].as_str().unwrap()
            );
            assert_eq!(rust_mod.disabled, orig_mod["disabled"].as_bool().unwrap());
            assert_eq!(
                rust_mod.disable_auto_update,
                orig_mod["disableAutoUpdate"].as_bool()
            );
            assert_eq!(
                rust_mod.is_core_module,
                orig_mod["isCoreModule"].as_bool().unwrap()
            );
            assert_eq!(&rust_mod.author, &orig_mod["author"]);
            assert_eq!(&rust_mod.description, &orig_mod["description"]);
            assert_eq!(&rust_mod.version, &orig_mod["version"]);
            assert_eq!(
                &Value::Object(rust_mod.options.clone()),
                &orig_mod["options"]
            );
            assert_eq!(
                &Value::Object(rust_mod.packets.clone()),
                &orig_mod["packets"]
            );

            let orig_deps: Vec<String> = orig_mod["dependencies"]
                .as_array()
                .unwrap()
                .iter()
                .map(|v| v.as_str().unwrap().to_string())
                .collect();
            assert_eq!(rust_mod.dependencies, orig_deps);

            let orig_conflicts: Vec<String> = orig_mod["conflicts"]
                .as_array()
                .unwrap()
                .iter()
                .map(|v| v.as_str().unwrap().to_string())
                .collect();
            assert_eq!(rust_mod.conflicts, orig_conflicts);
        }

        // Verify load order puts command and tera-game-state first
        assert_eq!(inv.load_order.len(), 41);
        assert_eq!(inv.load_order[0], "command");
        assert_eq!(inv.load_order[1], "tera-game-state");
    }

    #[test]
    fn test_load_order_dependency_and_conflict_resolution() {
        let make_mod = |name: &str, deps: Vec<&str>, conflicts: Vec<&str>| ModInfo {
            name: name.to_lowercase(),
            raw_name: name.to_string(),
            path: String::new(),
            keywords: vec!["network".to_string()],
            author: Value::Null,
            description: Value::Null,
            version: Value::Null,
            donation_url: Value::Null,
            options: serde_json::Map::new(),
            drm_key: Value::Null,
            readme_path: None,
            support_url: Value::Null,
            disabled: false,
            disable_auto_update: Some(false),
            dependencies: deps.into_iter().map(|s| s.to_string()).collect(),
            conflicts: conflicts.into_iter().map(|s| s.to_string()).collect(),
            packets: serde_json::Map::new(),
            mod_type: "regular".to_string(),
            compatibility: "compatible".to_string(),
            is_core_module: is_core_module_name(name),
        };

        let mods = vec![
            make_mod("consumer-a", vec!["missing-dep"], vec![]),
            make_mod("command", vec![], vec![]),
            make_mod("mod-conflict", vec![], vec!["library"]),
            make_mod("library", vec![], vec![]),
            make_mod("tera-game-state", vec![], vec![]),
        ];

        let res = resolve_load_order(&mods);
        assert_eq!(res.missing_dependency_errors.len(), 1);
        assert_eq!(
            res.missing_dependency_errors[0],
            ("consumer-a".to_string(), "missing-dep".to_string())
        );
        assert_eq!(res.conflict_errors.len(), 1);
        assert_eq!(
            res.conflict_errors[0],
            ("mod-conflict".to_string(), "library".to_string())
        );
        assert_eq!(
            res.load_order,
            vec![
                "command".to_string(),
                "tera-game-state".to_string(),
                "library".to_string()
            ]
        );
    }

    #[test]
    fn test_toggle_load_preserves_legacy_configuration() {
        let tmp_dir = std::env::temp_dir().join(format!("ttb_toggle_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp_dir);
        let mod_dir = tmp_dir.join("sample-mod");
        fs::create_dir_all(&mod_dir).unwrap();
        fs::write(
            mod_dir.join("module.json"),
            r#"{"name":"sample-mod","disableAutoUpdate":false,"disabled":false}"#,
        )
        .unwrap();
        fs::write(
            mod_dir.join("config.json"),
            r#"{"version":1,"data":{"fov":90}}"#,
        )
        .unwrap();

        let mut info = load_module_info(&tmp_dir, "sample-mod").unwrap();
        assert!(!info.disabled);
        assert_eq!(info.disable_auto_update, Some(false));

        toggle_load(&mut info).unwrap();
        assert!(info.disabled);
        let reloaded = load_module_info(&tmp_dir, "sample-mod").unwrap();
        assert!(reloaded.disabled);
        assert_eq!(reloaded.disable_auto_update, Some(false));

        // Ensure mod's own config.json was untouched
        let mod_settings = fs::read_to_string(mod_dir.join("config.json")).unwrap();
        assert_eq!(mod_settings, r#"{"version":1,"data":{"fov":90}}"#);

        let _ = fs::remove_dir_all(&tmp_dir);
    }

    #[test]
    fn test_protocol_catalog_loads_bundled_and_custom_definitions_and_maps() {
        let Some(data_dir) = crate::test_env::reference_path("data") else {
            return;
        };
        let catalog = ProtocolCatalog::load(&data_dir, "pc", 100)
            .expect("ProtocolCatalog::load should succeed");

        assert_eq!(
            catalog.bundled_opcode_maps.len(),
            5,
            "Expected 5 bundled opcode maps in data.json"
        );
        assert_eq!(
            catalog.bundled_def_count, 857,
            "Expected 857 bundled text .def definitions"
        );
        assert_eq!(
            catalog.bundled_js_def_count, 1,
            "Expected 1 bundled .js definition (C_CHANGE_EQUIP_PRESET.1.js)"
        );
        assert_eq!(
            catalog.custom_def_count, 3,
            "Expected 3 custom card definitions in data/definitions"
        );
        assert!(
            catalog.custom_opcode_maps.contains_key("381290"),
            "Expected custom protocol.381290.map"
        );

        // Check executable JS definition
        let equip_def = catalog
            .resolve_definition("C_CHANGE_EQUIP_PRESET", Some(1))
            .expect("C_CHANGE_EQUIP_PRESET.1 must resolve");
        assert_eq!(equip_def.def_type, "js");
        assert!(!equip_def.is_custom);

        // Check custom card definitions
        for card_msg in [
            "C_ACTIVATE_CARD_COMBINE_LIST",
            "C_CHANGE_CARD_PRESET",
            "C_DEACTIVATE_CARD_COMBINE_LIST",
        ] {
            let def = catalog
                .resolve_definition(card_msg, Some(1))
                .unwrap_or_else(|_| panic!("{} must resolve", card_msg));
            assert!(def.is_custom);
            assert_eq!(def.def_type, "def");
        }

        // Check opcode map merge precedence (base map wins on duplicate opcode names)
        let mut test_cat = catalog.clone();
        test_cat
            .custom_opcode_maps
            .entry("381290".to_string())
            .or_default()
            .insert("TEST_DUP_OPCODE".to_string(), 11111);
        test_cat
            .bundled_opcode_maps
            .entry("381290".to_string())
            .or_default()
            .insert("TEST_DUP_OPCODE".to_string(), 22222);
        let merged = test_cat.merged_opcode_map("381290");
        assert_eq!(merged.get("TEST_DUP_OPCODE"), Some(&22222));
    }

    #[test]
    fn test_glass_theme_transparency_mapping() {
        let temporary = tempfile::tempdir().unwrap();
        let mut settings = CustomUiSettings::default();
        settings.appearance.theme_color = Some("#000000".into());
        settings.appearance.transparency = 37;
        save_custom_ui_settings(temporary.path(), &settings).unwrap();
        let ui_settings = load_custom_ui_settings(temporary.path());
        assert_eq!(
            ui_settings.appearance.theme_color,
            Some("#000000".to_string())
        );
        assert_eq!(ui_settings.appearance.transparency, 37);
        assert!((ui_settings.appearance.background_alpha() - 0.63).abs() < 1e-5);
        assert_eq!(ui_settings.appearance.rgb_color(true), (0, 0, 0));
    }

    #[test]
    fn test_unload_order_and_bigint_settings_envelope() {
        let Some(baseline_dir) = crate::test_env::reference_dir() else {
            return;
        };
        let inv = build_inventory(&baseline_dir).expect("build_inventory should succeed");
        let res = resolve_load_order(&inv.mods);
        assert_eq!(res.load_order[0], "command");
        assert_eq!(res.load_order[1], "tera-game-state");
        assert_eq!(res.unload_order.len(), res.load_order.len());
        // Unload order puts non-core mods first and core mods last
        let n = res.unload_order.len();
        assert_eq!(res.unload_order[n - 2], "command");
        assert_eq!(res.unload_order[n - 1], "tera-game-state");

        // BigInt envelope roundtrip & atomic save
        let tmp_dir = std::env::temp_dir().join(format!("ttb_bigint_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp_dir);
        let mod_dir = tmp_dir.join("sample-mod");
        fs::create_dir_all(&mod_dir).unwrap();
        fs::write(
            mod_dir.join("module.json"),
            r#"{"name":"sample-mod","options":{"settingsVersion":"1.0","settingsFile":"mod-settings.json"}}"#,
        )
        .unwrap();
        let mod_info = load_module_info(&tmp_dir, "sample-mod").unwrap();

        let env_in = ModSettingsEnvelope {
            version: Value::from("1.0"),
            data: serde_json::json!({
                "playerGameId": ModSettingsEnvelope::encode_bigint_i64(72057594037927939),
                "fov": 90
            }),
        };
        save_mod_settings_envelope_atomic(&mod_info, &env_in).unwrap();
        let loaded = load_mod_settings_envelope(&mod_info)
            .unwrap()
            .expect("settings file should exist");
        assert_eq!(loaded.version, Value::from("1.0"));
        let decoded_id =
            ModSettingsEnvelope::decode_bigint_i64(&loaded.data["playerGameId"]).unwrap();
        assert_eq!(decoded_id, 72057594037927939);
        let _ = fs::remove_dir_all(&tmp_dir);
    }

    #[test]
    fn test_compile_all_bundled_and_custom_definitions() {
        use base64::Engine as _;
        let Some(data_dir) = crate::test_env::reference_path("data") else {
            return;
        };
        let data_json_raw = fs::read_to_string(data_dir.join("data.json")).unwrap();
        let data_json: Value = serde_json::from_str(&data_json_raw).unwrap();
        let protocol_map = data_json["protocol"].as_object().unwrap();

        let mut compiled_def_count = 0usize;
        let mut compiled_js_count = 0usize;
        let mut non_empty_field_defs = 0usize;
        for (filename, content_val) in protocol_map {
            let parsed = parse_definition_filename(filename)
                .unwrap_or_else(|| panic!("Failed to parse filename {}", filename));
            if parsed.def_type == "js" {
                assert_eq!(parsed.name, "C_CHANGE_EQUIP_PRESET");
                assert_eq!(parsed.version, 1);
                compiled_js_count += 1;
            } else {
                let b64_str = content_val.as_str().unwrap();
                let decoded_bytes = base64::engine::general_purpose::STANDARD
                    .decode(b64_str)
                    .unwrap();
                let raw_text = String::from_utf8(decoded_bytes).unwrap();
                let compiled = compile_def_str(&raw_text, false)
                    .unwrap_or_else(|e| panic!("Failed to compile {}: {}", filename, e));
                if let CompiledDefinition::Standard { ref fields, .. } = compiled {
                    if !fields.is_empty() {
                        non_empty_field_defs += 1;
                    }
                }
                compiled_def_count += 1;
            }
        }
        assert_eq!(compiled_def_count, 857);
        assert_eq!(compiled_js_count, 1);
        assert!(
            non_empty_field_defs > 700,
            "Expected >700 non-empty compiled .def files, got {}",
            non_empty_field_defs
        );

        // Compile the 3 custom definitions as well
        let custom_dir = data_dir.join("definitions");
        let mut custom_compiled = 0usize;
        for entry in fs::read_dir(&custom_dir).unwrap() {
            let entry = entry.unwrap();
            let fname = entry.file_name().to_string_lossy().to_string();
            if let Some(parsed) = parse_definition_filename(&fname) {
                if parsed.def_type == "def" {
                    let raw_text = fs::read_to_string(entry.path()).unwrap();
                    let _compiled = compile_def_str(&raw_text, false)
                        .unwrap_or_else(|e| panic!("Failed to compile custom {}: {}", fname, e));
                    custom_compiled += 1;
                }
            }
        }
        assert_eq!(custom_compiled, 3);
    }

    #[test]
    fn test_codec_roundtrip_primitives_arrays_objects_and_change_equip_preset() {
        use std::collections::BTreeMap;

        // 1. Complex .def with strings, arrays, nested object, vec3, angle, skillid, customize, bytes
        let def_str = r#"
uint64 gameId
vec3   loc
angle  w
skillid skill
customize appearance
object info
- uint32 level
- string title
string name
bytes  payload
array  items
- uint32 dbid
- string label
- array  tags
- - uint16 tagId
array<string> notes
"#;
        let compiled = compile_def_str(def_str, false).unwrap();
        let mut obj = BTreeMap::new();
        obj.insert(
            "gameId".to_string(),
            FieldValue::UInt64(0x0102_0304_0506_0708),
        );
        obj.insert(
            "loc".to_string(),
            FieldValue::Vec3(Vec3::new(123.5, -456.25, 789.0)),
        );
        obj.insert(
            "w".to_string(),
            FieldValue::Angle(std::f64::consts::FRAC_PI_2),
        );
        obj.insert(
            "skill".to_string(),
            FieldValue::SkillId(SkillId {
                npc: false,
                kind: 1,
                hunting_zone_id: 0,
                id: 1101,
                has_unk: false,
                reserved: 0,
            }),
        );
        obj.insert(
            "appearance".to_string(),
            FieldValue::Customize(Customize::from_u64(0x1122_3344_5566_7788)),
        );
        obj.insert("name".to_string(), FieldValue::String("Asura".to_string()));
        obj.insert(
            "payload".to_string(),
            FieldValue::Bytes(vec![0xDE, 0xAD, 0xBE, 0xEF]),
        );

        let mut info_obj = BTreeMap::new();
        info_obj.insert("level".to_string(), FieldValue::UInt32(70));
        info_obj.insert(
            "title".to_string(),
            FieldValue::String("Shining".to_string()),
        );
        obj.insert("info".to_string(), FieldValue::Object(info_obj));

        let mut item1 = BTreeMap::new();
        item1.insert("dbid".to_string(), FieldValue::UInt32(99911));
        item1.insert("label".to_string(), FieldValue::String("Sword".to_string()));
        let mut tag1 = BTreeMap::new();
        tag1.insert("tagId".to_string(), FieldValue::UInt16(7));
        let mut tag2 = BTreeMap::new();
        tag2.insert("tagId".to_string(), FieldValue::UInt16(42));
        item1.insert(
            "tags".to_string(),
            FieldValue::Array(vec![FieldValue::Object(tag1), FieldValue::Object(tag2)]),
        );
        obj.insert(
            "items".to_string(),
            FieldValue::Array(vec![FieldValue::Object(item1)]),
        );
        obj.insert(
            "notes".to_string(),
            FieldValue::Array(vec![
                FieldValue::String("alpha".to_string()),
                FieldValue::String("beta".to_string()),
            ]),
        );

        let raw_packet = compiled.write(45678, &obj).unwrap();
        let parsed = compiled.parse(&raw_packet).unwrap();
        assert_eq!(
            parsed.get("gameId"),
            Some(&FieldValue::UInt64(0x0102_0304_0506_0708))
        );
        assert_eq!(
            parsed.get("name"),
            Some(&FieldValue::String("Asura".to_string()))
        );
        assert_eq!(
            parsed.get("payload"),
            Some(&FieldValue::Bytes(vec![0xDE, 0xAD, 0xBE, 0xEF]))
        );
        let reserialized = compiled.write(45678, &parsed).unwrap();
        assert_eq!(raw_packet, reserialized);

        // 2. C_CHANGE_EQUIP_PRESET.1 interleaved array roundtrip
        let preset_def = CompiledDefinition::ChangeEquipPreset1 { has_padding: false };
        let mut preset_obj = BTreeMap::new();
        preset_obj.insert("gameId".to_string(), FieldValue::UInt64(72057594037927939));
        let mut eq1 = BTreeMap::new();
        eq1.insert("slot".to_string(), FieldValue::UInt32(1));
        eq1.insert("dbid".to_string(), FieldValue::UInt64(111111));
        eq1.insert("passivitySet".to_string(), FieldValue::UInt32(0));
        let mut eq2 = BTreeMap::new();
        eq2.insert("slot".to_string(), FieldValue::UInt32(3));
        eq2.insert("dbid".to_string(), FieldValue::UInt64(222222));
        eq2.insert("passivitySet".to_string(), FieldValue::UInt32(2));
        preset_obj.insert(
            "items".to_string(),
            FieldValue::Array(vec![FieldValue::Object(eq1), FieldValue::Object(eq2)]),
        );
        let mut cr1 = BTreeMap::new();
        cr1.insert("slot".to_string(), FieldValue::UInt32(1));
        cr1.insert("id".to_string(), FieldValue::UInt32(555555));
        preset_obj.insert(
            "crystals".to_string(),
            FieldValue::Array(vec![FieldValue::Object(cr1)]),
        );

        let preset_bytes = preset_def.write(30001, &preset_obj).unwrap();
        let preset_parsed = preset_def.parse(&preset_bytes).unwrap();
        assert_eq!(preset_parsed, preset_obj);

        // 3. System message parse & build roundtrip
        let mut code_to_name = BTreeMap::new();
        code_to_name.insert(888u16, "SMT_TEST_MSG".to_string());
        let mut name_to_code = BTreeMap::new();
        name_to_code.insert("SMT_TEST_MSG".to_string(), 888u16);

        let sys_msg = "@888\x0bitem\x0b@item:12345\x0bplayer\x0bAsura";
        let parsed_sys = parse_system_message(sys_msg, &code_to_name).unwrap();
        assert_eq!(parsed_sys.id, "SMT_TEST_MSG");
        assert_eq!(
            parsed_sys.tokens.get("player").map(String::as_str),
            Some("Asura")
        );
        assert_eq!(
            parsed_sys.tokens.get("item").map(String::as_str),
            Some("@item:12345")
        );
        let rebuilt =
            build_system_message(&parsed_sys.id, &parsed_sys.tokens, &name_to_code).unwrap();
        assert_eq!(rebuilt, sys_msg);
    }

    #[test]
    fn test_crypto_packet_buffer_integrity_and_padding() {
        // 1. Sha0 + Session clone & roundtrip
        let mut sess_enc = Session::new(381290, 100);
        sess_enc.client_keys[0] = [0x11u8; 128];
        sess_enc.client_keys[1] = [0x22u8; 128];
        sess_enc.server_keys[0] = [0x33u8; 128];
        sess_enc.server_keys[1] = [0x44u8; 128];
        sess_enc.init();
        let mut sess_dec = sess_enc.clone_keys();

        let original_payload =
            b"Hello TERA Native Rust Session Stream Cipher Verification 1234567890!";
        let mut buf = original_payload.to_vec();
        sess_enc.apply_to_client(&mut buf);
        assert_ne!(&buf[..], &original_payload[..]);
        sess_dec.apply_from_server(&mut buf);
        assert_eq!(&buf[..], &original_payload[..]);

        // 2. PacketBuffer fragmented 1-byte and coalesced multi-packet reads
        let mut pkt1 = vec![16, 0, 0x10, 0x27, 0, 0, 0, 0, 0, 0, 0, 0, 1, 2, 3, 4];
        let mut pkt2 = vec![14, 0, 0x11, 0x27, 0, 0, 0, 0, 0, 0, 0, 0, 9, 8];
        let mut stream = Vec::new();
        stream.extend_from_slice(&pkt1);
        stream.extend_from_slice(&pkt2);

        let mut pbuf = PacketBuffer::new();
        let mut out = Vec::new();
        for b in &stream[..5] {
            pbuf.write(std::slice::from_ref(b)).unwrap();
            while let Some(p) = pbuf.read() {
                out.push(p);
            }
        }
        assert!(out.is_empty());
        pbuf.write(&stream[5..]).unwrap();
        while let Some(p) = pbuf.read() {
            out.push(p);
        }
        assert_eq!(out.len(), 2);
        assert_eq!(out[0], pkt1);
        assert_eq!(out[1], pkt2);

        // 3. PacketIntegrity calc / apply / validate
        let mut integrity = PacketIntegrity::new(Some(0x1234));
        integrity.apply(&mut pkt1, 10000);
        assert!(integrity.validate(&pkt1));
        let mut corrupt = pkt1.clone();
        corrupt[12] ^= 1;
        assert!(!integrity.validate(&corrupt));
        integrity.apply(&mut pkt2, 10001);
        assert!(integrity.validate(&pkt2));
        assert_eq!(&pkt1[4..8], &[1, 0, 0, 0]);
        assert_eq!(&pkt2[4..8], &[1, 0, 0, 0]);

        // 4. PaddingTable from baseline padding.json
        let Some(padding_path) = crate::test_env::reference_path(
            "node_modules/tera-network-proxy/lib/connection/integrity/data/padding.json",
        ) else {
            return;
        };
        let ptable = PaddingTable::load_from_file(&padding_path).unwrap();
        assert!(ptable.has_padding(367405, "C_PRESS_SKILL"));
        assert!(!ptable.has_padding(367405, "S_LOGIN"));
    }

    #[test]
    fn test_dispatch_hook_ordering_modification_silencing_and_reentrant_write() {
        use std::collections::BTreeMap;
        use std::sync::{Arc, Mutex};

        let Some(data_dir) = crate::test_env::reference_path("data") else {
            return;
        };
        let catalog = Arc::new(ProtocolCatalog::load(&data_dir, "pc", 100).unwrap());
        let padding_table = Arc::new(PaddingTable::default());
        let mut dispatch = Dispatch::new(
            Arc::clone(&catalog),
            padding_table,
            376012,
            100,
            2,
            "pc",
            false,
        );

        let trace = Arc::new(Mutex::new(Vec::<String>::new()));

        // Global raw hook with order -10
        {
            let trace = Arc::clone(&trace);
            dispatch
                .hook_raw(
                    "test-mod",
                    "*",
                    HookOptions {
                        order: -10.0,
                        filter: HookFilter::default(),
                        once: false,
                    },
                    move |_disp, _code, _data, _incoming, _fake, _meta| {
                        trace.lock().unwrap().push("global-early".to_string());
                        RawHookOutcome::Pass
                    },
                )
                .unwrap();
        }

        // Order 0 hook on C_CHECK_VERSION.1 that modifies `version` array and triggers a nested synchronous write_message("S_PING", Some(1))
        {
            let trace = Arc::clone(&trace);
            dispatch
                .hook_parsed(
                    "test-mod",
                    "C_CHECK_VERSION",
                    Some(1),
                    HookOptions {
                        order: 0.0,
                        filter: HookFilter::default(),
                        once: false,
                    },
                    move |disp, ev, _fake, _meta| {
                        let count = ev
                            .get("version")
                            .and_then(|v| match v {
                                FieldValue::Array(a) => Some(a.len()),
                                _ => None,
                            })
                            .unwrap_or(0);
                        trace
                            .lock()
                            .unwrap()
                            .push(format!("parsed-order-0:len={}", count));
                        let mut item = BTreeMap::new();
                        item.insert("index".to_string(), FieldValue::UInt32(0));
                        item.insert("value".to_string(), FieldValue::UInt32(381290));
                        ev.insert(
                            "version".to_string(),
                            FieldValue::Array(vec![FieldValue::Object(item)]),
                        );

                        // Re-entrant synchronous write
                        let resp = BTreeMap::new();
                        disp.write_message(false, "S_PING", Some(1), &resp).unwrap();
                        ParsedHookOutcome::Modified
                    },
                )
                .unwrap();
        }

        // Order 10 hook that observes modified `version` len == 1
        {
            let trace = Arc::clone(&trace);
            dispatch
                .hook_parsed(
                    "test-mod",
                    "C_CHECK_VERSION",
                    Some(1),
                    HookOptions {
                        order: 10.0,
                        filter: HookFilter::default(),
                        once: false,
                    },
                    move |_disp, ev, _fake, meta| {
                        let count = ev
                            .get("version")
                            .and_then(|v| match v {
                                FieldValue::Array(a) => Some(a.len()),
                                _ => None,
                            })
                            .unwrap_or(0);
                        trace.lock().unwrap().push(format!(
                            "parsed-order-10:len={}:modified={}",
                            count, meta.modified
                        ));
                        ParsedHookOutcome::Pass
                    },
                )
                .unwrap();
        }

        // Hook on S_PING (fake=Some(true)) to observe the synchronous nested write
        {
            let trace = Arc::clone(&trace);
            dispatch
                .hook_parsed(
                    "test-mod",
                    "S_PING",
                    Some(1),
                    HookOptions {
                        order: 0.0,
                        filter: HookFilter {
                            fake: Some(true),
                            incoming: Some(true),
                            modified: None,
                            silenced: None,
                        },
                        once: false,
                    },
                    move |_disp, _ev, fake, _meta| {
                        trace
                            .lock()
                            .unwrap()
                            .push(format!("nested-s-ping-fake:{}", fake));
                        ParsedHookOutcome::Pass
                    },
                )
                .unwrap();
        }

        let mut init_msg = BTreeMap::new();
        init_msg.insert("version".to_string(), FieldValue::Array(vec![]));
        let raw_msg = dispatch
            .write_packet_bytes("C_CHECK_VERSION", Some(1), &init_msg)
            .unwrap();

        let result_pkt = dispatch
            .handle(raw_msg, false, false)
            .unwrap()
            .expect("C_CHECK_VERSION should not be silenced");
        let decoded_after = dispatch
            .parse_packet("C_CHECK_VERSION", Some(1), &result_pkt)
            .unwrap();
        let after_len = match decoded_after.get("version") {
            Some(FieldValue::Array(a)) => a.len(),
            _ => 0,
        };
        assert_eq!(after_len, 1);

        let events = trace.lock().unwrap().clone();
        assert_eq!(
            events,
            vec![
                "global-early".to_string(),
                "parsed-order-0:len=0".to_string(),
                "nested-s-ping-fake:true".to_string(),
                "parsed-order-10:len=1:modified=true".to_string(),
            ]
        );
        assert_eq!(dispatch.emitted_packets.len(), 1);
        assert!(!dispatch.emitted_packets[0].outgoing);
        assert!(dispatch.emitted_packets[0].fake);
    }

    #[test]
    fn test_proxy_connection_handshake_and_native_client_interface_codec() {
        use std::sync::Arc;

        let Some(data_dir) = crate::test_env::reference_path("data") else {
            return;
        };
        let catalog = Arc::new(ProtocolCatalog::load(&data_dir, "pc", 100).unwrap());
        let padding_table = Arc::new(PaddingTable::default());
        let mut conn = ProxyConnection::new(catalog, padding_table, 381290, 100, 2, "pc", false);

        assert_eq!(conn.state, -1);
        // Step -1 -> 0: Server sends 4-byte Magic 1
        conn.on_server_data(&[1, 0, 0, 0]).unwrap();
        assert_eq!(conn.state, 0);
        assert_eq!(conn.to_client_bytes, vec![1, 0, 0, 0]);
        conn.to_client_bytes.clear();

        // Step 0 -> 1: Client key1 (128 bytes) + Server key1 (128 bytes)
        conn.on_client_data(&[0x11; 128]).unwrap();
        assert_eq!(conn.to_server_bytes.len(), 128);
        conn.to_server_bytes.clear();
        conn.on_server_data(&[0x22; 128]).unwrap();
        assert_eq!(conn.state, 1);
        assert_eq!(conn.to_client_bytes.len(), 128);
        conn.to_client_bytes.clear();

        // Step 1 -> 2: Client key2 (128 bytes) + Server key2 (128 bytes)
        conn.on_client_data(&[0x33; 128]).unwrap();
        assert_eq!(conn.to_server_bytes.len(), 128);
        conn.to_server_bytes.clear();
        conn.on_server_data(&[0x44; 128]).unwrap();
        assert_eq!(conn.state, 2);
        assert_eq!(conn.to_client_bytes.len(), 128);
        conn.to_client_bytes.clear();

        // NullTerminatedJsonCodec roundtrip
        let mut codec = NullTerminatedJsonCodec::new();
        let mut wire = Vec::new();
        wire.extend_from_slice(&NullTerminatedJsonCodec::encode(
            "ready",
            serde_json::json!(true),
        ));
        wire.extend_from_slice(&NullTerminatedJsonCodec::encode(
            "info",
            serde_json::json!({"pid": 1234, "arch": "x64"}),
        ));
        let msgs = codec.feed(&wire);
        assert_eq!(msgs.len(), 2);
        let msg0 = msgs[0].as_ref().unwrap();
        let msg1 = msgs[1].as_ref().unwrap();
        assert_eq!(msg0["command"], "ready");
        assert_eq!(msg1["data"]["arch"], "x64");
    }
}
