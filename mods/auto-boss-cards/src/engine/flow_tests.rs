//! Whole swaps, from packets in to packets out.
use super::{
    catalog::{Buff, Card, Combination, Limits, Passive, Query},
    damage::{Skill, Stat},
    tests::{fixture, Fixture},
    *,
};
use std::{
    collections::BTreeSet,
    time::{Duration, Instant},
};

const ME: u64 = 100;
const GIANT: Id = 1;
const DRAGON: Id = 3;
const ADD: &str = "C_ACTIVATE_CARD_COMBINE_LIST";
const REMOVE: &str = "C_DEACTIVATE_CARD_COMBINE_LIST";

fn passive(stat: Id, amount: f64, species: Id) -> Passive {
    Passive {
        kind: 0,
        method: 2,
        stat,
        amount,
        condition: 0,
        condition_value: 0.,
        species,
        size: "all".into(),
        probability: 1.,
        cooldown: None,
    }
}

/// Collections 10 and 11 fit giants, 20 and 21 fit dragons, 30 and 31 are weak but fit all.
fn small_catalog() -> Catalog {
    let mut catalog = Catalog::default();
    for (id, amount, species) in [
        (10, 3000., GIANT),
        (11, 3000., GIANT),
        (20, 3000., DRAGON),
        (21, 3000., DRAGON),
        (30, 100., 0),
        (31, 100., 0),
    ] {
        // A replacing bonus and an adding one, so that two together count in full.
        let stat = if id % 10 == 0 { 1101 } else { 152 };
        let mut bonus = passive(stat, amount, species);
        if stat == 152 {
            (bonus.method, bonus.amount, bonus.condition) = (3, 1. + amount / 100_000., 25);
        }
        catalog.passives.insert(id, bonus);
        catalog.combinations.insert(
            id,
            Combination {
                categories: vec![1],
                passives: vec![(id, 0)],
            },
        );
    }
    catalog.cards.insert(
        1,
        Card {
            category: 1,
            property: 1,
            level: 1,
            cost: 1,
            activation: 1,
            passives: vec![],
        },
    );
    catalog.levels.insert(
        1,
        Limits {
            slots: 1,
            duplicates: 1,
            cost: 1,
            combinations: 2,
        },
    );
    for template in [1000, 2000, 3000] {
        catalog.bosses.insert((dreadspire::ZONE, template));
    }
    catalog
}

fn npc(species: Id) -> Npc {
    Npc {
        species,
        size: "large".into(),
    }
}

struct Game {
    f: Fixture,
    now: Arc<AtomicU64>,
}

impl Game {
    /// A warrior whose cards, stats and skills are known, just after entering `continent`.
    fn new(continent: Id) -> Option<Self> {
        let now = Arc::new(AtomicU64::new(10_000));
        let clock = now.clone();
        let mut f = fixture(Arc::new(move || clock.load(Ordering::Relaxed)))?;
        let actor = &mut f.actor;
        actor.me = Character {
            id: ME,
            template: 10101,
            alive: true,
            loc: Some([0., 0., 0.]),
            ranks: Some(BTreeMap::from([(1, 1)])),
            ..Default::default()
        };
        actor.cards = Collection {
            cards_ready: true,
            combines_ready: true,
            owned: BTreeMap::from([(1, 1)]),
            presets: BTreeMap::from([(0, Selected::from([1]))]),
            active: Selected::from([30, 31]),
            preset: 0,
            level: 1,
        };
        actor.lookup.finish_with(small_catalog());
        actor.lookup.skills.insert(
            10101,
            vec![Skill {
                id: 10100,
                magical: false,
                physical_factor: 1.,
                magical_factor: 0.,
                weight: 100.,
            }],
        );
        actor.lookup.zones.insert(
            dreadspire::ZONE,
            BTreeMap::from([
                (1000, npc(GIANT)),
                (2000, npc(DRAGON)),
                (3000, npc(GIANT)),
                (201, npc(DRAGON)),
            ]),
        );
        let mut game = Self { f, now };
        game.see("S_LOAD_TOPO", json!({"zone": continent}));
        game.see("S_SPAWN_ME", json!({"gameId": ME, "alive": true, "loc": {"x":0.,"y":0.,"z":0.}}));
        game.see(
            "S_PLAYER_STAT_UPDATE",
            json!({
                "power": 300, "critPower": 2.0,
                "attackPhysicalMax": 60_000, "attackMagicalMax": 0,
                "critPowerPhysical": 1.5, "critPowerMagical": 1.0,
                "piercingPhysical": 3000, "piercingMagical": 0,
                "defenseReductionPhysical": 1000, "defenseReductionMagical": 0,
                "defensePhysical": 1000, "defenseMagical": 1000,
            }),
        );
        Some(game)
    }
    fn see(&mut self, name: &str, e: Value) {
        self.f.actor.observe(&mut self.f.d, name, &e).unwrap();
    }
    fn spawn(&mut self, game: u64, template: Id) {
        self.spawn_at(game, template, 100.);
    }
    fn spawn_at(&mut self, game: u64, template: Id, x: f64) {
        self.see(
            "S_SPAWN_NPC",
            json!({
                "gameId": game, "huntingZoneId": dreadspire::ZONE, "templateId": template,
                "aggressive": true, "loc": {"x": x, "y": 0., "z": 0.},
            }),
        );
    }
    fn walk(&mut self, x: f64) {
        self.see("C_PLAYER_LOCATION", json!({"loc": {"x": x, "y": 0., "z": 0.}}));
        self.pass(250);
    }
    fn fight(&mut self, on: bool) {
        self.see("S_USER_STATUS", json!({"gameId": ME, "status": u8::from(on)}));
    }
    fn live(&mut self, alive: bool) {
        self.see("S_CREATURE_LIFE", json!({"gameId": ME, "alive": alive}));
    }
    /// Waits for the plan and makes all changes.
    fn change_cards(&mut self) {
        self.pass(config::SETTLE_MS);
        self.think();
        self.finish();
    }
    /// How often the cards were asked for since the last call.
    fn asked_for_cards(&mut self) -> usize {
        let packets = self.f.d.drain_emitted_packets();
        let name = "C_REQUEST_OTHERS_CARD_DATA_WITH_GAMEID";
        packets.iter().filter(|p| self.f.d.name_for_opcode(p.opcode) == Some(name)).count()
    }
    fn say(&mut self, line: Id) {
        self.see("S_DUNGEON_EVENT_MESSAGE", json!({"message": format!("@dungeon:{line}")}));
    }
    fn pass(&mut self, ms: u64) {
        self.now.fetch_add(ms, Ordering::Relaxed);
        self.poll();
    }
    fn poll(&mut self) {
        self.f.actor.poll(&mut self.f.d).unwrap();
    }
    /// Polls until no calculation is running.
    fn think(&mut self) {
        let started = Instant::now();
        self.poll();
        while self.f.actor.computing.is_some() {
            assert!(started.elapsed() < Duration::from_secs(20), "never finished");
            std::thread::sleep(Duration::from_millis(1));
            self.poll();
        }
    }
    /// The changes sent since the last call.
    fn sent(&mut self) -> Vec<(String, Id)> {
        let packets = self.f.d.drain_emitted_packets();
        packets
            .into_iter()
            .filter_map(|p| {
                let name = self.f.d.name_for_opcode(p.opcode)?.to_owned();
                let change = ["C_MOUNT_CARD", "C_UNMOUNT_CARD", ADD, REMOVE].contains(&&*name);
                change.then(|| {
                    let fields = self.f.d.parse_packet(&name, Some(1), &p.data).unwrap();
                    let e = Value::Object(toolbox_plugin::game_model::packet(&fields));
                    (name, id(&e["id"]))
                })
            })
            .collect()
    }
    fn answer(&mut self, (name, id): &(String, Id)) {
        self.see(&name.replacen("C_", "S_", 1), json!({"id": id}));
    }
    /// Answers everything until nothing more is sent, and returns what was sent.
    fn finish(&mut self) -> Vec<(String, Id)> {
        let mut all = Vec::new();
        loop {
            let sent = self.sent();
            assert!(sent.len() <= 1, "more than one change at a time: {sent:?}");
            let Some(change) = sent.into_iter().next() else {
                return all;
            };
            self.answer(&change);
            all.push(change);
            assert!(all.len() < 10, "swaps never end");
        }
    }
    fn active(&self) -> Vec<Id> {
        self.f.actor.cards.active.iter().copied().collect()
    }
    /// Lets the mod plan ahead for all it knows.
    fn prepare(&mut self) {
        for _ in 0..40 {
            self.f.actor.next_prepare = 0;
            self.think();
        }
    }
    fn dungeon(&mut self, kinds: &[Id]) {
        self.f.actor.lookup.dungeon.continent = self.f.actor.continent;
        self.f.actor.lookup.dungeon.bosses = kinds.iter().map(|&species| npc(species)).collect();
    }
}

