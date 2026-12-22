//! `MysticLayout`: the auras on both sides of the rhomb, Elementalize below.
use super::pieces::*;
use crate::{draw::{paint_line, shape, Outline}, parts::skill, theme, ui::*};
use gpui::{prelude::*, *};
use toolbox_tcc::{class::{mystic::{Mystic, ELEMENTALIZE_ICON}, Layout}, Class, Tcc};

/// A side of the rhomb that is lit while its effect is on (`StanceArc`): where its arc starts, and which way is out.
#[derive(Clone, Copy)]
struct Side { start: f32, out: (f32, f32) }
const RIGHT: Side = Side { start: 56., out: (1., 0.) };
const BELOW: Side = Side { start: 146., out: (0., 1.) };
const LEFT: Side = Side { start: 236., out: (-1., 0.) };
impl Side {
    /// The green arc; its glow lies 5 further out.
    fn lit(self, thickness: f32) -> Canvas<()> {
        shape(move |bounds, window| {
            let unit = unit(window);
            let points = along_rhomb(bounds, thickness * unit / 2., self.start, self.start + 67.);
            let glow: Vec<_> = points.iter().map(|at| *at + point(px(self.out.0 * 5. * unit), px(self.out.1 * 5. * unit))).collect();
            for (wider, alpha) in GLOW { paint_line(window, &glow, (thickness + 10. * wider) * unit, false, theme::GREEN.a(alpha)); }
            paint_line(window, &points, thickness * unit, false, theme::GREEN);
        }).size_full()
    }
    fn warning(self, thickness: f32) -> Canvas<()> { rhomb_arc(self.start, self.start + 67., thickness, theme::WHITE, Some((theme::WHITE, 15.))).size_full() }
}
pub fn draw(class: &Mystic, t: &Tcc, _window: &mut Window) -> AnyElement {
    let fight = t.game.combat() || t.game.encounter;
    // The thick arcs behind the rhomb are moved in a little, and their warnings are fainter at the sides.
    let sides = [("elementalize", BELOW, class.elementalize, 2., 1.), ("support", RIGHT, class.support_aura(), 3., 0.5), ("offense", LEFT, class.offense_aura(), 3., 0.5)];
    let mut board = Board::around_cell([60.; 4]);
    for (_, side, on, inwards, _) in sides {
        board = board.put_if(on, -side.out.0 * inwards, -side.out.1 * inwards, 91., 91., || side.lit(10.).into_any_element());
    }
    for (id, side, on, _, opacity) in sides {
        let arc = div().size_full().opacity(opacity).child(side.warning(10.));
        board = board.put(-side.out.0 * 2., -side.out.1 * 2., 91., 91., blinking((id, 0usize), fight && !on, Blink::WARN, arc));
    }
    board = board.put(0., 0., 101., 99., shape(|bounds, window| { let reach = 10. * unit(window); paint_soft_rhomb(window, bounds, reach, theme::BLACK); }).size_full())
        .put(0., 0., 101., 99., backdrop("char_window_bg_triple.png", 101.));
    for (on, picture, x, y) in [(class.merciless.on, class.merciless.skill.icon.as_str(), -25., 0.), (class.tenacious.on, &class.tenacious.skill.icon, 25., 0.),
        (class.swift.on, &class.swift.skill.icon, -25., 0.), (class.unyielding.on, &class.unyielding.skill.icon, 25., 0.), (class.elementalize, ELEMENTALIZE_ICON, 0., 26.)] {
        board = board.put_if(on, x, y, 35., 35., || skill::icon_in(picture, Outline::Rhomb, 35.).into_any_element());
    }
    board = board.put(0., 0., 101., 99., backdrop("char_window_fg.png", 101.).opacity(0.7));
    for (_, side, on, ..) in sides { board = board.put_if(on, 0., 0., 91., 91., || side.lit(1.).into_any_element()); }
    for (id, side, on, ..) in sides { board = board.put(0., 0., 91., 91., blinking((id, 1usize), fight && !on, Blink::WARN, side.warning(1.))); }
    board.put(0., -1.5, 29., 29., icon("ClassMystic", theme::WHITE).size(u(29.)).opacity(0.3))
        .plate(-47., -48., 51., Under::Wide, 1.).put(-47., -48., 65., 65., skill::with_effect("vow", &class.vow, Outline::Rhomb, 65., t))
        .plate(47., -48., 51., Under::Wide, 1.).put(47., -48., 65., 65., skill::fixed("contagion", &class.contagion, Outline::Rhomb, 65., t))
        .plate(47., 48., 51., Under::Wide, 1.).put(47., 48., 65., 65., skill::with_effect("wrath", &class.wrath, Outline::Rhomb, 65., t))
        .plate(-47., 48., 51., Under::Wide, 1.).put(-47., 48., 65., 65., skill::with_effect("vengeance", &class.vengeance, Outline::Rhomb, 65., t))
        .done()
}
/// `default`, `one` (one aura, no Elementalize), `warning`.
pub fn scene(t: &mut Tcc, name: &str) {
    super::log_in(t, Class::Mystic, &[(130500, "icon_skills.criticalupaura_tex"), (140500, "icon_skills.speedupaura_tex"), (160500, "icon_skills.blessingaura_tex"),
        (150600, "icon_skills.guardianaura_tex"), (120100, "icon_skills.selfpreresurrection_tex"), (410100, "icon_skills.auraburn_tex"),
        (331700, "icon_skills.pet_mushroom_tex"), (341600, "icon_skills.energiesofwillpower_tex")], &[]);
    let now = t.now;
    t.game.me.is_in_combat = name != "one";
    let Layout::Mystic(class) = &mut t.class.layout else { return };
    if name == "warning" { return; }
    class.merciless.on = true;
    if name == "one" { return; }
    (class.unyielding.on, class.elementalize) = (true, true);
    class.vow.effect.start(60_000, now - 8000);
    class.vow.cooldown.start(30_000, now - 8000);
    class.wrath.effect.start(30_000, now - 12_000);
    class.contagion.start(90_000, now - 20_000);
}
