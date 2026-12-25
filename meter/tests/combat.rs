use toolbox_meter::{
    aggregate::{self, Selection},
    combat::{DamageKind, Meter, Options, Rejected, SkillHit},
    entity::{Entity, Kind, PlayerKey},
    geometry,
};
fn player(id: u64, party: bool) -> Entity {
    Entity::new(
        id,
        format!("Player {id}"),
        Kind::Player {
            key: PlayerKey {
                server: 500,
                player: id as u32,
            },
            class: 2,
            party,
        },
    )
}
fn setup() -> Meter {
    let mut meter = Meter::default();
    meter.spawn(player(1, true));
    meter.spawn(player(2, false));
    meter.spawn(Entity::new(
        10,
        "Boss",
        Kind::Npc {
            zone: 100,
            template: 1,
            boss: true,
        },
    ));
    meter.spawn(Entity::new(
        11,
        "Add",
        Kind::Npc {
            zone: 100,
            template: 2,
            boss: false,
        },
    ));
    meter.me = Some(1);
    meter
}
fn hit(source: u64, target: u64, amount: i64, time: i64) -> SkillHit {
    SkillHit {
        source,
        owner: 0,
        target,
        amount,
        time,
        skill: 10100,
        flags: 0,
        critical: false,
    }
}
#[test]
fn direct_dot_healing_and_mana_statistics_remain_separate() {
    let mut meter = setup();
    meter.skill_hit(hit(1, 10, 100, 10_000_000)).unwrap();
    let mut crit = hit(1, 10, 200, 20_000_000);
    crit.critical = true;
    meter.skill_hit(crit).unwrap();
    meter
        .periodic(1, 10, 500, -50, DamageKind::Damage, true, 30_000_000)
        .unwrap();
    let mut heal = hit(1, 1, 40, 40_000_000);
    heal.flags = 2;
    meter.skill_hit(heal).unwrap();
    let mut mana = hit(1, 1, -10, 50_000_000);
    mana.flags = 3;
    meter.skill_hit(mana).unwrap();
    let summary = meter.summary(Selection::All);
    let player = &summary.players[0];
    assert_eq!(summary.total_damage, 350);
    assert_eq!(player.damage.hits, 3);
    assert_eq!(player.damage.direct_hits, 2);
    assert_eq!(player.damage.source_crit_rate(), 50.0);
    assert_eq!(player.damage.critical_amount, 250);
    assert_eq!(player.healing.amount, 40);
    assert_eq!(player.mana.amount, -10);
    assert_eq!(player.damage.per_second(summary.interval()), 175.0);
}
#[test]
fn owner_damage_and_projectiles_are_attributed_to_player() {
    let mut meter = setup();
    let mut pet = Entity::new(
        20,
        "Pet",
        Kind::Npc {
            zone: 99,
            template: 42,
            boss: false,
        },
    );
    pet.owner = Some(1);
    meter.spawn(pet);
    let mut projectile = Entity::new(21, "Bolt", Kind::Projectile { boom: true });
    projectile.owner = Some(20);
    meter.spawn(projectile);
    meter.skill_hit(hit(21, 10, 100, 10)).unwrap();
    let row = &meter.hits[0];
    assert_eq!(row.source, 1);
    assert_eq!(
        row.source_player(),
        Some(PlayerKey {
            server: 500,
            player: 1
        })
    );
    assert_eq!(row.pet(), Some((99, 42)));
    assert_eq!(row.direction, geometry::PET);
    meter.entities.get_mut(20).unwrap().owner = Some(21);
    assert_eq!(
        meter.skill_hit(hit(21, 10, 20, 20)),
        Err(Rejected::UnknownEntity)
    );
}
#[test]
fn party_boss_self_and_zero_filters_follow_damage_tracker() {
    let mut meter = setup();
    meter.options = Options {
        party_only: true,
        bosses_only: true,
        ..Options::default()
    };
    assert_eq!(meter.skill_hit(hit(2, 10, 10, 10)), Err(Rejected::NotParty));
    assert_eq!(meter.skill_hit(hit(1, 11, 10, 10)), Err(Rejected::NotBoss));
    assert_eq!(
        meter.skill_hit(hit(1, 1, 10, 10)),
        Err(Rejected::SelfDamage)
    );
    assert_eq!(meter.skill_hit(hit(1, 10, 0, 10)), Err(Rejected::Zero));
    meter.skill_hit(hit(10, 1, 10, 10)).unwrap();
    assert_eq!(
        meter.summary(Selection::All).players[0]
            .damage_received
            .amount,
        10
    );
}
#[test]
fn training_zone_exception_and_pvp_survive_only_boss_filter() {
    let mut meter = setup();
    meter.options.party_only = true;
    meter.spawn(Entity::new(
        12,
        "Dummy",
        Kind::Npc {
            zone: 950,
            template: 10,
            boss: false,
        },
    ));
    meter.skill_hit(hit(2, 12, 100, 10)).unwrap();
    meter.options.party_only = false;
    meter.options.bosses_only = true;
    meter.skill_hit(hit(1, 2, 100, 20)).unwrap();
    assert_eq!(meter.hits.len(), 2);
}
#[test]
fn boss_reset_is_delayed_until_next_boss_damage() {
    let mut meter = setup();
    meter.skill_hit(hit(1, 10, 100, 10)).unwrap();
    meter.mark_reset(10);
    assert_eq!(meter.summary(Selection::Target(10)).total_damage, 100);
    let mut healing = hit(1, 1, 20, 20);
    healing.flags = 2;
    meter.skill_hit(healing).unwrap();
    assert_eq!(meter.hits.len(), 2);
    meter.skill_hit(hit(1, 10, 200, 30)).unwrap();
    assert_eq!(meter.summary(Selection::Target(10)).total_damage, 200);
    assert_eq!(meter.hits.len(), 2);
}
#[test]
fn timed_boss_selection_includes_other_targets_only_within_boss_window() {
    let mut meter = setup();
    for (target, time, amount) in [
        (11, 5, 2),
        (10, 10, 100),
        (11, 15, 20),
        (10, 20, 200),
        (11, 25, 3),
    ] {
        meter.skill_hit(hit(1, target, amount, time)).unwrap();
    }
    assert_eq!(meter.summary(Selection::Target(10)).total_damage, 300);
    assert_eq!(meter.summary(Selection::TimedTarget(10)).total_damage, 320);
    assert_eq!(meter.summary(Selection::All).total_damage, 325);
    let skills = aggregate::skills(
        &meter.hits,
        PlayerKey {
            server: 500,
            player: 1,
        },
        Selection::TimedTarget(10),
    );
    assert_eq!(skills.values().next().unwrap().amount, 320);
}
#[test]
fn raid_shield_archer_backcrit_and_gunner_stack_rules_are_applied() {
    let mut meter = setup();
    meter.buff(10, 950187, 1, 1, None, 1);
    assert_eq!(
        meter.skill_hit(hit(1, 10, 999999999, 2)),
        Err(Rejected::RaidShield)
    );
    meter.end_buff(10, 950187, 3);
    if let Kind::Player { class, .. } = &mut meter.entities.get_mut(1).unwrap().kind {
        *class = 6;
    }
    meter.buff(1, 601600, 1, 1, None, 4);
    meter.skill_hit(hit(1, 10, 10, 5)).unwrap();
    assert_eq!(meter.hits[0].direction, geometry::BACK);
    if let Kind::Player { class, .. } = &mut meter.entities.get_mut(1).unwrap().kind {
        *class = 10;
    }
    meter.buff(1, 10152050, 1, 3, None, 6);
    let mut gun = hit(1, 10, 10, 7);
    gun.skill = 51001;
    meter.skill_hit(gun).unwrap();
    assert_eq!(meter.hits[1].skill, 51004);
}
#[test]
fn death_and_aggro_ranges_are_clipped_to_report_window() {
    let mut meter = setup();
    meter.skill_hit(hit(1, 10, 1, 10)).unwrap();
    meter.npc_status(10, 1, 15);
    meter.life(1, false, 20);
    meter.life(1, true, 25);
    meter.npc_status(10, 2, 30);
    meter.skill_hit(hit(1, 10, 1, 40)).unwrap();
    let summary = meter.summary(Selection::Target(10));
    let row = &summary.players[0];
    assert_eq!(row.deaths, 1);
    assert_eq!(row.death_ticks, 5);
    assert_eq!(row.aggro_ticks, 15);
}
#[test]
fn manual_reset_keeps_open_spans_and_drops_ended_history_without_changing_start() {
    let mut meter = setup();
    meter.buff(1, 100, 1, 2, None, 10);
    meter.buff(1, 100, 1, 3, None, 20);
    meter.buff(1, 200, 1, 1, None, 10);
    meter.end_buff(1, 200, 30);
    meter.life(1, false, 15);
    meter.npc_status(10, 1, 16);
    meter.skill_hit(hit(2, 10, 100, 40)).unwrap();
    meter.hits.reserve(100_000);
    assert!(meter.hits.capacity() >= 100_000);
    meter.reset();
    assert!(meter.hits.capacity() <= 4096, "Reset retained the entire large hit buffer");
    meter.clear_ended();
    assert!(meter.hits.is_empty());
    assert_eq!(meter.buffs[&(1, 100)].last_start(), Some(20));
    assert_eq!(meter.buffs[&(1, 100)].last_stack(), Some(3));
    assert_eq!(meter.buffs[&(1, 100)].intervals().len(), 1);
    assert!(!meter.buffs.contains_key(&(1, 200)));
    assert_eq!(meter.deaths[&1].last_start(), Some(15));
    assert_eq!(meter.aggro[&(10, 1)].last_start(), Some(16));
    assert_eq!(meter.active_buff_source(1, 100), Some(1));
}
#[test]
fn resetting_one_target_shrinks_a_large_buffer_without_touching_other_hits() {
    let mut meter = setup();
    meter.skill_hit(hit(1, 10, 100, 1)).unwrap();
    meter.skill_hit(hit(2, 11, 17, 2)).unwrap();
    meter.skill_hit(hit(10, 1, 21, 3)).unwrap();
    meter.skill_hit(hit(1, 11, 23, 4)).unwrap();
    meter.hits.reserve(100_000);

    meter.reset_target(10);
    assert!(meter.hits.capacity() <= 4096);
    assert!(!meter.has_hits_on(10));
    assert!(meter.has_hits_on(11));
    assert_eq!(meter.hits.iter().map(|h| h.time).collect::<Vec<_>>(), [2, 4]);
    assert_eq!(meter.ui_summary(Selection::All).total_damage, 40);
}

