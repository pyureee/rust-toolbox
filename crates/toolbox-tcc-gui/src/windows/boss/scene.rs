//! Made-up enemies for pictures. A name can ask for several things: `rage`, `timer`, `field`, `small`, `many`, `towers`, `leaving`, `dragons`.
use crate::windows::buffs::scene::effect;
use std::sync::Arc;
use toolbox_tcc::{db::Monster, game::GuildLogo, npc::Npc, AggroCircle, Class, HarrowholdPhase, ShieldStatus, Species, Tcc};

pub fn fill(t: &mut Tcc, name: &str) {
    let now = t.now;
    t.game.nearby_players.insert(500, ("Lancelot".into(), Class::Lancer));
    let enemy = |entity: u64, zone: u32, template: u32, name: &str, species: Species, is_boss: bool, max_hp: i64, part: f64| {
        let monster = Monster { zone, template, name: name.into(), max_hp, is_boss, is_hidden: false, species };
        let mut npc = Npc::new(entity, zone, template, Some(&monster), is_boss, true, false);
        npc.hp = max_hp as f64 * part;
        npc.next_enrage = (npc.percentage() - npc.pattern.percentage * 0.6).max(0.);
        npc
    };
    if name.contains("dragons") {
        t.npc.phase = HarrowholdPhase::Phase1;
        for (at, (template, name)) in [(1102, "Umbradrax"), (1100, "Ignidrax"), (1101, "Terradrax"), (1103, "Aquadrax")].into_iter().enumerate() {
            let mut dragon = enemy(at as u64 + 1, 950, template, name, Species::Dragon, true, 1_000_000_000, 0.92 - 0.231 * at as f64);
            dragon.selected = at == 1;
            if at == 1 { dragon.effects = (2..6).map(|at| effect(at, now)).collect(); }
            if at == 2 { dragon.set_enraged(true, now - 15_000); }
            dragon.set_shield([ShieldStatus::On, ShieldStatus::Broken, ShieldStatus::Off, ShieldStatus::Failed][at], now - 6000);
            t.npc.list.push(dragon);
        }
        t.npc.selected_dragon = Some(2);
        return;
    }
    if name.contains("towers") {
        let shade = |x: usize, y: usize| [x as u8 * 4, y as u8 * 4, 90, 255];
        t.game.guild_logos.insert(1, Arc::new(GuildLogo { rgba: (0..64 * 64).flat_map(|at| shade(at % 64, at / 64)).collect() }));
        for (entity, name, part) in [(1, "Velika Guard", 0.45), (2, "Popori", 0.9)] {
            t.npc.guild_ids.insert(entity, entity as u32);
            t.npc.list.push(enemy(entity, 152, 5001, name, Species::Unknown, true, 210_000_000, part));
        }
        return;
    }
    let small = if name.contains("many") { 9 } else if name.contains("small") { 4 } else { 0 };
    for at in 0..small {
        let mut mob = enemy(100 + at, 9, at as u32 + 1, ["Ghilliedhu", "Vampir of the endless night and longer", "Naga"][at as usize % 3], Species::Demon, false, 1_234_567, 1. - at as f64 * 0.11);
        if at == 1 { mob.effects = (2..5).map(|at| effect(at, now)).collect(); }
        if at == 2 { mob.set_enraged(true, now); }
        t.npc.list.push(mob);
    }
    if small > 0 && !name.contains("boss") { return; }
    let (zone, template) = if name.contains("field") { (39, 501) } else if name.contains("timer") { (982, 3000) } else { (9, 1000) };
    let mut boss = enemy(1, zone, template, "Commander Kylos", Species::Giant, true, 9_876_543_210, 0.6357);
    (boss.target, boss.aggro) = (500, AggroCircle::Main);
    boss.effects = (0..6).map(|at| effect(at, now)).collect();
    if let Some(timer) = &mut boss.timer { timer.started = Some(now - 90_000); }
    if name.contains("rage") {
        boss.history = vec![(90., 82.), (71., boss.percentage())];
        boss.set_enraged(true, now - 13_000);
    }
    if name.contains("leaving") { boss.leaving = Some(now); }
    t.npc.list.push(boss);
}
