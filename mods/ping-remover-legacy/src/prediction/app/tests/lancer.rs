//! Full dispatch and timer tests. Physical inputs, generated packets and server
//! replies travel through the same hooks as the installed module.
use super::*;
use serde_json::Value;

fn lancer() -> Option<(Rig, Arc<Graph>)> {
    lancer_with_speed(0, true)
}
fn lancer_with_speed(bonus: u32, fixed: bool) -> Option<(Rig, Arc<Graph>)> {
    let policies = Arc::new(ClassPolicies::default());
    let mut rig = Rig::with_policies(1, Some(policies.contracts(false)))?;
    // The recorded effects are not on every computer. These tests work without them.
    let records = crate::test_env::docs_json("native-prediction-full-reference.json")
        .map_or_else(|| json!({}), |reference| reference["scenarios"][1]["records"].clone());
    *rig.records.lock().unwrap() = json!({"abnormality":records});
    rig.host.kernel.settings.mutate(|settings| {
        settings["lancer_hit_protection"] = json!(true);
        settings["lancer_entry_precast"] = json!({"enabled":true,"keyboard":{"enabled":false}});
        settings["lancer_auto_block"] = json!({"enabled":true,"skills":{
            "1":false,"3":true,"4":true,"7":false,"9":false,"12":true,"13":true,
            "17":true,"23":false,"24":true,"25":true,"27":true,"28":true,"30":true}});
        settings["lancer_silent_block"] =
            json!({"enabled":true,"afterBlock":true,"afterShieldCounter":true});
    });
    let graph = graph(&mut rig, policies);
    let lancer_table = crate::test_env::reference_path("mods/ping-remover-legacy/skills/male/human/Lancer.json")?;
    let mut table = crate::prediction::skills::table::parse(
        &std::fs::read(lancer_table).unwrap()
    ).unwrap();
    for data in table.as_object_mut().unwrap().values_mut() {
        data["noNeedWeapon"] = json!(true);
        if fixed {
            data["fixedSpeed"] = json!(true);
        }
    }
    rig.host.kernel.tables.replace(table, json!({})).unwrap();
    rig.packet(
        "S_PLAYER_STAT_UPDATE",
        json!({"stamina":5000,"attackSpeed":100,"attackSpeedBonus":bonus}),
        false,
    );
    rig.dispatch.emitted_packets.clear();
    Some((rig, graph))
}

fn tick(rig: &mut Rig, until: u64) {
    let now = rig.host.now() - 1700000001000;
    for t in now + 1..=until {
        rig.advance(t);
    }
}

fn start(rig: &mut Rig, skill: u32) {
    rig.packet(
        "C_START_SKILL",
        json!({"skill":skill,"loc":{"x":1,"y":2,"z":3},"w":1,"continue":false}),
        false,
    );
}
fn block(rig: &mut Rig, press: bool) {
    rig.packet(
        "C_PRESS_SKILL",
        json!({"skill":20200,"press":press,"loc":{"x":1,"y":2,"z":3},"w":1}),
        false,
    );
}
fn stage_with_speed(rig: &mut Rig, skill: u32, server: u32, speed: f64) {
    rig.packet(
        "S_ACTION_STAGE",
        json!({"gameId":111,"id":server,"skill":{"id":skill,"type":1},"stage":0,"speed":speed,"projectileSpeed":speed,"loc":{"x":1,"y":2,"z":3},"w":1}),
        false,
    );
}
fn stage(rig: &mut Rig, skill: u32, server: u32) {
    let speed = rig
        .host
        .evaluate(|e| e.speed(skill))
        .map(|s| s.stage)
        .unwrap_or(1.);
    stage_with_speed(rig, skill, server, speed);
}
/// The running skill took exactly one round trip to be confirmed.
fn confirmed_on_time(rig: &Rig) {
    let started = rig.host.kernel.core.action_snap().last_stage_time;
    let ping = &rig.native_ping;
    ping.set_values(rig.host.now() as f64 - started, ping.values().1);
}
fn reject(rig: &mut Rig, skill: u32) {
    rig.packet("S_CANNOT_START_SKILL", json!({"skill":skill}), false);
}
fn current(rig: &Rig) -> Option<u32> {
    let action = rig.host.kernel.core.action_snap();
    action.in_action.then_some(action.last_stage_skill)
}
fn outgoing(rig: &mut Rig) -> Vec<(u32, Option<bool>)> {
    let packets = std::mem::take(&mut rig.dispatch.emitted_packets);
    packets
        .into_iter()
        .filter(|p| p.outgoing)
        .filter_map(|p| {
            let opcode = u16::from_le_bytes([p.data[2], p.data[3]]);
            let (name, version) = rig.dispatch.resolve_message(opcode).unwrap();
            if !matches!(name.as_str(), "C_START_SKILL" | "C_PRESS_SKILL") {
                return None;
            }
            let (_, def) = rig
                .dispatch
                .get_compiled_definition(&name, Some(version))
                .unwrap();
            let data = crate::game_model::value(&toolbox_core::FieldValue::Object(
                def.parse(&p.data).unwrap(),
            ));
            Some((id(&data["skill"]), data["press"].as_bool()))
        })
        .collect()
}
fn emitted(rig: &mut Rig) -> Vec<(bool, String, Value)> {
    let packets = std::mem::take(&mut rig.dispatch.emitted_packets);
    packets
        .into_iter()
        .map(|p| {
            let opcode = u16::from_le_bytes([p.data[2], p.data[3]]);
            let (name, version) = rig.dispatch.resolve_message(opcode).unwrap();
            let (_, def) = rig
                .dispatch
                .get_compiled_definition(&name, Some(version))
                .unwrap();
            let data = crate::game_model::value(&toolbox_core::FieldValue::Object(
                def.parse(&p.data).unwrap(),
            ));
            (p.outgoing, name, data)
        })
        .collect()
}

/// Advance until the auto block ends the skill for the player.
fn auto_block(rig: &mut Rig, limit: u64) -> Option<u64> {
    let from = rig.host.now() - 1700000001000;
    let skill = current(rig)?;
    for t in from + 1..=limit {
        rig.advance(t);
        if current(rig).is_none() {
            let action = rig.host.kernel.core.action_snap();
            return (action.last_stage_skill == skill && action.last_end_type == 6).then_some(t);
        }
    }
    None
}
/// Cast Lockdown Blow and return what left in that very tick. An owed auto
/// block has to be part of it.
fn next_cast(rig: &mut Rig) -> Vec<(u32, Option<bool>)> {
    outgoing(rig);
    start(rig, 210400);
    outgoing(rig)
}
const BLOCKED: [(u32, Option<bool>); 3] =
    [(20200, Some(true)), (20200, Some(false)), (210400, None)];

#[test]
fn physical_release_reaches_server_even_with_old_settings() {
    let Some((mut rig, graph)) = lancer() else { return; };
    block(&mut rig, true);
    tick(&mut rig, 40);
    assert_eq!(current(&rig), Some(20200));
    block(&mut rig, false);
    tick(&mut rig, 75);
    assert_eq!(
        outgoing(&mut rig),
        vec![(20200, Some(true)), (20200, Some(false))]
    );
    assert_eq!(current(&rig), None);
    assert!(!rig
        .host
        .kernel
        .commands
        .names()
        .iter()
        .any(|n| n == "lancer sb"));
    graph.close(&mut rig.dispatch).unwrap();
}

#[test]
fn old_profile_drops_only_silent_block_and_keeps_the_users_keys() {
    let tmp = tempfile::tempdir().unwrap();
    let file = tmp.path().join("config.json");
    let mut original = json!({
        "enabled":true,"block":true,"jaunt":true,"debug":false,"delay":0,"dash":25,
        "lancer_silent_block":{"enabled":true,"afterShieldCounter":true},
        "lancer_entry_precast":{"enabled":true,"keyboard":{"spring":"2","wallop":"3"}},
        "lancer_auto_block":{"enabled":true,"skills":{"3":true,"7":false}},
        "custom":{"preserve":true}
    });
    std::fs::write(&file, original.to_string()).unwrap();
    let settings = crate::prediction::settings::FileSettings::open(&file);
    original
        .as_object_mut()
        .unwrap()
        .remove("lancer_silent_block");
    assert_eq!(settings.data(), original);
    assert!(settings.save().unwrap());
    let saved: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    assert_eq!(saved, original);
}

#[test]
fn all_three_precasts_use_local_speed_and_one_tap_on_slow_connections() {
    for bonus in [0, 20, 45] {
        for (request, entry, main) in [
            (131100, 181100, 131130),
            (30200, 50101, 30230),
            (251000, 181100, 251030),
        ] {
            let Some((mut rig, graph)) = lancer_with_speed(bonus, false) else { return; };
            for _ in 0..30 {
                rig.native_ping.add_result(280.);
            }
            assert_eq!(rig.host.kernel.ping.values().0, 280.);
            start(&mut rig, request);
            tick(&mut rig, 20);
            assert_eq!(current(&rig), Some(entry));
            let entry_speed = rig.host.kernel.core.action_snap().speed_real;
            let pending = rig.host.kernel.tables.info(entry).unwrap()["cancels"]
                ["pendingStartTime"]
                .as_f64()
                .unwrap();
            // The main never leaves before the chain opens.
            let earliest = (pending / entry_speed).ceil() as u64;
            tick(&mut rig, earliest - 1);
            assert_eq!(
                current(&rig),
                Some(entry),
                "too early for {request} at {entry_speed}"
            );
            tick(&mut rig, earliest + 45);
            assert_eq!(
                current(&rig),
                Some(main),
                "no reply for {request} at {entry_speed}"
            );
            let action = rig.host.kernel.core.action_snap();
            let data = rig.host.kernel.tables.info(main).unwrap();
            let lock = data["lastHit"]
                .as_f64()
                .unwrap()
                .max(data["cancels"]["rearStartTime"].as_f64().unwrap());
            let safe = (action.last_stage_time - 1700000001000. + lock / action.speed_real + 10.)
                .ceil() as u64;
            tick(&mut rig, safe - 1);
            assert_eq!(current(&rig), Some(main), "early block on {request}");
            assert!(!outgoing(&mut rig).iter().any(|p| p.0 == 20200));
            tick(&mut rig, safe + 60);
            assert_eq!(current(&rig), None, "no block for {request}");
            assert!(!outgoing(&mut rig).iter().any(|p| p.0 == 20200));
            assert_eq!(next_cast(&mut rig), BLOCKED, "{request} at {entry_speed}");
            graph.close(&mut rig.dispatch).unwrap();
        }
    }
}

#[test]
fn entry_refused_for_the_whole_window_ends_without_its_main() {
    let Some((mut rig, graph)) = lancer() else { return; };
    start(&mut rig, 131100);
    tick(&mut rig, 15);
    assert_eq!(current(&rig), Some(181100));
    // Keep refusing until the answer window is over.
    for t in 16..=900 {
        rig.advance(t);
        if t % 10 == 0 && t < 700 {
            reject(&mut rig, 181100);
        }
    }
    assert_eq!(current(&rig), None);
    let sent = outgoing(&mut rig);
    assert!(sent.iter().all(|p| *p == (181100, None)), "{sent:?}");
    tick(&mut rig, 1500);
    assert!(outgoing(&mut rig).is_empty());
    graph.close(&mut rig.dispatch).unwrap();
}

