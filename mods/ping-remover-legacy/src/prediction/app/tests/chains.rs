//! When a skill goes out after another one, and what happens when the server sees it differently:
//! chains wait for their window, late starts are caught up with, held charges, backstabs and
//! lock-ons follow the server.
use super::lifecycle::take;
use super::replies::{press, press_at, refuse, rig, shown, stage, wait, START};
use super::*;
use serde_json::Value;

const MALE: &str = "male/human";
const ELIN: &str = "female/elin";

fn now(r: &Rig) -> u64 {
    r.host.now() - START
}
fn chain_window(r: &Rig, skill: u32) -> f64 {
    r.host.kernel.tables.info(skill).unwrap()["cancels"]["pendingStartTime"].as_f64().unwrap()
}
/// Plays on until the game or the server is sent something that `found` looks for.
fn until(r: &mut Rig, limit: u64, found: impl Fn(&str, &Value) -> bool) -> Option<u64> {
    for time in now(r) + 1..=limit {
        r.advance(time);
        if take(r).iter().any(|(name, event)| found(name, event)) {
            return Some(time);
        }
    }
    None
}
/// The server answers what is on screen now.
fn confirm(r: &mut Rig, id: u32) {
    let action = r.host.kernel.core.action_snap();
    stage(r, id, action.last_stage_skill, action.speed_real, 0.);
}

/// A hit of the first skill lands a few ms before the second may follow it.
const EARLY: [(u32, &str, &str, &str, u32, u32); 8] = [
    (0, "warrior", MALE, "Warrior", 40900, 410100),
    (1, "lancer", MALE, "Lancer", 100300, 130100),
    (2, "slayer", MALE, "Slayer", 270100, 250100),
    (3, "berserker", MALE, "Berserker", 111100, 180900),
    (4, "sorcerer", MALE, "Sorcerer", 340900, 320100),
    (8, "reaper", ELIN, "Reaper", 80200, 60200),
    (10, "brawler", ELIN, "Brawler", 41100, 100900),
    (12, "valkyrie", ELIN, "Valkyrie", 16200, 66200),
];

#[test]
fn a_chained_skill_waits_for_its_window_and_not_for_a_hit_before_it() {
    for (job, class, race, file, first, second) in EARLY {
        for early in [20, 45] {
            let (mut r, g) = rig(job, class, &format!("{race}/{file}"), 100.);
            press(&mut r, first);
            wait(&mut r, 40);
            let action = r.host.kernel.core.action_snap();
            let (playing, speed) = (action.last_stage_skill, action.speed_real);
            let start = action.last_stage_time - START as f64;
            assert_eq!(playing / 10000, first / 10000, "{class}");
            let opens = start + chain_window(&r, playing) / speed;
            confirm(&mut r, 900);
            wait(&mut r, opens as u64 - early);
            r.dispatch.emitted_packets.clear();
            press(&mut r, second);
            let at = until(&mut r, opens as u64 + 300, |name, event| {
                name == "S_ACTION_STAGE"
                    && event["skill"]["id"].as_u64().unwrap() / 10000 == u64::from(second / 10000)
            });
            let late = at.expect(class) as f64 - opens;
            assert!((0. ..30.).contains(&late), "{class}: {late} ms after the window opened");
            g.close(&mut r.dispatch).unwrap();
        }
    }
}

#[test]
fn a_hit_that_is_about_to_land_still_lands_first() {
    // Ground Pounder's window opens at 1000 and its last hit lands at 2000.
    let (mut r, g) = rig(10, "brawler", "female/elin/Brawler", 100.);
    press(&mut r, 41100);
    wait(&mut r, 40);
    let action = r.host.kernel.core.action_snap();
    let hit = action.last_stage_time - START as f64 + 2000. / action.speed_real;
    confirm(&mut r, 900);
    wait(&mut r, hit as u64 - 4);
    r.dispatch.emitted_packets.clear();
    press(&mut r, 100900);
    let at = until(&mut r, hit as u64 + 100, |name, _| name == "S_ACTION_STAGE").unwrap();
    assert!(at as f64 >= hit, "{at} before the hit at {hit}");
    g.close(&mut r.dispatch).unwrap();
}

