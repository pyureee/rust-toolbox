//! Real PR hook graph and skill tables, deterministic clock, no live input.
use super::*;
use serde_json::Value;

fn berserker() -> Option<(Rig, Arc<Graph>)> {
    let policies = Arc::new(ClassPolicies::default());
    let mut rig = Rig::with_policies(3, Some(policies.contracts(false)))?;
    *rig.records.lock().unwrap() = json!({"abnormality":{}});
    let graph = graph(&mut rig, policies);
    let root = crate::test_env::reference_path("mods/ping-remover-legacy")?;
    let mut table = crate::prediction::skills::table::parse(
        &std::fs::read(root.join("skills/female/elin/Berserker.json")).unwrap(),
    )
    .unwrap();
    for data in table.as_object_mut().unwrap().values_mut() {
        data["noNeedWeapon"] = json!(true);
    }
    let config: Value =
        serde_json::from_slice(&std::fs::read(root.join("skills.json")).unwrap()).unwrap();
    rig.host
        .kernel
        .tables
        .replace(table, config["berserker"].clone())
        .unwrap();
    rig.host
        .runtime
        .clone()
        .emit(&mut rig.dispatch, "prediction.skills.loaded", &Value::Null);
    rig.packet("S_SKILL_LIST",json!({"skills":[{"id":250900,"active":true},{"id":41100,"active":true},{"id":41130,"active":true},{"id":24008,"active":false}]}),false);
    // Berserker's base attack speed is 90. This fixture exercises 1.0x
    // Raze and a learned 25% Flatten speed passive.
    rig.packet(
        "S_PLAYER_STAT_UPDATE",
        json!({"stamina":5000,"attackSpeed":90,"attackSpeedBonus":0}),
        false,
    );
    rig.dispatch.emitted_packets.clear();
    Some((rig, graph))
}

fn tick(rig: &mut Rig, until: u64) {
    for t in (rig.host.now() - 1700000001000 + 1)..=until {
        rig.advance(t);
    }
}
fn press(rig: &mut Rig, skill: u32, down: bool) {
    rig.packet(
        "C_PRESS_SKILL",
        json!({"skill":skill,"press":down,"loc":{"x":1,"y":2,"z":3},"w":1}),
        false,
    );
}
fn start(rig: &mut Rig, skill: u32, granted: bool) {
    rig.packet(
        "C_START_SKILL",
        json!({"skill":skill,"continue":granted,"loc":{"x":1,"y":2,"z":3},"w":1}),
        false,
    );
}
fn stage(rig: &mut Rig, skill: u32, aid: u32, stage: u32) {
    rig.packet("S_ACTION_STAGE",json!({"gameId":111,"templateId":10104,"skill":{"type":1,"id":skill},"id":aid,"stage":stage,"speed":1,"loc":{"x":1,"y":2,"z":3},"w":1}),false);
}
fn reject(rig: &mut Rig, skill: u32) {
    rig.packet("S_CANNOT_START_SKILL", json!({"skill":skill}), false);
}
fn active(rig: &Rig) -> Option<(u32, u32)> {
    let a = rig.host.kernel.core.action_snap();
    a.in_action
        .then_some((a.last_stage_skill, a.last_stage_stage))
}
fn packets(rig: &mut Rig, name: &str) -> Vec<(u32, Option<bool>)> {
    let mut result = vec![];
    let mut keep = vec![];
    for p in std::mem::take(&mut rig.dispatch.emitted_packets) {
        let (n, version) = rig
            .dispatch
            .resolve_message(u16::from_le_bytes([p.data[2], p.data[3]]))
            .unwrap();
        if n != name {
            keep.push(p);
            continue;
        }
        let def = rig
            .dispatch
            .get_compiled_definition(&n, Some(version))
            .unwrap()
            .1;
        let data = crate::game_model::value(&toolbox_core::FieldValue::Object(
            def.parse(&p.data).unwrap(),
        ));
        result.push((id(&data["skill"]), data["press"].as_bool()));
    }
    rig.dispatch.emitted_packets = keep.into_iter().collect();
    result
}
fn charge(rig: &mut Rig, server: bool) {
    press(rig, 101100, true);
    for i in 0..4 {
        tick(rig, 175 + i * 650);
        assert_eq!(active(rig), Some((101100, i as u32)));
        if server {
            stage(rig, 101100, 51, i as u32);
        }
    }
}

fn cyclone_reset(rig: &mut Rig) {
    // Cyclone: Storm. The server gives category 4010 instant charge (327)
    // and clears the cooldown. A cooldown reset alone isn't instant charge.
    rig.records.lock().unwrap()["abnormality"]["401701"] = json!({
        "bySkillCategory":[4010], "AbnormalityEffect":[{"type":327,"value":0}]
    });
    rig.packet(
        "S_ABNORMALITY_BEGIN",
        json!({"target":111,"source":111,"id":401701,"duration":2000,"stacks":1}),
        false,
    );
    rig.packet(
        "S_START_COOLTIME_SKILL",
        json!({"skill":101100,"cooldown":0}),
        false,
    );
}

