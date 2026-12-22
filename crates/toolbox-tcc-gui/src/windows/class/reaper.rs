//! `ReaperLayout`.
use super::pieces::*;
use crate::{draw::Outline, parts::skill};
use gpui::*;
use toolbox_tcc::{class::{reaper::Reaper, Layout}, Class, Tcc};

pub fn draw(class: &Reaper, t: &Tcc, _window: &mut Window) -> AnyElement {
    let part = |id: &'static str, mine, size| skill::with_effect(id, mine, Outline::Rhomb, size, t);
    // Two cells, one below the other; the lower one is moved down by 5.
    Board::new(CELL + 20., 2. * CELL + 40., 10. + CELL / 2., 10. + CELL / 2.)
        .plate(0., 0., 51., Under::Drop, 0.7).put(0., 0., 65., 65., part("reaping", &class.shadow_reaping, 65.))
        .plate(-32., 40., 39., Under::Drop, 1.).plate(32., 40., 39., Under::Drop, 1.)
        .put(31.9, 39.6, 45.5, 45.5, part("spiral", &class.death_spiral, 45.5)).put(-32.6, 39.6, 45.5, 45.5, part("shear", &class.double_shear, 45.5))
        .plate(0., CELL + 5., 51., Under::Drop, 0.7).put(0., CELL + 5., 65., 65., part("escape", &class.shrouded_escape, 65.))
        .done()
}
/// `default`, `ready`.
pub fn scene(t: &mut Tcc, name: &str) {
    super::log_in(t, Class::Reaper, &[(160100, "icon_skills.shadowchange_tex"), (180100, "icon_skills.shadowcurtain_tex"), (60100, "icon_skills.chainbrandish_tex"), (30100, "icon_skills.instantleap_tex")], &[]);
    let now = t.now;
    let Layout::Reaper(class) = &mut t.class.layout else { return };
    if name == "ready" { return; }
    class.shadow_reaping.effect.start(20_000, now - 6000);
    class.shadow_reaping.cooldown.start(120_000, now - 6000);
    class.death_spiral.effect.start(6000, now - 2000);
    class.shrouded_escape.cooldown.start(30_000, now - 9000);
}
