//! Combos against a small server that follows its own clock. Its rules come
//! from recorded play at 146 ms: a block is refused before the running skill's
//! rear cancel, a start it cannot run is ignored, and a main skill without its
//! entry runs as the slow version.
use super::*;
use std::collections::{HashMap, VecDeque};

const EPOCH: u64 = 1700000001000;
const WAY: u64 = 73;

#[derive(Debug, Clone, Copy)]
struct Run {
    id: u32,
    skill: u32,
    at: u64,
    speed: f64,
}
enum Reply {
    Stage(u32, u32, f64),
    End(u32, u32, u32),
    Refused(u32),
    Cooldown(u32, u64),
}
#[derive(Default)]
struct Server {
    run: Option<Run>,
    ids: u32,
    ready: HashMap<u32, u64>,
    up: VecDeque<(u64, u32, Option<bool>)>,
    down: VecDeque<(u64, Reply)>,
    refused: Vec<(u32, u64)>,
    /// Skills cancelled before their last hit.
    cut: Vec<(u32, u64)>,
    started: Vec<(u32, u64)>,
}
fn now(rig: &Rig) -> u64 {
    rig.host.now() - EPOCH
}
fn number(rig: &Rig, skill: u32, group: &str, key: &str) -> f64 {
    let info = rig.host.kernel.tables.info(skill).unwrap();
    let data = if group.is_empty() { &info[key] } else { &info[group][key] };
    data.as_f64().unwrap_or(-1.)
}
fn chained(from: u32, main: u32) -> Option<(u32, f64)> {
    let ready = match (from / 10000, main / 10000) {
        (18, 13 | 25 | 3) => 190.,
        (10, 13 | 25) => 500.,
        (21, 13 | 25) => 400.,
        (5, 3 | 28) => 454.,
        (1, 3) => match from % 100 {
            0 => 391.,
            1 => 409.,
            _ => 818.,
        },
        (25, 28) => 695.,
        (13, 28 | 25) => 500.,
        _ => return None,
    };
    Some((if main == 280100 { 280101 } else { main + 30 }, ready))
}
impl Server {
    fn reply(&mut self, t: u64, reply: Reply) {
        self.down.push_back((t + WAY, reply));
    }
    fn begin(&mut self, rig: &Rig, t: u64, skill: u32) {
        self.ids += 1;
        let id = 5000 + self.ids;
        let speed = if skill / 10000 == 2 {
            1.
        } else {
            rig.host.evaluate(|e| e.speed(skill)).unwrap().stage
        };
        self.reply(t, Reply::Stage(id, skill, speed));
        if skill / 10000 == 2 {
            self.reply(t, Reply::End(id, skill, 51));
            return;
        }
        self.run = Some(Run { id, skill, at: t, speed });
        self.started.push((skill, t));
        let cooldown = match skill / 10000 {
            3 => 2414,
            5 => 10140,
            10 => 2119,
            13 | 18 => 878,
            21 => 9084,
            25 => 2195,
            28 => 4390,
            _ => return,
        };
        self.ready.insert(skill / 10000, t + cooldown);
        self.reply(t, Reply::Cooldown(skill, cooldown));
    }
    fn stop(&mut self, rig: &Rig, t: u64, kind: u32) {
        let Some(run) = self.run.take() else { return };
        let base = ((t - run.at) as f64 * run.speed) as u64;
        if kind == 6 && (base as f64) < number(rig, run.skill, "", "lastHit") {
            self.cut.push((run.skill, base));
        }
        self.reply(t, Reply::End(run.id, run.skill, kind));
    }
    fn arrive(&mut self, rig: &Rig, t: u64, skill: u32, press: Option<bool>) {
        let elapsed = self.run.map_or(0., |r| (t - r.at) as f64 * r.speed);
        if skill / 10000 == 2 {
            if press != Some(true) {
                return;
            }
            if let Some(run) = self.run {
                if elapsed < number(rig, run.skill, "cancels", "rearStartTime") {
                    self.refused.push((run.skill, elapsed as u64));
                    return self.reply(t, Reply::Refused(skill));
                }
                self.stop(rig, t, 6);
            }
            return self.begin(rig, t, skill);
        }
        if self.ready.get(&(skill / 10000)).is_some_and(|at| t < *at) {
            return self.reply(t, Reply::Refused(skill));
        }
        let Some(run) = self.run else {
            return self.begin(rig, t, skill);
        };
        if let Some((next, ready)) = chained(run.skill, skill) {
            if elapsed >= ready {
                self.stop(rig, t, 4);
                self.begin(rig, t, next);
            }
        }
    }
    /// One millisecond on both sides.
    fn step(&mut self, rig: &mut Rig, spike: u64) {
        let t = now(rig) + 1;
        rig.advance(t);
        let sent = outgoing(rig);
        // Packets stay in order, a spike holds up everything behind it.
        let at = (t + WAY + spike).max(self.up.back().map_or(0, |p| p.0));
        self.up
            .extend(sent.into_iter().map(|(skill, press)| (at, skill, press)));
        if let Some(run) = self.run {
            let length = rig
                .host
                .evaluate(|e| e.animation_all(run.skill, run.speed, None))
                .unwrap();
            if (t - run.at) as f64 >= length {
                self.stop(rig, t, 0);
            }
        }
        while self.up.front().is_some_and(|p| p.0 <= t) {
            let (_, skill, press) = self.up.pop_front().unwrap();
            self.arrive(rig, t, skill, press);
        }
        while self.down.front().is_some_and(|p| p.0 <= t) {
            match self.down.pop_front().unwrap().1 {
                Reply::Stage(id, skill, speed) => stage_with_speed(rig, skill, id, speed),
                Reply::End(id, skill, kind) => {
                    rig.packet("S_ACTION_END", json!({"gameId":111,"id":id,"skill":{"id":skill,"type":1},"type":kind,"loc":{"x":1,"y":2,"z":3},"w":1}), false);
                }
                Reply::Refused(skill) => reject(rig, skill),
                Reply::Cooldown(skill, cooldown) => {
                    rig.packet(
                        "S_START_COOLTIME_SKILL",
                        json!({"skill":{"id":skill,"type":1},"cooldown":cooldown}),
                        false,
                    );
                }
            }
        }
    }
    fn slow(&self) -> Vec<u32> {
        self.started
            .iter()
            .map(|s| s.0)
            .filter(|s| [131100, 251000, 30200, 280100].contains(s))
            .collect()
    }
}
fn rig(bonus: u32) -> Option<(Rig, Arc<Graph>)> {
    let (rig, graph) = lancer_with_speed(bonus, false)?;
    for _ in 0..12 {
        rig.native_ping.add_result(2. * WAY as f64);
    }
    Some((rig, graph))
}
/// Hold each main skill's key until it shows, then go on to the next.
/// Returns (skill, client start) for every skill the player saw.
fn play(rig: &mut Rig, server: &mut Server, mains: &[u32], spike: std::ops::Range<u64>) -> Vec<(u32, u64)> {
    let mut seen = vec![];
    for main in mains {
        let from = now(rig);
        let mut last = 0;
        loop {
            let t = now(rig);
            assert!(t < from + 6000, "{main} never came out, {seen:?}");
            if (t - from) % 33 == 0 {
                start(rig, *main);
            }
            server.step(rig, if spike.contains(&t) { 160 } else { 0 });
            let action = rig.host.kernel.core.action_snap();
            if action.in_action && action.last_stage_id != last {
                last = action.last_stage_id;
                if seen.last().is_none_or(|s: &(u32, u64)| s.0 != action.last_stage_skill) {
                    seen.push((action.last_stage_skill, now(rig)));
                }
                if action.last_stage_skill / 10000 == main / 10000 {
                    break;
                }
            }
        }
    }
    for _ in 0..1500 {
        server.step(rig, 0);
    }
    seen
}
const COMBO: [u32; 10] = [
    251000, 131100, 30200, 251000, 280100, 131100, 251000, 30200, 131100, 251000,
];