#[test]
fn a_moving_skill_without_a_chain_window_is_followed_from_its_rear_cancel() {
    // Mocking Shout into Unleashed: Rampage and Fearsome Shout into Fiery Rage.
    for (first, second) in [(70400, 360100), (160700, 80700)] {
        let (mut r, g) = rig(3, "berserker", "male/human/Berserker", 100.);
        press(&mut r, first);
        wait(&mut r, 40);
        let action = r.host.kernel.core.action_snap();
        let rear = r.host.kernel.tables.info(first).unwrap()["cancels"]["rearStartTime"]
            .as_f64()
            .unwrap();
        let opens = action.last_stage_time - START as f64 + rear / action.speed_real;
        confirm(&mut r, 900);
        wait(&mut r, opens as u64 - 45);
        r.dispatch.emitted_packets.clear();
        press(&mut r, second);
        let at = until(&mut r, opens as u64 + 300, |name, _| name == "S_ACTION_STAGE").unwrap();
        assert!(at as f64 >= opens, "{first}: {at} before {opens}");
        g.close(&mut r.dispatch).unwrap();
    }
}

#[test]
fn every_class_waits_longer_when_the_server_started_later() {
    for (job, class, race, file, first, second) in EARLY {
        let (mut r, g) = rig(job, class, &format!("{race}/{file}"), 100.);
        for _ in 0..5 {
            r.native_ping.add_result(100.);
        }
        press(&mut r, first);
        wait(&mut r, 40);
        let action = r.host.kernel.core.action_snap();
        let (playing, speed) = (action.last_stage_skill, action.speed_real);
        let start = (action.last_stage_time - START as f64) as u64;
        // 40 ms more than the ping.
        wait(&mut r, start + 140);
        confirm(&mut r, 900);
        let opens = start as f64 + 40. + chain_window(&r, playing) / speed;
        wait(&mut r, opens as u64 - 30);
        r.dispatch.emitted_packets.clear();
        press(&mut r, second);
        let at = until(&mut r, opens as u64 + 300, |name, event| {
            name == "S_ACTION_STAGE"
                && event["skill"]["id"].as_u64().unwrap() / 10000 == u64::from(second / 10000)
        });
        let late = at.expect(class) as f64 - opens;
        assert!((-2. ..30.).contains(&late), "{class}: {late} ms after the server's window");
        g.close(&mut r.dispatch).unwrap();
    }
}

/// The blows that the server plays. It starts the next one for any input that comes 30 ms or more
/// after the last, as in a live log, and the game repeats the input right after every blow while
/// the key is down.
fn blows(presses: &[(u64, u64)], end: u64) -> Vec<(u64, u32)> {
    const BLOWS: [u32; 6] = [260100, 260102, 260103, 260104, 260105, 260106];
    const PING: u64 = 100;
    let (mut r, g) = rig(10, "brawler", "female/elin/Brawler", PING as f64);
    let buffs: serde_json::Map<String, Value> = (10153190..=10153195)
        .map(|id| {
            let buff = json!({"id":id,"time":3000,"bySkillCategory":[],"AbnormalityEffect":[]});
            (id.to_string(), buff)
        })
        .collect();
    *r.records.lock().unwrap() = json!({"abnormality": buffs});
    let mut played: Vec<(u64, u32)> = vec![];
    let mut inputs = std::collections::VecDeque::new();
    let mut stages = std::collections::VecDeque::new();
    let mut again = 0;
    for time in 1..end {
        r.advance(time);
        let down = presses.iter().any(|(at, up)| (*at..*up).contains(&time));
        if presses.iter().any(|(at, _)| *at == time) || down && again == time {
            press(&mut r, 260100);
        }
        for (name, event) in take(&mut r) {
            match name.as_str() {
                "C_START_SKILL" => inputs.push_back(time + PING / 2),
                "S_ACTION_STAGE" if event["stage"] == 0 => again = time + 3,
                _ => {}
            }
        }
        while inputs.front().is_some_and(|at| *at <= time) {
            inputs.pop_front();
            if played.len() < BLOWS.len() && played.last().is_none_or(|(at, _)| time - at >= 30) {
                stages.push_back((time + PING / 2, played.len()));
                played.push((time, BLOWS[played.len()]));
            }
        }
        while stages.front().is_some_and(|(at, _)| *at <= time) {
            let (_, index) = stages.pop_front().unwrap();
            stage(&mut r, 900 + index as u32, BLOWS[index], 1.4, 0.);
            let buff = 10153190 + index as u32;
            r.packet(
                "S_ABNORMALITY_BEGIN",
                json!({"target":111,"source":111,"id":buff,"duration":3000,"stacks":1}),
                false,
            );
        }
    }
    g.close(&mut r.dispatch).unwrap();
    played
}

