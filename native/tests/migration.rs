use std::{collections::BTreeMap, fs, sync::Arc};
use toolbox_core::{Dispatch, FieldValue, PacketIntegrity, PaddingTable, ProtocolCatalog};

#[test]
fn packet_inspection_metadata_follows_dynamic_versions_without_leaking_definitions_across_sessions()
{
    let catalog = Arc::new(ProtocolCatalog::default());
    let padding = Arc::new(PaddingTable::default());
    let mut first = Dispatch::new(catalog.clone(), padding.clone(), 1, 100, 0, "pc", false);
    let mut second = Dispatch::new(catalog, padding, 1, 100, 0, "pc", false);
    for dispatch in [&mut first, &mut second] {
        dispatch.add_opcode("EVENT", 7);
    }
    assert!(first.resolve_message(7).is_err());
    first
        .add_definition("EVENT", 1, "uint32 first", false)
        .unwrap();
    first
        .add_definition("EVENT", 2, "uint64 second", false)
        .unwrap();
    assert_eq!(first.resolve_message(7).unwrap(), ("EVENT".into(), 2));
    assert_eq!(first.definition_source("EVENT", 1).unwrap(), "uint32 first");
    assert!(first.definition_readable("EVENT", 2).unwrap());
    assert!(!first
        .add_definition("EVENT", 1, "uint32 ignored", false)
        .unwrap());
    assert_eq!(first.definition_source("EVENT", 1).unwrap(), "uint32 first");
    first
        .add_definition("EVENT", 1, "uint32 replacement", true)
        .unwrap();
    assert_eq!(
        first.definition_source("EVENT", 1).unwrap(),
        "uint32 replacement"
    );
    assert_eq!(first.resolve_message(7).unwrap().1, 2);
    assert!(second.resolve_message(7).is_err());
    assert!(second.definition_source("EVENT", 1).is_err());
    assert!(first.parse_packet("EVENT", Some(2), &[4, 0, 7, 0]).is_err());
    assert_eq!(first.resolve_message(7).unwrap().0, "EVENT");
}

#[test]
fn signed_login_checksum_seed_matches_the_original_javascript_writer() {
    for (seed, expected) in [
        (-1, "100034120100000014a4000009080706"),
        (-123456789, "10003412010000000000000009080706"),
        (-2147483648, "10003412010000007537008009080706"),
        (2147483647, "1000341201000000446e008009080706"),
    ] {
        let mut packet = vec![16, 0, 52, 18, 0, 0, 0, 0, 0, 0, 0, 0, 9, 8, 7, 6];
        PacketIntegrity::new_signed(Some(seed)).apply(&mut packet, 0x1234);
        assert_eq!(
            packet
                .iter()
                .map(|byte| format!("{byte:02x}"))
                .collect::<String>(),
            expected
        );
    }
    let temp = tempfile::tempdir().unwrap();
    fs::create_dir(temp.path().join("definitions")).unwrap();
    fs::write(
        temp.path().join("data.json"),
        r#"{"maps":{"1":{"S_LOGIN_ACCOUNT_INFO":1,"C_TEST":2}}}"#,
    )
    .unwrap();
    fs::write(
        temp.path().join("definitions/S_LOGIN_ACCOUNT_INFO.3.def"),
        "int32 antiCheatChecksumSeed",
    )
    .unwrap();
    fs::write(temp.path().join("definitions/C_TEST.1.def"), "uint32 value").unwrap();
    let catalog = Arc::new(ProtocolCatalog::load(temp.path(), "pc", 100).unwrap());
    let padding = Arc::new(PaddingTable::from_json_str(r#"{"1":["C_TEST"]}"#).unwrap());
    let mut dispatch = Dispatch::new(catalog, padding, 1, 100, 0, "pc", true);
    let seed = BTreeMap::from([("antiCheatChecksumSeed".into(), FieldValue::Int32(-1))]);
    let login = dispatch
        .write_packet_bytes("S_LOGIN_ACCOUNT_INFO", Some(3), &seed)
        .unwrap();
    dispatch.handle(login, true, false).unwrap();
    let event = BTreeMap::from([("value".into(), FieldValue::UInt32(42))]);
    let mut expected = dispatch
        .write_packet_bytes("C_TEST", Some(1), &event)
        .unwrap();
    PacketIntegrity::new_signed(Some(-1)).apply(&mut expected, 2);
    dispatch
        .write_message(true, "C_TEST", Some(1), &event)
        .unwrap();
    assert_eq!(dispatch.emitted_packets[0].data, expected);
}

#[test]
fn known_camera_import_preserves_custom_settings_and_recognizes_source_without_a_js_runtime() {
    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("legacy");
    let module = source.join("mods/camera-control");
    fs::create_dir_all(&module).unwrap();
    // Only development import verification reads the preserved source fixture.
    // The resulting runtime profile contains no JS or Node installation.
    let Some(reference) = toolbox_native::test_env::reference_path("mods/camera-control") else {
        return;
    };
    for name in [
        "module.json",
        "index.js",
        "settings_migrator.js",
        "settings_structure.js",
    ] {
        fs::copy(reference.join(name), module.join(name)).unwrap();
    }
    fs::write(module.join("config.json"),r#"{"version":2,"rootCustom":"keep","data":{"shakeEnabled":false,"shakePower":2,"shakeSpeed":3,"fovEnabled":true,"fovValue":92,"distanceEnabled":false,"distanceValue":170,"extra":"BI/-9007199254740993"}}"#).unwrap();
    fs::write(
        module.join("LICENSE"),
        "Fixture license must survive import",
    )
    .unwrap();
    fs::write(module.join(".gitignore"), "node_modules/\n").unwrap();
    fs::create_dir_all(source.join("data")).unwrap();
    fs::write(
        source.join("data/data.json"),
        r#"{"maps":{"1":{"S_PING":1}},"protocol":{}}"#,
    )
    .unwrap();
    let padding = source.join("node_modules/tera-network-proxy/lib/connection/integrity/data");
    fs::create_dir_all(&padding).unwrap();
    fs::write(padding.join("padding.json"), "{}").unwrap();
    let destination = temp.path().join("native");
    toolbox_native::import::import_profile(&source, &destination, 1, 100, 0).unwrap();
    let profile = toolbox_native::profile::Profile::load(&destination).unwrap();
    assert!(profile.camera_enabled);
    assert_eq!(profile.modules[0].implementation, "native-fixture");
    profile.ensure_startable().unwrap();
    assert_eq!(
        fs::read_to_string(destination.join("modules/camera-control/LICENSE")).unwrap(),
        "Fixture license must survive import"
    );
    assert!(!destination
        .join("modules/camera-control/.gitignore")
        .exists());
    let settings =
        toolbox_native::camera::CameraStore::load(&destination.join("camera-control.json"))
            .unwrap();
    assert_eq!(settings.snapshot().1["fovValue"], 92);
    assert_eq!(settings.snapshot().1["extra"], "BI/-9007199254740993");
    assert!(!destination.join("node_modules").exists());
    assert!(!destination.join("modules/camera-control/index.js").exists());
}
