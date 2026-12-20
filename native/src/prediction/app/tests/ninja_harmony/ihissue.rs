//! The failing trace starts with retries for ordinary Leaves while the client
//! shows 30840. Exercise the missing lead-in with a real input, not a seeded
//! Leaves stage. The control trace supplies the repeat at +208 ms.
use super::*;

fn opener(jitter: f64) -> Option<(Rig, Arc<Graph>, TraceCounts)> {
    let (mut r, g) = ninja_harmony()?;
    let mut c = TraceCounts::default();
    seed_inner_harmony(&mut r, &mut c);
    r.host.kernel.ping.set_values(157., jitter);
    feed_client_start(&mut r, 900, 150700, false, &mut c);
    feed_server_stage(&mut r, 1057, 150731, 10, 0, 2.25, &mut c);
    assert_eq!(r.host.kernel.core.action_snap().last_stage_skill, 150731);
    Some((r, g, TraceCounts::default()))
}

fn requests(c: &TraceCounts, id: u32) -> Vec<u64> {
    c.outbound_starts
        .iter()
        .filter_map(|&(t, s, _)| (s == id).then_some(t))
        .collect()
}

fn no_leaves(r: &Rig, c: &TraceCounts) {
    assert!(
        requests(c, 30800).is_empty(),
        "Leaves went out early: {c:?}"
    );
    assert!(
        c.client_stages.iter().all(|&(_, s, _)| s / 10000 != 3),
        "{c:?}"
    );
    assert!(c.client_arrows.iter().all(|&(_, s)| s / 10000 != 3));
    assert!(!r.host.kernel.core.is_on_cooldown(30840, None).unwrap());
}

#[test]
fn first_leaves_does_not_spend_a_speculative_marker() {
    let Some((mut r, g, mut c)) = opener(10.) else { return; };
    let end = local_end_ms(&r);
    // Heart does not chain into the first tier, the press waits for its end.
    feed_client_start(&mut r, 1690, 210100, false, &mut c);
    assert!(requests(&c, 210100).is_empty());
    feed_client_start(&mut r, 1770, 30800, false, &mut c);
    advance_to(&mut r, end, &mut c);
    assert_eq!(r.host.kernel.core.action_snap().last_stage_skill, 210112);
    assert!(r.host.kernel.effects.has_abnormality(10154352, false));
    let wire = end + 35;
    advance_to(&mut r, wire, &mut c);
    assert_eq!(requests(&c, 210100), vec![wire]);
    feed_server_end(&mut r, wire + 140, 150731, 10, 0, &mut c);
    feed_server_stage(&mut r, wire + 157, 210112, 11, 0, 2.25, &mut c);
    advance_to(&mut r, wire + 330, &mut c);
    no_leaves(&r, &c);
    feed_server_buff(&mut r, wire + 331, 10154352, 1000, &mut c);
    assert_eq!(requests(&c, 30800), vec![wire + 331]);
    assert_eq!(r.host.kernel.core.action_snap().last_stage_skill, 30840);
    g.close(&mut r.dispatch).unwrap();
}

#[test]
fn early_shuriken_keeps_the_following_leaves_behind_it() {
    for jitter in [2., 56., 82.] {
        let Some((mut r, g, mut c)) = opener(jitter) else { return; };
        let end = local_end_ms(&r);
        // Well before Heart's pending boundary, ceil(900+1500/2.25) = 1567.
        feed_client_start(&mut r, 1420, 210100, false, &mut c);
        feed_client_start(&mut r, 1470, 210100, false, &mut c);
        feed_client_start(&mut r, 1500, 30800, false, &mut c);
        advance_to(&mut r, end - 1, &mut c);
        assert!(requests(&c, 210100).is_empty(), "premature opener {c:?}");
        assert_eq!(r.host.kernel.core.action_snap().last_stage_skill, 150731);
        no_leaves(&r, &c);
        advance_to(&mut r, end + 40, &mut c);
        let starts = requests(&c, 210100);
        assert_eq!(starts, vec![end + 35], "{c:?}");
        let sh = starts[0];
        assert_eq!(r.host.kernel.core.action_snap().last_stage_skill, 210112);
        feed_server_end(&mut r, sh + 140, 150731, 10, 0, &mut c);
        feed_server_stage(&mut r, sh + 157, 210112, 11, 0, 2.25, &mut c);
        feed_server_buff(&mut r, sh + 190, 10154352, 1000, &mut c);
        advance_to(&mut r, sh + 261, &mut c);
        no_leaves(&r, &c);
        advance_to(&mut r, sh + 263, &mut c);
        assert_eq!(requests(&c, 30800), vec![sh + 262]);
        assert_eq!(r.host.kernel.core.action_snap().last_stage_skill, 30840);
        assert!(c.client_cannot.is_empty());
        g.close(&mut r.dispatch).unwrap();
    }
}

