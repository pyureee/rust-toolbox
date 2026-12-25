//! Impact Bomb (53200) turns into its chained version (50930 -> 53230) when it is pressed again. The
//! server takes both, so the second press may not get through once the first one is on cooldown.
use super::*;

const BOMB: u32 = 53200;
/// As in a recorded fight.
const COOLDOWN: u64 = 6684;
/// The cooldown starts this long after the press.
const STARTS: u64 = 146;

fn ninja(ping: u64) -> Option<(Rig, Arc<Graph>, TraceCounts)> {
    let (mut rig, graph) = ninja_harmony()?;
    rig.host.kernel.ping.set_values(ping as f64, ping as f64 / 15.);
    rig.packet(
        "S_PLAYER_STAT_UPDATE",
        json!({"hp": 100, "maxHp": 100, "mp": 5000, "maxMp": 5000, "stamina": 5000, "attackSpeed": 105, "attackSpeedBonus": 87}),
        false,
    );
    rig.packet("S_USER_STATUS", json!({"gameId": 111, "status": 1}), false);
    rig.dispatch.emitted_packets.clear();
    Some((rig, graph, TraceCounts::default()))
}
/// Returns whether the game is told about it.
fn answer(rig: &mut Rig, t: u64, counts: &mut TraceCounts) -> bool {
    advance_to(rig, t, counts);
    let told = rig.packet("S_START_COOLTIME_SKILL", json!({"skill": BOMB, "cooldown": COOLDOWN}), false);
    pump_at(rig, t, counts);
    told.is_some()
}
fn bombs(counts: &TraceCounts) -> Vec<u32> {
    let stages = counts.client_stages.iter().map(|stage| stage.1);
    stages.chain(counts.client_arrows.iter().map(|arrow| arrow.1)).filter(|skill| skill / 10000 == 5).collect()
}

#[test]
fn a_second_press_does_not_cast_it_twice() {
    for ping in [250, 147, 50, 14, 5] {
        let Some((mut rig, graph, mut counts)) = ninja(ping) else { return };
        feed_client_start(&mut rig, 1000, BOMB, false, &mut counts);
        // The key is held: the game sends it until it knows about the cooldown.
        for t in (1000 + STARTS..1000 + STARTS + ping).step_by(5) {
            assert!(!feed_client_start(&mut rig, t, BOMB, false, &mut counts), "ping {ping} at {t}");
        }
        assert_eq!(bombs(&counts), [BOMB], "ping {ping}");
        assert_eq!(counts.client_cannot.first().map(|cannot| cannot.1), Some(BOMB), "The game waits for a reply");
        assert!(answer(&mut rig, 1000 + STARTS + ping, &mut counts), "The first one shows the number of the server");
        assert_eq!(bombs(&counts), [BOMB], "ping {ping}");
        // It works again as soon as the cooldown is over, and now the icon starts without the server.
        advance_to(&mut rig, 9000, &mut counts);
        let mut counts = TraceCounts::default();
        feed_client_start(&mut rig, 9000, BOMB, false, &mut counts);
        advance_to(&mut rig, 9010, &mut counts);
        assert_eq!(bombs(&counts), [BOMB], "ping {ping}");
        assert!(!answer(&mut rig, 9000 + STARTS + ping, &mut counts), "The icon starts over at ping {ping}");
        graph.close(&mut rig.dispatch).unwrap();
    }
}

