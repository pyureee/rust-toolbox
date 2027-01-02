//! The server's answers for the classes other than Lancer and Berserker: refused casts are taken
//! back, accepted ones shown, and the server's speed is used.
use super::lifecycle::take;
use super::*;
use serde_json::Value;

pub(super) const START: u64 = 1700000001000;

pub(super) fn rig(job: u32, class: &str, file: &str, ping: f64) -> (Rig, Arc<Graph>) {
    let policies = Arc::new(ClassPolicies::default());
    let mut r = Rig::with_policies(job, Some(policies.contracts(false))).unwrap();
    let g = graph(&mut r, policies);
    r.native_ping.set_values(ping, 5.);
    let root = crate::test_env::reference_path("mods/ping-remover-legacy").unwrap();
    let bytes = std::fs::read(root.join(format!("skills/{file}.json"))).unwrap();
    let mut table = crate::prediction::skills::table::parse(&bytes).unwrap();
    for skill in table.as_object_mut().unwrap().values_mut() {
        skill["noNeedWeapon"] = json!(true);
    }
    let config: Value =
        serde_json::from_slice(&std::fs::read(root.join("skills.json")).unwrap()).unwrap();
    r.host
        .kernel
        .tables
        .replace(table, config[class].clone())
        .unwrap();
    r.packet("S_USER_STATUS", json!({"gameId":111,"status":1}), false);
    r.packet(
        "S_PLAYER_STAT_UPDATE",
        json!({"hp":100000,"maxHp":100000,"mp":50000,"maxMp":50000,"stamina":5000,"attackSpeed":100,"attackSpeedBonus":40}),
        false,
    );
    r.dispatch.emitted_packets.clear();
    (r, g)
}
pub(super) fn wait(r: &mut Rig, until: u64) {
    for time in r.host.now() - START + 1..=until {
        r.advance(time);
    }
}
pub(super) fn press(r: &mut Rig, skill: u32) {
    press_at(r, skill, 100.);
}
pub(super) fn press_at(r: &mut Rig, skill: u32, x: f64) {
    r.packet(
        "C_START_SKILL",
        json!({"skill":skill,"loc":{"x":x,"y":100.,"z":0.},"dest":{"x":x + 300.,"y":100.,"z":0.},"w":0.,"moving":true,"continue":false}),
        false,
    );
}
pub(super) fn refuse(r: &mut Rig, skill: u32) {
    r.packet("S_CANNOT_START_SKILL", json!({"skill":skill}), false);
}
pub(super) fn stage(r: &mut Rig, id: u32, skill: u32, speed: f64, distance: f64) {
    r.packet(
        "S_ACTION_STAGE",
        json!({"gameId":111,"id":id,"skill":skill,"stage":0,"speed":speed,"projectileSpeed":speed,"effectScale":1.,"loc":{"x":100.,"y":100.,"z":0.},"w":0.,"animSeq":[{"duration":1000,"xyRate":1.,"zRate":1.,"distance":distance}]}),
        false,
    );
}
pub(super) fn shown(r: &Rig) -> Option<u32> {
    let action = r.host.kernel.core.action_snap();
    action.in_action.then_some(action.last_stage_skill)
}
fn ends(r: &mut Rig) -> usize {
    take(r)
        .iter()
        .filter(|(name, _)| name == "S_ACTION_END")
        .count()
}

/// One long, standing skill of each class that predicted without tracking replies before.
const SKILLS: [(u32, &str, &str, u32); 9] = [
    (0, "warrior", "male/human/Warrior", 11200),
    (2, "slayer", "male/human/Slayer", 230900),
    (4, "sorcerer", "male/human/Sorcerer", 61000),
    (5, "archer", "male/human/Archer", 51000),
    (6, "priest", "male/human/Priest", 100100),
    (7, "mystic", "male/human/Mystic", 100500),
    (8, "reaper", "female/elin/Reaper", 30300),
    (10, "brawler", "female/elin/Brawler", 100900),
    (12, "valkyrie", "female/elin/Valkyrie", 66200),
];

#[test]
fn a_cast_refused_with_all_its_repeats_stops() {
    for (job, class, file, skill) in SKILLS {
        let (mut r, g) = rig(job, class, file, 100.);
        press(&mut r, skill);
        wait(&mut r, 60);
        assert!(shown(&r).is_some(), "{class}");
        for time in [110, 130, 150, 170, 190] {
            wait(&mut r, time);
            refuse(&mut r, skill);
        }
        wait(&mut r, 260);
        assert_eq!(shown(&r), None, "{class}");
        g.close(&mut r.dispatch).unwrap();
    }
}

