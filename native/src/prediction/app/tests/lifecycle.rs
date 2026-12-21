//! Regression tests for prediction lifetime, invalidation, class helpers,
//! cooldown ownership, lobby boundaries, abnormality durations, and `pr off`.
use super::*;
use serde_json::Value;

fn setup(job: u32) -> Option<(Rig, Arc<Graph>)> {
    let policies = Arc::new(ClassPolicies::default());
    let mut r = Rig::with_policies(job, Some(policies.contracts(false)))?;
    let g = graph(&mut r, policies);
    r.host
        .kernel
        .tables
        .edit(10100, |v| {
            v["noNeedWeapon"] = json!(true);
            v["fixedSpeed"] = json!(true);
            Ok(())
        })
        .unwrap();
    r.host
        .kernel
        .tables
        .edit(20200, |v| {
            v["noNeedWeapon"] = json!(true);
            v["fixedSpeed"] = json!(true);
            Ok(())
        })
        .unwrap();
    r.dispatch.emitted_packets.clear();
    Some((r, g))
}

fn take(r: &mut Rig) -> Vec<(String, Value)> {
    std::mem::take(&mut r.dispatch.emitted_packets)
        .into_iter()
        .map(|p| {
            let op = u16::from_le_bytes([p.data[2], p.data[3]]);
            let (name, v) = r.dispatch.resolve_message(op).unwrap();
            let (_, d) = r.dispatch.get_compiled_definition(&name, Some(v)).unwrap();
            (
                name,
                Value::Object(crate::game_model::packet(&d.parse(&p.data).unwrap())),
            )
        })
        .collect()
}

fn names(r: &mut Rig) -> Vec<String> {
    take(r).into_iter().map(|(n, _)| n).collect()
}

fn decode(r: &mut Rig, name: &str, raw: &[u8]) -> Value {
    let ver = r.host.kernel.library.packet.get(name, None).unwrap();
    let (_, d) = r.dispatch.get_compiled_definition(name, Some(ver)).unwrap();
    Value::Object(crate::game_model::packet(&d.parse(raw).unwrap()))
}

fn start(r: &mut Rig) {
    assert!(r
        .packet(
            "C_START_SKILL",
            json!({"skill":10100,"loc":{"x":1,"y":2,"z":3},"dest":{"x":0,"y":0,"z":0},"w":1,"moving":false,"continue":false}),
            false,
        )
        .is_none());
}

fn off(r: &mut Rig) {
    r.host
        .kernel
        .commands
        .execute(&mut r.dispatch, &["off".into()])
        .unwrap();
    assert!(!r.host.enabled(None).unwrap());
    r.dispatch.emitted_packets.clear();
}

fn on(r: &mut Rig) {
    r.host
        .kernel
        .commands
        .execute(&mut r.dispatch, &["on".into()])
        .unwrap();
    assert!(r.host.enabled(None).unwrap());
    r.dispatch.emitted_packets.clear();
}

fn legacy_root() -> Option<std::path::PathBuf> {
    crate::test_env::reference_path("mods/ping-remover-legacy")
}

fn gunner() -> Option<(Rig, Arc<Graph>)> {
    let (mut r, g) = setup(9)?;
    let root = legacy_root()?;
    let reference = crate::test_env::docs_json("native-prediction-full-reference.json")?;
    *r.records.lock().unwrap() = json!({"abnormality":reference["scenarios"][9]["records"]});
    let table = crate::prediction::skills::table::parse(
        &std::fs::read(root.join("skills/female/elin/Gunner.json")).unwrap(),
    )
    .unwrap();
    let config: Value =
        serde_json::from_slice(&std::fs::read(root.join("skills.json")).unwrap()).unwrap();
    r.host
        .kernel
        .tables
        .replace(table, config["gunner"].clone())
        .unwrap();
    r.host
        .runtime
        .clone()
        .emit(&mut r.dispatch, "prediction.skills.loaded", &Value::Null);
    r.packet(
        "S_PLAYER_STAT_UPDATE",
        json!({"attackSpeed":100,"attackSpeedBonus":0,"stamina":5000}),
        false,
    );
    assert!(r.host.enabled(Some(61120)).unwrap());
    r.dispatch.emitted_packets.clear();
    Some((r, g))
}

#[test]
fn session_owners_are_released_on_teardown() {
    let Some((mut r, g)) = setup(0) else { return; };
    let k = Arc::downgrade(&r.host.kernel);
    let core = Arc::downgrade(&r.host.kernel.core);
    let eff = Arc::downgrade(&r.host.kernel.effects);
    let tables = Arc::downgrade(&r.host.kernel.tables);
    g.close(&mut r.dispatch).unwrap();
    r.host
        .runtime
        .clone()
        .unload(&r.host.owner, &mut r.dispatch);
    drop(g);
    drop(r);
    assert_eq!(
        (
            k.strong_count(),
            core.strong_count(),
            eff.strong_count(),
            tables.strong_count(),
        ),
        (0, 0, 0, 0),
        "remaining strong references (Kernel, Core, Effects, Tables)"
    );
}

#[test]
fn topology_change_and_death_invalidate_queued_casts_and_allow_fresh_input() {
    // Topology change clears pending cast, and a fresh input right after runs cleanly.
    let Some((mut r, g)) = setup(0) else { return; };
    start(&mut r);
    r.advance(1);
    r.packet("S_LOAD_TOPO", json!({"zone":22}), false);
    r.dispatch.emitted_packets.clear();
    r.advance(12);
    assert!(names(&mut r).is_empty(), "stale cast fired after S_LOAD_TOPO");

    start(&mut r);
    r.advance(25);
    assert_eq!(
        names(&mut r),
        vec!["C_START_SKILL", "S_ACTION_STAGE"],
        "fresh cast after S_LOAD_TOPO failed"
    );
    g.close(&mut r.dispatch).unwrap();

    // Death clears pending cast, and reviving allows a fresh input immediately.
    let Some((mut r, g)) = setup(0) else { return; };
    start(&mut r);
    r.advance(1);
    r.packet(
        "S_CREATURE_LIFE",
        json!({"gameId":111,"alive":false}),
        false,
    );
    r.dispatch.emitted_packets.clear();
    r.advance(12);
    assert!(names(&mut r).is_empty(), "stale cast fired after death");

    r.packet(
        "S_CREATURE_LIFE",
        json!({"gameId":111,"alive":true}),
        false,
    );
    r.dispatch.emitted_packets.clear();
    start(&mut r);
    r.advance(25);
    assert_eq!(
        names(&mut r),
        vec!["C_START_SKILL", "S_ACTION_STAGE"],
        "fresh cast after revive failed"
    );
    g.close(&mut r.dispatch).unwrap();
}

