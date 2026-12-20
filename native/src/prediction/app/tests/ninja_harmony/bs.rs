//! bs.txt lines 70-282: Heart ends on the client, first Shuriken receives
//! no reply, then the server ends Heart normally. All times are virtual.
use super::*;

const SH: u64 = 1826; // local Heart + 826 ms (84,577 in the capture)
const WIRE: u64 = 1821 + 35; // 35 ms measured from local Heart end
const RETRY: u64 = WIRE + 156 + 3 + 20;
const END: u64 = SH + 180;

fn handoff(heart: u32) -> Option<(Rig, Arc<Graph>, TraceCounts)> {
    let (mut r, g) = ninja_harmony()?;
    let mut c = TraceCounts::default();
    seed_inner_harmony(&mut r, &mut c);
    r.host.kernel.ping.set_values(156., 3.);
    r.host.kernel.settings.mutate(|v| v["debug"] = json!(true));
    // 32058 speeds up Heart by 30%, Shuriken stays at 2.25.
    feed_server_buff(&mut r, 800, 32058, 6000, &mut c);
    advance_to(&mut r, 1000, &mut c);
    g.emulator
        .advance(&mut r.dispatch, heart, false, Some(0))
        .unwrap();
    pump_at(&mut r, 1000, &mut c);
    let speed = r.host.kernel.core.action_snap().speed_real;
    assert!((speed - 2.925).abs() < 0.0001, "Heart speed {speed}");
    feed_server_stage(&mut r, 1157, heart, 71, 0, 2.925, &mut c);
    advance_to(&mut r, 1821, &mut c);
    assert!(!r.host.kernel.core.action_snap().in_action);
    c = TraceCounts::default();
    feed_client_start(&mut r, 1824, 210100, false, &mut c);
    advance_to(&mut r, SH, &mut c);
    assert_eq!(c.client_stages[0].0, SH);
    assert!(starts(&c, 210100).is_empty());
    assert_eq!(r.host.kernel.core.action_snap().last_stage_skill, 210112);
    advance_to(&mut r, WIRE, &mut c);
    assert_eq!(starts(&c, 210100), vec![WIRE]);
    Some((r, g, c))
}

fn starts(c: &TraceCounts, skill: u32) -> Vec<u64> {
    c.outbound_starts
        .iter()
        .filter_map(|&(t, s, _)| (skill == s).then_some(t))
        .collect()
}

#[test]
fn silent_first_throw_recovers_once_and_keeps_the_leaves_press() {
    for heart in [150731, 150732] {
        let Some((mut r, g, mut c)) = handoff(heart) else { return; };
        feed_server_end(&mut r, END, heart, 71, 0, &mut c);
        feed_server_end(&mut r, END + 1, heart, 71, 0, &mut c);
        feed_client_start(&mut r, SH + 265, 30800, false, &mut c);
        let sends = starts(&c, 210100);
        assert_eq!(sends.len(), 2, "missing bounded recovery: {c:?}");
        let retry = sends[1];
        assert!((END + 15..=END + 50).contains(&retry));
        assert!(starts(&c, 30800).is_empty());
        feed_server_stage(&mut r, retry + 156, 210112, 72, 0, 2.25, &mut c);
        for (id, duration) in [(10154350, 5000), (10154460, 5000), (10154352, 1000)] {
            feed_server_buff(&mut r, retry + 182, id, duration, &mut c);
        }
        advance_to(&mut r, retry + 261, &mut c);
        assert!(
            starts(&c, 30800).is_empty(),
            "Leaves overtook recovered cast"
        );
        advance_to(&mut r, retry + 264, &mut c);
        assert_eq!(starts(&c, 30800), vec![retry + 262]);
        feed_server_end(&mut r, retry + 417, 210112, 72, 4, &mut c);
        feed_server_stage(&mut r, retry + 418, 30840, 73, 0, 2.25, &mut c);
        advance_to(&mut r, SH + 900, &mut c);
        assert_eq!(starts(&c, 210100), sends);
        assert_eq!(starts(&c, 30800), vec![retry + 262]);
        assert_eq!(
            c.client_stages.iter().map(|s| s.1).collect::<Vec<_>>(),
            vec![210112, 30840]
        );
        assert!(c.client_cannot.is_empty());
        println!("Heart {heart}: first local stage t={SH}, send t={WIRE}, recovery +{} ms, held Leaves sent +{} ms, one stage each",retry-SH,retry-SH+262);
        g.close(&mut r.dispatch).unwrap();
    }
}