#[test]
fn one_press_is_one_rhythmic_blow() {
    for hold in [20, 60, 150, 300] {
        let played = blows(&[(30, 30 + hold)], 2000);
        assert_eq!(played.len(), 1, "held for {hold} ms: {played:?}");
    }
}

#[test]
fn mashing_plays_every_rhythmic_blow_to_its_last_hit() {
    let presses: Vec<_> = (0..90).map(|i| (30 + i * 55, 55 + i * 55)).collect();
    let played = blows(&presses, 5000);
    let skills: Vec<_> = played.iter().map(|(_, skill)| skill % 100).collect();
    assert_eq!(skills, [0, 2, 3, 4, 5, 6]);
    // The second hit comes after 560 ms at normal speed, except for the opener.
    for pair in played[1..].windows(2) {
        assert!(pair[1].0 - pair[0].0 >= 400, "{played:?}");
    }
}

/// Held charges: job, class, table and the skill.
const CHARGES: [(u32, &str, &str, u32); 8] = [
    (2, "slayer", "male/human/Slayer", 280100),
    (4, "sorcerer", "male/human/Sorcerer", 190600),
    (5, "archer", "male/human/Archer", 41400),
    (5, "archer", "male/human/Archer", 360100),
    (6, "priest", "male/human/Priest", 280200),
    (7, "mystic", "male/human/Mystic", 181500),
    (7, "mystic", "male/human/Mystic", 220200),
    (8, "reaper", "female/elin/Reaper", 170100),
];
fn hold(r: &mut Rig, skill: u32, down: bool) {
    r.packet(
        "C_PRESS_SKILL",
        json!({"skill":skill,"press":down,"loc":{"x":100.,"y":100.,"z":0.},"w":0.}),
        false,
    );
}

#[test]
fn a_refused_charge_stops_and_does_not_fire() {
    for (job, class, file, skill) in CHARGES {
        let (mut r, g) = rig(job, class, file, 100.);
        hold(&mut r, skill, true);
        wait(&mut r, 90);
        assert_eq!(shown(&r).unwrap() / 10000, skill / 10000, "{class} {skill}");
        for time in [110, 130, 150, 170, 190] {
            wait(&mut r, time);
            refuse(&mut r, skill);
        }
        wait(&mut r, 320);
        assert_eq!(shown(&r), None, "{class} {skill}");
        wait(&mut r, 900);
        r.dispatch.emitted_packets.clear();
        hold(&mut r, skill, false);
        wait(&mut r, 1000);
        let sent = take(&mut r);
        assert!(!sent.iter().any(|(name, _)| name == "S_GRANT_SKILL"), "{class} {skill}");
        g.close(&mut r.dispatch).unwrap();
    }
}

