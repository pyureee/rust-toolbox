//! `BrawlerLayout`.
use super::{pieces::*, valkyrie::parts2::*};
use crate::{draw::Outline, parts::skill, theme, ui::*};
use gpui::*;
use toolbox_tcc::{class::{brawler::Brawler, Layout}, Class, Tcc};

pub fn draw(class: &Brawler, t: &Tcc, _window: &mut Window) -> AnyElement {
    let (rage, fury) = (&t.class.stamina, class.growing_fury);
    let lit = rage.maxed() || fury;
    let ring = Ring { start: 42., color: if fury { theme::RAGE } else { theme::RAGE_LIGHT }, glow: (theme::RAGE, 10.), around: lit.then_some((theme::RAGE, 35.)), opacity: if lit { 1. } else { 0.8 } };
    // The cell is as big as the rhomb without its margin: no skill with an effect ring is in it.
    let (width, high) = (73., 70.8);
    let mut board = Board::new(50. + width + 55., 20. + high + 75., 50. + width / 2., 20. + high / 2.)
        .put_if(lit, 0., 0., 101., 99., || backlight(ORANGE, 15.).into_any_element())
        .put(0., 0., 101., 99., backdrop("char_window_bg.png", 101.))
        .put(0., 0., 83., 83., ring.at(rage.factor() as f32))
        .put(0., 0., 101., 99., backdrop("char_window_fg.png", 101.))
        .put(0., 0., 37., 37., class_picture("ClassBrawler", 36., 0.3))
        .plate(-45., 45., 51., Under::Drop, 0.7).put(-45., 45., 65., 65., skill::fixed("blows", &class.rhythmic_blows, Outline::Rhomb, 65., t))
        .plate(45., 45., 51., Under::Drop, 0.7).put(45., 45., 65., 65., skill::fixed("infuriate", &class.infuriate, Outline::Rhomb, 65., t))
        .put(0., 0., 45., 24., outlined(rage.value.to_string(), if fury { 2.5 } else { 0. }, 0.5).text_size(u(19.)).line_height(u(24.)));
    if class.counter_proc {
        board = board.plate(0., 78., 38., Under::Drop, 0.7).put(0., 77.8, 45.5, 45.5, skill::fixed("counter", &class.counter, Outline::Rhomb, 45.5, t));
    }
    board.done()
}
/// `default`, `fury`.
pub fn scene(t: &mut Tcc, name: &str) {
    super::log_in(t, Class::Brawler, &[(21200, "icon_skills.counterattack_tex"), (260100, "icon_skills.chainuppercut_tex"), (140100, "icon_skills.fightingwill_tex")], &[]);
    let now = t.now;
    t.class.stamina.set_max(1200);
    t.class.stamina.value = if name == "fury" { 1200 } else { 480 };
    let Layout::Brawler(class) = &mut t.class.layout else { return };
    class.growing_fury = name == "fury";
    class.rhythmic_blows.start(20_000, now - 6000);
    if name == "fury" { return; }
    class.counter.start(5000, now - 1000);
    class.counter_proc = true;
}