#[test]
fn legacy_cyclone_predicts_three_resets_before_server_grants() {
    let Some((mut rig, g)) = berserker() else { return; };
    charge(&mut rig, true);
    press(&mut rig, 101100, false);
    tick(&mut rig, 2180);
    rig.packet(
        "S_PLAYER_STAT_UPDATE",
        json!({"stamina":5000,"attackSpeed":90,"attackSpeedBonus":93}),
        false,
    );
    start(&mut rig, 101113, true);
    tick(&mut rig, 2341);
    rig.packet("S_GRANT_SKILL", json!({"skill":101113}), false);
    stage(&mut rig, 101113, 52, 0);
    packets(&mut rig, "C_PRESS_SKILL");
    packets(&mut rig, "S_GRANT_SKILL");
    packets(&mut rig, "C_START_SKILL");

    // zerk.txt times relative to the first 101113 spin at 36820.
    for (i, (down, up, opening, grant, attack)) in [
        (803, 905, 975, 989, 1161),
        (1883, 1983, 2044, 2083, 2255),
        (3096, 3237, 3271, 3301, 3474),
    ]
    .into_iter()
    .enumerate()
    {
        let base = 2180;
        tick(&mut rig, base + down - 100);
        cyclone_reset(&mut rig);
        tick(&mut rig, base + down);
        assert_eq!(active(&rig), Some((101113, 4)));
        press(&mut rig, 101100, true);
        tick(&mut rig, base + down + 5);
        assert_eq!(active(&rig), Some((101100, 3)));
        tick(&mut rig, base + down + 30);
        assert_eq!(
            packets(&mut rig, "S_GRANT_SKILL"),
            vec![(101113, None)],
            "reset {}",
            i + 1
        );
        start(&mut rig, 101113, true);
        tick(&mut rig, base + down + 45);
        assert_eq!(active(&rig), Some((101113, 0)));
        let local = rig.host.kernel.core.action_snap().last_stage_id;
        tick(&mut rig, base + up);
        press(&mut rig, 101100, false);
        tick(&mut rig, base + opening);
        stage(&mut rig, 101100, 60 + i as u32 * 2, 3);
        tick(&mut rig, base + grant);
        rig.packet(
            "S_START_COOLTIME_SKILL",
            json!({"skill":101100,"cooldown":5299}),
            false,
        );
        rig.packet("S_GRANT_SKILL", json!({"skill":101113}), false);
        tick(&mut rig, base + attack);
        stage(&mut rig, 101113, 61 + i as u32 * 2, 0);
        assert_eq!(rig.host.kernel.core.action_snap().last_stage_id, local);
        // Legacy PR flushes the deferred press and uses its normal retry loop.
        let presses = packets(&mut rig, "C_PRESS_SKILL");
        assert!(
            presses
                .iter()
                .filter(|p| **p == (101100, Some(true)))
                .count()
                >= 2
        );
        let starts = packets(&mut rig, "C_START_SKILL");
        assert!(!starts.is_empty() && starts.iter().all(|p| p.0 == 101113));
        assert!(rig.host.kernel.core.is_on_cooldown_base(10));
    }
    tick(&mut rig, 2180 + 3096 + 865);
    assert_eq!(active(&rig), Some((101113, 4)));
    g.close(&mut rig.dispatch).unwrap();
}

#[test]
fn legacy_cyclone_grants_without_opening_reply_and_keeps_the_spin_on_rejection() {
    let Some((mut rig, g)) = berserker() else { return; };
    charge(&mut rig, false);
    press(&mut rig, 101100, false);
    tick(&mut rig, 2180);
    assert_eq!(packets(&mut rig, "S_GRANT_SKILL"), vec![(101113, None)]);
    start(&mut rig, 101113, true);
    tick(&mut rig, 2250);
    assert_eq!(active(&rig), Some((101113, 0)));
    reject(&mut rig, 101113);
    tick(&mut rig, 3700);
    assert_eq!(active(&rig), Some((101113, 4)));
    g.close(&mut rig.dispatch).unwrap();
}
fn thunder_charge(rig: &mut Rig, server: bool) {
    press(rig, 31100, true);
    for i in 0..4 {
        tick(rig, 175 + i * 590);
        assert_eq!(active(rig), Some((31100, i as u32)));
        if server {
            stage(rig, 31100, 51, i as u32);
        }
    }
}

#[test]
fn thunder_strike_releases_once_on_delayed_confirmation() {
    let Some((mut rig, g)) = berserker() else { return; };
    thunder_charge(&mut rig, true);
    press(&mut rig, 31100, false);
    tick(&mut rig, 2180);
    assert_eq!(packets(&mut rig, "S_GRANT_SKILL"), vec![(31113, None)]);
    start(&mut rig, 31113, true);
    tick(&mut rig, 2250);
    assert_eq!(active(&rig), Some((31113, 0)));
    assert_eq!(
        packets(&mut rig, "C_PRESS_SKILL"),
        vec![(31100, Some(true)), (31100, Some(false))]
    );
    assert_eq!(packets(&mut rig, "C_START_SKILL"), vec![(31113, None)]);
    assert!(rig
        .packet("S_GRANT_SKILL", json!({"skill":31113}), false)
        .is_none());
    stage(&mut rig, 31113, 52, 0);
    reject(&mut rig, 31100);
    tick(&mut rig, 3700);
    assert_eq!(active(&rig), Some((31113, 0)));
    g.close(&mut rig.dispatch).unwrap();
}

#[test]
fn rejected_charge_cannot_fake_a_strike_or_leak_into_the_next_press() {
    let Some((mut rig, g)) = berserker() else { return; };
    press(&mut rig, 31100, true);
    tick(&mut rig, 145);
    reject(&mut rig, 31100);
    assert_eq!(active(&rig), None);
    tick(&mut rig, 2100);
    press(&mut rig, 31100, false);
    tick(&mut rig, 2200);
    assert!(packets(&mut rig, "S_GRANT_SKILL").is_empty());
    press(&mut rig, 31100, true);
    tick(&mut rig, 2280);
    assert_eq!(active(&rig), Some((31100, 0)));
    assert!(packets(&mut rig, "C_START_SKILL").is_empty());
    g.close(&mut rig.dispatch).unwrap();
}

#[test]
fn missing_charge_reply_keeps_release_on_wire_without_phantom_full_strike() {
    let Some((mut rig, g)) = berserker() else { return; };
    thunder_charge(&mut rig, false);
    press(&mut rig, 31100, false);
    tick(&mut rig, 2220);
    assert!(packets(&mut rig, "S_GRANT_SKILL").is_empty());
    assert_eq!(
        packets(&mut rig, "C_PRESS_SKILL"),
        vec![(31100, Some(true)), (31100, Some(false))]
    );
    tick(&mut rig, 2900);
    assert_eq!(active(&rig), None);
    assert!(!rig.host.kernel.core.is_on_cooldown_base(3));
    g.close(&mut rig.dispatch).unwrap();
}