#[test]
fn rejection_after_local_chain_cancels_unconfirmed_spring_and_its_autoblock() {
    let Some((mut rig, graph)) = lancer() else { return; };
    start(&mut rig, 131100);
    tick(&mut rig, 235);
    assert_eq!(
        current(&rig),
        Some(131130),
        "Spring must not wait for a reply"
    );
    reject(&mut rig, 181100);
    tick(&mut rig, 1400);
    assert_eq!(current(&rig), None);
    assert!(!outgoing(&mut rig).iter().any(|p| p.0 == 20200));
    graph.close(&mut rig.dispatch).unwrap();
}

#[test]
fn actual_spring_variant_owns_final_hit_timing_and_autoblock() {
    let Some((mut rig, graph)) = lancer() else { return; };
    start(&mut rig, 131100);
    tick(&mut rig, 235);
    assert_eq!(current(&rig), Some(131130));
    stage(&mut rig, 181100, 41);
    stage(&mut rig, 131100, 42);
    assert_eq!(current(&rig), Some(131100));
    tick(&mut rig, 1500);
    assert!(!outgoing(&mut rig).iter().any(|p| p.0 == 20200));
    graph.close(&mut rig.dispatch).unwrap();
}

#[test]
fn buffered_wallop_beats_spring_autoblock_without_server_wait() {
    let Some((mut rig, graph)) = lancer() else { return; };
    start(&mut rig, 131100);
    tick(&mut rig, 235);
    assert_eq!(current(&rig), Some(131130));
    let until = (rig.host.kernel.core.action_snap().last_stage_time - 1700000001000.) as u64 + 890;
    tick(&mut rig, until - 90);
    start(&mut rig, 251000);
    tick(&mut rig, until - 1);
    assert_eq!(current(&rig), Some(131130));
    tick(&mut rig, until + 45);
    assert_eq!(current(&rig), Some(251030));
    assert!(!outgoing(&mut rig).iter().any(|p| p.0 == 20200));
    graph.close(&mut rig.dispatch).unwrap();
}

#[test]
fn confirmed_parent_ignores_retry_failure_and_late_end_during_child() {
    let Some((mut rig, graph)) = lancer() else { return; };
    start(&mut rig, 131100);
    tick(&mut rig, 15);
    stage(&mut rig, 181100, 41);
    reject(&mut rig, 181100);
    tick(&mut rig, 235);
    assert_eq!(current(&rig), Some(131130));
    stage(&mut rig, 131130, 42);
    rig.packet(
        "S_ACTION_END",
        json!({"gameId":111,"id":41,"skill":181100,"type":9}),
        false,
    );
    assert_eq!(
        rig.host.kernel.core.action_snap().server_in_action,
        Some(true)
    );
    reject(&mut rig, 131100);
    assert_eq!(current(&rig), Some(131130));
    let sent = outgoing(&mut rig);
    // Sent at 0 and 10 ms, answered at 15.
    assert_eq!(sent.iter().filter(|p| p.0 == 181100).count(), 2);
    graph.close(&mut rig.dispatch).unwrap();
}

#[test]
fn no_reply_still_finishes_spring_then_taps_block_once() {
    let Some((mut rig, graph)) = lancer() else { return; };
    start(&mut rig, 131100);
    tick(&mut rig, 235);
    assert_eq!(current(&rig), Some(131130));
    let until = (rig.host.kernel.core.action_snap().last_stage_time - 1700000001000.) as u64 + 890;
    tick(&mut rig, until - 1);
    assert_eq!(current(&rig), Some(131130));
    assert!(!outgoing(&mut rig).iter().any(|p| p.0 == 20200));
    tick(&mut rig, until + 60);
    assert_eq!(current(&rig), None);
    assert!(!outgoing(&mut rig).iter().any(|p| p.0 == 20200));
    assert_eq!(next_cast(&mut rig), BLOCKED);
    // Repeats carry no second block.
    tick(&mut rig, until + 160);
    assert!(outgoing(&mut rig).iter().all(|p| *p == (210400, None)));
    graph.close(&mut rig.dispatch).unwrap();
}

#[test]
fn rejecting_source_during_queued_main_cannot_downgrade_it_to_a_slow_cast() {
    let Some((mut rig, graph)) = lancer() else { return; };
    start(&mut rig, 131100);
    tick(&mut rig, 165);
    assert_eq!(current(&rig), Some(181100));
    assert!(graph
        .emulator
        .helpers_for_graph()
        .unwrap()
        .lancer
        .snapshot()["pending"]["entryAction"]
        .is_number());
    reject(&mut rig, 181100);
    tick(&mut rig, 900);
    assert_eq!(current(&rig), None);
    assert!(!outgoing(&mut rig).iter().any(|p| p.0 == 131100));
    graph.close(&mut rig.dispatch).unwrap();
}

#[test]
fn manual_block_can_replace_a_deferred_entry_before_it_sends() {
    let Some((mut rig, graph)) = lancer() else { return; };
    rig.host.kernel.settings.mutate(|s| s["delay"] = json!(35));
    block(&mut rig, true);
    tick(&mut rig, 60);
    block(&mut rig, false);
    tick(&mut rig, 105);
    assert_eq!(current(&rig), None);
    outgoing(&mut rig);
    start(&mut rig, 131100);
    tick(&mut rig, 106);
    block(&mut rig, true);
    tick(&mut rig, 200);
    assert_eq!(current(&rig), Some(20200));
    assert_eq!(outgoing(&mut rig), vec![(20200, Some(true))]);
    graph.close(&mut rig.dispatch).unwrap();
}

#[test]
fn confirmed_child_survives_rejected_parent_and_repeated_server_stage() {
    let Some((mut rig, graph)) = lancer() else { return; };
    start(&mut rig, 131100);
    tick(&mut rig, 235);
    stage(&mut rig, 131130, 42);
    let local = rig.host.kernel.core.action_snap().last_stage_id;
    reject(&mut rig, 181100);
    stage(&mut rig, 131130, 42);
    assert_eq!(current(&rig), Some(131130));
    assert_eq!(rig.host.kernel.core.action_snap().last_stage_id, local);
    graph.close(&mut rig.dispatch).unwrap();
}

#[test]
fn manual_hold_between_autoblock_schedule_and_press_keeps_ownership() {
    let Some((mut rig, graph)) = lancer() else { return; };
    start(&mut rig, 131100);
    tick(&mut rig, 235);
    let until = (rig.host.kernel.core.action_snap().last_stage_time - 1700000001000.) as u64 + 890;
    tick(&mut rig, until + 11);
    let mut sent = outgoing(&mut rig);
    sent.retain(|(skill, _)| *skill == 20200);
    block(&mut rig, true);
    tick(&mut rig, until + 100);
    assert_eq!(current(&rig), Some(20200));
    // The manual block replaces the owed one.
    sent.extend(outgoing(&mut rig).into_iter().filter(|p| p.0 == 20200));
    assert_eq!(sent, vec![(20200, Some(true))]);
    block(&mut rig, false);
    tick(&mut rig, until + 125);
    assert_eq!(outgoing(&mut rig), vec![(20200, Some(false))]);
    graph.close(&mut rig.dispatch).unwrap();
}

#[test]
fn acceptance_after_rejection_keeps_the_animation_and_stops_repeats() {
    let Some((mut rig, graph)) = lancer() else { return; };
    start(&mut rig, 131100);
    tick(&mut rig, 45);
    reject(&mut rig, 181100);
    // The refusal of one copy says nothing about the next.
    assert_eq!(current(&rig), Some(181100));
    let local = rig.host.kernel.core.action_snap().last_stage_id;
    stage(&mut rig, 181100, 41);
    assert_eq!(rig.host.kernel.core.action_snap().last_stage_id, local);
    outgoing(&mut rig);
    tick(&mut rig, 160);
    assert!(outgoing(&mut rig).is_empty());
    graph.close(&mut rig.dispatch).unwrap();
}

#[test]
fn server_accepted_request_without_local_animation_is_shown_once() {
    let Some((mut rig, graph)) = lancer() else { return; };
    rig.packet(
        "S_START_COOLTIME_SKILL",
        json!({"skill":181100,"cooldown":2500}),
        false,
    );
    start(&mut rig, 181100);
    tick(&mut rig, 20);
    assert_eq!(current(&rig), None);
    assert_eq!(outgoing(&mut rig), vec![(181100, None)]);
    stage(&mut rig, 181100, 51);
    assert_eq!(current(&rig), Some(181100));
    let local = rig.host.kernel.core.action_snap().last_stage_id;
    stage(&mut rig, 181100, 51);
    assert_eq!(rig.host.kernel.core.action_snap().last_stage_id, local);
    assert!(outgoing(&mut rig).is_empty());
    assert!(rig.host.kernel.core.is_on_cooldown_base(18));
    graph.close(&mut rig.dispatch).unwrap();
}

#[test]
fn shield_bash_during_autoblock_release_window_never_strands_block() {
    for jitter_samples in [vec![50., 50.], vec![40., 60., 40., 60.]] {
        for setting_delay in [0u32, 12] {
            for delta in 0u64..=6 {
                let Some((mut rig, graph)) = lancer() else { return; };
                rig.host
                    .kernel
                    .settings
                    .mutate(|s| s["delay"] = json!(setting_delay));
                for sample in &jitter_samples {
                    rig.native_ping.add_result(*sample);
                }
                start(&mut rig, 131100);
                tick(&mut rig, 235);
                assert_eq!(current(&rig), Some(131130));
                outgoing(&mut rig);
                let block_at = auto_block(&mut rig, 1300).expect("auto-block never started");
                if delta > 0 {
                    tick(&mut rig, block_at + delta);
                }
                start(&mut rig, 50101);
                tick(&mut rig, block_at + delta + 120);
                let sent = outgoing(&mut rig);
                let down = sent.iter().filter(|p| **p == (20200, Some(true))).count();
                let up = sent.iter().filter(|p| **p == (20200, Some(false))).count();
                assert_eq!(
                    down, up,
                    "unbalanced block press/release (delay={setting_delay} delta={delta}): {sent:?}"
                );
                assert_eq!(
                    down, 1,
                    "expected one auto-block tap (delay={setting_delay} delta={delta}): {sent:?}"
                );
                let release_pos = sent
                    .iter()
                    .position(|p| *p == (20200, Some(false)))
                    .expect("missing block release");
                let bash_pos = sent
                    .iter()
                    .position(|p| *p == (50101, None))
                    .expect("missing Shield Bash");
                assert!(
                    release_pos < bash_pos,
                    "Shield Bash ran before auto-block release (delay={setting_delay} delta={delta}): {sent:?}"
                );
                assert_eq!(
                    current(&rig),
                    Some(50101),
                    "Shield Bash did not animate (delay={setting_delay} delta={delta}): {sent:?}"
                );
                graph.close(&mut rig.dispatch).unwrap();
            }
        }
    }
}