#[test]
fn off_stops_delayed_predictions_and_forwards_owed_physical_release() {
    let Some((mut r, g)) = setup(0) else { return; };
    start(&mut r);
    r.advance(1);
    off(&mut r);
    r.advance(12);
    assert!(
        !names(&mut r).iter().any(|n| n == "S_ACTION_STAGE"),
        "prediction synthesized after pr off"
    );
    g.close(&mut r.dispatch).unwrap();

    // Physical C_PRESS_SKILL release queued before `pr off` must still reach the server once.
    let Some((mut r, g)) = setup(1) else { return; };
    assert!(r
        .packet(
            "C_PRESS_SKILL",
            json!({"skill":20200,"press":false,"loc":{"x":1,"y":2,"z":3},"w":1}),
            false,
        )
        .is_none());
    r.advance(1);
    off(&mut r);
    r.advance(12);
    let sent = names(&mut r);
    assert_eq!(
        sent,
        vec!["C_PRESS_SKILL"],
        "owed physical release must be forwarded once without predictions"
    );
    g.close(&mut r.dispatch).unwrap();
}

#[test]
fn death_cancels_lancer_and_berserker_queued_combos() {
    let Some(root) = legacy_root() else { return; };
    let config: Value =
        serde_json::from_slice(&std::fs::read(root.join("skills.json")).unwrap()).unwrap();
    let Some(reference) = crate::test_env::docs_json("native-prediction-full-reference.json") else { return; };
    for (job, class, skill, speed) in [(1, "Lancer", 11200, 100), (3, "Berserker", 11500, 90)] {
        for die in [false, true] {
            let Some((mut r, g)) = setup(job) else { return; };
            let mut table = crate::prediction::skills::table::parse(
                &std::fs::read(root.join(format!("skills/female/elin/{class}.json"))).unwrap(),
            )
            .unwrap();
            for data in table.as_object_mut().unwrap().values_mut() {
                data["noNeedWeapon"] = json!(true);
            }
            *r.records.lock().unwrap() =
                json!({"abnormality":reference["scenarios"][job as usize]["records"]});
            r.host
                .kernel
                .tables
                .replace(table, config[&class.to_lowercase()].clone())
                .unwrap();
            r.host
                .runtime
                .clone()
                .emit(&mut r.dispatch, "prediction.skills.loaded", &Value::Null);
            r.packet(
                "S_PLAYER_STAT_UPDATE",
                json!({"attackSpeed":speed,"attackSpeedBonus":0,"stamina":5000}),
                false,
            );
            assert!(r.host.enabled(Some(skill)).unwrap());
            r.dispatch.emitted_packets.clear();
            assert!(r
                .packet(
                    "C_START_SKILL",
                    json!({"skill":skill,"loc":{"x":1,"y":2,"z":3},"dest":{"x":0,"y":0,"z":0},"w":1,"moving":false,"continue":false}),
                    false,
                )
                .is_none());
            r.advance(1);
            if die {
                r.packet(
                    "S_CREATURE_LIFE",
                    json!({"gameId":111,"alive":false}),
                    false,
                );
            }
            r.dispatch.emitted_packets.clear();
            for t in 2..=20 {
                r.advance(t);
            }
            let sent: Vec<_> = names(&mut r)
                .into_iter()
                .filter(|n| n == "C_START_SKILL" || n == "S_ACTION_STAGE")
                .collect();
            if die {
                assert!(sent.is_empty(), "{class} emitted {sent:?} after death");
            } else {
                assert_eq!(sent, vec!["C_START_SKILL", "S_ACTION_STAGE"], "{class}");
            }
            g.close(&mut r.dispatch).unwrap();
        }
    }
}

#[test]
fn recall_tracks_action_id_unlocks_across_disable_and_discards_deferred_on_disable_or_death() {
    for disable_during in [false, true] {
        let Some((mut r, g)) = gunner() else { return; };
        let key = r.host.kernel.library.template_id() * 100 + 8;
        r.packet(
            "S_ACTION_STAGE",
            json!({"gameId":111,"skill":key,"id":33,"stage":0,"speed":1,"loc":{"x":1,"y":2,"z":3}}),
            false,
        );
        // Queue a deferred C_START_INSTANCE_SKILL_EX during Recall.
        assert!(r
            .packet("C_START_INSTANCE_SKILL_EX", json!({"skill":990001}), false)
            .is_none());
        if disable_during {
            off(&mut r);
        } else {
            r.dispatch.emitted_packets.clear();
        }
        r.advance(100);
        r.packet(
            "S_ACTION_END",
            json!({"gameId":111,"skill":key,"id":33,"type":49}),
            false,
        );
        let replayed = names(&mut r);
        if disable_during {
            assert!(
                !replayed.iter().any(|n| n == "C_START_INSTANCE_SKILL_EX"),
                "deferred input must not replay while disabled: {replayed:?}"
            );
            on(&mut r);
        } else {
            assert!(
                replayed.iter().any(|n| n == "C_START_INSTANCE_SKILL_EX"),
                "enabled recall must replay deferred input: {replayed:?}"
            );
        }
        for t in [200, 2500, 10_000] {
            r.advance(t);
            r.dispatch.emitted_packets.clear();
            let forwarded = r
                .packet("C_START_SKILL", json!({"skill":990000}), false)
                .is_some();
            assert!(
                forwarded && !names(&mut r).iter().any(|n| n == "S_CANNOT_START_SKILL"),
                "input blocked at {t}ms (disable_during={disable_during})"
            );
        }
        g.close(&mut r.dispatch).unwrap();
    }

    // Late S_ACTION_END for an older Recall leaves a newer Recall active, and death clears deferred.
    let Some((mut r, g)) = gunner() else { return; };
    let key = r.host.kernel.library.template_id() * 100 + 8;
    r.packet(
        "S_ACTION_STAGE",
        json!({"gameId":111,"skill":key,"id":33,"stage":0,"speed":1,"loc":{"x":1,"y":2,"z":3}}),
        false,
    );
    r.packet(
        "S_ACTION_STAGE",
        json!({"gameId":111,"skill":key,"id":34,"stage":0,"speed":1,"loc":{"x":1,"y":2,"z":3}}),
        false,
    );
    r.packet(
        "S_ACTION_END",
        json!({"gameId":111,"skill":key,"id":33,"type":49}),
        false,
    );
    r.dispatch.emitted_packets.clear();
    assert!(
        r.packet("C_START_INSTANCE_SKILL_EX", json!({"skill":990001}), false)
            .is_none(),
        "stale Recall 33 end must not unlock active Recall 34"
    );
    r.packet(
        "S_CREATURE_LIFE",
        json!({"gameId":111,"alive":false}),
        false,
    );
    r.dispatch.emitted_packets.clear();
    r.packet(
        "S_ACTION_END",
        json!({"gameId":111,"skill":key,"id":34,"type":49}),
        false,
    );
    assert!(
        !names(&mut r).iter().any(|n| n == "C_START_INSTANCE_SKILL_EX"),
        "deferred input must not replay after death"
    );
    g.close(&mut r.dispatch).unwrap();
}

