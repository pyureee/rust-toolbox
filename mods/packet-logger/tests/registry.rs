use serde_json::{json, Value};
use std::{
    sync::{Arc, Mutex},
    time::Duration,
};
use toolbox_core::{Dispatch, PaddingTable, ProtocolCatalog};
use toolbox_mod_packet_logger::registry::Registry;
use toolbox_native::plugins::inspector::newest;
use toolbox_plugin::inspector::Sessions;
fn dispatch() -> Dispatch {
    Dispatch::new(
        Arc::new(ProtocolCatalog::default()),
        Arc::new(PaddingTable::default()),
        1,
        100,
        0,
        "pc",
        false,
    )
}
#[test]
fn logger_requests_wake_the_owner_and_stale_or_closed_tasks_cannot_mutate_it() {
    let root = tempfile::tempdir().unwrap();
    let registry = Arc::new(Registry::default());
    let (wake, ready) = std::sync::mpsc::channel();
    let slot = Arc::new(Mutex::new(Some(Arc::new(move || {
        let _ = wake.send(());
    }) as toolbox_native::transport::Wake)));
    let lease = registry
        .attach(root.path(), 1, "Fixture", Arc::new(|| 0), slot, newest)
        .unwrap();
    let id = lease.id();
    let mut dispatch = dispatch();
    let client = registry.clone();
    let request = std::thread::spawn(move || client.request(id, "pause", Value::Null, Duration::from_secs(2)));
    ready.recv_timeout(Duration::from_secs(1)).unwrap();
    assert!(!lease.capture().snapshot().paused);
    lease.poll(&mut dispatch);
    assert_eq!(request.join().unwrap().unwrap(), json!({}));
    assert!(lease.capture().snapshot().paused);
    let client = registry.clone();
    let request = std::thread::spawn(move || {
        client.request(id, "pause", Value::Null, Duration::from_millis(10))
    });
    ready.recv_timeout(Duration::from_secs(1)).unwrap();
    assert!(request.join().unwrap().is_err());
    lease.poll(&mut dispatch);
    assert!(
        lease.capture().snapshot().paused,
        "Timed-out task mutated the live owner"
    );
    let client = registry.clone();
    let request = std::thread::spawn(move || client.request(id, "pause", Value::Null, Duration::from_secs(2)));
    ready.recv_timeout(Duration::from_secs(1)).unwrap();
    lease.close();
    assert!(request
        .join()
        .unwrap()
        .unwrap_err()
        .to_string()
        .contains("closed"));
    assert!(registry.snapshot().is_empty());
    assert!(!lease.capture().snapshot().active);
    assert!(registry.request(id, "pause", Value::Null, Duration::from_secs(2)).is_err());
}
#[test]
fn network_sessions_share_presets_without_sharing_live_filters_or_capture_state() {
    let root = tempfile::tempdir().unwrap();
    std::fs::write(
        root.path().join("savedData.json"),
        r#"{"savedFilters":{},"custom":"keep"}"#,
    )
    .unwrap();
    let registry = Arc::new(Registry::default());
    let a = registry
        .attach(root.path(), 1, "One", Arc::new(|| 0), Default::default(), newest)
        .unwrap();
    let b = registry
        .attach(root.path(), 2, "Two", Arc::new(|| 0), Default::default(), newest)
        .unwrap();
    assert_ne!(a.id(), b.id());
    let mut dispatch = dispatch();
    a.capture()
        .action(
            &mut dispatch,
            "changeFilters",
            &json!({"type":"allowlist","entry":"S_PING"}),
        )
        .unwrap();
    a.capture()
        .action(&mut dispatch, "saveFilters", &json!({"name":"shared"}))
        .unwrap();
    assert!(b.capture().snapshot().filters.allowlist.is_empty());
    b.capture()
        .action(
            &mut dispatch,
            "loadFilters",
            &json!({"selectedTemplate":"shared"}),
        )
        .unwrap();
    assert_eq!(b.capture().snapshot().filters.allowlist, ["S_PING"]);
    b.capture()
        .action(&mut dispatch, "pause", &Value::Null)
        .unwrap();
    assert!(!a.capture().snapshot().paused);
    assert_eq!(registry.snapshot().len(), 2);
    let stored: Value =
        serde_json::from_slice(&std::fs::read(root.path().join("savedData.json")).unwrap())
            .unwrap();
    assert_eq!(stored["custom"], "keep");
    drop(a);
    assert_eq!(registry.snapshot().len(), 1);
    registry.stop();
    assert!(!b.capture().snapshot().active);
    assert!(registry.snapshot().is_empty());
}