#[test]
fn a_repeat_that_is_accepted_keeps_the_animation_whole() {
    for (job, class, file, skill) in SKILLS {
        let (mut r, g) = rig(job, class, file, 100.);
        press(&mut r, skill);
        wait(&mut r, 60);
        let playing = shown(&r).unwrap();
        r.dispatch.emitted_packets.clear();
        wait(&mut r, 110);
        refuse(&mut r, skill);
        wait(&mut r, 130);
        stage(&mut r, 900, playing, 1.4, 0.);
        for time in [150, 170, 190] {
            wait(&mut r, time);
            refuse(&mut r, skill);
        }
        wait(&mut r, 300);
        assert_eq!((shown(&r), ends(&mut r)), (Some(playing), 0), "{class}");
        g.close(&mut r.dispatch).unwrap();
    }
}

#[test]
fn an_answer_later_than_expected_brings_the_skill_back() {
    let (mut r, g) = rig(10, "brawler", "female/elin/Brawler", 60.);
    press(&mut r, 100900);
    wait(&mut r, 70);
    let playing = shown(&r).unwrap();
    refuse(&mut r, 100900);
    wait(&mut r, 250);
    assert_eq!(shown(&r), None);
    stage(&mut r, 900, playing, 1.4, 0.);
    wait(&mut r, 260);
    assert_eq!(shown(&r), Some(playing));
    g.close(&mut r.dispatch).unwrap();
}

#[test]
fn a_press_that_was_too_early_here_but_not_for_the_server_is_shown() {
    // Valkyrie's skills all chain, so this one was never shown before.
    let (mut r, g) = rig(12, "valkyrie", "female/elin/Valkyrie", 100.);
    press(&mut r, 66200);
    wait(&mut r, 110);
    let first = shown(&r).unwrap();
    stage(&mut r, 900, first, 1.4, 0.);
    wait(&mut r, 120);
    r.dispatch.emitted_packets.clear();
    press(&mut r, 96100);
    wait(&mut r, 145);
    let out = take(&mut r);
    assert!(out.iter().any(|(name, _)| name == "S_CANNOT_START_SKILL"));
    assert!(out.iter().any(|(name, _)| name == "C_START_SKILL"));
    wait(&mut r, 225);
    r.packet(
        "S_ACTION_END",
        json!({"gameId":111,"id":900,"skill":first,"type":4,"loc":{"x":100.,"y":100.,"z":0.},"w":0.}),
        false,
    );
    stage(&mut r, 901, 96130, 1.4, 0.);
    wait(&mut r, 230);
    assert_eq!(shown(&r), Some(96130));
    g.close(&mut r.dispatch).unwrap();
}

#[test]
fn the_speed_of_the_server_counts() {
    let length = |speed: f64| {
        let (mut r, g) = rig(5, "archer", "male/human/Archer", 50.);
        press(&mut r, 51000);
        wait(&mut r, 60);
        let playing = shown(&r).unwrap();
        stage(&mut r, 900, playing, speed, 0.);
        let mut time = 60;
        while shown(&r) == Some(playing) {
            time += 1;
            r.advance(time);
        }
        g.close(&mut r.dispatch).unwrap();
        time as f64
    };
    let shown_at = r_speed();
    let (same, faster) = (length(shown_at), length(shown_at * 1.2));
    assert!((same / faster - 1.2).abs() < 0.02, "{same} {faster}");
}
/// The speed Archer 5 is shown at here.
fn r_speed() -> f64 {
    let (mut r, g) = rig(5, "archer", "male/human/Archer", 50.);
    press(&mut r, 51000);
    wait(&mut r, 40);
    let speed = r.host.kernel.core.action_snap().speed_real;
    g.close(&mut r.dispatch).unwrap();
    speed
}

