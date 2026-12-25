//! Sorcerer Arcane Pulse full-charge guard tests against the real Sorcerer
//! skill table: early release queueing, zero-RTT stage-2 local replay,
//! duplicate blocking, rejected vs accepted cancels, suppressed late server
//! S_ACTION_END filtering, local-action recovery, cleanup triggers, toggle off,
//! Mana Siphon exclusion, and Apex 330140 support.
use super::lifecycle::take;
use super::*;
use serde_json::Value;

fn sorcerer_rig() -> Option<(Rig, Arc<Graph>)> {
    let policies = Arc::new(ClassPolicies::default());
    let mut r = Rig::with_policies(4, Some(policies.contracts(false)))?;
    *r.records.lock().unwrap() = json!({
        "abnormality": {
            "25140": {"id": 25140, "time": 10000, "bySkillCategory": [], "AbnormalityEffect": []},
            "501650": {"id": 501650, "time": 15000, "bySkillCategory": [], "AbnormalityEffect": []},
            "10153093": {"id": 10153093, "time": 5000, "bySkillCategory": [], "AbnormalityEffect": []}
        }
    });
    let g = graph(&mut r, policies);
    r.native_ping.set_values(140., 10.);
    r.host
        .kernel
        .settings
        .mutate(|s| s["delay"] = json!(0));
    let root = crate::test_env::reference_path("mods/ping-remover-legacy")?;
    let mut table = crate::prediction::skills::table::parse(
        &std::fs::read(root.join("skills/female/elin/Sorcerer.json")).unwrap(),
    )
    .unwrap();
    for data in table.as_object_mut().unwrap().values_mut() {
        data["noNeedWeapon"] = json!(true);
        data["fixedSpeed"] = json!(true);
    }
    let config: Value =
        serde_json::from_slice(&std::fs::read(root.join("skills.json")).unwrap()).unwrap();
    r.host
        .kernel
        .tables
        .replace(table, config["sorcerer"].clone())
        .unwrap();
    r.host
        .runtime
        .clone()
        .emit(&mut r.dispatch, "prediction.skills.loaded", &Value::Null);
    r.packet(
        "S_SKILL_LIST",
        json!({"skills": [
            {"id": 11200, "active": true},
            {"id": 41200, "active": true},
            {"id": 41210, "active": true},
            {"id": 41211, "active": true},
            {"id": 41212, "active": true},
            {"id": 41213, "active": true},
            {"id": 190100, "active": true},
            {"id": 190110, "active": true},
            {"id": 190111, "active": true},
            {"id": 190112, "active": true},
            {"id": 260100, "active": true},
            {"id": 330140, "active": true},
            {"id": 330150, "active": true},
            {"id": 330151, "active": true},
            {"id": 330152, "active": true}
        ]}),
        false,
    );
    r.packet(
        "S_USER_STATUS",
        json!({"gameId": 111, "status": 1}),
        false,
    );
    r.packet(
        "S_PLAYER_STAT_UPDATE",
        json!({"hp": 100000, "maxHp": 100000, "mp": 5000, "maxMp": 5000, "stamina": 3000, "attackSpeed": 100, "attackSpeedBonus": 0}),
        false,
    );
    r.packet(
        "C_PLAYER_LOCATION",
        json!({"loc": {"x": 100., "y": 100., "z": 0.}, "w": 0., "type": 0}),
        false,
    );
    r.dispatch.emitted_packets.clear();
    Some((r, g))
}

fn now_rel(r: &Rig) -> u64 {
    r.host.now() - 1700000001000
}

fn tick(r: &mut Rig, until: u64) {
    let from = now_rel(r);
    for t in (from + 1)..=until {
        r.advance(t);
    }
}

fn press_skill(r: &mut Rig, skill: u32, press: bool) -> Option<Vec<u8>> {
    r.packet(
        "C_PRESS_SKILL",
        json!({
            "skill": skill,
            "press": press,
            "loc": {"x": 100., "y": 100., "z": 0.},
            "w": 0.
        }),
        false,
    )
}

