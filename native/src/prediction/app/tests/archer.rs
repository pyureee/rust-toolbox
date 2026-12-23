//! Cast speeds the server gave an archer in two recorded fights, with level 15 Velocity and Combo Drive.
use super::*;
use crate::prediction::skills::evaluate::Evaluate;

#[test]
fn archer_talents_cast_as_fast_as_the_server_says() {
    let Some(mut r) = Rig::new(5) else { return };
    let Some(module) = crate::test_env::reference_path("mods/ping-remover-legacy") else { return };
    let config: serde_json::Value =
        serde_json::from_slice(&std::fs::read(module.join("skills.json")).unwrap()).unwrap();
    for (gender, races) in [
        ("female", &["aman", "castanic", "elin", "highelf", "human"][..]),
        ("male", &["aman", "baraka", "castanic", "highelf", "human", "popori"][..]),
    ] {
        for race in races {
            let file = module.join("skills").join(gender).join(race).join("Archer.json");
            let table = crate::prediction::skills::table::parse(&std::fs::read(file).unwrap()).unwrap();
            r.host.kernel.tables.replace(table, config["archer"].clone()).unwrap();
            r.host.runtime.clone().emit(&mut r.dispatch, "prediction.skills.loaded", &serde_json::Value::Null);
            let speed = |r: &mut Rig, bonus: u32, skill: u32| {
                r.packet("S_PLAYER_STAT_UPDATE", json!({"attackSpeed": 125, "attackSpeedBonus": bonus, "stamina": 5000}), false);
                let kernel = &r.host.kernel;
                Evaluate::speed_for(&kernel.tables, &kernel.effects, 100, 5, kernel.library.aspd(), skill).unwrap()
            };
            let buff = |r: &mut Rig, id: u32| {
                r.packet("S_ABNORMALITY_BEGIN", json!({"target": 111, "source": 111, "id": id, "duration": 60000, "stacks": 1}), false);
            };
            let near = |ours: f64, server: f64| assert!((ours - server).abs() < 0.002, "{gender} {race}: {ours} is not {server}");
            r.packet("S_CREST_INFO", json!({"crests": [{"id": 26077, "enable": true}]}), false);
            r.packet("S_LOAD_EP_INFO", json!({"perks": [{"id": 860540, "level": 15}, {"id": 860310, "level": 15}]}), false);
            buff(&mut r, 920);
            for (bonus, server) in [(101, 3.807), (116, 4.059), (60, 3.116)] {
                let rain = speed(&mut r, bonus, 51050);
                near(rain.stage, server);
                near(rain.projectile, server);
            }
            // The fight had 0.5 more charge speed from other buffs, and a time rate of 1.1.
            let plain = speed(&mut r, 60, 31100).projectile;
            buff(&mut r, 88603100);
            near(speed(&mut r, 60, 31100).projectile, 2.631 - 0.5 * 1.1);
            near(speed(&mut r, 60, 31100).projectile - plain, 0.35 * 1.1);
            // Lower levels stay as they were.
            r.packet("S_LOAD_EP_INFO", json!({"perks": [{"id": 860310, "level": 10}]}), false);
            near(speed(&mut r, 60, 31100).projectile - plain, 0.28 * 1.1);
            for id in [920, 88603100] {
                r.packet("S_ABNORMALITY_END", json!({"target": 111, "id": id}), false);
            }
        }
    }
}