#[test]
fn a_charge_goes_on_when_a_repeat_got_through() {
    for (job, class, file, skill) in CHARGES {
        let (mut r, g) = rig(job, class, file, 100.);
        hold(&mut r, skill, true);
        wait(&mut r, 110);
        refuse(&mut r, skill);
        wait(&mut r, 130);
        confirm(&mut r, 900);
        // The repeats that come while it charges already.
        refuse(&mut r, skill);
        wait(&mut r, 600);
        assert_eq!(shown(&r).unwrap() / 10000, skill / 10000, "{class} {skill}");
        g.close(&mut r.dispatch).unwrap();
    }
}

/// Backstabs a target at 400 that looks along x. Returns where the player was put.
fn backstab(r: &mut Rig, skill: u32) -> Value {
    *r.records.lock().unwrap() =
        json!({"npcData":{"950":{"1000":{"backstab":true,"radius":60}}}});
    r.packet(
        "S_SPAWN_NPC",
        json!({"gameId":777,"loc":{"x":400.,"y":100.,"z":0.},"w":0.,"templateId":1000,"huntingZoneId":950,"relation":12,"visible":true}),
        false,
    );
    wait(r, 10);
    take(r);
    r.packet(
        "C_START_TARGETED_SKILL",
        json!({"skill":skill,"loc":{"x":100.,"y":100.,"z":0.},"dest":{"x":340.,"y":100.,"z":0.},"w":0.,"targets":[{"gameId":777,"hitCylinderId":0}]}),
        false,
    );
    for time in 11..260 {
        r.advance(time);
        for (name, event) in take(r) {
            if name == "S_INSTANT_MOVE" {
                return event["loc"].clone();
            }
        }
    }
    panic!("{skill} did not move the player");
}
/// Whether the game is told that the server put the player `off` units to the side.
fn moved(r: &mut Rig, landed: &Value, off: f64) -> bool {
    r.packet(
        "S_INSTANT_MOVE",
        json!({"gameId":111,"loc":{"x":landed["x"],"y":landed["y"].as_f64().unwrap() + off,"z":0.},"w":0.}),
        false,
    )
    .is_some()
}
const BACKSTABS: [(u32, &str, &str, u32, u32); 4] = [
    (0, "warrior", "male/human/Warrior", 220200, 11200),
    (2, "slayer", "male/human/Slayer", 60600, 270100),
    (10, "brawler", "female/elin/Brawler", 200700, 11200),
    (12, "valkyrie", "female/elin/Valkyrie", 205800, 16200),
];

#[test]
fn a_backstab_ends_where_the_server_put_the_player() {
    for (job, class, file, skill, _) in BACKSTABS {
        for (off, told) in [(0., false), (20., false), (60., true), (150., true)] {
            let (mut r, g) = rig(job, class, file, 60.);
            let landed = backstab(&mut r, skill);
            let at = now(&r);
            wait(&mut r, at + 60);
            assert_eq!(moved(&mut r, &landed, off), told, "{class} {off}");
            // It doesn't take the player back when it ends.
            let end = (now(&r)..4000).find_map(|time| {
                r.advance(time + 1);
                let sent = take(&mut r);
                sent.into_iter().find(|(name, _)| name == "S_ACTION_END").map(|(_, e)| e)
            });
            let wanted = landed["y"].as_f64().unwrap() + if told { off } else { 0. };
            let y = end.expect(class)["loc"]["y"].as_f64().unwrap();
            assert!((y - wanted).abs() < 1., "{class} {off}: ends at {y} instead of {wanted}");
            g.close(&mut r.dispatch).unwrap();
        }
    }
}

#[test]
fn a_backstab_that_was_left_already_is_not_corrected() {
    // The server takes the position that comes with the next skill.
    let mut tried = 0;
    for (job, class, file, skill, next) in BACKSTABS {
        let (mut r, g) = rig(job, class, file, 400.);
        let landed = backstab(&mut r, skill);
        let window = chain_window(&r, skill) / r.host.kernel.core.action_snap().speed_real;
        if (0. ..350.).contains(&window) {
            let at = now(&r);
            wait(&mut r, at + window as u64 + 20);
            press_at(&mut r, next, landed["x"].as_f64().unwrap());
            let at = now(&r);
            wait(&mut r, at + 30);
            if shown(&r).unwrap() / 10000 == next / 10000 {
                tried += 1;
                assert!(!moved(&mut r, &landed, 150.), "{class}");
            }
        }
        g.close(&mut r.dispatch).unwrap();
    }
    assert!(tried > 0);
}