#[test]
fn held_combo_is_never_refused_slowed_or_cut_short() {
    for bonus in [0, 60, 97, 117] {
        let Some((mut rig, graph)) = rig(bonus) else { return };
        let mut server = Server::default();
        play(&mut rig, &mut server, &COMBO, 0..0);
        assert!(server.refused.is_empty(), "bonus={bonus} {:?}", server.refused);
        assert!(server.cut.is_empty(), "bonus={bonus} {:?}", server.cut);
        assert!(server.slow().is_empty(), "bonus={bonus} {:?}", server.started);
        graph.close(&mut rig.dispatch).unwrap();
    }
}

#[test]
fn a_lag_spike_costs_no_hits_and_does_not_build_up() {
    for at in [300, 700, 1100, 1500, 1900, 2300] {
        let Some((mut rig, graph)) = rig(97) else { return };
        let mut server = Server::default();
        let seen = play(&mut rig, &mut server, &COMBO, at..at + 250);
        assert!(server.cut.is_empty(), "at={at} {:?}", server.cut);
        assert!(server.refused.len() <= 1, "at={at} {:?}", server.refused);
        // The last skills run on both sides at the same time again. Chained
        // mains are repeated every 10 ms until accepted, hence the margin.
        for ((skill, client), (real, start)) in
            seen.iter().rev().zip(server.started.iter().rev()).take(4)
        {
            assert_eq!(skill, real, "at={at} {seen:?} {:?}", server.started);
            assert!(start - client <= WAY + 20, "at={at} {skill} is {} behind", start - client - WAY);
        }
        graph.close(&mut rig.dispatch).unwrap();
    }
}