#[test]
fn a_position_is_only_corrected_by_the_same_skill() {
    // The server still stands in the first skill while the player already moves in the next.
    let (mut r, g) = rig(10, "brawler", "female/elin/Brawler", 200.);
    press(&mut r, 100900);
    wait(&mut r, 210);
    let first = shown(&r).unwrap();
    stage(&mut r, 900, first, 1.4, 0.);
    wait(&mut r, 900);
    press(&mut r, 220100);
    wait(&mut r, 930);
    assert_eq!(shown(&r).unwrap() / 10000, 22);
    let location = |r: &mut Rig, x: f64| {
        r.packet(
            "C_PLAYER_LOCATION",
            json!({"loc":{"x":x,"y":100.,"z":0.},"dest":{"x":x,"y":100.,"z":0.},"w":0.}),
            false,
        )
        .is_some()
    };
    assert!(location(&mut r, 180.));
    // Once it plays the same skill and says how far that goes, more than that is still too far.
    let second = shown(&r).unwrap();
    wait(&mut r, 1100);
    stage(&mut r, 901, second, 1.4, 50.);
    assert!(!location(&mut r, 400.));
    g.close(&mut r.dispatch).unwrap();
}

/// Plays `skill` on a server that refuses it until `busy` ms after the first request. Returns what
/// was on screen, each time that changed.
fn play(r: &mut Rig, skill: u32, ping: u64, busy: u64, until: u64) -> Vec<Option<u32>> {
    let from = r.host.now() - START;
    let mut seen: Vec<Option<u32>> = vec![];
    let mut answers = std::collections::VecDeque::<(u64, bool)>::new();
    let (mut first, mut accepted) = (None, false);
    r.dispatch.emitted_packets.clear();
    press(r, skill);
    for time in from..from + until {
        if time > from {
            r.advance(time);
        }
        while answers.front().is_some_and(|(at, _)| *at == time) {
            if answers.pop_front().unwrap().1 {
                let playing = seen.iter().flatten().next().copied().unwrap();
                let speed = r.host.kernel.core.action_snap().speed_real;
                stage(r, 900, playing, speed, 0.);
            } else {
                refuse(r, skill);
            }
        }
        if seen.last() != Some(&shown(r)) {
            seen.push(shown(r));
        }
        for (name, _) in take(r) {
            if name == "C_START_SKILL" {
                let yes = !accepted && time >= *first.get_or_insert(time) + busy;
                accepted |= yes;
                answers.push_back((time + ping, yes));
            }
        }
    }
    seen
}

#[test]
fn a_ninja_skill_stays_for_as_long_as_it_is_repeated() {
    // The ninja modules repeat a skill until the server takes it, much longer than the others.
    for skill in [50100, 80100, 90100, 160100, 180100, 230100] {
        let (mut r, g) = rig(11, "ninja", "female/elin/Ninja", 100.);
        assert_eq!(play(&mut r, skill, 100, 200, 350), [None, Some(skill)]);
        g.close(&mut r.dispatch).unwrap();
    }
    // This one is only repeated for a moment. Without a yes it is taken back.
    let (mut r, g) = rig(11, "ninja", "female/elin/Ninja", 100.);
    assert_eq!(play(&mut r, 170100, 100, 10000, 700), [None, Some(170100), None]);
    g.close(&mut r.dispatch).unwrap();
}

fn buffed(job: u32, class: &str, file: &str, buff: u32) -> (Rig, Arc<Graph>) {
    let (mut r, g) = rig(job, class, file, 60.);
    *r.records.lock().unwrap() = json!({"abnormality":{(buff.to_string()):{"id":buff,"time":20000,"bySkillCategory":[],"AbnormalityEffect":[]}}});
    r.packet(
        "S_ABNORMALITY_BEGIN",
        json!({"target":111,"source":111,"id":buff,"duration":20000,"stacks":1}),
        false,
    );
    (r, g)
}

#[test]
fn a_skill_that_a_buff_turned_into_another_one_is_recognized() {
    let warrior = (0, "warrior", "male/human/Warrior");
    for ((job, class, file), pressed, played, buff) in [
        (warrior, 40900, 360100, 100801),
        (warrior, 281000, 390100, 100201),
        (warrior, 300900, 380100, 100801),
        ((4, "sorcerer", "male/human/Sorcerer"), 61000, 320100, 500150),
        ((9, "gunner", "female/elin/Gunner"), 10100, 420101, 10152340),
        ((10, "brawler", "female/elin/Brawler"), 270100, 240131, 31120),
    ] {
        let (mut r, g) = buffed(job, class, file, buff);
        assert_eq!(play(&mut r, pressed, 60, 60, 400), [None, Some(played)]);
        g.close(&mut r.dispatch).unwrap();
        // Refused for good, it stops like any other.
        let (mut r, g) = buffed(job, class, file, buff);
        assert_eq!(play(&mut r, pressed, 60, 10000, 400), [None, Some(played), None]);
        g.close(&mut r.dispatch).unwrap();
    }
    // Pressed too early here, but not for the server.
    let (mut r, g) = buffed(0, "warrior", "male/human/Warrior", 100801);
    press(&mut r, 110100);
    wait(&mut r, 70);
    stage(&mut r, 900, 110100, 1.4, 0.);
    wait(&mut r, 80);
    r.dispatch.emitted_packets.clear();
    press(&mut r, 300900);
    wait(&mut r, 100);
    let out = take(&mut r);
    assert!(out.iter().any(|(name, _)| name == "S_CANNOT_START_SKILL"));
    assert!(out.iter().any(|(name, _)| name == "C_START_SKILL"));
    stage(&mut r, 901, 380130, 1.4, 0.);
    wait(&mut r, 150);
    assert_eq!(shown(&r), Some(380130));
    g.close(&mut r.dispatch).unwrap();
}