#[test]
fn chakra_thrust_waits_until_the_running_skill_can_be_cancelled() {
    // Death Blossom lets go after 700 ms at normal speed, Boomerang Shuriken after 420.
    for (first, early) in [(160400, 60), (160400, 200), (210100, 60), (210100, 150)] {
        let (mut r, g) = rig(11, "ninja", "female/elin/Ninja", 100.);
        press(&mut r, first);
        wait(&mut r, 60);
        let action = r.host.kernel.core.action_snap();
        let (playing, speed) = (action.last_stage_skill, action.speed_real);
        let opens = action.last_stage_time - START as f64 + chain_window(&r, playing) / speed;
        confirm(&mut r, 900);
        wait(&mut r, opens as u64 - early);
        r.dispatch.emitted_packets.clear();
        press(&mut r, 190500);
        assert_eq!(shown(&r), Some(playing), "{first} {early}");
        let at = until(&mut r, opens as u64 + 200, |name, event| {
            name == "S_ACTION_STAGE" && event["skill"]["id"].as_u64().unwrap() / 10000 == 19
        });
        let late = at.expect("Chakra Thrust") as f64 - opens;
        assert!((0. ..30.).contains(&late), "{first} {early}: {late} ms after the window opened");
        g.close(&mut r.dispatch).unwrap();
    }
}

#[test]
fn the_server_decides_about_a_lock_on() {
    let (mut r, g) = rig(5, "archer", "male/human/Archer", 100.);
    r.packet(
        "S_SPAWN_NPC",
        json!({"gameId":777,"loc":{"x":300.,"y":100.,"z":0.},"w":0.,"templateId":1000,"huntingZoneId":950,"relation":12,"visible":true}),
        false,
    );
    press(&mut r, 21500);
    wait(&mut r, 60);
    let skill = shown(&r).unwrap();
    assert_eq!(skill / 10000, 2);
    take(&mut r);
    let ask = |r: &mut Rig, target: u64| -> Vec<bool> {
        r.packet("C_CAN_LOCKON_TARGET", json!({"skill":skill,"target":target,"unk":0}), false);
        take(r)
            .into_iter()
            .filter(|(name, _)| name == "S_CAN_LOCKON_TARGET")
            .map(|(_, event)| event["success"] == true)
            .collect()
    };
    let answer = |r: &mut Rig, target: u64, success: bool| {
        r.packet(
            "S_CAN_LOCKON_TARGET",
            json!({"skill":skill,"target":target,"unk":0,"success":success}),
            false,
        )
        .is_some()
    };
    // Shown at once, so a yes is nothing new.
    assert_eq!(ask(&mut r, 777), [true]);
    assert!(!answer(&mut r, 777, true));
    // A no is, and from then on only the server answers for this target.
    assert!(answer(&mut r, 777, false));
    assert!(ask(&mut r, 777).is_empty());
    assert!(answer(&mut r, 777, true));
    // One that the mod doesn't know.
    assert_eq!(ask(&mut r, 999), [false]);
    assert!(!answer(&mut r, 999, false));
    assert!(answer(&mut r, 999, true));
    // Answers to a skill that is over say nothing about the next one.
    r.host.end(&mut r.dispatch, skill, 2, None, false).unwrap();
    let at = now(&r);
    wait(&mut r, at + 100);
    press(&mut r, 51000);
    wait(&mut r, at + 150);
    assert!(!answer(&mut r, 777, false));
    g.close(&mut r.dispatch).unwrap();
}