#[test]
fn gunner_projectiles_isolate_individual_shots_pass_unmatched_and_expire_abandoned() {
    fn stage(r: &mut Rig, action: u32) -> u64 {
        r.packet(
            "S_ACTION_STAGE",
            json!({"gameId":111,"skill":61101,"stage":0,"speed":1,"id":action,"loc":{"x":1,"y":2,"z":3}}),
            true,
        );
        take(r)
            .into_iter()
            .find(|(n, _)| n == "S_START_USER_PROJECTILE")
            .unwrap()
            .1["id"]
            .as_u64()
            .unwrap()
    }
    fn server_proj(r: &mut Rig, real: u64) -> bool {
        r.packet(
            "S_START_USER_PROJECTILE",
            json!({"gameId":111,"skill":61120,"id":real,"loc":{"x":1,"y":2,"z":3}}),
            false,
        )
        .is_some()
    }

    // 1. Unmatched server projectile passes through visibly.
    let Some((mut r, g)) = gunner() else { return; };
    assert_eq!((server_proj(&mut r, 9001), names(&mut r)), (true, vec![]));
    g.close(&mut r.dispatch).unwrap();

    // 2. Two early hits match their individual server confirmations.
    let Some((mut r, g)) = gunner() else { return; };
    let a = stage(&mut r, 71);
    let b = stage(&mut r, 72);
    assert_ne!(a, b);
    for fake in [a, b] {
        assert!(r
            .packet("C_HIT_USER_PROJECTILE", json!({"id":fake,"end":true}), false)
            .is_none());
    }
    let mut batches = vec![];
    for real in [9001, 9002] {
        assert!(!server_proj(&mut r, real));
        batches.push(
            take(&mut r)
                .into_iter()
                .filter(|(n, _)| n == "C_HIT_USER_PROJECTILE")
                .map(|(_, p)| p["id"].as_u64().unwrap())
                .collect::<Vec<_>>(),
        );
    }
    assert_eq!(batches, vec![vec![9001], vec![9002]]);
    g.close(&mut r.dispatch).unwrap();

    // 3. Second confirmation never overwrites first confirmed shot.
    let Some((mut r, g)) = gunner() else { return; };
    let a = stage(&mut r, 71);
    assert!(!server_proj(&mut r, 9001));
    let b = stage(&mut r, 72);
    assert!(!server_proj(&mut r, 9002));
    let mut routed = vec![];
    for fake in [a, b] {
        let bytes = r.packet("C_HIT_USER_PROJECTILE", json!({"id":fake,"end":true}), false);
        routed.push(bytes.map(|p| {
            decode(&mut r, "C_HIT_USER_PROJECTILE", &p)["id"]
                .as_u64()
                .unwrap()
        }));
    }
    assert_eq!(routed, vec![Some(9001), Some(9002)]);
    g.close(&mut r.dispatch).unwrap();

    // 4. Abandoned prediction expires after TTL so a later real shot passes through.
    let Some((mut r, g)) = gunner() else { return; };
    let _abandoned = stage(&mut r, 73);
    r.advance(11_000);
    assert!(server_proj(&mut r, 9005), "expired entry stole a later server projectile");
    g.close(&mut r.dispatch).unwrap();
}

#[test]
fn late_reaction_end_cannot_clear_newer_action_while_matching_end_still_clears() {
    let Some((mut r, g)) = setup(0) else { return; };
    r.packet(
        "S_ACTION_STAGE",
        json!({"gameId":111,"id":700,"skill":{"id":40100,"type":2},"stage":0,"speed":1,"loc":{"x":1,"y":2,"z":3},"animSeq":[{"duration":100,"xyRate":1,"zRate":1,"distance":0}]}),
        false,
    );
    r.advance(10);
    r.packet(
        "S_ACTION_STAGE",
        json!({"gameId":111,"id":701,"skill":{"id":10100,"type":1},"stage":0,"speed":1,"loc":{"x":1,"y":2,"z":3}}),
        false,
    );
    let new = r.host.kernel.core.action_snap();
    assert!(new.in_action && new.last_stage_skill == 10100);
    r.advance(11);
    r.packet(
        "S_ACTION_END",
        json!({"gameId":111,"id":700,"skill":{"id":40100,"type":2},"type":0,"loc":{"x":1,"y":2,"z":3}}),
        false,
    );
    let after = r.host.kernel.core.action_snap();
    assert_eq!(
        (
            after.in_action,
            after.last_stage_id,
            after.server_in_action,
            after.server_stage_id,
        ),
        (true, new.last_stage_id, Some(true), 701)
    );
    g.close(&mut r.dispatch).unwrap();

    // Matching reaction end still clears both local and server action state.
    let Some((mut r, g)) = setup(0) else { return; };
    r.packet(
        "S_ACTION_STAGE",
        json!({"gameId":111,"id":700,"skill":{"id":40100,"type":2},"stage":0,"speed":1,"loc":{"x":1,"y":2,"z":3},"animSeq":[{"duration":100,"xyRate":1,"zRate":1,"distance":0}]}),
        false,
    );
    r.advance(10);
    r.packet(
        "S_ACTION_END",
        json!({"gameId":111,"id":700,"skill":{"id":40100,"type":2},"type":0,"loc":{"x":1,"y":2,"z":3}}),
        false,
    );
    let ended = r.host.kernel.core.action_snap();
    assert_eq!((ended.in_action, ended.server_in_action), (false, Some(false)));
    g.close(&mut r.dispatch).unwrap();
}

