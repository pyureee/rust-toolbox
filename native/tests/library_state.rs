use serde_json::{json, Value};
use std::{
    fs,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc,
    },
};
use toolbox_core::{Dispatch, PaddingTable, ProtocolCatalog};
use toolbox_native::{
    library_state::Library,
    runtime::{Runtime, Scope},
};
fn normalize(value: Value) -> Value {
    match value {
        Value::Number(number) => {
            if number
                .as_i64()
                .is_some_and(|number| number.unsigned_abs() > 9007199254740991)
                || number
                    .as_u64()
                    .is_some_and(|number| number > 9007199254740991)
            {
                json!(number.to_string())
            } else if let Some(value) = number
                .as_f64()
                .filter(|value| value.fract() == 0.0 && value.abs() <= 9007199254740991.0)
            {
                json!(value as i64)
            } else {
                Value::Number(number)
            }
        }
        Value::Array(values) => Value::Array(values.into_iter().map(normalize).collect()),
        Value::Object(values) => Value::Object(
            values
                .into_iter()
                .map(|(key, value)| (key, normalize(value)))
                .collect(),
        ),
        _ => value,
    }
}
#[test]
fn stateful_library_matches_installed_player_entity_effect_and_prediction_states() {
    let Some(reference) =
        toolbox_native::test_env::docs_json("native-library-reference.json")
    else {
        return;
    };
    assert_eq!(reference["errors"], json!([]));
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
    let owner = runtime.load("library", Scope::Network(1)).unwrap();
    let time = Arc::new(AtomicU64::new(1700000000000));
    let clock = time.clone();
    let library = Library::install(
        &mut runtime,
        &owner,
        &mut dispatch,
        Arc::new(move || clock.load(Ordering::Acquire)),
    )
    .unwrap();
    for (index, case) in reference["cases"].as_array().unwrap().iter().enumerate() {
        time.store(case["time"].as_u64().unwrap(), Ordering::Release);
        let text = case["input"].as_str().unwrap();
        let bytes = (0..text.len())
            .step_by(2)
            .map(|index| u8::from_str_radix(&text[index..index + 2], 16).unwrap())
            .collect();
        dispatch
            .handle(
                bytes,
                case["name"].as_str().unwrap().starts_with("S_"),
                false,
            )
            .unwrap();
        assert!(
            dispatch.hook_errors.is_empty(),
            "{index}: {:?}",
            dispatch.hook_errors
        );
        let mut actual = library.snapshot();
        actual["groups"] = json!({"players":library.group("players"),"mobs":library.group("mobs"),"npcs":library.group("npcs"),"unknown":library.group("unknown")});
        let actual = normalize(actual);
        if !equivalent(&actual, &case["snapshot"]) {
            let failure = toolbox_native::test_env::docs_dir()
                .map(|d| d.join("library-parity-failure.json"))
                .unwrap_or_else(|| std::env::temp_dir().join("library-parity-failure.json"));
            fs::write(failure,serde_json::to_vec_pretty(&json!({"case":index,"name":case["name"],"actual":actual,"expected":case["snapshot"]})).unwrap()).unwrap();
            panic!("Library parity mismatch at case {index}: {}", case["name"]);
        }
    }
    runtime.shutdown(&mut dispatch);
    assert_eq!(runtime.resource_counts(), (0, 0, 0, 0));
}
// V8 and the platform math library can differ by one f64 ULP for sin/cos.
// Packet bytes are compared exactly in mod_ports; prediction math uses this
// tight tolerance without weakening IDs, booleans, keys, lengths or ordering.
fn equivalent(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(a), Value::Number(b)) => {
            if a == b {
                return true;
            }
            match (a.as_f64(), b.as_f64()) {
                (Some(a), Some(b)) => (a - b).abs() <= 1e-12 * a.abs().max(b.abs()).max(1.0),
                _ => false,
            }
        }
        (Value::Array(a), Value::Array(b)) => {
            a.len() == b.len() && a.iter().zip(b).all(|(a, b)| equivalent(a, b))
        }
        (Value::Object(a), Value::Object(b)) => {
            a.len() == b.len()
                && a.iter()
                    .all(|(key, value)| b.get(key).is_some_and(|b| equivalent(value, b)))
        }
        _ => a == b,
    }
}
