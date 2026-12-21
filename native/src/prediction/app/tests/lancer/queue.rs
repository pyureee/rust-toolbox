use super::*;
fn lancer_with_bonus(bonus: u32) -> Option<(Rig, Arc<Graph>)> {
    lancer_with_speed(bonus, false)
}
fn opener(r: &mut Rig, skill: u32) -> u64 {
    start(r, skill);
    tick(r, 550);
    let a = r.host.kernel.core.action_snap();
    assert_eq!(a.last_stage_skill, skill + 30);
    let when = (a.last_stage_time - 1700000001000.
        + r.host.kernel.tables.info(skill + 30).unwrap()["lastHit"]
            .as_f64()
            .unwrap()
            / a.speed_real
        + 10.)
        .ceil() as u64;
    outgoing(r);
    when
}
fn cannot_count(r: &mut Rig) -> usize {
    let opcode = r.dispatch.opcode_for_name("S_CANNOT_START_SKILL").unwrap();
    r.dispatch
        .emitted_packets
        .iter()
        .filter(|p| !p.outgoing && u16::from_le_bytes([p.data[2], p.data[3]]) == opcode)
        .count()
}

fn pending(g: &Graph) -> Option<u32> {
    g.emulator.helpers_for_graph().unwrap().lancer.snapshot()["pending"]["mainId"]
        .as_u64()
        .map(|v| v as u32)
}
#[test]
fn ready_main_chains_before_source_ends() {
    for (main, setup, end) in [
        (131100, 181100, 610),
        (251000, 181100, 610),
        (30200, 50101, 851),
    ] {
        for left in [50, 5] {
            let Some((mut r, g)) = lancer_with_bonus(0) else { return; };
            start(&mut r, main);
            tick(&mut r, 80);
            stage(&mut r, setup, 77);
            r.packet(
                "S_START_COOLTIME_SKILL",
                json!({"skill":main,"cooldown":end-left-80}),
                false,
            );
            tick(&mut r, end);
            assert!(!r.host.kernel.core.is_on_cooldown_base(main / 10000));
            let sent = outgoing(&mut r).iter().any(|p| p.0 == main);
            assert!(sent, "main {main} missed window with {left}ms remaining");
            assert_eq!(current(&r), Some(main + 30));
            g.close(&mut r.dispatch).unwrap();
        }
    }
}
#[test]
fn repeat_of_source_preserves_followup() {
    for (from, to) in [(30200, 131100), (131100, 251000), (131100, 30200)] {
        for repeat in [false, true] {
            let Some((mut r, g)) = lancer_with_bonus(0) else { return; };
            let gate = opener(&mut r, from);
            confirmed_on_time(&r);
            stage(&mut r, from + 30, 74);
            tick(&mut r, gate - 100);
            start(&mut r, to);
            tick(&mut r, gate - 50);
            if repeat {
                start(&mut r, from);
            }
            tick(&mut r, gate + 610);
            let sent = outgoing(&mut r).iter().any(|p| p.0 == to);

            assert!(sent, "lost {from} -> {to} repeat={repeat}");
            g.close(&mut r.dispatch).unwrap();
        }
    }
}
#[test]
fn entry_inherits_the_input_before_block() {
    for bonus in [0, 45, 80] {
        for wait in [100, 200, 243] {
            let Some((mut r, g)) = lancer_with_bonus(bonus) else { return; };
            let gate = opener(&mut r, 30200);
            stage(&mut r, 30230, 74);
            let t = gate - wait;
            for at in [t - 20, t - 10, t] {
                tick(&mut r, at);
                start(&mut r, 131100);
            }
            for i in t + 1..=gate + 390 {
                r.advance(i);
                if i < gate {
                    assert_eq!(current(&r), Some(30230));
                }
            }
            let sent = outgoing(&mut r).iter().any(|p| p.0 == 131100);

            assert!(sent, "lost after {wait} ms at bonus {bonus}");
            g.close(&mut r.dispatch).unwrap();
        }
    }
}
#[test]
fn manual_guard_survives_preparatory_block_collision() {
    for delta in [-1i64, 0, 1, 2, 5, 8, 10, 15, 20, 30] {
        for cancel_key in [false, true] {
            let Some((mut r, g)) = lancer_with_bonus(0) else { return; };
            start(&mut r, 50101);
            tick(&mut r, 110);
            stage(&mut r, 50101, 77);
            outgoing(&mut r);
            tick(&mut r, 649);
            if delta >= 0 {
                start(&mut r, 251000);
                tick(&mut r, 649 + delta as u64);
            }
            if cancel_key {
                g.emulator
                    .helpers_for_graph()
                    .unwrap()
                    .lancer
                    .hotkey(&r.host, &mut r.dispatch, "cancel")
                    .unwrap();
            }
            block(&mut r, true);
            let fail = cannot_count(&mut r);
            tick(&mut r, 805);
            let sent = outgoing(&mut r);

            assert_eq!(fail, 0, "refused at {delta}ms, hotkey={cancel_key}");
            assert!(sent.iter().filter(|p| **p == (20200, Some(true))).count() <= 2);
            assert_eq!(current(&r), Some(20200), "no held guard at {delta}ms");
            assert_eq!(sent.last(), Some(&(20200, Some(true))));
            // The entry left with its block. Its main must not follow.
            assert!(!sent.iter().any(|(skill, _)| ![2, 18].contains(&(*skill / 10000))));
            block(&mut r, false);
            tick(&mut r, 840);
            assert_eq!(outgoing(&mut r), vec![(20200, Some(false))]);
            assert_eq!(current(&r), None);
            g.close(&mut r.dispatch).unwrap();
        }
    }
}

