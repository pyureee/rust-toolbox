//! Hidden blocks, repeats and refusals.
use super::*;

fn end(rig: &mut Rig, skill: u32, server: u32) -> bool {
    rig.packet(
        "S_ACTION_END",
        json!({"gameId":111,"id":server,"skill":skill,"type":0,"loc":{"x":1,"y":2,"z":3},"w":1}),
        false,
    )
    .is_some()
}
/// Debilitate, confirmed by the server and far enough in to be cancelled.
fn debilitate(rig: &mut Rig) {
    start(rig, 100300);
    tick(rig, 40);
    stage(rig, 100300, 70);
    tick(rig, 715);
    assert_eq!(current(rig), Some(100300));
    outgoing(rig);
}
/// Spring Attack, confirmed and then ended by its auto block.
fn blocked_spring(rig: &mut Rig) -> u64 {
    start(rig, 131100);
    tick(rig, 40);
    stage(rig, 181100, 71);
    tick(rig, 235);
    assert_eq!(current(rig), Some(131130));
    stage(rig, 131130, 72);
    let at = auto_block(rig, 1300).expect("auto-block never started");
    outgoing(rig);
    at
}
const ENTRY: [(u32, Option<bool>); 3] =
    [(20200, Some(true)), (20200, Some(false)), (181100, None)];
const BASH: [(u32, Option<bool>); 3] =
    [(20200, Some(true)), (20200, Some(false)), (50101, None)];

#[test]
fn block_and_entry_leave_in_one_tick_without_a_visible_guard() {
    for jitter in [0., 60.] {
        let Some((mut rig, graph)) = lancer() else { return; };
        for i in 0..30 {
            rig.host.kernel.ping.add_result(if i % 2 == 0 { 60. + jitter } else { 60. });
        }
        debilitate(&mut rig);
        start(&mut rig, 30200);
        assert_eq!(outgoing(&mut rig), BASH, "jitter={jitter}");
        assert_eq!(current(&rig), Some(50101));
        // The server's own copy of the guard stays invisible.
        stage(&mut rig, 20200, 80);
        assert!(!end(&mut rig, 20200, 80));
        stage(&mut rig, 50101, 81);
        for t in 716..=1265 {
            rig.advance(t);
            assert_ne!(current(&rig), Some(20200));
        }
        assert_eq!(current(&rig), Some(30230));
        graph.close(&mut rig.dispatch).unwrap();
    }
}

#[test]
fn refused_block_is_repeated_with_its_entry_and_only_a_few_times() {
    let Some((mut rig, graph)) = lancer() else { return; };
    debilitate(&mut rig);
    start(&mut rig, 30200);
    assert_eq!(outgoing(&mut rig), BASH);
    for round in 0..6 {
        let shown = rig
            .packet("S_CANNOT_START_SKILL", json!({"skill":20200}), false)
            .is_some();
        if round < 4 {
            assert!(!shown, "refusal {round} reached the client");
            assert_eq!(outgoing(&mut rig), BASH, "round {round}");
        } else {
            assert!(!outgoing(&mut rig).iter().any(|p| p.0 == 20200));
        }
        assert_eq!(current(&rig), Some(50101));
    }
    graph.close(&mut rig.dispatch).unwrap();
}

#[test]
fn main_waits_for_a_refused_entry_and_follows_once_it_is_accepted() {
    let Some((mut rig, graph)) = lancer() else { return; };
    start(&mut rig, 131100);
    tick(&mut rig, 60);
    assert!(
        rig.packet("S_CANNOT_START_SKILL", json!({"skill":181100}), false)
            .is_none(),
        "a refusal that is being retried must not reach the client"
    );
    tick(&mut rig, 260);
    assert_eq!(current(&rig), Some(131130), "the player sees no delay");
    assert!(
        !outgoing(&mut rig).iter().any(|p| p.0 == 131100),
        "Spring before its entry would be the slow cast"
    );
    stage(&mut rig, 181100, 71);
    tick(&mut rig, 280);
    let sent = outgoing(&mut rig);
    assert!(sent.contains(&(131100, None)), "{sent:?}");
    assert!(!sent.contains(&(181100, None)), "{sent:?}");
    stage(&mut rig, 131130, 72);
    outgoing(&mut rig);
    tick(&mut rig, 500);
    assert!(outgoing(&mut rig).is_empty(), "repeats end with the answer");
    // Copies that were still on their way are refused by cooldown.
    assert!(rig
        .packet("S_CANNOT_START_SKILL", json!({"skill":131100}), false)
        .is_none());
    assert_eq!(current(&rig), Some(131130));
    graph.close(&mut rig.dispatch).unwrap();
}