fn change(name: &str, id: Id) -> (String, Id) {
    (name.into(), id)
}

#[test]
fn each_confirmation_sends_the_next_change_at_once() {
    let Some(mut game) = Game::new(9000) else {
        return;
    };
    game.spawn(7, 1000);
    game.poll();
    assert!(game.sent().is_empty(), "several bosses can still appear");
    game.pass(config::SETTLE_MS);
    game.think();
    assert_eq!(game.sent(), [change(REMOVE, 30)]);
    // Nothing more goes out before the answer.
    game.pass(50);
    game.poll();
    assert!(game.sent().is_empty());
    // The answer sends the next one without a poll and without the clock moving.
    game.answer(&change(REMOVE, 30));
    assert_eq!(game.sent(), [change(REMOVE, 31)]);
    // The same answer again, or an unrelated one, sends nothing.
    game.answer(&change(REMOVE, 30));
    game.answer(&change(ADD, 77));
    game.see("S_DEACTIVATE_CARD_COMBINE_LIST", json!({"id": 77}));
    game.f.actor.cards.active.remove(&77);
    game.poll();
    assert!(game.sent().is_empty());
    game.answer(&change(REMOVE, 31));
    let rest = game.finish();
    assert_eq!(rest, [change(ADD, 10), change(ADD, 11)]);
    assert_eq!(game.active(), [10, 11]);
    game.pass(1000);
    assert!(game.sent().is_empty());
}

#[test]
fn a_snapshot_confirms_and_sends_only_once() {
    let Some(mut game) = Game::new(9000) else {
        return;
    };
    game.spawn(7, 1000);
    game.pass(config::SETTLE_MS);
    game.think();
    assert_eq!(game.sent(), [change(REMOVE, 30)]);
    let snapshot = json!({"gameId": ME, "combineList": [{"id": 31}]});
    game.see("S_ACTIVATE_CARD_COMBINE_LIST_DATA", snapshot.clone());
    assert_eq!(game.sent(), [change(REMOVE, 31)]);
    // The late normal answer and a second snapshot belong to the first change.
    game.answer(&change(REMOVE, 30));
    game.see("S_ACTIVATE_CARD_COMBINE_LIST_DATA", snapshot);
    game.poll();
    assert!(game.sent().is_empty());
}

#[test]
fn swaps_stop_for_combat_death_zone_change_and_manual_edits() {
    for stop in ["combat", "death", "zone", "manual", "timeout"] {
        let Some(mut game) = Game::new(9000) else {
            return;
        };
        game.spawn(7, 1000);
        game.pass(config::SETTLE_MS);
        game.think();
        assert_eq!(game.sent(), [change(REMOVE, 30)], "{stop}");
        match stop {
            "combat" => game.see("S_USER_STATUS", json!({"gameId": ME, "status": 1})),
            "death" => game.see("S_CREATURE_LIFE", json!({"gameId": ME, "alive": false})),
            "zone" => game.see("S_LOAD_TOPO", json!({"zone": 1})),
            "manual" => game.see(ADD, json!({"id": 21})),
            _ => {
                game.pass(config::ACK_TIMEOUT_MS - 1);
                assert!(game.f.actor.pending.is_some());
                game.pass(1);
                assert!(game.f.actor.pending.is_none() && !game.f.actor.cards.combines_ready);
            }
        }
        game.answer(&change(REMOVE, 30));
        game.pass(1000);
        game.think();
        assert!(game.sent().is_empty(), "{stop} did not stop the swap");
        if stop == "combat" {
            game.see("S_USER_STATUS", json!({"gameId": ME, "status": 0}));
            game.pass(config::SETTLE_MS);
            game.think();
            game.finish();
            assert_eq!(game.active(), [10, 11], "goes on after combat");
        }
    }
}

#[test]
fn plans_made_ahead_are_used_at_once_and_equal_fresh_ones() {
    let Some(mut game) = Game::new(9000) else {
        return;
    };
    game.dungeon(&[GIANT, DRAGON]);
    game.prepare();
    assert_eq!(game.f.actor.plans.len(), 2);
    assert!(game.sent().is_empty(), "planning ahead changes nothing");
    for species in [GIANT, DRAGON] {
        let (catalog, request) = game.f.actor.request(&npc(species)).unwrap();
        let kept = game.f.actor.plans.get(&catalog, &request).unwrap();
        assert_eq!(*kept, request.plan(&catalog, &AtomicBool::new(false)).unwrap());
    }
    game.spawn(8, 2000);
    game.pass(config::SETTLE_MS);
    assert!(game.f.actor.computing.is_none(), "calculated again");
    assert_eq!(game.sent(), [change(REMOVE, 30)]);
    game.answer(&change(REMOVE, 30));
    game.finish();
    assert_eq!(game.active(), [20, 21]);
}