#[test]
fn presses_that_the_server_would_take_still_work() {
    for ping in [5, 14, 147] {
        // Chained from another skill, the game casts the second version once.
        let Some((mut rig, graph, mut counts)) = ninja(ping) else { return };
        feed_client_start(&mut rig, 1000, 141101, false, &mut counts);
        feed_client_start(&mut rig, 1450, BOMB, false, &mut counts);
        assert_eq!(counts.client_arrows.iter().map(|arrow| arrow.1).collect::<Vec<_>>(), [50930], "ping {ping} {counts:?}");
        feed_client_start(&mut rig, 1455, 53230, true, &mut counts);
        advance_to(&mut rig, 1470, &mut counts);
        assert_eq!(bombs(&counts), [53230, 50930], "ping {ping} {counts:?}");
        // Another skill goes on right after it, before the server said anything.
        let before = counts.client_stages.len();
        feed_client_start(&mut rig, 1455 + 300, 220110, false, &mut counts);
        advance_to(&mut rig, 1455 + 310, &mut counts);
        assert_eq!(counts.client_stages.len(), before + 1, "ping {ping}: {counts:?}");
        assert!(counts.client_cannot.is_empty(), "ping {ping}: {counts:?}");
        graph.close(&mut rig.dispatch).unwrap();

        // The server did not take the first one: it is free again soon, not after the whole cooldown.
        let Some((mut rig, graph, mut counts)) = ninja(ping) else { return };
        feed_client_start(&mut rig, 1000, BOMB, false, &mut counts);
        let free = 1000 + STARTS + ping + ping / 15 + 420;
        feed_client_start(&mut rig, free, BOMB, false, &mut counts);
        advance_to(&mut rig, free + 10, &mut counts);
        assert_eq!(bombs(&counts).len(), 2, "ping {ping}: {counts:?}");
        graph.close(&mut rig.dispatch).unwrap();
    }
}

const PINGS: [u64; 5] = [5, 14, 50, 147, 250];

/// Uses it at 1000, alone or chained from another skill, and returns the version that is cast and when.
fn cast(rig: &mut Rig, chained: bool, counts: &mut TraceCounts) -> (u32, u64) {
    if !chained {
        feed_client_start(rig, 1000, BOMB, false, counts);
        return (BOMB, 1000);
    }
    feed_client_start(rig, 550, 141101, false, counts);
    feed_client_start(rig, 1000, BOMB, false, counts);
    feed_client_start(rig, 1005, 53230, true, counts);
    (53230, 1005)
}
fn casts(chained: bool) -> &'static [u32] {
    if chained { &[53230, 50930] } else { &[BOMB] }
}
/// Uses it, presses it again at every time in `again` and lets the server answer.
fn press_again(ping: u64, chained: bool, again: &[u64], answer: Option<u64>) -> Option<TraceCounts> {
    let (mut rig, graph, mut counts) = ninja(ping)?;
    let (skill, _) = cast(&mut rig, chained, &mut counts);
    let mut answer = answer;
    let mut arrows = counts.client_arrows.len();
    for &t in again {
        if let Some(at) = answer.filter(|at| *at <= t) {
            advance_to(&mut rig, at, &mut counts);
            rig.packet("S_START_COOLTIME_SKILL", json!({"skill": skill, "cooldown": COOLDOWN}), false);
            answer = None;
        }
        // The game casts the next version when it is told to.
        let granted = counts.client_arrows.len() > arrows;
        arrows = counts.client_arrows.len();
        feed_client_start(&mut rig, t, if granted { 53230 } else { BOMB }, granted, &mut counts);
    }
    if let Some(at) = answer {
        advance_to(&mut rig, at, &mut counts);
        rig.packet("S_START_COOLTIME_SKILL", json!({"skill": skill, "cooldown": COOLDOWN}), false);
    }
    let end = now_ms(&rig) + 1500;
    advance_to(&mut rig, end, &mut counts);
    graph.close(&mut rig.dispatch).unwrap();
    Some(counts)
}