#[test]
fn an_evasive_roll_is_brought_back_too_but_not_a_block_that_is_over() {
    let (mut r, g) = rig(0, "warrior", "male/human/Warrior", 60.);
    press(&mut r, 20100);
    wait(&mut r, 70);
    let playing = shown(&r).unwrap();
    refuse(&mut r, 20100);
    wait(&mut r, 250);
    assert_eq!(shown(&r), None);
    stage(&mut r, 900, playing, 1.4, 150.);
    wait(&mut r, 260);
    assert_eq!(shown(&r), Some(playing));
    g.close(&mut r.dispatch).unwrap();

    let (mut r, g) = rig(0, "warrior", "male/human/Warrior", 60.);
    let key = |r: &mut Rig, press: bool| {
        r.packet(
            "C_PRESS_SKILL",
            json!({"skill":200200,"press":press,"loc":{"x":100.,"y":100.,"z":0.},"dest":{"x":0.,"y":0.,"z":0.},"w":0.}),
            false,
        );
    };
    key(&mut r, true);
    wait(&mut r, 70);
    let playing = shown(&r).unwrap();
    refuse(&mut r, 200200);
    wait(&mut r, 250);
    key(&mut r, false);
    wait(&mut r, 260);
    stage(&mut r, 900, playing, 1.4, 0.);
    wait(&mut r, 270);
    assert_eq!(shown(&r), None);
    g.close(&mut r.dispatch).unwrap();
}

/// Whether the server gets to know that the player is at `x`.
fn tells(r: &mut Rig, x: f64) -> bool {
    r.packet(
        "C_PLAYER_LOCATION",
        json!({"loc":{"x":x,"y":100.,"z":0.},"dest":{"x":x,"y":100.,"z":0.},"w":0.}),
        false,
    )
    .is_some()
}

#[test]
fn a_dash_that_never_happened_does_not_move_the_player_for_the_server() {
    // Lancer and Berserker aren't put back when a dash is refused.
    for (job, class, file, first, dash, at) in [
        (1, "lancer", "male/human/Lancer", 50100, 260100, 500),
        (3, "berserker", "male/human/Berserker", 10100, 250100, 300),
    ] {
        let (mut r, g) = rig(job, class, file, 100.);
        press(&mut r, first);
        wait(&mut r, 110);
        let playing = shown(&r).unwrap();
        stage(&mut r, 900, playing, 1.4, 0.);
        wait(&mut r, at);
        press(&mut r, dash);
        wait(&mut r, at + 50);
        assert_eq!(shown(&r).unwrap() / 10000, dash / 10000, "{class}");
        assert!(tells(&mut r, 300.), "{class}");
        wait(&mut r, at + 100);
        refuse(&mut r, dash);
        wait(&mut r, at + 130);
        assert_eq!(shown(&r), None, "{class}");
        assert!(!tells(&mut r, 300.), "{class}");
        g.close(&mut r.dispatch).unwrap();
    }
    // The same for a skill that the server doesn't answer at all.
    let (mut r, g) = rig(10, "brawler", "female/elin/Brawler", 100.);
    press(&mut r, 100900);
    wait(&mut r, 110);
    let playing = shown(&r).unwrap();
    stage(&mut r, 900, playing, 1.4, 0.);
    wait(&mut r, 900);
    press(&mut r, 220100);
    wait(&mut r, 930);
    assert!(tells(&mut r, 180.));
    wait(&mut r, 1250);
    assert_eq!(shown(&r).unwrap() / 10000, 22);
    assert!(!tells(&mut r, 180.));
    g.close(&mut r.dispatch).unwrap();
}