#[test]
fn interrupted_after_queuing_drops_only_the_stale_attempt() {
    for (main, setup, t) in [
        (131100, 181100, 165),
        (251000, 181100, 165),
        (30200, 50101, 420),
    ] {
        let Some((mut r, g)) = lancer() else { return; };
        start(&mut r, main);
        tick(&mut r, 80);
        stage(&mut r, setup, 77);
        tick(&mut r, t);
        assert_eq!(pending(&g), Some(main));
        outgoing(&mut r);
        r.packet(
            "S_ACTION_END",
            json!({"gameId":111,"id":77,"skill":setup,"type":9}),
            false,
        );
        tick(&mut r, t + 10);
        assert_eq!(pending(&g), None);
        assert!(outgoing(&mut r).is_empty());
        start(&mut r, main);
        tick(&mut r, t + 50);
        assert!(!outgoing(&mut r).is_empty(), "fresh {main} was ignored");
        g.close(&mut r.dispatch).unwrap();
    }
}

#[test]
fn repeat_stream_during_block_and_opener_preserves_next_cast() {
    for (from, to) in [(30200, 131100), (131100, 251000), (131100, 30200)] {
        let Some((mut r, g)) = lancer() else { return; };
        let gate = opener(&mut r, from);
        confirmed_on_time(&r);
        stage(&mut r, from + 30, 74);
        tick(&mut r, gate - 80);
        start(&mut r, to);
        for i in gate - 79..=gate + 600 {
            r.advance(i);
            if current(&r) == Some(to + 30) {
                break;
            }
            start(&mut r, from);
        }
        assert_eq!(current(&r), Some(to + 30), "repeated {from} replaced {to}");
        g.close(&mut r.dispatch).unwrap();
    }
}

#[test]
fn rapid_manual_release_cannot_be_discarded_with_generated_release() {
    for delta in 0..=30 {
        let Some((mut r, g)) = lancer() else { return; };
        start(&mut r, 50101);
        tick(&mut r, 110);
        stage(&mut r, 50101, 77);
        outgoing(&mut r);
        tick(&mut r, 649);
        start(&mut r, 251000);
        tick(&mut r, 649 + delta);
        block(&mut r, true);
        tick(&mut r, 650 + delta);
        block(&mut r, false);
        tick(&mut r, 805);
        let sent = outgoing(&mut r);
        assert_ne!(current(&r), Some(20200), "stuck guard at {delta}: {sent:?}");
        assert_eq!(
            sent.first(),
            Some(&(20200, Some(true))),
            "{delta}: {sent:?}"
        );
        assert_eq!(
            sent.last(),
            Some(&(20200, Some(false))),
            "{delta}: {sent:?}"
        );
        g.close(&mut r.dispatch).unwrap();
    }
}