#[test]
fn ordinary_confirmation_after_natural_end_is_not_retried() {
    let Some((mut r, g, mut c)) = handoff(150732) else { return; };
    feed_server_end(&mut r, END, 150732, 71, 0, &mut c);
    feed_server_stage(&mut r, END + 8, 210112, 72, 0, 2.25, &mut c);
    feed_server_buff(&mut r, END + 30, 10154352, 1000, &mut c);
    feed_client_start(&mut r, SH + 265, 30800, false, &mut c);
    advance_to(&mut r, SH + 680, &mut c);
    assert_eq!(starts(&c, 210100), vec![WIRE]);
    assert_eq!(starts(&c, 30800), vec![WIRE + 262]);
    g.close(&mut r.dispatch).unwrap();
}

#[test]
fn first_throw_recovery_requires_matching_end_and_live_unanswered_owner() {
    for reason in [
        "ongoing",
        "other-id",
        "interrupted",
        "cooldown",
        "buff",
        "denied",
        "cancel",
        "off",
        "death",
        "zone",
        "other-input",
        "late",
        "different-stage",
    ] {
        let Some((mut r, g, mut c)) = handoff(150732) else { return; };
        match reason {
            "ongoing" => {}
            "late" => {
                feed_server_end(&mut r, SH + 500, 150732, 71, 0, &mut c);
            }
            "other-id" => {
                feed_server_end(&mut r, END, 150732, 90, 0, &mut c);
            }
            "interrupted" => {
                feed_server_end(&mut r, END, 150732, 71, 4, &mut c);
            }
            _ => {
                feed_server_end(&mut r, END, 150732, 71, 0, &mut c);
                advance_to(&mut r, END + 5, &mut c);
                match reason {
                    "cooldown" => {
                        feed_server_cd(&mut r, END + 5, 210100, 18168, &mut c);
                    }
                    "buff" => feed_server_buff(&mut r, END + 5, 10154350, 5000, &mut c),
                    "denied" => {
                        r.packet("S_CANNOT_START_SKILL", json!({"skill":210100}), false);
                    }
                    "cancel" => {
                        r.packet("C_CANCEL_SKILL", json!({"skill":210100,"type":1}), false);
                    }
                    "off" => r
                        .host
                        .kernel
                        .settings
                        .mutate(|v| v["enabled"] = json!(false)),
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
                    "different-stage" => {
                        feed_server_stage(&mut r, END + 5, 210113, 73, 0, 2.25, &mut c);
                    }
                    _ => {
                        feed_client_start(&mut r, END + 5, 80200, false, &mut c);
                    }
                }
            }
        }
        advance_to(&mut r, SH + 910, &mut c);
        assert_eq!(starts(&c, 210100), vec![WIRE], "{reason}: {c:?}");
        g.close(&mut r.dispatch).unwrap();
    }
}

#[test]
fn no_reply_to_either_send_never_invents_leaves_or_repeats_forever() {
    let Some((mut r, g, mut c)) = handoff(150732) else { return; };
    feed_server_end(&mut r, END, 150732, 71, 0, &mut c);
    for age in [265, 472, 680] {
        feed_client_start(&mut r, SH + age, 30800, false, &mut c);
    }
    advance_to(&mut r, SH + 1600, &mut c);
    assert_eq!(starts(&c, 210100).len(), 2);
    assert!(starts(&c, 30800).is_empty());
    assert!(!r.host.kernel.core.is_on_cooldown(30840, None).unwrap());
    assert_eq!(c.client_stages.len(), 1);
    g.close(&mut r.dispatch).unwrap();
}

