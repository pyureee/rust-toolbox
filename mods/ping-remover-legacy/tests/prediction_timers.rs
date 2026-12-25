use serde_json::{json, Value};
use std::sync::{
    atomic::{AtomicU64, Ordering},
    Arc, Mutex,
};
use toolbox_core::{Dispatch, PaddingTable, ProtocolCatalog};
use toolbox_mod_ping_remover_legacy::prediction::timers::Queue;
use toolbox_native::{
    plugins::host,
    runtime::{Runtime, Scope},
};
#[test]
fn ordered_prediction_timers_match_clamping_cancel_nested_error_and_close_contracts() {
    let Some(reference) =
        toolbox_native::test_env::docs_json("native-prediction-timer-reference.json")
    else {
        return;
    };
    let time = Arc::new(AtomicU64::new(0));
    let clock = time.clone();
    let wall = time.clone();
    let mut runtime = Runtime::default();
    runtime.set_clock(Arc::new(move || clock.load(Ordering::Acquire)));
    let owner = runtime.load("prediction-timer", Scope::Network(1)).unwrap();
    let queue = Queue::new(
        host::runtime(&runtime),
        owner.clone(),
        Arc::new(move || 1700000000000 + wall.load(Ordering::Acquire)),
    );
    let trace = Arc::new(Mutex::new(vec![]));
    let mut handles = std::collections::HashMap::new();
    let mut dispatch = Dispatch::new(
        Arc::new(ProtocolCatalog::default()),
        Arc::new(PaddingTable::default()),
        1,
        100,
        0,
        "pc",
        false,
    );
    for (index, case) in reference["cases"].as_array().unwrap().iter().enumerate() {
        let op = &case["operation"];
        let mut result = Value::Null;
        match op["kind"].as_str().unwrap() {
            "set" => {
                let tag = op["tag"].as_str().unwrap().to_owned();
                let values = trace.clone();
                let nested = op["nested"] == true;
                let fail = op["fail"] == true;
                let weak = Arc::downgrade(&queue);
                let handle = queue
                    .set(toolbox_native::js_number::number(&op["delay"]), move |_| {
                        values.lock().unwrap().push(tag.clone());
                        if nested {
                            let values = values.clone();
                            if let Some(queue) = weak.upgrade() {
                                queue.set(0.0, move |_| {
                                    values.lock().unwrap().push("nested".into());
                                    Ok(())
                                })?;
                            }
                        }
                        if fail {
                            anyhow::bail!("fixture callback error")
                        }
                        Ok(())
                    })
                    .unwrap();
                handles.insert(op["tag"].as_str().unwrap().to_owned(), handle);
                result = json!(handle);
            }
            "cancel" => {
                queue
                    .cancel(handles.get(op["tag"].as_str().unwrap()).copied().flatten())
                    .unwrap();
            }
            "wake" => {
                time.store(op["time"].as_u64().unwrap(), Ordering::Release);
                runtime
                    .advance(&mut dispatch, time.load(Ordering::Acquire))
                    .unwrap();
            }
            _ => queue.close(),
        };
        assert_eq!(result, case["result"], "result {index}");
        assert_eq!(
            json!(*trace.lock().unwrap()),
            case["trace"],
            "callbacks {index}"
        );
        assert_eq!(json!(queue.len()), case["pending"], "pending {index}");
        assert_eq!(
            queue.warnings().len(),
            case["warnings"].as_array().unwrap().len()
        );
        assert_eq!(
            runtime.errors().len(),
            case["errors"].as_array().unwrap().len()
        );
    }
    queue.close();
    assert_eq!(runtime.resource_counts().1, 0);
    runtime.unload(&owner, &mut dispatch);
}
