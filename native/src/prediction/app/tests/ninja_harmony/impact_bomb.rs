//! Impact Bomb (53200) turns into its chained version (50930 -> 53230) when it is pressed again. The
//! server takes both, so the second press may not get through once the first one is on cooldown.
use super::*;

/// As in a recorded fight. The cooldown starts this long after the press.
const SPEED: f64 = 1.92;
const BOMB: u32 = 53200;
const COOLDOWN: u64 = 6684;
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
        let free = 1000 + STARTS + ping + ping / 15 + 120;
        feed_client_start(&mut rig, free, BOMB, false, &mut counts);
        advance_to(&mut rig, free + 10, &mut counts);
        assert_eq!(bombs(&counts).len(), 2, "ping {ping}: {counts:?}");
        graph.close(&mut rig.dispatch).unwrap();
    }
}