#[test]
fn missing_first_confirmation_cannot_turn_into_ordinary_leaves_or_cd() {
    let Some((mut r, g, mut c)) = opener(56.) else { return; };
    let end = local_end_ms(&r);
    feed_client_start(&mut r, 1690, 210100, false, &mut c);
    feed_client_start(&mut r, 1800, 30800, false, &mut c);
    advance_to(&mut r, end + 1, &mut c);
    assert_eq!(r.host.kernel.core.action_snap().last_stage_skill, 210112);
    feed_client_start(&mut r, end + 33, 30800, false, &mut c);
    feed_client_start(&mut r, end + 123, 30800, false, &mut c);
    advance_to(&mut r, 2900, &mut c);
    no_leaves(&r, &c);
    g.close(&mut r.dispatch).unwrap();
}

#[test]
fn proper_second_leaves_repeat_cannot_interrupt_accepted_stage() {
    let Some((mut r, g, mut c)) = ihbs_setup(true, 30840) else { return; };
    // proper.txt lines 211-245, relative to local 210113.
    feed_server_cd(&mut r, 1420, 30840, 0, &mut c);
    feed_client_start(&mut r, 1434, 30800, false, &mut c);
    assert_eq!(r.host.kernel.core.action_snap().last_stage_skill, 30840);
    feed_server_end(&mut r, 1590, 210113, 952, 4, &mut c);
    feed_server_stage(&mut r, 1590, 30840, 953, 0, 2.05, &mut c);
    let before = requests(&c, 30800);
    let owner = r.host.kernel.core.action_snap().last_stage_id;
    feed_client_start(&mut r, 1642, 30800, false, &mut c);
    feed_client_start(&mut r, 1648, 30830, true, &mut c);
    advance_to(&mut r, 1700, &mut c);
    assert_eq!(requests(&c, 30800), before);
    assert!(requests(&c, 30830).is_empty());
    assert!(c.client_arrows.iter().all(|&(_, id)| id != 30830));
    assert!(r.host.kernel.core.action_snap().in_action);
    assert_eq!(r.host.kernel.core.action_snap().last_stage_id, owner);
    g.close(&mut r.dispatch).unwrap();
}

#[test]
fn harmony_alone_cannot_promote_an_ordinary_continuation() {
    let Some((mut r, g, _c)) = opener(10.) else { return; };
    let decision = g
        .emulator
        .evaluate(&json!({"skill":30830,"continue":true}))
        .unwrap();
    assert_eq!(decision.plan.skill, Some(30830));
    g.close(&mut r.dispatch).unwrap();
}

