use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc,
    },
};
use toolbox_core::{
    Dispatch, FieldValue, HookFilter, HookOptions, PaddingTable, ParsedHookOutcome as P,
    ProtocolCatalog, RawHookOutcome as R,
};
use toolbox_mod_packet_logger::capture::{Capture, Store};
use toolbox_native::plugins::inspector::newest;
fn bytes(text: &str) -> Vec<u8> {
    (0..text.len())
        .step_by(2)
        .map(|at| u8::from_str_radix(&text[at..at + 2], 16).unwrap())
        .collect()
}
fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}
fn dispatch() -> Option<Dispatch> {
    let root = toolbox_native::test_env::reference_dir()?;
    let catalog = Arc::new(ProtocolCatalog::load(&root.join("data"), "pc", 100).unwrap());
    let padding = Arc::new(
        PaddingTable::load_from_file(
            &root
                .join("node_modules/tera-network-proxy/lib/connection/integrity/data/padding.json"),
        )
        .unwrap(),
    );
    Some(Dispatch::new(catalog, padding, 376012, 100, 2, "pc", true))
}
#[test]
fn logger_capture_controls_files_filters_reentry_and_details_match_original_module() {
    let Some(reference) =
        toolbox_native::test_env::docs_json("native-logger-capture-reference.json")
    else {
        return;
    };
    assert_eq!(reference["runtime"]["electron"], "16.0.2");
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    std::fs::write(
        root.join("savedData.json"),
        r#"{"savedFilters":{},"unknown":{"preserve":true}}"#,
    )
    .unwrap();
    let clock = Arc::new(AtomicU64::new(1700000000000));
    let time = clock.clone();
    let capture = Capture::new(
        root,
        Arc::new(move || time.load(Ordering::Acquire)),
        Store::open(root).unwrap(),
        newest,
    );
    let Some(mut dispatch) = dispatch() else { return; };
    dispatch.add_opcode("S_NO_DEF", 60002);
    let state = capture.clone();
    dispatch
        .hook_raw(
            "logger",
            "*",
            HookOptions {
                order: f64::NEG_INFINITY,
                ..Default::default()
            },
            move |_, code, bytes, _, _, _| {
                state.original(code, bytes);
                R::Pass
            },
        )
        .unwrap();
    let state = capture.clone();
    dispatch
        .hook_raw(
            "logger",
            "*",
            HookOptions {
                order: f64::INFINITY,
                filter: HookFilter {
                    fake: None,
                    silenced: None,
                    ..Default::default()
                },
                once: false,
            },
            move |dispatch, code, bytes, _, _, meta| {
                state.final_packet(dispatch, code, bytes, meta);
                R::Pass
            },
        )
        .unwrap();
    dispatch
        .hook_parsed(
            "fixture-mutator",
            "S_CHAT",
            Some(3),
            HookOptions {
                filter: HookFilter {
                    fake: None,
                    ..Default::default()
                },
                ..Default::default()
            },
            move |dispatch, event, _, _| match event.get("message") {
                Some(FieldValue::String(value)) if value == "edit" => {
                    event.insert("message".into(), FieldValue::String("rewritten".into()));
                    P::Modified
                }
                Some(FieldValue::String(value)) if value == "block" => P::Silenced,
                Some(FieldValue::String(value)) if value == "nested" => {
                    dispatch
                        .write_message(false, "S_PING", Some(1), &BTreeMap::new())
                        .unwrap();
                    P::Pass
                }
                _ => P::Pass,
            },
        )
        .unwrap();
    for (index, case) in reference["cases"].as_array().unwrap().iter().enumerate() {
        let mut response = Value::Null;
        let forwarded = match case["kind"].as_str().unwrap() {
            "packet" => dispatch
                .handle(
                    bytes(case["input"].as_str().unwrap()),
                    case["incoming"].as_bool().unwrap(),
                    case["fake"].as_bool().unwrap_or(false),
                )
                .unwrap()
                .map(|bytes| json!(hex(&bytes)))
                .unwrap_or(Value::Null),
            "send" => {
                let name = case["name"].as_str().unwrap();
                let version = case["version"].as_u64().unwrap() as u32;
                let event =
                    toolbox_native::packet::event(&mut dispatch, name, version, &case["event"])
                        .unwrap();
                dispatch
                    .write_message(false, name, Some(version), &event)
                    .unwrap();
                Value::Null
            }
            "advance" => {
                clock.store(
                    1700000000000 + case["time"].as_u64().unwrap(),
                    Ordering::Release,
                );
                capture.flush().unwrap();
                Value::Null
            }
            "api" => {
                response = capture
                    .action(&mut dispatch, case["path"].as_str().unwrap(), &case["body"])
                    .unwrap_or_else(|error| panic!("Logger API at {index}: {case}: {error:#}"));
                if case["path"] == "/getPacketData" {
                    response = serde_json::from_str(response.as_str().unwrap()).unwrap();
                }
                Value::Null
            }
            "command" => {
                capture.open_requested();
                Value::Null
            }
            kind => panic!("Unknown {kind}"),
        };
        assert_eq!(forwarded, case["forwarded"], "Logger forwarding at {index}");
        assert_eq!(
            response, case["response"],
            "Logger response at {index}: {}",
            case["path"]
        );
        let wire: Vec<_> = dispatch
            .emitted_packets
            .drain(..)
            .map(|packet| hex(&packet.data))
            .collect();
        assert_eq!(json!(wire), case["wire"], "Logger wire output at {index}");
        let mut actual = serde_json::to_value(capture.snapshot()).unwrap();
        actual
            .as_object_mut()
            .unwrap()
            .retain(|key, _| case["state"].get(key).is_some());
        let mut expected = case["state"].clone();
        if index == reference["cases"].as_array().unwrap().len() - 1 {
            expected["packets"] = json!(expected["packets"]
                .as_array()
                .unwrap()
                .iter()
                .rev()
                .take(2)
                .cloned()
                .collect::<Vec<_>>()
                .into_iter()
                .rev()
                .collect::<Vec<_>>());
        }
        assert_eq!(actual, expected, "Logger snapshot at {index}");
        let saved: Value =
            serde_json::from_slice(&std::fs::read(root.join("savedData.json")).unwrap()).unwrap();
        assert_eq!(saved, case["saved"], "Logger stored settings at {index}");
        assert!(
            dispatch.hook_errors.is_empty(),
            "Logger hooks at {index}: {:?}",
            dispatch.hook_errors
        );
        assert_eq!(
            capture.snapshot().open_requested,
            case["opened"].as_u64().unwrap() > 0
        );
    }
    assert_eq!(capture.packets().len(),2,"The source overshoots its limit when a single batch exceeds it; native applies the limit to the combined cache");
    capture.close();
    assert!(capture
        .action(&mut dispatch, "pause", &Value::Null)
        .is_err());
}
#[test]
fn packet_selection_uses_stable_ids_and_never_retargets_a_trimmed_row() {
    let directory = tempfile::tempdir().unwrap();
    let capture = Capture::new(
        directory.path(),
        Arc::new(|| 0),
        Store::open(directory.path()).unwrap(),
        newest,
    );
    let Some(mut dispatch) = dispatch() else { return; };
    let code = dispatch.opcode_for_name("S_PING").unwrap();
    capture
        .action(&mut dispatch, "setMaxLogSize", &json!({"size":1}))
        .unwrap();
    let metadata = toolbox_core::EventMetadata {
        fake: true,
        incoming: true,
        modified: false,
        silenced: false,
    };
    for _ in 0..2 {
        capture.final_packet(
            &mut dispatch,
            code,
            &[4, 0, code as u8, (code >> 8) as u8],
            &metadata,
        );
        capture.flush().unwrap();
    }
    let first = capture.snapshot().rows[0].id;
    assert_eq!(
        capture.detail_by_id(&mut dispatch, first).unwrap()["name"],
        "S_PING"
    );
    capture.final_packet(
        &mut dispatch,
        code,
        &[4, 0, code as u8, (code >> 8) as u8],
        &metadata,
    );
    capture.flush().unwrap();
    let next = capture.snapshot().rows[0].id;
    assert_ne!(next, first);
    assert!(capture.detail_by_id(&mut dispatch, first).is_err());
    assert_eq!(
        capture.detail_by_id(&mut dispatch, next).unwrap()["name"],
        "S_PING"
    );
    capture
        .action(&mut dispatch, "clearLog", &Value::Null)
        .unwrap();
    assert!(capture.detail_by_id(&mut dispatch, next).is_err());
    assert!(capture.snapshot().rows.is_empty());
}
#[test]
fn logger_storage_rejects_escaped_paths_and_retains_previous_state_on_invalid_load() {
    let directory = tempfile::tempdir().unwrap();
    let capture = Capture::new(
        directory.path(),
        Arc::new(|| 0),
        Store::open(directory.path()).unwrap(),
        newest,
    );
    let Some(mut dispatch) = dispatch() else { return; };
    for (action, args) in [
        ("saveLogs", json!({"name":"../escaped"})),
        ("saveLogs", json!({"name":"C:/escaped"})),
        ("loadLogs", json!({"logname":"../escaped.bin"})),
        (
            "deleteFromSaved",
            json!({"type":"savedLogs","name":"../escaped.bin"}),
        ),
        ("loadFilters", json!({"selectedTemplate":"missing"})),
    ] {
        assert!(capture.action(&mut dispatch, action, &args).is_err());
    }
    std::fs::create_dir(directory.path().join("logs")).unwrap();
    std::fs::write(directory.path().join("logs/broken.bin"), b"broken").unwrap();
    assert!(capture
        .action(&mut dispatch, "loadLogs", &json!({"logname":"broken.bin"}))
        .is_err());
    assert!(!capture.snapshot().paused);
    assert_eq!(
        capture
            .action(&mut dispatch, "savedLogs", &Value::Null)
            .unwrap(),
        json!(["broken.bin"]),
        "A missing .gitignore must not hide the last saved log as in the source"
    );
}
#[test]
fn details_follow_the_order_of_the_definition_that_is_in_use_now() {
    let directory = tempfile::tempdir().unwrap();
    let capture = Capture::new(
        directory.path(),
        Arc::new(|| 0),
        Store::open(directory.path()).unwrap(),
        newest,
    );
    let mut dispatch = Dispatch::new(
        Arc::new(ProtocolCatalog::default()),
        Arc::new(PaddingTable::default()),
        1,
        100,
        0,
        "pc",
        false,
    );
    dispatch.add_opcode("S_FIXTURE", 7);
    let metadata = toolbox_core::EventMetadata {
        fake: true,
        incoming: true,
        modified: false,
        silenced: false,
    };
    for (source, version, order) in [
        ("int32 zeta\nint32 alpha", 1, ["zeta", "alpha"]),
        ("int32 alpha\nint32 zeta", 1, ["alpha", "zeta"]),
        ("int32 second\nint32 first", 2, ["second", "first"]),
    ] {
        dispatch.add_definition("S_FIXTURE", version, source, true).unwrap();
        capture.final_packet(&mut dispatch, 7, &[12, 0, 7, 0, 1, 0, 0, 0, 2, 0, 0, 0], &metadata);
        capture.flush().unwrap();
        let id = capture.snapshot().rows.last().unwrap().id;
        let detail = capture.detail_by_id(&mut dispatch, id).unwrap();
        assert_eq!(detail["version"], version);
        assert_eq!(detail["def"], source);
        assert!(detail["data"].as_object().unwrap().keys().eq(order));
    }
}
