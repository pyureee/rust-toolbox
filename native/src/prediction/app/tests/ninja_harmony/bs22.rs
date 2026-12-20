//! bs22.txt lines 452-650. Harmonious Burning Heart chained from Smoke Bomb
//! (150732, 2.925x with 32058), a Boomerang press 673 ms into its 820.5 ms
//! local animation, then Leaves presses at +939, +1150 and +1355 ms.
//! The old prediction cut Heart at the press with a type 4 chain and sent the
//! request at once. The server dropped it without S_CANNOT_START_SKILL, ended
//! Heart with type 0 at +1002 ms and never started that Shuriken, so every
//! Leaves press was held and then refused. Heart starts at 1000 here, as it
//! did at 88373; its server stage arrived 163 ms later. All times are virtual.
use super::*;

const HEART: u64 = 1000;
const PRESS: u64 = HEART + 673;
const LEAVES: [u64; 3] = [HEART + 939, HEART + 1150, HEART + 1355];
const SERVER_END: u64 = HEART + 1002;
const RTT: u64 = 163;

fn starts(c: &TraceCounts, skill: u32) -> Vec<u64> {
    c.outbound_starts
        .iter()
        .filter_map(|&(t, s, _)| (s == skill).then_some(t))
        .collect()
}

fn stages(c: &TraceCounts) -> Vec<(u64, u32)> {
    c.client_stages.iter().map(|s| (s.0, s.1)).collect()
}

/// Heart running locally from HEART. 2.925 is the 2.25 stat with 32058,
/// which speeds up only Heart. Returns Heart's local end.
fn heart(variant: u32, speed: f64, jitter: f64) -> Option<(Rig, Arc<Graph>, TraceCounts, u64)> {
    let (mut r, g) = ninja_harmony()?;
    let mut c = TraceCounts::default();
    seed_inner_harmony(&mut r, &mut c);
    r.host.kernel.ping.set_values(RTT as f64, jitter);
    r.host.kernel.settings.mutate(|v| v["debug"] = json!(true));
    if (speed - 2.925).abs() < 1e-9 {
        feed_server_buff(&mut r, 800, 32058, 6000, &mut c);
    } else {
        r.packet(
            "S_PLAYER_STAT_UPDATE",
            json!({"hp": 100, "maxHp": 100, "mp": 5000, "maxMp": 5000, "stamina": 5000,
                   "attackSpeed": 100, "attackSpeedBonus": (speed * 100.).round() as i32 - 100}),
            false,
        );
    }
    advance_to(&mut r, HEART, &mut c);
    g.emulator
        .advance(&mut r.dispatch, variant, false, Some(0))
        .unwrap();
    pump_at(&mut r, HEART, &mut c);
    let action = r.host.kernel.core.action_snap();
    assert_eq!(action.last_stage_skill, variant);
    assert!((action.speed_real - speed).abs() < 0.006, "Heart speed {}", action.speed_real);
    let end = local_end_ms(&r);
    Some((r, g, TraceCounts::default(), end))
}

/// The Boomerang press at `at`, and the server's Heart stage RTT after
/// Heart started, in whichever order they happen.
fn press(r: &mut Rig, c: &mut TraceCounts, variant: u32, at: u64) {
    let speed = r.host.kernel.core.action_snap().speed_real;
    let confirm = |r: &mut Rig, c: &mut TraceCounts| {
        let shown = feed_server_stage(r, HEART + RTT, variant, 71, 0, speed, c);
        assert!(!shown, "the server's Heart stage reached the client");
    };
    if at < HEART + RTT {
        feed_client_start(r, at, 210100, false, c);
        confirm(r, c);
    } else {
        confirm(r, c);
        feed_client_start(r, at, 210100, false, c);
    }
}

fn logged(g: &Arc<Graph>, text: &str) -> bool {
    g.emulator
        .helpers_for_graph()
        .unwrap()
        .log
        .lines()
        .iter()
        .any(|line| line.contains(text))
}

