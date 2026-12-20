use serde_json::Value;
use toolbox_meter::{
    aggregate::{self, Selection},
    combat::Hit,
    entity::{Entities, Entity, Kind, PlayerKey},
};
#[test]
fn all_target_and_time_window_damage_totals_match_installed_asura_sqlite_queries() {
    let Some(data) = toolbox_core::test_env::meter_reference_json("aggregate-vectors.json") else {
        return;
    };
    let hits: Vec<Hit> = serde_json::from_value(data["hits"].clone()).unwrap();
    assert_eq!(hits.len(), 1500);
    let mut entities = Entities::default();
    for id in 1..=3 {
        entities.insert(Entity::new(
            id,
            format!("Player {id}"),
            Kind::Player {
                key: PlayerKey {
                    server: 500,
                    player: id as u32,
                },
                class: 2,
                party: true,
            },
        ));
    }
    for case in data["cases"].as_array().unwrap() {
        let input = &case["selection"];
        let selection = match input["kind"].as_str().unwrap() {
            "all" => Selection::All,
            "target" => Selection::Target(input["target"].as_u64().unwrap()),
            "window" => Selection::Window {
                begin: input["begin"].as_i64().unwrap(),
                end: input["end"].as_i64().unwrap(),
            },
            _ => unreachable!(),
        };
        let summary = aggregate::summarize(&hits, &entities, selection);
        let actual: Vec<_> = summary
            .players
            .iter()
            .filter(|player| player.damage.hits > 0)
            .collect();
        assert_eq!(
            actual.len(),
            case["players"].as_array().unwrap().len(),
            "row count {selection:?}"
        );
        for expected in case["players"].as_array().unwrap() {
            let packed = expected["sourceServerIdPlayerId"].as_u64().unwrap();
            let player = actual
                .iter()
                .find(|player| {
                    ((u64::from(player.key.server) << 32) | u64::from(player.key.player)) == packed
                })
                .unwrap();
            let stats = &player.damage;
            assert_eq!(
                stats.amount,
                i128::from(expected["total_amount"].as_i64().unwrap()),
                "amount {selection:?}"
            );
            assert_eq!(
                stats.critical_amount,
                i128::from(expected["crit_amount"].as_i64().unwrap())
            );
            assert_eq!(
                stats.begin.unwrap_or(0),
                expected["start_time"].as_i64().unwrap()
            );
            assert_eq!(
                stats.end.unwrap_or(0),
                expected["end_time"].as_i64().unwrap()
            );
            assert_eq!(stats.direct_hits, expected["number_hits"].as_u64().unwrap());
            assert_eq!(
                stats.direct_critical_hits,
                expected["number_critics"].as_u64().unwrap()
            );
        }
    }
}
