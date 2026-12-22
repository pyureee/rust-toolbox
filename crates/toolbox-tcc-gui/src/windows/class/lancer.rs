//! `LancerLayout`.
use super::pieces::*;
use crate::{anim::Ease, draw::{shape, Outline}, parts::skill, theme, ui::*};
use gpui::{prelude::*, *};
use toolbox_tcc::{class::{lancer::Lancer, Layout}, Class, Tcc};

pub fn draw(class: &Lancer, t: &Tcc, _window: &mut Window) -> AnyElement {
    let line = &class.line_held;
    // Both rings are open at the bottom: 42 degrees on each side.
    let ring = |thickness, color, id: &'static str, full: f32, ms| gliding(id, full, ms, Ease::Linear, move |full| rhomb_arc(222., 222. + full, thickness, color, None).size_full().into_any_element());
    Board::around_cell([45., 35., 45., 90.])
        .put(0., 2., 95., 95., shape(|bounds, window| { let reach = 10. * unit(window); paint_soft_rhomb(window, bounds, reach, theme::BLACK.a(0.6)); }).size_full())
        .put(0., 0., 103., 101., backdrop("char_window_bg.png", 103.))
        .put(0., 0., 103., 101., backdrop("char_window_fg.png", 103.))
        .put(0., 0., 37., 37., class_picture("ClassLancer", 37., 0.3))
        .put(0., 0., 77., 77., ring(4., theme::TANK_ROLE, "line-stacks", line.factor() as f32 * 280., 150))
        .put(0., 0., 45., 28., big_number(line.count))
        .put(0., 0., 91., 91., ring(4., theme::WHITE.a(0.87), "line-time", line.left(t.now) as f32 * 276., 60))
        .plate(43., 48., 51., Under::Wide, 0.7).plate(-43., 48., 51., Under::Wide, 0.7)
        .put(43., 48., 65., 65., skill::with_effect("shout", &class.guardian_shout, Outline::Rhomb, 65., t))
        .put(-43., 48., 65., 65., skill::with_effect("rush", &class.adrenaline_rush, Outline::Rhomb, 65., t))
        .plate(0., 88., 51., Under::Wide, 0.7)
        .put(0., 88., 65., 65., skill::fixed("infuriate", &class.infuriate, Outline::Rhomb, 65., t))
        .done()
}
/// `default`, `ready`.
pub fn scene(t: &mut Tcc, name: &str) {
    super::log_in(t, Class::Lancer, &[(70300, "icon_skills.defiantwill_tex"), (170200, "icon_skills.fightingwill_tex"), (120100, "icon_skills.monstertaunt_tex")], &[]);
    let now = t.now;
    let Layout::Lancer(class) = &mut t.class.layout else { return };
    if name == "ready" { return; }
    class.line_held.run(3, 10_000, now - 3000);
    class.guardian_shout.effect.start(20_000, now - 6000);
    class.guardian_shout.cooldown.start(40_000, now - 6000);
    class.infuriate.start(20_000, now - 9000);
}