#[test]
fn auto_block_is_only_sent_when_something_needs_it() {
    let Some((mut rig, graph)) = lancer() else { return; };
    let at = blocked_spring(&mut rig);
    tick(&mut rig, at + 100);
    assert!(outgoing(&mut rig).is_empty(), "idle must cost no block");
    assert_eq!(next_cast(&mut rig), BLOCKED);
    graph.close(&mut rig.dispatch).unwrap();

    // The server finished the skill by itself.
    let Some((mut rig, graph)) = lancer() else { return; };
    blocked_spring(&mut rig);
    end(&mut rig, 131130, 72);
    assert_eq!(next_cast(&mut rig), vec![(210400, None)]);
    graph.close(&mut rig.dispatch).unwrap();

    // Backstep cancels on its own.
    let Some((mut rig, graph)) = lancer() else { return; };
    let at = blocked_spring(&mut rig);
    start(&mut rig, 260100);
    tick(&mut rig, at + 60);
    assert!(!outgoing(&mut rig).iter().any(|p| p.0 == 20200));
    graph.close(&mut rig.dispatch).unwrap();

    // Not enough stamina for the block. The cast still goes out.
    let Some((mut rig, graph)) = lancer() else { return; };
    blocked_spring(&mut rig);
    rig.packet(
        "S_PLAYER_STAT_UPDATE",
        json!({"stamina":30,"attackSpeed":100,"attackSpeedBonus":0}),
        false,
    );
    assert_eq!(next_cast(&mut rig), vec![(210400, None)]);
    graph.close(&mut rig.dispatch).unwrap();
}

#[test]
fn walking_away_settles_the_auto_block_once() {
    let Some((mut rig, graph)) = lancer() else { return; };
    blocked_spring(&mut rig);
    let step = |rig: &mut Rig, kind: u32| {
        rig.packet(
            "C_PLAYER_LOCATION",
            json!({"loc":{"x":1,"y":2,"z":3},"w":1,"lookDirection":1,"dest":{"x":9,"y":2,"z":3},"type":kind,"jumpDistance":0,"inShuttle":false,"time":1}),
            false,
        );
        outgoing(rig)
    };
    assert!(step(&mut rig, 7).is_empty(), "standing still");
    assert_eq!(step(&mut rig, 0), BLOCKED[..2]);
    assert!(step(&mut rig, 0).is_empty());
    assert_eq!(next_cast(&mut rig), vec![(210400, None)]);
    graph.close(&mut rig.dispatch).unwrap();
}

#[test]
fn unanswered_barrage_never_turns_into_its_second_hit() {
    let Some((mut rig, graph)) = lancer() else { return; };
    start(&mut rig, 181100);
    tick(&mut rig, 160);
    let early = outgoing(&mut rig).len();
    assert!(early > 5, "only {early} copies");
    tick(&mut rig, 600);
    assert!(outgoing(&mut rig).is_empty());
    // A refusal proves nothing started, so copies may go out again.
    reject(&mut rig, 181100);
    tick(&mut rig, 640);
    let again = outgoing(&mut rig);
    graph.close(&mut rig.dispatch).unwrap();
    assert!(again.iter().all(|p| *p == (181100, None)), "{again:?}");
}

#[test]
fn early_press_is_held_for_the_whole_onslaught() {
    for early in [300, 900, 2000] {
        let Some((mut rig, graph)) = lancer() else { return; };
        start(&mut rig, 30200);
        tick(&mut rig, 60);
        stage(&mut rig, 50101, 71);
        tick(&mut rig, 550);
        assert_eq!(current(&rig), Some(30230));
        stage(&mut rig, 30230, 72);
        let action = rig.host.kernel.core.action_snap();
        let hit = rig.host.kernel.tables.info(30230).unwrap()["lastHit"]
            .as_f64()
            .unwrap();
        let gate = (action.last_stage_time - 1700000001000. + hit / action.speed_real + 10.)
            .ceil() as u64;
        tick(&mut rig, gate - early);
        start(&mut rig, 131100);
        outgoing(&mut rig);
        tick(&mut rig, gate - 1);
        assert_eq!(current(&rig), Some(30230), "clipped with {early} ms left");
        assert!(outgoing(&mut rig).is_empty());
        tick(&mut rig, gate + 400);
        assert_eq!(current(&rig), Some(131130), "lost with {early} ms left");
        assert_eq!(outgoing(&mut rig)[..3], ENTRY);
        graph.close(&mut rig.dispatch).unwrap();
    }
}

#[test]
fn turning_the_module_off_or_dying_stops_every_repeat() {
    for off in [false, true] {
        let Some((mut rig, graph)) = lancer() else { return; };
        start(&mut rig, 131100);
        tick(&mut rig, 25);
        outgoing(&mut rig);
        if off {
            rig.host.kernel.settings.mutate(|s| s["enabled"] = json!(false));
            graph
                .handle_enabled_transition(&mut rig.dispatch, true, false)
                .unwrap();
        } else {
            rig.packet(
                "S_CREATURE_LIFE",
                json!({"gameId":111,"alive":false,"loc":{"x":1,"y":2,"z":3}}),
                false,
            );
        }
        outgoing(&mut rig);
        tick(&mut rig, 900);
        assert!(outgoing(&mut rig).is_empty(), "off={off}");
        graph.close(&mut rig.dispatch).unwrap();
    }
}
