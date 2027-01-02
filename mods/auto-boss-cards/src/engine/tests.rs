use super::{
    catalog::{Buff, Card, Catalog, Combination, Limits, Npc, Passive},
    damage::{Skill, Stat},
    *,
};
use std::collections::BTreeSet;
use crate::{defaults, read_collections};
use toolbox_core::{Dispatch, PaddingTable, ProtocolCatalog};
use toolbox_native::{chat::Chat, plugins::host, ports::Services, runtime::Runtime};

#[test]
fn personal_damage_stats_are_read_from_the_player_stat_packet() {
    let Some(root) = toolbox_core::test_env::release_dir() else {
        return;
    };
    let catalog = Arc::new(ProtocolCatalog::load(&root.join("data"), "pc", 100).unwrap());
    let mut dispatch = Dispatch::new(
        catalog,
        Arc::new(PaddingTable::default()),
        376012,
        100,
        2,
        "pc",
        false,
    );
    let name = "S_PLAYER_STAT_UPDATE";
    let input = json!({
        "power": 240, "powerBonus": 75, "critPower": 2.0, "critPowerBonus": 0.25,
        "attackPhysicalMin": 60_000, "attackPhysicalMinBonus": 2_000,
        "attackPhysicalMax": 80_000, "attackPhysicalMaxBonus": 4_000,
        "attackMagicalMin": 40_000, "attackMagicalMinBonus": 1_000,
        "attackMagicalMax": 50_000, "attackMagicalMaxBonus": 3_000,
        "critPowerPhysical": 1.5, "critPowerPhysicalBonus": 0.125,
        "critPowerMagical": 1.25, "critPowerMagicalBonus": 0.25,
        "piercingPhysical": 3000, "piercingPhysicalBonus": 420,
        "piercingMagical": 2000, "piercingMagicalBonus": 125,
        "defenseReductionPhysical": 1000, "defenseReductionPhysicalBonus": 750,
        "defenseReductionMagical": 500, "defenseReductionMagicalBonus": 250,
        "defenseMagical": 35_000, "defenseMagicalBonus": 5_000
    });
    let data = packet::event(&mut dispatch, name, 14, &input).unwrap();
    let bytes = dispatch.write_packet_bytes(name, Some(14), &data).unwrap();
    let parsed = dispatch.parse_packet(name, Some(14), &bytes).unwrap();
    let stats = Stats::read(&Value::Object(toolbox_plugin::game_model::packet(&parsed)));
    assert_eq!(
        &stats.values[..9],
        &[315., 73_000., 47_000., 1.625, 1.5, 3420., 2125., 1750., 750.]
    );
    assert_eq!(stats.generic_crit, 2.25);
    assert_eq!(stats.values[Stat::MagicalDefense as usize], 40_000.);
}

#[test]
fn spreadsheet_scores_and_complete_sets_match_source_oracle() {
    let stats = Stats {
        values: [
            300., 55000., 45000., 1.8, 1.6, 3600., 2600., 5200., 5200., 0., 0., 0., 0.,
        ],
        generic_crit: 2.,
    };
    let skills = [
        (10100, 0.8, 0.2, 25.),
        (10200, 0.9, 0.3, 50.),
        (20100, 0.5, 0.6, 50.),
    ]
    .map(|(id, physical_factor, magical_factor, weight)| Skill {
        id,
        physical_factor,
        magical_factor,
        weight,
        magical: false,
    });
    let mut model =
        Model::profile(stats, &skills, false, &BTreeMap::from([(1, 2), (2, 1)])).unwrap();
    assert!((model.score(&[0.; 13]) - 10.648031857864911).abs() < 1e-12);
    model.healer = Some(damage::HealerShred {
        magical_defense: 12345.,
    });
    assert!((model.healer.as_ref().unwrap().flat() - 15503.5).abs() < 1e-12);
    let base = model.score(&[0.; 13]);
    assert!((base - 10.945264359792771).abs() < 1e-12);
    assert!(
        (model.score(&[24., 0., 4600., 0.03, 0., 320., 0., 600., 0., 0., 0., 0., 0.02])
            - 12.024920935817086)
            .abs()
            < 1e-12
    );

    let mut catalog = Catalog::default();
    for (card, property, category, level, cost, passive) in [
        (1, 1, 1, 1, 2, 11),
        (2, 1, 1, 2, 3, 12),
        (3, 1, 3, 1, 2, 13),
        (4, 2, 4, 2, 2, 14),
        (5, 3, 5, 1, 3, 15),
        (6, 4, 6, 1, 0, 16),
    ] {
        catalog.cards.insert(
            card,
            Card {
                property,
                category,
                level,
                cost,
                activation: 2,
                passives: vec![passive],
            },
        );
    }
    for (id, stat, amount, method, species, probability) in [
        (11, 1005, 0.05, 2, 0, 1.),
        (12, 1005, 0.08, 2, 0, 1.),
        (13, 1001, 5000., 2, 0, 1.),
        (14, 152, 1.07, 3, 8, 1.),
        (15, 1004, 3300., 2, 0, 1.),
        (16, 3, 200., 2, 0, 1.),
        (21, 1001, 500., 2, 0, 1.),
        (22, 1005, 0.06, 2, 0, 1.),
        (24, 224, 31., 4, 0, 0.2),
        (25, 1004, 1200., 2, 0, 1.),
    ] {
        catalog.passives.insert(
            id,
            Passive {
                kind: 0,
                method,
                stat,
                amount,
                condition: if id == 14 { 25 } else { 0 },
                condition_value: 0.,
                species,
                size: "all".into(),
                probability,
                cooldown: None,
            },
        );
    }
    catalog.combinations.insert(
        70,
        Combination {
            categories: vec![1, 3],
            passives: vec![(21, 0), (22, 1)],
        },
    );
    catalog.combinations.insert(
        71,
        Combination {
            categories: vec![4],
            passives: vec![(24, 0), (25, 2)],
        },
    );
    catalog.abnormalities.insert(
        31,
        Buff {
            kind: 67,
            duration: 5000.,
            effects: vec![(1004, 1800.)],
        },
    );
    let limits = Limits {
        slots: 2,
        cost: 4,
        duplicates: 1,
        combinations: 1,
    };
    for (job, species, deck, effect, score) in [
        (0, 8, vec![3, 4], 70, Some(11.999070857521113)),
        (0, 4, vec![3], 70, Some(11.214084363849514)),
    ] {
        let mode = Config::read(&json!({})).mode(job).unwrap();
        let plan = planner::plan(planner::Input {
            catalog: &catalog,
            owned: &BTreeMap::from([(1, 2), (2, 2), (3, 2), (4, 2), (5, 2), (6, 1)]),
            equipped: &BTreeSet::from([1]),
            active: &BTreeSet::new(),
            limits,
            mode: &mode,
            npc: &Npc {
                species,
                size: "all".into(),
            },
            species: true,
            manage_cards: true,
            manage: true,
            model: Some(&model),
        })
        .unwrap();
        assert_eq!(plan.cards, Some(deck));
        assert_eq!(plan.collections, Some(vec![effect]));
        if let Some(score) = score {
            assert!(((plan.damage_gain.unwrap() + 1.) * base - score).abs() < 1e-8);
        }
    }
    // Healer (job 6) keeps Magical Defense priority when model is absent; non-healer falls back to Power.
    let healer_mode = Config::read(&json!({})).mode(6).unwrap();
    let healer_plan = planner::plan(planner::Input {
        catalog: &catalog,
        owned: &BTreeMap::from([(1, 2), (2, 2), (3, 2), (4, 2), (5, 2), (6, 1)]),
        equipped: &BTreeSet::from([1]),
        active: &BTreeSet::new(),
        limits,
        mode: &healer_mode,
        npc: &Npc {
            species: 8,
            size: "all".into(),
        },
        species: true,
        manage_cards: true,
        manage: true,
        model: None,
    })
    .unwrap();
    assert_eq!(healer_plan.cards, Some(vec![5]));
    assert_eq!(healer_plan.collections, Some(vec![71]));
}

#[test]
fn asura_protocol_binds_without_conflicting_with_card_fusion() {
    let Some(profile) = toolbox_core::test_env::release_dir() else {
        return;
    };
    let catalog = Arc::new(ProtocolCatalog::load(&profile.join("data"), "pc", 100).unwrap());
    let padding =
        Arc::new(PaddingTable::load_from_file(&profile.join("data/padding.json")).unwrap());
    let mut dispatch = Dispatch::new(catalog, padding, 376012, 100, 2, "pc", true);
    wire::bind(&mut dispatch).unwrap();
    wire::bind(&mut dispatch).unwrap();
    for name in [
        "S_LOGIN",
        "S_LOAD_TOPO",
        "S_DUNGEON_EVENT_MESSAGE",
        "S_SPAWN_ME",
        "S_SKILL_LIST",
        "S_USER_STATUS",
        "S_CREATURE_LIFE",
        "C_PLAYER_LOCATION",
        "S_NPC_LOCATION",
        "S_SPAWN_NPC",
        "S_DESPAWN_NPC",
        "S_BOSS_GAGE_INFO",
        "S_CREATURE_CHANGE_HP",
        "S_PLAYER_STAT_UPDATE",
        "S_ABNORMALITY_BEGIN",
        "S_ABNORMALITY_REFRESH",
        "S_ABNORMALITY_END",
    ] {
        dispatch.get_compiled_definition(name, None).unwrap();
    }

    let op = Operation::Equip {
        preset: 3,
        card: 12,
        add: true,
    };
    assert!(!op.matches("S_MOUNT_CARD", &json!({"preset":2,"id":12})));
    assert!(op.matches("S_MOUNT_CARD", &json!({"preset":3,"id":12})));
    let payload = op.payload(500);
    assert_eq!(payload, json!({"gameId":500,"preset":3,"id":12}));
}