#[test]
fn bs22_mid_heart_press_waits_for_heart_then_throws_without_a_gap() {
    let Some((mut r, g, mut c, end)) = heart(150732, 2.925, 6.) else { return; };
    assert_eq!(end, HEART + 821);
    press(&mut r, &mut c, 150732, PRESS);
    // Nothing visible changes and nothing goes out while Heart runs.
    let action = r.host.kernel.core.action_snap();
    assert!(action.in_action && action.last_stage_skill == 150732);
    advance_to(&mut r, end - 1, &mut c);
    assert!(starts(&c, 210100).is_empty(), "sent during Heart: {c:?}");
    assert!(c.client_stages.is_empty() && c.client_ends.is_empty(), "{c:?}");
    // Heart ends by itself and the throw starts on that same tick.
    advance_to(&mut r, end, &mut c);
    assert_eq!(c.client_ends, vec![(end, 150732, 0)]);
    assert_eq!(stages(&c), vec![(end, 210112)]);
    let wire = end + 35;
    advance_to(&mut r, wire - 1, &mut c);
    assert!(starts(&c, 210100).is_empty());
    advance_to(&mut r, wire, &mut c);
    assert_eq!(starts(&c, 210100), vec![wire]);
    // On the capture's one-way trips: the server finished Heart at about
    // SERVER_END - RTT/2 and receives this request after that.
    assert!(wire + RTT / 2 > SERVER_END - RTT / 2);
    feed_client_start(&mut r, LEAVES[0], 30800, false, &mut c);
    feed_server_end(&mut r, SERVER_END, 150732, 71, 0, &mut c);
    let accepted = wire + RTT;
    feed_server_stage(&mut r, accepted, 210112, 72, 0, 2.25, &mut c);
    for (id, duration) in [(10154350, 5000), (10154460, 5000), (10154352, 1000)] {
        feed_server_buff(&mut r, accepted + 26, id, duration, &mut c);
    }
    let leaves = wire + 262;
    advance_to(&mut r, leaves - 1, &mut c);
    assert!(starts(&c, 30800).is_empty(), "Leaves overtook the first throw");
    advance_to(&mut r, leaves, &mut c);
    assert_eq!(starts(&c, 30800), vec![leaves]);
    assert_eq!(r.host.kernel.core.action_snap().last_stage_skill, 30840);
    feed_client_start(&mut r, LEAVES[1], 30800, false, &mut c);
    feed_server_end(&mut r, leaves + RTT, 210112, 72, 4, &mut c);
    feed_server_stage(&mut r, leaves + RTT + 1, 30840, 73, 0, 2.25, &mut c);
    feed_client_start(&mut r, LEAVES[2], 30800, false, &mut c);
    advance_to(&mut r, HEART + 2000, &mut c);
    assert_eq!(starts(&c, 210100), vec![wire], "one Shuriken request: {c:?}");
    assert_eq!(starts(&c, 30800), vec![leaves], "one Leaves request: {c:?}");
    assert_eq!(stages(&c), vec![(end, 210112), (leaves, 30840)]);
    assert!(c.client_cannot.is_empty(), "{c:?}");
    assert!(logged(&g, "[SHURIKEN] first throw held until Heart ends in 148ms"));
    assert!(logged(&g, "[SHURIKEN] first throw released at Heart's local end"));
    assert!(logged(&g, "[SHURIKEN] first throw aligned after Heart"));
    println!(
        "bs22: press +{} ms, Heart end and Shuriken +{} ms, request +{} ms, Leaves +{} ms (capture: +939 refused)",
        PRESS - HEART,
        end - HEART,
        wire - HEART,
        leaves - HEART
    );
    g.close(&mut r.dispatch).unwrap();
}

// Any press during Heart, from its first frames to its last, waits for
// Heart's own end. Heart is never cut, the throw starts on that tick and
// exactly one request goes out at the aligned boundary.
#[test]
fn every_mid_heart_press_starts_the_throw_on_hearts_own_end() {
    for variant in [150731u32, 150732] {
        for speed in [1.59f64, 2.25, 2.925] {
            for pick in 0..6 {
                let Some((mut r, g, mut c, end)) = heart(variant, speed, 10.) else { return; };
                let actual = r.host.kernel.core.action_snap().speed_real;
                let length = end - HEART;
                let opens = (1500. / actual).ceil() as u64;
                let offset = [20, opens - 30, opens + 5, length * 3 / 4, length - 40, length - 2][pick];
                let case = format!("Heart {variant} x{actual} pressed at +{offset}/{length} ms");
                press(&mut r, &mut c, variant, HEART + offset);
                advance_to(&mut r, end - 1, &mut c);
                let action = r.host.kernel.core.action_snap();
                assert!(action.in_action && action.last_stage_skill == variant, "{case}");
                assert!(starts(&c, 210100).is_empty(), "{case}: {c:?}");
                assert!(c.client_stages.is_empty() && c.client_ends.is_empty(), "{case}: {c:?}");
                advance_to(&mut r, end, &mut c);
                assert_eq!(c.client_ends, vec![(end, variant, 0)], "{case}");
                assert_eq!(stages(&c), vec![(end, 210112)], "{case}");
                advance_to(&mut r, end + 35, &mut c);
                assert_eq!(starts(&c, 210100), vec![end + 35], "{case}");
                feed_server_end(&mut r, end + 35 + 140, variant, 71, 0, &mut c);
                feed_server_stage(&mut r, end + 35 + RTT, 210112, 72, 0, 2.25, &mut c);
                advance_to(&mut r, end + 600, &mut c);
                assert_eq!(starts(&c, 210100), vec![end + 35], "{case}: no repeat");
                assert!(c.client_cannot.is_empty(), "{case}: {c:?}");
                g.close(&mut r.dispatch).unwrap();
            }
        }
    }
}