#[test]
fn shield_bash_sweep_around_autoblock_boundary_keeps_release_before_skill() {
    for setting_delay in [0u32, 12] {
        for offset in -15i64..=15 {
            let Some((mut rig, graph)) = lancer() else { return; };
            rig.host
                .kernel
                .settings
                .mutate(|s| s["delay"] = json!(setting_delay));
            start(&mut rig, 251000);
            tick(&mut rig, 260);
            assert_eq!(current(&rig), Some(251030));
            let started = (rig.host.kernel.core.action_snap().last_stage_time - 1700000001000.) as i64;
            // Wallop 251030 rearStartTime=1173.91 -> auto-block fires around started + 1184 + jitter.
            let target = (started + 1194 + offset) as u64;
            outgoing(&mut rig);
            tick(&mut rig, target);
            start(&mut rig, 50101);
            tick(&mut rig, target + 160);
            let sent = outgoing(&mut rig);
            let down = sent.iter().filter(|p| **p == (20200, Some(true))).count();
            let up = sent.iter().filter(|p| **p == (20200, Some(false))).count();
            assert_eq!(
                down, up,
                "unbalanced block at delay={setting_delay} offset={offset}: {sent:?}"
            );
            if let (Some(press_pos), Some(release_pos)) = (
                sent.iter().position(|p| *p == (20200, Some(true))),
                sent.iter().position(|p| *p == (20200, Some(false))),
            ) {
                assert!(
                    press_pos < release_pos,
                    "release preceded press at delay={setting_delay} offset={offset}: {sent:?}"
                );
                assert!(
                    !sent[press_pos + 1..release_pos]
                        .iter()
                        .any(|p| *p == (50101, None)),
                    "Shield Bash ran between block press and release at delay={setting_delay} offset={offset}: {sent:?}"
                );
            }
            assert!(
                sent.iter().any(|p| *p == (50101, None)),
                "Shield Bash dropped at delay={setting_delay} offset={offset}: {sent:?}"
            );
            graph.close(&mut rig.dispatch).unwrap();
        }
    }
}

#[test]
fn onslaught_entry_shield_bash_around_autoblock_releases_block_first() {
    for offset in -10i64..=10 {
        let Some((mut rig, graph)) = lancer() else { return; };
        start(&mut rig, 251000);
        tick(&mut rig, 260);
        assert_eq!(current(&rig), Some(251030));
        let started = (rig.host.kernel.core.action_snap().last_stage_time - 1700000001000.) as i64;
        let target = (started + 1194 + offset) as u64;
        outgoing(&mut rig);
        tick(&mut rig, target);
        // Onslaught (30200) uses Shield Bash (50101) as its #1 entry skill.
        start(&mut rig, 30200);
        tick(&mut rig, target + 200);
        let sent = outgoing(&mut rig);
        let down = sent.iter().filter(|p| **p == (20200, Some(true))).count();
        let up = sent.iter().filter(|p| **p == (20200, Some(false))).count();
        assert_eq!(
            down, up,
            "unbalanced block for Onslaught entry at offset={offset}: {sent:?}"
        );
        if let (Some(press_pos), Some(release_pos)) = (
            sent.iter().position(|p| *p == (20200, Some(true))),
            sent.iter().position(|p| *p == (20200, Some(false))),
        ) {
            assert!(
                press_pos < release_pos,
                "release preceded press for Onslaught entry at offset={offset}: {sent:?}"
            );
            assert!(
                !sent[press_pos + 1..release_pos]
                    .iter()
                    .any(|p| *p == (50101, None)),
                "Onslaught entry Shield Bash ran between block press and release at offset={offset}: {sent:?}"
            );
        }
        graph.close(&mut rig.dispatch).unwrap();
    }
}

#[test]
fn shield_counter_after_defend_success_right_after_autoblock_still_casts() {
    let Some((mut rig, graph)) = lancer() else { return; };
    start(&mut rig, 131100);
    tick(&mut rig, 235);
    assert_eq!(current(&rig), Some(131130));
    outgoing(&mut rig);
    let block_at = auto_block(&mut rig, 1300).expect("auto-block never started");
    // The owed block defends nothing. A manual one right after it does.
    block(&mut rig, true);
    tick(&mut rig, block_at + 40);
    assert_eq!(current(&rig), Some(20200));
    rig.packet(
        "S_DEFEND_SUCCESS",
        json!({"gameId":111,"skill":20200,"perfect":true}),
        false,
    );
    start(&mut rig, 80200);
    tick(&mut rig, block_at + 80);
    let sent = outgoing(&mut rig);
    assert!(
        sent.iter().any(|p| *p == (80200, None)),
        "Shield Counter should cast after S_DEFEND_SUCCESS: {sent:?}"
    );
    assert_eq!(current(&rig), Some(80200));
    graph.close(&mut rig.dispatch).unwrap();
}

#[test]
fn manual_hold_after_early_autoblock_flush_still_takes_over_guard() {
    let Some((mut rig, graph)) = lancer() else { return; };
    rig.host.kernel.settings.mutate(|s| s["delay"] = json!(10));
    start(&mut rig, 131100);
    tick(&mut rig, 235);
    assert_eq!(current(&rig), Some(131130));
    outgoing(&mut rig);
    let block_at = auto_block(&mut rig, 1300).expect("auto-block never started");
    // Shield Bash arrives at delta=0, flushing auto-block release into the delay queue.
    start(&mut rig, 50101);
    tick(&mut rig, block_at + 1);
    // Player manually holds block before the queued release executes.
    block(&mut rig, true);
    tick(&mut rig, block_at + 60);
    // Manual takeover must prevent the queued auto-release from dropping block prematurely,
    // and once the player releases, block releases cleanly.
    block(&mut rig, false);
    tick(&mut rig, block_at + 100);
    let sent = outgoing(&mut rig);
    let down = sent.iter().filter(|p| **p == (20200, Some(true))).count();
    let up = sent.iter().filter(|p| **p == (20200, Some(false))).count();
    assert_eq!(down, up, "unbalanced block after manual takeover: {sent:?}");
    assert_ne!(current(&rig), Some(20200));
    graph.close(&mut rig.dispatch).unwrap();
}

#[test]
fn server_rejection_recovery_does_not_strand_block_when_spamming_shield_bash() {
    // Mirrors the combat-log pattern: spamming Shield Bash right across auto-block.
    let Some((mut rig, graph)) = lancer() else { return; };
    start(&mut rig, 131100);
    tick(&mut rig, 235);
    assert_eq!(current(&rig), Some(131130));
    outgoing(&mut rig);
    let block_at = auto_block(&mut rig, 1300).expect("auto-block never started");
    // Spam Shield Bash every 2ms starting at the exact millisecond auto-block fires.
    for dt in (0..=20).step_by(2) {
        if dt > 0 {
            tick(&mut rig, block_at + dt);
        }
        start(&mut rig, 50101);
    }
    tick(&mut rig, block_at + 120);
    let sent = outgoing(&mut rig);
    let down = sent.iter().filter(|p| **p == (20200, Some(true))).count();
    let up = sent.iter().filter(|p| **p == (20200, Some(false))).count();
    assert_eq!(down, 1, "expected one block press: {sent:?}");
    assert_eq!(up, 1, "expected one block release: {sent:?}");
    let press_pos = sent.iter().position(|p| *p == (20200, Some(true))).unwrap();
    let release_pos = sent.iter().position(|p| *p == (20200, Some(false))).unwrap();
    let bash_pos = sent.iter().position(|p| *p == (50101, None)).unwrap();
    assert!(
        press_pos < release_pos && release_pos < bash_pos,
        "expected press -> release -> Shield Bash order: {sent:?}"
    );
    assert_eq!(current(&rig), Some(50101));
    graph.close(&mut rig.dispatch).unwrap();
}

#[test]
fn direct_or_redelayed_execute_flushes_active_autoblock_before_sending_skill() {
    // Exercises Emulator::flush_generated_guard directly (e.g. a skill already queued or
    // re-delayed in emulation.rs that executes while auto-block 20200 is still active).
    let Some((mut rig, graph)) = lancer() else { return; };
    start(&mut rig, 131100);
    tick(&mut rig, 235);
    assert_eq!(current(&rig), Some(131130));
    outgoing(&mut rig);
    let block_at = auto_block(&mut rig, 1300).expect("auto-block never started");
    let event = json!({"skill":50101,"loc":{"x":1,"y":2,"z":3},"w":1,"continue":false});
    let plan = graph.emulator.data(&event).unwrap();
    let cast = graph.emulator.bare("C_START_SKILL", event).unwrap();
    graph
        .emulator
        .execute(&mut rig.dispatch, cast, plan, Some(6), false)
        .unwrap();
    tick(&mut rig, block_at + 120);
    let sent = outgoing(&mut rig);
    let down = sent.iter().filter(|p| **p == (20200, Some(true))).count();
    let up = sent.iter().filter(|p| **p == (20200, Some(false))).count();
    assert_eq!(down, 1, "expected one block press: {sent:?}");
    assert_eq!(up, 1, "expected one block release (no duplicate): {sent:?}");
    let press_pos = sent.iter().position(|p| *p == (20200, Some(true))).unwrap();
    let release_pos = sent.iter().position(|p| *p == (20200, Some(false))).unwrap();
    let bash_pos = sent.iter().position(|p| *p == (50101, None)).unwrap();
    assert!(
        press_pos < release_pos && release_pos < bash_pos,
        "expected press -> release -> Shield Bash order: {sent:?}"
    );
    assert_eq!(current(&rig), Some(50101));
    graph.close(&mut rig.dispatch).unwrap();
}