#[test]
fn a_held_key_casts_it_once() {
    for ping in PINGS {
        for (chained, late) in [(false, 0), (false, 200), (true, 0), (true, 200)] {
            let answer = 1005 + STARTS + ping + late;
            let held: Vec<_> = (1010..answer + 300).step_by(5).collect();
            let Some(counts) = press_again(ping, chained, &held, Some(answer)) else { return };
            assert_eq!(bombs(&counts), casts(chained), "ping {ping}, {late} ms late");
            // The server gets the same as for one press, at the same time.
            let once = press_again(ping, chained, &[], Some(answer)).unwrap();
            assert!(counts.outbound == once.outbound, "ping {ping}, {late} ms late: {:?} instead of {:?}", counts.outbound_starts, once.outbound_starts);
        }
    }
}

#[test]
fn a_second_press_at_any_moment_does_not_cast_it() {
    for ping in PINGS {
        let answer = STARTS + ping;
        for after in [1, 20, 100, 145, 147, 180, answer - 1, answer, answer + 1, answer + 10, answer + 40, 450, 520, 600, 1500] {
            let Some(counts) = press_again(ping, false, &[1000 + after], Some(1000 + answer)) else { return };
            assert_eq!(bombs(&counts), [BOMB], "ping {ping}, {after} ms after the first one");
        }
    }
}

#[test]
fn the_game_gets_the_cooldown_with_the_cast() {
    for ping in PINGS {
        for chained in [false, true] {
            let Some((mut rig, graph, mut counts)) = ninja(ping) else { return };
            let (skill, pressed) = cast(&mut rig, chained, &mut counts);
            advance_to(&mut rig, pressed + 100, &mut counts);
            let stage = counts.client_stages.last().unwrap().0;
            // 13 seconds in the skill tables.
            assert_eq!(counts.client_cooldowns.len(), 1, "ping {ping}: {counts:?}");
            let (at, shown, left) = counts.client_cooldowns[0];
            assert_eq!((at, shown), (stage, skill), "ping {ping}");
            assert!((13140..=13150).contains(&left), "ping {ping}: {left}");
            // The number of the server replaces it, and nothing is taken away after that.
            advance_to(&mut rig, pressed + STARTS + ping, &mut counts);
            assert!(rig.packet("S_START_COOLTIME_SKILL", json!({"skill": skill, "cooldown": COOLDOWN}), false).is_some());
            advance_to(&mut rig, pressed + 2000, &mut counts);
            assert_eq!(counts.client_cooldowns.len(), 1, "ping {ping}: {counts:?}");
            graph.close(&mut rig.dispatch).unwrap();
        }
    }
}

#[test]
fn an_answer_for_the_other_version_does_not_free_it() {
    for ping in PINGS {
        let Some((mut rig, graph, mut counts)) = ninja(ping) else { return };
        feed_client_start(&mut rig, 1000, BOMB, false, &mut counts);
        feed_server_stage(&mut rig, 1000 + ping, BOMB, 77, 0, 1.92, &mut counts);
        advance_to(&mut rig, 1000 + STARTS + ping, &mut counts);
        rig.packet("S_START_COOLTIME_SKILL", json!({"skill": 53230, "cooldown": COOLDOWN}), false);
        for t in (1000 + STARTS + ping..3000).step_by(25) {
            feed_client_start(&mut rig, t, BOMB, false, &mut counts);
        }
        assert_eq!(bombs(&counts), [BOMB], "ping {ping}");
        // The game was told 13 seconds for the first version, which has to end with the real one.
        assert_eq!(counts.client_cooldowns.len(), 2, "ping {ping}: {counts:?}");
        assert_ends_with(&rig, 53230, &counts);
        graph.close(&mut rig.dispatch).unwrap();
    }
}

/// The last cooldown that the game was told is for the first version and ends with the one of the server.
fn assert_ends_with(rig: &Rig, answered: u32, counts: &TraceCounts) -> u64 {
    let real = rig.host.kernel.core.cooldown_snap(answered, true).unwrap();
    let end = now_ms(rig) + (real.time + real.cooldown) as u64 - rig.host.now() as u64;
    let (at, skill, left) = counts.client_cooldowns.last().copied().unwrap();
    assert_eq!((skill, at + left as u64), (BOMB, end), "{:?}", counts.client_cooldowns);
    end
}