#[test]
fn real_grant_for_a_different_charge_level_replaces_only_the_prediction() {
    let Some((mut rig, g)) = berserker() else { return; };
    thunder_charge(&mut rig, true);
    press(&mut rig, 31100, false);
    tick(&mut rig, 2180);
    assert!(rig
        .packet("S_GRANT_SKILL", json!({"skill":101113}), false)
        .is_some());
    assert!(rig
        .packet("S_GRANT_SKILL", json!({"skill":31112}), false)
        .is_some());
    start(&mut rig, 31113, true);
    start(&mut rig, 31112, true);
    tick(&mut rig, 2250);
    assert_eq!(active(&rig), Some((31112, 0)));
    assert_eq!(packets(&mut rig, "C_START_SKILL"), vec![(31112, None)]);
    g.close(&mut rig.dispatch).unwrap();
}

#[test]
fn raze_chains_locally_then_one_axe_block_after_flatten() {
    let Some((mut rig, g)) = berserker() else { return; };
    start(&mut rig, 41100, false);
    tick(&mut rig, 50);
    assert_eq!(active(&rig), Some((250900, 0)));
    tick(&mut rig, 490);
    assert_eq!(active(&rig), Some((250900, 0)));
    tick(&mut rig, 550);
    assert_eq!(active(&rig), Some((41130, 0)));
    assert!((rig.host.kernel.core.action_snap().speed_real - 1.25).abs() < 0.001);
    tick(&mut rig, 1500);
    assert_eq!(
        packets(&mut rig, "C_PRESS_SKILL"),
        vec![(20230, Some(true)), (20230, Some(false))]
    );
    g.close(&mut rig.dispatch).unwrap();
}

#[test]
fn fiery_rage_one_start_while_held_no_predictive_buff_on_rejection() {
    let Some((mut rig, g)) = berserker() else { return; };
    start(&mut rig, 80601, false);
    for t in (20..150).step_by(20) {
        tick(&mut rig, t);
        start(&mut rig, 80601, false);
    }
    tick(&mut rig, 160);
    assert_eq!(active(&rig), Some((80601, 0)));
    assert_eq!(packets(&mut rig, "C_START_SKILL"), vec![(80601, None)]);
    reject(&mut rig, 80601);
    assert_eq!(active(&rig), None);
    tick(&mut rig, 1100);
    assert!(packets(&mut rig, "S_ABNORMALITY_BEGIN").is_empty());
    assert!(packets(&mut rig, "S_START_COOLTIME_SKILL").is_empty());
    start(&mut rig, 80601, false);
    tick(&mut rig, 1130);
    stage(&mut rig, 80601, 61, 0);
    reject(&mut rig, 80601);
    assert_eq!(active(&rig), Some((80601, 0)));
    tick(&mut rig, 1950);
    assert!(packets(&mut rig, "S_ABNORMALITY_BEGIN").is_empty());
    rig.packet(
        "S_ABNORMALITY_BEGIN",
        json!({"target":111,"source":111,"id":400105,"duration":40000,"stacks":1}),
        false,
    );
    assert!(rig.host.kernel.effects.has_abnormality(400105, true));
    g.close(&mut rig.dispatch).unwrap();
}

/// The talent only works with its buff. The server gave 3.221 with level 15, attack speed 95+83
/// and 0.65 more charge speed from a glyph and other buffs. The time rate is 1.1.
#[test]
fn the_charge_talent_charges_as_fast_as_the_server() {
    let Some(mut r) = Rig::new(3) else { return };
    let Some(module) = crate::test_env::reference_path("mods/ping-remover-legacy") else { return };
    let config: serde_json::Value =
        serde_json::from_slice(&std::fs::read(module.join("skills.json")).unwrap()).unwrap();
    let mut tried = 0;
    for gender in ["female", "male"] {
        for race in std::fs::read_dir(module.join("skills").join(gender)).unwrap() {
            let Ok(file) = std::fs::read(race.unwrap().path().join("Berserker.json")) else { continue };
            let table = crate::prediction::skills::table::parse(&file).unwrap();
            r.host.kernel.tables.replace(table, config["berserker"].clone()).unwrap();
            r.host.runtime.clone().emit(&mut r.dispatch, "prediction.skills.loaded", &serde_json::Value::Null);
            r.packet("S_PLAYER_STAT_UPDATE", json!({"attackSpeed":95,"attackSpeedBonus":83,"stamina":5000}), false);
            let speed = |r: &mut Rig, level: u32| {
                r.packet("S_LOAD_EP_INFO", json!({"perks":[{"id":840330,"level":level}]}), false);
                let kernel = &r.host.kernel;
                crate::prediction::skills::evaluate::Evaluate::speed_for(&kernel.tables, &kernel.effects, 100, 3, kernel.library.aspd(), 31100).unwrap()
            };
            let near = |ours: f64, server: f64| assert!((ours - server).abs() < 0.002, "{ours} is not {server}");
            let plain = speed(&mut r, 15);
            r.packet("S_ABNORMALITY_BEGIN", json!({"target":111,"source":111,"id":400105,"duration":40000,"stacks":1}), false);
            let raging = speed(&mut r, 15);
            near(raging.stage, 1.978);
            near(raging.projectile, 3.221 - 0.65 * 1.1);
            near(raging.projectile - plain.projectile, 0.3 * 1.1);
            // Lower levels stay as they were.
            near(speed(&mut r, 10).projectile - plain.projectile, 0.114 * 1.1);
            r.packet("S_ABNORMALITY_END", json!({"target":111,"id":400105}), false);
            tried += 1;
        }
    }
    assert!(tried > 5);
}

#[test]
fn early_flatten_key_reuses_raze_and_spends_the_chain_once() {
    let Some((mut rig, g)) = berserker() else { return; };
    start(&mut rig, 250900, false);
    tick(&mut rig, 100);
    start(&mut rig, 41100, false);
    tick(&mut rig, 175);
    stage(&mut rig, 250900, 81, 0);
    tick(&mut rig, 490);
    assert_eq!(active(&rig), Some((250900, 0)));
    tick(&mut rig, 560);
    assert_eq!(active(&rig), Some((41130, 0)));
    // Sent again in case the server ignored the first, but only started once.
    let sent = packets(&mut rig, "C_START_SKILL");
    assert!(sent.iter().filter(|p| p.0 / 10000 == 4).all(|p| *p == (41100, None)), "{sent:?}");
    let stages = packets(&mut rig, "S_ACTION_STAGE");
    assert_eq!(stages.iter().filter(|p| p.0 / 10000 == 4).count(), 1, "{stages:?}");
    g.close(&mut rig.dispatch).unwrap();
}