#[test]
fn a_leaves_press_before_recovery_keeps_its_owner_after_the_local_end() {
    let Some((mut r, g, mut c)) = handoff(150732) else { return; };
    feed_client_start(&mut r, SH + 95, 30800, false, &mut c);
    feed_server_end(&mut r, END, 150732, 71, 0, &mut c);
    feed_server_stage(&mut r, SH + 356, 210112, 72, 0, 2.25, &mut c);
    feed_server_buff(&mut r, SH + 382, 10154352, 1000, &mut c);
    feed_client_start(&mut r, SH + 453, 30800, false, &mut c);
    advance_to(&mut r, RETRY + 261, &mut c);
    assert!(starts(&c, 30800).is_empty());
    advance_to(&mut r, RETRY + 270, &mut c);
    assert_eq!(starts(&c, 30800), vec![RETRY + 262]);
    assert_eq!(starts(&c, 210100), vec![WIRE, RETRY]);
    assert!(g
        .emulator
        .helpers_for_graph()
        .unwrap()
        .log
        .lines()
        .iter()
        .any(|line| line.contains("[SHURIKEN] first throw retry")));
    g.close(&mut r.dispatch).unwrap();
}

// bs2.txt: a physical R edge at natural end, 5 ms until the client request,
// then a 178 ms gap before the matching real Heart end. Reuse the real
// two-speed transition (2.925 -> 2.25), not the previous idle combo tests.
fn bs2_input(age: u64, ended: bool) -> Option<(Rig, Arc<Graph>, TraceCounts)> {
    let (mut r, g) = ninja_harmony()?;
    let mut c = TraceCounts::default();
    seed_inner_harmony(&mut r, &mut c);
    r.host.kernel.ping.set_values(155., 2.);
    r.host.kernel.settings.mutate(|v| v["debug"] = json!(true));
    feed_server_buff(&mut r, 800, 32058, 6000, &mut c);
    advance_to(&mut r, 1000, &mut c);
    g.emulator
        .advance(&mut r.dispatch, 150732, false, Some(0))
        .unwrap();
    pump_at(&mut r, 1000, &mut c);
    feed_server_stage(&mut r, 1156, 150732, 71, 0, 2.925, &mut c);
    if ended {
        feed_server_end(&mut r, 1822, 150732, 71, 0, &mut c);
    }
    c = TraceCounts::default();
    feed_client_start(&mut r, 1821 + age, 210100, false, &mut c);
    Some((r, g, c))
}

#[test]
fn bs2_local_throw_is_immediate_and_single_send_clears_observed_heart_tail() {
    let Some((mut r, g, mut c)) = bs2_input(5, false) else { return; };
    assert_eq!(
        c.client_stages
            .iter()
            .map(|s| (s.0, s.1))
            .collect::<Vec<_>>(),
        vec![(1826, 210112)]
    );
    // Project acceptance using the 155 ms Shuriken RTT and the recorded
    // server end. The old send projected 23 ms before that end.
    let end = 1826 + 178;
    feed_client_start(&mut r, 1834, 210100, false, &mut c);
    advance_to(&mut r, 1870, &mut c);
    let sent = starts(&c, 210100);
    assert_eq!(sent.len(), 1);
    let wire = sent[0];
    assert!(
        wire + 155 >= end,
        "first send projects {} ms before Heart finishes",
        end - (wire + 155)
    );
    assert!(
        wire <= 1826 + 35,
        "wire adjustment exceeded one small boundary window"
    );
    feed_server_end(&mut r, end, 150732, 71, 0, &mut c);
    feed_server_stage(&mut r, wire + 155, 210112, 72, 0, 2.25, &mut c);
    feed_server_buff(&mut r, wire + 182, 10154350, 5000, &mut c);
    feed_server_buff(&mut r, wire + 184, 10154352, 1000, &mut c);
    feed_client_start(&mut r, 1826 + 269, 30800, false, &mut c);
    advance_to(&mut r, wire + 261, &mut c);
    assert!(starts(&c, 30800).is_empty());
    advance_to(&mut r, wire + 264, &mut c);
    assert_eq!(starts(&c, 30800), vec![wire + 262]);
    feed_server_end(&mut r, wire + 417, 210112, 72, 4, &mut c);
    feed_server_stage(&mut r, wire + 418, 30840, 73, 0, 2.25, &mut c);
    advance_to(&mut r, 2826, &mut c);
    assert_eq!(starts(&c, 210100), vec![wire]);
    assert_eq!(
        c.client_stages.iter().map(|s| s.1).collect::<Vec<_>>(),
        vec![210112, 30840]
    );
    assert!(c.client_cannot.is_empty());
    println!("bs2: local +0, wire +{}, modeled confirmation +{}, Leaves +{}, {} ms before local Shuriken end",wire-1826,wire+155-1826,wire+262-1826,1826+452-(wire+262));
    g.close(&mut r.dispatch).unwrap();
}

