use serde_json::Value;
use std::{fs, path::Path};
use toolbox_native::{import::import_profile, profile::Profile};
fn copy_tree(source: &Path, destination: &Path) {
    fs::create_dir_all(destination).unwrap();
    for entry in fs::read_dir(source).unwrap() {
        let entry = entry.unwrap();
        if entry.path().is_dir() {
            copy_tree(&entry.path(), &destination.join(entry.file_name()));
        } else {
            fs::copy(entry.path(), destination.join(entry.file_name())).unwrap();
        }
    }
}
#[test]
fn native_logger_import_drops_all_web_runtime_trees_preserves_settings_logs_and_rejects_unknown_revisions(
) {
    let temporary = tempfile::tempdir().unwrap();
    let source = temporary.path().join("legacy");
    let module = source.join("mods/packet-logger");
    let Some(logger_src) =
        toolbox_native::test_env::reference_path("mods/packet-logger-master")
    else {
        return;
    };
    copy_tree(&logger_src, &module);
    fs::create_dir_all(source.join("data")).unwrap();
    fs::write(
        source.join("data/data.json"),
        r#"{"maps":{"1":{"PING":1}}}"#,
    )
    .unwrap();
    let padding = source.join("node_modules/tera-network-proxy/lib/connection/integrity/data");
    fs::create_dir_all(&padding).unwrap();
    fs::write(padding.join("padding.json"), "{}").unwrap();
    fs::create_dir_all(module.join("logs")).unwrap();
    let Some(reference) =
        toolbox_native::test_env::docs_json("native-logger-format-reference.json")
    else {
        return;
    };
    let text = reference["cases"][2]["hex"].as_str().unwrap();
    let bytes: Vec<_> = (0..text.len())
        .step_by(2)
        .map(|at| u8::from_str_radix(&text[at..at + 2], 16).unwrap())
        .collect();
    fs::write(module.join("logs/existing.bin"), &bytes).unwrap();
    fs::write(module.join("savedData.json"),r#"{"savedFilters":{"custom":{"allowlist":["S_PING"],"blocklist":[]}},"extra":"preserved"}"#).unwrap();
    let destination = temporary.path().join("native");
    let imported = import_profile(&source, &destination, 1, 100, 0).unwrap();
    assert!(!imported.source_changed);
    assert_eq!(
        Profile::load(&destination).unwrap().modules[0].implementation,
        "native-fixture"
    );
    let root = destination.join("modules/packet-logger");
    for path in [
        "build",
        "src",
        "node_modules",
        "index.js",
        "lib/logSave.js",
        "lib/packetLog_generated.js",
    ] {
        assert!(
            !root.join(path).exists(),
            "Obsolete logger runtime survived: {path}"
        );
    }
    assert!(root.join("LICENSE").is_file());
    assert!(root.join("lib/packetLog.fbs").is_file());
    assert_eq!(fs::read(root.join("logs/existing.bin")).unwrap(), bytes);
    let data: Value =
        serde_json::from_slice(&fs::read(root.join("savedData.json")).unwrap()).unwrap();
    assert_eq!(data["extra"], "preserved");
    assert_eq!(
        imported.modules[0]
            .files
            .iter()
            .filter(|file| file.disposition == "retired-web-runtime")
            .count(),
        718
    );
    // Modified or new files in replaced trees are explicit blockers, including
    // data/config content that can alter old web behavior without changing JS.
    fs::write(module.join("build/index.html"), "customized UI").unwrap();
    let rejected = temporary.path().join("changed");
    import_profile(&source, &rejected, 1, 100, 0).unwrap();
    assert_eq!(
        Profile::load(&rejected).unwrap().modules[0].implementation,
        "needs-porting"
    );
    assert!(!rejected.join("modules/packet-logger/build").exists());
    fs::copy(
        logger_src.join("build/index.html"),
        module.join("build/index.html"),
    )
    .unwrap();
    fs::write(module.join("src/custom.json"), "{}").unwrap();
    let rejected = temporary.path().join("unknown");
    import_profile(&source, &rejected, 1, 100, 0).unwrap();
    assert_eq!(
        Profile::load(&rejected).unwrap().modules[0].implementation,
        "needs-porting"
    );
    assert!(!rejected.join("modules/packet-logger/src").exists());
}