#[test]
fn campfire_cooldown_timer_ignores_other_players_and_stops_on_lobby() {
    let Some((mut r, g)) = setup(0) else { return; };
    r.packet("S_USER_STATUS", json!({"gameId":111,"status":1}), false);
    r.packet(
        "S_START_COOLTIME_SKILL",
        json!({"skill":10100,"cooldown":1000}),
        false,
    );
    let cd = r.host.kernel.core.cooldown_data(10100, true).unwrap();
    let before = cd.lock().unwrap()["cooldown"].clone();
    // Foreign campfire must not accelerate local cooldown.
    r.packet("S_USER_STATUS", json!({"gameId":222,"status":2}), false);
    r.advance(300);
    assert_eq!(cd.lock().unwrap()["cooldown"], before);

    // Local campfire accelerates cooldown even if another player enters combat.
    r.packet("S_USER_STATUS", json!({"gameId":111,"status":2}), false);
    r.packet("S_USER_STATUS", json!({"gameId":222,"status":1}), false);
    r.advance(600);
    let after_local = crate::prediction::host::number(&cd.lock().unwrap()["cooldown"]);
    assert_eq!(after_local, crate::prediction::host::number(&before) - 300.);

    // Lobby return stops the campfire interval.
    r.packet("S_RETURN_TO_LOBBY", json!({}), false);
    r.advance(1200);
    assert_eq!(
        crate::prediction::host::number(&cd.lock().unwrap()["cooldown"]),
        after_local
    );
    g.close(&mut r.dispatch).unwrap();
}

#[test]
fn linked_cooldown_rollback_keeps_fresh_server_confirmation() {
    let Some((mut r, g)) = setup(0) else { return; };
    let Some(root) = legacy_root() else { return; };
    let config: Value =
        serde_json::from_slice(&std::fs::read(root.join("skills.json")).unwrap()).unwrap();
    let table = crate::prediction::skills::table::parse(
        &std::fs::read(root.join("skills/female/elin/Warrior.json")).unwrap(),
    )
    .unwrap();
    r.host
        .kernel
        .tables
        .replace(table, config["warrior"].clone())
        .unwrap();
    r.host
        .runtime
        .clone()
        .emit(&mut r.dispatch, "prediction.skills.loaded", &Value::Null);
    r.packet(
        "S_PLAYER_STAT_UPDATE",
        json!({"attackSpeed":120,"attackSpeedBonus":0,"stamina":5000}),
        false,
    );
    r.packet(
        "S_SKILL_LIST",
        json!({"skills":[{"id":360100,"active":true},{"id":40900,"active":true}]}),
        false,
    );
    r.packet(
        "S_ACTION_STAGE",
        json!({"gameId":111,"skill":360100,"stage":0,"speed":1,"id":42}),
        true,
    );
    r.advance(295);
    assert!(r.host.kernel.core.is_on_cooldown_base(40900));
    r.advance(320);
    r.packet(
        "S_START_COOLTIME_SKILL",
        json!({"skill":40900,"cooldown":5800}),
        false,
    );
    r.dispatch.emitted_packets.clear();
    r.advance(455);
    let c = &r.host.kernel.core;
    let local = c.cooldown_data(40900, false).unwrap().lock().unwrap()["cooldown"].clone();
    let server = c.cooldown_data(40900, true).unwrap().lock().unwrap()["cooldown"].clone();
    let reset: Vec<_> = take(&mut r)
        .into_iter()
        .filter(|(n, _)| n == "S_DECREASE_COOLTIME_SKILL")
        .map(|(_, p)| id(&p["skill"]))
        .collect();
    assert_eq!(local, server, "linked server cooldown wiped; resets {reset:?}");
    assert_eq!(reset, vec![360100]);
    g.close(&mut r.dispatch).unwrap();
}

#[test]
fn character_switch_clears_state_while_map_transfer_preserves_cooldowns() {
    let Some((mut r, g)) = setup(0) else { return; };
    r.packet(
        "S_START_COOLTIME_SKILL",
        json!({"skill":10100,"cooldown":30000}),
        false,
    );
    r.packet("C_START_SKILL", json!({"skill":10100}), false);
    r.packet(
        "S_ACTION_STAGE",
        json!({"gameId":111,"skill":10100,"id":55,"stage":0,"speed":1}),
        true,
    );
    // Ordinary zone change preserves cooldowns.
    r.packet("S_LOAD_TOPO", json!({"zone":22}), false);
    assert!(r.host.kernel.core.is_on_cooldown_base(10100));

    // Character switch clears cooldowns, action, and cached requests.
    r.packet("S_RETURN_TO_LOBBY", json!({}), false);
    r.packet(
        "S_LOGIN",
        json!({"gameId":222,"templateId":10102,"name":"Second","alive":true}),
        false,
    );
    assert_eq!(r.host.kernel.library.game_id(), 222);
    let c = &r.host.kernel.core;
    assert_eq!(
        (
            c.is_on_cooldown_base(1),
            c.is_on_cooldown_base(10100),
            c.action_snap().in_action,
            c.packet_for_skill(10100).is_some(),
        ),
        (false, false, false, false)
    );
    g.close(&mut r.dispatch).unwrap();
}