/// From flattenghost.pages: the only Flatten came a few ms before the server opened the chain of
/// Raze. It was ignored without a word, and only the player saw the hit.
#[test]
fn a_chained_flatten_is_sent_again_until_the_server_starts_it() {
    for answered in [false, true] {
        let Some((mut rig, g)) = berserker() else { return; };
        start(&mut rig, 41100, false);
        tick(&mut rig, 120);
        stage(&mut rig, 250900, 81, 0);
        let mut chained = 0;
        for t in 121..620 {
            rig.advance(t);
            if active(&rig) == Some((41130, 0)) {
                chained = t;
                break;
            }
        }
        assert!(chained > 500, "{chained}");
        if answered {
            tick(&mut rig, chained + 30);
            stage(&mut rig, 41130, 82, 0);
            // What the server says to the one that came after that.
            reject(&mut rig, 41100);
        }
        // Raze lasts 1200 on the server, so all of them come while it can still chain.
        tick(&mut rig, chained + 400);
        let sent = packets(&mut rig, "C_START_SKILL").into_iter().filter(|p| p.0 / 10000 == 4).count();
        assert_eq!(sent, if answered { 2 } else { 5 });
        assert_eq!(active(&rig), Some((41130, 0)));
        g.close(&mut rig.dispatch).unwrap();
    }
}

#[test]
fn delayed_fast_flatten_ack_does_not_resend_slow_flatten() {
    let Some((mut rig, g)) = berserker() else { return; };
    // A real Raze stage is still in flight after the local animation ends.
    rig.packet(
        "S_ACTION_STAGE",
        json!({"gameId":111,"id":700,"skill":250900,"stage":0,"speed":1}),
        true,
    );
    tick(&mut rig, 150);
    stage(&mut rig, 250900, 81, 0);
    rig.packet(
        "S_START_COOLTIME_SKILL",
        json!({"skill":250900,"cooldown":6400}),
        false,
    );
    tick(&mut rig, 1200);
    rig.packet(
        "S_ACTION_END",
        json!({"gameId":111,"id":700,"skill":250900,"type":0}),
        true,
    );
    tick(&mut rig, 1265);
    start(&mut rig, 41100, false);
    tick(&mut rig, 1300);
    assert_eq!(active(&rig), Some((41130, 0)));
    tick(&mut rig, 1490);
    assert_eq!(active(&rig), Some((41130, 0)));
    assert_eq!(packets(&mut rig, "C_START_SKILL"), vec![(41130, None)]);
    stage(&mut rig, 41130, 82, 0);
    assert_eq!(active(&rig), Some((41130, 0)));
    g.close(&mut rig.dispatch).unwrap();
}

#[test]
fn repeated_flatten_keys_do_not_cancel_the_scheduled_block() {
    let Some((mut rig, g)) = berserker() else { return; };
    start(&mut rig, 41100, false);
    tick(&mut rig, 550);
    for t in (600..1290).step_by(25) {
        tick(&mut rig, t);
        start(&mut rig, 41100, false);
    }
    tick(&mut rig, 1550);
    assert_eq!(
        packets(&mut rig, "C_START_SKILL"),
        // Four of them in case the server ignored the first. The held key adds none.
        [vec![(250900, None)], vec![(41100, None); 5]].concat()
    );
    assert_eq!(
        packets(&mut rig, "C_PRESS_SKILL"),
        vec![(20230, Some(true)), (20230, Some(false))]
    );
    g.close(&mut rig.dispatch).unwrap();
}

#[test]
fn manual_guard_takes_over_a_pending_auto_release() {
    let Some((mut rig, g)) = berserker() else { return; };
    start(&mut rig, 41100, false);
    tick(&mut rig, 550);
    for t in 551..1500 {
        rig.advance(t);
        if active(&rig) == Some((20230, 0)) {
            break;
        }
    }
    assert_eq!(active(&rig), Some((20230, 0)));
    press(&mut rig, 20230, true);
    tick(&mut rig, 1510);
    assert_eq!(active(&rig), Some((20230, 0)));
    press(&mut rig, 20230, false);
    tick(&mut rig, 1550);
    assert_eq!(active(&rig), None);
    assert_eq!(
        packets(&mut rig, "C_PRESS_SKILL"),
        vec![(20230, Some(true)), (20230, Some(false))]
    );
    g.close(&mut rig.dispatch).unwrap();
}

#[test]
fn raze_and_flatten_use_their_own_speeds_at_high_ping() {
    for bonus in [0, 30, 60, 105] {
        let Some((mut rig, g)) = berserker() else { return; };
        for _ in 0..30 {
            rig.host.kernel.ping.add_result(280.);
        }
        rig.packet(
            "S_PLAYER_STAT_UPDATE",
            json!({"stamina":5000,"attackSpeed":90,"attackSpeedBonus":bonus}),
            false,
        );
        let speed = (90 + bonus) as f64 / 90.;
        start(&mut rig, 41100, false);
        tick(&mut rig, 40);
        let src = rig.host.kernel.core.action_snap();
        assert_eq!(src.last_stage_skill, 250900);
        let earliest = (src.last_stage_time - 1700000001000. + 500. / speed).ceil() as u64;
        tick(&mut rig, earliest - 1);
        assert_eq!(active(&rig), Some((250900, 0)));
        tick(&mut rig, earliest + 35);
        assert_eq!(active(&rig), Some((41130, 0)));
        let main = rig.host.kernel.core.action_snap();
        assert!((main.speed_real - 1.25 * speed).abs() < 0.001);
        let ready =
            (main.last_stage_time - 1700000001000. + 1034. / main.speed_real + 10.).floor() as u64;
        tick(&mut rig, ready - 1);
        assert_eq!(active(&rig), Some((41130, 0)));
        tick(&mut rig, ready + 60);
        assert_eq!(
            packets(&mut rig, "C_PRESS_SKILL"),
            vec![(20230, Some(true)), (20230, Some(false))]
        );
        g.close(&mut rig.dispatch).unwrap();
    }
}

