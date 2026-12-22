//! `SorcererLayout`, and the elements around its rhomb, which the character window shows as well.
use super::pieces::*;
use crate::{draw::{paint_polygon, shape, Outline}, parts::skill, theme::{self, gradient, Color}, ui::*};
use gpui::{prelude::*, *};
use toolbox_tcc::{class::{sorcerer::Sorcerer, Layout}, Class, FusionElements, Tcc};

pub fn draw(class: &Sorcerer, t: &Tcc, _window: &mut Window) -> AnyElement {
    // The rhomb with the elements above, Mana Boost below it.
    let (width, high) = (101., 98.8);
    let below = high / 2. + CELL / 2.;
    Board::new(width + 40., high + CELL + 40., 20. + width / 2., 20. + high / 2.)
        .put(0., 0., 101., 99., backdrop("char_window_bg_sorc.png", 101.))
        .put(0., 0., 30., 30., class_picture("ClassSorcerer", 30., 0.5))
        .put(0., 0., 101., high, elements(class.elements, class.boosts, &ElementSizes::CLASS))
        .put(0., 0., 65., 65., skill::fixed("fusion", &class.fusion, Outline::Rhomb, 65., t))
        .plate(0., below, 51., Under::Drop, 0.7).put(0., below, 65., 65., skill::with_effect("mana-boost", &class.mana_boost, Outline::Rhomb, 65., t))
        .done()
}
/// The sizes the two windows give to `SorcererElementsControl`: the ring, and of each boost mark its width and the place of its middle.
pub struct ElementSizes { ring: f32, height: f32, side_mark: f32, top_mark: f32, flame: (f32, f32), frost: (f32, f32), arcane: f32 }
impl ElementSizes {
    pub const CLASS: Self = Self { ring: 87., height: 98.8, side_mark: 28., top_mark: 39., flame: (-24.5, 3.5), frost: (24.5, 3.5), arcane: 28.5 };
    pub const CHARACTER: Self = Self { ring: 86., height: 100., side_mark: 28., top_mark: 38., flame: (-24., 3.5), frost: (24., 3.5), arcane: 29. };
}
/// Which elements are ready, and which one a boost waits for (`SorcererElementsControl`).
pub fn elements(on: FusionElements, boosts: FusionElements, sizes: &ElementSizes) -> Div {
    let ring = sizes.ring;
    let place = |x: f32, y: f32, side: f32| div().absolute().left(relative(0.5)).top(relative(0.5)).ml(u(x - side / 2.)).mt(u(y - side / 2.)).size(u(side));
    // Each arc is lightest at its corner.
    let arc = |shown: bool, start, end, color: Background, glow: Color| shown.then(|| place(0., 0., ring).child(rhomb_arc(start, end, 8., color, Some((glow, 15.))).size_full()));
    let mark = |id: &'static str, shown: bool, x, y, turn, width: f32, corner| place(x, y, 60.).child(blinking(id, shown, Blink::BOOST, boost_mark(turn, width, corner).size_full()));
    div().relative().size_full()
        .children(arc(on.flame, 219., 302., gradient(90., theme::FIRE_LIGHT, theme::FIRE), theme::FIRE))
        .children(arc(on.frost, 58., 141., gradient(90., theme::ICE, theme::ICE_LIGHT), theme::ICE))
        .children(arc(on.arcane, 308., 412., gradient(180., theme::ARCANE_LIGHT, theme::ARCANE), theme::ARCANE))
        .child(mark("flame-boost", boosts.flame, sizes.flame.0, sizes.flame.1, Turn::Left, sizes.side_mark, false))
        .child(mark("frost-boost", boosts.frost, sizes.frost.0, sizes.frost.1, Turn::Right, sizes.side_mark, false))
        .child(mark("arcane-boost", boosts.arcane, 0., sizes.arcane - sizes.height / 2., Turn::Up, sizes.top_mark, true))
}
/// Where the corner of a boost mark points to.
#[derive(Clone, Copy, PartialEq)]
enum Turn { Left, Right, Up }
/// A white corner that blinks in front of the element to use. Its arms are of the same length only at the top.
fn boost_mark(turn: Turn, width: f32, even: bool) -> Canvas<()> {
    shape(move |bounds, window| {
        let unit = unit(window);
        let long = if even { 1.05 } else { 0.75 };
        let (w, h) = (long, 1.05);
        let scale = (width - 2.) / long * unit;
        let angle = if turn == Turn::Up { 45f32 } else { -45. }.to_radians();
        let points = [(0., 0.), (w, 0.), (w, 0.28), (0.3, 0.28), (0.3, h), (0., h)].map(|(x, y): (f32, f32)| {
            let (x, y) = ((x - w / 2.) * scale, (y - h / 2.) * scale);
            let (x, y) = (x * angle.cos() - y * angle.sin(), x * angle.sin() + y * angle.cos());
            bounds.center() + point(px(if turn == Turn::Right { -x } else { x }), px(y))
        });
        paint_polygon(window, &points, theme::WHITE.a(0.13));
        paint_glowing(window, &points, 2. * unit, true, theme::WHITE, Some((theme::WHITE, 15. * unit)));
    })
}
/// `default`, `boost`, `ready`.
pub fn scene(t: &mut Tcc, name: &str) {
    super::log_in(t, Class::Sorcerer, &[(340200, "icon_skills.manaburst_tex"), (360100, "icon_skills.fusion_tex"), (360200, "icon_skills.elementfusion_tex")], &[]);
    let now = t.now;
    let Layout::Sorcerer(class) = &mut t.class.layout else { return };
    class.set_elements(FusionElements { flame: true, frost: true, arcane: name != "ready" });
    if name == "boost" { class.boosts = FusionElements { flame: true, frost: true, arcane: true }; class.set_elements(FusionElements::default()); }
    if name == "ready" { return; }
    class.fusion.start(12_000, now - 5000);
    class.mana_boost.effect.start(20_000, now - 6000);
    class.mana_boost.cooldown.start(90_000, now - 6000);
}
