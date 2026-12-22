//! `NinjaLayout`.
use super::{pieces::*, valkyrie::parts2::*};
use crate::{draw::Outline, parts::skill, theme};
use gpui::*;
use toolbox_tcc::{class::{ninja::Ninja, Layout}, Class, Tcc};

pub fn draw(class: &Ninja, t: &Tcc, _window: &mut Window) -> AnyElement {
    let (chi, full) = (&t.class.stamina, t.class.stamina.maxed());
    let ring = Ring { start: 40., color: theme::ARCANE_LIGHT, glow: (theme::ARCANE, 10.), around: Some((theme::ARCANE, 15.)), opacity: if full { 1. } else { 0.7 } };
    Board::around_cell([50., 10., 50., 90.])
        .put_if(full, 0., 0., 103., 101., || backlight(theme::ARCANE, 35.).into_any_element())
        .put(0., 0., 103., 101., backdrop("char_window_bg.png", 103.))
        .put(0., 0., 83., 83., ring.at(chi.factor() as f32))
        .put(0., 0., 37., 37., class_picture("ClassNinja", 37., 0.3))
        .plate(45., 45., 51., Under::Drop, 0.7).plate(-45., 45., 51., Under::Drop, 0.7)
        .put(45., 45., 65., 65., skill::fixed("avalanche", &class.fire_avalanche, Outline::Rhomb, 65., t))
        .put(-45., 45., 65., 65., skill::fixed("heart", &class.burning_heart, Outline::Rhomb, 65., t))
        .plate(0., 90., 51., Under::Drop, 0.7).put(0., 90., 65., 65., skill::with_effect("harmony", &class.inner_harmony, Outline::Rhomb, 65., t))
        .put(0., 0.5, 45., 20., small_number(chi.value))
        .done()
}
/// `default`, `full`.
pub fn scene(t: &mut Tcc, name: &str) {
    super::log_in(t, Class::Ninja, &[(150700, "icon_skills.c12_flamebomb"), (80200, "icon_skills.burningbreath_tex"), (230100, "icon_skills.moonshadow_tex")], &[]);
    let now = t.now;
    t.class.stamina.set_max(100);
    t.class.stamina.value = if name == "full" { 100 } else { 45 };
    let Layout::Ninja(class) = &mut t.class.layout else { return };
    if name == "full" { return; }
    class.fire_avalanche.start(12_000, now - 5000);
    class.inner_harmony.effect.start(15_000, now - 4000);
    class.inner_harmony.cooldown.start(60_000, now - 4000);
}
