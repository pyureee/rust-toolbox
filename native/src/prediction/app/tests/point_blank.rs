//! Point Blank is one key with two casts: forward (40801), then back (40803, or 40804 out of the first
//! one). The game sends the second one while it has the buff 10152000. The server here answers like the
//! one in a recorded fight: it keeps that buff for its full time when the first cast ends, and starts
//! the cooldown when the buff is used or over.
use super::lifecycle::{gunner, take};
use super::*;
use serde_json::Value;
use std::collections::BTreeMap;

const FORWARD: u32 = 40801;
const READY: u32 = 10152000;
const MOVING: u32 = 10152001;
const COOLDOWN: u64 = 5826;
/// The versions in the order of the recorded answer.
const VERSIONS: [u32; 8] = [40800, 40801, 40802, 40803, 40804, 40830, 40803, 40804];

enum Event {
    Press(u32),
    Buff(u32),
    End(u32),
    Expire(u32),
}
struct Game {
    r: Rig,
    g: Arc<Graph>,
    ping: u64,
    now: u64,
    events: BTreeMap<(u64, u32), Event>,
    count: u32,
    // What the game knows.
    ready: bool,
    cooling: u64,
    seen: Vec<u32>,
    icon: Vec<u32>,
    // What the server knows.
    action: Option<(u32, u32, u64)>,
    buff: Option<u32>,
    cooldown: u64,
    casts: Vec<u32>,
}
impl Game {
    fn new(ping: u64) -> Option<Self> {
        let (mut r, g) = gunner()?;
        r.host.kernel.ping.set_values(ping as f64, (ping / 10) as f64);
        let buff = |id: u32, effects: Value| json!({"id": id, "kind": id, "level": 1, "time": "2100", "infinity": false, "bySkillCategory": [], "AbnormalityEffect": effects});
        *r.records.lock().unwrap() = json!({"abnormality": {
            "10152000": buff(READY, json!([{"type": "261", "method": "2", "value": "91004"}])),
            "10152001": buff(MOVING, json!([])),
            "10152002": buff(10152002, json!([])),
        }});
        r.packet("S_ITEMLIST", json!({
            "gameId": 111, "container": 14, "pocket": 0, "size": 1, "first": true, "more": false, "money": 0,
            "items": [{"id": 1, "slot": 1, "dbid": 10, "hasEtching": false, "crystals": [], "passivitySet": 0, "passivitySets": []}]
        }), false);
        r.packet("S_SKILL_LIST", json!({"skills": [{"id": 40800, "active": true}]}), false);
        r.packet("S_PLAYER_STAT_UPDATE", json!({"attackSpeed": 95, "attackSpeedBonus": 36, "stamina": 5000}), false);
        r.packet("S_USER_STATUS", json!({"gameId": 111, "status": 1}), false);
        r.dispatch.emitted_packets.clear();
        Some(Self {
            r, g, ping, now: 0, events: BTreeMap::new(), count: 0,
            ready: false, cooling: 0, seen: vec![], icon: vec![],
            action: None, buff: None, cooldown: 0, casts: vec![],
        })
    }
    fn later(&mut self, delay: u64, event: Event) {
        self.count += 1;
        self.events.insert((self.now + delay, self.count), event);
    }
    fn receive(&mut self, name: &str, event: &Value) {
        match name {
            "S_ABNORMALITY_BEGIN" | "S_ABNORMALITY_REFRESH" if id(&event["id"]) == READY => self.ready = true,
            "S_ABNORMALITY_END" if id(&event["id"]) == READY => self.ready = false,
            "S_ACTION_STAGE" => self.seen.push(id(&event["skill"])),
            "S_START_COOLTIME_SKILL" => {
                self.icon.push(id(&event["skill"]));
                self.cooling = self.now + u64::from(id(&event["cooldown"]));
            }
            "S_DECREASE_COOLTIME_SKILL" => self.cooling = self.now + u64::from(id(&event["cooldown"])),
            _ => {}
        }
    }
    fn flush(&mut self) {
        for (name, event) in take(&mut self.r) {
            if name.starts_with("C_") {
                if name == "C_START_SKILL" {
                    self.later(self.ping, Event::Press(id(&event["skill"])));
                }
            } else {
                self.receive(&name, &event);
            }
        }
    }
    fn server(&mut self, name: &str, event: Value) {
        let told = self.r.packet(name, event, false);
        self.flush();
        if let Some(bytes) = told {
            let event = super::lifecycle::decode(&mut self.r, name, &bytes);
            self.receive(name, &event);
        }
    }
    fn server_end(&mut self, kind: u32) {
        let Some((action, skill, _)) = self.action.take() else { return };
        self.server("S_ACTION_END", json!({"gameId": 111, "skill": {"id": skill, "type": 1}, "type": kind, "id": action, "loc": {"x": 1, "y": 2, "z": 3}, "w": 1}));
        if skill == FORWARD || skill == 40830 {
            self.server("S_ABNORMALITY_END", json!({"target": 111, "id": MOVING}));
        }
    }
    fn server_cooldown(&mut self) {
        self.buff = None;
        self.cooldown = self.now + COOLDOWN;
        for skill in VERSIONS {
            self.server("S_START_COOLTIME_SKILL", json!({"skill": skill, "cooldown": COOLDOWN}));
        }
        self.server("S_ABNORMALITY_END", json!({"target": 111, "id": READY}));
    }
    fn server_press(&mut self, skill: u32) {
        let mut cast = skill;
        if let Some((_, current, _)) = self.action {
            // The same press sent again, or the second cast out of the first one.
            if current != FORWARD || skill != 40803 {
                return;
            }
            cast = 40804;
        }
        // Out of the first cast the second one is a chain, which does not need the buff.
        if self.cooldown > self.now || cast == 40803 && self.buff.is_none() {
            return self.server("S_CANNOT_START_SKILL", json!({"skill": {"id": skill, "type": 1}}));
        }
        self.server_end(4);
        if self.buff.is_some() || cast != FORWARD {
            self.server_cooldown();
        }
        self.count += 1;
        let action = self.count;
        self.action = Some((action, cast, self.now));
        self.casts.push(cast);
        self.server("S_ACTION_STAGE", json!({"gameId": 111, "skill": {"id": cast, "type": 1}, "stage": 0, "speed": 1.31, "projectileSpeed": 1.31, "id": action, "loc": {"x": 1, "y": 2, "z": 3}, "w": 1}));
        if cast == FORWARD {
            self.later(393, Event::Buff(action));
        }
        self.later(if cast == FORWARD { 1158 } else { 916 }, Event::End(action));
    }
    fn until(&mut self, time: u64) {
        while self.now < time {
            self.now += 1;
            for _ in 0..3 {
                self.r.advance(self.now);
            }
            self.flush();
            while let Some(entry) = self.events.first_entry().filter(|entry| entry.key().0 <= self.now) {
                match entry.remove() {
                    Event::Press(skill) => self.server_press(skill),
                    Event::Buff(action) if self.action.is_some_and(|current| current.0 == action) => {
                        for id in [READY, MOVING] {
                            self.server("S_ABNORMALITY_BEGIN", json!({"target": 111, "source": 111, "id": id, "duration": 2100, "stacks": 1}));
                        }
                        self.buff = Some(action);
                        self.later(2100, Event::Expire(action));
                    }
                    Event::End(action) if self.action.is_some_and(|current| current.0 == action) => self.server_end(0),
                    Event::Expire(action) if self.buff == Some(action) => self.server_cooldown(),
                    _ => {}
                }
            }
        }
    }
    /// The key. The game itself does not send it while the icon is on cooldown.
    fn press(&mut self, time: u64) {
        self.until(time);
        if self.cooling > self.now {
            return;
        }
        let skill = if self.ready { 40803 } else { FORWARD };
        let event = json!({"skill": skill, "loc": {"x": 1, "y": 2, "z": 3}, "dest": {"x": 0, "y": 0, "z": 0}, "w": 1, "moving": false, "continue": false});
        if self.r.packet("C_START_SKILL", event, false).is_some() {
            self.later(self.ping, Event::Press(skill));
        }
        self.flush();
    }
    fn close(mut self) {
        assert!(self.r.host.runtime.errors().is_empty(), "{:?}", self.r.host.runtime.errors());
        self.g.close(&mut self.r.dispatch).unwrap();
    }
}