#[test]
fn instance_arrow_keeps_original_targets_and_skips_when_action_is_replaced() {
    // 1. Fast next input during the same action keeps original targets & endpoint.
    let Some((mut r, g)) = setup(0) else { return; };
    assert!(r
        .packet(
            "C_START_INSTANCE_SKILL",
            json!({"skill":10100,"loc":{"x":1,"y":2,"z":3},"w":1,"targets":[{"arrowId":1,"gameId":222}],"endpoints":[{"x":9,"y":8,"z":7}]}),
            false,
        )
        .is_none());
    r.advance(12);
    let aid = r.host.kernel.core.action_snap().last_stage_id;
    r.advance(13);
    r.packet(
        "C_START_INSTANCE_SKILL",
        json!({"skill":30300,"loc":{"x":1,"y":2,"z":3},"w":1,"targets":[{"arrowId":2,"gameId":333}],"endpoints":[{"x":100,"y":90,"z":80}]}),
        false,
    );
    r.advance(15);
    let arrow = take(&mut r)
        .into_iter()
        .find(|(n, _)| n == "S_INSTANCE_ARROW")
        .unwrap()
        .1;
    assert_eq!(
        (
            id(&arrow["actionId"]),
            id(&arrow["skill"]),
            id(&arrow["targets"][0]["gameId"]),
            id(&arrow["endpoints"][0]["x"]),
        ),
        (aid, 10100, 222, 9)
    );
    g.close(&mut r.dispatch).unwrap();

    // 2. Full action replacement before the 3ms callback suppresses the stale arrow.
    let Some((mut r, g)) = setup(0) else { return; };
    assert!(r
        .packet(
            "C_START_INSTANCE_SKILL",
            json!({"skill":10100,"loc":{"x":1,"y":2,"z":3},"w":1,"targets":[{"arrowId":1,"gameId":222}],"endpoints":[{"x":9,"y":8,"z":7}]}),
            false,
        )
        .is_none());
    r.advance(12);
    r.dispatch.emitted_packets.clear();
    r.advance(13);
    r.packet(
        "S_ACTION_STAGE",
        json!({"gameId":111,"id":999,"skill":20200,"stage":0,"speed":1,"loc":{"x":1,"y":2,"z":3}}),
        true,
    );
    r.dispatch.emitted_packets.clear();
    r.advance(16);
    assert!(
        !names(&mut r).iter().any(|n| n == "S_INSTANCE_ARROW"),
        "stale arrow emitted after action replacement"
    );
    g.close(&mut r.dispatch).unwrap();
}

#[test]
fn shuriken_history_isolates_characters_while_suppressing_same_character_duplicates() {
    let Some((mut r, g)) = setup(11) else { return; };
    let Some(root) = legacy_root() else { return; };
    let config: Value =
        serde_json::from_slice(&std::fs::read(root.join("skills.json")).unwrap()).unwrap();
    let table = crate::prediction::skills::table::parse(
        &std::fs::read(root.join("skills/female/elin/Ninja.json")).unwrap(),
    )
    .unwrap();
    for who in [111u64, 222u64] {
        if who == 222 {
            r.packet("S_RETURN_TO_LOBBY", json!({}), false);
            r.advance(2000);
            r.packet(
                "S_LOGIN",
                json!({"gameId":222,"templateId":10112,"name":"New","alive":true}),
                false,
            );
        }
        r.host
            .kernel
            .tables
            .replace(table.clone(), config["ninja"].clone())
            .unwrap();
        r.host
            .runtime
            .clone()
            .emit(&mut r.dispatch, "prediction.skills.loaded", &Value::Null);
        r.packet(
            "S_PLAYER_STAT_UPDATE",
            json!({"attackSpeed":100,"attackSpeedBonus":0,"stamina":5000}),
            false,
        );
        let stage = json!({"gameId":who,"skill":210150,"stage":0,"speed":1,"id":42,"loc":{"x":1,"y":2,"z":3}});
        assert!(
            r.packet("S_ACTION_STAGE", stage.clone(), false).is_some(),
            "first stage for gameId {who} was suppressed"
        );
        assert!(
            r.packet("S_ACTION_STAGE", stage, false).is_none(),
            "duplicate stage for gameId {who} was not suppressed"
        );
        r.packet(
            "S_ACTION_END",
            json!({"gameId":who,"id":42,"skill":210150,"type":0}),
            false,
        );
    }
    g.close(&mut r.dispatch).unwrap();
}

#[test]
fn abnormality_begin_and_refresh_preserve_infinite_and_clamp_short_durations() {
    for name in ["S_ABNORMALITY_BEGIN", "S_ABNORMALITY_REFRESH"] {
        let Some((mut r, g)) = setup(0) else { return; };
        if name == "S_ABNORMALITY_REFRESH" {
            for abn_id in [55555u32, 55556, 55557] {
                r.packet(
                    "S_ABNORMALITY_BEGIN",
                    json!({"target":111,"source":111,"id":abn_id,"duration":2147483647,"stacks":1}),
                    false,
                );
            }
            r.dispatch.emitted_packets.clear();
        }
        let inf = r
            .packet(
                name,
                json!({"target":111,"source":111,"id":55555,"duration":2147483647,"stacks":2}),
                false,
            )
            .unwrap();
        assert_eq!(decode(&mut r, name, &inf)["duration"], 2147483647);
        r.dispatch.emitted_packets.clear();
        r.advance(5_000);
        assert!(
            !names(&mut r).iter().any(|n| n == "S_ABNORMALITY_END"),
            "{name} scheduled premature expiration for infinite abnormality"
        );

        let short_raw = r
            .packet(
                name,
                json!({"target":111,"source":111,"id":55556,"duration":40,"stacks":3}),
                false,
            )
            .unwrap();
        let short_dur = decode(&mut r, name, &short_raw)["duration"].as_i64().unwrap();
        assert!((0..=40).contains(&short_dur), "{name} 40ms decoded as {short_dur}");

        let normal_raw = r
            .packet(
                name,
                json!({"target":111,"source":111,"id":55557,"duration":1000,"stacks":4}),
                false,
            )
            .unwrap();
        assert_eq!(decode(&mut r, name, &normal_raw)["duration"], 940);
        g.close(&mut r.dispatch).unwrap();
    }
}

#[test]
fn off_provides_full_passthrough_for_gunner_instance_and_reaction_position() {
    let Some((mut r, g)) = gunner() else { return; };
    off(&mut r);
    let forwarded = r
        .packet("C_START_INSTANCE_SKILL", json!({"skill":71003}), false)
        .is_some();
    assert_eq!((forwarded, names(&mut r)), (true, vec![]));
    g.close(&mut r.dispatch).unwrap();

    let Some((mut r, g)) = setup(0) else { return; };
    off(&mut r);
    let raw = r
        .packet("S_REQUEST_REACTION_POS_TICK", json!({"tick":0}), false)
        .unwrap();
    let tick = decode(&mut r, "S_REQUEST_REACTION_POS_TICK", &raw)["tick"].clone();
    let forwarded = r
        .packet(
            "C_UPDATE_REACTION_POS",
            json!({"loc":{"x":1,"y":2,"z":3}}),
            false,
        )
        .is_some();
    r.advance(500);
    assert_eq!((tick, forwarded, names(&mut r)), (json!(0), true, vec![]));

    // Re-enabling restores synthetic 500ms tick polling cleanly.
    on(&mut r);
    r.advance(1000);
    assert_eq!(names(&mut r), vec!["S_REQUEST_REACTION_POS_TICK"]);
    g.close(&mut r.dispatch).unwrap();
}