#[test]
fn a_kept_plan_is_only_used_while_everything_it_was_made_from_is_the_same() {
    type Change = fn(&mut Actor);
    let changes: [(&str, Change); 10] = [
        ("owned", |a| {
            a.cards.owned.insert(2, 1);
        }),
        ("equipped", |a| {
            a.cards.presets.insert(0, Selected::new());
        }),
        ("active", |a| {
            a.cards.active.remove(&30);
        }),
        ("limits", |a| {
            let mut catalog = small_catalog();
            let mut limits = catalog.levels[&1];
            limits.combinations = 1;
            catalog.levels.insert(1, limits);
            a.lookup.catalog = Some(Arc::new(catalog));
        }),
        ("healer", |a| a.cfg.healer_mresist = 90_000.),
        ("pinned", |a| a.cfg.fixed_collection_effect = Some(30)),
        ("deck", |a| a.cfg.change_deck = true),
        ("stats", |a| a.me.stats.as_mut().unwrap().stats.values[Stat::Power as usize] += 5.),
        ("class", |a| {
            a.me.template = 10103;
            let skills = a.lookup.skills.remove(&10101).unwrap();
            a.lookup.skills.insert(10103, skills);
        }),
        ("size", |_| {}),
    ];
    for (what, edit) in changes {
        let Some(mut game) = Game::new(9000) else {
            return;
        };
        game.dungeon(&[GIANT]);
        game.prepare();
        assert_eq!(game.f.actor.plans.len(), 1);
        edit(&mut game.f.actor);
        let mut kind = npc(GIANT);
        if what == "size" {
            kind.size = "small".into();
        }
        let (catalog, request) = game.f.actor.request(&kind).unwrap();
        assert!(game.f.actor.plans.get(&catalog, &request).is_none(), "{what}");
    }
}

#[test]
fn planning_ahead_waits_its_turn() {
    let Some(mut game) = Game::new(9000) else {
        return;
    };
    // Not in combat, not while loading, not without stats, not for another dungeon.
    game.dungeon(&[GIANT, DRAGON]);
    game.see("S_USER_STATUS", json!({"gameId": ME, "status": 1}));
    game.prepare();
    assert_eq!(game.f.actor.plans.len(), 0);
    game.see("S_USER_STATUS", json!({"gameId": ME, "status": 0}));
    game.f.actor.cfg.enabled = false;
    game.f.actor.next_config_read = u64::MAX;
    game.prepare();
    assert_eq!(game.f.actor.plans.len(), 0);
    game.f.actor.cfg.enabled = true;
    game.f.actor.lookup.dungeon.continent = 1;
    game.f.actor.next_prepare = 0;
    let now = (game.f.actor.clock)();
    game.f.actor.prepare(now).unwrap();
    assert!(game.f.actor.computing.is_none());
    let stats = game.f.actor.me.stats.take();
    game.dungeon(&[GIANT, DRAGON]);
    game.prepare();
    assert_eq!(game.f.actor.plans.len(), 0);
    game.f.actor.me.stats = stats;

    // A real boss ends the plan being made ahead and goes first.
    let slow = Arc::new(AtomicBool::new(false));
    let (send, result) = mpsc::sync_channel(1);
    let (catalog, request) = game.f.actor.request(&npc(DRAGON)).unwrap();
    game.f.actor.computing = Some(Job {
        revision: None,
        catalog,
        request: Arc::new(request),
        stop: slow.clone(),
        result,
    });
    game.spawn(7, 1000);
    game.pass(config::SETTLE_MS);
    assert!(slow.load(Ordering::Relaxed), "kept the boss waiting");
    assert!(game.f.actor.computing.as_ref().unwrap().revision.is_none(), "two at once");
    send.send(Err(anyhow::anyhow!("stopped"))).unwrap();
    game.poll();
    assert_eq!(
        game.f.actor.computing.as_ref().map(|job| job.revision),
        Some(Some(game.f.actor.revision))
    );
    game.think();
    assert_eq!(game.sent(), [change(REMOVE, 30)]);
    assert!(!game.f.actor.blocked);
}

#[test]
fn a_boss_waits_for_its_own_plan_already_being_made() {
    let Some(mut game) = Game::new(9000) else {
        return;
    };
    let stop = Arc::new(AtomicBool::new(false));
    let (send, result) = mpsc::sync_channel(1);
    let (catalog, request) = game.f.actor.request(&npc(GIANT)).unwrap();
    let plan = request.plan(&catalog, &stop).unwrap();
    game.f.actor.computing = Some(Job {
        revision: None,
        catalog,
        request: Arc::new(request),
        stop: stop.clone(),
        result,
    });
    game.spawn(7, 1000);
    game.pass(config::SETTLE_MS);
    assert!(!stop.load(Ordering::Relaxed));
    send.send(Ok(plan)).unwrap();
    game.poll();
    assert!(game.f.actor.computing.is_none());
    assert_eq!(game.sent(), [change(REMOVE, 30)]);
}

#[test]
fn leaving_the_zone_ends_planning_and_drops_late_results() {
    let Some(mut game) = Game::new(9000) else {
        return;
    };
    game.spawn(7, 1000);
    game.pass(config::SETTLE_MS);
    let stop = game.f.actor.computing.as_ref().unwrap().stop.clone();
    game.see("S_LOAD_TOPO", json!({"zone": 1}));
    assert!(stop.load(Ordering::Relaxed));
    game.think();
    assert!(game.f.actor.plan.is_none() && !game.f.actor.apply && !game.f.actor.blocked);
    game.pass(1000);
    assert!(game.sent().is_empty());
}

#[test]
fn kept_plans_stay_few() {
    let Some(mut game) = Game::new(9000) else {
        return;
    };
    let many: Vec<Id> = (1..=40).collect();
    game.dungeon(&many);
    game.prepare();
    assert_eq!(game.f.actor.plans.len(), plans::KINDS);
    for power in 0..4 {
        game.f.actor.me.stats.as_mut().unwrap().stats.values[0] = 300. + f64::from(power);
        game.prepare();
    }
    assert_eq!(game.f.actor.plans.len(), 2 * plans::KINDS);
}

#[test]
fn a_stopped_plan_ends_with_an_error() {
    let Some(game) = Game::new(9000) else {
        return;
    };
    let (catalog, request) = game.f.actor.request(&npc(GIANT)).unwrap();
    assert!(request.plan(&catalog, &AtomicBool::new(true)).is_err());
}

#[test]
fn phantoms_and_their_lines_name_the_boss() {
    use dreadspire::{boss_of_message, boss_of_phantom};
    assert_eq!(boss_of_phantom(201), Some(1000));
    assert_eq!(boss_of_phantom(210), Some(10_000));
    assert_eq!(boss_of_phantom(200), None);
    assert_eq!(boss_of_phantom(211), None);
    assert_eq!(boss_of_message("@dungeon:9034010"), Some(1000));
    assert_eq!(boss_of_message("@Dungeon:9034044\u{b}x"), Some(10_000));
    assert_eq!(boss_of_message("@dungeon:9034011"), None);
    assert_eq!(boss_of_message("@dungeon:"), None);
    assert_eq!(boss_of_message("9034010"), None);
}

#[test]
fn an_announced_boss_gets_its_cards_before_it_appears_and_not_again() {
    for by_line in [false, true] {
        let Some(mut game) = Game::new(dreadspire::CONTINENT) else {
            return;
        };
        if by_line {
            game.say(9034015);
        } else {
            game.spawn(50, 202);
        }
        game.pass(config::SETTLE_MS);
        game.think();
        let first = game.sent();
        assert_eq!(first, [change(REMOVE, 30)]);
        // The boss appears in the middle of the swap, which simply goes on.
        game.spawn(51, 2000);
        assert_eq!(game.f.actor.target, Some(51));
        assert!(game.f.actor.expected.is_none());
        game.answer(&first[0]);
        game.finish();
        assert_eq!(game.active(), [20, 21]);
        // Hearing the line again during the fight does nothing.
        game.say(9034015);
        game.pass(1000);
        game.think();
        assert!(game.sent().is_empty());
        assert!(game.f.actor.expected.is_none());
        assert_eq!(game.f.actor.target, Some(51));
    }
}

