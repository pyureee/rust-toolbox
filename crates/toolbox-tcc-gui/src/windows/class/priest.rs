//! `PriestLayout`.
use super::pieces::*;
use crate::{draw::Outline, parts::skill};
use gpui::*;
use toolbox_tcc::{class::{priest::Priest, Layout}, Class, Tcc};

pub fn draw(class: &Priest, t: &Tcc, _window: &mut Window) -> AnyElement {
    let part = |board: Board, id: &'static str, mine, x, y| board.put(x, y, 65., 65., skill::with_effect(id, mine, Outline::Rhomb, 65., t));
    let plate = |board: Board, x, y| board.plate(x, y, 57., Under::Drop, 0.7);
    let board = part(plate(Board::around_cell([50., 20., 140., 50.]), 0., 0.), "edict", &class.edict, 0., 0.);
    let board = part(plate(plate(board, 45., 45.), -45., 45.), "nemesis", &class.triple_nemesis, 45., 45.);
    let board = part(board, "stars", &class.energy_stars, -45., 45.);
    let board = part(plate(board, 90., 0.), "divine", &class.divine_charge, 90., 0.);
    part(plate(board, 135., 45.), "grace", &class.grace, 135., 45.).done()
}
/// `default`, `ready`.
pub fn scene(t: &mut Tcc, name: &str) {
    super::log_in(t, Class::Priest, &[(350410, "icon_skills.moongrace_tex"), (390100, "icon_skills.resurrect_tex"), (430100, "icon_skills.judgmentaura_tex"),
        (280200, "icon_skills.divinelightning_tex"), (290100, "icon_skills.divineretribution_tex")], &[]);
    let now = t.now;
    let Layout::Priest(class) = &mut t.class.layout else { return };
    if name == "ready" { return; }
    class.edict.effect.start(20_000, now - 5000);
    class.edict.cooldown.start(120_000, now - 5000);
    class.triple_nemesis.effect.start(9000, now - 3000);
    class.energy_stars.effect.start(12_000, now - 1000);
    class.energy_stars.cooldown.start(18_000, now - 1000);
    class.grace.cooldown.start(300_000, now - 60_000);
}
