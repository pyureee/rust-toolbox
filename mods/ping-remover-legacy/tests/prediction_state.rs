use serde_json::{json, Value};
use std::sync::{
    atomic::{AtomicU64, Ordering},
    Arc, Mutex,
};
use toolbox_core::{Dispatch, PaddingTable, ProtocolCatalog};
use toolbox_mod_ping_remover_legacy::prediction::state::{Contracts, Core};
use toolbox_native::{
    library_state::Library,
    plugins::host,
    runtime::{Runtime, Scope},
};
fn normalize(value: Value) -> Value {
    match value {
        Value::Number(n) => {
            if let Some(v) = n
                .as_f64()
                .filter(|v| v.fract() == 0.0 && v.abs() <= 9007199254740991.0)
            {
                json!(v as i64)
            } else {
                Value::Number(n)
            }
        }
        Value::Array(v) => Value::Array(v.into_iter().map(normalize).collect()),
        Value::Object(v) => Value::Object(v.into_iter().map(|(k, v)| (k, normalize(v))).collect()),
        v => v,
    }
}
fn fixture() -> Option<(Dispatch, Runtime, Arc<AtomicU64>, Arc<Core>)> {
    let source = toolbox_native::test_env::reference_dir()?;
    let mut dispatch = Dispatch::new(
        Arc::new(ProtocolCatalog::load(&source.join("data"), "pc", 100).unwrap()),
        Arc::new(
            PaddingTable::load_from_file(&source.join(
                "node_modules/tera-network-proxy/lib/connection/integrity/data/padding.json",
            ))
            .unwrap(),
        ),
        376012,
        100,
        2,
        "pc",
        true,
    );
    let time = Arc::new(AtomicU64::new(0));
    let elapsed = time.clone();
    let wall = time.clone();
    let mut runtime = Runtime::default();
    runtime.set_clock(Arc::new(move || elapsed.load(Ordering::Acquire)));
    let owner = runtime.load("pr-state", Scope::Network(1)).unwrap();
    let library = Library::install(
        &mut runtime,
        &owner,
        &mut dispatch,
        Arc::new(move || 1700000000000 + wall.load(Ordering::Acquire)),
    )
    .unwrap();
    let clock = time.clone();
    let core = Core::install(
        &mut host::runtime(&runtime),
        &owner,
        &mut dispatch,
        library,
        Arc::new(move || 1700000000000 + clock.load(Ordering::Acquire)),
        Contracts {
            keep_moving_charge: Arc::new(|id| id == 10100),
            speed: Arc::new(|_| Ok(json!({"real":1.2,"stage":1.3}))),
            effects: Arc::new(|_| Ok(json!({"dist":0.8,"stamina":2}))),
            max_stack: Arc::new(|_| Ok(2.0)),
        },
    )
    .unwrap();
    Some((dispatch, runtime, time, core))
}

#[test]
fn read_snapshots_share_trees_and_cache_alias_writes_leave_old_frames_unchanged() {
    let Some((_dispatch, _runtime, _time, core)) = fixture() else { return; };
    let action = core.action_shared();
    assert!(Arc::ptr_eq(&action, &core.action_shared()));
    core.set_action_speed(json!({"real":2.611111111111111}))
        .unwrap();
    assert!(action["speed"].is_null());
    assert_eq!(
        core.action_info()["speed"]["real"],
        json!(2.611111111111111)
    );
    core.cache_packet(
        "C_START_SKILL",
        json!({"skill":{"id":360100},"loc":{"x":1}}),
    );
    let before = core.last_frame();
    assert!(Arc::ptr_eq(
        &before.latest,
        &before.packets["C_START_SKILL"]
    ));
    assert!(Arc::ptr_eq(&before.latest, &core.last_frame().latest));
    let cached = core.packet_for_skill(360100).unwrap();
    cached.lock().unwrap()["loc"]["x"] = json!(2);
    assert_eq!(before.latest["loc"]["x"], 1);
    let after = core.last_frame();
    assert_eq!(after.latest["loc"]["x"], 2);
    assert_eq!(after.packets["C_START_SKILL"]["loc"]["x"], 2);
    assert!(Arc::ptr_eq(&after.latest, &after.packets["C_START_SKILL"]));
}

