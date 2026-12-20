use std::sync::{Arc, Mutex};
use toolbox_core::{Dispatch, PaddingTable, ProtocolCatalog};
use toolbox_native::runtime::{Runtime, Scope};
#[test]
fn after_turn_work_runs_after_due_timers_and_nested_deferrals_wait_for_the_next_turn() {
    let mut runtime = Runtime::default();
    let owner = runtime.load("deferred-test", Scope::Network(1)).unwrap();
    let events = Arc::new(Mutex::new(vec![]));
    let record = events.clone();
    let nested = owner.clone();
    runtime
        .timer(&owner, 10, None, move |runtime, _, _| {
            record.lock().unwrap().push(1);
            let record = record.clone();
            runtime.defer(&nested, move |_, _, _| {
                record.lock().unwrap().push(3);
                Ok(())
            })?;
            Ok(())
        })
        .unwrap();
    let record = events.clone();
    runtime
        .timer(&owner, 10, None, move |_, _, _| {
            record.lock().unwrap().push(2);
            Ok(())
        })
        .unwrap();
    let mut dispatch = Dispatch::new(
        Arc::new(ProtocolCatalog::default()),
        Arc::new(PaddingTable::default()),
        1,
        100,
        0,
        "pc",
        false,
    );
    runtime.advance(&mut dispatch, 10).unwrap();
    assert_eq!(*events.lock().unwrap(), [1, 2, 3]);
    let record = events.clone();
    let nested = owner.clone();
    runtime
        .defer(&owner, move |runtime, _, _| {
            record.lock().unwrap().push(4);
            let record = record.clone();
            runtime.defer(&nested, move |_, _, _| {
                record.lock().unwrap().push(5);
                Ok(())
            })?;
            Ok(())
        })
        .unwrap();
    runtime.advance(&mut dispatch, 10).unwrap();
    assert_eq!(*events.lock().unwrap(), [1, 2, 3, 4]);
    runtime.unload(&owner, &mut dispatch);
    runtime.advance(&mut dispatch, 10).unwrap();
    assert_eq!(*events.lock().unwrap(), [1, 2, 3, 4]);
    assert_eq!(runtime.resource_counts(), (0, 0, 0, 0));
}