/// What the app gives a mod, with this client.
fn app_services(
    client: toolbox_native::session::ClientServices,
    settings: Arc<toolbox_native::settings::Bank>,
    random: toolbox_native::random::Random,
) -> Services {
    Services {
        shared: Arc::new(Default::default()),
        wake: Default::default(),
        ping: Default::default(),
        tcp_stats: Default::default(),
        library: Default::default(),
        publisher: "eme".into(),
        game: Arc::new(toolbox_native::game::GameState::default()),
        model: None,
        client: Some(client),
        settings,
        random,
        labels: Default::default(),
        reloadable: Default::default(),
        lancer_blocks_predicted: Default::default(),
        ping_cache: Default::default(),
    }
}

#[test]
fn bcards_mresist_persists_across_restarts_and_never_inspects_party() {
    use toolbox_native::{query::Broker, runtime::Scope, session::ClientServices};
    let root = tempfile::tempdir().unwrap();
    let cfg_dir = root.path().join("modules/auto-boss-cards");
    std::fs::create_dir_all(&cfg_dir).unwrap();
    // Simulate an existing v3.0 config.json created before healerMagicResist existed.
    std::fs::write(
        cfg_dir.join("config.json"),
        serde_json::to_vec_pretty(&json!({
            "version": 3.0,
            "data": { "enabled": true, "optimizePower": true }
        }))
        .unwrap(),
    )
    .unwrap();

    let Some(profile) = toolbox_core::test_env::release_dir() else {
        return;
    };
    let catalog = Arc::new(ProtocolCatalog::load(&profile.join("data"), "pc", 100).unwrap());
    let mut d = Dispatch::new(
        catalog,
        Arc::new(PaddingTable::default()),
        376012,
        100,
        2,
        "pc",
        false,
    );
    let mut runtime = Runtime::default();
    let owner = runtime.load("auto-boss-cards", Scope::Network(1)).unwrap();
    let settings = toolbox_native::settings::Bank::new(root.path());
    let clock: Millis = Arc::new(|| 1000);
    let broker = Broker::new(
        Arc::new(|_, name, _| {
            assert_eq!(name, "dcquery");
            Ok(())
        }),
        clock.clone(),
    );
    let random = toolbox_native::random::system();
    let services = app_services(
        ClientServices {
            shared: None,
            game_pid: 0,
            input: None,
            web: None,
            external: None,
            client_id: 1,
            server_id: json!(1),
            server_name: "fixture".into(),
            language: String::new(),
            queries: broker,
            data: None,
            settings: settings.clone(),
            random: random.clone(),
        },
        settings.clone(),
        random,
    );
    let chat = Chat::install(
        &mut runtime,
        &mut d,
        settings.get("command").unwrap(),
        "eme",
        "live",
    )
    .unwrap();
    let port = install(
        root.path(),
        &mut host::runtime(&runtime),
        &owner,
        &mut d,
        chat,
        clock,
        &host::services(ID, &services),
    )
    .unwrap();

    // Missing keys from existing config.json are backfilled to the minimal schema defaults.
    let loaded = settings.get("auto-boss-cards").unwrap().data();
    assert_eq!(loaded["healerMagicResist"], json!(0));
    assert_eq!(loaded["fixedCollectionEffect"], json!(0));
    assert_eq!(loaded["secondaryCollectionEffect"], json!(0));
    let cfg0 = Config::read(&loaded);
    assert_eq!(cfg0.healer_mresist, 0.0);
    assert_eq!(cfg0.fixed_collection_effect, None);
    assert_eq!(cfg0.secondary_collection_effect, None);

    let packet = |d: &mut Dispatch, name: &str, data: Value| {
        let (v, _) = d.get_compiled_definition(name, None).unwrap();
        let e = toolbox_plugin::packet::event(d, name, v, &data).unwrap();
        let bytes = d.write_packet_bytes(name, Some(v), &e).unwrap();
        d.handle(bytes, name.starts_with("S_"), false).unwrap()
    };
    packet(
        &mut d,
        "S_LOGIN",
        json!({"gameId":100,"templateId":10101,"alive":true,"name":"Fixture"}),
    );
    packet(
        &mut d,
        "S_SPAWN_ME",
        json!({"gameId":100,"alive":true,"loc":{"x":0,"y":0,"z":0}}),
    );
    runtime.execute(&mut d, &["bcards".into()]).unwrap();
    assert_eq!(
        settings.take_window_request().as_deref(),
        Some("auto-boss-cards")
    );

    // Setting via `bcards mresist` (including comma-formatted numbers) saves to disk and never emits inspect packets.
    d.emitted_packets.clear();
    runtime
        .execute(&mut d, &["bcards".into(), "mresist".into(), "66,893".into()])
        .unwrap();
    port.poll.as_ref().unwrap()(&mut d).unwrap();
    let inspect_code = d
        .opcode_for_name("C_REQUEST_USER_PAPERDOLL_INFO_WITH_GAMEID")
        .unwrap();
    assert!(d.emitted_packets.iter().all(|p| p.opcode != inspect_code));

    // Invalid inputs leave the stored value intact.
    runtime
        .execute(&mut d, &["bcards".into(), "mresist".into(), "-500".into()])
        .unwrap();
    runtime
        .execute(&mut d, &["bcards".into(), "mresist".into(), "abc".into()])
        .unwrap();
    runtime
        .execute(&mut d, &["bcards".into(), "mresist".into()])
        .unwrap();
    // Removed subcommands fall through without modifying state, and `refresh` re-requests snapshots.
    runtime
        .execute(&mut d, &["bosscards".into(), "healer".into()])
        .unwrap();
    runtime
        .execute(&mut d, &["bcards".into(), "refresh".into()])
        .unwrap();
    let card_req = d
        .opcode_for_name("C_REQUEST_OTHERS_CARD_DATA_WITH_GAMEID")
        .unwrap();
    assert!(d.emitted_packets.iter().any(|p| p.opcode == card_req));

    // Reload from disk (simulating next Rust Toolbox startup): value persists until changed.
    let fresh_bank = toolbox_native::settings::Bank::new(root.path());
    let reloaded = fresh_bank.get("auto-boss-cards").unwrap().data();
    assert_eq!(reloaded["healerMagicResist"], json!(66893));
    let cfg = Config::read(&reloaded);
    assert_eq!(cfg.healer_mresist, 66893.0);
    assert!((damage::HealerShred::flat_for(cfg.healer_mresist) - 31867.9).abs() < 1e-9);

    // Changing the value updates persistence immediately.
    runtime
        .execute(&mut d, &["bcards".into(), "mresist".into(), "72000".into()])
        .unwrap();
    let fresh_bank2 = toolbox_native::settings::Bank::new(root.path());
    assert_eq!(
        fresh_bank2.get("auto-boss-cards").unwrap().data()["healerMagicResist"],
        json!(72000)
    );
    assert!(d.hook_errors.is_empty(), "{:?}", d.hook_errors);
}

#[derive(Clone)]
struct XorShift64(u64);
impl XorShift64 {
    fn next_u64(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }
    fn usize(&mut self, upper: usize) -> usize {
        (self.next_u64() % upper as u64) as usize
    }
    fn bool(&mut self, num: u64, den: u64) -> bool {
        self.next_u64() % den < num
    }
    fn f64(&mut self, lo: f64, hi: f64) -> f64 {
        let unit = (self.next_u64() >> 11) as f64 / ((1u64 << 53) as f64);
        lo + (hi - lo) * unit
    }
}

