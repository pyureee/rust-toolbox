use serde_json::{json, Value};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc, Mutex,
};
use toolbox_core::{Dispatch, PaddingTable, ProtocolCatalog};
use toolbox_native::{
    library_state::Library,
    prediction::skills::{
        manager::{Data, Manager, Templates},
        metadata::Tables,
    },
    runtime::{Runtime, Scope},
};
fn packet(dispatch: &mut Dispatch, name: &str, version: u32, value: Value) {
    let event = toolbox_native::packet::event(dispatch, name, version, &value).unwrap();
    let bytes = dispatch
        .write_packet_bytes(name, Some(version), &event)
        .unwrap();
    dispatch.handle(bytes, true, false).unwrap();
}
fn provider(
    ready: Arc<AtomicBool>,
    users: Arc<Mutex<Value>>,
    error: Arc<Mutex<Option<String>>>,
) -> Data {
    Data {
        ready: Arc::new(move || ready.load(Ordering::Acquire)),
        user: Arc::new(move |template| users.lock().unwrap().get(template.to_string()).cloned()),
        error: Arc::new(move || error.lock().unwrap().clone()),
    }
}
#[test]
fn table_loading_and_template_counts_respect_data_readiness_lobby_and_each_actual_owner() {
    let Some(root) = toolbox_native::test_env::reference_dir() else {
        return;
    };
    let catalog = Arc::new(ProtocolCatalog::load(&root.join("data"), "pc", 100).unwrap());
    let mut dispatch = Dispatch::new(
        catalog,
        Arc::new(PaddingTable::default()),
        376012,
        100,
        2,
        "pc",
        true,
    );
    let mut runtime = Runtime::default();
    let owner = runtime.load("library", Scope::Network(1)).unwrap();
    let library = Library::install(&mut runtime, &owner, &mut dispatch, Arc::new(|| 0)).unwrap();
    let ready = Arc::new(AtomicBool::new(false));
    let error = Arc::new(Mutex::new(None::<String>));
    let users = Arc::new(Mutex::new(
        json!({"10101":{"class":"Warrior","race":"human","gender":"male"},"10102":{"class":"Lancer","race":"human","gender":"male"}}),
    ));
    let templates = Arc::new(Templates::default());
    let tables = Arc::new(Tables::default());
    let logs = Arc::new(Mutex::new(vec![]));
    let logger = logs.clone();
    let owner = runtime
        .load("prediction-skills", Scope::Network(1))
        .unwrap();
    let manager = Manager::install(
        &root.join("mods/ping-remover-legacy"),
        tables.clone(),
        library.clone(),
        provider(ready.clone(), users.clone(), error.clone()),
        templates.clone(),
        &mut runtime,
        &owner,
        &mut dispatch,
        Arc::new(move |message| logger.lock().unwrap().push(message.to_owned())),
    )
    .unwrap();
    let events = Arc::new(Mutex::new(vec![]));
    let recorded = events.clone();
    let loaded = tables.clone();
    let probe = runtime.load("probe", Scope::Network(1)).unwrap();
    runtime
        .on(&probe, "prediction.skills.loaded", false, move |_, _, _| {
            recorded.lock().unwrap().push(loaded.count());
            Ok(())
        })
        .unwrap();
    packet(
        &mut dispatch,
        "S_LOGIN",
        14,
        json!({"gameId":111,"templateId":10101,"name":"Hero"}),
    );
    assert_eq!(tables.count(), 0);
    assert_eq!(templates.snapshot(), json!({}));
    ready.store(true, Ordering::Release);
    manager.poll(&mut dispatch).unwrap();
    let first_count = tables.count();
    assert!(first_count > 0);
    assert_eq!(*events.lock().unwrap(), [first_count]);
    assert_eq!(templates.snapshot(), json!({"10101":1}));
    tables.restore_counter(17);
    ready.store(false, Ordering::Release);
    packet(
        &mut dispatch,
        "S_LOGIN",
        14,
        json!({"gameId":112,"templateId":10102,"name":"Other"}),
    );
    assert_eq!(tables.count(), 0);
    packet(&mut dispatch, "S_RETURN_TO_LOBBY", 1, json!({}));
    ready.store(true, Ordering::Release);
    manager.poll(&mut dispatch).unwrap();
    assert_eq!(tables.count(), 0);
    assert_eq!(events.lock().unwrap().len(), 1);
    manager.refresh(&mut dispatch).unwrap();
    assert!(tables.count() > 0);
    assert_eq!(tables.counter(), 17);
    assert_eq!(templates.snapshot(), json!({"10101":1,"10102":1}));
    ready.store(false, Ordering::Release);
    manager.refresh(&mut dispatch).unwrap();
    *error.lock().unwrap() = Some("fixture datacenter failure".into());
    manager.poll(&mut dispatch).unwrap();
    assert!(logs
        .lock()
        .unwrap()
        .iter()
        .any(|message| message.contains("fixture datacenter failure")));
    assert_eq!(tables.count(), 0);
    *error.lock().unwrap() = None;
    ready.store(true, Ordering::Release);
    manager.poll(&mut dispatch).unwrap();
    assert_eq!(
        tables.count(),
        0,
        "Failed pending request must not revive later"
    );
    manager.refresh(&mut dispatch).unwrap();
    assert!(tables.count() > 0);
    users.lock().unwrap()["10102"]["class"] = json!("../escaped");
    manager.refresh(&mut dispatch).unwrap();
    assert_eq!(tables.count(), 0);
    assert!(logs
        .lock()
        .unwrap()
        .iter()
        .any(|message| message.contains("Invalid skill-table path component")));
    users.lock().unwrap()["10102"]["class"] = json!("Lancer");
    let second_owner = runtime.load("second-skills", Scope::Network(2)).unwrap();
    let second = Manager::install(
        &root.join("mods/ping-remover-legacy"),
        Arc::new(Tables::default()),
        library,
        provider(ready.clone(), users.clone(), error),
        templates.clone(),
        &mut runtime,
        &second_owner,
        &mut dispatch,
        Arc::new(|_| {}),
    )
    .unwrap();
    second.refresh(&mut dispatch).unwrap();
    assert_eq!(templates.snapshot(), json!({"10101":1,"10102":2}));
    ready.store(false, Ordering::Release);
    manager.refresh(&mut dispatch).unwrap();
    runtime.unload(&owner, &mut dispatch);
    ready.store(true, Ordering::Release);
    manager.poll(&mut dispatch).unwrap();
    assert_eq!(tables.count(), 0);
    manager.close();
    assert_eq!(templates.snapshot(), json!({"10102":1}));
    second.close();
    assert_eq!(templates.snapshot(), json!({}));
    assert!(dispatch.hook_errors.is_empty());
    assert!(runtime.errors().is_empty());
    runtime.shutdown(&mut dispatch);
    assert_eq!(runtime.resource_counts(), (0, 0, 0, 0));
}