fn start_skill(r: &mut Rig, skill: u32, cont: bool) -> Option<Vec<u8>> {
    r.packet(
        "C_START_SKILL",
        json!({
            "skill": skill,
            "loc": {"x": 100., "y": 100., "z": 0.},
            "dest": {"x": 0., "y": 0., "z": 0.},
            "w": 0.,
            "moving": false,
            "continue": cont
        }),
        false,
    )
}

#[test]
fn arcane_pulse_early_release_queues_locally_replays_at_final_stage_without_server_rtt() {
    let Some((mut r, g)) = sorcerer_rig() else { return };

    // First idle cast has initial delay = jitter(10) + skill_delay(30) + 2 = 42ms.
    tick(&mut r, 100);
    r.dispatch.emitted_packets.clear();
    assert!(press_skill(&mut r, 41200, true).is_none());
    tick(&mut r, 145);
    let start_out = take(&mut r);

    // Bullet 1: initial key press starts real stage-0 charge (never immediately converts into release skill).
    assert!(
        start_out
            .iter()
            .any(|(n, e)| n == "C_PRESS_SKILL" && id(&e["skill"]) == 41200 && e["press"] == true),
        "Initial press must send real C_PRESS_SKILL(41200, press=true): {start_out:?}"
    );
    assert!(
        start_out.iter().any(|(n, e)| n == "S_ACTION_STAGE"
            && id(&e["skill"]) == 41200
            && id(&e["stage"]) == 0),
        "Initial press must emit local stage-0 Arcane Pulse charge: {start_out:?}"
    );
    assert!(
        !start_out.iter().any(|(n, _)| n == "S_GRANT_SKILL"),
        "Initial press must not immediately convert into release skill: {start_out:?}"
    );

    // Bullet 2 & 4: early release during stage 0 and duplicate presses while charging are blocked.
    tick(&mut r, 180);
    assert!(press_skill(&mut r, 41200, false).is_none());
    tick(&mut r, 240);
    assert!(press_skill(&mut r, 41200, true).is_none());
    tick(&mut r, 920); // Now in stage 1 (727ms after t=142 -> t=869ms).
    assert_eq!(r.host.kernel.core.action_snap().last_stage_stage, 1);
    assert!(press_skill(&mut r, 41200, true).is_none());
    assert!(press_skill(&mut r, 41200, false).is_none());

    let mid_out = take(&mut r);
    assert!(
        !mid_out
            .iter()
            .any(|(n, e)| n == "C_PRESS_SKILL" && e["press"] == false),
        "Premature release must not be sent before final charge stage: {mid_out:?}"
    );
    assert!(
        !mid_out
            .iter()
            .any(|(n, e)| n == "C_PRESS_SKILL" && e["press"] == true),
        "Duplicate key press must be blocked while charging: {mid_out:?}"
    );
    assert!(
        !mid_out.iter().any(|(n, _)| n == "S_GRANT_SKILL"),
        "No premature S_GRANT_SKILL may fire during stages 0..1: {mid_out:?}"
    );

    // Player moves & aims while charging (real client emits C_NOTIFY_LOCATION_IN_ACTION
    // during movingCharge, which updates both loc and w in PR's PositionState).
    r.packet(
        "C_NOTIFY_LOCATION_IN_ACTION",
        json!({"skill": 41200, "stage": 1, "loc": {"x": 250., "y": 360., "z": 5.}, "w": 1.25}),
        false,
    );

    // Stage 2 starts at t = 142 + 727 + 727 = 1596ms; PR boundary cushion (22ms at jitter=10)
    // fires at t = 1618ms with ZERO server packets (proving zero 140ms RTT dependency!).
    tick(&mut r, 1625);
    let release_out = take(&mut r);
    assert!(
        release_out.iter().any(|(n, e)| n == "S_ACTION_STAGE"
            && id(&e["skill"]) == 41200
            && id(&e["stage"]) == 2),
        "Local action must reach stage 2 before release: {release_out:?}"
    );
    let rel_pkt = release_out
        .iter()
        .find(|(n, e)| n == "C_PRESS_SKILL" && id(&e["skill"]) == 41200 && e["press"] == false)
        .expect("Queued release must replay C_PRESS_SKILL(press=false) at stage 2");
    assert!(
        (rel_pkt.1["loc"]["x"].as_f64().unwrap() - 250.).abs() < 2.0
            && (rel_pkt.1["loc"]["y"].as_f64().unwrap() - 360.).abs() < 2.0,
        "Replayed release should use latest player loc (allowing anti-desync -1.5 tolerance): {}",
        rel_pkt.1
    );
    assert!(
        (rel_pkt.1["w"].as_f64().unwrap() - 1.25).abs() < 0.01,
        "Replayed release should use latest facing angle: {}",
        rel_pkt.1
    );
    assert!(
        release_out
            .iter()
            .any(|(n, e)| n == "S_GRANT_SKILL" && id(&e["skill"]) == 41212),
        "Zero-RTT local S_GRANT_SKILL(41212) must fire immediately after stage 2: {release_out:?}"
    );

    // Duplicate release while already releasing is blocked.
    assert!(press_skill(&mut r, 41200, false).is_none());
    let dup_rel = take(&mut r);
    assert!(
        !dup_rel.iter().any(|(n, _)| n == "C_PRESS_SKILL" || n == "S_GRANT_SKILL"),
        "Duplicate release while releasing must be blocked: {dup_rel:?}"
    );

    // Client responds to local S_GRANT_SKILL(41212) -> immediately predicts 41212 locally.
    assert!(start_skill(&mut r, 41212, true).is_none());
    tick(&mut r, 1660);
    let attack_out = take(&mut r);
    assert!(
        attack_out
            .iter()
            .any(|(n, e)| n == "S_ACTION_STAGE" && id(&e["skill"]) == 41212),
        "Client continuation must immediately animate 41212 locally: {attack_out:?}"
    );
    assert!(r.native_runtime.errors().is_empty(), "{:?}", r.native_runtime.errors());
    g.close(&mut r.dispatch).unwrap();
}