#[test]
fn damage_bounds_and_relevant_stats_are_exact() {
    let base_stats = Stats {
        values: [
            280., 62000., 41000., 1.75, 1.55, 3200., 2100., 4500., 3800., 0., 0., 0., 0.,
        ],
        generic_crit: 2.1,
    };
    let phys_skills = [
        Skill {
            id: 10100,
            magical: false,
            physical_factor: 0.85,
            magical_factor: 0.15,
            weight: 60.,
        },
        Skill {
            id: 20100,
            magical: false,
            physical_factor: 1.0,
            magical_factor: 0.0,
            weight: 40.,
        },
    ];
    let ranks = BTreeMap::from([(1, 1), (2, 1)]);
    let mut phys = Model::profile(base_stats.clone(), &phys_skills, false, &ranks).unwrap();
    let rel = phys.relevant_stats();
    for expected in [
        Stat::Power,
        Stat::PhysicalAttack,
        Stat::MagicalAttack,
        Stat::PhysicalCrit,
        Stat::MagicalCrit,
        Stat::PhysicalPiercing,
        Stat::PhysicalReduction,
        Stat::HitDamage,
    ] {
        assert!(rel.contains(&expected), "missing {expected:?}");
    }

    // High piercing & high shred saturate piercing and reduction.
    let mut sat = base_stats.clone();
    sat.values[Stat::PhysicalPiercing as usize] = 42000.;
    sat.values[Stat::PhysicalReduction as usize] = 60000.;
    let mut sat_model = Model::profile(
        sat,
        &[Skill {
            id: 10100,
            magical: false,
            physical_factor: 1.0,
            magical_factor: 0.0,
            weight: 100.,
        }],
        false,
        &BTreeMap::from([(1, 1)]),
    )
    .unwrap();
    let sat_rel = sat_model.relevant_stats();
    assert!(!sat_rel.contains(&Stat::MagicalAttack));
    assert!(!sat_rel.contains(&Stat::MagicalCrit));
    assert!(!sat_rel.contains(&Stat::PhysicalPiercing));
    assert!(!sat_rel.contains(&Stat::PhysicalReduction));

    // Precondition failure checks.
    for mutate in [
        (|m: &mut Model| m.stats.values[Stat::Power as usize] = -100.) as fn(&mut Model),
        |m| m.stats.values[Stat::PhysicalCrit as usize] = -0.1,
        |m| m.stats.values[Stat::MagicalCrit as usize] = -0.1,
        |m| m.stats.values[Stat::PhysicalPiercing as usize] = -1.,
        |m| {
            m.stats.generic_crit = 0.;
            m.stats.values[Stat::PhysicalAttack as usize] = 0.;
            m.stats.values[Stat::MagicalAttack as usize] = 0.;
        },
        |m| m.stats.values[Stat::Power as usize] = f64::NAN,
    ] {
        let mut bad = phys.clone();
        mutate(&mut bad);
        let none = [0.; damage::STATS.len()];
        assert!(bad
            .strict_thresholds(&none, &none)
            .iter()
            .all(Option::is_none));
    }

    // No score is above a line, and the thresholds hold, across varied models and bonuses,
    // including high healer shred (r > 100_000 => 100_000 - r < 0).
    let mut rng = XorShift64(0x9E37_79B9_7F4A_7C15);
    let max_bonus: damage::Values = [
        150., 25000., 25000., 0.8, 0.8, 12000., 12000., 18000., 18000., 0., 0., 0., 0.6,
    ];
    for (case, crit_rate) in [1., 0.68, 0.3, 0.02, 0.]
        .into_iter()
        .flat_map(|rate| (0..8).map(move |case| (case, rate)))
    {
        if case % 2 == 1 {
            phys.healer = Some(damage::HealerShred {
                magical_defense: 350_000.,
            });
        } else {
            phys.healer = None;
        }
        let mut m = if case >= 4 {
            let mag_skills = [Skill {
                id: 10100,
                magical: true,
                physical_factor: if case % 4 >= 2 { 0.2 } else { 0. },
                magical_factor: 0.9,
                weight: 100.,
            }];
            let mut st = base_stats.clone();
            if case == 6 {
                st.generic_crit = 0.;
            }
            if case == 7 {
                st.values[Stat::MagicalPiercing as usize] = 45000.;
            }
            Model::profile(st, &mag_skills, true, &BTreeMap::from([(1, 1)])).unwrap()
        } else {
            phys.clone()
        };
        if case == 5 {
            m.healer = Some(damage::HealerShred {
                magical_defense: 400_000.,
            });
        }
        m.crit_rate = crit_rate;
        let relevant = m.relevant_stats();
        // Some cards lower a stat.
        let min_bonus: damage::Values = if case < 4 {
            [0.; damage::STATS.len()]
        } else {
            max_bonus.map(|high| -0.3 * high)
        };
        let relevant_stats: Vec<_> = relevant.iter().map(|&stat| stat as usize).collect();
        let thresh = m.strict_thresholds(&min_bonus, &max_bonus);
        assert!(thresh[Stat::PhysicalPiercing as usize].is_none());
        assert!(thresh[Stat::MagicalPiercing as usize].is_none());
        assert!(thresh[Stat::PhysicalReduction as usize].is_none());
        assert!(thresh[Stat::MagicalReduction as usize].is_none());

        for _ in 0..250 {
            let mut b_cur = [0.; damage::STATS.len()];
            let mut delta = [0.; damage::STATS.len()];
            let mut b_next = [0.; damage::STATS.len()];
            for i in 0..damage::STATS.len() {
                b_cur[i] = rng.f64(min_bonus[i], max_bonus[i]);
                delta[i] = rng.f64(0., max_bonus[i] - b_cur[i]);
                b_next[i] = b_cur[i] + delta[i];
            }
            let s0 = m.score(&b_cur);
            let slopes = m.slopes(&b_cur, &relevant_stats);
            let height = m.height(&slopes, &min_bonus, &max_bonus, &b_cur).unwrap();
            let line = |b: &damage::Values| -> f64 {
                height + slopes.iter().zip(b).map(|(slope, b)| slope * b).sum::<f64>()
            };
            assert!(s0.ln() <= line(&b_cur), "case {case} rate {crit_rate}");
            for _ in 0..20 {
                let other: damage::Values =
                    std::array::from_fn(|i| rng.f64(min_bonus[i], max_bonus[i]));
                assert!(m.score(&other).ln() <= line(&other), "case {case} rate {crit_rate}");
            }
            // A stat that is left out changes nothing.
            for (i, stat) in damage::STATS.iter().enumerate() {
                if !relevant.contains(stat) {
                    let mut bumped = b_cur;
                    bumped[i] += max_bonus[i];
                    assert!((m.score(&bumped) - s0).abs() < 1e-9, "case {case} {stat:?}");
                }
            }
            assert!(m.score(&b_next) >= s0 - 1e-12, "case {case}");
            for i in 0..damage::STATS.len() {
                if let Some(t) = thresh[i] {
                    let mut bumped = b_cur;
                    bumped[i] += t;
                    let diff = m.score(&bumped) - s0;
                    assert!(
                        diff > 10. * damage::EPSILON,
                        "case {case} stat {i}: diff={diff} <= 10*EPSILON"
                    );
                }
            }
        }
    }
    sat_model.healer = None;
    let sat_thresh = sat_model.strict_thresholds(&[0.; damage::STATS.len()], &max_bonus);
    assert!(sat_thresh[Stat::MagicalAttack as usize].is_none());
    assert!(sat_thresh[Stat::MagicalCrit as usize].is_none());
}

/// The uptime worked out backwards from the end of the fight, second by second.
fn expected_uptime(chance: f64, active: f64, cooldown: Option<f64>) -> f64 {
    let wait = cooldown.unwrap_or(210.).max(active).ceil() as usize;
    let mut rest = vec![0.; 211];
    for second in (0..210).rev() {
        let left = (210 - second) as f64;
        let after = rest.get(second + wait).copied().unwrap_or(0.);
        rest[second] = chance * (active.min(left) + after) + (1. - chance) * rest[second + 1];
    }
    rest[0] / 210.
}