// Physical auto-repeat starts long before Heart can end, then continues
// across Heart's end, the predicted first Shuriken and its confirmation.
#[test]
fn held_shuriken_during_heart_starts_one_first_tier_then_leaves() {
    for (heart, speed, jitter, repeat) in [
        (150731u32, 1.59f64, 2., 18u64),
        (150732, 2.05, 45., 33),
        (150731, 2.25, 56., 10),
        (150732, 2.25, 82., 206),
        (150731, 2.925, 56., 17),
    ] {
        let Some((mut r, g)) = ninja_harmony() else { return; };
        let mut c = TraceCounts::default();
        seed_inner_harmony(&mut r, &mut c);
        r.host.kernel.ping.set_values(157., jitter);
        r.packet("S_PLAYER_STAT_UPDATE",json!({"hp":100,"maxHp":100,"mp":5000,"maxMp":5000,"stamina":5000,"attackSpeed":100,"attackSpeedBonus":(speed*100.).round() as i32-100}),false);
        advance_to(&mut r, 1000, &mut c);
        g.emulator
            .advance(&mut r.dispatch, heart, false, Some(0))
            .unwrap();
        pump_at(&mut r, 1000, &mut c);
        let actual = r.host.kernel.core.action_snap().speed_real;
        let end = local_end_ms(&r);
        c = TraceCounts::default();
        let mut repeats = 0;
        for t in 1001..=end + 110 {
            if t == 1157 {
                feed_server_stage(&mut r, t, heart, 611, 0, actual, &mut c);
            }
            if (t - 1001) % repeat == 0 {
                feed_client_start(&mut r, t, 210100, false, &mut c);
                repeats += 1;
            }
        }
        advance_to(&mut r, end + 110, &mut c);
        let sent = requests(&c, 210100);
        assert_eq!(
            sent,
            vec![end + 35],
            "{heart} speed={actual} jitter={jitter} repeat={repeat} sent={sent:?}"
        );
        let first = sent[0];
        assert_eq!(c.client_stages.first().map(|v| (v.0, v.1)), Some((end, 210112)));
        assert_eq!(r.host.kernel.core.action_snap().last_stage_skill, 210112);
        feed_client_start(&mut r, first + 120, 210100, false, &mut c);
        feed_server_end(&mut r, first + 140, heart, 611, 0, &mut c);
        feed_server_stage(&mut r, first + 157, 210112, 612, 0, speed, &mut c);
        feed_server_buff(&mut r, first + 184, 10154350, 5000, &mut c);
        feed_server_buff(&mut r, first + 189, 10154352, 1000, &mut c);
        feed_client_start(&mut r, first + 192, 210100, false, &mut c);
        feed_client_start(&mut r, first + 195, 30800, false, &mut c);
        let leaf = first + (588. / actual).ceil() as u64;
        advance_to(&mut r, leaf + 5, &mut c);
        assert_eq!(requests(&c, 210100), vec![first], "{c:?}");
        assert_eq!(requests(&c, 30800), vec![leaf], "{c:?}");
        assert_eq!(
            c.client_stages.iter().map(|v| v.1).collect::<Vec<_>>(),
            vec![210112, 30840]
        );
        assert!(c.client_cannot.is_empty(), "{c:?}");
        println!("Heart {heart} speed {actual} jitter {jitter} ms, {} presses -> 1 Shuriken shown at Heart end +{} ms, sent +{} ms, Leaves at +{} ms",repeats+2,end-1000,first-1000,leaf-first);
        g.close(&mut r.dispatch).unwrap();
    }
}

#[test]
fn cancelling_a_buffered_first_shuriken_also_discards_its_leaves() {
    // Before Heart's pending boundary (1567) and inside its pending window,
    // where the old prediction used to chain.
    for (press, at) in [(1430, 1480), (1700, 1750)] {
        for reason in ["cancel", "death", "zone", "different", "disable"] {
            let Some((mut r, g, mut c)) = opener(56.) else { return; };
            feed_client_start(&mut r, press, 210100, false, &mut c);
            feed_client_start(&mut r, press + 30, 30800, false, &mut c);
            advance_to(&mut r, at, &mut c);
            match reason {
                "cancel" => {
                    r.packet("C_CANCEL_SKILL", json!({"skill":210100,"type":1}), false);
                }
                "death" => {
                    r.packet(
                        "S_CREATURE_LIFE",
                        json!({"gameId":111,"alive":false,"loc":loc_json()}),
                        false,
                    );
                }
                "zone" => {
                    r.packet("S_LOAD_TOPO", json!({"zone":101}), false);
                }
                "different" => {
                    feed_client_start(&mut r, at, 80200, false, &mut c);
                }
                _ => r
                    .host
                    .kernel
                    .settings
                    .mutate(|s| s["enabled"] = json!(false)),
            }
            advance_to(&mut r, 2800, &mut c);
            assert!(requests(&c, 210100).is_empty(), "{reason} at {press} {c:?}");
            no_leaves(&r, &c);
            g.close(&mut r.dispatch).unwrap();
        }
    }
}