#[test]
fn super_leap_precasts_charging_lunge_via_targeted_skill_and_chains_to_280101() {
    for (bonus, jitter) in [(0, 0.), (20, 0.), (45, 40.)] {
        let Some((mut rig, graph)) = lancer_with_speed(bonus, false) else { return; };
        for i in 0..30 {
            rig.native_ping.add_result(if jitter > 0. && i % 2 == 0 {
                280. + jitter
            } else {
                280.
            });
        }
        start(&mut rig, 280100);
        // Wait for 151000 (typeId=29 -> 30ms skill_delay + jitter) and chain into 280101.
        let mut saw_lunge = false;
        let mut leap_at = None;
        for t in 1..=250 {
            rig.advance(t);
            if current(&rig) == Some(151000) {
                saw_lunge = true;
            }
            if current(&rig) == Some(280101) {
                leap_at = Some(t);
                break;
            }
        }
        assert!(
            saw_lunge,
            "Super Leap must precast Charging Lunge (bonus={bonus}, jitter={jitter})"
        );
        let leap_at = leap_at.expect("Super Leap did not chain to 280101");
        let packets = emitted(&mut rig);
        let targeted: Vec<_> = packets
            .iter()
            .filter(|(out, name, _)| *out && name == "C_START_TARGETED_SKILL")
            .collect();
        assert!(!targeted.is_empty(), "Charging Lunge was never sent: {packets:?}");
        assert_eq!(id(&targeted[0].2["skill"]), 151000);
        let loc = &targeted[0].2["loc"];
        let dest = &targeted[0].2["dest"];
        let dist = crate::prediction::host::distance(loc, dest);
        assert!(
            (dist - 95.).abs() < 1.,
            "expected ~95-unit dash dest, got {dist}: {}",
            targeted[0].2
        );
        assert_eq!(
            targeted[0].2["targets"].as_array().map(Vec::len),
            Some(1),
            "targeted lunge must include targets array: {}",
            targeted[0].2
        );
        assert!(
            !packets
                .iter()
                .any(|(out, name, data)| *out && name == "C_START_SKILL" && id(&data["skill"]) == 151000),
            "Charging Lunge must NEVER be sent as C_START_SKILL: {packets:?}"
        );
        assert!(
            packets
                .iter()
                .any(|(out, name, data)| *out && name == "C_START_SKILL" && id(&data["skill"]) == 280100),
            "expected C_START_SKILL(280100) after Charging Lunge: {packets:?}"
        );
        assert!(
            !packets
                .iter()
                .any(|(out, name, _)| !*out && name == "S_INSTANT_DASH"),
            "Super Leap entry precast must not emit speculative S_INSTANT_DASH (jitter={jitter}): {packets:?}"
        );
        // Late server S_INSTANT_DASH arriving during 280101 must also be suppressed.
        assert!(
            rig.packet(
                "S_INSTANT_DASH",
                json!({"gameId":111,"target":0,"loc":dest,"w":1}),
                false
            )
            .is_none(),
            "late server S_INSTANT_DASH from entry precast must be silenced"
        );
        let action = rig.host.kernel.core.action_snap();
        let data = rig.host.kernel.tables.info(280101).unwrap();
        let lock = data["lastHit"]
            .as_f64()
            .unwrap()
            .max(data["cancels"]["rearStartTime"].as_f64().unwrap());
        let safe = (action.last_stage_time - 1700000001000. + lock / action.speed_real + 10.)
            .ceil() as u64;
        assert!(safe > leap_at);
        tick(&mut rig, safe - 1);
        assert_eq!(current(&rig), Some(280101), "early block on Super Leap");
        assert!(!outgoing(&mut rig).iter().any(|p| p.0 == 20200));
        tick(&mut rig, safe + 60);
        assert_eq!(current(&rig), None);
        outgoing(&mut rig);
        assert_eq!(
            next_cast(&mut rig),
            BLOCKED,
            "auto-block after Super Leap (bonus={bonus}, jitter={jitter})"
        );
        graph.close(&mut rig.dispatch).unwrap();
    }
}

#[test]
fn super_leap_only_uses_charging_lunge_and_falls_back_when_lunge_on_cooldown() {
    let Some((mut rig, graph)) = lancer() else { return; };
    rig.packet(
        "S_START_COOLTIME_SKILL",
        json!({"skill":{"id":151000,"type":1},"cooldown":10000}),
        false,
    );
    rig.dispatch.emitted_packets.clear();
    start(&mut rig, 280100);
    tick(&mut rig, 80);
    assert_eq!(
        current(&rig),
        Some(280100),
        "Super Leap should cast directly when Charging Lunge is on cooldown"
    );
    let packets = emitted(&mut rig);
    let mut sent_skills: Vec<(String, u32)> = packets
        .into_iter()
        .filter(|(out, name, _)| {
            *out && matches!(
                name.as_str(),
                "C_START_SKILL" | "C_START_TARGETED_SKILL" | "C_PRESS_SKILL"
            )
        })
        .map(|(_, name, data)| (name, id(&data["skill"])))
        .collect();
    sent_skills.dedup();
    assert_eq!(
        sent_skills,
        vec![("C_START_SKILL".to_string(), 280100)],
        "Super Leap must not precast any other entry skill when 151000 is on cooldown"
    );
    graph.close(&mut rig.dispatch).unwrap();
}

#[test]
fn super_leap_chains_naturally_from_valid_predecessors_without_charging_lunge() {
    // 1. Chained Spring Attack (131130) -> Super Leap (280101)
    {
        let Some((mut rig, graph)) = lancer() else { return; };
        start(&mut rig, 131100);
        tick(&mut rig, 235);
        assert_eq!(current(&rig), Some(131130));
        emitted(&mut rig);
        let until =
            (rig.host.kernel.core.action_snap().last_stage_time - 1700000001000.) as u64 + 890;
        tick(&mut rig, until - 90);
        start(&mut rig, 280100);
        tick(&mut rig, until + 60);
        assert_eq!(current(&rig), Some(280101));
        let packets = emitted(&mut rig);
        assert!(
            !packets
                .iter()
                .any(|(out, name, _)| *out && name == "C_START_TARGETED_SKILL"),
            "chained Spring Attack must chain directly into Super Leap without Charging Lunge: {packets:?}"
        );
        graph.close(&mut rig.dispatch).unwrap();
    }
    // 2. Chained Wallop (251030) -> Super Leap (280101)
    {
        let Some((mut rig, graph)) = lancer() else { return; };
        start(&mut rig, 251000);
        tick(&mut rig, 235);
        assert_eq!(current(&rig), Some(251030));
        emitted(&mut rig);
        tick(&mut rig, 980);
        start(&mut rig, 280100);
        tick(&mut rig, 1100);
        assert_eq!(current(&rig), Some(280101));
        let packets = emitted(&mut rig);
        assert!(
            !packets
                .iter()
                .any(|(out, name, _)| *out && name == "C_START_TARGETED_SKILL"),
            "Wallop must chain directly into Super Leap without Charging Lunge: {packets:?}"
        );
        graph.close(&mut rig.dispatch).unwrap();
    }
    // 3. Shield Bash (50101) -> Super Leap (280101)
    {
        let Some((mut rig, graph)) = lancer() else { return; };
        start(&mut rig, 50101);
        tick(&mut rig, 40);
        assert_eq!(current(&rig), Some(50101));
        emitted(&mut rig);
        start(&mut rig, 280100);
        tick(&mut rig, 550);
        assert_eq!(current(&rig), Some(280101));
        let packets = emitted(&mut rig);
        assert!(
            !packets
                .iter()
                .any(|(out, name, _)| *out && name == "C_START_TARGETED_SKILL"),
            "Shield Bash must chain directly into Super Leap without Charging Lunge: {packets:?}"
        );
        graph.close(&mut rig.dispatch).unwrap();
    }
}

#[test]
fn super_leap_block_cancels_non_chaining_skills_and_precasts_charging_lunge() {
    for non_chain in [100300, 181100] {
        let Some((mut rig, graph)) = lancer() else { return; };
        start(&mut rig, non_chain);
        tick(&mut rig, 40);
        assert_eq!(current(&rig), Some(non_chain));
        emitted(&mut rig);
        let rear = rig.host.kernel.tables.info(non_chain).unwrap()["cancels"]["rearStartTime"]
            .as_f64()
            .unwrap()
            .ceil() as u64;
        tick(&mut rig, rear + 20);
        start(&mut rig, 280100);
        tick(&mut rig, rear + 180);
        assert_eq!(
            current(&rig),
            Some(280101),
            "Super Leap after {non_chain} must chain to 280101"
        );
        let mut sent: Vec<(String, u32, Option<bool>)> = emitted(&mut rig)
            .into_iter()
            .filter(|(out, name, _)| {
                *out && matches!(
                    name.as_str(),
                    "C_PRESS_SKILL" | "C_START_TARGETED_SKILL" | "C_START_SKILL"
                )
            })
            .map(|(_, name, data)| (name, id(&data["skill"]), data["press"].as_bool()))
            .filter(|(_, skill, _)| *skill != non_chain)
            .collect();
        // Repeats of the unanswered casts interleave. First sends matter.
        let mut seen = vec![];
        sent.retain(|p| {
            let new = !seen.contains(p);
            seen.push(p.clone());
            new
        });
        assert_eq!(
            sent,
            vec![
                ("C_PRESS_SKILL".to_string(), 20200, Some(true)),
                ("C_PRESS_SKILL".to_string(), 20200, Some(false)),
                ("C_START_TARGETED_SKILL".to_string(), 151000, None),
                ("C_START_SKILL".to_string(), 280100, None),
            ],
            "unexpected packet sequence after non-chaining {non_chain}"
        );
        graph.close(&mut rig.dispatch).unwrap();
    }
}

#[test]
fn rejected_charging_lunge_cancels_super_leap_without_slow_fallback() {
    let Some((mut rig, graph)) = lancer() else { return; };
    start(&mut rig, 280100);
    let mut lunge_at = None;
    for t in 1..=100 {
        rig.advance(t);
        if current(&rig) == Some(151000) {
            lunge_at = Some(t);
            break;
        }
    }
    let lunge_at = lunge_at.expect("Charging Lunge precast never started");
    reject(&mut rig, 151000);
    tick(&mut rig, lunge_at + 900);
    assert_eq!(current(&rig), None);
    let mut sent: Vec<(String, u32)> = emitted(&mut rig)
        .into_iter()
        .filter(|(out, name, _)| *out && matches!(name.as_str(), "C_START_SKILL" | "C_START_TARGETED_SKILL"))
        .map(|(_, name, data)| (name, id(&data["skill"])))
        .collect();
    sent.dedup();
    assert_eq!(
        sent,
        vec![("C_START_TARGETED_SKILL".to_string(), 151000)],
        "rejected Charging Lunge must not downgrade Super Leap to slow 280100"
    );
    graph.close(&mut rig.dispatch).unwrap();
}