#[test]
fn position_polling_waits_for_character_login_and_then_starts_at_500ms() {
    let Some((mut dispatch, mut runtime, time, _core)) = fixture() else { return; };
    time.store(5000, Ordering::Release);
    runtime.advance(&mut dispatch, 5000).unwrap();
    assert!(
        dispatch.emitted_packets.is_empty(),
        "position polling started before character login"
    );
    let fields = toolbox_native::packet::event(
        &mut dispatch,
        "S_LOGIN",
        14,
        &json!({"gameId":111,"templateId":10101,"name":"Fixture"}),
    )
    .unwrap();
    let raw = dispatch
        .write_packet_bytes("S_LOGIN", Some(14), &fields)
        .unwrap();
    dispatch.handle(raw, true, false).unwrap();
    time.store(5499, Ordering::Release);
    runtime.advance(&mut dispatch, 5499).unwrap();
    assert!(dispatch.emitted_packets.is_empty());
    time.store(5500, Ordering::Release);
    runtime.advance(&mut dispatch, 5500).unwrap();
    assert_eq!(dispatch.emitted_packets.len(), 1);
    let opcode = dispatch
        .opcode_for_name("S_REQUEST_REACTION_POS_TICK")
        .unwrap();
    assert_eq!(dispatch.emitted_packets[0].opcode, opcode);
    assert!(!dispatch.emitted_packets[0].outgoing);
    assert!(runtime.errors().is_empty());
}

#[test]
fn prediction_state_classes_match_the_source_before_plugins() {
    let Some(reference) =
        toolbox_native::test_env::docs_json("native-prediction-state-reference.json")
    else {
        return;
    };
    let Some((mut dispatch, mut runtime, time, core)) = fixture() else {
        return;
    };
    let owner = runtime.owner("pr-state", &Scope::Network(1)).unwrap();
    let events = Arc::new(Mutex::new(vec![]));
    let trace = events.clone();
    let state = core.clone();
    runtime
        .on(
            &owner,
            "prediction.action.reaction",
            false,
            move |_, _, value| {
                trace
                    .lock()
                    .unwrap()
                    .push(json!({"name":"reaction","event":value,"observed":state.action_info()}));
                Ok(())
            },
        )
        .unwrap();
    let trace = events.clone();
    runtime
        .on(
            &owner,
            "prediction.cooldown.reset",
            false,
            move |_, _, value| {
                trace
                    .lock()
                    .unwrap()
                    .push(json!({"name":"reset","id":value[0],"fake":value[1]}));
                Ok(())
            },
        )
        .unwrap();
    for (index, case) in reference["cases"].as_array().unwrap().iter().enumerate() {
        time.store(case["time"].as_u64().unwrap(), Ordering::Release);
        events.lock().unwrap().clear();
        let forwarded = if let Some(input) = case["input"].as_str() {
            let bytes = (0..input.len())
                .step_by(2)
                .map(|at| u8::from_str_radix(&input[at..at + 2], 16).unwrap())
                .collect();
            dispatch
                .handle(
                    bytes,
                    case["name"].as_str().unwrap().starts_with("S_"),
                    case["fake"].as_bool().unwrap(),
                )
                .unwrap()
                .map(|v| v.iter().map(|b| format!("{b:02x}")).collect::<String>())
                .map(Value::String)
                .unwrap_or(Value::Null)
        } else {
            Value::Null
        };
        runtime
            .advance(&mut dispatch, time.load(Ordering::Acquire))
            .unwrap();
        let sent: Vec<_> = dispatch
            .emitted_packets
            .drain(..)
            .map(|v| {
                v.data
                    .iter()
                    .map(|b| format!("{b:02x}"))
                    .collect::<String>()
            })
            .collect();
        let snapshot = normalize(core.snapshot());
        if snapshot != case["snapshot"] {
            let failure = toolbox_native::test_env::docs_dir()
                .map(|d| d.join("prediction-state-failure.json"))
                .unwrap_or_else(|| std::env::temp_dir().join("prediction-state-failure.json"));
            std::fs::write(
                failure,
                serde_json::to_vec_pretty(
                    &json!({"case":index,"actual":snapshot,"expected":case["snapshot"]}),
                )
                .unwrap(),
            )
            .unwrap();
            panic!("PR state mismatch at {index}: {}", case["name"]);
        }
        assert_eq!(forwarded, case["forwarded"], "forward at {index}");
        assert_eq!(json!(sent), case["sent"], "writes at {index}");
        assert_eq!(
            normalize(json!(*events.lock().unwrap())),
            case["events"],
            "events at {index}"
        );
        assert!(
            dispatch.hook_errors.is_empty(),
            "{:?}",
            dispatch.hook_errors
        );
        assert!(runtime.errors().is_empty(), "{:?}", runtime.errors());
    }
    for vector in reference["crowdCases"].as_array().unwrap() {
        core.fear(111, vector["fear"].as_bool().unwrap());
        assert_eq!(
            core.crowd_control(
                vector["type"].as_u64().unwrap() as u32,
                vector["active"].as_array().unwrap(),
                vector["kd"].as_bool().unwrap(),
                &vector["statuses"]
            )
            .unwrap(),
            vector["result"].as_i64().unwrap() as i32
        );
    }
    runtime.shutdown(&mut dispatch);
}