#[test]
fn thunder_strike_chains_into_overcharged_vampiric_blow_animation() {
    let Some((mut rig, g)) = berserker() else { return; };
    rig.packet(
        "S_PLAYER_STAT_UPDATE",
        json!({"stamina":5000,"attackSpeed":95,"attackSpeedBonus":74}),
        false,
    );
    // Charge and release Thunder Strike (31100 -> 31113), matching vamp.txt.
    // Without extra chargeSpeed buffs, 590 / 1.878 ~= 314ms per charge stage.
    press(&mut rig, 31100, true);
    for (i, t) in [50u64, 400, 750, 1100].into_iter().enumerate() {
        tick(&mut rig, t);
        assert_eq!(active(&rig), Some((31100, i as u32)));
        stage(&mut rig, 31100, 51, i as u32);
    }
    tick(&mut rig, 1600);
    press(&mut rig, 31100, false);
    tick(&mut rig, 1605);
    assert_eq!(packets(&mut rig, "S_GRANT_SKILL"), vec![(31113, None)]);
    start(&mut rig, 31113, true);
    tick(&mut rig, 1610);
    assert_eq!(active(&rig), Some((31113, 0)));
    assert!(rig
        .packet("S_GRANT_SKILL", json!({"skill":31113}), false)
        .is_none());
    rig.packet(
        "S_ACTION_STAGE",
        json!({"gameId":111,"templateId":10104,"skill":{"type":1,"id":31113},"id":52,"stage":0,"speed":1.878,"loc":{"x":1,"y":2,"z":3},"w":1}),
        false,
    );
    packets(&mut rig, "C_PRESS_SKILL");
    packets(&mut rig, "C_START_SKILL");
    packets(&mut rig, "S_ACTION_STAGE");
    packets(&mut rig, "S_ACTION_END");

    // Chain into overcharged Vampiric Blow (151000 press:false -> S_GRANT_SKILL 151014 -> C_START_SKILL 151014).
    tick(&mut rig, 2009);
    press(&mut rig, 151000, false);
    tick(&mut rig, 2011);
    assert_eq!(packets(&mut rig, "S_GRANT_SKILL"), vec![(151014, None)]);
    start(&mut rig, 151014, true);
    tick(&mut rig, 2015);
    assert_eq!(active(&rig), Some((151014, 0)));
    let local = rig.host.kernel.core.action_snap().last_stage_id;
    assert!(packets(&mut rig, "S_ACTION_END").iter().any(|p| p.0 == 31113));
    assert!(packets(&mut rig, "S_ACTION_STAGE").iter().any(|p| p.0 == 151014));
    assert!(packets(&mut rig, "C_START_SKILL").iter().any(|p| p.0 == 151014));

    // Server confirms end of Thunder Strike and start of Vampiric Blow; predicted visual stays intact.
    tick(&mut rig, 2170);
    assert!(rig
        .packet(
            "S_ACTION_END",
            json!({"gameId":111,"skill":{"type":1,"id":31113},"id":52,"type":4,"loc":{"x":1,"y":2,"z":3},"w":1}),
            false
        )
        .is_none());
    assert!(rig
        .packet(
            "S_ACTION_STAGE",
            json!({"gameId":111,"templateId":10104,"skill":{"type":1,"id":151014},"id":53,"stage":0,"speed":1.878,"loc":{"x":1,"y":2,"z":3},"w":1}),
            false
        )
        .is_none());
    assert_eq!(active(&rig), Some((151014, 0)));
    assert_eq!(rig.host.kernel.core.action_snap().last_stage_id, local);

    // Next cast (e.g. Fiery Rage after Vampiric Blow finishes) must not flush a stale deferred 151000 press.
    // Note: 1933 / 1.878 ~= 1029ms, so 151014 finishes around t = 3045.
    tick(&mut rig, 3100);
    assert_eq!(active(&rig), None);
    packets(&mut rig, "C_PRESS_SKILL");
    start(&mut rig, 80601, false);
    tick(&mut rig, 3110);
    assert!(packets(&mut rig, "C_PRESS_SKILL").is_empty());
    g.close(&mut rig.dispatch).unwrap();
}

#[test]
fn cyclone_chains_into_overcharged_vampiric_blow_animation() {
    let Some((mut rig, g)) = berserker() else { return; };
    charge(&mut rig, true);
    press(&mut rig, 101100, false);
    tick(&mut rig, 2180);
    assert_eq!(packets(&mut rig, "S_GRANT_SKILL"), vec![(101113, None)]);
    start(&mut rig, 101113, true);
    tick(&mut rig, 2220);
    assert_eq!(active(&rig), Some((101113, 0)));
    stage(&mut rig, 101113, 52, 0);
    packets(&mut rig, "S_GRANT_SKILL");

    // 101113 pendingStartTime is 300ms at 1.0x speed.
    tick(&mut rig, 2600);
    press(&mut rig, 151000, false);
    tick(&mut rig, 2605);
    assert_eq!(packets(&mut rig, "S_GRANT_SKILL"), vec![(151014, None)]);
    start(&mut rig, 151014, true);
    tick(&mut rig, 2610);
    assert_eq!(active(&rig), Some((151014, 0)));
    g.close(&mut rig.dispatch).unwrap();
}

#[test]
fn unowned_vampiric_blow_charge_release_still_does_not_animate_as_fresh_cast() {
    let Some((mut rig, g)) = berserker() else { return; };
    start(&mut rig, 151013, true);
    tick(&mut rig, 20);
    assert_eq!(active(&rig), None);
    assert!(packets(&mut rig, "S_ACTION_STAGE").is_empty());
    g.close(&mut rig.dispatch).unwrap();
}

fn outgoing_skills(rig: &mut Rig) -> Vec<(String, u32, Option<bool>)> {
    let mut result = vec![];
    let mut keep = vec![];
    for p in std::mem::take(&mut rig.dispatch.emitted_packets) {
        let (n, version) = rig
            .dispatch
            .resolve_message(u16::from_le_bytes([p.data[2], p.data[3]]))
            .unwrap();
        if p.outgoing && matches!(n.as_str(), "C_PRESS_SKILL" | "C_START_SKILL") {
            let def = rig
                .dispatch
                .get_compiled_definition(&n, Some(version))
                .unwrap()
                .1;
            let data = crate::game_model::value(&toolbox_core::FieldValue::Object(
                def.parse(&p.data).unwrap(),
            ));
            result.push((n, id(&data["skill"]), data["press"].as_bool()));
        } else {
            keep.push(p);
        }
    }
    rig.dispatch.emitted_packets = keep.into_iter().collect();
    result
}

