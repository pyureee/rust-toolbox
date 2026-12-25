//! Cast speeds the server gave an archer in two recorded fights, with level 15 Velocity and Combo Drive.
use super::lifecycle::{setup, take};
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

const WIND_WALK: u32 = 340100;
fn go(r: &mut Rig, to: u64) {
    let from = r.host.now() - 1700000001000;
    for now in (from..to).step_by(10).chain([to]) {
        r.advance(now);
    }
}
/// Presses Wind Walk and says what the game gets to see: the cast (true) or a refusal (false).
fn press(r: &mut Rig, now: u64) -> bool {
    go(r, now);
    r.dispatch.emitted_packets.clear();
    let loc = json!({"x": 100, "y": 100, "z": 0});
    r.packet("C_START_INSTANCE_SKILL", json!({"skill": WIND_WALK, "loc": loc, "w": 0, "continue": false, "targets": [], "endpoints": [loc]}), false);
    go(r, now + 60);
    let seen: Vec<_> = take(r).into_iter().filter(|(_, event)| id(&event["skill"]) == WIND_WALK).map(|(name, _)| name).collect();
    assert!(seen.iter().any(|name| name == "C_START_INSTANCE_SKILL"), "the server is always asked: {seen:?}");
    let cast = seen.iter().any(|name| name == "S_ACTION_STAGE");
    assert_ne!(cast, seen.iter().any(|name| name == "S_CANNOT_START_SKILL"), "{seen:?}");
    cast
}
fn server_starts(r: &mut Rig, now: u64) {
    go(r, now);
    let loc = json!({"x": 100, "y": 100, "z": 0});
    r.packet("S_ACTION_STAGE", json!({"gameId": 111, "loc": loc, "w": 0, "skill": WIND_WALK, "stage": 0, "speed": 1., "projectileSpeed": 1., "id": now, "effectScale": 1.}), false);
    go(r, now + 400);
    r.packet("S_ACTION_END", json!({"gameId": 111, "loc": loc, "w": 0, "skill": WIND_WALK, "type": 0, "id": now}), false);
}
fn server_refuses(r: &mut Rig, now: u64) {
    go(r, now);
    r.dispatch.emitted_packets.clear();
    r.packet("S_CANNOT_START_SKILL", json!({"skill": WIND_WALK}), false);
}

#[test]
fn wind_walk_goes_by_the_servers_stamina_cost() {
    let Some((mut r, _graph)) = setup(5) else { return };
    let buff = |id: u32, time: u32| json!({"id": id, "kind": id, "level": 1, "time": time, "infinity": false, "bySkillCategory": [], "AbnormalityEffect": []});
    *r.records.lock().unwrap() = json!({"abnormality": {"602102": buff(602102, 800), "602103": buff(602103, 7000)}});
    let Some(module) = crate::test_env::reference_path("mods/ping-remover-legacy") else { return };
    let config: serde_json::Value =
        serde_json::from_slice(&std::fs::read(module.join("skills.json")).unwrap()).unwrap();
    let table = std::fs::read(module.join("skills/female/elin/Archer.json")).unwrap();
    r.host.kernel.tables.replace(crate::prediction::skills::table::parse(&table).unwrap(), config["archer"].clone()).unwrap();
    r.host.runtime.clone().emit(&mut r.dispatch, "prediction.skills.loaded", &serde_json::Value::Null);
    r.packet("S_ITEMLIST", json!({"gameId": 111, "container": 14, "pocket": 0, "first": true, "more": false, "items": [{"slot": 1, "id": 1}]}), false);
    r.packet("S_PLAYER_STAT_UPDATE", json!({"attackSpeed": 125, "attackSpeedBonus": 60, "stamina": 1000}), false);
    r.packet("C_PLAYER_LOCATION", json!({"loc": {"x": 100, "y": 100, "z": 0}, "w": 0, "type": 0}), false);
    let stamina = |r: &mut Rig, left: i32| {
        r.packet("S_PLAYER_CHANGE_STAMINA", json!({"current": left, "max": 1000}), false);
    };
    // The tables ask for 150. The server took less in the recorded fight.
    for (now, left) in [(2000, 1000), (4000, 149), (6000, 120)] {
        stamina(&mut r, left);
        assert!(press(&mut r, now), "refused with {left} left");
        server_starts(&mut r, now + 70);
    }
    // A second press is refused by the server, too, but not for the stamina.
    assert!(press(&mut r, 8000));
    server_starts(&mut r, 8070);
    r.host.kernel.effects.wind_walk.too_short(30.);
    server_refuses(&mut r, 8480);
    assert!(press(&mut r, 10000));
    server_starts(&mut r, 10070);
    // Really out of it: the cast stops as soon as the server says no, and is not shown again.
    stamina(&mut r, 20);
    assert!(press(&mut r, 12000));
    server_refuses(&mut r, 12070);
    assert!(!r.host.kernel.core.action_snap().in_action);
    assert!(take(&mut r).iter().any(|(name, event)| name == "S_ACTION_END" && id(&event["skill"]) == WIND_WALK));
    assert!(!press(&mut r, 14000));
    server_refuses(&mut r, 14070);
    stamina(&mut r, 120);
    assert!(press(&mut r, 16000));
    server_starts(&mut r, 16070);
    // If the server starts one after all, it is right again.
    stamina(&mut r, 20);
    assert!(!press(&mut r, 18000));
    server_starts(&mut r, 18070);
    assert!(press(&mut r, 20000));
}