#[test]
fn bs2_server_end_during_alignment_releases_once_and_disarms_timer() {
    let Some((mut r, g, mut c)) = bs2_input(5, false) else { return; };
    assert!(starts(&c, 210100).is_empty());
    feed_server_end(&mut r, 1836, 150732, 71, 0, &mut c);
    assert_eq!(starts(&c, 210100), vec![1836]);
    feed_server_end(&mut r, 1838, 150732, 71, 0, &mut c);
    advance_to(&mut r, 2300, &mut c);
    assert_eq!(starts(&c, 210100), vec![1836]);
    assert_eq!(c.client_stages.len(), 1);
    g.close(&mut r.dispatch).unwrap();
}

#[test]
fn bs2_repeats_keep_original_deadline_and_followup() {
    for age in [5, 12, 25, 34, 35, 36, 55] {
        let Some((mut r, g, mut c)) = bs2_input(age, false) else { return; };
        let input = 1821 + age;
        let wire = input.max(1856);
        assert_eq!(c.client_stages[0].0, input);
        feed_client_start(&mut r, input + 1, 210100, false, &mut c);
        feed_client_start(&mut r, input + 3, 30800, false, &mut c);
        feed_client_start(&mut r, input + 6, 210100, false, &mut c);
        feed_server_end(&mut r, 2004, 150732, 71, 0, &mut c);
        feed_server_stage(&mut r, wire + 155, 210112, 72, 0, 2.25, &mut c);
        feed_server_buff(&mut r, wire + 184, 10154352, 1000, &mut c);
        advance_to(&mut r, wire + 450, &mut c);
        assert_eq!(starts(&c, 210100), vec![wire], "offset {age}");
        assert_eq!(starts(&c, 30800), vec![wire + 262], "offset {age}");
        assert_eq!(c.client_stages.len(), 2);
        assert!(c.client_cannot.is_empty());
        g.close(&mut r.dispatch).unwrap();
    }
}

#[test]
fn bs2_patient_input_and_already_ended_heart_do_not_wait() {
    for (age, ended) in [(5, true), (50, false), (120, false)] {
        let Some((mut r, g, c)) = bs2_input(age, ended) else { return; };
        assert_eq!(starts(&c, 210100), vec![1821 + age]);
        assert_eq!(c.client_stages[0].0, 1821 + age);
        g.close(&mut r.dispatch).unwrap();
    }
}

#[test]
fn bs2_no_stale_wire_send_after_cancellation_or_confirmation() {
    for reason in [
        "cancel",
        "death",
        "zone",
        "interrupted",
        "stage",
        "cooldown",
        "other",
        "off",
    ] {
        let Some((mut r, g, mut c)) = bs2_input(5, false) else { return; };
        advance_to(&mut r, 1830, &mut c);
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
                r.packet("S_LOAD_TOPO", json!({"zone":301}), false);
            }
            "interrupted" => {
                feed_server_end(&mut r, 1830, 150732, 71, 6, &mut c);
            }
            "stage" => {
                feed_server_stage(&mut r, 1830, 210112, 72, 0, 2.25, &mut c);
            }
            "cooldown" => {
                feed_server_cd(&mut r, 1830, 210100, 18168, &mut c);
            }
            "other" => {
                feed_client_start(&mut r, 1830, 80200, false, &mut c);
            }
            _ => r
                .host
                .kernel
                .settings
                .mutate(|s| s["enabled"] = json!(false)),
        }
        advance_to(&mut r, 2450, &mut c);
        assert!(starts(&c, 210100).is_empty(), "{reason}: {c:?}");
        g.close(&mut r.dispatch).unwrap();
    }
}