fn action_ends(rig: &mut Rig, skill: u32) -> Vec<u32> {
    let mut result = vec![];
    let mut keep = vec![];
    for p in std::mem::take(&mut rig.dispatch.emitted_packets) {
        let (n, version) = rig
            .dispatch
            .resolve_message(u16::from_le_bytes([p.data[2], p.data[3]]))
            .unwrap();
        if !p.outgoing && n == "S_ACTION_END" {
            let def = rig
                .dispatch
                .get_compiled_definition(&n, Some(version))
                .unwrap()
                .1;
            let data = crate::game_model::value(&toolbox_core::FieldValue::Object(
                def.parse(&p.data).unwrap(),
            ));
            if id(&data["skill"]) == skill {
                result.push(id(&data["type"]));
                continue;
            }
        }
        keep.push(p);
    }
    rig.dispatch.emitted_packets = keep.into_iter().collect();
    result
}

fn wait_for_skill(rig: &mut Rig, skill: u32, from: u64, until: u64) -> u64 {
    for t in from..=until {
        rig.advance(t);
        if active(rig) == Some((skill, 0)) {
            return t;
        }
    }
    panic!("skill {skill} never started between {from} and {until}");
}

fn wait_for_axe_block(rig: &mut Rig, from: u64, until: u64) -> u64 {
    wait_for_skill(rig, 20230, from, until)
}

#[test]
fn followup_skill_during_autoblock_release_window_never_strands_axe_block() {
    for setting_delay in [0u32, 12] {
        for delta in 0u64..=6 {
            for use_charge in [false, true] {
                let Some((mut rig, g)) = berserker() else { return; };
                rig.host
                    .kernel
                    .settings
                    .mutate(|s| s["delay"] = json!(setting_delay));
                start(&mut rig, 41100, false);
                tick(&mut rig, 560);
                assert_eq!(active(&rig), Some((41130, 0)));
                rig.dispatch.emitted_packets.clear();
                let block_at = wait_for_axe_block(&mut rig, 561, 1600);
                if delta > 0 {
                    tick(&mut rig, block_at + delta);
                }
                let followup = if use_charge {
                    press(&mut rig, 31100, true);
                    31100
                } else {
                    start(&mut rig, 180100, false);
                    180100
                };
                tick(&mut rig, block_at + delta + 120);
                let sent = outgoing_skills(&mut rig);
                let down = sent
                    .iter()
                    .filter(|p| p.1 == 20230 && p.2 == Some(true))
                    .count();
                let up = sent
                    .iter()
                    .filter(|p| p.1 == 20230 && p.2 == Some(false))
                    .count();
                assert_eq!(
                    (down, up),
                    (1, 1),
                    "unbalanced Axe Block (delay={setting_delay} delta={delta} charge={use_charge}): {sent:?}"
                );
                let press_pos = sent
                    .iter()
                    .position(|p| p.1 == 20230 && p.2 == Some(true))
                    .unwrap();
                let release_pos = sent
                    .iter()
                    .position(|p| p.1 == 20230 && p.2 == Some(false))
                    .unwrap();
                let followup_pos = sent
                    .iter()
                    .position(|p| p.1 == followup)
                    .expect("missing follow-up skill");
                assert!(
                    press_pos < release_pos && release_pos < followup_pos,
                    "follow-up ran ahead of Axe Block release (delay={setting_delay} delta={delta} charge={use_charge}): {sent:?}"
                );
                let ends = action_ends(&mut rig, 20230);
                assert!(
                    !ends.is_empty() && ends.iter().all(|&kind| kind == 10),
                    "Axe Block must end with defence type 10 (delay={setting_delay} delta={delta}): {ends:?}"
                );
                assert_eq!(
                    active(&rig),
                    Some((followup, 0)),
                    "follow-up did not animate (delay={setting_delay} delta={delta} charge={use_charge})"
                );
                g.close(&mut rig.dispatch).unwrap();
            }
        }
    }
}

#[test]
fn followup_sweep_around_autoblock_boundary_keeps_release_before_skill() {
    for setting_delay in [0u32, 12, 25] {
        for offset in -15i64..=15 {
            let Some((mut rig, g)) = berserker() else { return; };
            rig.host
                .kernel
                .settings
                .mutate(|s| s["delay"] = json!(setting_delay));
            start(&mut rig, 41100, false);
            wait_for_skill(&mut rig, 41130, 1, 800);
            assert_eq!(active(&rig), Some((41130, 0)));
            let main = rig.host.kernel.core.action_snap();
            let ready = (main.last_stage_time - 1700000001000.
                + 1033.7931034482758 / main.speed_real
                + 20.) as i64;
            let target = (ready + offset) as u64;
            rig.dispatch.emitted_packets.clear();
            tick(&mut rig, target);
            press(&mut rig, 31100, true);
            tick(&mut rig, target + 180);
            let sent = outgoing_skills(&mut rig);
            let down = sent
                .iter()
                .filter(|p| p.1 == 20230 && p.2 == Some(true))
                .count();
            let up = sent
                .iter()
                .filter(|p| p.1 == 20230 && p.2 == Some(false))
                .count();
            assert_eq!(
                down, up,
                "unbalanced Axe Block at delay={setting_delay} offset={offset}: {sent:?}"
            );
            if let (Some(press_pos), Some(release_pos)) = (
                sent.iter().position(|p| p.1 == 20230 && p.2 == Some(true)),
                sent.iter().position(|p| p.1 == 20230 && p.2 == Some(false)),
            ) {
                assert!(
                    press_pos < release_pos,
                    "release preceded press at delay={setting_delay} offset={offset}: {sent:?}"
                );
                assert!(
                    !sent[press_pos + 1..release_pos]
                        .iter()
                        .any(|p| p.1 == 31100),
                    "Thunder Strike ran between Axe Block press and release at delay={setting_delay} offset={offset}: {sent:?}"
                );
            }
            g.close(&mut rig.dispatch).unwrap();
        }
    }
}

