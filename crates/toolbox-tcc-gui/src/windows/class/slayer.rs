//! `SlayerLayout`.
use super::pieces::*;
use crate::{draw::Outline, parts::skill};
use gpui::*;
use toolbox_tcc::{class::{slayer::Slayer, Layout}, Class, Tcc};

pub fn draw(class: &Slayer, t: &Tcc, _window: &mut Window) -> AnyElement {
    Board::around_cell([20., 20., 50., 50.])
        .plate(0., 0., 57., Under::Drop, 0.7).put(0., 0., 65., 65., skill::fixed("overhand", &class.overhand_strike, Outline::Rhomb, 65., t))
        .plate(45., 45., 57., Under::Drop, 0.7).put(45., 45., 65., 65., skill::with_effect("cold-blood", &class.in_cold_blood, Outline::Rhomb, 65., t))
        .done()
}
/// `default`, `ready`.
pub fn scene(t: &mut Tcc, name: &str) {
    super::log_in(t, Class::Slayer, &[(200200, "icon_skills.deadlywill_tex"), (80900, "icon_skills.downblowattack_tex")], &[]);
    let now = t.now;
    let Layout::Slayer(class) = &mut t.class.layout else { return };
    if name == "ready" { return; }
    class.overhand_strike.start(14_000, now - 5000);
    class.in_cold_blood.effect.start(30_000, now - 10_000);
    class.in_cold_blood.cooldown.start(120_000, now - 10_000);
}