#[test]
fn the_second_press_is_the_second_cast_however_long_you_wait() {
    for ping in [5, 14, 75, 147, 250] {
        // While the first cast runs, right after it, as late as in the recording, and later than that.
        for wait in [400, 900, 1175, 1300, 1758, 2100, 2350] {
            let Some(mut game) = Game::new(ping) else { return };
            game.press(1000);
            game.press(1000 + wait);
            game.until(6000);
            assert_eq!(game.casts.first(), Some(&FORWARD), "ping {ping}, wait {wait}");
            assert!(matches!(game.casts[1..], [40803 | 40804]), "ping {ping}, wait {wait}: {:?}", game.casts);
            // 40803 and 40804 are the same cast, after the first one and out of it.
            assert!(matches!(game.seen[..], [FORWARD, 40803 | 40804]), "ping {ping}, wait {wait}: {:?}", game.seen);
            game.close();
        }
    }
}

#[test]
fn holding_the_key_does_both_casts_once() {
    for ping in [5, 14, 75, 147, 250] {
        let Some(mut game) = Game::new(ping) else { return };
        for time in (1000..5000).step_by(30) {
            game.press(time);
        }
        assert_eq!(game.casts, [FORWARD, 40804], "ping {ping}");
        assert_eq!(game.seen, game.casts, "ping {ping}");
        game.close();
    }
}