#[test]
fn auto_block_leaves_charging_lunge_alone() {
    for bonus in [0, 97] {
        let skill = 151000;
        let Some((mut rig, graph)) = rig(bonus) else { return };
        rig.host.kernel.settings.mutate(|s| s["lancer_auto_block"]["skills"]["15"] = json!(true));
        rig.packet(
            "C_START_TARGETED_SKILL",
            json!({"skill":{"id":skill,"type":1},"loc":{"x":1,"y":2,"z":3},"w":1,"dest":{"x":300,"y":2,"z":3},"targets":[{"gameId":0,"hitCylinderId":0}]}),
            false,
        );
        for _ in 0..60 {
            if current(&rig).is_some() {
                break;
            }
            let next = now(&rig) + 1;
            tick(&mut rig, next);
        }
        let next = now(&rig) + 60;
        tick(&mut rig, next);
        assert_eq!(current(&rig), Some(skill), "{skill} was cancelled as it began");
        let sent = emitted(&mut rig);
        assert!(!sent.iter().any(|(_, name, _)| name == "S_ACTION_END"));
        assert!(sent.iter().any(|(out, name, _)| !out && name == "S_INSTANT_DASH"));
        graph.close(&mut rig.dispatch).unwrap();
    }
}

/// Spring Attack running on both sides, `mains` still on cooldown for `left` ms.
fn spring_with_cooldowns(bonus: u32, left: &[(u32, u64)]) -> Option<(Rig, Arc<Graph>, Server)> {
    let (mut rig, graph) = rig(bonus)?;
    let mut server = Server::default();
    start(&mut rig, 131100);
    while current(&rig) != Some(131130) {
        server.step(&mut rig, 0);
    }
    for (skill, cooldown) in left {
        server.ready.insert(skill / 10000, now(&rig) + cooldown);
        // The server names the slow and the chained version.
        for id in [*skill, skill + if *skill == 280100 { 1 } else { 30 }] {
            rig.packet(
                "S_START_COOLTIME_SKILL",
                json!({"skill":{"id":id,"type":1},"cooldown":cooldown}),
                false,
            );
        }
    }
    Some((rig, graph, server))
}

#[test]
fn a_queued_skill_on_cooldown_never_costs_the_auto_block() {
    // Recorded: Spring pressed again during Spring, everything on cooldown.
    // Its replay failed and the full animation played before the combo attack.
    for bonus in [0, 63, 97] {
        for press in [131100, 251000, 30200, 280100, 210400, 100300] {
            for hotkey in [false, true] {
                let far = [(251000, 6000), (30200, 6000), (280100, 9000), (210400, 9000), (100300, 5000)];
                let Some((mut rig, graph, mut server)) = spring_with_cooldowns(bonus, &far) else { return };
                let begun = now(&rig);
                let speed = rig.host.kernel.core.action_snap().speed_real;
                let hit = begun + (880. / speed) as u64;
                while now(&rig) < begun + 110 {
                    server.step(&mut rig, 0);
                }
                let key = match press {
                    131100 => "spring",
                    251000 => "wallop",
                    30200 => "onslaught",
                    280100 => "superleap",
                    _ => "",
                };
                if hotkey && !key.is_empty() {
                    let lancer = graph.emulator.helpers_for_graph().unwrap().lancer.clone();
                    lancer.hotkey(&rig.host, &mut rig.dispatch, key).unwrap();
                } else {
                    start(&mut rig, press);
                }
                while current(&rig).is_some() {
                    assert!(now(&rig) < hit + 60, "bonus={bonus} {press} {hotkey}: no block");
                    server.step(&mut rig, 0);
                }
                assert!(now(&rig) >= hit);
                // The client can send its held combo attack now.
                start(&mut rig, 11200);
                for _ in 0..400 {
                    server.step(&mut rig, 0);
                }
                assert!(server.cut.is_empty() && server.refused.is_empty(), "{:?} {:?}", server.cut, server.refused);
                assert_eq!(server.started.last().unwrap().0, 11200, "{press} {:?}", server.started);
                graph.close(&mut rig.dispatch).unwrap();
            }
        }
    }
}