#[test]
fn arcane_pulse_early_release_during_pending_delay_still_replays_at_final_stage() {
    let Some((mut r, g)) = sorcerer_rig() else { return };

    // Cast Fireball, let it start cleanly, then end it so last_end_time is fresh.
    tick(&mut r, 100);
    start_skill(&mut r, 11200, false);
    tick(&mut r, 125);
    assert_eq!(r.host.kernel.core.action_snap().last_stage_skill, 11200);
    r.host
        .end(&mut r.dispatch, 11200, 0, None, false)
        .unwrap();
    let end_at = now_rel(&r);
    tick(&mut r, end_at + 2);
    r.dispatch.emitted_packets.clear();

    // Press down -> queued in Pending (delay ≈ jitter 10 + skill_delay 30 + 2 - 2 = 40ms).
    assert!(press_skill(&mut r, 41200, true).is_none());
    assert!(!r.host.kernel.core.action_snap().in_action);

    // Release 10ms later while STILL Pending (before stage 0 starts!).
    tick(&mut r, end_at + 12);
    assert!(press_skill(&mut r, 41200, false).is_none());
    let while_pending = take(&mut r);
    assert!(
        !while_pending
            .iter()
            .any(|(n, _)| n == "C_PRESS_SKILL" || n == "S_GRANT_SKILL"),
        "Release during Pending phase must be blocked and queued: {while_pending:?}"
    );

    // Wait for delay to finish -> stage 0 starts cleanly.
    tick(&mut r, end_at + 60);
    assert_eq!(r.host.kernel.core.action_snap().last_stage_skill, 41200);
    assert_eq!(r.host.kernel.core.action_snap().last_stage_stage, 0);
    let stage0 = take(&mut r);
    assert!(
        !stage0.iter().any(|(n, _)| n == "S_GRANT_SKILL"),
        "Queued release from Pending must not fire at stage 0: {stage0:?}"
    );

    // Advance past stage 2 + boundary cushion -> queued release fires S_GRANT_SKILL(41212)!
    tick(&mut r, end_at + 1600);
    let stage2 = take(&mut r);
    assert!(
        stage2
            .iter()
            .any(|(n, e)| n == "S_GRANT_SKILL" && id(&e["skill"]) == 41212),
        "Queued release captured during Pending must fire at stage 2: {stage2:?}"
    );
    assert!(r.native_runtime.errors().is_empty(), "{:?}", r.native_runtime.errors());
    g.close(&mut r.dispatch).unwrap();
}