#[test]
fn a_different_boss_than_announced_gets_its_own_cards() {
    let Some(mut game) = Game::new(dreadspire::CONTINENT) else {
        return;
    };
    game.say(9034015);
    game.pass(config::SETTLE_MS);
    game.think();
    assert_eq!(game.finish().len(), 4);
    assert_eq!(game.active(), [20, 21]);
    game.spawn(51, 1000);
    game.pass(config::SETTLE_MS);
    game.think();
    game.finish();
    assert_eq!(game.active(), [10, 11]);
    // A new line replaces an older one once no boss is there.
    game.see("S_DESPAWN_NPC", json!({"gameId": 51}));
    game.say(9034018);
    game.say(9034015);
    assert_eq!(game.f.actor.mobs[&EXPECTED].template, 2000);
    game.pass(config::SETTLE_MS);
    game.think();
    game.finish();
    assert_eq!(game.active(), [20, 21]);
}

#[test]
fn announcements_respect_every_stop() {
    // Another dungeon.
    let Some(mut game) = Game::new(9000) else {
        return;
    };
    game.say(9034010);
    assert!(game.f.actor.expected.is_none() && game.f.actor.target.is_none());

    let announced = || {
        let mut game = Game::new(dreadspire::CONTINENT).unwrap();
        game.say(9034010);
        assert_eq!(game.f.actor.target, Some(EXPECTED));
        game
    };
    let quiet = |game: &mut Game, why: &str| {
        game.pass(1000);
        game.think();
        assert!(game.sent().is_empty(), "{why}");
    };

    // The player changes cards: hands off, also when the boss appears.
    let mut game = announced();
    game.see(ADD, json!({"id": 21}));
    quiet(&mut game, "manual edit");
    game.spawn(51, 1000);
    quiet(&mut game, "manual edit, boss here");

    // The same while the zone is still being read.
    let mut game = Game::new(dreadspire::CONTINENT).unwrap();
    let zone = game.f.actor.lookup.zones.shift_remove(&dreadspire::ZONE).unwrap();
    game.say(9034010);
    assert!(game.f.actor.target.is_none() && game.f.actor.expected.is_some());
    game.see("S_CHANGE_CARD_PRESET", json!({"preset": 1}));
    game.see("S_CHANGE_CARD_PRESET", json!({"preset": 0}));
    game.f.actor.lookup.zones.insert(dreadspire::ZONE, zone);
    game.f.actor.choose_target(true);
    assert_eq!(game.f.actor.target, Some(EXPECTED));
    quiet(&mut game, "manual edit before the zone is known");
    game.spawn(51, 1000);
    quiet(&mut game, "manual edit before the zone is known, boss here");

    // Combat: waits until it ends.
    let mut game = announced();
    game.see("S_USER_STATUS", json!({"gameId": ME, "status": 1}));
    quiet(&mut game, "combat");
    game.see("S_USER_STATUS", json!({"gameId": ME, "status": 0}));
    game.pass(config::SETTLE_MS);
    game.think();
    assert_eq!(game.finish().len(), 4);

    // Death: forgotten. The boss itself counts after reviving.
    let mut game = announced();
    game.see("S_CREATURE_LIFE", json!({"gameId": ME, "alive": false}));
    assert!(game.f.actor.expected.is_none() && game.f.actor.target.is_none());
    game.say(9034010);
    assert!(game.f.actor.expected.is_none());
    quiet(&mut game, "death");
    game.see("S_CREATURE_LIFE", json!({"gameId": ME, "alive": true}));
    game.spawn(51, 1000);
    game.pass(config::SETTLE_MS);
    game.think();
    assert_eq!(game.finish().len(), 4);

    // Another zone.
    let mut game = announced();
    game.see("S_LOAD_TOPO", json!({"zone": 1}));
    assert!(game.f.actor.expected.is_none() && game.f.actor.mobs.is_empty());
    quiet(&mut game, "zone change");

    // The boss never comes.
    let mut game = announced();
    game.pass(dreadspire::WAIT_MS);
    assert!(game.f.actor.expected.is_none() && game.f.actor.target.is_none());
    quiet(&mut game, "expired");

    // A Phantom is not a target, its health bar neither.
    let mut game = announced();
    let bar = json!({"id": 60, "huntingZoneId": dreadspire::ZONE, "templateId": 201, "curHp": 5});
    game.see("S_BOSS_GAGE_INFO", bar);
    assert_eq!(game.f.actor.target, Some(EXPECTED));
}

#[test]
fn zone_and_dungeon_messages_are_read_from_real_packets() {
    let Some(mut game) = Game::new(1) else {
        return;
    };
    for (name, version, data) in [
        ("S_LOAD_TOPO", 3, json!({"zone": 9034, "loc": {"x":0,"y":0,"z":0}, "quick": false})),
        ("S_SPAWN_ME", 3, json!({"gameId": ME, "alive": true, "loc": {"x":0,"y":0,"z":0}})),
        (
            "S_DUNGEON_EVENT_MESSAGE",
            2,
            json!({"type": 33, "chat": false, "channel": 0, "message": "@dungeon:9034015"}),
        ),
    ] {
        let d = &mut game.f.d;
        assert_eq!(d.get_compiled_definition(name, None).unwrap().0, version);
        let event = packet::event(d, name, version, &data).unwrap();
        let bytes = d.write_packet_bytes(name, Some(version), &event).unwrap();
        let fields = d.parse_packet(name, Some(version), &bytes).unwrap();
        let e = Value::Object(toolbox_plugin::game_model::packet(&fields));
        game.see(name, e);
    }
    assert_eq!(game.f.actor.continent, dreadspire::CONTINENT);
    assert_eq!(game.f.actor.mobs[&EXPECTED].template, 2000);
}

#[test]
fn a_dungeon_is_read_once_from_the_client() {
    let Some(mut game) = Game::new(9000) else {
        return;
    };
    let row = |id: Id, species: Id| {
        json!({"attributes": {"id": id, "speciesId": species, "size": "Large", "showAggroTarget": true}})
    };
    let mut asked = Vec::new();
    for _ in 0..40 {
        game.think();
        let questions = std::mem::take(&mut *game.f.asked.lock().unwrap());
        for question in questions {
            let query = question["query"].as_str().unwrap().to_owned();
            let argument = question["arguments"][0].clone();
            let data = match &*query {
                "/ContinentData/Continent@id=?" => json!([{
                    "name": "Continent",
                    "attributes": {"id": 9000, "channelType": "dungeon"},
                    "children": [
                        {"name": "HuntingZone", "attributes": {"id": 434}},
                        {"name": "HuntingZone", "attributes": {"id": 500}},
                        {"name": "Other", "attributes": {"id": 501}},
                    ],
                }]),
                // Two of one kind, and one more kind.
                "/NpcData@huntingZoneId=?/Template@showAggroTarget=?" => {
                    json!([row(1, GIANT), row(2, 7), row(3, 7)])
                }
                _ => json!([]),
            };
            if query.contains("Continent") || query.contains("Npc") {
                asked.push((query, argument));
            }
            game.f
                .broker
                .receive(1, json!({"id": question["id"], "success": true, "data": data}))
                .unwrap();
        }
    }
    // Zone 434 was known already.
    assert_eq!(
        asked,
        [
            ("/ContinentData/Continent@id=?".into(), json!(9000)),
            ("/NpcData@huntingZoneId=?/Template@showAggroTarget=?".into(), json!(500)),
        ]
    );
    let dungeon = &game.f.actor.lookup.dungeon;
    assert_eq!(dungeon.bosses, [npc(GIANT), npc(DRAGON)]);
    assert_eq!(dungeon.others, [npc(DRAGON), npc(GIANT), npc(7)]);
    game.prepare();
    assert_eq!(game.f.actor.plans.len(), 3);
}