#[test]
fn a_main_that_is_nearly_ready_does_not_hold_the_whole_animation() {
    for (left, chained) in [(600, true), (1100, true), (1200, false), (1500, false)] {
        // At 63 the hit lands after 540 ms and the animation takes 1135 ms.
        let Some((mut rig, graph, mut server)) = spring_with_cooldowns(63, &[(251000, left)]) else { return };
        let begun = now(&rig);
        while now(&rig) < begun + 150 {
            server.step(&mut rig, 0);
        }
        start(&mut rig, 251000);
        let mut freed = None;
        while current(&rig) != Some(251030) {
            assert!(now(&rig) < begun + left + 400, "left={left} Wallop was lost");
            server.step(&mut rig, 0);
            if current(&rig).is_none() {
                freed.get_or_insert(now(&rig) - begun);
            }
        }
        assert_eq!(freed.is_none(), chained, "left={left} {freed:?}");
        assert!(freed.is_none_or(|at| at < 620), "left={left} {freed:?}");
        for _ in 0..200 {
            server.step(&mut rig, 0);
        }
        assert!(server.cut.is_empty() && server.refused.is_empty() && server.slow().is_empty(), "left={left} {:?} {:?} {:?}", server.cut, server.refused, server.started);
        assert_eq!(server.started.last().unwrap().0, 251030);
        graph.close(&mut rig.dispatch).unwrap();
    }
}

/// Spring Attack, then Wallop pressed at any point before the last hit and ready at
/// any point of the animation: it chains, without spending another entry skill.
#[test]
fn wallop_chains_from_spring_whenever_it_is_ready_in_time() {
    for protection in [true, false] {
        for bonus in [63, 117] {
            for press in [20, 200, 330] {
                let mut left = 0;
                loop {
                    let Some((mut rig, graph, mut server)) = spring_with_cooldowns(bonus, &[(251000, left)]) else { return };
                    rig.host.kernel.settings.mutate(|s| s["lancer_hit_protection"] = json!(protection));
                    let begun = now(&rig);
                    let speed = rig.host.kernel.core.action_snap().speed_real;
                    let length = rig.host.evaluate(|e| e.animation_all(131130, speed, None)).unwrap();
                    if left as f64 > length - 110. {
                        assert!(left > 600, "{length}");
                        break;
                    }
                    while now(&rig) < begun + press {
                        server.step(&mut rig, 0);
                    }
                    start(&mut rig, 251000);
                    let case = format!("protection {protection}, bonus {bonus}, press {press}, ready in {left}");
                    while current(&rig) != Some(251030) {
                        assert_eq!(current(&rig), Some(131130), "{case}");
                        assert!(now(&rig) < begun + left.max(600) + 60, "{case}: late");
                        server.step(&mut rig, 0);
                    }
                    for _ in 0..250 {
                        server.step(&mut rig, 0);
                    }
                    assert!(server.slow().is_empty(), "{case}: {:?}", server.started);
                    assert_eq!(server.started.last().unwrap().0, 251030, "{case}");
                    let entries = server.started.iter().filter(|s| s.0 / 10000 == 18).count();
                    assert_eq!(entries, 1, "{case}: {:?}", server.started);
                    graph.close(&mut rig.dispatch).unwrap();
                    left += 90;
                }
            }
        }
    }
}