#[test]
fn arcane_pulse_rejected_cancel_keeps_guard_while_real_cancel_clears_it() {
    let Some((mut r, g)) = sorcerer_rig() else { return };

    // 1. Rejected C_CANCEL_SKILL (type=2 is rejected for 41200 because front=0) must NOT clear guard.
    tick(&mut r, 100);
    press_skill(&mut r, 41200, true);
    tick(&mut r, 150);
    assert!(r.host.kernel.core.action_snap().in_action);
    press_skill(&mut r, 41200, false); // queued early
    r.dispatch.emitted_packets.clear();

    // Rejected cancel request returns Some (forwarded) without ending local action.
    assert!(
        r.packet("C_CANCEL_SKILL", json!({"skill": 41200, "type": 2}), false)
            .is_some(),
        "C_CANCEL_SKILL(type=2) should be rejected by PR cancel_with_type"
    );
    assert!(r.host.kernel.core.action_snap().in_action);

    tick(&mut r, 1650);
    let after_rejected = take(&mut r);
    assert!(
        after_rejected
            .iter()
            .any(|(n, e)| n == "S_GRANT_SKILL" && id(&e["skill"]) == 41212),
        "Rejected cancel must not break queued Arcane Pulse stage-2 release: {after_rejected:?}"
    );

    // Finish the first cast so we start clean.
    r.host.end(&mut r.dispatch, 41200, 2, None, false).unwrap();
    tick(&mut r, 2000);
    r.dispatch.emitted_packets.clear();

    // 2. Real cancellation via Teleport Jaunt (260100) clears guard and drops queued release.
    press_skill(&mut r, 41200, true);
    tick(&mut r, 2060);
    assert_eq!(r.host.kernel.core.action_snap().last_stage_skill, 41200);
    press_skill(&mut r, 41200, false); // queued early
    tick(&mut r, 2120);
    r.dispatch.emitted_packets.clear();
    start_skill(&mut r, 260100, false); // Teleport Jaunt cancels 41200 locally
    tick(&mut r, 3800);
    let after_jaunt = take(&mut r);
    assert!(
        !after_jaunt
            .iter()
            .any(|(n, e)| n == "C_PRESS_SKILL" && id(&e["skill"]) == 41200 && e["press"] == false),
        "Cancelled Arcane Pulse must never replay stale queued release: {after_jaunt:?}"
    );
    assert!(
        !after_jaunt
            .iter()
            .any(|(n, e)| n == "S_GRANT_SKILL" && id(&e["skill"]) == 41212),
        "Cancelled Arcane Pulse must never emit stale S_GRANT_SKILL(41212): {after_jaunt:?}"
    );
    assert!(r.native_runtime.errors().is_empty(), "{:?}", r.native_runtime.errors());
    g.close(&mut r.dispatch).unwrap();
}

#[test]
fn arcane_pulse_ignores_suppressed_late_server_action_end() {
    let Some((mut r, g)) = sorcerer_rig() else { return };

    tick(&mut r, 100);
    press_skill(&mut r, 41200, true);
    tick(&mut r, 150);
    assert_eq!(r.host.kernel.core.action_snap().last_stage_skill, 41200);
    press_skill(&mut r, 41200, false); // queued early
    r.dispatch.emitted_packets.clear();

    // Late server S_ACTION_END for both a prior Fireball (11200) and a prior Arcane Pulse (41200)
    // arrive while charging; PR suppresses both at order -5. Guard must survive both!
    tick(&mut r, 220);
    assert!(
        r.packet(
            "S_ACTION_END",
            json!({"gameId": 111, "templateId": 10105, "id": 500, "skill": 11200, "type": 0, "loc": {"x": 100., "y": 100., "z": 0.}, "w": 0.}),
            false,
        )
        .is_none(),
        "PR must suppress late server S_ACTION_END(11200)"
    );
    assert!(
        r.packet(
            "S_ACTION_END",
            json!({"gameId": 111, "templateId": 10105, "id": 501, "skill": 41200, "type": 0, "loc": {"x": 100., "y": 100., "z": 0.}, "w": 0.}),
            false,
        )
        .is_none(),
        "PR must suppress late server S_ACTION_END(41200)"
    );

    tick(&mut r, 1650);
    let out = take(&mut r);
    assert!(
        out.iter()
            .any(|(n, e)| n == "S_GRANT_SKILL" && id(&e["skill"]) == 41212),
        "Suppressed late server S_ACTION_END must not erase Arcane Pulse charge state: {out:?}"
    );
    assert!(r.native_runtime.errors().is_empty(), "{:?}", r.native_runtime.errors());
    g.close(&mut r.dispatch).unwrap();
}