#[test]
fn super_leap_during_autoblock_releases_block_before_charging_lunge_and_manual_dash_works() {
    // 1. Pressing Super Leap right when auto-block starts must release block before 151000.
    {
        let Some((mut rig, graph)) = lancer() else { return; };
        rig.host.kernel.settings.mutate(|s| s["delay"] = json!(10));
        start(&mut rig, 131100);
        tick(&mut rig, 250);
        assert_eq!(current(&rig), Some(131130));
        emitted(&mut rig);
        let block_at = auto_block(&mut rig, 1400).expect("auto-block never started");
        start(&mut rig, 280100);
        tick(&mut rig, block_at + 180);
        assert_eq!(current(&rig), Some(280101));
        let sent: Vec<(String, u32, Option<bool>)> = emitted(&mut rig)
            .into_iter()
            .filter(|(out, name, _)| {
                *out && matches!(
                    name.as_str(),
                    "C_PRESS_SKILL" | "C_START_TARGETED_SKILL" | "C_START_SKILL"
                )
            })
            .map(|(_, name, data)| (name, id(&data["skill"]), data["press"].as_bool()))
            .collect();
        let press_pos = sent
            .iter()
            .position(|p| p.1 == 20200 && p.2 == Some(true))
            .expect("expected block press");
        let release_pos = sent
            .iter()
            .position(|p| p.1 == 20200 && p.2 == Some(false))
            .expect("expected block release");
        let lunge_pos = sent
            .iter()
            .position(|p| p.0 == "C_START_TARGETED_SKILL" && p.1 == 151000)
            .expect("expected Charging Lunge");
        let leap_pos = sent
            .iter()
            .position(|p| p.0 == "C_START_SKILL" && p.1 == 280100)
            .expect("expected Super Leap");
        assert!(
            press_pos < release_pos && release_pos < lunge_pos && lunge_pos < leap_pos,
            "expected press -> release -> targeted 151000 -> 280100 order: {sent:?}"
        );
        graph.close(&mut rig.dispatch).unwrap();
    }
    // 2. Manual Charging Lunge still emits predicted S_INSTANT_DASH and optional superleap hotkey works.
    {
        let Some((mut rig, graph)) = lancer() else { return; };
        rig.packet(
            "C_START_TARGETED_SKILL",
            json!({
                "skill": {"id": 151000, "type": 1},
                "loc": {"x": 1, "y": 2, "z": 3},
                "w": 1,
                "dest": {"x": 100, "y": 2, "z": 3},
                "targets": [{"gameId": 0, "hitCylinderId": 0}]
            }),
            false,
        );
        tick(&mut rig, 70);
        let packets = emitted(&mut rig);
        assert!(
            packets
                .iter()
                .any(|(out, name, _)| !*out && name == "S_INSTANT_DASH"),
            "manual Charging Lunge must still emit predicted S_INSTANT_DASH: {packets:?}"
        );
        // Natural chain via optional superleap hotkey during manual Charging Lunge -> 280101.
        graph
            .emulator
            .helpers_for_graph()
            .unwrap()
            .lancer
            .hotkey(&rig.host, &mut rig.dispatch, "superleap")
            .unwrap();
        tick(&mut rig, 120);
        assert_eq!(
            current(&rig),
            Some(280101),
            "optional superleap hotkey must trigger Super Leap"
        );
        graph.close(&mut rig.dispatch).unwrap();
    }
}

#[test]
fn foreign_healer_cancel_skill_does_not_clear_queued_lancer_leap_or_autoblock() {
    // 1. Mystic Titanic Favor (53010) and Priest Focus Heal (193010 / 190100) during
    //    queued Super Leap entry must neither clear the queue nor get swallowed.
    {
        let Some((mut rig, graph)) = lancer() else { return; };
        start(&mut rig, 280100);
        tick(&mut rig, 10);
        for foreign in [53010, 193010, 190100] {
            assert!(
                rig.packet(
                    "C_CANCEL_SKILL",
                    json!({"skill": {"id": foreign, "type": 1}, "type": 1}),
                    false,
                )
                .is_some(),
                "foreign C_CANCEL_SKILL({foreign}) must pass untouched"
            );
        }
        tick(&mut rig, 120);
        assert_eq!(
            current(&rig),
            Some(280101),
            "queued Super Leap must survive Mystic/Priest C_CANCEL_SKILL"
        );
        graph.close(&mut rig.dispatch).unwrap();
    }
    // 2. Foreign C_CANCEL_SKILL(53010) during buffered Super Leap inside Spring Attack
    //    hit-guard window must neither swallow the packet nor drop Super Leap.
    {
        let Some((mut rig, graph)) = lancer() else { return; };
        start(&mut rig, 131100);
        tick(&mut rig, 235);
        assert_eq!(current(&rig), Some(131130));
        let until =
            (rig.host.kernel.core.action_snap().last_stage_time - 1700000001000.) as u64 + 890;
        tick(&mut rig, until - 90);
        start(&mut rig, 280100);
        tick(&mut rig, until - 40);
        assert!(
            rig.packet(
                "C_CANCEL_SKILL",
                json!({"skill": {"id": 53010, "type": 1}, "type": 1}),
                false,
            )
            .is_some(),
            "foreign 53010 cancel must not be blocked during Spring hit-guard"
        );
        tick(&mut rig, until + 60);
        assert_eq!(
            current(&rig),
            Some(280101),
            "buffered Super Leap must survive Mystic 53010 cancel"
        );
        graph.close(&mut rig.dispatch).unwrap();
    }
    // 3. Genuine Lancer C_CANCEL_SKILL(190100, type=1) while casting Pledge of Protection
    //    still cancels the active lock-on skill normally.
    {
        let Some((mut rig, graph)) = lancer() else { return; };
        start(&mut rig, 190100);
        tick(&mut rig, 25);
        assert_eq!(current(&rig), Some(190100));
        rig.packet(
            "C_CANCEL_SKILL",
            json!({"skill": {"id": 190100, "type": 1}, "type": 1}),
            false,
        );
        tick(&mut rig, 40);
        assert_eq!(
            current(&rig),
            None,
            "genuine Pledge of Protection cancel must still end the skill"
        );
        graph.close(&mut rig.dispatch).unwrap();
    }
}

#[test]
fn speed_skating_expiration_and_refresh_keep_attack_speed_synced_with_server() {
    fn setup_skating() -> Option<(Rig, Arc<Graph>)> {
        let (mut rig, graph) = lancer_with_speed(40, false)?;
        {
            let mut records = rig.records.lock().unwrap();
            records["abnormality"]["81112210"] = json!({
                "id": 81112210,
                "time": 5000,
                "bySkillCategory": [],
                "AbnormalityEffect": [{"type": 24, "method": 2, "value": 23}]
            });
            records["abnormality"]["81112100"] = json!({
                "id": 81112100,
                "time": 5000,
                "bySkillCategory": [],
                "AbnormalityEffect": [{"type": 24, "method": 2, "value": 1}]
            });
        }
        // Ping = 150ms, fixture jitter = 10ms (> 0).
        for _ in 0..30 {
            rig.native_ping.add_result(150.);
        }
        let (ping, jitter) = rig.host.kernel.ping.values();
        assert_eq!((ping, jitter), (150., 10.));
        rig.packet(
            "S_PLAYER_STAT_UPDATE",
            json!({"stamina":5000,"attackSpeed":100,"attackSpeedBonus":40}),
            false,
        );
        Some((rig, graph))
    }
    let bonus = |rig: &Rig| {
        rig.host.kernel.library.player_shared()["attackSpeedBonus"]
            .as_f64()
            .unwrap()
    };

    // 1. Normal expiry with jitter > 0: rollback timer must NOT fire at +ping (4990ms)
    //    and re-add +23 before server S_ABNORMALITY_END arrives at 5000ms.
    {
        let Some((mut rig, graph)) = setup_skating() else { return; };
        rig.packet(
            "S_ABNORMALITY_BEGIN",
            json!({"target":111,"source":111,"id":81112210,"duration":5000,"stacks":1}),
            false,
        );
        rig.packet(
            "S_PLAYER_STAT_UPDATE",
            json!({"stamina":5000,"attackSpeed":100,"attackSpeedBonus":63}),
            false,
        );
        assert_eq!(bonus(&rig), 63.);
        // Early local end fires at 5000 - 150 - 10 = 4840ms.
        rig.advance(4840);
        assert_eq!(bonus(&rig), 40., "early end should drop Speed Skating +23");
        // Check across the old premature rollback window (4840 + 150 = 4990ms .. 4999ms).
        for t in [4990, 4992, 4996, 4999] {
            rig.advance(t);
            assert_eq!(
                bonus(&rig),
                40.,
                "attackSpeedBonus must not flicker back to 63 at t={t}ms before server end"
            );
        }
        // Server confirms end at 5000ms.
        rig.advance(5000);
        rig.packet(
            "S_ABNORMALITY_END",
            json!({"target":111,"id":81112210}),
            false,
        );
        rig.packet(
            "S_PLAYER_STAT_UPDATE",
            json!({"stamina":5000,"attackSpeed":100,"attackSpeedBonus":40}),
            false,
        );
        rig.advance(5400);
        assert_eq!(bonus(&rig), 40.);
        graph.close(&mut rig.dispatch).unwrap();
    }

    // 2. Server sends S_PLAYER_STAT_UPDATE(40) BEFORE S_ABNORMALITY_END:
    //    must NOT double-subtract -23 down to 17.
    {
        let Some((mut rig, graph)) = setup_skating() else { return; };
        rig.packet(
            "S_ABNORMALITY_BEGIN",
            json!({"target":111,"source":111,"id":81112210,"duration":5000,"stacks":1}),
            false,
        );
        rig.packet(
            "S_PLAYER_STAT_UPDATE",
            json!({"stamina":5000,"attackSpeed":100,"attackSpeedBonus":63}),
            false,
        );
        rig.advance(4840);
        assert_eq!(bonus(&rig), 40.);
        // Unrelated stat update while server still has 63 must keep predicted 40.
        rig.advance(4900);
        rig.packet(
            "S_PLAYER_STAT_UPDATE",
            json!({"stamina":4900,"attackSpeed":100,"attackSpeedBonus":63}),
            false,
        );
        assert_eq!(bonus(&rig), 40.);
        // Expiry stat update (40) arrives slightly ahead of S_ABNORMALITY_END.
        rig.advance(4995);
        rig.packet(
            "S_PLAYER_STAT_UPDATE",
            json!({"stamina":4900,"attackSpeed":100,"attackSpeedBonus":40}),
            false,
        );
        assert_eq!(
            bonus(&rig),
            40.,
            "S_PLAYER_STAT_UPDATE before S_ABNORMALITY_END must not double-subtract"
        );
        rig.advance(5000);
        rig.packet(
            "S_ABNORMALITY_END",
            json!({"target":111,"id":81112210}),
            false,
        );
        rig.advance(5400);
        assert_eq!(bonus(&rig), 40.);
        graph.close(&mut rig.dispatch).unwrap();
    }

    // 3. Server S_ABNORMALITY_REFRESH arrives during the early-end window:
    //    must restore 63 cleanly with no +86 spike and no later drop back to 40.
    {
        let Some((mut rig, graph)) = setup_skating() else { return; };
        rig.packet(
            "S_ABNORMALITY_BEGIN",
            json!({"target":111,"source":111,"id":81112210,"duration":5000,"stacks":1}),
            false,
        );
        rig.packet(
            "S_PLAYER_STAT_UPDATE",
            json!({"stamina":5000,"attackSpeed":100,"attackSpeedBonus":63}),
            false,
        );
        rig.advance(4840);
        assert_eq!(bonus(&rig), 40.);
        rig.advance(4900);
        rig.packet(
            "S_ABNORMALITY_REFRESH",
            json!({"target":111,"source":111,"id":81112210,"duration":5000,"stacks":1}),
            false,
        );
        assert_eq!(
            bonus(&rig),
            63.,
            "S_ABNORMALITY_REFRESH must immediately restore Speed Skating bonus"
        );
        for t in [4990, 5050, 5200, 5500, 6000] {
            rig.advance(t);
            assert_eq!(
                bonus(&rig),
                63.,
                "refreshed Speed Skating must stay 63 with no rollback spike/drop at t={t}ms"
            );
        }
        graph.close(&mut rig.dispatch).unwrap();
    }

    // 4. Stacked Chained Speed Skating (81112100, 5 stacks * +1) removes all 5 stacks on expiry.
    {
        let Some((mut rig, graph)) = setup_skating() else { return; };
        rig.packet(
            "S_ABNORMALITY_BEGIN",
            json!({"target":111,"source":111,"id":81112100,"duration":5000,"stacks":5}),
            false,
        );
        rig.packet(
            "S_PLAYER_STAT_UPDATE",
            json!({"stamina":5000,"attackSpeed":100,"attackSpeedBonus":45}),
            false,
        );
        rig.advance(4840);
        assert_eq!(
            bonus(&rig),
            40.,
            "5-stack Speed Skating expiry must subtract all 5 stacks"
        );
        graph.close(&mut rig.dispatch).unwrap();
    }
}