/// Presses it at `t` and returns whether it is cast right away.
fn castable(rig: &mut Rig, t: u64) -> bool {
    advance_to(rig, t, &mut TraceCounts::default());
    let mut counts = TraceCounts::default();
    feed_client_start(rig, t, BOMB, false, &mut counts);
    advance_to(rig, t + 30, &mut counts);
    counts.client_cannot.is_empty() && bombs(&counts).len() == 1
}

#[test]
fn it_works_again_at_once_after_the_cooldown() {
    for ping in PINGS {
        let answered = 1000 + STARTS + ping;
        for reset in [None, Some("S_DECREASE_COOLTIME_SKILL"), Some("S_CREST_MESSAGE")] {
            for early in [1, 0] {
                let Some((mut rig, graph, mut counts)) = ninja(ping) else { return };
                feed_client_start(&mut rig, 1000, BOMB, false, &mut counts);
                assert!(answer(&mut rig, answered, &mut counts));
                let end = if let Some(name) = reset {
                    advance_to(&mut rig, 3000 - early, &mut counts);
                    if early == 0 {
                        rig.packet(name, json!({"type": 6, "skill": BOMB, "cooldown": 0}), false);
                    }
                    3000
                } else {
                    let cooldown = rig.host.kernel.core.cooldown_snap(BOMB, true).unwrap();
                    answered + cooldown.cooldown as u64
                };
                assert_eq!(castable(&mut rig, end - early), early == 0, "ping {ping}, {reset:?}, {early} ms early");
                graph.close(&mut rig.dispatch).unwrap();
            }
        }
    }
}

#[test]
fn it_is_free_again_if_the_server_does_not_cast_it() {
    for ping in PINGS {
        // No answer at all: a bit longer than a late one could take.
        let Some((mut rig, graph, mut counts)) = ninja(ping) else { return };
        feed_client_start(&mut rig, 1000, BOMB, false, &mut counts);
        advance_to(&mut rig, 1000 + STARTS + ping + 399, &mut counts);
        assert_eq!(counts.client_cooldowns.len(), 1, "ping {ping}: {counts:?}");
        let free = 1000 + STARTS + ping + ping / 15 + 420;
        assert!(castable(&mut rig, free), "ping {ping}");
        graph.close(&mut rig.dispatch).unwrap();

        // Refused by the server, or cut short by another skill before the cooldown starts.
        for refused in [true, false] {
            let Some((mut rig, graph, mut counts)) = ninja(ping) else { return };
            feed_client_start(&mut rig, 1000, BOMB, false, &mut counts);
            advance_to(&mut rig, 1060, &mut counts);
            if refused {
                rig.packet("S_CREST_MESSAGE", json!({"type": 6, "skill": BOMB}), false);
            } else {
                rig.host.end(&mut rig.dispatch, BOMB, 2, None, false).unwrap();
            }
            advance_to(&mut rig, 1000 + STARTS + 20, &mut counts);
            let told = counts.client_cooldowns.last().copied().unwrap();
            assert_eq!((told.1, told.2), (BOMB, 0), "ping {ping}, refused {refused}: {counts:?}");
            assert!(castable(&mut rig, 1300), "ping {ping}, refused {refused}");
            graph.close(&mut rig.dispatch).unwrap();
        }
    }
}