#[test]
fn manual_press_wins_over_both_onslaught_timers() {
    for delta in 0..=15 {
        let Some((mut r, g)) = lancer() else { return; };
        let gate = opener(&mut r, 30200);
        tick(&mut r, gate - 100);
        start(&mut r, 131100);
        tick(&mut r, gate + delta);
        block(&mut r, true);
        tick(&mut r, gate + 100);
        assert_eq!(current(&r), Some(20200), "manual guard lost at {delta}");
        assert_eq!(outgoing(&mut r).last(), Some(&(20200, Some(true))));
        block(&mut r, false);
        tick(&mut r, gate + 125);
        assert_eq!(outgoing(&mut r), vec![(20200, Some(false))]);
        g.close(&mut r.dispatch).unwrap();
    }
}

#[test]
fn delayed_block_and_fast_combos_survive_a_late_key_without_replies() {
    for bonus in [0, 45, 80] {
        for (from, to) in [(30200, 131100), (131100, 251000), (131100, 30200)] {
            let Some((mut r, g)) = lancer_with_bonus(bonus) else { return; };
            for _ in 0..30 {
                r.host.kernel.ping.add_result(280.);
            }
            let gate = opener(&mut r, from);
            // Add local input delay after the source starts, so even
            // the guard cannot complete inside the remaining seven ms.
            r.host.kernel.settings.mutate(|s| s["delay"] = json!(12));
            tick(&mut r, gate - 243);
            start(&mut r, to);
            tick(&mut r, gate - 1);
            assert_eq!(current(&r), Some(from + 30));
            tick(&mut r, gate + 7);
            assert_eq!(pending(&g), Some(to), "{from} -> {to} at {bonus}");
            let mut last = None;
            for t in gate + 8..=gate + 650 {
                r.advance(t);
                last = current(&r).or(last);
            }
            let events = outgoing(&mut r);
            assert_eq!(
                last,
                Some(to + 30),
                "{from} -> {to} at {bonus}: {events:?}"
            );
            let blocks: Vec<_> = events.into_iter().filter(|p| p.0 == 20200).collect();
            if to == 251000 {
                assert!(blocks.is_empty());
            } else {
                assert_eq!(blocks, vec![(20200, Some(true)), (20200, Some(false))]);
            }
            g.close(&mut r.dispatch).unwrap();
        }
    }
}

#[test]
fn canceled_handoff_cannot_send_its_entry_or_main_later() {
    for delta in [1, 6, 13, 20, 25, 45] {
        let Some((mut r, g)) = lancer() else { return; };
        let gate = opener(&mut r, 30200);
        tick(&mut r, gate - 243);
        start(&mut r, 131100);
        tick(&mut r, gate + delta);
        block(&mut r, true);
        tick(&mut r, gate + 400);
        assert_eq!(pending(&g), None);
        assert!(!outgoing(&mut r).iter().any(|p| p.0 == 131100));
        g.close(&mut r.dispatch).unwrap();
    }
}

#[test]
fn player_can_redirect_a_buffered_followup_to_a_different_skill() {
    let Some((mut r, g)) = lancer() else { return; };
    let gate = opener(&mut r, 30200);
    tick(&mut r, gate - 180);
    start(&mut r, 131100);
    tick(&mut r, gate - 120);
    start(&mut r, 30200);
    tick(&mut r, gate - 60);
    start(&mut r, 251000);
    tick(&mut r, gate + 380);
    assert_eq!(current(&r), Some(251030));
    assert!(!outgoing(&mut r).iter().any(|p| p.0 == 131100));
    g.close(&mut r.dispatch).unwrap();
}