#[test]
fn disk_config_disable_and_reenable_restores_prediction() {
    let Some((mut r, g)) = setup(0) else { return; };
    let config_path = r.root().join("config.json");
    std::fs::write(
        &config_path,
        serde_json::to_vec_pretty(&json!({
            "enabled": true,
            "block": true,
            "jaunt": true,
            "debug": false,
            "dash": 25,
            "delay": 0
        }))
        .unwrap(),
    )
    .unwrap();
    g.reload_settings(&mut r.dispatch).unwrap();
    assert!(r.host.enabled(Some(10100)).unwrap());
    start(&mut r);
    r.advance(25);
    assert!(
        names(&mut r).iter().any(|n| n == "S_ACTION_STAGE"),
        "initial enabled cast must predict"
    );

    // Disable via config.json + reload_settings (same path as UI Settings toggle).
    std::fs::write(
        &config_path,
        serde_json::to_vec_pretty(&json!({
            "enabled": false,
            "block": true,
            "jaunt": true,
            "debug": false,
            "dash": 25,
            "delay": 0
        }))
        .unwrap(),
    )
    .unwrap();
    g.reload_settings(&mut r.dispatch).unwrap();
    assert!(!r.host.enabled(None).unwrap());
    r.dispatch.emitted_packets.clear();
    assert!(r
        .packet(
            "C_START_SKILL",
            json!({"skill":10100,"loc":{"x":1,"y":2,"z":3},"dest":{"x":0,"y":0,"z":0},"w":1,"moving":false,"continue":false}),
            false,
        )
        .is_some());
    r.advance(50);
    assert!(
        !names(&mut r).iter().any(|n| n == "S_ACTION_STAGE"),
        "disabled cast must pass through without prediction"
    );

    // Let the already-running 500ms first animation finish while disabled so we verify
    // it ends cleanly without synthesizing any further stages.
    r.advance(550);
    assert!(!r.host.kernel.core.action_snap().in_action);

    // Re-enable via config.json + reload_settings and verify prediction returns cleanly.
    std::fs::write(
        &config_path,
        serde_json::to_vec_pretty(&json!({
            "enabled": true,
            "block": true,
            "jaunt": true,
            "debug": false,
            "dash": 25,
            "delay": 0
        }))
        .unwrap(),
    )
    .unwrap();
    g.reload_settings(&mut r.dispatch).unwrap();
    assert!(r.host.enabled(Some(10100)).unwrap());
    r.dispatch.emitted_packets.clear();
    start(&mut r);
    r.advance(600);
    assert!(
        names(&mut r).iter().any(|n| n == "S_ACTION_STAGE"),
        "re-enabled cast must resume prediction"
    );
    g.close(&mut r.dispatch).unwrap();
}

#[test]
fn pr_command_persists_enabled_flag_and_survives_subsequent_disk_reload() {
    let Some((mut r, g)) = setup(0) else { return; };
    let config_path = r.root().join("config.json");
    std::fs::write(
        &config_path,
        serde_json::to_vec_pretty(&json!({
            "enabled": true,
            "block": true,
            "jaunt": true,
            "debug": false,
            "dash": 25,
            "delay": 0
        }))
        .unwrap(),
    )
    .unwrap();
    g.reload_settings(&mut r.dispatch).unwrap();

    off(&mut r);
    let saved_off: Value = serde_json::from_slice(&std::fs::read(&config_path).unwrap()).unwrap();
    assert_eq!(saved_off["enabled"], json!(false));

    on(&mut r);
    let saved_on: Value = serde_json::from_slice(&std::fs::read(&config_path).unwrap()).unwrap();
    assert_eq!(saved_on["enabled"], json!(true));

    // Edit an unrelated field on disk and reload; PR must remain enabled and predicting.
    let mut edited = saved_on;
    edited["dash"] = json!(30);
    std::fs::write(&config_path, serde_json::to_vec_pretty(&edited).unwrap()).unwrap();
    g.reload_settings(&mut r.dispatch).unwrap();
    assert!(r.host.kernel.settings.enabled());
    assert_eq!(r.host.kernel.settings.dash(), 30.0);
    assert!(r.host.enabled(Some(10100)).unwrap());
    start(&mut r);
    r.advance(25);
    assert!(
        names(&mut r).iter().any(|n| n == "S_ACTION_STAGE"),
        "PR must remain predicting after /8 pr on + unrelated disk edit reload"
    );
    g.close(&mut r.dispatch).unwrap();
}