#[test]
fn only_dungeons_have_zones_to_read_ahead() {
    let value = |kind: &str, id: Id| {
        json!([{
            "attributes": {"id": id, "channelType": kind},
            "children": [{"name": "HuntingZone", "attributes": {"id": 434}}],
        }])
    };
    assert_eq!(catalog::dungeon_zones(&value("dungeon", 5), 5), [434].into());
    assert!(catalog::dungeon_zones(&value("channelingZone", 5), 5).is_empty());
    assert!(catalog::dungeon_zones(&value("dungeon", 6), 5).is_empty());
    assert!(catalog::dungeon_zones(&Value::Null, 5).is_empty());
}

#[test]
fn cooldowns_come_from_the_number_or_the_name() {
    let mut catalog = Catalog::default();
    let row = |id: Id, extra: Value| {
        let mut attributes = json!({"id": id, "type": 224, "method": 4, "value": 31, "prob": 0.1});
        attributes
            .as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        json!({"attributes": attributes})
    };
    catalog
        .load(
            &Query::Passives(vec![]),
            &json!([
                row(1, json!({"passivityCoolTime": 30000})),
                row(2, json!({"name": "치명타 쿨타임 45 초 지속"})),
                row(3, json!({"name": "쿨타임 없음, 쿨타임20초"})),
                row(4, json!({"name": "쿨타임"})),
                row(5, json!({})),
                row(6, json!({"passivityCoolTime": -1, "name": "쿨타임 5초"})),
                row(7, json!({"passivityCoolTime": 0, "name": "쿨타임 5초"})),
            ]),
        )
        .unwrap();
    let cooldowns: Vec<_> = catalog.passives.values().map(|p| p.cooldown).collect();
    assert_eq!(
        cooldowns,
        [Some(30_000.), Some(45_000.), Some(20_000.), None, None, Some(5000.), Some(0.)]
    );
    let request = Query::Passives(vec![1]).request();
    for field in ["passivityCoolTime", "name"] {
        assert!(request.attribute_filter.as_array().unwrap().contains(&json!(field)));
    }
}

#[test]
fn temporary_bonuses_count_by_their_share_of_the_fight() {
    use planner::proc_uptime;
    let near = |a: f64, b: f64| assert!((a - b).abs() < 5e-4, "{a} {b}");
    near(proc_uptime(0.1, 0.95, 10_000., Some(30_000.)), 0.261);
    // Starts at the first hit: once, or again and again.
    near(proc_uptime(1., 1., 21_000., None), 0.1);
    near(proc_uptime(1., 1., 21_000., Some(42_000.)), 0.5);
    near(proc_uptime(1., 1., 21_000., Some(0.)), 1.);
    near(proc_uptime(1., 1., 900_000., None), 1.);
    assert_eq!(proc_uptime(0., 1., 5000., None), 0.);
    assert_eq!(proc_uptime(1., 0., 5000., None), 0.);
    assert_eq!(proc_uptime(1., 1., 0., None), 0.);
    assert_eq!(proc_uptime(1., 1., f64::NAN, None), 0.);
    assert!(proc_uptime(1., 1., 5000., Some(f64::INFINITY)) > 0.);
}

#[test]
fn a_rare_strong_bonus_loses_to_a_steady_one_but_healers_want_its_full_defense() {
    let Some(mut game) = Game::new(9000) else {
        return;
    };
    let mut catalog = small_catalog();
    catalog.combinations.clear();
    for (id, bonus) in [
        (40, Passive { method: 4, probability: 0.1, ..passive(224, 90., 0) }),
        (41, passive(1001, 2000., 0)),
        (42, passive(1004, 2000., 0)),
    ] {
        catalog.passives.insert(id, bonus);
        catalog.combinations.insert(
            id,
            Combination { categories: vec![1], passives: vec![(id, 0)] },
        );
    }
    catalog.abnormalities.insert(
        90,
        Buff { kind: 0, duration: 10_000., effects: vec![(1001, 5000.), (1004, 5000.)] },
    );
    catalog.levels.get_mut(&1).unwrap().combinations = 1;
    game.f.actor.lookup.catalog = Some(Arc::new(catalog));
    let plan = |game: &Game| {
        let (catalog, request) = game.f.actor.request(&npc(GIANT)).unwrap();
        request.plan(&catalog, &AtomicBool::new(false)).unwrap()
    };
    assert_eq!(plan(&game).collections, Some(vec![41]));

    game.f.actor.me.template = 10107;
    let mut skills = game.f.actor.lookup.skills.remove(&10101).unwrap();
    skills[0].magical = true;
    game.f.actor.lookup.skills.insert(10107, skills);
    let healer = plan(&game);
    assert_eq!(healer.collections, Some(vec![40]));
    assert_eq!(healer.primary_gain, 5000.);
}

#[test]
fn the_class_decides_how_often_hits_are_critical() {
    let Some(mut game) = Game::new(9000) else {
        return;
    };
    let (_, request) = game.f.actor.request(&npc(GIANT)).unwrap();
    assert_eq!(request.model.crit_rate, 0.95);
    assert_eq!(request.mode.crit_rate, 0.95);
    // The average of normal and critical hits, worked out directly.
    let denom = 100_000. + 80_000. * (1. - 3000. / 13_000.) - 1000. - 11_800.;
    let hit = 1. + 60_000. / denom;
    let crit = 2. + 60_000. * 1.5 / denom;
    let expected = 4. * (0.05 * hit + 0.95 * crit);
    assert!((request.model.score(&[0.; damage::STATS.len()]) - expected).abs() < 1e-9);
    // A crit power bonus only helps the critical hits.
    let mut bonus = [0.; damage::STATS.len()];
    bonus[Stat::PhysicalCrit as usize] = 0.2;
    let expected = 4. * (0.05 * hit + 0.95 * (crit + 60_000. * 0.2 / denom));
    assert!((request.model.score(&bonus) - expected).abs() < 1e-9);
    game.f.actor.cfg.healer_mresist = 100_000.;
    let (_, request) = game.f.actor.request(&npc(GIANT)).unwrap();
    assert_eq!(request.model.healer.unwrap().flat(), 41_800.);
}

#[test]
fn lie_like_a_rug_counts_and_is_taken_out_of_the_stats_it_is_part_of() {
    let Some(mut game) = Game::new(9000) else {
        return;
    };
    let crit = |game: &Game| {
        let (_, request) = game.f.actor.request(&npc(GIANT)).unwrap();
        request.model.stats.values[Stat::PhysicalCrit as usize]
    };
    assert_eq!(crit(&game), 1.5);
    let mut catalog = small_catalog();
    catalog.passives.insert(35003301, passive(1005, 0.0369, GIANT));
    catalog.combinations.insert(
        35,
        Combination { categories: vec![1], passives: vec![(35003301, 0)] },
    );
    let counted = Effects::from_passives(&catalog, &[35003301], &npc(GIANT), true, false);
    assert_eq!(counted.additive[Stat::PhysicalCrit as usize], 0.0369);
    game.f.actor.lookup.catalog = Some(Arc::new(catalog));
    game.f.actor.me.stats.as_mut().unwrap().collections = Some(vec![35003301]);
    assert!((crit(&game) - 1.4631).abs() < 1e-9);
}