#[test]
fn server_heart_end_before_the_boundary_sends_the_held_throw_at_once() {
    // Server end 20 ms before the local end: the server is free, send on the end.
    // Server end 10 ms after it: release the deferred request on that packet.
    for (server_end, wire) in [(-20i64, 0u64), (10, 10)] {
        let Some((mut r, g, mut c, end)) = heart(150732, 2.925, 6.) else { return; };
        press(&mut r, &mut c, 150732, PRESS);
        feed_server_end(&mut r, (end as i64 + server_end) as u64, 150732, 71, 0, &mut c);
        advance_to(&mut r, end + 50, &mut c);
        assert_eq!(stages(&c), vec![(end, 210112)], "server end {server_end}");
        assert_eq!(starts(&c, 210100), vec![end + wire], "server end {server_end}");
        feed_server_stage(&mut r, end + wire + RTT, 210112, 72, 0, 2.25, &mut c);
        advance_to(&mut r, end + 700, &mut c);
        assert_eq!(starts(&c, 210100), vec![end + wire], "server end {server_end}");
        assert!(c.client_cannot.is_empty());
        g.close(&mut r.dispatch).unwrap();
    }
}

#[test]
fn a_late_server_heart_still_gets_one_bounded_recovery_and_keeps_the_leaves() {
    let Some((mut r, g, mut c, end)) = heart(150732, 2.925, 6.) else { return; };
    press(&mut r, &mut c, 150732, PRESS);
    feed_client_start(&mut r, PRESS + 40, 30800, false, &mut c);
    let wire = end + 35;
    // The server took 60 ms longer than projected and dropped the request.
    let late = wire + RTT + 60;
    feed_server_end(&mut r, late, 150732, 71, 0, &mut c);
    advance_to(&mut r, late + 40, &mut c);
    let sends = starts(&c, 210100);
    assert_eq!(sends.len(), 2, "{c:?}");
    assert_eq!(sends[0], wire);
    let retry = sends[1];
    assert!((late + 15..=late + 30).contains(&retry), "retry {retry} after {late}");
    assert!(starts(&c, 30800).is_empty());
    feed_server_stage(&mut r, retry + RTT, 210112, 72, 0, 2.25, &mut c);
    for (id, duration) in [(10154350, 5000), (10154460, 5000), (10154352, 1000)] {
        feed_server_buff(&mut r, retry + RTT + 26, id, duration, &mut c);
    }
    advance_to(&mut r, retry + 261, &mut c);
    assert!(starts(&c, 30800).is_empty(), "Leaves overtook the recovered throw");
    advance_to(&mut r, retry + 262, &mut c);
    assert_eq!(starts(&c, 30800), vec![retry + 262]);
    advance_to(&mut r, retry + 700, &mut c);
    assert_eq!(starts(&c, 210100), sends);
    assert_eq!(stages(&c), vec![(end, 210112), (retry + 262, 30840)]);
    assert!(c.client_cannot.is_empty(), "{c:?}");
    g.close(&mut r.dispatch).unwrap();
}

#[test]
fn a_held_throw_is_dropped_when_heart_is_cancelled_or_interrupted() {
    for reason in [
        "cancel",
        "death",
        "zone",
        "other-input",
        "disable",
        "reaction",
    ] {
        let Some((mut r, g, mut c, end)) = heart(150732, 2.925, 6.) else { return; };
        press(&mut r, &mut c, 150732, PRESS);
        feed_client_start(&mut r, PRESS + 40, 30800, false, &mut c);
        advance_to(&mut r, PRESS + 60, &mut c);
        match reason {
            "cancel" => {
                r.packet("C_CANCEL_SKILL", json!({"skill":150732,"type":1}), false);
            }
            "death" => {
                r.packet(
                    "S_CREATURE_LIFE",
                    json!({"gameId":111,"alive":false,"loc":loc_json()}),
                    false,
                );
            }
            "zone" => {
                r.packet("S_LOAD_TOPO", json!({"zone":301}), false);
            }
            "other-input" => {
                feed_client_start(&mut r, PRESS + 60, 80200, false, &mut c);
            }
            "disable" => r
                .host
                .kernel
                .settings
                .mutate(|s| s["enabled"] = json!(false)),
            _ => {
                r.packet(
                    "S_EACH_SKILL_RESULT",
                    json!({
                        "source": 222, "owner": 0, "target": 111, "templateId": 1000,
                        "skill": {"id": 1101, "type": 1, "npc": true, "huntingZoneId": 1},
                        "targeting": 0, "area": 0, "id": 900, "time": 0, "value": 100,
                        "type": 1, "noctEffect": 0, "crit": false, "stackExplode": false,
                        "superArmor": false, "superArmorId": 0, "hitCylinderId": 0,
                        "damageType": 1,
                        "reaction": {
                            "enable": true, "push": false, "air": false, "airChain": false,
                            "loc": loc_json(), "w": 1.0, "skill": {"id": 40100, "type": 2},
                            "stage": 0, "id": 700,
                            "animSeq": [{"duration": 1000, "xyRate": 1.0, "zRate": 1.0, "distance": 0.0}]
                        }
                    }),
                    false,
                );
            }
        }
        drain_emitted(&mut r, &mut c);
        advance_to(&mut r, end + 600, &mut c);
        assert!(starts(&c, 210100).is_empty(), "{reason}: {c:?}");
        assert!(starts(&c, 30800).is_empty(), "{reason}: {c:?}");
        assert!(
            c.client_stages.iter().all(|s| s.1 / 10000 != 21),
            "{reason}: {c:?}"
        );
        g.close(&mut r.dispatch).unwrap();
    }
}