#[test]
fn arcane_pulse_recovers_guard_from_local_action_when_internal_state_lost() {
    let Some((mut r, g)) = sorcerer_rig() else { return };

    tick(&mut r, 100);
    press_skill(&mut r, 41200, true);
    tick(&mut r, 150);
    assert_eq!(r.host.kernel.core.action_snap().last_stage_skill, 41200);
    assert_eq!(r.host.kernel.core.action_snap().last_stage_stage, 0);

    // Simulate loss of internal guard state while local client is still visibly charging 41200.
    g.emulator.clear_sorc_arcane_pulse();
    r.dispatch.emitted_packets.clear();

    // Duplicate press and premature release recover from action_snap() and stay blocked/queued.
    tick(&mut r, 170);
    assert!(press_skill(&mut r, 41200, true).is_none());
    assert!(press_skill(&mut r, 41200, false).is_none());
    let mid = take(&mut r);
    assert!(
        !mid.iter()
            .any(|(n, _)| n == "C_PRESS_SKILL" || n == "S_GRANT_SKILL"),
        "Recovered guard must block duplicate press and premature release: {mid:?}"
    );

    tick(&mut r, 1650);
    let out = take(&mut r);
    assert!(
        out.iter()
            .any(|(n, e)| n == "S_GRANT_SKILL" && id(&e["skill"]) == 41212),
        "Recovered guard must continue release at final charge stage: {out:?}"
    );
    assert!(r.native_runtime.errors().is_empty(), "{:?}", r.native_runtime.errors());
    g.close(&mut r.dispatch).unwrap();
}

