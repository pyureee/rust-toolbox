//! `GunnerLayout`.
use super::{pieces::*, valkyrie::parts2::*};
use crate::{draw::Outline, parts::skill, theme};
use gpui::*;
use toolbox_tcc::{class::{gunner::Gunner, Layout}, Class, Tcc};

pub fn draw(class: &Gunner, t: &Tcc, _window: &mut Window) -> AnyElement {
    let (will, full) = (&t.class.stamina, t.class.stamina.maxed());
    let ring = Ring { start: 42., color: theme::WILLPOWER_LIGHT, glow: (theme::WILLPOWER, 10.), around: Some((theme::WILLPOWER, 35.)), opacity: if full { 1. } else { 0.7 } };
    Board::around_cell([50., 30., 50., 90.])
        .put_if(full, 0., 0., 101., 99., || backlight(theme::WILLPOWER, 35.).into_any_element())
        .put(0., 0., 101., 99., backdrop("char_window_bg.png", 101.))
        .put(0., 0., 83., 83., ring.at(will.factor() as f32))
        .put(0., 0., 37., 37., class_picture("ClassGunner", 37., 0.3))
        .plate(45., 45., 51., Under::Drop, 0.7).plate(-45., 45., 51., Under::Drop, 0.7).plate(0., 88., 51., Under::Drop, 0.7)
        .put(45., 45., 65., 65., skill::fixed("bombardment", &class.bombardment, Outline::Rhomb, 65., t))
        .put(-45., 45., 65., 65., skill::fixed("balder", &class.balder, Outline::Rhomb, 65., t))
        .put(0., 88., 65., 65., skill::with_effect("modular", &class.modular_system, Outline::Rhomb, 65., t))
        .put(0., 0.5, 45., 20., small_number(will.value))
        .done()
}
/// `default`, `full`.
pub fn scene(t: &mut Tcc, name: &str) {
    super::log_in(t, Class::Gunner, &[(130200, "icon_skills.cannonshot_tex"), (20600, "icon_skills.carpetbombing_tex"), (410100, "icon_skills.gatlingshot_tex")], &[]);
    let now = t.now;
    t.class.stamina.set_max(1000);
    t.class.stamina.value = if name == "full" { 1000 } else { 620 };
    let Layout::Gunner(class) = &mut t.class.layout else { return };
    if name == "full" { return; }
    class.balder.start(30_000, now - 9000);
    class.modular_system.effect.start(20_000, now - 5000);
    class.modular_system.cooldown.start(120_000, now - 5000);
}
