//! Brawler prediction regressions against the real Brawler skill table:
//! Flying Kick cooldown/redirect double-cast, missing abnormality 690135 on
//! Growing Fury, and external S_ABNORMALITY_REFRESH -> END+BEGIN rewrites.
use super::lifecycle::take;
use super::*;
use serde_json::Value;
use std::collections::BTreeMap;
use toolbox_core::{FieldValue, HookFilter, HookOptions};

fn brawler_rig() -> Option<(Rig, Arc<Graph>)> {
    let policies = Arc::new(ClassPolicies::default());
    let mut r = Rig::with_policies(10, Some(policies.contracts(false)))?;
    *r.records.lock().unwrap() = json!({
        "abnormality": {
            "10153006": {"id": 10153006, "time": 3100, "bySkillCategory": [], "AbnormalityEffect": []},
            "10153041": {"id": 10153041, "time": 15000, "bySkillCategory": [], "AbnormalityEffect": []},
            "10153042": {"id": 10153042, "time": 15000, "bySkillCategory": [], "AbnormalityEffect": []},
            "10153561": {"id": 10153561, "time": 15000, "bySkillCategory": [], "AbnormalityEffect": []},
            "10153562": {"id": 10153562, "time": 15000, "bySkillCategory": [], "AbnormalityEffect": []},
            "31100": {"id": 31100, "time": 20000, "bySkillCategory": [], "AbnormalityEffect": []},
            "10153194": {"id": 10153194, "time": 6000, "bySkillCategory": [], "AbnormalityEffect": []},
            "10153195": {"id": 10153195, "time": 6000, "bySkillCategory": [], "AbnormalityEffect": []},
            "10153210": {"id": 10153210, "time": 6000, "bySkillCategory": [], "AbnormalityEffect": []},
            "10153211": {
                "id": 10153211,
                "time": 6000,
                "bySkillCategory": [],
                "AbnormalityEffect": [{"type": 24, "method": 3, "value": 1.08}]
            }
        }
    });
    let g = graph(&mut r, policies);
    r.native_ping.set_values(128., 10.);
    let root = crate::test_env::reference_path("mods/ping-remover-legacy")?;
    let mut table = crate::prediction::skills::table::parse(
        &std::fs::read(root.join("skills/female/human/Brawler.json")).unwrap(),
    )
    .unwrap();
    for data in table.as_object_mut().unwrap().values_mut() {
        data["noNeedWeapon"] = json!(true);
    }
    let config: Value =
        serde_json::from_slice(&std::fs::read(root.join("skills.json")).unwrap()).unwrap();
    r.host
        .kernel
        .tables
        .replace(table, config["brawler"].clone())
        .unwrap();
    r.host
        .runtime
        .clone()
        .emit(&mut r.dispatch, "prediction.skills.loaded", &Value::Null);
    r.packet(
        "S_SKILL_LIST",
        json!({"skills": [
            {"id": 180141, "active": true},
            {"id": 180143, "active": true},
            {"id": 220100, "active": true},
            {"id": 220130, "active": true},
            {"id": 240100, "active": true},
            {"id": 240102, "active": true},
            {"id": 240130, "active": true},
            {"id": 260100, "active": true},
            {"id": 260105, "active": true},
            {"id": 260106, "active": true}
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
        json!({"hp": 100000, "maxHp": 100000, "mp": 5000, "maxMp": 5000, "stamina": 3000, "attackSpeed": 95, "attackSpeedBonus": 82}),
        false,
    );
    r.dispatch.emitted_packets.clear();
    Some((r, g))
}

fn tick(r: &mut Rig, until: u64) {
    let from = r.host.now() - 1700000001000;
    for t in (from + 1)..=until {
        r.advance(t);
    }
}

fn cast(r: &mut Rig, skill: u32) {
    r.packet(
        "C_START_SKILL",
        json!({
            "skill": skill,
            "loc": {"x": 100., "y": 100., "z": 0.},
            "dest": {"x": 0., "y": 0., "z": 0.},
            "w": 0.,
            "moving": false,
            "continue": false
        }),
        false,
    );
}

#[test]
fn flying_kick_keeps_predicted_cooldown_after_decrease_and_never_double_casts_under_rhythmic_blows() {
    let Some((mut r, g)) = brawler_rig() else { return };

    // 1. Activate Rhythmic Blows finisher buff (10153195, 6s).
    r.packet(
        "S_ABNORMALITY_BEGIN",
        json!({"target": 111, "source": 111, "id": 10153195, "duration": 6000, "stacks": 1}),
        false,
    );
    // Idle 220100 must redirect to 220130 via 10153195 (delay = jitter + 2 = 12ms on fresh idle).
    r.dispatch.emitted_packets.clear();
    cast(&mut r, 220100);
    tick(&mut r, 15);
    let initial = take(&mut r);
    assert!(
        initial
            .iter()
            .any(|(n, e)| n == "S_ACTION_STAGE" && id(&e["skill"]) == 220130),
        "10153195 must still redirect idle 220100 -> 220130: {initial:?}"
    );
    // Server confirms 220130 stage (started locally at t=12ms).
    tick(&mut r, 140);
    r.packet(
        "S_ACTION_STAGE",
        json!({"gameId": 111, "id": 100, "skill": 220130, "stage": 0, "speed": 1.77, "projectileSpeed": 1.77, "effectScale": 1., "loc": {"x": 100., "y": 100., "z": 0.}, "w": 0.}),
        false,
    );
    // Even if a second 220100 press arrives during 220130's cancel window
    // (age = 176ms at t=188ms > 300/1.77 = 169.5ms, < 500ms) while 10153195 is active,
    // PR must NOT emit code 666 / cancel 220130 / start unchained 220100.
    tick(&mut r, 188);
    r.dispatch.emitted_packets.clear();
    cast(&mut r, 220100);
    tick(&mut r, 210);
    let repress = take(&mut r);
    assert!(
        !repress
            .iter()
            .any(|(n, e)| n == "S_ACTION_STAGE" && id(&e["skill"]) == 220100),
        "220100 must not double-cast during running 220130 under 10153195: {repress:?}"
    );
    assert!(
        !repress
            .iter()
            .any(|(n, e)| n == "S_ACTION_END" && id(&e["skill"]) == 220130),
        "220130 must not be cancelled locally on second 220100 press: {repress:?}"
    );
    assert!(
        repress
            .iter()
            .any(|(n, e)| n == "S_CANNOT_START_SKILL" && id(&e["skill"]) == 220100),
        "Second 220100 press during 220130 should be rejected: {repress:?}"
    );

    // Server sends real cooldown (5677ms) so PR learns 220130's cooldown.
    tick(&mut r, 244);
    r.packet(
        "S_START_COOLTIME_SKILL",
        json!({"skill": 220130, "cooldown": 5677}),
        false,
    );
    tick(&mut r, 900);
    r.packet(
        "S_ACTION_END",
        json!({"gameId": 111, "id": 100, "skill": 220130, "type": 0, "loc": {"x": 100., "y": 100., "z": 0.}, "w": 0.}),
        false,
    );

    // 2. Pre-cast S_DECREASE_COOLTIME_SKILL (77ms before cast, < 128ms ping)
    //    must NOT suppress 220130's predicted S_START_COOLTIME_SKILL!
    tick(&mut r, 2000);
    r.packet(
        "S_DECREASE_COOLTIME_SKILL",
        json!({"skill": 220130, "cooldown": 0}),
        false,
    );
    tick(&mut r, 2077);
    r.dispatch.emitted_packets.clear();
    cast(&mut r, 220100);
    // Advance past 200 / 1.77 ≈ 113ms cooldown delay (still before server +232ms).
    tick(&mut r, 2195);
    let after_delay = take(&mut r);
    assert!(
        after_delay
            .iter()
            .any(|(n, e)| n == "S_START_COOLTIME_SKILL" && id(&e["skill"]) == 220130),
        "Pre-cast S_DECREASE_COOLTIME_SKILL must not suppress predicted 220130 cooldown: {after_delay:?}"
    );
    assert!(r.host.kernel.core.is_on_cooldown(220130, None).unwrap());

    // 3. Real post-cast S_START_COOLTIME_SKILL arriving before cooldown delay
    //    (e.g. 260106 delay 834/1.77 ≈ 471ms, server answers at +150ms) still
    //    suppresses the fake cooldown timer cleanly.
    tick(&mut r, 3500);
    r.packet(
        "S_ABNORMALITY_BEGIN",
        json!({"target": 111, "source": 111, "id": 10153194, "duration": 6000, "stacks": 1}),
        false,
    );
    r.dispatch.emitted_packets.clear();
    cast(&mut r, 260100);
    let rb = take(&mut r);
    assert!(
        rb.iter()
            .any(|(n, e)| n == "S_ACTION_STAGE" && id(&e["skill"]) == 260106),
        "10153194 should cast 260106: {rb:?}"
    );
    tick(&mut r, 3650);
    r.packet(
        "S_START_COOLTIME_SKILL",
        json!({"skill": 260106, "cooldown": 113550}),
        false,
    );
    r.dispatch.emitted_packets.clear();
    tick(&mut r, 4200);
    let post_260106 = take(&mut r);
    assert!(
        !post_260106
            .iter()
            .any(|(n, e)| n == "S_START_COOLTIME_SKILL" && id(&e["skill"]) == 260106),
        "Real post-cast S_START_COOLTIME_SKILL must still suppress fake cooldown: {post_260106:?}"
    );

    assert!(r.native_runtime.errors().is_empty(), "{:?}", r.native_runtime.errors());
    g.close(&mut r.dispatch).unwrap();
}

#[test]
fn growing_fury_missing_abnormality_690135_does_not_error_or_send_stray_end() {
    let Some((mut r, g)) = brawler_rig() else { return };

    // Real Brawler.json 180143 applies 10153006 (delay 0), 690135 (delay 791, absent from
    // records), and 10153561 (delay 791, present).
    cast(&mut r, 180143);
    tick(&mut r, 1600);
    let out = take(&mut r);

    assert!(
        out.iter()
            .any(|(n, e)| n == "S_ACTION_STAGE" && id(&e["skill"]) == 180143),
        "180143 should animate locally"
    );
    assert!(
        out.iter()
            .any(|(n, e)| n == "S_ABNORMALITY_BEGIN" && id(&e["id"]) == 10153006),
        "Known delay=0 abnormality 10153006 should still be predicted: {out:?}"
    );
    assert!(
        out.iter()
            .any(|(n, e)| n == "S_ABNORMALITY_BEGIN" && id(&e["id"]) == 10153561),
        "Known delayed abnormality 10153561 should still be predicted: {out:?}"
    );
    assert!(
        !out.iter()
            .any(|(n, e)| n.starts_with("S_ABNORMALITY_") && id(&e["id"]) == 690135),
        "Missing abnormality 690135 must not emit S_ABNORMALITY_BEGIN or stray S_ABNORMALITY_END: {out:?}"
    );
    assert!(
        r.native_runtime.errors().is_empty(),
        "Missing abnormality 690135 must not record timer callback errors: {:?}",
        r.native_runtime.errors()
    );
    g.close(&mut r.dispatch).unwrap();
}

#[test]
fn external_refresh_end_begin_rewrite_does_not_corrupt_attack_speed() {
    let Some((mut r, g)) = brawler_rig() else { return };

    // Install a hook mirroring mods/no-more-delayed-buffs (order 99999999,
    // rewriting any S_ABNORMALITY_REFRESH with stacks >= 2 into fake END+BEGIN).
    let ext_owner = r.host.owner.clone();
    r.host
        .runtime
        .clone()
        .hook_lazy_readonly(
            &ext_owner,
            &mut r.dispatch,
            "S_ABNORMALITY_REFRESH",
            2,
            HookOptions {
                order: 99999999.0,
                filter: HookFilter {
                    fake: None,
                    ..Default::default()
                },
                once: false,
            },
            move |dispatch, view, _, _| {
                let Ok(event) = view.parsed(dispatch) else {
                    return None;
                };
                let stacks = event
                    .get("stacks")
                    .and_then(FieldValue::as_u64)
                    .unwrap_or(0);
                if stacks < 2 {
                    return None;
                }
                let target = event.get("target").unwrap().clone();
                let id = event.get("id").unwrap().clone();
                let duration = event.get("duration").unwrap().clone();
                let stacks_val = event.get("stacks").unwrap().clone();
                let _ = dispatch.write_message(
                    false,
                    "S_ABNORMALITY_END",
                    Some(1),
                    &BTreeMap::from([("target".into(), target.clone()), ("id".into(), id.clone())]),
                );
                let _ = dispatch.write_message(
                    false,
                    "S_ABNORMALITY_BEGIN",
                    Some(4),
                    &BTreeMap::from([
                        ("target".into(), target.clone()),
                        ("source".into(), target),
                        ("id".into(), id),
                        ("duration".into(), duration),
                        ("stacks".into(), stacks_val),
                    ]),
                );
                Some(false)
            },
        )
        .unwrap();

    let bonus = |r: &Rig| {
        r.host.kernel.library.player_shared()["attackSpeedBonus"]
            .as_f64()
            .unwrap()
    };

    // Start at 3 stacks of 10153211, attackSpeedBonus = 97.
    r.packet(
        "S_ABNORMALITY_BEGIN",
        json!({"target": 111, "source": 111, "id": 10153211, "duration": 6000, "stacks": 3}),
        false,
    );
    r.packet(
        "S_PLAYER_STAT_UPDATE",
        json!({"hp": 100000, "maxHp": 100000, "mp": 5000, "maxMp": 5000, "stamina": 3000, "attackSpeed": 95, "attackSpeedBonus": 97}),
        false,
    );
    assert_eq!(bonus(&r), 97.);

    // Cast 260105 locally: PR emits fake S_ABNORMALITY_REFRESH (stacks: 3), which
    // no-more-delayed-buffs turns into fake END + fake BEGIN.
    r.dispatch.emitted_packets.clear();
    cast(&mut r, 260105);
    tick(&mut r, 15);
    let cast_out = take(&mut r);
    assert!(
        cast_out
            .iter()
            .any(|(n, e)| n == "S_ACTION_STAGE" && id(&e["skill"]) == 260105),
        "260105 should animate locally: {cast_out:?}"
    );
    assert!(
        !cast_out.iter().any(|(n, _)| n == "S_PLAYER_STAT_UPDATE"),
        "External END+BEGIN rewrite on fake refresh must not emit S_PLAYER_STAT_UPDATE: {cast_out:?}"
    );
    assert_eq!(bonus(&r), 97.);

    // Server confirms stack 4 refresh + attackSpeedBonus = 105 (+8).
    tick(&mut r, 149);
    r.packet(
        "S_ABNORMALITY_REFRESH",
        json!({"target": 111, "source": 111, "id": 10153211, "duration": 6000, "stacks": 4}),
        false,
    );
    r.packet(
        "S_PLAYER_STAT_UPDATE",
        json!({"hp": 100000, "maxHp": 100000, "mp": 5000, "maxMp": 5000, "stamina": 3000, "attackSpeed": 95, "attackSpeedBonus": 105}),
        false,
    );
    assert_eq!(
        bonus(&r),
        105.,
        "Server attackSpeedBonus=105 must not be stolen back down to 97 by external END+BEGIN"
    );

    // Advance across the old 228ms rollback window: bonus must remain 105 with zero spikes.
    for t in [200, 350, 377, 378, 380, 450, 600] {
        tick(&mut r, t);
        assert_eq!(
            bonus(&r),
            105.,
            "attackSpeedBonus must stay 105 with no rollback spike at t={t}ms"
        );
    }

    // Genuine PR-predicted early expiry (at 149 + 6000 - 128 - 10 = 6011ms) still drops
    // the predicted ASpd bonus cleanly.
    tick(&mut r, 6012);
    assert!(
        bonus(&r) < 105.,
        "Genuine PR-predicted 10153211 expiry must still adjust attackSpeedBonus, got {}",
        bonus(&r)
    );

    assert!(r.native_runtime.errors().is_empty(), "{:?}", r.native_runtime.errors());
    g.close(&mut r.dispatch).unwrap();
}