#[test]
fn direct_or_redelayed_execute_flushes_active_axe_block_with_defence_end_type() {
    let Some((mut rig, g)) = berserker() else { return; };
    start(&mut rig, 41100, false);
    tick(&mut rig, 560);
    assert_eq!(active(&rig), Some((41130, 0)));
    rig.dispatch.emitted_packets.clear();
    let block_at = wait_for_axe_block(&mut rig, 561, 1600);
    let event = json!({"skill":180100,"loc":{"x":1,"y":2,"z":3},"w":1,"continue":false});
    let plan = g.emulator.data(&event).unwrap();
    let cast = g.emulator.bare("C_START_SKILL", event).unwrap();
    g.emulator
        .execute(&mut rig.dispatch, cast, plan, Some(6), false)
        .unwrap();
    tick(&mut rig, block_at + 120);
    let sent = outgoing_skills(&mut rig);
    let down = sent
        .iter()
        .filter(|p| p.1 == 20230 && p.2 == Some(true))
        .count();
    let up = sent
        .iter()
        .filter(|p| p.1 == 20230 && p.2 == Some(false))
        .count();
    assert_eq!(
        (down, up),
        (1, 1),
        "expected exactly one press and one release: {sent:?}"
    );
    let press_pos = sent
        .iter()
        .position(|p| p.1 == 20230 && p.2 == Some(true))
        .unwrap();
    let release_pos = sent
        .iter()
        .position(|p| p.1 == 20230 && p.2 == Some(false))
        .unwrap();
    let strike_pos = sent.iter().position(|p| p.1 == 180100).unwrap();
    assert!(
        press_pos < release_pos && release_pos < strike_pos,
        "expected press -> release -> 180100 order: {sent:?}"
    );
    assert_eq!(action_ends(&mut rig, 20230), vec![10]);
    assert_eq!(active(&rig), Some((180100, 0)));
    g.close(&mut rig.dispatch).unwrap();
}

#[test]
fn spamming_followup_across_axe_block_boundary_releases_once_then_casts() {
    let Some((mut rig, g)) = berserker() else { return; };
    start(&mut rig, 41100, false);
    tick(&mut rig, 560);
    assert_eq!(active(&rig), Some((41130, 0)));
    rig.dispatch.emitted_packets.clear();
    let block_at = wait_for_axe_block(&mut rig, 561, 1600);
    for dt in (0..=20).step_by(2) {
        if dt > 0 {
            tick(&mut rig, block_at + dt);
        }
        start(&mut rig, 180100, false);
    }
    tick(&mut rig, block_at + 120);
    let sent = outgoing_skills(&mut rig);
    let down = sent
        .iter()
        .filter(|p| p.1 == 20230 && p.2 == Some(true))
        .count();
    let up = sent
        .iter()
        .filter(|p| p.1 == 20230 && p.2 == Some(false))
        .count();
    assert_eq!((down, up), (1, 1), "expected balanced block: {sent:?}");
    let press_pos = sent
        .iter()
        .position(|p| p.1 == 20230 && p.2 == Some(true))
        .unwrap();
    let release_pos = sent
        .iter()
        .position(|p| p.1 == 20230 && p.2 == Some(false))
        .unwrap();
    let strike_pos = sent.iter().position(|p| p.1 == 180100).unwrap();
    assert!(
        press_pos < release_pos && release_pos < strike_pos,
        "expected press -> release -> 180100 order: {sent:?}"
    );
    assert_eq!(active(&rig), Some((180100, 0)));
    g.close(&mut rig.dispatch).unwrap();
}

#[test]
fn manual_hold_before_and_during_autoblock_takes_over_without_duplicate_press() {
    // 1. Manual hold during queued auto-release keeps guard up with one press/release pair.
    {
        let Some((mut rig, g)) = berserker() else { return; };
        rig.host.kernel.settings.mutate(|s| s["delay"] = json!(10));
        start(&mut rig, 41100, false);
        tick(&mut rig, 560);
        rig.dispatch.emitted_packets.clear();
        let block_at = wait_for_axe_block(&mut rig, 561, 1600);
        tick(&mut rig, block_at + 2);
        press(&mut rig, 20230, true);
        tick(&mut rig, block_at + 80);
        assert_eq!(active(&rig), Some((20230, 0)));
        press(&mut rig, 20230, false);
        tick(&mut rig, block_at + 120);
        assert_eq!(active(&rig), None);
        assert_eq!(
            packets(&mut rig, "C_PRESS_SKILL"),
            vec![(20230, Some(true)), (20230, Some(false))]
        );
        g.close(&mut rig.dispatch).unwrap();
    }
    // 2. Manual hold while auto-block press is still in the delay queue takes ownership cleanly.
    {
        let Some((mut rig, g)) = berserker() else { return; };
        rig.host.kernel.settings.mutate(|s| s["delay"] = json!(25));
        start(&mut rig, 41100, false);
        wait_for_skill(&mut rig, 41130, 1, 800);
        let main = rig.host.kernel.core.action_snap();
        let fire_at = (main.last_stage_time - 1700000001000.
            + 1033.7931034482758 / main.speed_real
            + 20.) as u64;
        rig.dispatch.emitted_packets.clear();
        tick(&mut rig, fire_at + 2);
        assert_eq!(active(&rig), Some((41130, 0)));
        press(&mut rig, 20230, true);
        tick(&mut rig, fire_at + 100);
        assert_eq!(active(&rig), Some((20230, 0)));
        press(&mut rig, 20230, false);
        tick(&mut rig, fire_at + 160);
        assert_eq!(active(&rig), None);
        assert_eq!(
            packets(&mut rig, "C_PRESS_SKILL"),
            vec![(20230, Some(true)), (20230, Some(false))]
        );
        g.close(&mut rig.dispatch).unwrap();
    }
}