#[test]
fn divine_protection_during_onslaught_releases_block_first_and_targets_player_loc() {
    let Some((mut rig, graph)) = lancer() else { return; };
    let loc = json!({"x": -130605., "y": -113570., "z": 248.});
    rig.packet("C_PLAYER_LOCATION", json!({"loc": loc, "w": -1.532, "type": 0}), false);
    rig.packet(
        "C_START_SKILL",
        json!({"skill": 30200, "loc": loc, "w": -1.532, "continue": false}),
        false,
    );
    // Wait for chained Onslaught (30230) to start via entry precast.
    let mut onsl_at = None;
    for t in 1..=900 {
        rig.advance(t);
        if current(&rig) == Some(30230) {
            onsl_at = Some(t);
            break;
        }
    }
    let onsl_at = onsl_at.expect("Onslaught never started");
    emitted(&mut rig);
    // Trigger the Divine Protection hotkey during Onslaught.
    graph
        .emulator
        .helpers_for_graph()
        .unwrap()
        .lancer
        .hotkey(&rig.host, &mut rig.dispatch, "divine")
        .unwrap();
    // Advance until Divine Protection (300100) starts locally.
    let mut dp_at = None;
    for t in onsl_at + 1..=onsl_at + 2600 {
        rig.advance(t);
        if current(&rig) == Some(300100) {
            dp_at = Some(t);
            break;
        }
    }
    assert!(dp_at.is_some(), "Divine Protection (300100) never started");
    let packets = emitted(&mut rig);
    let wire: Vec<(String, u32, Option<bool>)> = packets
        .iter()
        .filter(|(out, name, _)| *out && matches!(name.as_str(), "C_PRESS_SKILL" | "C_START_SKILL"))
        .map(|(_, name, data)| (name.clone(), id(&data["skill"]), data["press"].as_bool()))
        .collect();
    let press_pos = wire
        .iter()
        .position(|p| p.0 == "C_PRESS_SKILL" && p.1 == 20200 && p.2 == Some(true))
        .expect("expected block press 20200");
    let release_pos = wire
        .iter()
        .position(|p| p.0 == "C_PRESS_SKILL" && p.1 == 20200 && p.2 == Some(false))
        .expect("expected block release 20200");
    let dp_pos = wire
        .iter()
        .position(|p| p.0 == "C_START_SKILL" && p.1 == 300100)
        .expect("expected C_START_SKILL 300100");
    assert!(
        press_pos < release_pos && release_pos < dp_pos,
        "block press and release must precede Divine Protection on the wire: {wire:?}"
    );
    let dp_pkt = packets
        .iter()
        .find(|(out, name, data)| *out && name == "C_START_SKILL" && id(&data["skill"]) == 300100)
        .expect("missing outgoing C_START_SKILL 300100");
    let dist = crate::prediction::host::distance(&dp_pkt.2["loc"], &dp_pkt.2["dest"]);
    assert!(
        dist < 1.,
        "Divine Protection dest must match player loc (not 0,0,0), dist={dist}, pkt={}",
        dp_pkt.2
    );
    assert!(
        dp_pkt.2["dest"]["x"].as_f64().unwrap().abs() > 1000.,
        "Divine Protection dest must not be zero vector: {}",
        dp_pkt.2
    );
    graph.close(&mut rig.dispatch).unwrap();
}

#[test]
fn delayed_autoblock_press_never_cancels_its_own_release() {
    let Some((mut rig, graph)) = lancer() else { return; };
    rig.host.kernel.settings.mutate(|s| s["delay"] = json!(25));
    start(&mut rig, 131100);
    for t in 1..=400 {
        rig.advance(t);
        if current(&rig) == Some(131130) {
            break;
        }
    }
    assert_eq!(current(&rig), Some(131130));
    outgoing(&mut rig);
    auto_block(&mut rig, 1500).expect("auto-block never started");
    start(&mut rig, 210400);
    tick(&mut rig, 1700);
    let sent = outgoing(&mut rig);
    let down = sent.iter().filter(|p| **p == (20200, Some(true))).count();
    let up = sent.iter().filter(|p| **p == (20200, Some(false))).count();
    assert_eq!(
        (down, up),
        (1, 1),
        "delayed Lancer auto-block press must still send its own release: {sent:?}"
    );
    graph.close(&mut rig.dispatch).unwrap();
}

#[test]
fn lancer_catalepticon_99000010_stun_cleanse_always_unlocks_with_type_25() {
    let loc = json!({"x":100.,"y":200.,"z":300.});
    let add_99000010 = |rig: &mut Rig| {
        rig.records.lock().unwrap()["abnormality"]["99000010"] = json!({
            "id": 99000010,
            "time": 3000,
            "bySkillCategory": [],
            "AbnormalityEffect": [{"type": 211, "method": 0, "value": 5}]
        });
        rig.packet("C_PLAYER_LOCATION", json!({"loc":loc,"w":1,"type":0}), false);
    };
    let ends_for = |rig: &mut Rig| -> Vec<(u32, u8, u32, u32)> {
        emitted(rig)
            .into_iter()
            .filter(|(out, name, _)| !*out && name == "S_ACTION_END")
            .map(|(_, _, data)| {
                (
                    id(&data["id"]),
                    data["skill"]["type"].as_u64().unwrap_or(0) as u8,
                    id(&data["skill"]),
                    id(&data["type"]),
                )
            })
            .collect()
    };

    // 1. Pre-stun Lancer cast + 99000010 stun (distance=0, not -1) + stale unrelated S_ACTION_END
    //    + cleanse S_ABNORMALITY_END arriving first -> must unlock with type=25 and allow follow-up.
    {
        let Some((mut rig, graph)) = lancer() else { return; };
        add_99000010(&mut rig);
        start(&mut rig, 131100);
        tick(&mut rig, 25);
        assert_eq!(current(&rig), Some(181100));
        emitted(&mut rig);

        rig.packet(
            "S_ABNORMALITY_BEGIN",
            json!({"target":111,"source":222,"id":99000010,"duration":3000,"stacks":1}),
            false,
        );
        assert!(rig
            .packet(
                "S_ACTION_STAGE",
                json!({
                    "gameId": 111,
                    "templateId": 10102,
                    "id": 7001,
                    "skill": {"id": 1101204, "type": 2},
                    "stage": 0,
                    "speed": 1.0,
                    "projectileSpeed": 1.0,
                    "effectScale": 1.0,
                    "loc": loc,
                    "dest": loc,
                    "w": 1.0,
                    "animSeq": [{"duration": 88888888, "xyRate": 1.0, "zRate": 1.0, "distance": 0.0}]
                }),
                false,
            )
            .is_some());
        emitted(&mut rig);

        // A stale unrelated S_ACTION_END (different action id) must not wipe in_action for active stun.
        rig.packet(
            "S_ACTION_END",
            json!({"gameId":111,"templateId":10102,"id":6999,"skill":{"id":999999,"type":1},"loc":loc,"type":0,"w":1.0}),
            false,
        );
        assert!(rig.host.kernel.core.action_snap().in_action);
        assert_eq!(rig.host.kernel.core.action_snap().last_stage_id, 7001);

        // Healer cleanses 99000010 (S_ABNORMALITY_END arrives first).
        tick(&mut rig, 400);
        emitted(&mut rig);
        rig.packet(
            "S_ABNORMALITY_END",
            json!({"target":111,"id":99000010}),
            false,
        );
        let ends = ends_for(&mut rig);
        assert!(
            ends.iter()
                .any(|&(aid, kind, skill_id, end_type)| aid == 7001
                    && kind == 2
                    && skill_id == 1101204
                    && end_type == 25),
            "Cleanse of 99000010 must unlock stun 7001 with type=25: {ends:?}"
        );
        assert!(!rig.host.kernel.core.action_snap().in_action);
        assert!(
            rig.packet(
                "S_ACTION_END",
                json!({"gameId":111,"templateId":10102,"id":7001,"skill":{"id":1101204,"type":2},"loc":loc,"type":25,"w":1.0}),
                false,
            )
            .is_none(),
            "Duplicate server S_ACTION_END(7001, type=25) must be suppressed"
        );
        // Lancer can immediately cast and animate Shield Bash after cleanse.
        tick(&mut rig, 430);
        start(&mut rig, 50101);
        tick(&mut rig, 470);
        assert_eq!(current(&rig), Some(50101));
        graph.close(&mut rig.dispatch).unwrap();
    }

    // 2. Lancer stuck in stun after cleanse -> missed cast (Stage::Correct -> adopt) and Backstep (super)
    //    must BOTH end stun with type=25 (never type=6).
    {
        let Some((mut rig, graph)) = lancer() else { return; };
        add_99000010(&mut rig);
        rig.packet(
            "S_ACTION_STAGE",
            json!({
                "gameId": 111,
                "templateId": 10102,
                "id": 7002,
                "skill": {"id": 1101204, "type": 2},
                "stage": 0,
                "speed": 1.0,
                "projectileSpeed": 1.0,
                "effectScale": 1.0,
                "loc": loc,
                "dest": loc,
                "w": 1.0,
                "animSeq": [{"duration": 88888888, "xyRate": 1.0, "zRate": 1.0, "distance": -1.0}]
            }),
            false,
        );
        emitted(&mut rig);
        // Lancer presses Shield Bash while still in un-ended stun; local fails and records missed(50101).
        start(&mut rig, 50101);
        tick(&mut rig, 30);
        emitted(&mut rig);
        // Server accepts Shield Bash (character is already cleansed server-side).
        rig.packet(
            "S_ACTION_STAGE",
            json!({
                "gameId": 111,
                "templateId": 10102,
                "id": 8002,
                "skill": {"id": 50101, "type": 1},
                "stage": 0,
                "speed": 1.0,
                "projectileSpeed": 1.0,
                "effectScale": 1.0,
                "loc": loc,
                "dest": loc,
                "w": 1.0,
                "animSeq": []
            }),
            false,
        );
        let ends = ends_for(&mut rig);
        assert!(
            ends.iter()
                .any(|&(aid, kind, skill_id, end_type)| aid == 7002
                    && kind == 2
                    && skill_id == 1101204
                    && end_type == 25),
            "Lancer adopt() must end stuck stun with type=25, not type=6: {ends:?}"
        );
        assert_eq!(current(&rig), Some(50101));
        graph.close(&mut rig.dispatch).unwrap();
    }

    // 3. Stun delivered via S_EACH_SKILL_RESULT (duration=88888888) + 99000010 cleanse unlocks immediately.
    {
        let Some((mut rig, graph)) = lancer() else { return; };
        add_99000010(&mut rig);
        rig.packet(
            "S_EACH_SKILL_RESULT",
            json!({
                "source": 222,
                "owner": 222,
                "target": 111,
                "templateId": 1000,
                "skill": {"id": 104, "type": 1},
                "reaction": {
                    "enable": true,
                    "push": false,
                    "air": false,
                    "airChain": false,
                    "loc": loc,
                    "w": 1.0,
                    "skill": {"id": 1101204, "type": 2},
                    "stage": 0,
                    "id": 7004,
                    "animSeq": [{"duration": 88888888, "xyRate": 1.0, "zRate": 1.0, "distance": 0.0}]
                }
            }),
            false,
        );
        rig.packet(
            "S_ABNORMALITY_BEGIN",
            json!({"target":111,"source":222,"id":99000010,"duration":3000,"stacks":1}),
            false,
        );
        emitted(&mut rig);
        tick(&mut rig, 350);
        rig.packet(
            "S_ABNORMALITY_END",
            json!({"target":111,"id":99000010}),
            false,
        );
        let ends = ends_for(&mut rig);
        assert!(
            ends.iter()
                .any(|&(aid, kind, skill_id, end_type)| aid == 7004
                    && kind == 2
                    && skill_id == 1101204
                    && end_type == 25),
            "Cleanse of S_EACH_SKILL_RESULT 99000010 stun must emit S_ACTION_END(type=25): {ends:?}"
        );
        assert!(!rig.host.kernel.core.action_snap().in_action);
        tick(&mut rig, 380);
        start(&mut rig, 50101);
        tick(&mut rig, 420);
        assert_eq!(current(&rig), Some(50101));
        graph.close(&mut rig.dispatch).unwrap();
    }

    // 4. Non-25 fake S_ACTION_END on active stun must NOT poison state.end and silence real cleanse type=25,
    //    and a non-88888888 skill.type=2 stun stage still unlocks when 99000010 ends (including predicted end).
    {
        let Some((mut rig, graph)) = lancer() else { return; };
        add_99000010(&mut rig);
        rig.packet(
            "S_ABNORMALITY_BEGIN",
            json!({"target":111,"source":222,"id":99000010,"duration":3000,"stacks":1}),
            false,
        );
        rig.packet(
            "S_ACTION_STAGE",
            json!({
                "gameId": 111,
                "templateId": 10102,
                "id": 7005,
                "skill": {"id": 1101204, "type": 2},
                "stage": 0,
                "speed": 1.0,
                "projectileSpeed": 1.0,
                "effectScale": 1.0,
                "loc": loc,
                "dest": loc,
                "w": 1.0,
                "animSeq": [{"duration": 88888888, "xyRate": 1.0, "zRate": 1.0, "distance": -1.0}]
            }),
            false,
        );
        // Simulate an errant fake S_ACTION_END(type=6) for the active stun.
        rig.packet(
            "S_ACTION_END",
            json!({"gameId":111,"templateId":10102,"id":7005,"skill":{"id":1101204,"type":2},"loc":loc,"type":6,"w":1.0}),
            true,
        );
        // Server's real cleanse S_ACTION_END(type=25) must NOT be silenced.
        assert!(
            rig.packet(
                "S_ACTION_END",
                json!({"gameId":111,"templateId":10102,"id":7005,"skill":{"id":1101204,"type":2},"loc":loc,"type":25,"w":1.0}),
                false,
            )
            .is_some(),
            "Real server cleanse S_ACTION_END(type=25) must never be silenced by a non-25 fake end"
        );
        rig.packet(
            "S_ABNORMALITY_END",
            json!({"target":111,"id":99000010}),
            false,
        );

        // Non-88888888 skill.type=2 stun stage unlocked by early/fake S_ABNORMALITY_END(99000010).
        tick(&mut rig, 500);
        rig.packet(
            "S_ABNORMALITY_BEGIN",
            json!({"target":111,"source":222,"id":99000010,"duration":1000,"stacks":1}),
            false,
        );
        rig.packet(
            "S_ACTION_STAGE",
            json!({
                "gameId": 111,
                "templateId": 10102,
                "id": 7006,
                "skill": {"id": 1101204, "type": 2},
                "stage": 0,
                "speed": 1.0,
                "projectileSpeed": 1.0,
                "effectScale": 1.0,
                "loc": loc,
                "dest": loc,
                "w": 1.0,
                "animSeq": []
            }),
            false,
        );
        emitted(&mut rig);
        // Advance past predicted 99000010 expiry (1000 - ping 50 - jitter 10 = 940ms).
        tick(&mut rig, 1460);
        let ends = ends_for(&mut rig);
        assert!(
            ends.iter()
                .any(|&(aid, kind, skill_id, end_type)| aid == 7006
                    && kind == 2
                    && skill_id == 1101204
                    && end_type == 25),
            "Non-88888888 skill.type=2 stun must still unlock with type=25 when 99000010 ends: {ends:?}"
        );
        graph.close(&mut rig.dispatch).unwrap();
    }
}

