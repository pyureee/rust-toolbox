use serde_json::{json, Value};
use std::sync::{
    atomic::{AtomicBool, AtomicU64, Ordering},
    Arc, Mutex,
};
use toolbox_core::{
    Dispatch, FieldValue, HookFilter, HookOptions, PaddingTable, ParsedHookOutcome as P,
    ProtocolCatalog,
};
use toolbox_mod_ping_remover_legacy::prediction::effects::{Contracts, Effects};
use toolbox_native::{
    library_state::Library,
    plugins::host,
    runtime::{Runtime, Scope},
};
fn normalize(value: Value) -> Value {
    match value {
        Value::Number(number) => {
            if let Some(value) = number.as_f64().filter(|value| {
                value.is_finite() && value.fract() == 0. && value.abs() <= 9007199254740991.
            }) {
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
        value => value,
    }
}
fn snapshot(effects: &Effects) -> Value {
    json!({"info":effects.snapshot(),"active":effects.active_ids(),"activeSorted":effects.active_sorted(),"activeEffects":effects.active_effects(),"status":effects.status(),"passivities":([100,101,102,103].into_iter().map(|id|(id.to_string(),effects.passivity(&id.to_string()).unwrap_or(Value::Null))).collect::<serde_json::Map<_,_>>()),"polishing":([500,501].into_iter().map(|id|(id.to_string(),effects.polishing(&id.to_string()).unwrap_or(Value::Null))).collect::<serde_json::Map<_,_>>()),"talents":[effects.talent("600-2",None),effects.talent("600",Some(2.)),effects.talent("601",None),effects.talent("601",Some(1.))],"category":[effects.category_enabled(123),effects.category_enabled(999)],"queries":[effects.has_type_value(334.,2.),effects.has_category_type_value(&[123],239.,None,Some(3.)),effects.has_category_type_value(&[0,123],239.,None,Some(3.)),effects.has_category_type_value(&[123],239.,Some(0.5),None),effects.has_category_type_value(&[123],239.,None,None),effects.has_category_type_value(&[0],239.,None,None)],"applied":([10100,20200,30300].into_iter().map(|id|(id.to_string(),effects.applied(id).unwrap())).collect::<serde_json::Map<_,_>>())})
}
#[test]
fn prediction_effects_caches_precedence_status_and_resource_calculations_match_source() {
    let Some(reference) =
        toolbox_native::test_env::docs_json("native-prediction-effects-reference.json")
    else {
        return;
    };
    assert_eq!(reference["runtime"]["electron"], "16.0.2");
    let Some(root) = toolbox_native::test_env::reference_dir() else {
        return;
    };
    let catalog = Arc::new(ProtocolCatalog::load(&root.join("data"), "pc", 100).unwrap());
    let padding = Arc::new(
        PaddingTable::load_from_file(
            &root
                .join("node_modules/tera-network-proxy/lib/connection/integrity/data/padding.json"),
        )
        .unwrap(),
    );
    let mut dispatch = Dispatch::new(catalog, padding, 376012, 100, 2, "pc", true);
    let mut runtime = Runtime::default();
    let owner = runtime.load("library", Scope::Network(1)).unwrap();
    let now = Arc::new(AtomicU64::new(1700000000000));
    let clock = now.clone();
    let library = Library::install(
        &mut runtime,
        &owner,
        &mut dispatch,
        Arc::new(move || clock.load(Ordering::Acquire)),
    )
    .unwrap();
    let owner = runtime
        .load("prediction-effects", Scope::Network(1))
        .unwrap();
    let mut records = reference["records"].clone();
    // Datacenter category ingestion produces numeric JSON floats. They retain
    // JS Number semantics and must match integral IDs just like integer tokens.
    for record in records.as_object_mut().unwrap().values_mut() {
        for category in record["bySkillCategory"].as_array_mut().unwrap() {
            *category = json!(category.as_f64().unwrap());
        }
        for effect in record["AbnormalityEffect"].as_array_mut().unwrap() {
            effect["type"] = json!(effect["type"].as_f64().unwrap());
        }
    }
    let definitions = reference["definitions"].clone();
    let categories = reference["categories"].clone();
    let passives = Arc::new(Mutex::new(json!({})));
    let enabled = Arc::new(AtomicBool::new(true));
    let passivity = passives.clone();
    let setting = enabled.clone();
    let clock = now.clone();
    let effects = Effects::install(
        &mut host::runtime(&runtime),
        &owner,
        &mut dispatch,
        library,
        Arc::new(move || clock.load(Ordering::Acquire)),
        Contracts {
            skill_effects: Arc::new(move |id| Ok(definitions[id.to_string()].clone())),
            categories: Arc::new(move |id| {
                Ok(categories[id.to_string()]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|value| value.as_u64().unwrap() as u32)
                    .collect())
            }),
            abnormal_data: Arc::new(move |id| records.get(id.to_string()).cloned().map(Arc::new)),
            passives: Arc::new(move || passivity.lock().unwrap().clone()),
            enabled: Arc::new(move || setting.load(Ordering::Acquire)),
        },
    )
    .unwrap();
    dispatch
        .hook_parsed(
            "fixture-mutator",
            "S_ABNORMALITY_BEGIN",
            Some(4),
            HookOptions {
                filter: HookFilter {
                    fake: None,
                    ..Default::default()
                },
                ..Default::default()
            },
            move |_, event, _, _| {
                if event.get("id") == Some(&FieldValue::UInt32(11)) {
                    event.insert("duration".into(), FieldValue::UInt64(2000));
                    event.insert("stacks".into(), FieldValue::Int32(3));
                    P::Modified
                } else {
                    P::Pass
                }
            },
        )
        .unwrap();
    for (index, case) in reference["cases"].as_array().unwrap().iter().enumerate() {
        let forwarded = if case["name"].as_str().is_some() {
            let text = case["input"].as_str().unwrap();
            let bytes = (0..text.len())
                .step_by(2)
                .map(|at| u8::from_str_radix(&text[at..at + 2], 16).unwrap())
                .collect();
            dispatch
                .handle(bytes, true, case["fake"].as_bool().unwrap())
                .unwrap()
                .map(|bytes| json!(bytes.iter().map(|b| format!("{b:02x}")).collect::<String>()))
                .unwrap_or(Value::Null)
        } else {
            match case["kind"].as_str().unwrap() {
                "time" => now.store(
                    1700000000000 + case["time"].as_u64().unwrap(),
                    Ordering::Release,
                ),
                "passives" => *passives.lock().unwrap() = case["value"].clone(),
                "enabled" => enabled.store(case["value"].as_bool().unwrap(), Ordering::Release),
                "restore" => effects.restore(effects.snapshot()).unwrap(),
                kind => panic!("Unknown {kind}"),
            };
            Value::Null
        };
        assert!(
            runtime.errors().is_empty(),
            "Effects runtime at {index}: {:?}",
            runtime.errors()
        );
        assert!(
            dispatch.hook_errors.is_empty(),
            "Effects hooks at {index}: {:?}",
            dispatch.hook_errors
        );
        assert_eq!(
            forwarded, case["forwarded"],
            "Effects forwarding at {index}"
        );
        assert_eq!(
            normalize(snapshot(&effects)),
            normalize(case["snapshot"].clone()),
            "Effects snapshot at {index}: {}",
            case["name"]
        );
    }
    runtime.shutdown(&mut dispatch);
    assert_eq!(runtime.resource_counts(), (0, 0, 0, 0));
    assert!(effects.restore(json!({})).is_err());
}