#[test]
fn the_cooldown_starts_when_the_second_cast_was_not_used() {
    for ping in [5, 14, 75, 147, 250] {
        let Some(mut game) = Game::new(ping) else { return };
        game.press(1000);
        // The time is over for the game first, and then the server says so.
        game.until(1500 + ping);
        while game.ready {
            game.until(game.now + 1);
        }
        let over = 1000 + ping + 393 + 2100;
        assert!((over - ping - ping / 10..over + 5).contains(&game.now), "ping {ping}: {} instead of {over}", game.now);
        for time in (game.now + 1..5000).step_by(30) {
            game.press(time);
        }
        assert_eq!(game.casts, [FORWARD], "ping {ping}");
        assert_eq!(game.seen, [FORWARD], "ping {ping}");
        // Ready again after the cooldown, from the start.
        game.press(1000 + ping + 393 + 2100 + COOLDOWN + 50);
        game.press(game.now + 1758);
        game.until(game.now + 1000);
        assert_eq!(game.casts, [FORWARD, FORWARD, 40803], "ping {ping}");
        game.close();
    }
}

#[test]
fn its_icon_starts_once_for_every_version() {
    for ping in [5, 14, 75, 147, 250] {
        let Some(mut game) = Game::new(ping) else { return };
        for round in 0..3 {
            game.icon.clear();
            game.press(1000 + round * 12_000);
            game.press(1000 + round * 12_000 + 1758);
            let second = game.now;
            game.until(second + 4);
            assert_eq!(game.icon.len(), if round > 0 { 6 } else { 0 }, "ping {ping}, use {round}");
            game.until(second + 9000);
            let mut icon = game.icon.clone();
            icon.sort();
            if round == 0 {
                // The server itself names two of them twice.
                icon.dedup();
            }
            assert_eq!(icon, [40800, 40801, 40802, 40803, 40804, 40830], "ping {ping}, use {round}");
        }
        assert_eq!(game.casts, [FORWARD, 40803].repeat(3), "ping {ping}");
        game.close();
    }
}

#[test]
fn three_presses_are_never_three_casts() {
    for ping in [14, 147] {
        for second in [60, 200, 420, 900, 1300] {
            for third in [60, 200, 420, 900, 1300] {
                let Some(mut game) = Game::new(ping) else { return };
                game.press(1000);
                game.press(1000 + second);
                game.press(1000 + second + third);
                game.until(1000 + second + third + 700);
                let backs = game.casts.iter().filter(|cast| **cast != FORWARD).count();
                assert!(game.casts.len() - backs == 1 && backs <= 1, "ping {ping}, {second} and {third}: {:?}", game.casts);
                assert_eq!(game.seen.len(), game.casts.len(), "ping {ping}, {second} and {third}: {:?}", game.seen);
                game.close();
            }
        }
    }
}