#[test]
fn onslaught_root_beer_speed_mismatch_resyncs_autoblock_animation_and_hit_guard() {
    // Models the Root Beer (~95ms final-hit discrepancy) case on Onslaught 30230:
    // local speed 2.65 (lastHit 2566/2.65+10 = 978ms, animLength 2666.7/2.65 = 1006ms)
    // vs server speed 2.41 (lastHit 2566/2.41+10 = 1075ms — 97ms later, past local anim end).
    // 1. Auto-block & animation end both wait for server speed without restarting animation.
    {
        let Some((mut rig, graph)) = lancer_with_speed(165, false) else { return; };
        start(&mut rig, 30200);
        let mut onsl_at = None;
        for t in 1..=600 {
            rig.advance(t);
            if current(&rig) == Some(30230) {
                onsl_at = Some(t);
                break;
            }
        }
        let onsl_at = onsl_at.expect("Onslaught 30230 never started");
        let snap = rig.host.kernel.core.action_snap();
        let local_id = snap.last_stage_id;
        assert!((snap.speed_real - 2.65).abs() < 0.01);
        let started = (snap.last_stage_time - 1700000001000.) as u64;
        let local_gate = started + (2566.0f64 / 2.65 + 10.).ceil() as u64;
        let server_gate = started + (2566.0f64 / 2.41 + 10.).ceil() as u64;
        assert!(server_gate - local_gate >= 95);
        outgoing(&mut rig);

        // Server confirms 30230 at slower speed 2.41 after 160ms RTT.
        tick(&mut rig, onsl_at + 160);
        confirmed_on_time(&rig);
        stage_with_speed(&mut rig, 30230, 91, 2.41);
        let after = rig.host.kernel.core.action_snap();
        assert_eq!(
            after.last_stage_id, local_id,
            "speed sync must not restart Onslaught animation"
        );
        assert!((after.speed_real - 2.41).abs() < 0.001);

        // Must stay in 30230 past old local gate AND old local animation end, right up to server_gate.
        tick(&mut rig, server_gate - 1);
        assert_eq!(
            current(&rig),
            Some(30230),
            "Onslaught ended or auto-blocked before server lastHit"
        );
        assert!(
            !outgoing(&mut rig).iter().any(|p| p.0 == 20200),
            "auto-block fired before server lastHit"
        );

        tick(&mut rig, server_gate + 60);
        assert_eq!(current(&rig), None, "auto-block must follow server lastHit");
        assert_eq!(next_cast(&mut rig), BLOCKED);
        graph.close(&mut rig.dispatch).unwrap();
    }

    // 2. lancer_hits holds a buffered Spring Attack until server_gate (not local_gate)
    //    without dropping the input or clipping Onslaught's final hit.
    {
        let Some((mut rig, graph)) = lancer_with_speed(165, false) else { return; };
        start(&mut rig, 30200);
        let mut onsl_at = None;
        for t in 1..=600 {
            rig.advance(t);
            if current(&rig) == Some(30230) {
                onsl_at = Some(t);
                break;
            }
        }
        let onsl_at = onsl_at.expect("Onslaught 30230 never started");
        let snap = rig.host.kernel.core.action_snap();
        let local_id = snap.last_stage_id;
        let started = (snap.last_stage_time - 1700000001000.) as u64;
        let local_gate = started + (2566.0f64 / 2.65 + 10.).ceil() as u64;
        let server_gate = started + (2566.0f64 / 2.41 + 10.).ceil() as u64;
        outgoing(&mut rig);

        tick(&mut rig, onsl_at + 160);
        confirmed_on_time(&rig);
        stage_with_speed(&mut rig, 30230, 92, 2.41);
        assert_eq!(rig.host.kernel.core.action_snap().last_stage_id, local_id);

        // Press Spring Attack 140ms before server_gate (which is 43ms before stale local_gate).
        tick(&mut rig, server_gate - 140);
        start(&mut rig, 131100);
        tick(&mut rig, local_gate + 40);
        assert_eq!(
            current(&rig),
            Some(30230),
            "lancer_hits released follow-up at stale local speed"
        );
        tick(&mut rig, server_gate - 1);
        assert_eq!(
            current(&rig),
            Some(30230),
            "lancer_hits released follow-up 1ms before server lastHit"
        );
        let mut saw_spring = false;
        for t in server_gate..=server_gate + 450 {
            rig.advance(t);
            if current(&rig) == Some(131130) {
                saw_spring = true;
                break;
            }
        }
        assert!(
            saw_spring,
            "buffered Spring Attack must chain cleanly after server lastHit"
        );
        graph.close(&mut rig.dispatch).unwrap();
    }
}

