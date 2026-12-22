//! `WarriorLayout`, with the edge as a rhomb, an arrow or a bar.
use super::pieces::*;
use crate::{draw::{paint_polygon, shape, Outline}, parts::skill, theme::{self, Color}, ui::*};
use gpui::{prelude::*, *};
use toolbox_tcc::{class::warrior::Warrior, Tcc, WarriorEdgeMode, WarriorStance};

pub fn draw(class: &Warrior, t: &Tcc, _window: &mut Window) -> AnyElement {
    let settings = &t.settings.class_window_settings;
    let (color, warning, mode) = (stance(class.stance), class.warning_stance(t), settings.warrior_edge_mode);
    let bar = settings.warrior_show_edge && mode == WarriorEdgeMode::Bar;
    let right = if bar { BAR_WIDTH + 60. } else { 60. };
    let arc = |thickness, color: Color, blur| rhomb_arc(146., 213., thickness, color, Some((color, blur))).size_full();
    // Where the attack speed effects go depends on the room the edge leaves.
    let (x, y) = if mode == WarriorEdgeMode::Rhomb { (35., 51.) } else { (-65., 20.) };
    let mut board = Board::around_cell([60., 30., right, 180.])
        .put(0., -2., 91., 91., arc(10., color, 15.))
        .put(0., -2., 91., 91., blinking("stance-warning", warning, Blink::WARN, arc(10., theme::WHITE, 25.)))
        .put(0., 0., 101., 99., backdrop("char_window_bg.png", 101.))
        .put(0., 0., 91., 91., arc(1., color, 15.))
        .put(0., 0., 91., 91., blinking("stance-edge", warning, Blink::WARN, arc(1., theme::WHITE, 15.)))
        .put(0., 0., 33., 33., class_picture("ClassWarrior", 33., 0.3));
    if settings.warrior_show_edge {
        board = match mode {
            WarriorEdgeMode::Rhomb => board.put(0., 0., 83., 83., EdgeRhomb { value: class.edge.value, stance: class.stance }),
            WarriorEdgeMode::Arrow => board.put(40., 0., 67.3, 101., arrow(class.edge.value, class.stance)),
            WarriorEdgeMode::Bar => board.put(CELL / 2. + BAR_WIDTH / 2. - 30., 45., BAR_WIDTH + 24., 12., edge_bar(class.edge.value, class.stance)),
        };
    }
    let infuriate = class.stance == WarriorStance::Defensive && settings.warrior_show_infuriate;
    let small = |id: &'static str, part| skill::with_effect(id, part, Outline::Rhomb, 65. * 0.7, t).into_any_element();
    board = board.plate(0., 92., 51., Under::Wide, 1.).put(0., 92., 65., 65., skill::with_effect("gamble", &class.deadly_gamble, Outline::Rhomb, 65., t));
    if infuriate { board = board.plate(0., 175., 51., Under::Wide, 1.).put(0., 175., 65., 65., skill::fixed("infuriate", &class.infuriate, Outline::Rhomb, 65., t)); }
    if class.attack_speed_proc(t.now) {
        board = board.plate(x, y, 39., Under::Drop, 0.7)
            .put_if(!class.swift.effect.is_available(t.now), x, y, 45.5, 45.5, || small("swift", &class.swift))
            .put_if(!class.adrenaline_rush.effect.is_available(t.now), x, y, 45.5, 45.5, || small("rush", &class.adrenaline_rush));
    }
    if class.traverse_cut.count != 0 && settings.warrior_show_traverse_cut {
        let picture = if class.stance == WarriorStance::Defensive { "icon_status.dualrapidpiercingtank_tex" } else { "icon_skills.dualrapidpiercing_tex" };
        board = board.plate(-35., 51., 39., Under::Drop, 0.7).put(-35., 51., 49.7, 49.7, stack_counter("traverse-cut", picture, &class.traverse_cut, 0.7, t.now));
    }
    board.done()
}
/// Ten pieces leaning one way or the other, each `(x, y)` its middle, `lean` how far its top is to the right of its bottom.
fn pieces(window: &mut Window, at: Point<Pixels>, places: impl Iterator<Item = (f32, f32, f32)>, wide: f32, high: f32, count: i32, stance_now: WarriorStance) {
    let unit = unit(window);
    for (x, y, lean) in places.take(count.max(0) as usize) {
        let part = |grow: f32| [(-1., -1.), (1., -1.), (1., 1.), (-1., 1.)].map(|(h, v): (f32, f32)| {
            at + point(px((x + h * (wide / 2. + grow) - v * lean / 2. * (1. + 2. * grow / high)) * unit), px((y + v * (high / 2. + grow)) * unit))
        });
        for i in (1..=4).rev() { paint_polygon(window, &part(1.2 * i as f32), stance(stance_now).a(0.16)); }
        paint_polygon(window, &part(0.), stance_light(stance_now));
    }
}
/// `EdgeArrowLayout`: five pieces up to the tip, five beyond it.
fn arrow(count: i32, stance: WarriorStance) -> Div {
    div().relative().w(u(67.3)).h(u(101.)).child(picture("char_window_bg_side_2.png").w(u(67.3)).h(u(101.))).child(div().cover().child(shape(move |bounds, window| {
        let lower = (0..5).map(|i| { let y = 4. - i as f32; (33.65 + 1.5 - (y - 2.) * 9., 51. + 4.5 + y * 9., 7.) });
        let upper = (0..5).map(|i| { let y = 4. - i as f32; (33.65 + 2. + (y - 2.) * 9., 6. + 4.5 + y * 9., -7.) });
        pieces(window, bounds.origin, lower.chain(upper), 9., 7., count, stance);
    }).size_full()))
}
const BAR_WIDTH: f32 = 206.;
/// `EdgeBarLayout`.
fn edge_bar(count: i32, stance: WarriorStance) -> Canvas<()> {
    shape(move |bounds, window| {
        let unit = unit(window);
        // The bar leans to the right by its height; the canvas is 12 wider on both sides.
        let at = |x: f32, y: f32| bounds.origin + point(px((12. + x + 12. - y) * unit), px(y * unit));
        paint_polygon(window, &[at(0., 0.), at(BAR_WIDTH, 0.), at(BAR_WIDTH, 12.), at(0., 12.)], theme::REVAMP_BORDER);
        paint_polygon(window, &[at(2., 1.), at(BAR_WIDTH - 2., 1.), at(BAR_WIDTH - 2., 11.), at(2., 11.)], theme::REVAMP_DARKER_BACKGROUND);
        pieces(window, bounds.origin, (0..10).map(|i| (12. + 3. + 2. + 8. + 20. * i as f32 + 6., 6., 4.)), 16., 4., count, stance);
    }).w(u(BAR_WIDTH + 24.)).h(u(12.))
}
/// `default`, `arrow`, `bar`, `defensive`, `full`, `warning`.
pub fn scene(t: &mut Tcc, name: &str) {
    use toolbox_tcc::Class;
    super::log_in(t, Class::Warrior, &[(200200, "icon_skills.deadlywill_tex"), (350100, "icon_skills.fightingwill_tex")], &[(21010, "icon_crest.crestactiveattackspeedup_tex")]);
    let now = t.now;
    let settings = &mut t.settings.class_window_settings;
    settings.warrior_edge_mode = match name { "arrow" => WarriorEdgeMode::Arrow, "bar" => WarriorEdgeMode::Bar, _ => WarriorEdgeMode::Rhomb };
    settings.warrior_show_infuriate = true;
    t.game.me.is_in_combat = true;
    let toolbox_tcc::class::Layout::Warrior(class) = &mut t.class.layout else { return };
    class.stance = match name { "warning" => WarriorStance::None, "defensive" => WarriorStance::Defensive, _ => WarriorStance::Assault };
    class.edge.set(match name { "full" => 10, "warning" => 0, _ => 8 }, now);
    if name == "warning" { return; }
    class.traverse_cut.run(9, 9000, now - 3000);
    class.swift.effect.start(12_000, now - 5000);
    class.deadly_gamble.effect.start(20_000, now - 6000);
    class.deadly_gamble.cooldown.start(60_000, now - 6000);
    if name == "defensive" { class.infuriate.start(30_000, now - 9000); }
}