#[test]
fn complete_fight_summary_respects_heals_before_and_after_the_damage_window() {
    let mut meter = setup();
    let heal = |time| SkillHit { flags: 2, ..hit(1, 1, 25, time) };
    meter.skill_hit(hit(1, 10, 10, 10)).unwrap();
    meter.skill_hit(heal(20)).unwrap();
    meter.skill_hit(hit(10, 1, 50, 25)).unwrap();
    meter.skill_hit(hit(1, 10, 40, 30)).unwrap();
    assert_eq!(meter.ui_summary(Selection::All), meter.summary(Selection::All));
    meter.skill_hit(heal(40)).unwrap();
    assert_eq!(meter.ui_summary(Selection::All).players[0].healing.amount, 25);
    meter.skill_hit(heal(5)).unwrap();
    assert_eq!(meter.ui_summary(Selection::All).players[0].healing.amount, 25);
    assert_eq!(meter.ui_summary(Selection::Target(10)).players[0].damage_received.amount, 50);
}

#[test]
fn slaying_is_strictly_below_half_health_and_ends_on_death_or_spawn_boundary() {
    let mut meter = setup();
    meter.slaying(1, 50, 100, 1);
    assert!(meter.active_buff_source(1, 8888889).is_none());
    meter.slaying(1, 49, 100, 2);
    assert!(meter.active_buff_source(1, 8888889).is_some());
    meter.slaying(1, 48, 100, 3);
    assert_eq!(meter.buffs[&(1, 8888889)].last_start(), Some(2));
    meter.life(1, false, 4);
    assert!(meter.active_buff_source(1, 8888889).is_none());
    meter.slaying(1, 1, 100, 5);
    assert!(meter.active_buff_source(1, 8888889).is_none());
    meter.life(1, true, 6);
    meter.slaying(1, 1, 100, 7);
    meter.end_all(8);
    assert_eq!(meter.buffs[&(1, 8888889)].last_end(), Some(8));
}
#[test]
fn occupier_reset_marks_deletion_but_status_packets_own_aggro_switches() {
    let mut meter = setup();
    meter.occupier(10, 1, false, 10);
    assert!(meter.aggro.is_empty());
    meter.npc_status(10, 1, 20);
    meter.occupier(10, 0, true, 30);
    assert!(!meter.aggro[&(10, 1)].ended());
    meter.npc_status(10, 999, 40);
    assert_eq!(meter.aggro[&(10, 1)].last_end(), Some(40));
}
#[test]
fn missing_direct_actor_on_boss_uses_reserved_unknown_player_and_respects_party_filter() {
    let mut meter = setup();
    meter.skill_hit(hit(999, 10, 100, 10)).unwrap();
    assert_eq!(meter.hits[0].source, u64::MAX);
    assert_eq!(
        meter.hits[0].source_player(),
        Some(PlayerKey {
            server: 500,
            player: u32::MAX
        })
    );
    assert_eq!(
        meter.summary(Selection::All).players[0].name,
        "Unknown damage"
    );
    meter.options.party_only = true;
    assert_eq!(
        meter.skill_hit(hit(998, 10, 100, 20)),
        Err(Rejected::NotParty)
    );
    meter.options.party_only = false;
    assert_eq!(
        meter.skill_hit(hit(997, 11, 100, 30)),
        Err(Rejected::UnknownEntity)
    );
}
#[test]
fn endurance_uptime_counts_every_version_of_the_debuff_of_each_class() {
    use toolbox_meter::presentation::{metric_text, Metric};
    let cases: [(u8, &[u32]); 5] = [
        (1, &[101200, 101210, 101220, 100020502]),
        (2, &[200300, 200301, 200302, 3012020]),
        (7, &[28090, 3012021]),
        (8, &[27160]),
        (11, &[10153140, 10153142, 100020302]),
    ];
    let fight = |class: u8, buffs: &[(u32, i64, i64)], selection| {
        let mut meter = setup();
        if let Kind::Player { class: own, .. } = &mut meter.entities.get_mut(1).unwrap().kind {
            *own = class;
        }
        for (id, from, to) in buffs {
            meter.buff(10, *id, 1, 1, None, *from);
            meter.end_buff(10, *id, *to);
        }
        meter.skill_hit(hit(1, 10, 1, 100)).unwrap();
        meter.skill_hit(hit(1, 10, 1, 200)).unwrap();
        let summary = meter.summary(selection);
        let row = &summary.players[0];
        (row.endurance_ticks, metric_text(Metric::EnduDebuffUptime, row, &summary, false))
    };
    let boss = Selection::Target(10);
    for (class, ids) in cases {
        for id in ids {
            // It starts before the fight, and only the part inside counts.
            assert_eq!(fight(class, &[(*id, 50, 140)], boss), (40, "40%".into()), "{class} {id}");
        }
        // Two versions at once are not counted twice.
        let (first, last) = (ids[0], ids[ids.len() - 1]);
        let expected = if first == last { 20 } else { 50 };
        let buffs: &[_] = if first == last { &[(first, 110, 130)] } else { &[(first, 110, 140), (last, 130, 160)] };
        assert_eq!(fight(class, buffs, boss).0, expected, "{class}");
        assert_eq!(fight(class, &[], boss), (0, "0%".into()), "{class}");
        // Someone else's debuff is not theirs.
        for (other, others) in cases {
            if other != class {
                assert_eq!(fight(class, &[(others[0], 100, 200)], boss).0, 0, "{class} {other}");
            }
        }
    }
    // Classes without such a skill show nothing.
    assert_eq!(fight(4, &[(200300, 100, 200)], boss), (0, String::new()));
}
