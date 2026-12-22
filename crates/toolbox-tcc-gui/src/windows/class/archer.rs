//! `ArcherLayout`.
use super::pieces::*;
use crate::{anim::Ease, draw::Outline, parts::skill, theme};
use gpui::{prelude::*, *};
use toolbox_tcc::{class::{archer::Archer, Layout}, Class, Tcc};

pub fn draw(class: &Archer, t: &Tcc, _window: &mut Window) -> AnyElement {
    let focus = &class.focus;
    // Both rings are open at the bottom: 42 degrees on each side.
    let ring = |color, id: &'static str, full: f32, ms| gliding(id, full, ms, Ease::Linear, move |full| rhomb_arc(222., 222. + full, 4., color, None).size_full().into_any_element());
    let mut board = Board::around_cell([50., 20., 50., 50.])
        .put(0., 0., 103., 101., backdrop("char_window_bg.png", 103.))
        .put(0., 0.5, 91., 91., ring(theme::LIGHT_GREEN, "focus-time", focus.left(t.now) as f32 * 276., 60))
        .put(0., 0., 77., 77., ring(theme::WHITE.a(0.8), "focus-stacks", focus.factor() as f32 * 280., 150))
        .put(0., 0., 103., 101., backdrop("char_window_fg.png", 103.))
        .put(0., 0., 37., 37., class_picture("ClassArcher", 37., 0.3))
        .plate(45., 45., 51., Under::Drop, 0.7).plate(-45., 45., 51., Under::Drop, 0.7)
        .put(-45., 44., 65., 65., skill::fixed("thunderbolt", &class.thunderbolt, Outline::Rhomb, 65., t))
        .put(45., 44.5, 65., 65., skill::with_effect("windsong", &class.windsong, Outline::Rhomb, 65., t))
        .put(0., 0., 45., 28., big_number(focus.count));
    if class.wind_walk_proc {
        board = board.plate(0., 76.6, 41.6, Under::Drop, 0.7).put(0., 76.5, 53.3, 53.3, skill::fixed("wind-walk", &class.wind_walk, Outline::Rhomb, 53.3, t));
    }
    board.done()
}
/// `default`, `focus`, `ready`.
pub fn scene(t: &mut Tcc, name: &str) {
    super::log_in(t, Class::Archer, &[(290100, "icon_skills.fatalshot_tex"), (350100, "icon_skills.breeze_tex"), (340100, "icon_skills.windwalk_tex")], &[]);
    let now = t.now;
    let Layout::Archer(class) = &mut t.class.layout else { return };
    if name == "ready" { return; }
    if name == "focus" { class.focus.run(10, 8000, now - 2500); } else { class.focus.count = 6; }
    class.thunderbolt.start(20_000, now - 7000);
    class.windsong.effect.start(18_000, now - 4000);
    class.wind_walk.start(6000, now - 1000);
    class.wind_walk_proc = true;
}