fn oracle_plan(input: &planner::Input) -> planner::Plan {
    use super::catalog::Id;
    use std::cmp::Ordering;

    fn matches(npc: &Npc, species: bool, target: Id, size: &str) -> bool {
        (target == 0 || species && target == npc.species) && (size == "all" || size == npc.size)
    }
    fn eval_passives(
        input: &planner::Input,
        ids: &[Id],
    ) -> (damage::Values, [Option<(f64, f64)>; damage::STATS.len()]) {
        let mut add = [0.; damage::STATS.len()];
        let mut rep: [Option<(f64, f64)>; damage::STATS.len()] = [None; damage::STATS.len()];
        for p in ids.iter().filter_map(|id| input.catalog.passives.get(id)) {
            if p.kind != 0 || p.probability != 1. || p.condition_value != 0. || !p.amount.is_finite()
            {
                continue;
            }
            if p.stat == 152 && p.method == 3 && matches!(p.condition, 0 | 25) {
                if matches(input.npc, input.species, p.species, &p.size) {
                    let slot = &mut add[Stat::HitDamage as usize];
                    *slot = (*slot as f32 + (p.amount as f32 - 1.)) as f64;
                }
                continue;
            }
            if p.method != 2 || !matches!(p.condition, 0 | 15 | 25) {
                continue;
            }
            let Some(stat) = damage::STATS[..12]
                .iter()
                .find(|s| s.types().contains(&p.stat))
                .copied()
            else {
                continue;
            };
            if matches!(p.stat, 116 | 117 | 1101..=1104) {
                if !(input.mode.healer_support && stat == Stat::MagicalDefense)
                    && matches(input.npc, input.species, p.species, &p.size)
                {
                    let amt = if matches!(p.stat, 116 | 117 | 1101 | 1102) {
                        p.amount.trunc()
                    } else {
                        p.amount
                    };
                    let slot = &mut rep[stat as usize];
                    *slot = Some(slot.map_or((amt, amt), |(lo, hi)| (lo.min(amt), hi.max(amt))));
                }
            } else {
                add[stat as usize] += p.amount;
            }
        }
        (add, rep)
    }
    fn merge_eff(
        a: &(damage::Values, [Option<(f64, f64)>; damage::STATS.len()]),
        b: &(damage::Values, [Option<(f64, f64)>; damage::STATS.len()]),
    ) -> (damage::Values, [Option<(f64, f64)>; damage::STATS.len()]) {
        let mut add = [0.; damage::STATS.len()];
        let mut rep = [None; damage::STATS.len()];
        for (i, stat) in damage::STATS.iter().enumerate() {
            let sum = a.0[i] + b.0[i];
            add[i] = if *stat == Stat::HitDamage {
                sum as f32 as f64
            } else {
                sum
            };
            rep[i] = match (a.1[i], b.1[i]) {
                (Some((lo, hi)), Some((x, y))) => Some((lo.min(x), hi.max(y))),
                (l, r) => l.or(r),
            };
        }
        (add, rep)
    }
    fn eff_vals(
        e: &(damage::Values, [Option<(f64, f64)>; damage::STATS.len()]),
    ) -> damage::Values {
        std::array::from_fn(|i| e.0[i] + e.1[i].map_or(0., |p| p.0))
    }
    fn scmp(a: f64, b: f64) -> Ordering {
        if (a - b).abs() <= damage::EPSILON {
            Ordering::Equal
        } else {
            a.total_cmp(&b)
        }
    }
    fn tie_priority_cmp(a: &damage::Values, b: &damage::Values, magical: bool) -> Ordering {
        for stat in planner::tie_priority_order(magical) {
            let c = scmp(a[stat as usize], b[stat as usize]);
            if c != Ordering::Equal {
                return c;
            }
        }
        Ordering::Equal
    }
    fn tie_cmp(
        a: &(Vec<Id>, Id, usize),
        b: &(Vec<Id>, Id, usize),
    ) -> Ordering {
        a.2.cmp(&b.2)
            .then_with(|| b.0.len().cmp(&a.0.len()))
            .then_with(|| b.1.cmp(&a.1))
            .then_with(|| b.0.cmp(&a.0))
    }

    // Enumerate legal decks.
    type Eff = (damage::Values, [Option<(f64, f64)>; damage::STATS.len()]);
    let mut legal_decks: Vec<(Vec<Id>, Id, usize, Eff)> = Vec::new();
    if !input.manage_cards {
        let mut ids = Vec::new();
        let mut cost = 0;
        let mut eff: Eff = ([0.; damage::STATS.len()], [None; damage::STATS.len()]);
        for &id in input.equipped {
            if let Some(card) = input.catalog.cards.get(&id) {
                ids.push(id);
                cost += card.cost;
                eff = merge_eff(&eff, &eval_passives(input, &card.passives));
            }
        }
        ids.sort_unstable();
        let retained = ids.len();
        legal_decks.push((ids, cost, retained, eff));
    } else {
        let mut by_cat = BTreeMap::<(Id, Id), Vec<(Id, Id, usize, Eff)>>::new();
        for (&id, &count) in input.owned {
            let Some(card) = input
                .catalog
                .cards
                .get(&id)
                .filter(|c| count == c.activation && c.cost <= input.limits.cost)
            else {
                continue;
            };
            let eff = eval_passives(input, &card.passives);
            if input.mode.healer_support
                && input.model.is_none()
                && eff.0[Stat::MagicalDefense as usize] <= 0.
            {
                continue;
            }
            by_cat
                .entry((card.property, card.category))
                .or_default()
                .push((
                    id,
                    card.cost,
                    usize::from(input.equipped.contains(&id)),
                    eff,
                ));
        }
        let cats: Vec<((Id, Id), Vec<(Id, Id, usize, Eff)>)> = by_cat.into_iter().collect();
        fn visit_decks(
            idx: usize,
            cats: &[((Id, Id), Vec<(Id, Id, usize, Eff)>)],
            limits: Limits,
            prop_counts: &mut BTreeMap<Id, usize>,
            ids: &mut Vec<Id>,
            cost: Id,
            retained: usize,
            eff: Eff,
            out: &mut Vec<(Vec<Id>, Id, usize, Eff)>,
        ) {
            if idx == cats.len() {
                let mut sorted = ids.clone();
                sorted.sort_unstable();
                out.push((sorted, cost, retained, eff));
                return;
            }
            visit_decks(
                idx + 1,
                cats,
                limits,
                prop_counts,
                ids,
                cost,
                retained,
                eff.clone(),
                out,
            );
            if ids.len() < limits.slots {
                let prop = cats[idx].0 .0;
                let p_used = prop_counts.get(&prop).copied().unwrap_or(0);
                if p_used < limits.duplicates {
                    *prop_counts.entry(prop).or_default() = p_used + 1;
                    for (id, c_cost, c_ret, c_eff) in &cats[idx].1 {
                        if *c_cost <= limits.cost - cost {
                            ids.push(*id);
                            visit_decks(
                                idx + 1,
                                cats,
                                limits,
                                prop_counts,
                                ids,
                                cost + *c_cost,
                                retained + *c_ret,
                                merge_eff(&eff, c_eff),
                                out,
                            );
                            ids.pop();
                        }
                    }
                    *prop_counts.get_mut(&prop).unwrap() = p_used;
                }
            }
        }
        visit_decks(
            0,
            &cats,
            input.limits,
            &mut BTreeMap::new(),
            &mut Vec::new(),
            0,
            0,
            ([0.; damage::STATS.len()], [None; damage::STATS.len()]),
            &mut legal_decks,
        );
    }

    // Enumerate legal collections.
    fn eval_col(
        input: &planner::Input,
        sel: &[(Id, &[Id])],
    ) -> (Vec<Id>, Id, usize, Eff) {
        let ids: Vec<Id> = sel.iter().map(|(id, _)| *id).collect();
        let passives: Vec<Id> = sel.iter().flat_map(|(_, ps)| ps.iter().copied()).collect();
        let mut eff = eval_passives(input, &passives);
        let mut groups = BTreeMap::<Id, Vec<(Id, f64)>>::new();
        for pid in passives.into_iter().collect::<BTreeSet<_>>() {
            let Some(p) = input.catalog.passives.get(&pid) else {
                continue;
            };
            if p.stat != 224
                || p.kind != 0
                || p.method != 4
                || p.probability <= 0.
                || p.condition_value != 0.
                || !matches!(p.condition, 0 | 25)
                || !matches(input.npc, input.species, p.species, &p.size)
            {
                continue;
            }
            let abn_id = p.amount as Id;
            if let Some(buff) = input
                .catalog
                .abnormalities
                .get(&abn_id)
                .filter(|b| b.duration > 0.)
            {
                groups
                    .entry(if buff.kind == 0 { abn_id } else { buff.kind })
                    .or_default()
                    .push((
                        abn_id,
                        expected_uptime(
                            p.probability * input.mode.crit_rate,
                            buff.duration / 1000.,
                            p.cooldown.map(|ms| ms / 1000.),
                        ),
                    ));
            }
        }
        for group in groups.values() {
            for stat in damage::STATS[..12].iter().copied() {
                let full = input.mode.healer_support && stat == Stat::MagicalDefense;
                let types = if full { &[1004][..] } else { stat.types() };
                let lower = group
                    .iter()
                    .map(|(abn_id, uptime)| {
                        let share = if full { 1. } else { *uptime };
                        input.catalog.abnormalities[abn_id]
                            .effects
                            .iter()
                            .filter(|(k, _)| types.contains(k))
                            .map(|(_, a)| a)
                            .sum::<f64>()
                            * share
                    })
                    .min_by(f64::total_cmp)
                    .unwrap_or(0.);
                eff.0[stat as usize] += lower;
            }
        }
        let retained = ids.iter().filter(|id| input.active.contains(id)).count();
        (ids, 0, retained, eff)
    }
    let unlocked = planner::unlocked_collections(input.catalog, input.owned);
    let mut legal_cols: Vec<(Vec<Id>, Id, usize, Eff)> = Vec::new();
    let opts: Vec<(Id, &[Id])> = unlocked.iter().map(|(&id, ps)| (id, ps.as_slice())).collect();
    if !input.manage {
        let fixed: Vec<_> = opts
            .into_iter()
            .filter(|(id, _)| input.active.contains(id))
            .collect();
        legal_cols.push(eval_col(input, &fixed));
    } else {
        fn visit_cols<'a>(
            idx: usize,
            opts: &[(Id, &'a [Id])],
            limit: usize,
            sel: &mut Vec<(Id, &'a [Id])>,
            input: &planner::Input,
            out: &mut Vec<(Vec<Id>, Id, usize, Eff)>,
        ) {
            out.push(eval_col(input, sel));
            if sel.len() < limit {
                for i in idx..opts.len() {
                    sel.push(opts[i]);
                    visit_cols(i + 1, opts, limit, sel, input, out);
                    sel.pop();
                }
            }
        }
        visit_cols(
            0,
            &opts,
            input.limits.combinations,
            &mut Vec::new(),
            input,
            &mut legal_cols,
        );
        let pinned: Vec<Id> = [
            input.mode.fixed_collection_effect,
            input.mode.secondary_collection_effect,
        ]
        .into_iter()
        .flatten()
        .filter(|id| unlocked.contains_key(id))
        .take(input.limits.combinations)
        .collect();
        legal_cols.retain(|c| pinned.iter().all(|id| c.0.contains(id)));
    }

    let mut best: Option<(
        &(Vec<Id>, Id, usize, Eff),
        &(Vec<Id>, Id, usize, Eff),
        Eff,
        damage::Values,
        f64,
    )> = None;
    let primary = input.mode.primary_fallback;
    for d in &legal_decks {
        for c in &legal_cols {
            let combined = merge_eff(&d.3, &c.3);
            let vals = eff_vals(&combined);
            let score = input.model.map_or(0., |m| m.score(&vals));
            let better = best.as_ref().is_none_or(|(od, oc, _, ovals, oscore)| {
                let sup = Stat::MagicalDefense as usize;
                (if input.mode.healer_support {
                    scmp(vals[sup], ovals[sup])
                } else {
                    Ordering::Equal
                })
                .then_with(|| scmp(score, *oscore))
                .then_with(|| {
                    if input.model.is_none() {
                        scmp(vals[primary as usize], ovals[primary as usize])
                    } else {
                        Ordering::Equal
                    }
                })
                .then_with(|| tie_priority_cmp(&vals, ovals, input.mode.magical))
                .then_with(|| (d.2 + c.2).cmp(&(od.2 + oc.2)))
                .then_with(|| (od.0.len() + oc.0.len()).cmp(&(d.0.len() + c.0.len())))
                .then_with(|| od.1.cmp(&d.1))
                .then_with(|| tie_cmp(&(d.0.clone(), d.1, d.2), &(od.0.clone(), od.1, od.2)))
                .then_with(|| tie_cmp(&(c.0.clone(), c.1, c.2), &(oc.0.clone(), oc.1, oc.2)))
                    == Ordering::Greater
            });
            if better {
                best = Some((d, c, combined, vals, score));
            }
        }
    }
    let (d, c, combined, vals, score) = best.unwrap();
    planner::Plan {
        cards: input.manage_cards.then(|| d.0.clone()),
        collections: input.manage.then(|| c.0.clone()),
        primary,
        primary_gain: vals[primary as usize],
        damage_gain: input.model.and_then(|m| {
            let base = m.score(&[0.; damage::STATS.len()]);
            (base > 0. && score.is_finite()).then_some(score / base - 1.)
        }),
        overlaps: combined.1.iter().flatten().any(|&(lo, hi)| lo != hi),
        healer: input.model.and_then(|m| m.healer.clone()),
    }
}

#[test]
fn randomized_planner_matches_brute_force_oracle() {
    let mut rng = XorShift64(0xD1B5_4A32_D192_ED03);
    let mut pid = 1u32;
    let stat_pool: &[(u32, u32)] = &[
        (3, 2),    // Power additive
        (1001, 2), // PA additive
        (1002, 2), // MA additive
        (1005, 2), // PC additive
        (1006, 2), // MC additive
        (1007, 2), // Piercing phys
        (1008, 2), // Piercing mag
        (1009, 2), // Red phys
        (1010, 2), // Red mag
        (1004, 2), // MDEF additive
        (152, 3),  // HitDamage
        (1101, 2), // PA replacement
        (1102, 2), // MA replacement
        (1103, 2), // PC replacement
        (1104, 2), // MC replacement
        (117, 2),  // MDEF replacement
    ];

    let (mut unsure, mut short_gain, mut full_gain) = (0, 0., 0.);
    for case in 0..1000 {
        let mut catalog = Catalog::default();
        let optimize = rng.bool(1, 2);
        let allow_neg = case % 4 == 3;
        let dyadic_hit = case % 10 != 9;
        let use_species = rng.bool(2, 3);
        let manage = rng.bool(4, 5);
        let job = match case % 7 {
            0 | 1 => 0,     // physical DPS
            2 | 3 => 4,     // magical DPS
            4 => 6,         // healer (Priest)
            5 => 7,         // healer (Mystic)
            _ => 8,         // hybrid / magical
        };
        let mut rng_mode = Config::read(&json!({})).mode(job).unwrap();
        if case % 5 == 0 {
            rng_mode.fixed_collection_effect = Some(101);
        }
        if case % 7 == 0 {
            rng_mode.secondary_collection_effect = Some(103);
        }
        if case % 3 == 0 {
            rng_mode.crit_rate = [0.05, 0.4, 1.][case / 3 % 3];
        }
        let mode = rng_mode;

        let npc_species = 10 + rng.usize(3) as u32;
        let npc_size = ["small", "medium", "large"][rng.usize(3)];
        let npc = Npc {
            species: npc_species,
            size: npc_size.into(),
        };

        // Build random abnormalities for proc overlaps (including kind=0 and shared kind>0).
        for abn_id in 1..=6u32 {
            let kind = if abn_id <= 2 {
                0
            } else if abn_id <= 4 {
                55
            } else {
                67
            };
            let mut effects = Vec::new();
            let count = 1 + rng.usize(2);
            for _ in 0..count {
                let st = [3, 1001, 1002, 1004, 1005, 1006][rng.usize(6)];
                let sign = if allow_neg && rng.bool(1, 5) { -1. } else { 1. };
                let amt = match st {
                    3 => sign * (1 + rng.usize(15)) as f64,
                    1005 | 1006 => sign * (1 + rng.usize(10)) as f64 * 0.01,
                    _ => sign * (1 + rng.usize(10)) as f64 * 250.,
                };
                effects.push((st, amt));
            }
            catalog.abnormalities.insert(
                abn_id,
                Buff {
                    kind,
                    duration: if abn_id == 6 && rng.bool(1, 4) {
                        0.
                    } else {
                        5000.
                    },
                    effects,
                },
            );
        }

        let mut make_passive = |rng: &mut XorShift64, is_col: bool| -> u32 {
            let id = pid;
            pid += 1;
            if is_col && rng.bool(1, 3) {
                let abn = 1 + rng.usize(6) as u32;
                let sp = if rng.bool(1, 4) {
                    10 + rng.usize(3) as u32
                } else {
                    0
                };
                catalog.passives.insert(
                    id,
                    Passive {
                        kind: 0,
                        method: 4,
                        stat: 224,
                        amount: abn as f64,
                        condition: 0,
                        condition_value: 0.,
                        species: sp,
                        size: "all".into(),
                        probability: 0.25,
                        cooldown: [None, Some(0.), Some(12_500.), Some(60_000.)][rng.usize(4)],
                    },
                );
                return id;
            }
            let (stat, method) = stat_pool[rng.usize(stat_pool.len())];
            let neg = allow_neg && rng.bool(1, 5);
            let amount = match stat {
                152 => {
                    let step = rng.usize(6) as f64 + 1.;
                    let delta = if dyadic_hit {
                        step / 64.
                    } else {
                        step * 0.015
                    };
                    if neg {
                        1. - delta
                    } else {
                        1. + delta
                    }
                }
                3 => {
                    let v = (1 + rng.usize(20)) as f64;
                    if neg { -v } else { v }
                }
                1005 | 1006 | 1103 | 1104 => {
                    let v = (1 + rng.usize(12)) as f64 * 0.01;
                    if neg { -v } else { v }
                }
                _ => {
                    let v = (1 + rng.usize(12)) as f64 * 300.;
                    if neg { -v } else { v }
                }
            };
            let sp = if rng.bool(1, 4) {
                10 + rng.usize(3) as u32
            } else {
                0
            };
            let sz = if rng.bool(1, 4) {
                ["small", "medium", "large"][rng.usize(3)]
            } else {
                "all"
            };
            catalog.passives.insert(
                id,
                Passive {
                    kind: 0,
                    method,
                    stat,
                    amount,
                    condition: if stat == 152 { 25 } else { 0 },
                    condition_value: 0.,
                    species: sp,
                    size: sz.into(),
                    probability: 1.,
                    cooldown: None,
                },
            );
            id
        };

        let num_cards = 6 + rng.usize(4);
        let num_props = 2 + rng.usize(3);
        let num_cats = 4 + rng.usize(3);
        let mut owned = BTreeMap::new();
        let mut equipped = BTreeSet::new();
        for c in 1..=num_cards as u32 {
            let prop = 1 + rng.usize(num_props) as u32;
            let cat = 1 + rng.usize(num_cats) as u32;
            let cost = rng.usize(4) as u32;
            let level = 1 + rng.usize(2) as u32;
            let p1 = make_passive(&mut rng, false);
            let mut passives = vec![p1];
            if rng.bool(1, 2) {
                passives.push(make_passive(&mut rng, false));
            }
            // Deliberately create tie-break duplicates sometimes.
            if c > 1 && rng.bool(1, 5) {
                if let Some(prev) = catalog.cards.get(&(c - 1)) {
                    passives = prev.passives.clone();
                }
            }
            catalog.cards.insert(
                c,
                Card {
                    category: cat,
                    property: prop,
                    level,
                    cost,
                    activation: 1,
                    passives,
                },
            );
            if rng.bool(7, 8) {
                owned.insert(c, 1);
                if rng.bool(1, 4) {
                    equipped.insert(c);
                }
            } else {
                owned.insert(c, 0);
            }
        }

        let num_cols = 4 + rng.usize(4);
        let mut active = BTreeSet::new();
        let active_cats: Vec<u32> = (1..=num_cats as u32).collect();
        for col_id in 100..100 + num_cols as u32 {
            let cat_pick = active_cats[rng.usize(active_cats.len())];
            let p1 = make_passive(&mut rng, true);
            let mut ps = vec![(p1, 0)];
            if rng.bool(1, 2) {
                let p2 = make_passive(&mut rng, true);
                ps.push((p2, if rng.bool(1, 2) { 1 } else { 2 }));
            }
            catalog.combinations.insert(
                col_id,
                Combination {
                    categories: vec![cat_pick],
                    passives: ps,
                },
            );
            if rng.bool(1, 4) {
                active.insert(col_id);
            }
        }

        let limits = Limits {
            slots: 2 + rng.usize(3),
            duplicates: 1 + rng.usize(3),
            cost: 3 + rng.usize(7) as u32,
            combinations: if case % 19 == 0 {
                0
            } else {
                1 + rng.usize(3)
            },
        };

        let mut model = if optimize {
            let stats = Stats {
                values: [
                    if case % 11 == 0 { -20. } else { 250. },
                    45000.,
                    38000.,
                    1.6,
                    1.5,
                    if case % 13 == 0 { 41000. } else { 2500. },
                    if case % 13 == 1 { 42000. } else { 2200. },
                    if case % 17 == 0 { 95000. } else { 3000. },
                    3000.,
                    0.,
                    0.,
                    0.,
                    0.,
                ],
                generic_crit: if case % 15 == 0 { 0. } else { 2.0 },
            };
            let skills = [Skill {
                id: 10100,
                magical: mode.magical,
                physical_factor: if mode.magical {
                    if case % 7 == 6 { 0.3 } else { 0.0 }
                } else {
                    0.9
                },
                magical_factor: if mode.magical {
                    0.9
                } else if case % 7 == 6 {
                    0.3
                } else {
                    0.0
                },
                weight: 100.,
            }];
            let mut m =
                Model::profile(stats, &skills, mode.magical, &BTreeMap::from([(1, 1)])).unwrap();
            m.crit_rate = mode.crit_rate;
            if matches!(job, 6 | 7) || rng.bool(1, 3) {
                m.healer = Some(damage::HealerShred {
                    magical_defense: 30_000.,
                });
            }
            Some(m)
        } else {
            None
        };
        if let Some(m) = &mut model {
            if case % 23 == 0 {
                // Stress saturating / unsafe base stat fallback.
                m.stats.values[Stat::PhysicalPiercing as usize] = 0.;
            }
            if case % 29 == 0 {
                m.stats.values[Stat::Power as usize] = -105.;
            }
            if case % 31 == 0 {
                m.stats.values[Stat::PhysicalCrit as usize] = -0.1;
            }
            if case % 37 == 0 {
                m.stats.generic_crit = 0.;
                m.stats.values[Stat::PhysicalAttack as usize] = 0.;
                m.stats.values[Stat::MagicalAttack as usize] = 0.;
            }
        }

        for manage_cards in [false, true] {
            let input = || planner::Input {
                catalog: &catalog,
                owned: &owned,
                equipped: &equipped,
                active: &active,
                limits,
                mode: &mode,
                npc: &npc,
                species: use_species,
                manage_cards,
                manage,
                model: model.as_ref(),
            };
            let actual = planner::plan(input()).unwrap();
            let oracle = oracle_plan(&input());

            // Cut short after a single set it still ends with a legal one, and knows when it
            // can't be sure that it is the best.
            let (short, sure) =
                planner::search(input(), [1, 1], &AtomicBool::new(false)).unwrap();
            unsure += u32::from(!sure);
            if let (Some(a), Some(o)) = (short.damage_gain, oracle.damage_gain) {
                if !mode.healer_support {
                    assert!(a < o + 1e-5, "case {case}: {a} is better than possible, {o}");
                    assert!(!sure || (a - o).abs() < 1e-5, "case {case}: sure of {a}, not {o}");
                    short_gain += a;
                    full_gain += o;
                }
            }
            if let Some(ids) = &short.cards {
                let cards: Vec<_> = ids.iter().map(|id| &catalog.cards[id]).collect();
                let kinds: BTreeSet<_> = cards.iter().map(|c| (c.property, c.category)).collect();
                assert!(cards.len() <= limits.slots && kinds.len() == cards.len());
                assert!(cards.iter().map(|c| c.cost).sum::<u32>() <= limits.cost);
                assert!(cards.iter().all(|card| {
                    cards.iter().filter(|c| c.property == card.property).count()
                        <= limits.duplicates
                }));
            }

            if dyadic_hit {
                assert_eq!(
                    actual.cards, oracle.cards,
                    "case {case} manage_cards={manage_cards} cards mismatch"
                );
                let sorted = |c: &Option<Vec<Id>>| {
                    c.as_ref().map(|ids| {
                        let mut v = ids.clone();
                        v.sort_unstable();
                        v
                    })
                };
                assert_eq!(
                    sorted(&actual.collections),
                    sorted(&oracle.collections),
                    "case {case} manage_cards={manage_cards} collections mismatch"
                );
                assert_eq!(actual.primary, oracle.primary);
                assert!(
                    (actual.primary_gain - oracle.primary_gain).abs() < 1e-8,
                    "case {case} manage_cards={manage_cards} primary_gain mismatch"
                );
                assert_eq!(
                    actual.overlaps, oracle.overlaps,
                    "case {case} manage_cards={manage_cards} overlaps"
                );
            } else {
                assert_eq!(actual.primary, oracle.primary);
                match (actual.damage_gain, oracle.damage_gain) {
                    (Some(a), Some(o)) => assert!(
                        (a - o).abs() < 1e-5,
                        "case {case} manage_cards={manage_cards} decimal HitDamage score mismatch: {a} vs {o}"
                    ),
                    (None, None) => {
                        assert!((actual.primary_gain - oracle.primary_gain).abs() < 1e-6);
                    }
                    _ => panic!("case {case} manage_cards={manage_cards} damage_gain presence mismatch"),
                }
            }
        }
    }
    assert!(unsure > 20 && short_gain > full_gain * 0.95, "{short_gain} of {full_gain}");
}

#[test]
fn endgame_stress_test_completes_within_limits() {
    let mut rng = XorShift64(0xCAFE_BABE_1234_5678);
    let mut catalog = Catalog::default();
    let mut owned = BTreeMap::new();
    let mut equipped = BTreeSet::new();
    let mut active = BTreeSet::new();
    let mut pid = 1u32;

    // 160 owned cards across 8 properties and 70 categories.
    for cat in 1..=70u32 {
        let prop = ((cat - 1) * 8) / 70 + 1;
        let variants = if cat <= 20 { 3 } else { 2 };
        for v in 0..variants {
            let card_id = (cat - 1) * 3 + v + 1;
            let mut passives = Vec::new();
            let p_count = 1 + usize::from(rng.bool(1, 2));
            for j in 0..p_count {
                let p_id = pid;
                pid += 1;
                let (stat, method, amount, cond) = match (cat + j as u32 + v) % 9 {
                    0 => (3, 2, (4 + rng.usize(18)) as f64, 0),
                    1 => (1001, 2, (400 + rng.usize(3500)) as f64, 0),
                    2 => (1005, 2, (2 + rng.usize(12)) as f64 * 0.01, 0),
                    3 => (1007, 2, (200 + rng.usize(1800)) as f64, 0),
                    4 => (1009, 2, (200 + rng.usize(2200)) as f64, 0),
                    5 => (152, 3, 1.0 + (1 + rng.usize(9)) as f64 * 0.01, 25),
                    6 => (1101, 2, (1200 + rng.usize(4000)) as f64, 0),
                    7 => (1002, 2, (300 + rng.usize(2500)) as f64, 0),
                    _ => (1004, 2, (500 + rng.usize(2500)) as f64, 0),
                };
                catalog.passives.insert(
                    p_id,
                    Passive {
                        kind: 0,
                        method,
                        stat,
                        amount,
                        condition: cond,
                        condition_value: 0.,
                        species: if rng.bool(1, 5) { 10 + rng.usize(4) as u32 } else { 0 },
                        size: if rng.bool(1, 6) {
                            "large".into()
                        } else {
                            "all".into()
                        },
                        probability: 1.,
                        cooldown: None,
                    },
                );
                passives.push(p_id);
            }
            let cost = 1 + ((cat + v * 2) % 7);
            catalog.cards.insert(
                card_id,
                Card {
                    category: cat,
                    property: prop,
                    level: 1 + (v % 3),
                    cost,
                    activation: 1,
                    passives,
                },
            );
            owned.insert(card_id, 1);
            if v == 0 && cat <= 6 {
                equipped.insert(card_id);
            }
        }
    }
    assert!(owned.len() >= 150);

    // Procs for collection overlaps.
    for abn_id in 1..=12u32 {
        let kind = if abn_id <= 4 {
            0
        } else if abn_id <= 8 {
            88
        } else {
            99
        };
        catalog.abnormalities.insert(
            abn_id,
            Buff {
                kind,
                duration: 5000.,
                effects: match abn_id % 4 {
                    0 => vec![(3, 12.)],
                    1 => vec![(1001, 1600.)],
                    2 => vec![(1005, 0.06)],
                    _ => vec![(1004, 1500.)],
                },
            },
        );
    }

    // 110 unlocked collections (species-filtered, proc, replacement, irrelevant defense/off-stat).
    for col_id in 1..=110u32 {
        let p_id = pid;
        pid += 1;
        let passive = match col_id % 6 {
            0 => Passive {
                kind: 0,
                method: 4,
                stat: 224,
                amount: (1 + (col_id % 12)) as f64,
                condition: 0,
                condition_value: 0.,
                species: 0,
                size: "all".into(),
                probability: 0.25,
                cooldown: None,
            },
            1 => Passive {
                kind: 0,
                method: 2,
                stat: 3,
                amount: (5 + (col_id % 16)) as f64,
                condition: 0,
                condition_value: 0.,
                species: if col_id % 2 == 0 { 10 } else { 99 },
                size: "all".into(),
                probability: 1.,
                cooldown: None,
            },
            2 => Passive {
                kind: 0,
                method: 2,
                stat: 1004,
                amount: 1200.,
                condition: 0,
                condition_value: 0.,
                species: 0,
                size: "all".into(),
                probability: 1.,
                cooldown: None,
            },
            3 => Passive {
                kind: 0,
                method: 3,
                stat: 152,
                amount: 1.0 + (1 + (col_id % 6)) as f64 * 0.01,
                condition: 25,
                condition_value: 0.,
                species: 0,
                size: "all".into(),
                probability: 1.,
                cooldown: None,
            },
            4 => Passive {
                kind: 0,
                method: 2,
                stat: 1103,
                amount: 0.04 + (col_id % 5) as f64 * 0.01,
                condition: 0,
                condition_value: 0.,
                species: 0,
                size: "all".into(),
                probability: 1.,
                cooldown: None,
            },
            _ => Passive {
                kind: 0,
                method: 2,
                stat: 1001,
                amount: (500 + (col_id % 10) * 250) as f64,
                condition: 0,
                condition_value: 0.,
                species: 0,
                size: "all".into(),
                probability: 1.,
                cooldown: None,
            },
        };
        catalog.passives.insert(p_id, passive);
        catalog.combinations.insert(
            col_id,
            Combination {
                categories: vec![1 + (col_id % 70)],
                passives: vec![(p_id, 0)],
            },
        );
        if col_id <= 3 {
            active.insert(col_id);
        }
    }

    let limits = Limits {
        slots: 8,
        duplicates: 3,
        cost: 28,
        combinations: 4,
    };
    let stats = Stats {
        values: [
            320., 75_000., 40_000., 1.85, 1.5, 4_200., 2_000., 6_000., 3_000., 0., 0., 0., 0.,
        ],
        generic_crit: 2.2,
    };
    let model = Model::profile(
        stats.clone(),
        &[Skill {
            id: 10100,
            magical: false,
            physical_factor: 0.9,
            magical_factor: 0.1,
            weight: 100.,
        }],
        false,
        &BTreeMap::from([(1, 1)]),
    )
    .unwrap();
    let npc = Npc {
        species: 10,
        size: "large".into(),
    };
    let unlocked = planner::unlocked_collections(&catalog, &owned);
    assert!(unlocked.len() >= 100);

    let mode = Config::read(&json!({
        "optimizePower": true,
        "manageCombines": true,
        "useSpecies": true,
    }))
    .mode(0)
    .unwrap();

    let plan = planner::plan(planner::Input {
        catalog: &catalog,
        owned: &owned,
        equipped: &equipped,
        active: &active,
        limits,
        mode: &mode,
        npc: &npc,
        species: true,
        manage_cards: true,
        manage: true,
        model: Some(&model),
    })
    .unwrap();

    let planned_cards = plan.cards.as_ref().unwrap();
    assert!(planned_cards.len() <= limits.slots);
    let mut prop_counts = BTreeMap::<catalog::Id, usize>::new();
    let mut cats = BTreeSet::<catalog::Id>::new();
    let mut total_cost = 0u32;
    let unique_cards: BTreeSet<_> = planned_cards.iter().copied().collect();
    assert_eq!(unique_cards.len(), planned_cards.len());
    for &id in planned_cards {
        let card = &catalog.cards[&id];
        assert_eq!(owned.get(&id), Some(&card.activation));
        total_cost += card.cost;
        *prop_counts.entry(card.property).or_default() += 1;
        assert!(cats.insert(card.category));
    }
    assert!(total_cost <= limits.cost);
    assert!(prop_counts.values().all(|&n| n <= limits.duplicates));

    let cols = plan.collections.as_ref().unwrap();
    assert!(cols.len() <= limits.combinations);
    let unique_cols: BTreeSet<_> = cols.iter().copied().collect();
    assert_eq!(unique_cols.len(), cols.len());
    assert!(cols.iter().all(|id| unlocked.contains_key(id)));
    assert!(plan.damage_gain.is_some_and(|g| g.is_finite() && g > 0.));

    // Also verify collection-only mode on the same 160-card / 110-collection catalog.
    let col_only = planner::plan(planner::Input {
        catalog: &catalog,
        owned: &owned,
        equipped: &equipped,
        active: &active,
        limits,
        mode: &mode,
        npc: &npc,
        species: true,
        manage_cards: false,
        manage: true,
        model: Some(&model),
    })
    .unwrap();
    assert!(col_only.cards.is_none());
    let col_only_ids = col_only.collections.as_ref().unwrap();
    assert!(col_only_ids.len() <= limits.combinations);
    assert!(col_only_ids.iter().all(|id| unlocked.contains_key(id)));

    // Also stress non-damage and healer support modes on the same 160-card / 110-collection catalog.
    let non_dmg_mode = Config::read(&json!({
        "optimizePower": false,
        "manageCombines": true,
        "useSpecies": true,
    }))
    .mode(0)
    .unwrap();
    let non_dmg = planner::plan(planner::Input {
        catalog: &catalog,
        owned: &owned,
        equipped: &equipped,
        active: &active,
        limits,
        mode: &non_dmg_mode,
        npc: &npc,
        species: true,
        manage_cards: true,
        manage: true,
        model: None,
    })
    .unwrap();
    assert!(non_dmg.cards.as_ref().unwrap().len() <= limits.slots);
    assert!(non_dmg.collections.as_ref().unwrap().len() <= limits.combinations);

    let healer_mode = Config::read(&json!({
        "optimizePower": true,
        "manageCombines": true,
        "useSpecies": true,
    }))
    .mode(6)
    .unwrap();
    let healer_model = Model::profile(
        stats,
        &[Skill {
            id: 10100,
            magical: true,
            physical_factor: 0.0,
            magical_factor: 1.0,
            weight: 100.,
        }],
        true,
        &BTreeMap::from([(1, 1)]),
    )
    .unwrap();
    let healer_plan = planner::plan(planner::Input {
        catalog: &catalog,
        owned: &owned,
        equipped: &equipped,
        active: &active,
        limits,
        mode: &healer_mode,
        npc: &npc,
        species: true,
        manage_cards: true,
        manage: true,
        model: Some(&healer_model),
    })
    .unwrap();
    assert!(healer_plan.cards.as_ref().unwrap().len() <= limits.slots);
    assert!(healer_plan.collections.as_ref().unwrap().len() <= limits.combinations);
}

#[test]
fn pinned_collections_win_and_automatic_ones_follow_the_score() {
    let mut catalog = Catalog::default();
    for (id, passive, stat, method, amount, species) in [
        (35, 35003302, 1006, 2, 0.0369, 1), // Lie Like a Rug
        (23, 35002201, 1102, 2, 2000., 1),  // Immense (Giant)
        (25, 35002401, 1102, 2, 2000., 3),  // Nyah, Nyah! (Dragon)
        (17, 35100007, 1, 3, 1.01, 0),      // At Last United
        (8, 42, 1002, 2, 10_000., 0),       // Highest-math non-species option
    ] {
        catalog.cards.insert(
            id,
            Card {
                category: id,
                property: id,
                level: 1,
                cost: 1,
                activation: 1,
                passives: vec![],
            },
        );
        catalog.combinations.insert(
            id,
            Combination {
                categories: vec![id],
                passives: vec![(passive, 0)],
            },
        );
        catalog.passives.insert(
            passive,
            Passive {
                kind: 0,
                method,
                stat,
                amount,
                condition: if species == 0 { 0 } else { 25 },
                condition_value: 0.,
                species,
                size: "all".into(),
                probability: 1.,
                cooldown: None,
            },
        );
    }
    let model = Model::profile(
        Stats {
            values: [
                300., 55000., 45000., 1.8, 1.6, 3600., 2600., 5200., 5200., 0., 0., 0., 0.,
            ],
            generic_crit: 2.,
        },
        &[Skill {
            id: 10100,
            physical_factor: 0.2,
            magical_factor: 0.8,
            weight: 50.,
            magical: true,
        }],
        true,
        &BTreeMap::from([(1, 1)]),
    )
    .unwrap();
    let plan = |main, secondary, boss, slots, locked, active, manage| {
        let cfg = Config::read(&json!({
            "fixedCollectionEffect": main,
            "secondaryCollectionEffect": secondary
        }));
        let mode = cfg.mode(11).unwrap();
        planner::plan(planner::Input {
            catalog: &catalog,
            owned: &[8, 17, 23, 25, 35]
                .into_iter()
                .filter(|&id| Some(id) != locked)
                .map(|id| (id, 1))
                .collect(),
            equipped: &BTreeSet::new(),
            active: &BTreeSet::from([active]),
            limits: Limits {
                slots: 1,
                duplicates: 1,
                cost: 1,
                combinations: slots,
            },
            mode: &mode,
            npc: &Npc {
                species: boss,
                size: "large".into(),
            },
            species: true,
            manage_cards: false,
            manage,
            model: Some(&model),
        })
        .unwrap()
    };

    // Main pinned, Secondary = Auto: the best of the rest, whatever the boss type.
    assert_eq!(plan(35, 0, 1, 2, None, 25, true).collections, Some(vec![35, 8]));
    assert_eq!(plan(35, 0, 3, 2, None, 23, true).collections, Some(vec![35, 8]));
    // A matching type earns its real bonus and takes the next slot.
    assert_eq!(plan(35, 0, 3, 3, None, 23, true).collections, Some(vec![35, 8, 25]));
    assert_eq!(plan(35, 0, 1, 3, None, 25, true).collections, Some(vec![35, 8, 23]));
    assert_eq!(plan(35, 0, 0, 1, None, 25, true).collections, Some(vec![35]));
    assert_eq!(plan(35, 0, 3, 0, None, 25, true).collections, Some(vec![]));
    // A pinned one the player does not have leaves its slot to the best of the rest.
    assert_eq!(plan(35, 0, 3, 2, Some(35), 35, true).collections, Some(vec![8, 25]));
    // Auto / Auto.
    assert_eq!(plan(0, 0, 3, 2, None, 17, true).collections, Some(vec![8, 25]));
    assert_eq!(plan(0, 0, 1, 2, None, 17, true).collections, Some(vec![8, 23]));
    // No type matches: Lie Like a Rug is the second best.
    assert_eq!(plan(0, 0, 0, 2, None, 17, true).collections, Some(vec![8, 35]));
    // Main = Auto, Secondary pinned; Main & Secondary both pinned.
    assert_eq!(plan(0, 17, 3, 2, None, 23, true).collections, Some(vec![17, 8]));
    assert_eq!(plan(35, 17, 3, 2, None, 25, true).collections, Some(vec![35, 17]));
    assert_eq!(plan(35, 17, 3, 3, None, 25, true).collections, Some(vec![35, 17, 8]));
    // Duplicate ID in Secondary is ignored (treated as Auto).
    assert_eq!(plan(35, 35, 3, 2, None, 23, true).collections, Some(vec![35, 8]));
    assert_eq!(plan(35, 0, 3, 2, None, 25, false).collections, None);
}

#[test]
fn equal_damage_ties_break_by_power_amp_crit_piercing_ignore() {
    let model = Model::profile(
        Stats {
            values: [
                300., 50_000., 0., 1.8, 1.0, 40_000., 0., 5_000., 0., 0., 0., 0., 0.,
            ],
            generic_crit: 2.,
        },
        &[Skill {
            id: 10100,
            physical_factor: 1.0,
            magical_factor: 0.0,
            weight: 100.,
            magical: false,
        }],
        false,
        &BTreeMap::from([(1, 1)]),
    )
    .unwrap();
    let cfg = Config::read(&json!({}));
    let mode = cfg.mode(0).unwrap();
    let make_catalog = |items: &[(Id, u32, f64)]| {
        let mut catalog = Catalog::default();
        for &(id, stat, amount) in items {
            catalog.cards.insert(
                id,
                Card {
                    category: id,
                    property: id,
                    level: 1,
                    cost: 1,
                    activation: 1,
                    passives: vec![],
                },
            );
            catalog.combinations.insert(
                id,
                Combination {
                    categories: vec![id],
                    passives: vec![(id * 100, 0)],
                },
            );
            catalog.passives.insert(
                id * 100,
                Passive {
                    kind: 0,
                    method: 2,
                    stat,
                    amount,
                    condition: 0,
                    condition_value: 0.,
                    species: 0,
                    size: "all".into(),
                    probability: 1.,
                    cooldown: None,
                },
            );
        }
        catalog
    };
    let run = |items: &[(Id, u32, f64)], active: &[Id]| {
        let catalog = make_catalog(items);
        planner::plan(planner::Input {
            catalog: &catalog,
            owned: &items.iter().map(|&(id, _, _)| (id, 1)).collect(),
            equipped: &BTreeSet::new(),
            active: &active.iter().copied().collect(),
            limits: Limits {
                slots: 1,
                duplicates: 1,
                cost: 1,
                combinations: 1,
            },
            mode: &mode,
            npc: &Npc {
                species: 0,
                size: "all".into(),
            },
            species: true,
            manage_cards: false,
            manage: true,
            model: Some(&model),
        })
        .unwrap()
    };
    // With PhysicalPiercing capped at 40_000 and Magical* unused, all zero-damage bonuses tie on damage:
    // Amp (1002) > Crit Power (1006) > Piercing (1007) > Ignore (1010).
    assert_eq!(run(&[(1, 1006, 0.1), (2, 1002, 500.)], &[1]).collections, Some(vec![2]));
    assert_eq!(run(&[(1, 1007, 500.), (2, 1006, 0.1)], &[1]).collections, Some(vec![2]));
    assert_eq!(run(&[(1, 1010, 500.), (2, 1007, 500.)], &[1]).collections, Some(vec![2]));
    // Real damage ALWAYS beats tie-break order (Ignore +5000 deals more damage than +0-damage Mag Amp).
    assert_eq!(run(&[(1, 1002, 500.), (2, 1009, 5000.)], &[1]).collections, Some(vec![2]));
    // Real damage from Power beats Crit Power when it scores higher, and Power beats Amp on equal 0-damage.
    let zero_model = Model::profile(
        Stats {
            values: [
                300., 0., 0., 0., 0., 40_000., 0., 0., 0., 0., 0., 0., 0.,
            ],
            generic_crit: 0.,
        },
        &[Skill {
            id: 10100,
            physical_factor: 1.0,
            magical_factor: 0.0,
            weight: 100.,
            magical: false,
        }],
        false,
        &BTreeMap::from([(1, 1)]),
    )
    .unwrap();
    let cat = make_catalog(&[(1, 1001, 500.), (2, 3, 10.)]);
    let tied = planner::plan(planner::Input {
        catalog: &cat,
        owned: &BTreeMap::from([(1, 1), (2, 1)]),
        equipped: &BTreeSet::new(),
        active: &BTreeSet::from([1]),
        limits: Limits {
            slots: 1,
            duplicates: 1,
            cost: 1,
            combinations: 1,
        },
        mode: &mode,
        npc: &Npc {
            species: 0,
            size: "all".into(),
        },
        species: true,
        manage_cards: false,
        manage: true,
        model: Some(&zero_model),
    })
    .unwrap();
    assert_eq!(tied.collections, Some(vec![2]));
}

#[test]
fn collections_cache_round_trips_labels_and_passive_summaries() {
    let dir = tempfile::tempdir().unwrap();
    let mut catalog = Catalog::default();
    catalog.species.insert(1, "Giant".into());
    catalog.combinations.insert(
        23,
        Combination {
            categories: vec![1],
            passives: vec![(100, 0)],
        },
    );
    catalog.combinations.insert(
        99,
        Combination {
            categories: vec![2],
            passives: vec![(101, 0)],
        },
    );
    catalog.passives.insert(
        100,
        Passive {
            kind: 0,
            method: 2,
            stat: 1102,
            amount: 2000.,
            condition: 25,
            condition_value: 0.,
            species: 1,
            size: "all".into(),
            probability: 1.,
            cooldown: None,
        },
    );
    catalog.passives.insert(
        101,
        Passive {
            kind: 0,
            method: 2,
            stat: 3,
            amount: 12.,
            condition: 0,
            condition_value: 0.,
            species: 0,
            size: "all".into(),
            probability: 1.,
            cooldown: None,
        },
    );
    write_collections_cache(dir.path(), &catalog).unwrap();
    let items = read_collections(dir.path());
    assert_eq!(
        items,
        vec![
            CollectionOption {
                id: 23,
                label: "Immense".into(),
                detail: "Giant · Mag. Amp +2000".into(),
            },
            CollectionOption {
                id: 99,
                label: "Collection #99".into(),
                detail: "Power +12".into(),
            },
        ]
    );
}

/// The mod with this clock, an empty catalog and a client that answers nothing by itself.
/// Questions to the client go to `asked`.
pub(super) struct Fixture {
    _root: tempfile::TempDir,
    _runtime: Runtime,
    pub d: Dispatch,
    pub actor: Actor,
    pub broker: Arc<toolbox_native::query::Broker>,
    pub asked: Arc<Mutex<Vec<Value>>>,
}
pub(super) fn fixture(clock: Millis) -> Option<Fixture> {
    use toolbox_native::{query::Broker, runtime::Scope, session::ClientServices};
    let profile = toolbox_core::test_env::release_dir()?;
    let root = tempfile::tempdir().unwrap();
    let catalog = Arc::new(ProtocolCatalog::load(&profile.join("data"), "pc", 100).unwrap());
    let mut d = Dispatch::new(
        catalog,
        Arc::new(PaddingTable::default()),
        376012,
        100,
        2,
        "pc",
        false,
    );
    wire::bind(&mut d).unwrap();
    let mut runtime = Runtime::default();
    let owner = runtime.load("auto-boss-cards", Scope::Network(1)).unwrap();
    let settings_bank = toolbox_native::settings::Bank::new(root.path());
    let asked = Arc::new(Mutex::new(Vec::new()));
    let questions = asked.clone();
    let broker = Broker::new(
        Arc::new(move |_, _, question| {
            questions.lock().unwrap().push(question);
            Ok(())
        }),
        clock.clone(),
    );
    let random = toolbox_native::random::system();
    let client = ClientServices {
        shared: None,
        game_pid: 0,
        input: None,
        web: None,
        external: None,
        client_id: 1,
        server_id: json!(1),
        server_name: "fixture".into(),
        language: String::new(),
        queries: broker.clone(),
        data: None,
        settings: settings_bank.clone(),
        random: random.clone(),
    };
    let client = host::services(ID, &app_services(client, settings_bank.clone(), random))
        .client
        .unwrap();
    let chat = Chat::install(
        &mut runtime,
        &mut d,
        settings_bank.get("command").unwrap(),
        "eme",
        "live",
    )
    .unwrap();
    let actor = Actor {
        me: Character::default(),
        me_id: Arc::new(AtomicU64::new(0)),
        cards: Collection {
            cards_ready: true,
            combines_ready: true,
            owned: BTreeMap::from([(1, 2), (2, 2)]),
            presets: BTreeMap::from([(0, BTreeSet::from([1]))]),
            active: BTreeSet::from([71]),
            preset: 0,
            level: 1,
        },
        lookup: Lookup::new(&client, &owner, Default::default()).unwrap(),
        mobs: IndexMap::new(),
        gone: VecDeque::new(),
        target: None,
        expected: None,
        continent: 0,
        root: root.path().to_path_buf(),
        settings: settings_bank.get("auto-boss-cards").unwrap(),
        cfg: Config::read(&defaults()),
        chat,
        clock,
        wake: Default::default(),
        revision: 0,
        plan: None,
        computing: None,
        plans: Plans::default(),
        prepared: 0,
        next_prepare: 0,
        apply: false,
        blocked: false,
        pending: None,
        due: 0,
        last_snapshot: None,
        asked: 0,
        unanswered: 0,
        after_revive: false,
        told: None,
        next_config_read: 0,
    };
    Some(Fixture {
        _root: root,
        _runtime: runtime,
        d,
        actor,
        broker,
        asked,
    })
}

#[test]
fn collection_only_mode_changes_collections_without_touching_equipped_deck() {
    let Some(Fixture { mut actor, _root, .. }) = fixture(Arc::new(|| 1000)) else {
        return;
    };

    // Collection-only plan (cards: None) must ONLY emit deactivate/activate collection operations,
    // never C_MOUNT_CARD / C_UNMOUNT_CARD.
    let col_only_plan = Plan {
        cards: None,
        collections: Some(vec![70]),
        primary: Stat::PhysicalCrit,
        primary_gain: 0.06,
        damage_gain: None,
        overlaps: false,
        healer: None,
    };
    assert!(actor.plan_message(&col_only_plan).contains("Cards unchanged"));
    let first = actor.next_operation(&col_only_plan).unwrap();
    assert_eq!(first.request(), "C_DEACTIVATE_CARD_COMBINE_LIST");
    assert_eq!(first.payload(100), json!({"id": 71}));
    actor.cards.active.remove(&71);

    let second = actor.next_operation(&col_only_plan).unwrap();
    assert_eq!(second.request(), "C_ACTIVATE_CARD_COMBINE_LIST");
    assert_eq!(second.payload(100), json!({"id": 70}));
    actor.cards.active.insert(70);

    assert!(actor.next_operation(&col_only_plan).is_none());
    assert_eq!(actor.cards.presets[&0], BTreeSet::from([1]));
}

#[test]
fn deck_changes_are_off_until_the_player_turns_them_on() {
    assert!(!Config::read(&defaults()).change_deck);
    // Settings saved by v0.1.0 may still hold this.
    assert!(!Config::read(&json!({"manageCards": true})).change_deck);
    assert!(Config::read(&json!({"changeDeck": true})).change_deck);
}

#[test]
fn deck_swap_keeps_the_deck_full_and_legal() {
    let card = |property, category, cost| catalog::Card {
        category,
        property,
        level: 1,
        cost,
        activation: 2,
        passives: vec![],
    };
    let mut catalog = Catalog::default();
    for id in 1..=12 {
        catalog.cards.insert(id, card(id % 4, id, 3));
    }
    catalog.levels.insert(
        1,
        Limits {
            slots: 6,
            duplicates: 2,
            cost: 18,
            combinations: 2,
        },
    );
    let run = |catalog: Option<&Catalog>, from: BTreeSet<u32>, wanted: &[u32]| {
        let (mut deck, mut fewest, mut steps) = (from, usize::MAX, 0);
        while let Some((id, add)) = deck_step(catalog, 1, &deck, wanted) {
            assert!(if add { deck.insert(id) } else { deck.remove(&id) });
            assert!(deck.len() <= 6, "more cards than slots");
            fewest = fewest.min(deck.len());
            steps += 1;
            assert!(steps <= 12, "swap does not finish");
        }
        assert_eq!(deck, wanted.iter().copied().collect());
        fewest
    };
    let old = BTreeSet::from([1, 2, 3, 4, 5, 6]);
    // One card out, one card in.
    assert_eq!(run(Some(&catalog), old.clone(), &[7, 8, 9, 10, 11, 12]), 5);
    // An empty deck simply fills, a finished one is left alone.
    run(Some(&catalog), BTreeSet::new(), &[7, 8, 9]);
    assert!(deck_step(Some(&catalog), 1, &old, &[1, 2, 3, 4, 5, 6]).is_none());
    // Without known limits everything unwanted leaves first.
    assert_eq!(run(None, old.clone(), &[7, 8]), 0);
    // An expensive card waits until enough points are free.
    catalog.cards.insert(20, card(9, 20, 9));
    assert_eq!(run(Some(&catalog), old.clone(), &[1, 2, 3, 20]), 3);

    let mut owned: BTreeMap<_, _> = (1..=6).map(|id| (id, 2)).collect();
    assert!(deck_known(&catalog, &owned, &old));
    owned.insert(3, 1);
    assert!(!deck_known(&catalog, &owned, &old));
    assert!(!deck_known(&catalog, &owned, &BTreeSet::from([99])));
}
