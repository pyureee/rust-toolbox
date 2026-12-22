//! The timing math runs everywhere. The packet tests need the reference folder.
use super::*;
use crate::prediction::{
    app::{ClassPolicies, Graph},
    test_support::Rig,
};
use serde_json::json;

const EPOCH: u64 = 1700000001000;
const PINGS: [u64; 6] = [10, 30, 60, 100, 150, 200];

fn step(duration: i32, distance: f64) -> TypedAnimStep {
    TypedAnimStep { duration, xy_rate: 1., z_rate: 1., distance }
}

#[test]
fn window_matches_the_reports_of_logged_casts() {
    let steps = [step(688, 0.), step(377, 100.), step(377, 100.)];
    // Attack speed and first ordinary blocked report, from 123_1 and 123_2.
    for (speed, reported) in [
        (1.816, 408.), (2.099, 356.), (2.158, 336.), (2.205, 347.), (2.358, 307.), (2.594, 291.),
    ] {
        let (moves, due) = window(&steps, speed).unwrap();
        assert!(moves < reported && reported < due, "{speed}: {moves} {reported} {due}");
    }
    assert!(window(&steps, 0.).is_none());
    assert!(window(&steps, f64::NAN).is_none());
    assert!(window(&steps[..1], 2.).is_none());
    assert!(window(&steps[1..], 2.).is_none());
}

struct Test {
    rig: Rig,
    graph: Arc<Graph>,
    started: u64,
}

impl Test {
    /// A running local Onslaught, not yet answered by the server.
    fn new(ping: u64) -> Option<Self> {
        let table = crate::test_env::reference_path(
            "mods/ping-remover-legacy/skills/male/human/Lancer.json",
        )?;
        let policies = Arc::new(ClassPolicies::default());
        let mut rig = Rig::with_policies(1, Some(policies.contracts(false)))?;
        rig.host.kernel.settings.mutate(|settings| {
            settings["lancer_entry_precast"] =
                json!({"enabled":true,"keyboard":{"enabled":false}});
        });
        let graph = Graph::install(
            &rig.root(),
            rig.host.clone(),
            &mut rig.dispatch,
            policies,
            crate::prediction::keyboard::Parameters {
                factory: Arc::new(crate::prediction::app::tests::NoInput),
                pid: 0,
                wake: Default::default(),
            },
        )
        .unwrap();
        let mut table =
            crate::prediction::skills::table::parse(&std::fs::read(table).unwrap()).unwrap();
        for data in table.as_object_mut().unwrap().values_mut() {
            data["noNeedWeapon"] = json!(true);
        }
        rig.host.kernel.tables.replace(table, json!({})).unwrap();
        rig.packet(
            "S_PLAYER_STAT_UPDATE",
            json!({"stamina":5000,"attackSpeed":100,"attackSpeedBonus":20}),
            false,
        );
        for _ in 0..30 {
            rig.host.kernel.ping.add_result(ping as f64);
        }
        let mut test = Self { rig, graph, started: 0 };
        test.rig.packet(
            "C_START_SKILL",
            json!({"skill":30200,"loc":{"x":0,"y":0,"z":0},"w":0,"continue":false}),
            false,
        );
        for t in 1..2000 {
            if test.skill() == Some(30230) {
                test.started = test.rig.host.now() - EPOCH;
                test.reports();
                return Some(test);
            }
            test.rig.advance(t);
        }
        panic!("Onslaught never started");
    }
    fn skill(&self) -> Option<u32> {
        let action = self.rig.host.kernel.core.action_snap();
        action.in_action.then_some(action.last_stage_skill)
    }
    fn due(&self) -> u64 {
        let elapsed = self.rig.host.now() - EPOCH - self.started;
        elapsed + running(&self.rig.host).unwrap().unwrap().remaining.ceil() as u64
    }
    fn report(&mut self, x: f64) {
        let sent = self.rig.packet(
            "C_NOTIFY_LOCATION_IN_ACTION",
            json!({"skill":30230,"stage":0,"loc":{"x":x,"y":0,"z":0},"w":0}),
            false,
        );
        assert!(sent.is_some(), "the original report must still leave at once");
    }
    fn answer(&mut self, speed: f64) {
        self.rig.packet(
            "S_ACTION_STAGE",
            json!({"gameId":111,"id":900,"skill":{"id":30230,"type":1},"stage":0,
                "speed":speed,"projectileSpeed":speed,"loc":{"x":0,"y":0,"z":0},"w":0}),
            false,
        );
    }
    /// X of every repeated report since the last call.
    fn reports(&mut self) -> Vec<f64> {
        std::mem::take(&mut self.rig.dispatch.emitted_packets)
            .into_iter()
            .filter(|p| p.outgoing)
            .filter_map(|p| {
                let opcode = u16::from_le_bytes([p.data[2], p.data[3]]);
                let (name, version) = self.rig.dispatch.resolve_message(opcode).unwrap();
                if name != "C_NOTIFY_LOCATION_IN_ACTION" {
                    return None;
                }
                let (_, def) =
                    self.rig.dispatch.get_compiled_definition(&name, Some(version)).unwrap();
                let data = crate::game_model::value(&toolbox_core::FieldValue::Object(
                    def.parse(&p.data).unwrap(),
                ));
                assert_eq!(id(&data["skill"]), 30230);
                data["loc"]["x"].as_f64()
            })
            .collect()
    }
    /// Runs from one cast time to another; returns (time, x) of each repeat.
    fn run(&mut self, from: u64, to: u64) -> Vec<(u64, f64)> {
        let mut found = vec![];
        for t in from..=to {
            self.rig.advance(self.started + t);
            found.extend(self.reports().into_iter().map(|x| (t, x)));
        }
        found
    }
    fn close(mut self) {
        self.graph.close(&mut self.rig.dispatch).unwrap();
    }
}