#[test]
fn flatten_entry_during_autoblock_releases_axe_block_and_precasts_raze() {
    // 1. Pressing Flatten during an active auto-block releases 20230, precasts Raze, and chains fast Flatten.
    {
        let Some((mut rig, g)) = berserker() else { return; };
        rig.host.kernel.settings.mutate(|s| s["delay"] = json!(10));
        start(&mut rig, 180100, false);
        tick(&mut rig, 40);
        assert_eq!(active(&rig), Some((180100, 0)));
        rig.dispatch.emitted_packets.clear();
        let block_at = wait_for_axe_block(&mut rig, 41, 800);
        start(&mut rig, 41100, false);
        tick(&mut rig, block_at + 750);
        let sent = outgoing_skills(&mut rig);
        let press_pos = sent
            .iter()
            .position(|p| p.1 == 20230 && p.2 == Some(true))
            .expect("expected Axe Block press");
        let release_pos = sent
            .iter()
            .position(|p| p.1 == 20230 && p.2 == Some(false))
            .expect("expected Axe Block release");
        let raze_pos = sent
            .iter()
            .position(|p| p.1 == 250900)
            .expect("expected Raze entry precast");
        let flatten_pos = sent
            .iter()
            .position(|p| p.1 == 41100)
            .expect("expected chained Flatten");
        assert!(
            press_pos < release_pos && release_pos < raze_pos && raze_pos < flatten_pos,
            "expected press -> release -> Raze -> Flatten order: {sent:?}"
        );
        g.close(&mut rig.dispatch).unwrap();
    }
    // 2. Manual Axe Block hold is NOT treated as transient by Flatten entry.
    {
        let Some((mut rig, g)) = berserker() else { return; };
        press(&mut rig, 20230, true);
        tick(&mut rig, 40);
        assert_eq!(active(&rig), Some((20230, 0)));
        rig.dispatch.emitted_packets.clear();
        start(&mut rig, 41100, false);
        tick(&mut rig, 120);
        let sent = outgoing_skills(&mut rig);
        assert!(
            !sent.iter().any(|p| p.1 == 250900),
            "manual Axe Block must not trigger Raze entry precast: {sent:?}"
        );
        g.close(&mut rig.dispatch).unwrap();
    }
}

#[test]
fn foreign_healer_cancel_and_notimeline_do_not_cancel_zerk_autoblock_or_entry() {
    let Some((mut rig, g)) = berserker() else { return; };
    start(&mut rig, 41100, false);
    tick(&mut rig, 50);
    assert_eq!(active(&rig), Some((250900, 0)));
    // Mystic Titanic Favor (53010) and Priest Focus Heal (193010) during Raze -> Flatten entry.
    for foreign in [53010u32, 193010] {
        assert!(
            rig.packet(
                "C_CANCEL_SKILL",
                json!({"skill":{"type":1,"id":foreign},"type":1}),
                false,
            )
            .is_some(),
            "foreign C_CANCEL_SKILL({foreign}) must pass untouched"
        );
    }
    tick(&mut rig, 560);
    assert_eq!(
        active(&rig),
        Some((41130, 0)),
        "queued Flatten entry must survive foreign healer C_CANCEL_SKILL"
    );
    // Foreign C_CANCEL_SKILL and C_NOTIMELINE_SKILL during Flatten must not kill scheduled Axe Block.
    rig.packet(
        "C_CANCEL_SKILL",
        json!({"skill":{"type":1,"id":53010},"type":1}),
        false,
    );
    rig.packet(
        "C_NOTIMELINE_SKILL",
        json!({"skill":{"type":1,"id":140100}}),
        false,
    );
    tick(&mut rig, 1550);
    assert_eq!(
        packets(&mut rig, "C_PRESS_SKILL"),
        vec![(20230, Some(true)), (20230, Some(false))],
        "scheduled Axe Block must survive foreign C_CANCEL_SKILL and C_NOTIMELINE_SKILL"
    );
    g.close(&mut rig.dispatch).unwrap();
}

#[test]
fn flatten_slower_server_speed_resyncs_autoblock_without_restarting_animation() {
    let Some((mut rig, g)) = berserker() else { return; };
    rig.packet(
        "S_PLAYER_STAT_UPDATE",
        json!({"stamina":5000,"attackSpeed":90,"attackSpeedBonus":54}),
        false,
    );
    // aspd = 144/90 = 1.6, Flatten 41130 has 1.25x passive => local speed = 2.0.
    start(&mut rig, 41100, false);
    let mut flat_at = None;
    for t in 1..=600 {
        rig.advance(t);
        if active(&rig) == Some((41130, 0)) {
            flat_at = Some(t);
            break;
        }
    }
    let flat_at = flat_at.expect("Flatten 41130 never started");
    let snap = rig.host.kernel.core.action_snap();
    let local_id = snap.last_stage_id;
    assert!((snap.speed_real - 2.0).abs() < 0.01);
    let started = (snap.last_stage_time - 1700000001000.) as u64;
    let server_gate = started + (1033.7931034482758f64 / 1.5 + 10.).ceil() as u64;
    packets(&mut rig, "C_PRESS_SKILL");

    // Server confirms Flatten at slower 1.5x speed (e.g. missing speed buff).
    tick(&mut rig, flat_at + 120);
    rig.packet(
        "S_ACTION_STAGE",
        json!({"gameId":111,"templateId":10104,"skill":{"type":1,"id":41130},"id":91,"stage":0,"speed":1.5,"projectileSpeed":1.5,"loc":{"x":1,"y":2,"z":3},"w":1}),
        false,
    );
    assert_eq!(rig.host.kernel.core.action_snap().last_stage_id, local_id);
    assert!((rig.host.kernel.core.action_snap().speed_real - 1.5).abs() < 0.001);

    tick(&mut rig, server_gate - 1);
    assert_eq!(
        active(&rig),
        Some((41130, 0)),
        "Flatten auto-blocked before server speed rearStartTime"
    );
    assert!(packets(&mut rig, "C_PRESS_SKILL").is_empty());

    tick(&mut rig, server_gate + 60);
    assert_eq!(
        packets(&mut rig, "C_PRESS_SKILL"),
        vec![(20230, Some(true)), (20230, Some(false))],
        "Flatten must tap Axe Block once cleanly after server rearStartTime"
    );
    g.close(&mut rig.dispatch).unwrap();
}