/// Two big monsters that are no bosses: a dragon and a giant.
const MONSTER_DRAGON: Id = 500;
const MONSTER_GIANT: Id = 600;
fn with_monsters() -> Option<Game> {
    let mut game = Game::new(9000)?;
    let zone = game.f.actor.lookup.zones.get_mut(&dreadspire::ZONE).unwrap();
    zone.insert(MONSTER_DRAGON, npc(DRAGON));
    zone.insert(MONSTER_GIANT, npc(GIANT));
    Some(game)
}

#[test]
fn a_boss_goes_before_monsters_that_are_closer() {
    let Some(mut game) = with_monsters() else {
        return;
    };
    game.spawn_at(6, MONSTER_DRAGON, 50.);
    game.spawn_at(7, 1000, 3000.);
    assert_eq!(game.f.actor.target, Some(7));
    game.change_cards();
    assert_eq!(game.active(), [10, 11]);
}

#[test]
fn the_one_with_the_boss_bar_is_the_one_that_is_fought() {
    let Some(mut game) = with_monsters() else {
        return;
    };
    // The client does not list this giant as a boss. Both were in sight all the time.
    game.spawn_at(6, MONSTER_DRAGON, 50.);
    game.spawn_at(7, MONSTER_GIANT, 3000.);
    assert_eq!(game.f.actor.target, Some(6));
    game.fight(true);
    game.see(
        "S_BOSS_GAGE_INFO",
        json!({"id": 7, "huntingZoneId": dreadspire::ZONE, "templateId": MONSTER_GIANT, "curHp": 5}),
    );
    assert_eq!(game.f.actor.target, Some(7));
    // After a wipe the cards are right for the next try.
    game.fight(false);
    game.change_cards();
    assert_eq!(game.active(), [10, 11]);
}

#[test]
fn walking_to_another_boss_chooses_it() {
    let Some(mut game) = Game::new(9000) else {
        return;
    };
    game.spawn_at(6, 2000, 1000.);
    game.spawn_at(7, 1000, 5000.);
    game.change_cards();
    assert_eq!(game.active(), [20, 21]);
    // In the middle between them nothing changes back and forth.
    for x in [2900., 3100., 2950., 3200.] {
        game.walk(x);
        assert_eq!(game.f.actor.target, Some(6), "{x}");
    }
    game.fight(true);
    game.walk(4800.);
    assert_eq!(game.f.actor.target, Some(6), "never while fighting");
    game.fight(false);
    game.walk(4800.);
    assert_eq!(game.f.actor.target, Some(7));
    game.change_cards();
    assert_eq!(game.active(), [10, 11]);

    // Another one of the same kind would get the same cards.
    game.spawn_at(8, 1000, 9000.);
    game.walk(8900.);
    assert_eq!(game.f.actor.target, Some(7));

    // The player's own choice stays, however much they walk around this boss.
    game.see(ADD, json!({"id": 21}));
    for x in [4000., 5000., 6000.] {
        game.walk(x);
        game.think();
        assert!(game.sent().is_empty());
    }
}

#[test]
fn a_boss_first_seen_from_afar_counts_once_the_player_is_near() {
    let Some(mut game) = Game::new(9000) else {
        return;
    };
    game.spawn_at(7, 1000, config::DETECTION_RANGE as f64 * 100. + 500.);
    game.pass(1000);
    assert_eq!(game.f.actor.target, None);
    game.walk(1000.);
    assert_eq!(game.f.actor.target, Some(7));
}

#[test]
fn a_listed_boss_counts_before_it_can_be_attacked() {
    let Some(mut game) = with_monsters() else {
        return;
    };
    let mut peaceful = |game_id: u64, template: Id| {
        game.see(
            "S_SPAWN_NPC",
            json!({
                "gameId": game_id, "huntingZoneId": dreadspire::ZONE, "templateId": template,
                "aggressive": false, "relation": 10, "spawnType": 0, "villager": false, "owner": 0,
                "loc": {"x": 100., "y": 0., "z": 0.},
            }),
        );
        game.f.actor.target
    };
    assert_eq!(peaceful(6, MONSTER_DRAGON), None);
    assert_eq!(peaceful(7, 1000), Some(7));
}

#[test]
fn a_boss_that_changes_its_shape_leaves_nothing_behind() {
    let Some(mut game) = Game::new(9000) else {
        return;
    };
    game.spawn_at(6, 2000, 100.);
    game.see(
        "S_SPAWN_NPC",
        json!({
            "gameId": 7, "huntingZoneId": dreadspire::ZONE, "templateId": 1000, "aggressive": true,
            "replaceId": 6, "loc": {"x": 400., "y": 0., "z": 0.},
        }),
    );
    assert_eq!(game.f.actor.target, Some(7));
    // A creature of a player is no boss.
    game.see(
        "S_SPAWN_NPC",
        json!({
            "gameId": 8, "huntingZoneId": dreadspire::ZONE, "templateId": 2000, "aggressive": true,
            "owner": 55, "loc": {"x": 1., "y": 0., "z": 0.},
        }),
    );
    assert_eq!(game.f.actor.target, Some(7));
}

#[test]
fn dying_only_puts_the_change_off() {
    // The fight began before the cards were changed, and ended with a wipe.
    let Some(mut game) = Game::new(9000) else {
        return;
    };
    game.spawn(7, 1000);
    game.fight(true);
    game.pass(config::SETTLE_MS);
    game.think();
    game.live(false);
    game.fight(false);
    game.pass(1000);
    game.think();
    assert!(game.sent().is_empty(), "nothing can be changed while dead");
    game.live(true);
    game.pass(config::SETTLE_MS);
    game.think();
    assert!(game.sent().is_empty(), "the fight may still be going on");
    game.pass(REVIVE_MS);
    game.change_cards();
    assert_eq!(game.active(), [10, 11]);

    // The boss came back while the player was dead, and they revive at the entrance.
    let Some(mut game) = Game::new(9000) else {
        return;
    };
    game.live(false);
    game.spawn(7, 1000);
    game.change_cards();
    assert_eq!(game.active(), [30, 31]);
    game.see("S_SPAWN_ME", json!({"gameId": ME, "alive": true, "loc": {"x":0.,"y":0.,"z":0.}}));
    game.pass(REVIVE_MS);
    game.change_cards();
    assert_eq!(game.active(), [10, 11]);

    // Cards the player has changed themselves stay, also after a wipe.
    game.see(ADD, json!({"id": 21}));
    game.live(false);
    game.live(true);
    game.f.actor.cards.active = Selected::from([21]);
    game.pass(REVIVE_MS);
    game.change_cards();
    assert_eq!(game.active(), [21]);
}

