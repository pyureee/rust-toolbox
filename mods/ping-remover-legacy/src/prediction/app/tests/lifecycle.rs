//! Regression tests for prediction lifetime, invalidation, class helpers,
//! cooldown ownership, lobby boundaries, abnormality durations, and `pr off`.
use super::*;
use serde_json::Value;

pub(super) fn setup(job: u32) -> Option<(Rig, Arc<Graph>)> {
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

pub(super) fn take(r: &mut Rig) -> Vec<(String, Value)> {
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

pub(super) fn decode(r: &mut Rig, name: &str, raw: &[u8]) -> Value {
    let ver = r.host.kernel.packets.get(name, None).unwrap();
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

pub(super) fn gunner() -> Option<(Rig, Arc<Graph>)> {
    let (mut r, g) = setup(9)?;
    if let Some(reference) = crate::test_env::docs_json("native-prediction-full-reference.json") {
        *r.records.lock().unwrap() = json!({"abnormality":reference["scenarios"][9]["records"]});
    }
    let table = crate::prediction::skills::asura_gunner::load_value("female", "elin").unwrap();
    let config = crate::prediction::skills::asura_gunner::skill_config();
    r.host
        .kernel
        .tables
        .replace(table, config)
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
    r.native_runtime.clone().unload(&r.host.owner, &mut r.dispatch);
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
fn gunner_projectiles_are_disabled_matching_asura() {
    // Matches ping-remover-asura/libs/plugins/projectiles.js (immediate `return;`):
    // no synthetic S_START_USER_PROJECTILE, no C_START_INSTANCE_SKILL 7xx03 block,
    // and server projectiles pass through untouched.
    let Some((mut r, g)) = gunner() else { return; };
    r.packet(
        "S_ACTION_STAGE",
        json!({"gameId":111,"skill":61101,"stage":0,"speed":1,"id":71,"loc":{"x":1,"y":2,"z":3}}),
        true,
    );
    assert!(
        !names(&mut r)
            .iter()
            .any(|n| n == "S_START_USER_PROJECTILE"),
        "Asura disables fake Gunner projectile synthesis"
    );
    let server_forwarded = r
        .packet(
            "S_START_USER_PROJECTILE",
            json!({"gameId":111,"skill":61120,"id":9001,"loc":{"x":1,"y":2,"z":3}}),
            false,
        )
        .is_some();
    assert!(server_forwarded, "server Gunner projectile must pass through");
    r.packet(
        "S_ACTION_END",
        json!({"gameId":111,"skill":61101,"id":71,"type":0,"loc":{"x":1,"y":2,"z":3}}),
        true,
    );
    r.advance(0);
    r.host
        .kernel
        .tables
        .edit(71003, |v| {
            v["noNeedWeapon"] = json!(true);
            Ok(())
        })
        .unwrap();
    r.dispatch.emitted_packets.clear();
    let _ = r.packet(
        "C_START_INSTANCE_SKILL",
        json!({"skill":71003,"loc":{"x":1,"y":2,"z":3},"w":1,"targets":[],"endpoints":[]}),
        false,
    );
    assert!(
        !names(&mut r).iter().any(|n| n == "S_CANNOT_START_SKILL"),
        "Asura does not block Gunner 7xx03 instance skill in projectiles plugin"
    );
    r.advance(25);
    r.advance(26);
    let emitted = names(&mut r);
    assert!(
        emitted.iter().any(|n| n == "C_START_INSTANCE_SKILL")
            && emitted.iter().any(|n| n == "S_ACTION_STAGE"),
        "Asura allows Gunner 7xx03 to emulate normally, got: {emitted:?}"
    );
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
    assert!(reset.is_empty(), "the game never saw the predicted cooldown: {reset:?}");
    assert!(!r.host.kernel.core.is_on_cooldown_base(360100));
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
    use crate::prediction::data::Records;
    use std::collections::{HashMap, HashSet};
    use toolbox_core::Dispatch;
    use toolbox_native::{
        chat::Chat,
        client_data::ClientData,
        game::GameState,
        game_model::Model,
        ports::{Manager, Services},
        query::Broker,
        runtime::{Runtime, Scope},
        session::ClientServices,
        settings::Bank,
    };
    toolbox_native::plugins::use_built_in(&[&crate::PLUGIN]);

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
    std::fs::write(
        pr_dir.join("config.json"),
        serde_json::to_vec_pretty(&json!({
            "enabled": true,
            "block": true,
            "jaunt": true,
            "debug": false,
            "dash": 25,
            "delay": 0,
            "maxPingCacheSize": 10,
            "maxAcceptedJitter": 350,
            "fakePing": false,
            "usingVPN": false, // Legacy opt-out must no longer select the TCP sampler.
            "pingRenewTimer": 100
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
    seed_session_records(
        1,
        &bank,
        Records::from_profile_fixture(json!({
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
        })),
    );
    let bank_for_cache = bank.clone();
    let services = Services {
        shared: Default::default(),
        wake: Default::default(),
        ping: Default::default(),
        tcp_stats: Default::default(),
        library: Default::default(),
        publisher: "eme".into(),
        game: Arc::new(GameState::default()),
        model: Some(model),
        client: Some(ClientServices {
            shared: None,
            game_pid: 0,
            input: Some(Arc::new(NoInput)),
            web: None,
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
            "ping-remover-legacy".into(),
        ]),
        lancer_blocks_predicted: Default::default(),
        ping_cache: Default::default(),
    };
    let deps: HashMap<String, Vec<String>> = [
        ("ping-remover-legacy", vec!["library", "tera-game-state"]),
    ]
    .into_iter()
    .map(|(k, v)| (k.into(), v.into_iter().map(str::to_owned).collect()))
    .collect();
    let available: HashSet<String> = ["library", "ping-remover-legacy"]
        .into_iter()
        .map(str::to_owned)
        .collect();
    let ping_service = services.ping.clone();
    let manager = Manager::new(root, available, deps, runtime.clone(), chat, wall, services);
    manager.load("library", &mut dispatch).unwrap();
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
    assert!(manager.control("reload", "ping-remover-legacy", &mut dispatch).unwrap());
    let (core_after, effects_after) = {
        let (_, core, effects) = session_cache_snapshot(1, &bank_for_cache).unwrap();
        (core.unwrap(), effects.unwrap())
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

    // 4. Transitive reload of library -> ping-remover-legacy while logged in.
    assert!(manager.control("reload", "library", &mut dispatch).unwrap());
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
        let (char_id, core, effects) = session_cache_snapshot(1, &bank_for_cache).unwrap();
        assert_eq!(char_id, 222);
        (core.unwrap(), effects.unwrap())
    };
    assert!(core_alt["skillList"]["passives"].get("999001").is_none());
    assert!(effects_alt["glyphs"].get("2001").is_none());
    assert!(effects_alt["category"].get("5001").is_none());
    assert!(effects_alt["talents"].get("3001").is_none());
    assert!(effects_alt["skillPolishing"].get("4001").is_none());
    assert!(effects_alt["abnormality"].get("100201").is_none());

    // Without Ping Remover nothing measures. With no Pinger module, a lost first probe must
    // not stop sampling.
    assert!(ping_service.lock().unwrap().is_none());
    assert!(manager.load("ping-remover-legacy", &mut dispatch).unwrap());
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
    assert!(
        session_cache_snapshot(1, &bank_for_cache).is_none(),
        "Session shutdown must release cached PR records instead of leaking them across disconnects"
    );
}

#[test]
fn gunner_fast_pb_command_validation_override_and_disk_reload() {
    let Some((mut r, g)) = gunner() else { return; };
    r.chat.settings.toggle("silent_mode", false).unwrap();
    r.packet("S_SPAWN_ME", json!({"gameId": 111}), false);
    r.advance(0);
    r.advance(2000);
    r.dispatch.emitted_packets.clear();

    // Default fallback when `pb` is absent in config.json is 300ms (fast_pb.js).
    let pb_delay = |r: &Rig, skill: u32| -> Vec<(u32, bool, f64)> {
        r.host
            .kernel
            .tables
            .typed(skill)
            .unwrap()
            .abnormality_apply
            .iter()
            .filter(|e| [10152000, 10152001].contains(&e.id))
            .map(|e| (e.id, e.fixed, e.delay))
            .collect()
    };
    for skill in [40801, 40802, 40830] {
        assert_eq!(
            pb_delay(&r, skill),
            vec![(10152000, false, 300.0), (10152001, false, 300.0)]
        );
    }

    // Invalid inputs rejected with Asura's exact messages.
    r.host
        .kernel
        .commands
        .execute(&mut r.dispatch, &["pb".into(), "abc".into()])
        .unwrap();
    assert!(r
        .chat
        .logs()
        .last()
        .unwrap()
        .contains("Please enter a number to specify speed"));

    for bad in ["209", "421"] {
        r.host
            .kernel
            .commands
            .execute(&mut r.dispatch, &["pb".into(), bad.into()])
            .unwrap();
        assert!(r
            .chat
            .logs()
            .last()
            .unwrap()
            .contains("PB speed should be between [210, 420]"));
    }

    // Valid speed updates setting + all three PB skills immediately.
    r.host
        .kernel
        .commands
        .execute(&mut r.dispatch, &["pb".into(), "245".into()])
        .unwrap();
    assert!(r
        .chat
        .logs()
        .last()
        .unwrap()
        .contains("PB speed has been set to 245ms"));
    assert_eq!(r.host.kernel.settings.pb(), 245.0);
    for skill in [40801, 40802, 40830] {
        assert_eq!(
            pb_delay(&r, skill),
            vec![(10152000, false, 245.0), (10152001, false, 245.0)]
        );
    }

    // Disk reload updates PB speed live on reload_settings.
    let config_path = r.root().join("config.json");
    std::fs::write(
        &config_path,
        serde_json::to_vec_pretty(&json!({
            "enabled": true, "block": true, "jaunt": true, "debug": false,
            "dash": 25, "delay": 0, "pb": 210
        }))
        .unwrap(),
    )
    .unwrap();
    g.reload_settings(&mut r.dispatch).unwrap();
    assert_eq!(r.host.kernel.settings.pb(), 210.0);
    assert_eq!(
        pb_delay(&r, 40801),
        vec![(10152000, false, 210.0), (10152001, false, 210.0)]
    );

    g.close(&mut r.dispatch).unwrap();
    assert!(
        !r.host.kernel.commands.names().iter().any(|n| n == "pb"),
        "pb command must be removed on close"
    );
}

#[test]
fn gunner_instance_skill_ex_emits_instance_arrow_while_non_gunner_unchanged() {
    let Some((mut r, g)) = gunner() else { return; };
    r.packet(
        "C_START_INSTANCE_SKILL_EX",
        json!({
            "skill": 61101,
            "projectile": 777,
            "loc": {"x": 1, "y": 2, "z": 3},
            "dest": {"x": 45, "y": 55, "z": 6},
            "w": 1
        }),
        false,
    );
    r.dispatch.emitted_packets.clear();
    r.packet(
        "S_ACTION_STAGE",
        json!({"gameId": 111, "skill": 61101, "stage": 0, "speed": 1, "id": 88, "loc": {"x": 1, "y": 2, "z": 3}}),
        true,
    );
    // Drain the 0ms cooldown timer tick and then the 3ms S_INSTANCE_ARROW timer tick.
    r.advance(0);
    r.advance(4);
    let arrow = take(&mut r)
        .into_iter()
        .find(|(n, _)| n == "S_INSTANCE_ARROW")
        .expect("Gunner C_START_INSTANCE_SKILL_EX must synthesize S_INSTANCE_ARROW")
        .1;
    assert_eq!(id(&arrow["actionId"]), 88);
    assert_eq!(arrow["endpoints"][0]["x"], json!(45.0));
    assert_eq!(arrow["endpoints"][0]["y"], json!(55.0));
    g.close(&mut r.dispatch).unwrap();

    // Non-Gunner does NOT synthesize S_INSTANCE_ARROW from C_START_INSTANCE_SKILL_EX dest/projectile.
    let Some((mut r, g)) = setup(0) else { return; };
    r.packet(
        "C_START_INSTANCE_SKILL_EX",
        json!({
            "skill": 10100,
            "projectile": 777,
            "loc": {"x": 1, "y": 2, "z": 3},
            "dest": {"x": 45, "y": 55, "z": 6},
            "w": 1
        }),
        false,
    );
    r.dispatch.emitted_packets.clear();
    r.packet(
        "S_ACTION_STAGE",
        json!({"gameId": 111, "skill": 10100, "stage": 0, "speed": 1, "id": 89, "loc": {"x": 1, "y": 2, "z": 3}}),
        true,
    );
    r.advance(0);
    r.advance(4);
    assert!(!names(&mut r).iter().any(|n| n == "S_INSTANCE_ARROW"));
    g.close(&mut r.dispatch).unwrap();
}

#[test]
fn gunner_asura_chains_redirect_backtrack_arrow_and_mana_missile_charge_end() {
    let Some((mut r, g)) = gunner() else { return; };

    // 1. Mana Missiles (90100, typeId=25): delay=0 on press=true, wiggle=ping.avg (50), no targeting.
    let delay_90100 = r
        .host
        .evaluate(|e| {
            assert_eq!(e.wiggle(), 50.0);
            e.skill_delay(
                90100,
                crate::prediction::skills::evaluate::Request {
                    by_grant: false,
                    press: Some(true),
                    original: None,
                },
            )
        })
        .unwrap();
    assert_eq!(delay_90100, 0);

    // 2. Natural chain on 430101 from a skill with categories [91043, 10090] -> 430190 + S_CONNECT_SKILL_ARROW(430190).
    // Seed a running Gunner skill whose categories include [91043, 10090] and pendingStartTime=0.
    r.host
        .kernel
        .tables
        .edit(10100, |v| {
            v["categories"] = json!([91043, 10090]);
            v["cancels"]["pendingStartTime"] = json!(0);
            v["cancels"]["pendingEndTime"] = json!(5000);
            Ok(())
        })
        .unwrap();
    r.host
        .kernel
        .tables
        .edit(430101, |v| {
            v["noNeedWeapon"] = json!(true);
            Ok(())
        })
        .unwrap();
    r.host
        .kernel
        .tables
        .edit(430190, |v| {
            v["noNeedWeapon"] = json!(true);
            Ok(())
        })
        .unwrap();
    r.host
        .kernel
        .tables
        .edit(430131, |v| {
            v["noNeedWeapon"] = json!(true);
            Ok(())
        })
        .unwrap();
    r.packet(
        "S_ACTION_STAGE",
        json!({"gameId": 111, "skill": 10100, "stage": 0, "speed": 1, "id": 10, "loc": {"x": 1, "y": 2, "z": 3}}),
        true,
    );
    r.dispatch.emitted_packets.clear();
    assert!(r
        .packet(
            "C_START_SKILL",
            json!({"skill": 430101, "loc": {"x": 1, "y": 2, "z": 3}, "dest": {"x": 0, "y": 0, "z": 0}, "w": 1, "moving": false, "continue": false}),
            false,
        )
        .is_none());
    r.advance(25);
    let emitted = take(&mut r);
    let arrow = emitted
        .iter()
        .find(|(n, _)| n == "S_CONNECT_SKILL_ARROW")
        .expect("Asura Gunner 430101 chain must emit S_CONNECT_SKILL_ARROW")
        .1
        .clone();
    assert_eq!(id(&arrow["skill"]), 430190);
    assert_eq!(r.host.kernel.tables.arrow(430190).unwrap().skill, 430190);

    // 3. Abnormality redirect (10152331: 430101 -> 430131) without natural chain sets abn=true, skips arrow!
    r.packet(
        "S_ABNORMALITY_BEGIN",
        json!({"target": 111, "source": 111, "id": 10152331, "duration": 5000, "stacks": 1}),
        false,
    );
    r.host
        .kernel
        .tables
        .edit(10100, |v| {
            v["categories"] = json!([1]);
            Ok(())
        })
        .unwrap();
    r.packet(
        "S_ACTION_STAGE",
        json!({"gameId": 111, "skill": 10100, "stage": 0, "speed": 1, "id": 11, "loc": {"x": 1, "y": 2, "z": 3}}),
        true,
    );
    r.dispatch.emitted_packets.clear();
    assert!(r
        .packet(
            "C_START_SKILL",
            json!({"skill": 430101, "loc": {"x": 1, "y": 2, "z": 3}, "dest": {"x": 0, "y": 0, "z": 0}, "w": 1, "moving": false, "continue": false}),
            false,
        )
        .is_none());
    r.advance(60);
    let emitted = take(&mut r);
    assert!(
        !emitted.iter().any(|(n, _)| n == "S_CONNECT_SKILL_ARROW"),
        "abn redirect without chain must not emit S_CONNECT_SKILL_ARROW"
    );
    assert!(
        emitted
            .iter()
            .any(|(n, p)| n == "S_ACTION_STAGE" && id(&p["skill"]) == 430131),
        "redirected 430131 must start directly: {emitted:?}"
    );

    // 4. Redirect backtrack within <= 500ms of already-running 430131 reverts to original 430101 (type=6, code=666).
    // 430131's own abnormalityConsume.stage clears 10152331 at delay=0, so re-apply the redirect buff
    // (as a local/predicted buff) while 430131 is still active to exercise Asura's redirectHistory backtrack branch.
    r.packet(
        "S_ABNORMALITY_BEGIN",
        json!({"target": 111, "source": 111, "id": 10152331, "duration": 5000, "stacks": 1}),
        true,
    );
    let plan = r
        .host
        .evaluate(|e| {
            e.new_skill(
                430101,
                crate::prediction::skills::evaluate::Request {
                    by_grant: false,
                    press: None,
                    original: Some(430101),
                },
            )
        })
        .unwrap();
    assert_eq!(plan.skill, Some(430101));
    assert_eq!(plan.kind, Some(6));
    assert_eq!(plan.code, Some(666));
    assert!(!plan.has("chain"));
    assert!(plan.has("abn"));

    // 5. Gunner Mana Missiles charge release emits S_ACTION_END(type=44) before S_GRANT_SKILL.
    r.host
        .kernel
        .tables
        .edit(90100, |v| {
            v["noNeedWeapon"] = json!(true);
            Ok(())
        })
        .unwrap();
    r.host
        .kernel
        .tables
        .edit(90110, |v| {
            v["noNeedWeapon"] = json!(true);
            Ok(())
        })
        .unwrap();
    r.packet(
        "S_ACTION_STAGE",
        json!({"gameId": 111, "skill": 90100, "stage": 0, "speed": 1, "id": 12, "loc": {"x": 1, "y": 2, "z": 3}}),
        true,
    );
    r.advance(200);
    r.dispatch.emitted_packets.clear();
    assert!(r
        .packet(
            "C_PRESS_SKILL",
            json!({"skill": 90100, "press": false, "loc": {"x": 1, "y": 2, "z": 3}, "w": 1}),
            false,
        )
        .is_none());
    r.advance(250);
    r.advance(251);
    let seq = take(&mut r);
    let end_idx = seq
        .iter()
        .position(|(n, p)| n == "S_ACTION_END" && id(&p["skill"]) == 90100 && p["type"] == 44);
    let grant_idx = seq.iter().position(|(n, _)| n == "S_GRANT_SKILL");
    assert!(
        matches!((end_idx, grant_idx), (Some(e), Some(gr)) if e < gr),
        "Gunner charge release must emit S_ACTION_END(44) before S_GRANT_SKILL, got: {seq:?}"
    );
    g.close(&mut r.dispatch).unwrap();
}

/// What the skills are on cooldown for here, in the order of `expected`.
fn predicted_cooldowns(r: &Rig, expected: &[(u32, i64)]) -> Vec<(u32, i64)> {
    expected
        .iter()
        .filter_map(|&(skill, _)| {
            let entry = r.host.kernel.core.cooldown_data(skill, false)?;
            let cooldown = entry.lock().unwrap()["cooldown"].as_f64()?;
            Some((skill, cooldown as i64))
        })
        .collect()
}
#[test]
fn gunner_abnormalities_passivity_gating_level_conflict_and_cooldown_cdr_and_type261() {
    let Some((mut r, g)) = gunner() else { return; };
    *r.records.lock().unwrap() = json!({
        "abnormality": {
            "30030": {"id": 30030, "kind": 500, "level": 2, "time": 5000, "infinity": false, "bySkillCategory": [], "AbnormalityEffect": []},
            "30031": {"id": 30031, "kind": 500, "level": 3, "time": 5000, "infinity": false, "bySkillCategory": [], "AbnormalityEffect": []},
            "30032": {"id": 30032, "kind": 500, "level": 1, "time": 5000, "infinity": false, "bySkillCategory": [], "AbnormalityEffect": []},
            "77701": {"id": 77701, "kind": 501, "level": 1, "time": 0, "infinity": true, "bySkillCategory": [91041], "AbnormalityEffect": [{"type": 208, "value": 0.9}]},
            "77702": {"id": 77702, "kind": 502, "level": 1, "time": 1000, "infinity": false, "bySkillCategory": [91041], "AbnormalityEffect": [{"type": 210, "method": 0, "value": 0}, {"type": 261, "method": 2, "value": 91041}]}
        },
        "passivity": {
            "88801": {"id": 88801, "type": 71, "prob": 1, "condition": 0, "conditionCategory": [91041], "value": 0.8}
        },
        "crystalInfo": {
            "99901": [88801]
        },
        "itemInfo": {}
    });

    // 1. requiredPassivity (30007 on skill 30100 -> abnormality 30030): skipped when absent!
    r.packet(
        "S_ACTION_STAGE",
        json!({"gameId": 111, "skill": 30100, "stage": 0, "speed": 1, "id": 20, "loc": {"x": 1, "y": 2, "z": 3}}),
        true,
    );
    r.dispatch.emitted_packets.clear();
    r.advance(20);
    assert!(
        !names(&mut r).iter().any(|n| n == "S_ABNORMALITY_BEGIN"),
        "30030 must not apply without requiredPassivity 30007"
    );

    // Enable glyph 30007 + put lower-level same-kind 30032 active -> applying 30030 ends 30032 and fires at delay+10ms!
    r.packet(
        "S_CREST_INFO",
        json!({"crests": [{"id": 30007, "enable": true}]}),
        false,
    );
    r.packet(
        "S_ABNORMALITY_BEGIN",
        json!({"target": 111, "source": 111, "id": 30032, "duration": 5000, "stacks": 1}),
        false,
    );
    r.dispatch.emitted_packets.clear();
    r.packet(
        "S_ACTION_STAGE",
        json!({"gameId": 111, "skill": 30100, "stage": 0, "speed": 1, "id": 21, "loc": {"x": 1, "y": 2, "z": 3}}),
        true,
    );
    r.advance(25);
    assert!(
        !names(&mut r).iter().any(|n| n == "S_ABNORMALITY_BEGIN"),
        "delay+10 means 30030 has not fired at +5ms"
    );
    r.advance(35);
    let emitted = take(&mut r);
    assert!(
        emitted
            .iter()
            .any(|(n, p)| n == "S_ABNORMALITY_END" && id(&p["id"]) == 30032),
        "equal/lower level same-kind 30032 must be ended before 30030 begins: {emitted:?}"
    );
    assert!(
        emitted
            .iter()
            .any(|(n, p)| n == "S_ABNORMALITY_BEGIN" && id(&p["id"]) == 30030),
        "30030 must begin at delay+10ms when requiredPassivity is active: {emitted:?}"
    );

    // Higher-level same-kind 30031 blocks 30030!
    r.packet(
        "S_ABNORMALITY_BEGIN",
        json!({"target": 111, "source": 111, "id": 30031, "duration": 5000, "stacks": 1}),
        false,
    );
    r.dispatch.emitted_packets.clear();
    r.packet(
        "S_ACTION_STAGE",
        json!({"gameId": 111, "skill": 30100, "stage": 0, "speed": 1, "id": 22, "loc": {"x": 1, "y": 2, "z": 3}}),
        true,
    );
    r.advance(60);
    assert!(
        !names(&mut r).iter().any(|n| n == "S_ABNORMALITY_BEGIN"),
        "higher-level same-kind 30031 must block 30030"
    );

    // 2. Effect 210 allowed on Gunner (S_SKILL_CATEGORY disabled on fake BEGIN, re-enabled on fake END)
    //    and Effect 261 method 2 triggers category cooldown on fake END after full duration.
    r.packet(
        "S_SKILL_LIST",
        json!({"skills": [{"id": 410101, "active": true}]}),
        false,
    );
    r.dispatch.emitted_packets.clear();
    r.packet(
        "S_ABNORMALITY_BEGIN",
        json!({"target": 111, "source": 0, "id": 77702, "duration": 1000, "stacks": 1}),
        true,
    );
    let cat_off = take(&mut r);
    assert!(
        cat_off
            .iter()
            .any(|(n, p)| n == "S_SKILL_CATEGORY" && id(&p["category"]) == 91041 && p["enabled"] == false),
        "Gunner must emit S_SKILL_CATEGORY(false) for type 210: {cat_off:?}"
    );

    // Equip crystal 99901 (passivity 88801 => 20% CDR on cat 91041) + abnorm 77701 (10% CDR on cat 91041).
    r.packet(
        "S_ITEMLIST",
        json!({
            "gameId": 111,
            "container": 14,
            "pocket": 0,
            "first": true,
            "more": false,
            "size": 1,
            "money": 0,
            "items": [{"id": 1, "slot": 1, "dbid": 10, "hasEtching": false, "crystals": [99901], "passivitySet": 0, "passivitySets": []}]
        }),
        false,
    );
    r.packet(
        "S_ABNORMALITY_BEGIN",
        json!({"target": 111, "source": 0, "id": 77701, "duration": 2147483647, "stacks": 1}),
        false,
    );
    r.advance(1100);
    r.dispatch.emitted_packets.clear();
    // Fake S_ABNORMALITY_END for 77702 after >= 1000ms triggers type 210 enable AND type 261 cooldown on 410101!
    // Base cooldown of 410101 is 80000ms; 80000 * 0.8 * 0.9 = 57600ms, plus applyCooldown ["41-0","41-2","41-30"].
    r.packet(
        "S_ABNORMALITY_END",
        json!({"target": 111, "id": 77702}),
        true,
    );
    let end_pkts = take(&mut r);
    assert!(
        end_pkts
            .iter()
            .any(|(n, p)| n == "S_SKILL_CATEGORY" && id(&p["category"]) == 91041 && p["enabled"] == true),
        "Gunner must re-enable S_SKILL_CATEGORY on type 210 end: {end_pkts:?}"
    );
    assert!(
        !end_pkts.iter().any(|(n, _)| n == "S_START_COOLTIME_SKILL"),
        "the game only shows cooldowns from the server: {end_pkts:?}"
    );
    let expected: Vec<(u32, i64)> = vec![
            (410101, 57600),
            (410100, 57600),
            (410102, 57600),
            (410130, 57600),
    ];
    assert_eq!(
        predicted_cooldowns(&r, &expected),
        expected,
        "Gunner type 261 cooldown must apply passiveCooldownRate * abnormCooldownRate and level-based applyCooldown"
    );

    // 3. Real S_START_COOLTIME_SKILL reduction on Gunner uses ping - jitter - 15 (50 - 10 - 15 = 25).
    let raw = r
        .packet(
            "S_START_COOLTIME_SKILL",
            json!({"skill": 150100, "cooldown": 8000}),
            false,
        )
        .unwrap();
    assert_eq!(
        decode(&mut r, "S_START_COOLTIME_SKILL", &raw)["cooldown"],
        json!(7975)
    );
    g.close(&mut r.dispatch).unwrap();
}

fn settle(r: &mut Rig, elapsed: u64) {
    for _ in 0..16 {
        r.advance(elapsed);
    }
}

#[test]
fn gunner_pb_fast_cancel_double_forward_does_not_triple_cast_via_needs_end4() {
    let Some((mut r, g)) = gunner() else { return; };
    r.packet(
        "S_ITEMLIST",
        json!({
            "gameId": 111,
            "container": 14,
            "pocket": 0,
            "first": true,
            "more": false,
            "size": 1,
            "money": 0,
            "items": [{"id": 1, "slot": 1, "dbid": 10, "hasEtching": false, "crystals": [], "passivitySet": 0, "passivitySets": []}]
        }),
        false,
    );
    *r.records.lock().unwrap() = json!({
        "abnormality": {
            "10152000": {"id": 10152000, "kind": 10152000, "level": 1, "time": "2000", "infinity": false, "bySkillCategory": [], "AbnormalityEffect": []},
            "10152001": {"id": 10152001, "kind": 10152001, "level": 1, "time": "2000", "infinity": false, "bySkillCategory": [], "AbnormalityEffect": [{"type": "261", "method": "2", "value": "91004"}]}
        }
    });
    r.dispatch.emitted_packets.clear();

    // Gunner aspd is 100/100 = 1.0: pendingStartTime (200) opens at 200ms, fast_pb (300)+10 fires at 310ms.
    // 1. Cast PB #1 (40801 forward).
    assert!(r
        .packet(
            "C_START_SKILL",
            json!({"skill": 40801, "loc": {"x": 1, "y": 2, "z": 3}, "dest": {"x": 0, "y": 0, "z": 0}, "w": 1, "moving": false, "continue": false}),
            false,
        )
        .is_none());
    settle(&mut r, 20);
    assert_eq!(r.host.kernel.core.action_snap().last_stage_skill, 40801);

    // 2. Fast-cancel PB #1 into Skill A (51010 Arcane Barrage, type 24 pendingType 1, pending=0)
    //    before fast_pb applies 10152000/10152001 at 20 + 310 = 330ms.
    settle(&mut r, 230);
    assert!(r
        .packet(
            "C_START_SKILL",
            json!({"skill": 51010, "loc": {"x": 1, "y": 2, "z": 3}, "dest": {"x": 0, "y": 0, "z": 0}, "w": 1, "moving": false, "continue": false}),
            false,
        )
        .is_none());
    settle(&mut r, 260);
    assert_eq!(r.host.kernel.core.action_snap().last_stage_skill, 51010);
    assert!(
        !r.host.kernel.effects.has_abnormality(10152000, false),
        "fast-cancelling PB #1 before fast_pb timer must keep 10152000 absent"
    );

    // 3. Cast PB #2 (40801) from Skill A -> chains into 40830 (2nd forward PB).
    settle(&mut r, 280);
    assert!(r
        .packet(
            "C_START_SKILL",
            json!({"skill": 40801, "loc": {"x": 1, "y": 2, "z": 3}, "dest": {"x": 0, "y": 0, "z": 0}, "w": 1, "moving": false, "continue": false}),
            false,
        )
        .is_none());
    settle(&mut r, 310);
    assert_eq!(r.host.kernel.core.action_snap().last_stage_skill, 40830);

    // 4. Fast-cancel PB #2 (40830) into Skill B (51010) before server confirms 40830.
    settle(&mut r, 520);
    assert!(r
        .packet(
            "C_START_SKILL",
            json!({"skill": 51010, "loc": {"x": 1, "y": 2, "z": 3}, "dest": {"x": 0, "y": 0, "z": 0}, "w": 1, "moving": false, "continue": false}),
            false,
        )
        .is_none());
    settle(&mut r, 550);
    assert_eq!(r.host.kernel.core.action_snap().last_stage_skill, 51010);
    r.dispatch.emitted_packets.clear();

    // 5. Server confirms PB #2 (S_ACTION_END(51010, type 4) + S_ACTION_STAGE(40830, stage 0)).
    //    Legacy needs_end4 replay used to interrupt 51010 and cast a 3rd forward 40830 here.
    assert!(r
        .packet(
            "S_ACTION_END",
            json!({"gameId": 111, "skill": {"id": 51010, "type": 1}, "type": 4, "id": 9001, "loc": {"x": 1, "y": 2, "z": 3}, "w": 1}),
            false,
        )
        .is_none());
    assert!(r
        .packet(
            "S_ACTION_STAGE",
            json!({"gameId": 111, "skill": {"id": 40830, "type": 1}, "stage": 0, "speed": 1, "id": 9002, "loc": {"x": 1, "y": 2, "z": 3}, "w": 1}),
            false,
        )
        .is_none());
    let emitted = take(&mut r);
    assert!(
        !emitted
            .iter()
            .any(|(n, p)| n == "S_ACTION_STAGE" && id(&p["skill"]) == 40830),
        "Gunner server S_ACTION_STAGE(40830) after end type 4 must not replay a 3rd PB: {emitted:?}"
    );
    assert!(
        !emitted
            .iter()
            .any(|(n, p)| n == "S_ACTION_END" && id(&p["skill"]) == 51010),
        "Gunner server S_ACTION_STAGE(40830) must not cancel active Skill B: {emitted:?}"
    );
    assert_eq!(r.host.kernel.core.action_snap().last_stage_skill, 51010);
    g.close(&mut r.dispatch).unwrap();
}

#[test]
fn gunner_pb_type261_string_category_fires_on_local_and_server_expiry_not_early_end() {
    let Some((mut r, g)) = gunner() else { return; };
    r.packet(
        "S_ITEMLIST",
        json!({
            "gameId": 111,
            "container": 14,
            "pocket": 0,
            "first": true,
            "more": false,
            "size": 1,
            "money": 0,
            "items": [{"id": 1, "slot": 1, "dbid": 10, "hasEtching": false, "crystals": [], "passivitySet": 0, "passivitySets": []}]
        }),
        false,
    );
    r.packet(
        "S_SKILL_LIST",
        json!({"skills": [{"id": 40800, "active": true}]}),
        false,
    );
    // Live datacenter XML stores AbnormalityEffect.value (and sometimes type/method/time) as strings.
    *r.records.lock().unwrap() = json!({
        "abnormality": {
            "10152000": {"id": 10152000, "kind": 10152000, "level": 1, "time": "2000", "infinity": false, "bySkillCategory": [], "AbnormalityEffect": []},
            "10152001": {"id": 10152001, "kind": 10152001, "level": 1, "time": "2000", "infinity": false, "bySkillCategory": [], "AbnormalityEffect": [{"type": "261", "method": "2", "value": "91004"}]}
        }
    });
    r.dispatch.emitted_packets.clear();

    // A. Locally started 10152001 expiring naturally triggers 15000ms PB cooldown across all linked variants.
    r.packet(
        "S_ACTION_STAGE",
        json!({"gameId": 111, "skill": 40801, "stage": 0, "speed": 1, "id": 31, "loc": {"x": 1, "y": 2, "z": 3}}),
        true,
    );
    settle(&mut r, 315); // fast_pb delay (300 / 1.0) + 10ms -> 10152000 & 10152001 apply locally
    assert!(r.host.kernel.effects.has_abnormality(10152000, false));
    assert!(r.host.kernel.effects.has_abnormality(10152001, false));
    // Confirm 10152001 from server so reconcile(false) keeps it alive until natural 2000ms expiry.
    r.packet(
        "S_ABNORMALITY_BEGIN",
        json!({"target": 111, "source": 111, "id": 10152001, "duration": 2000, "stacks": 1}),
        false,
    );
    r.dispatch.emitted_packets.clear();
    settle(&mut r, 2320); // 10152001 expires naturally after 2000ms
    let emitted = take(&mut r);
    assert!(
        !emitted.iter().any(|(n, _)| n == "S_START_COOLTIME_SKILL"),
        "the game only shows cooldowns from the server: {emitted:?}"
    );
    let expected: Vec<(u32, i64)> = vec![
            (40800, 15000),
            (40801, 15000),
            (40802, 15000),
            (40803, 15000),
            (40830, 15000),
            (40804, 15000),
    ];
    assert_eq!(
        predicted_cooldowns(&r, &expected),
        expected,
        "string value \"91004\" on 10152001 must trigger PB cooldown on natural expiry"
    );
    // Subsequent PB cast must be rejected while cooldown is active.
    r.packet(
        "S_ACTION_END",
        json!({"gameId": 111, "skill": 40801, "type": 0, "id": 31, "loc": {"x": 1, "y": 2, "z": 3}}),
        true,
    );
    r.dispatch.emitted_packets.clear();
    assert!(r
        .packet(
            "C_START_SKILL",
            json!({"skill": 40801, "loc": {"x": 1, "y": 2, "z": 3}, "dest": {"x": 0, "y": 0, "z": 0}, "w": 1, "moving": false, "continue": false}),
            false,
        )
        .is_none());
    settle(&mut r, 2350);
    let blocked = take(&mut r);
    assert!(
        blocked.iter().any(|(n, _)| n == "S_CANNOT_START_SKILL"),
        "PB cast after 10152001 expiry must be blocked: {blocked:?}"
    );
    assert!(
        !blocked.iter().any(|(n, _)| n == "S_ACTION_STAGE"),
        "PB cast after 10152001 expiry must not start an action stage: {blocked:?}"
    );

    // Clear cooldown for sub-case B.
    settle(&mut r, 2600);
    r.packet(
        "S_DECREASE_COOLTIME_SKILL",
        json!({"skill": 40800, "cooldown": 0}),
        false,
    );
    r.packet(
        "S_DECREASE_COOLTIME_SKILL",
        json!({"skill": 40801, "cooldown": 0}),
        false,
    );
    r.dispatch.emitted_packets.clear();

    // B. Early S_ACTION_END removal must NOT trigger type 261 cooldown AND must NOT resurrect 10152000/10152001.
    r.packet(
        "S_ABNORMALITY_BEGIN",
        json!({"target": 111, "source": 111, "id": 10152000, "duration": 2000, "stacks": 1}),
        false,
    );
    r.packet(
        "S_ABNORMALITY_BEGIN",
        json!({"target": 111, "source": 111, "id": 10152001, "duration": 2000, "stacks": 1}),
        false,
    );
    settle(&mut r, 2700);
    r.dispatch.emitted_packets.clear();
    r.packet(
        "S_ACTION_END",
        json!({"gameId": 111, "skill": 40801, "type": 4, "id": 31, "loc": {"x": 1, "y": 2, "z": 3}}),
        true,
    );
    settle(&mut r, 2705);
    let early = take(&mut r);
    assert!(
        !early.iter().any(|(n, _)| n == "S_START_COOLTIME_SKILL"),
        "early S_ACTION_END removal of 10152001 must not trigger type 261 cooldown: {early:?}"
    );
    assert!(!r.host.kernel.effects.has_abnormality(10152000, false));
    assert!(!r.host.kernel.effects.has_abnormality(10152001, false));
    // Advance well past packet_buffer(100) (= 260ms): Asura skips reconcile(true) on S_ACTION_END.
    settle(&mut r, 3100);
    let after_buf = take(&mut r);
    assert!(
        !after_buf.iter().any(|(n, p)| n == "S_ABNORMALITY_BEGIN"
            && [10152000, 10152001].contains(&id(&p["id"]))),
        "Gunner S_ACTION_END must not resurrect 10152000/10152001 via reconcile(true): {after_buf:?}"
    );
    assert!(!r.host.kernel.effects.has_abnormality(10152000, false));
    assert!(!r.host.kernel.effects.has_abnormality(10152001, false));

    // C. Server-started 10152001 (duration reduced by ping+jitter = 1940ms) MUST still fire type 261 on natural expiry.
    settle(&mut r, 3200);
    r.packet(
        "S_ABNORMALITY_BEGIN",
        json!({"target": 111, "source": 111, "id": 10152001, "duration": 2000, "stacks": 1}),
        false,
    );
    r.dispatch.emitted_packets.clear();
    settle(&mut r, 3200 + 1945);
    let srv_exp = take(&mut r);
    assert!(
        !srv_exp.iter().any(|(n, _)| n == "S_START_COOLTIME_SKILL"),
        "the game only shows cooldowns from the server: {srv_exp:?}"
    );
    assert!(
        r.host.kernel.core.is_on_cooldown(40800, None).unwrap(),
        "server-started 10152001 expiring after ping+jitter-adjusted duration must trigger PB cooldown: {srv_exp:?}"
    );

    // D. If server S_START_COOLTIME_SKILL(40800) already arrived before 10152001 expires,
    //    type 261 must not overwrite and subsequently wipe it via finish_reset (even if S_SKILL_LIST holds 40801).
    settle(&mut r, 6000);
    r.packet(
        "S_SKILL_LIST",
        json!({"skills": [{"id": 40801, "active": true}]}),
        false,
    );
    r.packet(
        "S_ABNORMALITY_BEGIN",
        json!({"target": 111, "source": 111, "id": 10152001, "duration": 2000, "stacks": 1}),
        false,
    );
    settle(&mut r, 7500);
    r.packet(
        "S_START_COOLTIME_SKILL",
        json!({"skill": 40800, "cooldown": 15000}),
        false,
    );
    let before = r.host.kernel.core.cooldown_data(40800, false).unwrap().lock().unwrap()["time"].clone();
    r.dispatch.emitted_packets.clear();
    settle(&mut r, 6000 + 1945);
    let already_cd = take(&mut r);
    let kept = r.host.kernel.core.cooldown_data(40800, false).unwrap().lock().unwrap()["time"].clone();
    assert_eq!(kept, before, "type 261 must not replace the server cooldown");
    assert!(
        !already_cd.iter().any(|(n, _)| n == "S_START_COOLTIME_SKILL"),
        "type 261 must skip when linked 40800 is already on cooldown: {already_cd:?}"
    );
    settle(&mut r, 6000 + 2200); // past packet_buffer(0)
    assert!(
        r.host.kernel.core.is_on_cooldown(40800, None).unwrap(),
        "existing server 40800 cooldown must stay intact"
    );
    g.close(&mut r.dispatch).unwrap();
}

#[test]
fn gunner_pb_stale_reconcile_from_first_cast_does_not_kill_second_cast_buffs() {
    let Some((mut r, g)) = gunner() else { return; };
    *r.records.lock().unwrap() = json!({
        "abnormality": {
            "10152000": {"id": 10152000, "kind": 10152000, "level": 1, "time": "2000", "infinity": false, "bySkillCategory": [], "AbnormalityEffect": []},
            "10152001": {"id": 10152001, "kind": 10152001, "level": 1, "time": "2000", "infinity": false, "bySkillCategory": [], "AbnormalityEffect": [{"type": "261", "method": "2", "value": "91004"}]}
        }
    });

    // Scenario 1: PB #1 applies 10152000/10152001 locally at 310ms (arming reconcile(false) at 310 + 260 = 570ms),
    // gets cancelled at 320ms, and PB #2 (40830) starts at 330ms (arming PB #2 buffs at 640ms).
    r.packet(
        "S_ACTION_STAGE",
        json!({"gameId": 111, "skill": 40801, "stage": 0, "speed": 1, "id": 41, "loc": {"x": 1, "y": 2, "z": 3}}),
        true,
    );
    settle(&mut r, 315);
    assert!(r.host.kernel.effects.has_abnormality(10152000, false));
    assert!(r.host.kernel.effects.has_abnormality(10152001, false));

    settle(&mut r, 320);
    r.packet(
        "S_ACTION_END",
        json!({"gameId": 111, "skill": 40801, "type": 4, "id": 41, "loc": {"x": 1, "y": 2, "z": 3}}),
        true,
    );
    settle(&mut r, 325);
    assert!(!r.host.kernel.effects.has_abnormality(10152000, false));
    assert!(!r.host.kernel.effects.has_abnormality(10152001, false));

    settle(&mut r, 330);
    r.packet(
        "S_ACTION_STAGE",
        json!({"gameId": 111, "skill": 40830, "stage": 0, "speed": 1, "id": 42, "loc": {"x": 1, "y": 2, "z": 3}}),
        true,
    );
    r.dispatch.emitted_packets.clear();

    // Advance past PB #1's stale reconcile deadline (575ms) while PB #2's timers are still pending (640ms).
    settle(&mut r, 585);
    let mid = take(&mut r);
    assert!(
        !mid.iter().any(|(n, p)| n == "S_ABNORMALITY_END"
            && [10152000, 10152001].contains(&id(&p["id"]))),
        "PB #1 stale reconcile must not emit S_ABNORMALITY_END or cancel PB #2 pending timers: {mid:?}"
    );
    // Advance to PB #2's apply time (640ms) -> PB #2 buffs must fire intact!
    settle(&mut r, 645);
    assert!(
        r.host.kernel.effects.has_abnormality(10152000, false),
        "PB #2's 10152000 timer must survive PB #1's stale reconcile"
    );
    assert!(
        r.host.kernel.effects.has_abnormality(10152001, false),
        "PB #2's 10152001 timer must survive PB #1's stale reconcile"
    );

    // Scenario 2: PB #2's buffs ALREADY started (at fast pb=210ms -> 210 + 10 = 220ms)
    // before PB #1's stale reconcile fires (+260ms).
    settle(&mut r, 3000);
    r.host
        .kernel
        .commands
        .execute(&mut r.dispatch, &["pb".into(), "210".into()])
        .unwrap();
    r.packet(
        "S_ACTION_STAGE",
        json!({"gameId": 111, "skill": 40801, "stage": 0, "speed": 1, "id": 43, "loc": {"x": 1, "y": 2, "z": 3}}),
        true,
    );
    settle(&mut r, 3225); // PB #1 applies at 3220 -> reconcile(false) at 3485
    assert!(r.host.kernel.effects.has_abnormality(10152000, false));
    settle(&mut r, 3230);
    r.packet(
        "S_ACTION_END",
        json!({"gameId": 111, "skill": 40801, "type": 4, "id": 43, "loc": {"x": 1, "y": 2, "z": 3}}),
        true,
    );
    settle(&mut r, 3235);
    r.packet(
        "S_ACTION_STAGE",
        json!({"gameId": 111, "skill": 40830, "stage": 0, "speed": 1, "id": 44, "loc": {"x": 1, "y": 2, "z": 3}}),
        true,
    );
    settle(&mut r, 3460); // PB #2 applies at 3455 (< 3485!)
    assert!(r.host.kernel.effects.has_abnormality(10152000, false));
    assert!(r.host.kernel.effects.has_abnormality(10152001, false));
    r.dispatch.emitted_packets.clear();
    settle(&mut r, 3500); // PB #1's stale reconcile fires at 3485
    assert!(
        r.host.kernel.effects.has_abnormality(10152000, false),
        "PB #1's stale reconcile must not end PB #2's active 10152000"
    );
    assert!(
        r.host.kernel.effects.has_abnormality(10152001, false),
        "PB #1's stale reconcile must not end PB #2's active 10152001"
    );
    g.close(&mut r.dispatch).unwrap();
}

#[test]
fn gunner_server_change_skill_cooldown_40800_blocks_40801_and_40830_without_cross_blocking_71131() {
    let Some((mut r, g)) = gunner() else { return; };
    r.packet(
        "S_ITEMLIST",
        json!({
            "gameId": 111,
            "container": 14,
            "pocket": 0,
            "first": true,
            "more": false,
            "size": 1,
            "money": 0,
            "items": [{"id": 1, "slot": 1, "dbid": 10, "hasEtching": false, "crystals": [], "passivitySet": 0, "passivitySets": []}]
        }),
        false,
    );
    r.dispatch.emitted_packets.clear();

    // Server puts change-skill 40800 on cooldown (populates cooldown_fast[40800] & [4], not 40801/40830).
    r.packet(
        "S_START_COOLTIME_SKILL",
        json!({"skill": 40800, "cooldown": 15000}),
        false,
    );
    r.dispatch.emitted_packets.clear();

    // 1. Standalone C_START_SKILL(40801) must be rejected with S_CANNOT_START_SKILL.
    assert!(r
        .packet(
            "C_START_SKILL",
            json!({"skill": 40801, "loc": {"x": 1, "y": 2, "z": 3}, "dest": {"x": 0, "y": 0, "z": 0}, "w": 1, "moving": false, "continue": false}),
            false,
        )
        .is_none());
    settle(&mut r, 25);
    let standalone = take(&mut r);
    assert!(
        standalone.iter().any(|(n, _)| n == "S_CANNOT_START_SKILL"),
        "40800 server cooldown must block standalone 40801: {standalone:?}"
    );
    assert!(
        !standalone.iter().any(|(n, _)| n == "S_ACTION_STAGE"),
        "40800 server cooldown must not animate 40801: {standalone:?}"
    );

    // 2. Chained C_START_SKILL(40801 -> 40830) out of 51010 must also be rejected
    //    (advance past bugfix's S_CANNOT_START_SKILL dedupe window of packet_buffer(0)=160ms).
    settle(&mut r, 250);
    r.packet(
        "S_ACTION_STAGE",
        json!({"gameId": 111, "skill": 51010, "stage": 0, "speed": 1, "id": 51, "loc": {"x": 1, "y": 2, "z": 3}}),
        true,
    );
    r.dispatch.emitted_packets.clear();
    assert!(r
        .packet(
            "C_START_SKILL",
            json!({"skill": 40801, "loc": {"x": 1, "y": 2, "z": 3}, "dest": {"x": 0, "y": 0, "z": 0}, "w": 1, "moving": false, "continue": false}),
            false,
        )
        .is_none());
    settle(&mut r, 280);
    let chained = take(&mut r);
    assert!(
        chained.iter().any(|(n, _)| n == "S_CANNOT_START_SKILL"),
        "40800 server cooldown must block chained 40830: {chained:?}"
    );
    assert!(
        !chained
            .iter()
            .any(|(n, p)| n == "S_ACTION_STAGE" && id(&p["skill"]) == 40830),
        "40800 server cooldown must not animate 40830: {chained:?}"
    );

    // 3. Clearing 40800 cooldown allows PB again.
    r.packet(
        "S_ACTION_END",
        json!({"gameId": 111, "skill": 51010, "type": 0, "id": 51, "loc": {"x": 1, "y": 2, "z": 3}}),
        true,
    );
    r.packet(
        "S_DECREASE_COOLTIME_SKILL",
        json!({"skill": 40800, "cooldown": 0}),
        false,
    );
    r.dispatch.emitted_packets.clear();
    assert!(r
        .packet(
            "C_START_SKILL",
            json!({"skill": 40801, "loc": {"x": 1, "y": 2, "z": 3}, "dest": {"x": 0, "y": 0, "z": 0}, "w": 1, "moving": false, "continue": false}),
            false,
        )
        .is_none());
    settle(&mut r, 315);
    let cleared = take(&mut r);
    assert!(
        cleared
            .iter()
            .any(|(n, p)| n == "S_ACTION_STAGE" && id(&p["skill"]) == 40801),
        "PB 40801 must work again once 40800 cooldown is cleared: {cleared:?}"
    );

    // 4. Separate change-skill owners in the same family stay isolated:
    //    Burst Fire (71100) cooldown blocks 71101, but must NOT block Mod Burst Fire (71131 -> owner 71130).
    r.packet(
        "S_START_COOLTIME_SKILL",
        json!({"skill": 71100, "cooldown": 12000}),
        false,
    );
    let bf_res = r
        .host
        .evaluate(|e| {
            e.can_cast_plan(
                &crate::prediction::skills::resolve::Plan::new(71101).flag("noAction", true),
                crate::prediction::skills::evaluate::Request {
                    by_grant: false,
                    press: None,
                    original: Some(71101),
                },
            )
        })
        .unwrap();
    assert_eq!(bf_res, Some(-12), "71100 cooldown must block 71101");
    let mod_bf_res = r
        .host
        .evaluate(|e| {
            e.can_cast_plan(
                &crate::prediction::skills::resolve::Plan::new(71131).flag("noAction", true),
                crate::prediction::skills::evaluate::Request {
                    by_grant: false,
                    press: None,
                    original: Some(71131),
                },
            )
        })
        .unwrap();
    assert_ne!(
        mod_bf_res,
        Some(-12),
        "71100 cooldown must not cross-block Mod Burst Fire 71131 (owner 71130)"
    );
    g.close(&mut r.dispatch).unwrap();
}