/// Combo Attack runs on both sides, the other Onslaught entries may be on cooldown.
fn combo_attack(bonus: u32, hit: u32, bash: bool) -> Option<(Rig, Arc<Graph>, Server)> {
    let (mut rig, graph) = rig(bonus)?;
    let mut server = Server::default();
    let mut busy = vec![181100, 181101];
    if !bash {
        busy.extend([50100, 50101, 50102, 50130]);
    }
    for skill in busy {
        server.ready.insert(skill / 10000, 20000);
        rig.packet("S_START_COOLTIME_SKILL", json!({"skill":{"id":skill,"type":1},"cooldown":20000}), false);
    }
    if hit > 0 {
        start(&mut rig, hit);
        while current(&rig) != Some(hit) {
            server.step(&mut rig, 0);
        }
    }
    Some((rig, graph, server))
}
/// Steps until Onslaught shows and returns when it did, `held` being asked for meanwhile.
fn onslaught(rig: &mut Rig, server: &mut Server, limit: u64, held: Option<u32>, case: &str) -> u64 {
    let from = now(rig);
    while current(rig) != Some(30230) {
        assert!(now(rig) < from + limit, "{case}: late, {:?} {:?}", current(rig), server.started);
        if let Some(skill) = held.filter(|_| (now(rig) - from) % 33 == 10) {
            start(rig, skill);
        }
        server.step(rig, 0);
    }
    let shown = now(rig);
    for _ in 0..300 {
        server.step(rig, 0);
    }
    assert!(server.slow().is_empty() && server.refused.is_empty(), "{case}: {:?} {:?}", server.started, server.refused);
    let last = *server.started.last().unwrap();
    assert_eq!(last.0, 30230, "{case}: {:?}", server.started);
    // Up to 10 ms until the next repeat.
    assert!(last.1 <= shown + WAY + 12, "{case}: {} ahead", last.1 - shown - WAY);
    shown
}

#[test]
fn onslaught_leaves_combo_attack_when_the_server_does() {
    // Recorded: 390 ms at base speed on the server, 300 on the client.
    for bonus in [0, 63, 97, 109, 150, 208] {
        for left in (0..900).step_by(50) {
            let Some((mut rig, graph, mut server)) = combo_attack(bonus, 0, false) else { return };
            let case = format!("bonus {bonus}, ready in {left}");
            server.ready.insert(3, now(&rig) + left + WAY);
            for id in [30200, 30230] {
                rig.packet("S_START_COOLTIME_SKILL", json!({"skill":{"id":id,"type":1},"cooldown":left + 2 * WAY}), false);
            }
            start(&mut rig, 30200);
            onslaught(&mut rig, &mut server, left + 700, None, &case);
            let entries = server.started.iter().filter(|s| s.0 == 11200).count();
            assert_eq!((entries, server.started.len()), (1, 2), "{case}: {:?}", server.started);
            graph.close(&mut rig.dispatch).unwrap();
        }
    }
}

#[test]
fn onslaught_pressed_during_combo_attack_waits_for_its_chain() {
    for bonus in [63, 109] {
        let speed = 1. + f64::from(bonus) / 100.;
        for (hit, chain) in [(11200, 391.), (11201, 409.), (11202, 818.)] {
            for (bash, hotkey, held) in [(false, false, false), (true, false, false), (false, true, false), (true, true, true), (true, false, true)] {
                for press in (10..=250).step_by(20) {
                    let Some((mut rig, graph, mut server)) = combo_attack(bonus, hit, bash) else { return };
                    let case = format!("bonus {bonus}, {hit}, bash {bash}, hotkey {hotkey}, held {held}, press {press}");
                    let begun = now(&rig);
                    for _ in 0..press {
                        server.step(&mut rig, 0);
                    }
                    // After the third hit it may be another entry's turn, not the combo's.
                    let held = (held && hit != 11202).then_some(hit + 1);
                    if hotkey {
                        let lancer = graph.emulator.helpers_for_graph().unwrap().lancer.clone();
                        lancer.hotkey(&rig.host, &mut rig.dispatch, "onslaught").unwrap();
                    } else {
                        start(&mut rig, 30200);
                    }
                    // The third hit chains late, another entry may be faster there.
                    let entry = press as f64 + if bash { 454. } else { 391. } / speed;
                    let due = (chain / speed).max(press as f64);
                    let shown = onslaught(&mut rig, &mut server, 700, held, &case) - begun;
                    assert!(shown as f64 <= due.min(entry.max(press as f64)) + 40., "{case}: {shown}, due {due}");
                    if due <= entry {
                        assert!(shown as f64 >= due - 22., "{case}: {shown}, due {due}");
                        assert_eq!(server.started.len(), 2, "{case}: {:?}", server.started);
                    }
                    graph.close(&mut rig.dispatch).unwrap();
                }
            }
        }
    }
}
