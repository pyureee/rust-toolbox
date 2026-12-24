use serde_json::{json, Value};
use std::sync::{
    atomic::{AtomicBool, AtomicU64, Ordering},
    Arc,
};
use toolbox_core::{Dispatch, PaddingTable, ProtocolCatalog};
use toolbox_mod_macro_maker::entry::{base_id, EntrySkillChainer, Options};
use toolbox_native::{
    plugins::host,
    runtime::{Runtime, Scope},
};
fn bytes(text: &str) -> Vec<u8> {
    (0..text.len())
        .step_by(2)
        .map(|at| u8::from_str_radix(&text[at..at + 2], 16).unwrap())
        .collect()
}
fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}
#[test]
fn optional_entry_chainer_preserves_source_packet_ownership_timing_and_fresh_aim() {
    let Some(reference) =
        toolbox_native::test_env::docs_json("native-macro-entry-reference.json")
    else {
        return;
    };
    assert_eq!(reference["runtime"]["electron"], "16.0.2");
    let options = Options::default();
    for (id, values) in reference["defaults"]["entries"].as_object().unwrap() {
        assert_eq!(json!(options.entries[&id.parse().unwrap()]), *values);
    }
    for (id, data) in reference["defaults"]["skills"].as_object().unwrap() {
        let native = &options.skills[&id.parse().unwrap()];
        assert_eq!(
            native.rear_cancel_time,
            data["rearCancelTime"].as_f64().unwrap()
        );
        assert_eq!(native.parent.map(u64::from), data["pId"].as_u64());
    }
    for case in reference["baseIds"].as_array().unwrap() {
        assert_eq!(
            base_id(case["value"].as_f64().unwrap_or(f64::NAN)),
            case["result"].as_u64().unwrap() as u32
        );
    }
    let Some(source) = toolbox_native::test_env::reference_dir() else {
        return;
    };
    let catalog = Arc::new(ProtocolCatalog::load(&source.join("data"), "pc", 100).unwrap());
    let padding = Arc::new(
        PaddingTable::load_from_file(
            &source
                .join("node_modules/tera-network-proxy/lib/connection/integrity/data/padding.json"),
        )
        .unwrap(),
    );
    let mut dispatch = Dispatch::new(catalog, padding, 376012, 100, 2, "pc", true);
    let mut runtime = Runtime::default();
    let owner = runtime
        .load("macro-entry-fixture", Scope::Network(1))
        .unwrap();
    let time = Arc::new(AtomicU64::new(0));
    let clock = time.clone();
    let allowed = Arc::new(AtomicBool::new(true));
    let condition = allowed.clone();
    let mut options = options;
    options.allowed = Arc::new(move || condition.load(Ordering::Acquire));
    options.entries.insert(21, vec![50101]);
    let instance = EntrySkillChainer::install(
        &mut host::runtime(&runtime),
        &owner,
        &mut dispatch,
        Arc::new(move || clock.load(Ordering::Acquire)),
        options,
    )
    .unwrap();
    for (index, case) in reference["cases"].as_array().unwrap().iter().enumerate() {
        let forwarded = if let Some(name) = case["name"].as_str() {
            dispatch
                .handle(
                    bytes(case["input"].as_str().unwrap()),
                    name.starts_with('S'),
                    case["fake"].as_bool().unwrap(),
                )
                .unwrap()
                .map(|bytes| json!(hex(&bytes)))
                .unwrap_or(Value::Null)
        } else {
            match case["kind"].as_str().unwrap() {
                "advance" => {
                    let now = case["time"].as_u64().unwrap();
                    time.store(now, Ordering::Release);
                    runtime.advance(&mut dispatch, now).unwrap();
                }
                "enabled" => instance.set_enabled(case["value"].as_bool().unwrap()),
                "offset" => instance.set_offset(case["value"].as_f64().unwrap()),
                "allowed" => allowed.store(case["value"].as_bool().unwrap(), Ordering::Release),
                "destroy" => instance.destroy(&mut dispatch),
                kind => panic!("Unknown {kind}"),
            };
            Value::Null
        };
        assert!(
            runtime.errors().is_empty(),
            "Entry case {index}: {:?}",
            runtime.errors()
        );
        assert!(
            dispatch.hook_errors.is_empty(),
            "Entry hooks at {index}: {:?}",
            dispatch.hook_errors
        );
        let sent: Vec<_> = dispatch
            .emitted_packets
            .drain(..)
            .map(|packet| {
                assert!(packet.outgoing);
                hex(&packet.data)
            })
            .collect();
        assert_eq!(forwarded, case["forwarded"], "Entry forwarding at {index}");
        assert_eq!(json!(sent), case["sent"], "Entry packets at {index}");
        let status = instance.status();
        assert_eq!(status["enabled"], case["status"]["enabled"]);
        assert_eq!(status["active"], case["status"]["active"]);
        assert_eq!(status["offset"].as_f64(), case["status"]["offset"].as_f64());
    }
    assert_eq!(runtime.resource_counts().1, 0);
    runtime.shutdown(&mut dispatch);
    assert_eq!(runtime.resource_counts(), (0, 0, 0, 0));
}