#[test]
fn a_change_without_an_answer_is_checked_and_tried_again() {
    let Some(mut game) = Game::new(9000) else {
        return;
    };
    game.spawn(7, 1000);
    game.pass(config::SETTLE_MS);
    game.think();
    assert_eq!(game.sent(), [change(REMOVE, 30)]);
    let cards = json!({
        "gameId": ME, "currentPreset": 0, "collectionLevel": 1,
        "cards": [{"cardId": 1, "cardCount": 1}],
        "presets": [{"index": 0, "presetCards": [{"cardId": 1}]}],
    });
    for lost in 1..=RETRIES + 1 {
        game.pass(config::ACK_TIMEOUT_MS);
        assert_eq!(game.f.actor.blocked, lost > RETRIES);
        game.pass(100);
        if lost > RETRIES {
            break;
        }
        assert_eq!(game.asked_for_cards(), 1);
        // The change had worked the first time, and only the answer was lost.
        game.see("S_CARD_DATA", cards.clone());
        game.see(
            "S_ACTIVATE_CARD_COMBINE_LIST_DATA",
            json!({"gameId": ME, "combineList": [{"id": 31}]}),
        );
        game.pass(100);
        assert_eq!(game.sent(), [change(REMOVE, 31)]);
    }
    // The next boss is a new start.
    game.spawn_at(8, 2000, 10.);
    assert!(!game.f.actor.blocked);
}

#[test]
fn cards_are_asked_for_until_they_come() {
    let Some(mut game) = Game::new(9000) else {
        return;
    };
    game.see("S_CARD_DATA_RESET", json!({}));
    game.pass(250);
    game.asked_for_cards();
    let mut asked = 0;
    for _ in 0..240 {
        game.pass(250);
        asked += game.asked_for_cards();
    }
    assert!((2..=5).contains(&asked), "{asked} times in a minute");
}

#[test]
fn a_preset_without_cards_is_an_empty_deck() {
    let Some(mut game) = Game::new(9000) else {
        return;
    };
    game.see(
        "S_CARD_DATA",
        json!({
            "gameId": ME, "currentPreset": 2, "collectionLevel": 1,
            "cards": [{"cardId": 1, "cardCount": 1}], "presets": [],
        }),
    );
    let stats = game.f.actor.me.stats.as_ref().unwrap().stats.clone();
    game.f.actor.me.stats =
        Some(Baseline { stats, cards: None, collections: None, buffs: Selected::new() });
    game.f.actor.capture_stat_sources();
    game.spawn(7, 1000);
    game.change_cards();
    assert_eq!(game.active(), [10, 11]);
}

#[test]
fn the_player_is_told_once_what_is_missing() {
    let Some(mut game) = Game::new(9000) else {
        return;
    };
    let ranks = game.f.actor.me.ranks.take();
    game.spawn(7, 1000);
    game.pass(config::SETTLE_MS);
    assert_eq!(game.f.actor.told, None, "it may still come");
    game.pass(config::SETTLE_MS + EXPLAIN_MS);
    let told = game.f.actor.told.unwrap();
    assert!(told.contains("log in again"), "{told}");
    let log = game.f.d.drain_emitted_packets().len();
    for _ in 0..20 {
        game.pass(1000);
    }
    assert_eq!(game.f.d.drain_emitted_packets().len(), 0, "said it again after {log}");
    assert!(game.f.actor.status().contains("log in again"));
    // As soon as it is there it goes on by itself.
    game.f.actor.me.ranks = ranks;
    game.change_cards();
    assert_eq!(game.active(), [10, 11]);

    // Every other reason has its own words.
    let actor = &mut game.f.actor;
    assert_eq!(actor.missing(), None);
    let mut reasons = BTreeSet::from([told]);
    let skills = std::mem::take(&mut actor.lookup.skills);
    reasons.insert(actor.missing().unwrap());
    actor.lookup.skills.insert(10101, Vec::new());
    reasons.insert(actor.missing().unwrap());
    actor.lookup.skills = skills;
    actor.cards.level = 9;
    reasons.insert(actor.missing().unwrap());
    actor.me.stats = None;
    reasons.insert(actor.missing().unwrap());
    actor.cards.cards_ready = false;
    reasons.insert(actor.missing().unwrap());
    actor.lookup.catalog = None;
    reasons.insert(actor.missing().unwrap());
    assert_eq!(reasons.len(), 7);
}

#[test]
fn switched_on_in_the_middle_of_the_game_it_knows_who_plays() {
    let known = json!({"gameId": ME, "templateId": 10101, "alive": true, "status": 1, "zone": 9034});
    let (me, continent) = character(&known, false);
    assert_eq!((me.id, me.template, continent), (ME, 10101, 9034));
    assert!(me.alive && me.combat && !me.loading && me.ranks.is_none());
    let (me, continent) = character(&json!({"gameId": null, "zone": null}), false);
    assert!(me.id == 0 && me.loading && continent == 0);
}

#[test]
fn questions_without_an_answer_are_asked_again() {
    let Some(mut game) = Game::new(9000) else {
        return;
    };
    game.f.actor.lookup.zones.clear();
    game.f.actor.lookup.skills.clear();
    game.spawn(7, 1000);
    let skill = json!([{"attributes": {
        "id": 10100, "skillDamageType": "physical", "physicalFactor": 1, "magicalFactor": 0,
        "totalAtk": 100,
    }}]);
    // The client gives this boss no mark as a big monster, but it has a boss bar.
    let boss = json!([{"attributes": {"id": 1000, "speciesId": GIANT, "size": "large"}}]);
    let mut asked = BTreeMap::<String, u32>::new();
    for _ in 0..400 {
        game.pass(250);
        let questions = std::mem::take(&mut *game.f.asked.lock().unwrap());
        for question in questions {
            let query = question["query"].as_str().unwrap().to_owned();
            let times = asked.entry(query.clone()).or_default();
            *times += 1;
            let data = match &*query {
                "/SkillData@huntingZoneId=?/Skill@templateId=?" => skill.clone(),
                "/NpcData@huntingZoneId=?/Template@id=?" => boss.clone(),
                _ => json!([]),
            };
            // The first two times nothing comes.
            let reply = if *times > 2 {
                json!({"id": question["id"], "success": true, "data": data})
            } else {
                json!({"id": question["id"], "success": false, "error": "busy"})
            };
            game.f.broker.receive(1, reply).unwrap();
        }
    }
    assert!(asked.len() >= 4 && asked.values().all(|&times| times == 3), "{asked:?}");
    game.change_cards();
    assert_eq!(game.active(), [10, 11]);
}