#[test]
fn reload_and_unload_load_while_logged_in_hydrates_tables_and_preserves_state() {
    use crate::{
        chat::Chat,
        client_data::ClientData,
        game::GameState,
        game_model::Model,
        ports::{Manager, Services},
        prediction::data::Records,
        query::Broker,
        runtime::{Runtime, Scope},
        session::ClientServices,
        settings::Bank,
    };
    use std::collections::{HashMap, HashSet};

    let Some(source) = crate::test_env::reference_dir() else { return; };
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let pr_dir = root.join("modules/ping-remover-legacy");
    let warrior_dir = pr_dir.join("skills/male/human");
    std::fs::create_dir_all(&warrior_dir).unwrap();
    std::fs::write(
        pr_dir.join("skills.json"),
        serde_json::to_vec_pretty(&json!({"warrior": {}, "lancer": {}})).unwrap(),
    )
    .unwrap();
    let table_json = json!({
        "10100": {
            "type": "normal",
            "typeId": 1,
            "animLength": [500],
            "distance": [0],
            "categories": [],
            "appliedEffects": {},
            "cancels": {},
            "noNeedWeapon": true,
            "fixedSpeed": true
        }
    });
    std::fs::write(
        warrior_dir.join("Warrior.json"),
        serde_json::to_vec_pretty(&table_json).unwrap(),
    )
    .unwrap();
    std::fs::write(
        warrior_dir.join("Lancer.json"),
        serde_json::to_vec_pretty(&table_json).unwrap(),
    )
    .unwrap();
    let ping_dir = root.join("modules/ping");
    std::fs::create_dir_all(&ping_dir).unwrap();
    std::fs::write(
        ping_dir.join("config.json"),
        serde_json::to_vec_pretty(&json!({
            "maxPingCacheSize": 10,
            "maxAcceptedJitter": 350,
            "fakePing": false,
            "usingVPN": false, // Legacy opt-out must no longer select the TCP sampler.
            "pingRenewTimer": 100
        }))
        .unwrap(),
    )
    .unwrap();
    std::fs::write(
        pr_dir.join("config.json"),
        serde_json::to_vec_pretty(&json!({
            "enabled": true,
            "block": true,
            "jaunt": true,
            "debug": false,
            "dash": 25,
            "delay": 0
        }))
        .unwrap(),
    )
    .unwrap();

    let catalog = Arc::new(toolbox_core::ProtocolCatalog::load(&source.join("data"), "pc", 100).unwrap());
    let padding = Arc::new(
        toolbox_core::PaddingTable::load_from_file(
            &source.join("node_modules/tera-network-proxy/lib/connection/integrity/data/padding.json"),
        )
        .unwrap(),
    );
    let mut dispatch = Dispatch::new(catalog, padding, 376012, 100, 2, "pc", true);
    let mut runtime = Runtime::default();
    let base_time = 1_700_000_001_000u64;
    let time = Arc::new(std::sync::atomic::AtomicU64::new(base_time));
    let clock_ref = time.clone();
    let wall: crate::ports::Millis =
        Arc::new(move || clock_ref.load(std::sync::atomic::Ordering::Acquire));
    runtime.set_clock(wall.clone());

    let sent = Arc::new(std::sync::Mutex::new(vec![]));
    let out = sent.clone();
    let broker = Broker::new(
        Arc::new(move |_, _, payload| {
            out.lock().unwrap().push(payload);
            Ok(())
        }),
        wall.clone(),
    );
    let client_data = ClientData::start(1, 100, broker.clone()).unwrap();
    let classes = [
        "warrior",
        "lancer",
        "slayer",
        "berserker",
        "sorcerer",
        "archer",
        "priest",
        "elementalist",
        "soulless",
        "engineer",
        "fighter",
        "assassin",
        "glaiver",
    ];
    let users: Vec<_> = classes
        .iter()
        .enumerate()
        .map(|(index, class)| {
            json!({"attributes":{"id":10101+index,"class":class,"race":"human","gender":"male"}})
        })
        .collect();
    for (index, result) in [
        json!(users),
        json!([]),
        json!([]),
        json!([]),
        json!([]),
        json!([]),
        json!([]),
    ]
    .into_iter()
    .enumerate()
    {
        let request = sent.lock().unwrap()[index].clone();
        broker
            .receive(1, json!({"id":request["id"],"success":true,"data":result}))
            .unwrap();
        client_data.poll().unwrap();
    }
    let state_owner = runtime.load("tera-game-state", Scope::Network(1)).unwrap();
    let model =
        Model::install(client_data.clone(), &mut runtime, &state_owner, &mut dispatch, wall.clone())
            .unwrap();
    let bank = Bank::new(root);
    let chat = Chat::install(
        &mut runtime,
        &mut dispatch,
        bank.get("command").unwrap(),
        "eme",
        "live",
    )
    .unwrap();
    let pr_cache = Arc::new(std::sync::Mutex::new(SessionCache {
        records: Some(Records::from_profile_fixture(json!({
            "userData": {
                "10101": {"id": 10101, "class": "Warrior", "race": "human", "gender": "male"},
                "10102": {"id": 10102, "class": "Lancer", "race": "human", "gender": "male"}
            },
            "continentChannelType": {},
            "skillConfigInfo": {},
            "abnormality": {},
            "passivity": {},
            "ccInfo": {},
            "npcData": {},
            "knockdownInfo": {},
            "loaded": true
        }))),
        ..Default::default()
    }));
    let services = Services {
        logger: Default::default(),
        wake: Default::default(),
        ping: Default::default(),
        tcp_stats: Default::default(),
        library: Default::default(),
        publisher: "eme".into(),
        game: Arc::new(GameState::default()),
        model: Some(model),
        client: Some(ClientServices {
            logger: None,
            game_pid: 0,
            input: Some(Arc::new(NoInput)),
            translation: None,
            external: None,
            client_id: 1,
            server_id: json!(1),
            server_name: "fixture".into(),
            language: String::new(),
            queries: broker,
            data: Some(client_data),
            settings: bank.clone(),
            random: Arc::new(|| 0.5),
        }),
        settings: bank,
        random: Arc::new(|| 0.5),
        labels: HashMap::new(),
        reloadable: HashSet::from([
            "library".into(),
            "ping".into(),
            "ping-remover-legacy".into(),
        ]),
        pr_cache: pr_cache.clone(),
    };
    let deps: HashMap<String, Vec<String>> = [
        ("ping", vec!["library"]),
        ("ping-remover-legacy", vec!["library", "ping", "tera-game-state"]),
    ]
    .into_iter()
    .map(|(k, v)| (k.into(), v.into_iter().map(str::to_owned).collect()))
    .collect();
    let available: HashSet<String> = ["library", "ping", "ping-remover-legacy"]
        .into_iter()
        .map(str::to_owned)
        .collect();
    let ping_service = services.ping.clone();
    let manager = Manager::new(root, available, deps, runtime.clone(), chat, wall, services);
    manager.load("library", &mut dispatch).unwrap();
    manager.load("ping", &mut dispatch).unwrap();
    manager.load("ping-remover-legacy", &mut dispatch).unwrap();

    let send_pkt = |dispatch: &mut Dispatch, name: &str, data: Value| -> Option<Vec<u8>> {
        let (ver, _) = dispatch.get_compiled_definition(name, None).unwrap();
        let event = crate::packet::event(dispatch, name, ver, &data).unwrap();
        let bytes = dispatch.write_packet_bytes(name, Some(ver), &event).unwrap();
        dispatch.handle(bytes, name.starts_with("S_"), false).unwrap()
    };
    let emitted_names = |dispatch: &mut Dispatch| -> Vec<String> {
        std::mem::take(&mut dispatch.emitted_packets)
            .into_iter()
            .map(|p| {
                let op = u16::from_le_bytes([p.data[2], p.data[3]]);
                dispatch.resolve_message(op).unwrap().0
            })
            .collect()
    };
    let advance_to = |runtime: &Runtime, dispatch: &mut Dispatch, time: &std::sync::atomic::AtomicU64, elapsed: u64| {
        let now = base_time + elapsed;
        time.store(now, std::sync::atomic::Ordering::Release);
        runtime.clone().advance(dispatch, now).unwrap();
    };
    let assert_predicts = |runtime: &Runtime, dispatch: &mut Dispatch, time: &std::sync::atomic::AtomicU64, t: u64, label: &str| {
        dispatch.emitted_packets.clear();
        let forwarded = send_pkt(
            dispatch,
            "C_START_SKILL",
            json!({"skill":10100,"loc":{"x":1,"y":2,"z":3},"dest":{"x":0,"y":0,"z":0},"w":1,"moving":false,"continue":false}),
        );
        assert!(forwarded.is_none(), "{label}: C_START_SKILL should be predicted (intercepted)");
        advance_to(runtime, dispatch, time, t);
        let emitted = emitted_names(dispatch);
        assert!(
            emitted.iter().any(|n| n == "S_ACTION_STAGE"),
            "{label}: expected S_ACTION_STAGE, got {emitted:?}"
        );
    };

    // 1. Initial login + populate Core & Effects state.
    send_pkt(
        &mut dispatch,
        "S_LOGIN",
        json!({"gameId":111,"templateId":10101,"name":"Hero","alive":true}),
    );
    send_pkt(
        &mut dispatch,
        "S_SKILL_LIST",
        json!({"skills":[{"id":10100,"active":true},{"id":999001,"active":false}]}),
    );
    send_pkt(
        &mut dispatch,
        "S_CREST_INFO",
        json!({"crests":[{"id":2001,"enable":true}]}),
    );
    send_pkt(
        &mut dispatch,
        "S_SKILL_CATEGORY",
        json!({"category":5001,"enabled":false}),
    );
    send_pkt(
        &mut dispatch,
        "S_LOAD_EP_INFO",
        json!({"perks":[{"id":3001,"level":2}]}),
    );
    send_pkt(
        &mut dispatch,
        "S_RP_SKILL_POLISHING_LIST",
        json!({"optionEffects":[{"id":4001,"active":true}],"levelEffects":[]}),
    );
    send_pkt(
        &mut dispatch,
        "S_ABNORMALITY_BEGIN",
        json!({"target":111,"source":111,"id":100201,"duration":2147483647,"stacks":1}),
    );
    assert_predicts(&runtime, &mut dispatch, &time, 25, "initial login");

    // 2. Direct reload while logged in (no new S_LOGIN): tables hydrate, state survives, tick fires.
    assert!(manager.control("reload", "ping-remover-legacy", "", &mut dispatch).unwrap());
    let (core_after, effects_after) = {
        let cache = pr_cache.lock().unwrap();
        (cache.core.clone().unwrap(), cache.effects.clone().unwrap())
    };
    assert_eq!(core_after["skillList"]["passives"]["999001"], json!(true));
    assert_eq!(effects_after["glyphs"]["2001"], json!(true));
    assert_eq!(effects_after["category"]["5001"], json!(false));
    assert_eq!(effects_after["talents"]["3001"], json!(2));
    assert_eq!(effects_after["skillPolishing"]["4001"], json!(true));
    assert!(effects_after["abnormality"]["100201"].is_object());
    dispatch.emitted_packets.clear();
    advance_to(&runtime, &mut dispatch, &time, 600);
    assert!(
        emitted_names(&mut dispatch)
            .iter()
            .any(|n| n == "S_REQUEST_REACTION_POS_TICK"),
        "reload must restart S_REQUEST_REACTION_POS_TICK timer while logged in"
    );
    assert_predicts(&runtime, &mut dispatch, &time, 625, "after direct reload");

    // 3. Unload + Load while logged in (no new S_LOGIN).
    assert!(manager.unload("ping-remover-legacy", &mut dispatch).unwrap());
    assert!(manager.load("ping-remover-legacy", &mut dispatch).unwrap());
    assert_predicts(&runtime, &mut dispatch, &time, 650, "after unload+load");

    // 4. Transitive reload of library -> ping -> ping-remover-legacy while logged in.
    assert!(manager.control("reload", "library", "", &mut dispatch).unwrap());
    assert_predicts(&runtime, &mut dispatch, &time, 675, "after transitive library reload");

    // 5. Switching character while PR is unloaded must not carry over old character's state.
    assert!(manager.unload("ping-remover-legacy", &mut dispatch).unwrap());
    send_pkt(&mut dispatch, "S_RETURN_TO_LOBBY", json!({}));
    send_pkt(
        &mut dispatch,
        "S_LOGIN",
        json!({"gameId":222,"templateId":10102,"name":"Alt","alive":true}),
    );
    assert!(manager.load("ping-remover-legacy", &mut dispatch).unwrap());
    assert_predicts(&runtime, &mut dispatch, &time, 700, "after char switch while unloaded");
    assert!(manager.unload("ping-remover-legacy", &mut dispatch).unwrap());
    let (core_alt, effects_alt) = {
        let cache = pr_cache.lock().unwrap();
        assert_eq!(cache.character_game_id, 222);
        (cache.core.clone().unwrap(), cache.effects.clone().unwrap())
    };
    assert!(core_alt["skillList"]["passives"].get("999001").is_none());
    assert!(effects_alt["glyphs"].get("2001").is_none());
    assert!(effects_alt["category"].get("5001").is_none());
    assert!(effects_alt["talents"].get("3001").is_none());
    assert!(effects_alt["skillPolishing"].get("4001").is_none());
    assert!(effects_alt["abnormality"].get("100201").is_none());

    // With no Pinger module, a lost first probe must not stop sampling.
    send_pkt(&mut dispatch, "S_SPAWN_ME", json!({"gameId":222}));
    dispatch.emitted_packets.clear();
    for ms in [1200, 7200] {
        advance_to(&runtime, &mut dispatch, &time, ms);
        assert!(emitted_names(&mut dispatch).iter().any(|n| n == "C_REQUEST_GAMESTAT_PING"));
    }
    advance_to(&runtime, &mut dispatch, &time, 7356);
    send_pkt(&mut dispatch, "S_RESPONSE_GAMESTAT_PONG", json!({}));
    assert_eq!(ping_service.lock().unwrap().as_ref().unwrap().values().0, 156.);

    manager.shutdown(&mut dispatch).unwrap();
    runtime.shutdown(&mut dispatch);
}