#[test]
fn spring_attack_speed_mismatch_resyncs_autoblock_and_hit_guard() {
    // Spring Attack 131130 (lastHit=880): local speed 2.25 (gate +401ms) vs server 1.95 (gate +461ms).
    // 1. Auto-block waits for server 1.95 speed.
    {
        let Some((mut rig, graph)) = lancer_with_speed(125, false) else { return; };
        start(&mut rig, 131100);
        let mut spring_at = None;
        for t in 1..=300 {
            rig.advance(t);
            if current(&rig) == Some(131130) {
                spring_at = Some(t);
                break;
            }
        }
        let spring_at = spring_at.expect("Spring Attack 131130 never started");
        let snap = rig.host.kernel.core.action_snap();
        let local_id = snap.last_stage_id;
        let started = (snap.last_stage_time - 1700000001000.) as u64;
        let server_gate = started + (880.0f64 / 1.95 + 10.).ceil() as u64;
        outgoing(&mut rig);

        tick(&mut rig, spring_at + 150);
        confirmed_on_time(&rig);
        stage_with_speed(&mut rig, 131130, 93, 1.95);
        assert_eq!(rig.host.kernel.core.action_snap().last_stage_id, local_id);

        tick(&mut rig, server_gate - 1);
        assert_eq!(
            current(&rig),
            Some(131130),
            "Spring Attack auto-blocked before server lastHit"
        );
        assert!(!outgoing(&mut rig).iter().any(|p| p.0 == 20200));

        tick(&mut rig, server_gate + 60);
        assert_eq!(current(&rig), None, "auto-block must follow server lastHit");
        assert_eq!(next_cast(&mut rig), BLOCKED);
        graph.close(&mut rig.dispatch).unwrap();
    }

    // 2. lancer_hits holds buffered Wallop (even pressed BEFORE server confirm!) until server_gate.
    {
        let Some((mut rig, graph)) = lancer_with_speed(125, false) else { return; };
        start(&mut rig, 131100);
        let mut spring_at = None;
        for t in 1..=300 {
            rig.advance(t);
            if current(&rig) == Some(131130) {
                spring_at = Some(t);
                break;
            }
        }
        let spring_at = spring_at.expect("Spring Attack 131130 never started");
        let snap = rig.host.kernel.core.action_snap();
        let started = (snap.last_stage_time - 1700000001000.) as u64;
        let local_gate = started + (880.0f64 / 2.25 + 10.).ceil() as u64;
        let server_gate = started + (880.0f64 / 1.95 + 10.).ceil() as u64;
        outgoing(&mut rig);

        // Press Wallop before server confirmation arrives (within 250ms of server_gate).
        tick(&mut rig, server_gate - 200);
        start(&mut rig, 251000);
        // Server confirmation arrives slower (1.95) before stale local_gate.
        tick(&mut rig, local_gate - 40);
        confirmed_on_time(&rig);
        stage_with_speed(&mut rig, 131130, 94, 1.95);

        tick(&mut rig, local_gate + 20);
        assert_eq!(
            current(&rig),
            Some(131130),
            "Wallop released at stale local speed on Spring Attack"
        );
        tick(&mut rig, server_gate - 1);
        assert_eq!(current(&rig), Some(131130));

        tick(&mut rig, server_gate + 80);
        assert_eq!(
            current(&rig),
            Some(251030),
            "buffered Wallop must chain cleanly after Spring Attack server lastHit"
        );
        assert!(!outgoing(&mut rig).iter().any(|p| p.0 == 20200));
        let _ = spring_at;
        graph.close(&mut rig.dispatch).unwrap();
    }
}

#[test]
fn faster_server_speed_advances_autoblock_and_hit_guard_without_restart() {
    // Spring Attack 131130: local 1.80 (gate +499ms) vs server 2.40 (gate +377ms).
    // 1. Auto-block advances earlier to server speed.
    {
        let Some((mut rig, graph)) = lancer_with_speed(80, false) else { return; };
        start(&mut rig, 131100);
        let mut spring_at = None;
        for t in 1..=350 {
            rig.advance(t);
            if current(&rig) == Some(131130) {
                spring_at = Some(t);
                break;
            }
        }
        let spring_at = spring_at.expect("Spring Attack 131130 never started");
        let snap = rig.host.kernel.core.action_snap();
        let local_id = snap.last_stage_id;
        let started = (snap.last_stage_time - 1700000001000.) as u64;
        let local_gate = started + (880.0f64 / 1.80 + 10.).ceil() as u64;
        let server_gate = started + (880.0f64 / 2.40 + 10.).ceil() as u64;
        outgoing(&mut rig);

        tick(&mut rig, spring_at + 120);
        confirmed_on_time(&rig);
        stage_with_speed(&mut rig, 131130, 95, 2.40);
        assert_eq!(rig.host.kernel.core.action_snap().last_stage_id, local_id);

        tick(&mut rig, server_gate - 1);
        assert_eq!(current(&rig), Some(131130));
        assert!(!outgoing(&mut rig).iter().any(|p| p.0 == 20200));

        // Must complete auto-block well before the stale slower local_gate.
        tick(&mut rig, local_gate - 40);
        assert_eq!(
            current(&rig),
            None,
            "faster server speed must advance auto-block earlier than stale local_gate"
        );
        assert_eq!(next_cast(&mut rig), BLOCKED);
        graph.close(&mut rig.dispatch).unwrap();
    }

    // 2. Buffered Wallop releases earlier at faster server speed.
    {
        let Some((mut rig, graph)) = lancer_with_speed(80, false) else { return; };
        start(&mut rig, 131100);
        let mut spring_at = None;
        for t in 1..=350 {
            rig.advance(t);
            if current(&rig) == Some(131130) {
                spring_at = Some(t);
                break;
            }
        }
        let spring_at = spring_at.expect("Spring Attack 131130 never started");
        let snap = rig.host.kernel.core.action_snap();
        let started = (snap.last_stage_time - 1700000001000.) as u64;
        let local_gate = started + (880.0f64 / 1.80 + 10.).ceil() as u64;
        let server_gate = started + (880.0f64 / 2.40 + 10.).ceil() as u64;
        outgoing(&mut rig);

        tick(&mut rig, server_gate - 100);
        start(&mut rig, 251000);
        tick(&mut rig, server_gate - 80);
        confirmed_on_time(&rig);
        stage_with_speed(&mut rig, 131130, 96, 2.40);

        tick(&mut rig, server_gate - 1);
        assert_eq!(current(&rig), Some(131130));
        tick(&mut rig, local_gate - 40);
        assert_eq!(
            current(&rig),
            Some(251030),
            "buffered Wallop must release at faster server_gate instead of waiting for local_gate"
        );
        let _ = spring_at;
        graph.close(&mut rig.dispatch).unwrap();
    }
}

#[test]
fn multistage_super_leap_moving_skill_and_rounding_handle_server_speed_cleanly() {
    // 1. Multi-stage Super Leap 280101: server stage 0 arrives after local already entered stage 1.
    //    Stage 2 transition and auto-block must both adjust to server speed 1.80 (from local 2.25).
    {
        let Some((mut rig, graph)) = lancer_with_speed(125, false) else { return; };
        start(&mut rig, 280100);
        let mut leap_at = None;
        for t in 1..=250 {
            rig.advance(t);
            if current(&rig) == Some(280101) {
                leap_at = Some(t);
                break;
            }
        }
        let leap_at = leap_at.expect("Super Leap 280101 never started");
        let snap = rig.host.kernel.core.action_snap();
        let local_id = snap.last_stage_id;
        let started = (snap.last_stage_time - 1700000001000.) as u64;
        outgoing(&mut rig);

        // At local 2.25, stage 0 (250ms) ends at +111ms -> at +160ms local is in stage 1.
        tick(&mut rig, leap_at + 160);
        assert_eq!(rig.host.kernel.core.action_snap().last_stage_stage, 1);
        confirmed_on_time(&rig);
        stage_with_speed(&mut rig, 280101, 97, 1.80);
        assert_eq!(rig.host.kernel.core.action_snap().last_stage_id, local_id);

        // Old stage 1 -> 2 was (250+791)/2.25 = +463ms; new is (250+791)/1.80 = +578ms.
        tick(&mut rig, started + 500);
        assert_eq!(
            rig.host.kernel.core.action_snap().last_stage_stage,
            1,
            "stage 2 must wait for server speed 1.80"
        );
        tick(&mut rig, started + 590);
        assert_eq!(
            rig.host.kernel.core.action_snap().last_stage_stage,
            2,
            "stage 2 must transition at server speed 1.80"
        );

        // Auto-block waits for rearStartTime 1375 / 1.80 + 10 = +774ms (not +621ms).
        let server_block = started + (1375.0f64 / 1.80 + 10.).ceil() as u64;
        tick(&mut rig, server_block - 1);
        assert_eq!(current(&rig), Some(280101));
        assert!(!outgoing(&mut rig).iter().any(|p| p.0 == 20200));
        tick(&mut rig, server_block + 60);
        assert_eq!(current(&rig), None);
        assert_eq!(next_cast(&mut rig), BLOCKED);
        graph.close(&mut rig.dispatch).unwrap();
    }

    // 2. Fixed-speed movingSkill (Adrenaline Rush 170200): S_ACTION_STAGE.speed is 1.0
    //    while speed.real is aspd (2.0). Server speed=1.0 must NOT corrupt speed_real
    //    or stretch its 700/2.0 = 350ms animation out to 700ms!
    {
        let Some((mut rig, graph)) = lancer_with_speed(100, false) else { return; };
        start(&mut rig, 170200);
        tick(&mut rig, 25);
        assert_eq!(current(&rig), Some(170200));
        let snap = rig.host.kernel.core.action_snap();
        assert!((snap.speed_real - 2.0).abs() < 0.01);
        let started = (snap.last_stage_time - 1700000001000.) as u64;

        tick(&mut rig, started + 100);
        confirmed_on_time(&rig);
        stage_with_speed(&mut rig, 170200, 98, 1.0);
        assert!(
            (rig.host.kernel.core.action_snap().speed_real - 2.0).abs() < 0.01,
            "movingSkill fixedSpeed wire speed 1.0 must not overwrite speed_real 2.0"
        );
        tick(&mut rig, started + 340);
        assert_eq!(current(&rig), Some(170200));
        tick(&mut rig, started + 360);
        assert_eq!(
            current(&rig),
            None,
            "Adrenaline Rush must finish at aspd 2.0 (350ms), not 1.0 (700ms)"
        );
        graph.close(&mut rig.dispatch).unwrap();
    }

    // 3. Entry skill (Shield Bash 50101 -> Onslaught 30230): slower server speed delays
    //    lancer_entry::finish() so Onslaught does not fire before Shield Bash's chain window opens.
    {
        let Some((mut rig, graph)) = lancer_with_speed(100, false) else { return; };
        start(&mut rig, 30200);
        tick(&mut rig, 25);
        assert_eq!(current(&rig), Some(50101));
        let snap = rig.host.kernel.core.action_snap();
        let started = (snap.last_stage_time - 1700000001000.) as u64;
        outgoing(&mut rig);

        // Local speed 2.0 -> ready at 454/2.0 = +227ms.
        // Server speed 1.4 -> ready at 454/1.4 = +325ms.
        tick(&mut rig, started + 80);
        confirmed_on_time(&rig);
        stage_with_speed(&mut rig, 50101, 99, 1.4);

        tick(&mut rig, started + 260);
        assert_eq!(
            current(&rig),
            Some(50101),
            "lancer_entry fired Onslaught early before Shield Bash server chain window"
        );
        tick(&mut rig, started + 380);
        assert_eq!(
            current(&rig),
            Some(30230),
            "lancer_entry must still chain Onslaught once Shield Bash server window opens"
        );
        graph.close(&mut rig.dispatch).unwrap();
    }
}

mod queue;
mod resend;
mod server;