/// A card book like the one in the game: 200 categories in six properties, each in three
/// rarities, and 37 collection effects. The values are made up, but as large and as many as the
/// real ones. A few cards lower one stat while they raise another.
fn full_book() -> Catalog {
    let mut catalog = Catalog::default();
    let mut next = 1;
    let mut add = |catalog: &mut Catalog, stat: Id, amount: f64, species: Id| {
        let mut bonus = passive(stat, amount, species);
        if stat == 152 {
            (bonus.method, bonus.condition) = (3, 25);
        }
        catalog.passives.insert(next, bonus);
        next += 1;
        next - 1
    };
    let mut category = 0;
    for (property, categories) in [(1, 32), (2, 71), (3, 26), (4, 18), (5, 38), (6, 15)] {
        for i in 0..categories {
            category += 1;
            for rarity in 0..3 {
                let size = 1. + f64::from(rarity) / 2.;
                let base = f64::from(8 + i * 7 % 13);
                let bonuses: Vec<(Id, f64, Id)> = match property {
                    1 if i == 10 => vec![(1001, -1436., 0), (1003, 1900. * size, 0)],
                    1 if i == 15 => vec![(1002, -1436., 0), (1004, 1900. * size, 0)],
                    1 if i < 24 => vec![(1001 + i % 2, base * 160. * size, 0)],
                    1 => vec![(1003 + i % 2, base * 190. * size, 0)],
                    2 if i < 66 => vec![(1101 + i % 2, base * 180. * size, 1 + i / 6)],
                    2 => vec![(1001 + i % 2, base * 140. * size, 0), (3, 2. + f64::from(i % 3), 0)],
                    5 if i == 31 => vec![(1006, 0.05 * size, 0), (1005, -0.04, 0)],
                    5 if i == 34 => vec![(1005, 0.05 * size, 0), (1006, -0.04, 0)],
                    5 if i < 22 => vec![(1005 + i % 2, base * 0.004 * size, 0)],
                    6 if i < 4 => vec![(3, base * 0.5 * size, 0)],
                    6 if i < 8 => vec![(1007 + i % 2, base * 60. * size, 0)],
                    6 if i < 11 => vec![(152, 1. + base * 0.0005 * size, 0)],
                    _ => vec![(17, base * size, 0)],
                };
                let passives = bonuses
                    .into_iter()
                    .map(|(stat, amount, species)| add(&mut catalog, stat, amount, species))
                    .collect();
                catalog.cards.insert(
                    300_000 + rarity * 1000 + category,
                    Card {
                        category,
                        property,
                        level: rarity,
                        cost: 1 + rarity,
                        activation: 20,
                        passives,
                    },
                );
            }
        }
    }
    for buff in 1..=8 {
        let effects = vec![([3, 1001, 1002, 1005][buff as usize % 4], f64::from(buff) * 2.)];
        catalog.abnormalities.insert(buff, Buff { kind: 1 + buff / 3, duration: 10_000., effects });
    }
    for set in 1..=37 {
        let (stat, amount, species) = match set {
            1..=22 => ([1001, 1002, 1004, 1005][set as usize % 4], 0.0001 * f64::from(set), 0),
            23..=33 => (1101 + set % 2, 2000., set - 22),
            _ => (3, f64::from(set % 4 + 3), 0),
        };
        let amount = if (1001..=1004).contains(&stat) { amount * 200_000. } else { amount };
        let mut passives = vec![(add(&mut catalog, stat, amount, species), 0)];
        if set % 2 == 0 {
            let id = add(&mut catalog, 224, f64::from(1 + set % 8), 0);
            let proc = catalog.passives.get_mut(&id).unwrap();
            (proc.method, proc.probability, proc.cooldown) = (4, 0.3, Some(30_000.));
            passives.push((id, 0));
        }
        let categories = vec![set * 5, set * 5 + 1];
        catalog.combinations.insert(set, Combination { categories, passives });
    }
    for (level, cost) in [(1, 10), (2, 14), (3, 18), (4, 21), (5, 28)] {
        let slots = 5 + level as usize;
        let duplicates = 1 + level as usize / 2;
        catalog.levels.insert(level, Limits { slots, duplicates, cost, combinations: 2 });
    }
    catalog.bosses.insert((dreadspire::ZONE, 1000));
    catalog
}

/// What a tester reported: with many cards, bosses hardly ever got a deck. Choosing took longer
/// than the walk to the boss, or ended with "Too many legal card sets".
#[test]
fn every_class_gets_a_deck_from_a_full_card_book() {
    for (template, physical_factor, magical_factor) in
        [(10101, 1., 0.), (10105, 0., 1.), (10106, 0.9, 0.1), (10107, 0., 1.), (11009, 0.3, 0.8)]
    {
        let Some(mut game) = Game::new(9000) else {
            return;
        };
        let catalog = full_book();
        let owned: Owned = catalog.cards.iter().map(|(&id, card)| (id, card.activation)).collect();
        let level = 5;
        let limits = catalog.levels[&level];
        let actor = &mut game.f.actor;
        actor.lookup.finish_with(catalog);
        actor.me.template = template;
        let magical = actor.cfg.mode(template as usize % 100 - 1).unwrap().magical;
        actor.lookup.skills.insert(
            template,
            vec![Skill { id: 10100, magical, physical_factor, magical_factor, weight: 100. }],
        );
        actor.cards = Collection {
            cards_ready: true,
            combines_ready: true,
            owned,
            presets: BTreeMap::from([(0, Selected::from([300_001, 300_040]))]),
            active: Selected::from([3]),
            preset: 0,
            level,
        };
        actor.cfg.change_deck = true;
        actor.next_config_read = u64::MAX;
        let mut stats = actor.me.stats.take().unwrap().stats;
        stats.values[Stat::MagicalAttack as usize] = 50_000.;
        actor.me.stats = Some(Baseline { stats, cards: None, collections: None, buffs: Selected::new() });
        actor.capture_stat_sources();
        game.spawn(7, 1000);
        game.pass(config::SETTLE_MS);
        game.think();
        assert!(!game.f.actor.blocked, "class {template} gets no cards");
        let plan = game.f.actor.plan.clone().unwrap();
        let wanted: Selected = plan.cards.unwrap().into_iter().collect();
        // Everything that fits is in it.
        let catalog = game.f.actor.lookup.catalog.clone().unwrap();
        let cost: Id = wanted.iter().map(|id| catalog.cards[id].cost).sum();
        assert!(wanted.len() <= limits.slots && cost <= limits.cost && cost + 3 > limits.cost);
        for _ in 0..30 {
            for sent in game.sent() {
                game.answer(&sent);
            }
        }
        assert_eq!(game.f.actor.cards.presets[&0], wanted, "class {template}");
        let mut collections = plan.collections.unwrap();
        collections.sort_unstable();
        assert_eq!(game.active(), collections);
    }
}

#[test]
fn the_list_of_bosses_is_asked_for_twice_but_not_waited_for_forever() {
    for answered in [true, false] {
        let Some(mut game) = Game::new(9000) else {
            return;
        };
        let mut catalog = small_catalog();
        catalog.bosses.clear();
        game.f.actor.lookup.finish_later(catalog);
        let mut asked = 0;
        for _ in 0..100 {
            game.pass(100);
            let questions = std::mem::take(&mut *game.f.asked.lock().unwrap());
            for question in questions {
                let bosses = question["query"].as_str().unwrap().contains("BossGage");
                asked += usize::from(bosses);
                let boss = json!({"huntingZoneId": dreadspire::ZONE, "templateId": 1000});
                let data = if bosses { json!([{"attributes": boss}]) } else { json!([]) };
                let works = answered && (!bosses || asked == 2);
                let reply = json!({
                    "id": question["id"], "success": works, "data": data, "error": "busy",
                });
                game.f.broker.receive(1, reply).unwrap();
            }
        }
        assert_eq!(asked, 2);
        let catalog = game.f.actor.lookup.catalog.as_ref().expect("the cards are known");
        assert_eq!(catalog.bosses.len(), usize::from(answered));
    }
}
