use serde_json::{json, Value};
use std::sync::{Arc, Mutex};
use toolbox_mod_ping_remover_legacy::prediction::data::{Loader, Records};
use toolbox_native::{
    plugins::host::Queries,
    query::Broker,
    runtime::{Runtime, Scope},
};
fn normalize(v: Value) -> Value {
    match v {
        Value::Number(n) => n
            .as_f64()
            .filter(|v| v.fract() == 0.0)
            .map(|v| json!(v as i64))
            .unwrap_or(Value::Number(n)),
        Value::Array(v) => Value::Array(v.into_iter().map(normalize).collect()),
        Value::Object(v) => Value::Object(v.into_iter().map(|(k, v)| (k, normalize(v))).collect()),
        v => v,
    }
}
fn assert_freeze_is_byte_identical(records: &Records) {
    let before = records.snapshot();
    let bytes = serde_json::to_vec(&before).unwrap();
    let categories: Vec<_> = (0..1000).map(|zone| records.categories(zone)).collect();
    let knockdown_probes: Vec<_> = (0..13)
        .flat_map(|job| (0..20).map(move |skill| (job, skill)))
        .chain([(0, 40100), (11, 40200), (0, 40200), (1, 40100)])
        .collect();
    let knockdowns: Vec<_> = knockdown_probes
        .iter()
        .map(|&(job, skill)| records.is_knockdown(job, skill))
        .collect();
    records.freeze().unwrap();
    assert!(records.frozen());
    records.freeze().unwrap();
    assert_eq!(
        serde_json::to_vec(&records.snapshot()).unwrap(),
        bytes,
        "Freeze changed field order or number representation"
    );
    for (table, rows) in before.as_object().unwrap() {
        if let Some(rows) = rows.as_object() {
            for (key, value) in rows {
                assert_eq!(
                    serde_json::to_vec(&records.get(table, key).unwrap()).unwrap(),
                    serde_json::to_vec(value).unwrap(),
                    "{table}/{key}"
                );
            }
        }
    }
    assert_eq!(
        (0..1000)
            .map(|zone| records.categories(zone))
            .collect::<Vec<_>>(),
        categories
    );
    assert_eq!(
        knockdown_probes
            .iter()
            .map(|&(job, skill)| records.is_knockdown(job, skill))
            .collect::<Vec<_>>(),
        knockdowns
    );
    assert!(records.get("missing", "1").is_none());
    assert!(records.get("abnormality", "missing").is_none());
}
#[test]
fn client_prediction_data_matches_source_queries_transforms_and_optional_passivities() {
    let Some(reference) =
        toolbox_native::test_env::docs_json("native-prediction-data-reference.json")
    else {
        return;
    };
    let requests = Arc::new(Mutex::new(vec![]));
    let sent = requests.clone();
    let answers = reference["answers"].clone();
    let slot: Arc<Mutex<Option<std::sync::Weak<Broker>>>> = Arc::new(Mutex::new(None));
    let reply = slot.clone();
    let broker = Broker::new(
        Arc::new(move |client, _, payload| {
            let mut expected = payload.clone();
            expected.as_object_mut().unwrap().remove("id");
            sent.lock().unwrap().push(expected);
            let mut answer = answers[payload["query"].as_str().unwrap()].clone();
            if !answer.is_array() {
                answer = answer[payload["arguments"][0].as_str().unwrap()].clone();
            }
            reply
                .lock()
                .unwrap()
                .as_ref()
                .unwrap()
                .upgrade()
                .unwrap()
                .receive(
                    client,
                    json!({"id":payload["id"],"success":true,"data":answer}),
                )?;
            Ok(())
        }),
        Arc::new(|| 0),
    );
    *slot.lock().unwrap() = Some(Arc::downgrade(&broker));
    let mut runtime = Runtime::default();
    let owner = runtime.load("prediction-data", Scope::Client(1)).unwrap();
    let mut loader = Loader::start(Arc::new(Queries(broker.clone())), 1, owner).unwrap();
    assert!(loader.poll().unwrap());
    assert_eq!(
        loader.records.snapshot()["knockdownInfo"]["0"][0].as_u64(),
        Some(40100)
    );
    assert!(loader.records.is_knockdown(0, 40100));
    assert!(loader.records.is_knockdown(11, 40200));
    assert!(!loader.records.is_knockdown(0, 40200));
    assert_eq!(normalize(loader.records.snapshot()), reference["initial"]);
    assert_freeze_is_byte_identical(&loader.records);
    assert!(loader.records.is_knockdown(0, 40100));
    assert!(loader.records.is_knockdown(11, 40200));
    assert!(!loader.records.is_knockdown(0, 40200));
    let mut passivities = loader.passivity_queries().unwrap();
    let nodes = passivities.poll().unwrap().unwrap();
    loader.ingest_passivities(json!(nodes)).unwrap();
    assert_eq!(normalize(loader.records.snapshot()), reference["final"]);
    assert_freeze_is_byte_identical(&loader.records);
    assert_eq!(json!(*requests.lock().unwrap()), reference["queries"]);
    assert!(loader.records.error().is_none());
    assert_eq!(broker.pending(), 0);
}
#[test]
fn disconnect_stops_pending_prediction_data_and_reports_failure() {
    let broker = Broker::new(Arc::new(|_, _, _| Ok(())), Arc::new(|| 0));
    let mut runtime = Runtime::default();
    let owner = runtime.load("prediction-data", Scope::Client(9)).unwrap();
    let mut loader = Loader::start(Arc::new(Queries(broker.clone())), 9, owner).unwrap();
    assert!(loader.records.freeze().is_err());
    assert!(!loader.poll().unwrap());
    broker.disconnect(9);
    assert!(loader.poll().is_err());
    assert!(loader.records.error().unwrap().contains("closed"));
    assert!(!loader.records.loaded());
    assert_eq!(broker.pending(), 0);
}

#[test]
fn three_offline_reconnect_cycles_reject_stale_replies_and_drop_record_owners() {
    let requests = Arc::new(Mutex::new(Vec::new()));
    let sent = requests.clone();
    let broker = Broker::new(
        Arc::new(move |client, _, payload| {
            sent.lock().unwrap().push((client, payload));
            Ok(())
        }),
        Arc::new(|| 0),
    );
    let mut runtime = Runtime::default();
    for cycle in 0..3 {
        let owner = runtime
            .load(&format!("old-{cycle}"), Scope::Client(1))
            .unwrap();
        let mut old = Loader::start(Arc::new(Queries(broker.clone())), 1, owner).unwrap();
        let weak = Arc::downgrade(&old.records);
        let old_id = requests.lock().unwrap().last().unwrap().1["id"].clone();
        broker.disconnect(1);
        assert!(old.poll().is_err());
        drop(old);
        assert!(weak.upgrade().is_none());
        let owner = runtime
            .load(&format!("new-{cycle}"), Scope::Client(1))
            .unwrap();
        let new = Loader::start(Arc::new(Queries(broker.clone())), 1, owner).unwrap();
        assert!(!broker
            .receive(1, json!({"id":old_id,"success":true,"data":[]}))
            .unwrap());
        assert_eq!(broker.pending(), 1);
        assert!(!new.records.loaded());
        drop(new);
        assert_eq!(broker.pending(), 0);
    }
}