#[test]
fn a_known_number_is_shown_with_the_next_cast() {
    for ping in PINGS {
        let Some((mut rig, graph, mut counts)) = ninja(ping) else { return };
        feed_client_start(&mut rig, 1000, BOMB, false, &mut counts);
        answer(&mut rig, 1000 + STARTS + ping, &mut counts);
        advance_to(&mut rig, 9000, &mut counts);
        for late in [0, 60] {
            let start = 9000 + late * 200;
            let mut counts = TraceCounts::default();
            for t in (start..start + STARTS + ping + late).step_by(5) {
                feed_client_start(&mut rig, t, BOMB, false, &mut counts);
            }
            let left = counts.client_cooldowns[0].2 as u64;
            assert!((COOLDOWN + STARTS - 10..=COOLDOWN + STARTS + ping / 15 + 10).contains(&left), "ping {ping}: {left}");
            // Told again only if it ends at another time.
            assert_eq!(answer(&mut rig, start + STARTS + ping + late, &mut counts), late > 0, "ping {ping}");
            for t in (start + STARTS + ping + late..start + STARTS + ping + late + 300).step_by(5) {
                feed_client_start(&mut rig, t, BOMB, false, &mut counts);
            }
            advance_to(&mut rig, start + 2500, &mut counts);
            assert_eq!(bombs(&counts), [BOMB], "ping {ping}");
            assert_eq!(counts.client_cooldowns.len(), 1, "ping {ping}: {counts:?}");
        }
        graph.close(&mut rig.dispatch).unwrap();
    }
}

/// The server says that the game should cast the chained version, and the game does.
fn server_chains(rig: &mut Rig, t: u64, counts: &mut TraceCounts) {
    advance_to(rig, t, counts);
    assert!(rig.packet("S_CONNECT_SKILL_ARROW", json!({"skill": 50930, "unk1": 0, "unk2": 1}), false).is_some());
    feed_client_start(rig, t + 5, 53230, true, counts);
}

#[test]
fn a_first_cast_that_the_server_chains_itself_is_not_lost() {
    for ping in PINGS {
        // We thought that the skill before it was over, but it was not for the server.
        let Some((mut rig, graph, mut counts)) = ninja(ping) else { return };
        feed_client_start(&mut rig, 1000, BOMB, false, &mut counts);
        server_chains(&mut rig, 1000 + ping, &mut counts);
        let cast = 1030 + 2 * ping;
        feed_server_stage(&mut rig, cast, 53230, 78, 0, 1.92, &mut counts);
        let answered = cast + STARTS;
        for t in (cast + 5..answered).step_by(5) {
            feed_client_start(&mut rig, t, BOMB, false, &mut counts);
        }
        advance_to(&mut rig, answered, &mut counts);
        rig.packet("S_START_COOLTIME_SKILL", json!({"skill": 53230, "cooldown": COOLDOWN}), false);
        for t in (answered..answered + 900).step_by(5) {
            feed_client_start(&mut rig, t, BOMB, false, &mut counts);
        }
        // The server gets the chained one, which is shown only if the first one is over. Nothing after it.
        assert!(counts.outbound_starts.iter().any(|start| (start.1, start.2) == (53230, true)), "ping {ping}: {counts:?}");
        assert!(matches!(bombs(&counts)[..], [BOMB] | [BOMB, 53230]), "ping {ping}: {counts:?}");
        let end = assert_ends_with(&rig, 53230, &counts);
        assert!(!castable(&mut rig, end - 40), "ping {ping}");
        assert!(castable(&mut rig, end), "ping {ping}");
        graph.close(&mut rig.dispatch).unwrap();
    }
}

#[test]
fn a_second_cast_that_the_server_chains_itself_is_refused() {
    for ping in PINGS {
        let Some((mut rig, graph, mut counts)) = ninja(ping) else { return };
        feed_client_start(&mut rig, 1000, BOMB, false, &mut counts);
        feed_server_stage(&mut rig, 1000 + ping, BOMB, 77, 0, 1.92, &mut counts);
        answer(&mut rig, 1000 + STARTS + ping, &mut counts);
        server_chains(&mut rig, 1000 + STARTS + ping + 20, &mut counts);
        advance_to(&mut rig, 3000, &mut counts);
        assert_eq!(bombs(&counts), [BOMB], "ping {ping}: {counts:?}");
        graph.close(&mut rig.dispatch).unwrap();
    }
}