#[test]
fn early_report_is_repeated_once_at_the_same_moment_for_every_ping() {
    // The server takes the cast at once, or up to 45 ms late as in the logs. The
    // repeat follows the server's movement: late by that delay, never by ping.
    for (ping, lag) in PINGS.into_iter().flat_map(|ping| [(ping, 0), (ping, 25), (ping, 45)]) {
        let Some(mut test) = Test::new(ping) else { return };
        let speed = test.rig.host.kernel.core.action_snap().speed_real;
        let due = test.due() + lag;
        let mut found = test.run(1, 6);
        test.report(22.);
        found.extend(test.run(7, ping + lag));
        test.answer(speed);
        found.extend(test.run(ping + lag + 1, 900));
        assert_eq!(found.len(), 1, "ping {ping}: {found:?}");
        assert!(found[0].0.abs_diff(due) <= 1, "ping {ping}: {found:?}, due {due}");
        // Anti-desync's usual 1.5 unit adjustment, applied only once.
        assert!((found[0].1 - 20.5).abs() < 0.01, "ping {ping}: {found:?}");
        test.close();
    }
}

#[test]
fn a_moving_character_and_an_ordinary_block_are_left_alone() {
    for ping in PINGS {
        // Moving: the game reports again as soon as it has made a step (3:19:05).
        let Some(mut test) = Test::new(ping) else { return };
        let action = test.rig.host.kernel.core.action_snap();
        let data = test.rig.host.kernel.tables.typed(30230).unwrap();
        let (moves, _) = window(&data.anim_seq[0], action.speed_real).unwrap();
        let next = moves as u64 + 34;
        let mut found = test.run(1, 5);
        test.report(20.);
        found.extend(test.run(6, next));
        test.report(38.);
        found.extend(test.run(next + 1, 900));
        assert!(found.is_empty(), "moving, ping {ping}: {found:?}");
        test.close();

        // Ordinary: the first report already comes after the wind-up.
        let mut test = Test::new(ping).unwrap();
        let speed = test.rig.host.kernel.core.action_snap().speed_real;
        let mut found = test.run(1, ping + 45);
        test.answer(speed);
        found.extend(test.run(ping + 46, next));
        test.report(0.);
        found.extend(test.run(next + 1, 900));
        assert!(found.is_empty(), "ordinary, ping {ping}: {found:?}");
        test.close();
    }
}

#[test]
fn a_late_speed_correction_moves_the_repeat() {
    for ping in [10, 100, 200] {
        let Some(mut test) = Test::new(ping) else { return };
        let speed = test.rig.host.kernel.core.action_snap().speed_real;
        let mut found = test.run(1, 6);
        test.report(22.);
        found.extend(test.run(7, ping));
        let before = test.due();
        test.answer(speed * 0.8);
        let due = test.due();
        assert!(due > before + 20, "speed was not corrected at ping {ping}");
        found.extend(test.run(ping + 1, 1200));
        assert_eq!(found.len(), 1, "ping {ping}: {found:?}");
        assert!(found[0].0.abs_diff(due) <= 1, "ping {ping}: {found:?}, due {due}");
        test.close();
    }
}

#[test]
fn nothing_is_repeated_after_a_teleport_death_or_disable() {
    for case in 0..3 {
        let Some(mut test) = Test::new(60) else { return };
        let mut found = test.run(1, 6);
        test.report(22.);
        found.extend(test.run(7, 100));
        match case {
            0 => {
                test.rig.packet(
                    "S_INSTANT_MOVE",
                    json!({"gameId":111,"loc":{"x":500,"y":0,"z":0},"w":0}),
                    false,
                );
            }
            1 => {
                test.rig.packet(
                    "S_CREATURE_LIFE",
                    json!({"gameId":111,"alive":false,"loc":{"x":0,"y":0,"z":0}}),
                    false,
                );
            }
            _ => test.rig.host.kernel.settings.mutate(|s| s["enabled"] = json!(false)),
        }
        found.extend(test.run(101, 900));
        assert!(found.is_empty(), "case {case}: {found:?}");
        test.close();
    }
}