#[test]
fn arcane_pulse_clears_on_death_zone_change_reaction_failed_start_and_shutdown() {
    // 1. Death clears state.
    {
        let Some((mut r, g)) = sorcerer_rig() else { return };
        tick(&mut r, 100);
        press_skill(&mut r, 41200, true);
        tick(&mut r, 150);
        press_skill(&mut r, 41200, false);
        r.dispatch.emitted_packets.clear();
        r.packet(
            "S_CREATURE_LIFE",
            json!({"gameId": 111, "alive": false, "loc": {"x": 100., "y": 100., "z": 0.}}),
            false,
        );
        tick(&mut r, 1750);
        assert!(
            !take(&mut r).iter().any(|(n, _)| n == "S_GRANT_SKILL"),
            "Death must clear queued Arcane Pulse release"
        );
        g.close(&mut r.dispatch).unwrap();
    }

    // 2. Zone change (S_LOAD_TOPO) clears state.
    {
        let Some((mut r, g)) = sorcerer_rig() else { return };
        tick(&mut r, 100);
        press_skill(&mut r, 41200, true);
        tick(&mut r, 150);
        press_skill(&mut r, 41200, false);
        r.dispatch.emitted_packets.clear();
        r.packet(
            "S_LOAD_TOPO",
            json!({"zone": 7005, "loc": {"x": 0., "y": 0., "z": 0.}, "quick": false}),
            false,
        );
        tick(&mut r, 1750);
        assert!(
            !take(&mut r).iter().any(|(n, _)| n == "S_GRANT_SKILL"),
            "Zone change must clear queued Arcane Pulse release"
        );
        g.close(&mut r.dispatch).unwrap();
    }

    // 3. Reaction clears state.
    {
        let Some((mut r, g)) = sorcerer_rig() else { return };
        tick(&mut r, 100);
        press_skill(&mut r, 41200, true);
        tick(&mut r, 150);
        press_skill(&mut r, 41200, false);
        r.dispatch.emitted_packets.clear();
        r.packet(
            "S_EACH_SKILL_RESULT",
            json!({
                "source": 222, "owner": 0, "target": 111, "templateId": 1000,
                "skill": {"id": 1101, "type": 1, "npc": true, "huntingZoneId": 1},
                "targeting": 0, "area": 0, "id": 900, "time": 0, "value": 100, "type": 1,
                "noctEffect": 0, "crit": false, "stackExplode": false,
                "superArmor": false, "superArmorId": 0, "hitCylinderId": 0, "damageType": 1,
                "reaction": {
                    "enable": true, "push": false, "air": false, "airChain": false,
                    "loc": {"x": 100., "y": 100., "z": 0.}, "w": 0.,
                    "skill": {"id": 99999, "type": 2}, "stage": 0, "id": 700,
                    "animSeq": [{"duration": 600, "xyRate": 1.0, "zRate": 1.0, "distance": 0.0}]
                }
            }),
            false,
        );
        tick(&mut r, 1750);
        assert!(
            !take(&mut r).iter().any(|(n, _)| n == "S_GRANT_SKILL"),
            "Reaction must clear queued Arcane Pulse release"
        );
        g.close(&mut r.dispatch).unwrap();
    }

    // 4. Failed start (server S_CANNOT_START_SKILL before server confirmation) clears state & stops charge.
    {
        let Some((mut r, g)) = sorcerer_rig() else { return };
        tick(&mut r, 100);
        press_skill(&mut r, 41200, true);
        tick(&mut r, 150);
        assert!(r.host.kernel.core.action_snap().in_action);
        press_skill(&mut r, 41200, false);
        r.dispatch.emitted_packets.clear();
        r.packet("S_CANNOT_START_SKILL", json!({"skill": 41200}), false);
        assert!(
            !r.host.kernel.core.action_snap().in_action,
            "Unconfirmed server S_CANNOT_START_SKILL must stop local charge"
        );
        tick(&mut r, 1750);
        assert!(
            !take(&mut r).iter().any(|(n, _)| n == "S_GRANT_SKILL"),
            "Failed start must clear queued Arcane Pulse release"
        );
        g.close(&mut r.dispatch).unwrap();
    }

    // 5. Server-confirmed charge ignores a stray S_CANNOT_START_SKILL(41200).
    {
        let Some((mut r, g)) = sorcerer_rig() else { return };
        tick(&mut r, 100);
        press_skill(&mut r, 41200, true);
        tick(&mut r, 150);
        press_skill(&mut r, 41200, false);
        // Server confirms the charge start with S_ACTION_STAGE.
        tick(&mut r, 240);
        r.packet(
            "S_ACTION_STAGE",
            json!({"gameId": 111, "templateId": 10105, "id": 777, "skill": 41200, "stage": 0, "speed": 1., "loc": {"x": 100., "y": 100., "z": 0.}, "w": 0.}),
            false,
        );
        r.dispatch.emitted_packets.clear();
        r.packet("S_CANNOT_START_SKILL", json!({"skill": 41200}), false);
        assert!(r.host.kernel.core.action_snap().in_action);
        tick(&mut r, 1650);
        assert!(
            take(&mut r)
                .iter()
                .any(|(n, e)| n == "S_GRANT_SKILL" && id(&e["skill"]) == 41212),
            "Stray S_CANNOT_START_SKILL after server confirmation must not erase guard"
        );
        g.close(&mut r.dispatch).unwrap();
    }

    // 6. Mod shutdown clears state cleanly without emitting anything later.
    {
        let Some((mut r, g)) = sorcerer_rig() else { return };
        tick(&mut r, 100);
        press_skill(&mut r, 41200, true);
        tick(&mut r, 150);
        press_skill(&mut r, 41200, false);
        r.dispatch.emitted_packets.clear();
        g.close(&mut r.dispatch).unwrap();
        r.native_runtime
            .clone()
            .unload(&r.host.owner, &mut r.dispatch);
        tick(&mut r, 1750);
        assert!(take(&mut r).is_empty());
        assert!(r.native_runtime.errors().is_empty());
    }
}

