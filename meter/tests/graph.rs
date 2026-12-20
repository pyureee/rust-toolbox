use toolbox_meter::{
    graph::Source,
    preferences::{GraphMode, GraphOptions},
};
#[test]
fn resetting_an_idle_chart_reuses_empty_buffers_and_keeps_old_snapshots_intact() {
    use std::sync::Arc;
    use toolbox_meter::graph::{Chart, EnrageSection};
    let mut chart = Chart::default();
    let (series, enrage) = (chart.series.clone(), chart.enrage.clone());
    chart.reset();
    assert!(Arc::ptr_eq(&series, &chart.series));
    assert!(Arc::ptr_eq(&enrage, &chart.enrage));
    Arc::make_mut(&mut chart.enrage).push(EnrageSection { begin: 1., end: 2. });
    let history = chart.enrage.clone();
    chart.reset();
    assert!(chart.enrage.is_empty());
    assert_eq!(history.len(), 1);
}

#[test]
fn moving_average_and_dps_match_original_source_with_controlled_clock() {
    let Some(fixture) = toolbox_core::test_env::meter_reference_json("graph-vectors.json") else {
        return;
    };
    for case in fixture["cases"].as_array().unwrap() {
        let options = GraphOptions {
            mode: if case["mode"] == "CMA" {
                GraphMode::CMA
            } else {
                GraphMode::DPS
            },
            cma_seconds: case["seconds"].as_u64().unwrap() as u32,
            ..Default::default()
        };
        let mut source = Source::new(options.cma_seconds);
        for sample in case["samples"].as_array().unwrap() {
            source.update(
                sample["amount"].as_i64().unwrap().into(),
                sample["interval"].as_i64().unwrap(),
                sample["time"].as_i64().unwrap(),
                &options,
            );
            assert_eq!(source.average(), sample["average"].as_f64().unwrap());
            assert_eq!(source.dps, sample["dps"].as_f64().unwrap());
        }
    }
}
