use serde_json::{json, Value};
use std::{fs, path::Path};
use toolbox_native::{import::import_profile, macro_maker::retired, profile::Profile};
fn copy_tree(source: &Path, destination: &Path) {
    fs::create_dir_all(destination).unwrap();
    for entry in fs::read_dir(source).unwrap() {
        let entry = entry.unwrap();
        if entry.path().is_dir() {
            copy_tree(&entry.path(), &destination.join(entry.file_name()));
        } else {
            // Generated caches are transient. Use frozen source-template
            // vectors below rather than requiring a prior oracle run.
            if source.file_name().and_then(|name| name.to_str()) == Some("ahk")
                && entry.path().extension().and_then(|ext| ext.to_str()) == Some("ahk")
            {
                continue;
            }
            fs::copy(entry.path(), destination.join(entry.file_name())).unwrap();
        }
    }
}
#[test]
fn macro_import_converts_all_presets_and_retires_only_exact_generated_helpers() {
    let temporary = tempfile::tempdir().unwrap();
    let source = temporary.path().join("legacy");
    let module = source.join("mods/macro-maker");
    let Some(reference) = toolbox_native::test_env::reference_path("mods/macro-maker-master")
    else {
        return;
    };
    copy_tree(&reference, &module);
    let helpers: Value = serde_json::from_str(include_str!("fixtures/macro-helpers.json")).unwrap();
    for role in ["input", "output"] {
        fs::write(
            module.join("ahk").join(format!("{role}_1234_1.ahk")),
            helpers[role].as_str().unwrap(),
        )
        .unwrap();
    }
    fs::create_dir_all(source.join("data")).unwrap();
    fs::write(
        source.join("data/data.json"),
        r#"{"maps":{"1":{"PING":1}}}"#,
    )
    .unwrap();
    let padding = source.join("node_modules/tera-network-proxy/lib/connection/integrity/data");
    fs::create_dir_all(&padding).unwrap();
    fs::write(padding.join("padding.json"), "{}").unwrap();
    // Customized literal data is supported; executable expressions are rejected.
    fs::write(
        module.join("macros/Hero-1.js"),
        "module.exports={enabled:true,skills:{},hotkeys:{},custom:'preserved'};",
    )
    .unwrap();
    let destination = temporary.path().join("native");
    let report = import_profile(&source, &destination, 1, 100, 0).unwrap();
    assert!(!report.source_changed);
    let profile = Profile::load(&destination).unwrap();
    assert_eq!(profile.modules[0].implementation, "native-fixture");
    let records = &report.modules[0].files;
    assert_eq!(
        records
            .iter()
            .filter(|f| f.disposition == "converted-data")
            .count(),
        15
    );
    assert_eq!(
        records
            .iter()
            .filter(|f| f.disposition == "retired-generated-helper")
            .count(),
        2
    );
    assert!(!destination.join("modules/macro-maker/ahk").exists());
    assert!(!destination.join("modules/macro-maker/index.js").exists());
    assert!(!destination.join("modules/macro-maker/lib/ahk.js").exists());
    let definition: Value = serde_json::from_slice(
        &fs::read(destination.join("modules/macro-maker/macros/Hero-1.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(definition["custom"], "preserved");
    let mut ui = toolbox_native::frontend::Controller::open(&destination).unwrap();
    let classes = ui.macro_classes();
    assert_eq!(classes.len(), 13);
    assert_eq!(ui.read_settings("macro-maker").unwrap()["toggleRepeaterKeyEnabled"], true);
    ui.set_setting("macro-maker", "toggleRepeaterKeyEnabled", json!(false)).unwrap();
    let set = |ui: &mut toolbox_native::frontend::Controller, key, value| {
        ui.set_setting("macro-maker", key, json!(value)).unwrap()
    };
    let combat = set(&mut ui, "repeaterOnlyInCombat", true);
    assert_eq!(combat["toggleRepeaterKeyEnabled"], false);
    set(&mut ui, "repeaterEnabled", false);
    for key in ["repeaterOnlyInCombat", "toggleRepeaterKeyEnabled"] {
        assert!(ui.set_setting("macro-maker", key, json!(false)).is_err());
    }
    let restored = set(&mut ui, "repeaterEnabled", true);
    assert_eq!(restored["repeaterOnlyInCombat"], true);
    let manual = set(&mut ui, "toggleRepeaterKeyEnabled", true);
    assert_eq!(manual["repeaterOnlyInCombat"], false);
    let combat = set(&mut ui, "repeaterOnlyInCombat", true);
    assert_eq!(combat["toggleRepeaterKeyEnabled"], false);
    let neither = set(&mut ui, "repeaterOnlyInCombat", false);
    assert_eq!(neither["toggleRepeaterKeyEnabled"], false);
    let mut keys = Vec::new();
    for class in &classes {
        keys.push(ui.macro_fields(class).unwrap()["macro.toggle"].clone());
        assert!(ui.set_macro_field(class, "macro.toggle", json!("f7")).is_err());
    }
    ui.set_setting("macro-maker", "toggleRepeaterKeyEnabled", json!(true)).unwrap();
    for (class, original_key) in classes.into_iter().zip(keys) {
        assert!(reference.join(format!("macros/{class}.js")).is_file());
        let fields = ui.macro_fields(&class).unwrap();
        assert_eq!(fields["macro.toggle"], original_key);
        let edited = ui.set_macro_field(&class, "macro.toggle", json!("f7")).unwrap();
        assert_eq!(edited["macro.toggle"], "f7");
        let names = fields["macro.names"].as_object().unwrap();
        assert!(names.len() >= 20);
        for (id, name) in names {
            assert!(!name.as_str().unwrap().starts_with("Skill "), "{class} {id}");
            assert!(fields[format!("macro.repeat.{id}")].is_boolean());
            assert!(fields[format!("macro.key.{id}")].is_string());
        }
        let id = names.keys().next().unwrap();
        ui.set_macro_field(&class, &format!("macro.key.{id}"), json!("shift+v")).unwrap();
        let field = format!("macro.repeat.{id}");
        for enabled in [true, false] {
            let saved = ui.set_macro_field(&class, &field, json!(enabled)).unwrap();
            assert_eq!(saved[&field], enabled);
        }
    }
    let wallop = "macro.actions.25";
    let lancer = ui.macro_fields("Lancer").unwrap();
    let original_rule = &lancer[wallop][0];
    assert_eq!(original_rule["action"]["enableIfAbnormality"], "201903");
    let saved = ui.set_macro_field("Lancer", wallop, json!({
        "original":original_rule, "trigger":"onCast", "action":"keyRepeat", "key":"e",
        "stopOnNextCast":true,"duration":"1000","interval":"1","delay":"1","skillSubId":"",
        "condition":"enableIfAbnormality","abnormalityId":"201903"
    })).unwrap();
    assert_eq!(saved[wallop], lancer[wallop]);
    let action_field = "macro.actions.1";
    let template = json!({"trigger":"onCast","action":"keyRepeat","key":"F2",
        "stopOnNextCast":true,"duration":"400","interval":"20","delay":"50","skillSubId":"0, 13"});
    let mut draft = template.clone();
    let original = ui.macro_fields("Priest").unwrap();
    assert_eq!(original[action_field], json!([]));
    for (name, bad) in [("duration","0"),("interval","-2"),("delay","-1"),("key","not-a-key"),("skillSubId","102")] {
        let mut invalid = template.clone();
        invalid[name] = json!(bad);
        assert!(ui.set_macro_field("Priest", action_field, invalid).is_err());
        assert_eq!(ui.macro_fields("Priest").unwrap(), original);
    }
    let cast = ui.set_macro_field("Priest", action_field, draft.clone()).unwrap();
    assert_eq!(cast[action_field][0]["action"]["skillSubId"], json!([0,13]));
    assert_eq!(cast["macro.repeat.1"], original["macro.repeat.1"]);
    draft["original"] = cast[action_field][0].clone();
    draft["trigger"] = json!("onPress");
    draft["action"] = json!("keyTap");
    draft["skillSubId"] = json!("");
    let press = ui.set_macro_field("Priest", action_field, draft.clone()).unwrap();
    assert_eq!(press[action_field].as_array().unwrap().len(), 1);
    assert_eq!(press[action_field][0]["trigger"], "onPress");
    assert_eq!(press[action_field][0]["action"], json!({"action":"keyTap","key":"F2","stopOnNextCast":true,"delay":50}));
    assert!(ui.set_macro_field("Priest", action_field, draft.clone()).is_err());
    draft["original"] = press[action_field][0].clone();
    draft["remove"] = json!(true);
    let cleared = ui.set_macro_field("Priest", action_field, draft).unwrap();
    assert_eq!(cleared[action_field], json!([]));
    let path = destination.join("modules/macro-maker/macros/Priest.json");
    let mut doc: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    let other = json!({"action":"keyTap","key":"2","delay":45});
    let selected = json!({"action":"keyRepeat","key":"e","duration":500,"interval":5,
        "inCombat":true,"fixedDelay":true,"enableIfAbnormality":"10154480"});
    doc["skills"]["1"]["onCast"] = json!([other,selected]);
    doc["skills"]["1"]["onPress"] = other.clone();
    fs::write(&path, serde_json::to_vec(&doc).unwrap()).unwrap();
    let before = ui.macro_fields("Priest").unwrap();
    let mut change = template.clone();
    change["original"] = before[action_field][2].clone();
    change["trigger"] = json!("onPress");
    ui.set_macro_field("Priest", action_field, change).unwrap();
    let updated: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    let skill = &updated["skills"]["1"];
    assert_eq!(skill["onCast"], json!([other]));
    assert_eq!(skill["onPress"][0], other);
    for field in ["inCombat","fixedDelay","enableIfAbnormality"] {
        assert_eq!(skill["onPress"][1][field], selected[field]);
    }
    let active = "macro.active.1";
    let enabled = ui.set_macro_field("Priest", "macro.repeat.1", json!(true)).unwrap();
    assert_eq!(enabled[active], true);
    let disabled = ui.set_macro_field("Priest", active, json!(false)).unwrap();
    assert_eq!(disabled[active], false);
    assert_eq!(disabled[action_field], enabled[action_field]);
    assert_eq!(disabled["macro.repeat.1"], true);
    let mut rule = template.clone();
    rule["original"] = enabled[action_field][1].clone();
    rule["trigger"] = json!("onPress");
    rule["condition"] = json!("disableIfAbnormality");
    rule["abnormalityId"] = json!("1234");
    assert!(ui.set_macro_field("Priest", action_field, rule.clone()).is_err());
    let restored = ui.set_macro_field("Priest", active, json!(true)).unwrap();
    assert_eq!(restored, enabled);
    for bad in ["", "0", "abc", "-1", "123,"] {
        let mut invalid = rule.clone();
        invalid["abnormalityId"] = json!(bad);
        assert!(ui.set_macro_field("Priest", action_field, invalid).is_err());
    }
    for (mode, ids, expected) in [
        ("disableIfAbnormality", "1234", json!(1234)),
        ("enableIfAbnormality", "23, 42", json!([23,42])),
        ("", "", Value::Null),
    ] {
        rule["condition"] = json!(mode);
        rule["abnormalityId"] = json!(ids);
        let fields = ui.set_macro_field("Priest", action_field, rule.clone()).unwrap();
        let action = &fields[action_field][1]["action"];
        for key in ["enableIfAbnormality", "disableIfAbnormality"] {
            if key == mode { assert_eq!(action[key], expected); }
            else { assert!(action.get(key).is_none()); }
        }
        assert_eq!(fields["macro.repeat.1"], true);
        rule["original"] = fields[action_field][1].clone();
    }
    let revision = toolbox_native::ports::revisions();
    for file in records
        .iter()
        .filter(|f| f.disposition == "retired-generated-helper")
    {
        let bytes = fs::read(module.join(&file.path)).unwrap();
        assert!(retired::recognized(
            &file.path,
            &bytes,
            &revision["macro-maker"]
        ));
        let mut changed = bytes;
        changed.extend_from_slice(b"\nRun, another.exe\n");
        assert!(!retired::recognized(
            &file.path,
            &changed,
            &revision["macro-maker"]
        ));
    }
    fs::write(
        module.join("macros/Hero-1.js"),
        "module.exports={enabled:process.exit()};",
    )
    .unwrap();
    let rejected = temporary.path().join("rejected");
    let report = import_profile(&source, &rejected, 1, 100, 0).unwrap();
    assert!(!report.source_changed);
    assert_eq!(
        Profile::load(&rejected).unwrap().modules[0].implementation,
        "needs-porting"
    );
    assert!(!rejected
        .join("modules/macro-maker/macros/Hero-1.json")
        .exists());
    fs::write(
        module.join("macros/Hero-1.js"),
        "module.exports={enabled:true};",
    )
    .unwrap();
    let helper = records
        .iter()
        .find(|f| f.disposition == "retired-generated-helper")
        .unwrap();
    fs::write(module.join(&helper.path), "Run, another.exe").unwrap();
    let changed = temporary.path().join("changed");
    import_profile(&source, &changed, 1, 100, 0).unwrap();
    assert_eq!(
        Profile::load(&changed).unwrap().modules[0].implementation,
        "needs-porting"
    );
    assert!(!changed.join("modules/macro-maker/ahk").exists());
    assert_eq!(retired::role("ahk/input_1_2.ahk"), Some("input"));
    for name in [
        "ahk/../input_1_2.ahk",
        "input_1_2.ahk",
        "ahk/input_1_a.ahk",
        "ahk/other_1_2.ahk",
    ] {
        assert_eq!(retired::role(name), None);
    }
    let _ = json!(report.excluded);
}