#[test]
fn arcane_pulse_toggle_off_manual_hold_mana_siphon_and_apex_330140() {
    let Some((mut r, g)) = sorcerer_rig() else { return };

    // 1. Toggle OFF: early release at stage 0 immediately grants stage-0 release (41210).
    r.host
        .kernel
        .settings
        .mutate(|s| s["sorc_arcane_pulse"] = json!(false));
    tick(&mut r, 100);
    press_skill(&mut r, 41200, true);
    tick(&mut r, 200);
    r.dispatch.emitted_packets.clear();
    press_skill(&mut r, 41200, false);
    tick(&mut r, 240);
    let off_out = take(&mut r);
    assert!(
        off_out
            .iter()
            .any(|(n, e)| n == "S_GRANT_SKILL" && id(&e["skill"]) == 41210),
        "With toggle OFF, stage-0 release must immediately grant 41210: {off_out:?}"
    );
    r.host.end(&mut r.dispatch, 41200, 2, None, false).unwrap();

    // 2. Toggle ON: manual hold past stage 2 releases immediately on manual key-up.
    r.host
        .kernel
        .settings
        .mutate(|s| s["sorc_arcane_pulse"] = json!(true));
    tick(&mut r, 500);
    press_skill(&mut r, 41200, true);
    tick(&mut r, 2100); // Well past stage 2 while still held.
    assert_eq!(r.host.kernel.core.action_snap().last_stage_stage, 2);
    assert!(
        !take(&mut r).iter().any(|(n, _)| n == "S_GRANT_SKILL"),
        "Manual hold must not auto-release before key-up"
    );
    press_skill(&mut r, 41200, false);
    tick(&mut r, 2140);
    let manual_out = take(&mut r);
    assert!(
        manual_out
            .iter()
            .any(|(n, e)| n == "S_GRANT_SKILL" && id(&e["skill"]) == 41212),
        "Manual key-up at stage 2 must release immediately with 41212: {manual_out:?}"
    );
    r.host.end(&mut r.dispatch, 41200, 2, None, false).unwrap();

    // 3. Mana Siphon (190100) is NOT affected even with toggle ON.
    tick(&mut r, 2500);
    press_skill(&mut r, 190100, true);
    tick(&mut r, 2600);
    r.dispatch.emitted_packets.clear();
    press_skill(&mut r, 190100, false);
    tick(&mut r, 2640);
    let siphon_out = take(&mut r);
    assert!(
        siphon_out
            .iter()
            .any(|(n, e)| n == "S_GRANT_SKILL" && id(&e["skill"]) == 190110),
        "Mana Siphon (190100) must not be held by Arcane Pulse guard: {siphon_out:?}"
    );
    r.host.end(&mut r.dispatch, 190100, 2, None, false).unwrap();

    // 4. Apex Arcane Pulse (330140) IS guarded and grants 330152 at stage 2.
    tick(&mut r, 3000);
    press_skill(&mut r, 330140, true);
    tick(&mut r, 3060);
    press_skill(&mut r, 330140, false);
    tick(&mut r, 3800);
    assert!(
        !take(&mut r).iter().any(|(n, _)| n == "S_GRANT_SKILL"),
        "Apex Arcane Pulse (330140) must hold early release until stage 2"
    );
    tick(&mut r, 4600);
    let apex_out = take(&mut r);
    assert!(
        apex_out
            .iter()
            .any(|(n, e)| n == "S_GRANT_SKILL" && id(&e["skill"]) == 330152),
        "Apex Arcane Pulse (330140) must replay S_GRANT_SKILL(330152) at stage 2: {apex_out:?}"
    );

    assert!(r.native_runtime.errors().is_empty(), "{:?}", r.native_runtime.errors());
    g.close(&mut r.dispatch).unwrap();
}
