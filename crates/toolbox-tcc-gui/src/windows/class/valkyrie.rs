//! `ValkyrieLayout`, with the bar of runemarks (`RunemarksControl`).
use super::pieces::*;
use crate::{draw::{paint_line, paint_polygon, rhomb, shape, Outline}, parts::skill, theme, ui::*};
use gpui::{prelude::*, *};
use toolbox_tcc::{class::{valkyrie::Valkyrie, Counter, Layout}, Class, Tcc};
#[path = "parts2.rs"] pub mod parts2;
use parts2::*;

pub fn draw(class: &Valkyrie, t: &Tcc, _window: &mut Window) -> AnyElement {
    let settings = &t.settings.class_window_settings;
    let (ragnarok, godsfall) = (settings.valkyrie_show_ragnarok, settings.valkyrie_show_godsfall);
    let (on, effect) = (!class.ragnarok.effect.is_available(t.now), &class.ragnarok.effect);
    // Two rows, the lower one for Godsfall, and to the right of the rhomb the runemarks.
    let row = 70.8;
    let mut board = Board::new(50. + CELL + BAR + 50., 20. + row + CELL + 20., 50. + CELL / 2., 20. + row / 2.)
        .put(CELL / 2. + BAR / 2. - 10. + BAR_HIGH / 2., 15., BAR + BAR_HIGH, BAR_HIGH, runemarks(&class.runemarks));
    if ragnarok {
        let ring = Ring { start: 42., color: theme::WHITE, glow: (theme::WHITE, 15.), around: None, opacity: if t.class.stamina.maxed() { 1. } else { 0.7 } };
        let left = effect.factor(t.now) as f32;
        board = board.put_if(on, 0., 0., 101., 99., || backlight(DARK_ORANGE, 15.).into_any_element())
            .put(0., 0., 101., 99., backdrop("char_window_bg.png", 101.))
            .put(0., 0., 83., 83., ring.at(class.ring as f32))
            .put_if(on, 0., 0., 83., 83., || rhomb_arc(222., 222. + 276. * left, 4., DARK_ORANGE, None).size_full().into_any_element())
            .put(0., 0., 37., 37., class_picture("ClassValkyrie", 37., 0.3))
            .put(0., 0., 45., 20., small_number(t.class.stamina.value))
            .put_if(on, 0., 0., 61., 61., || skill::icon_in(&effect.skill.icon, Outline::Rhomb, 61.).into_any_element())
            .put_if(on, 0., 0.5, 45., 26., || outlined(effect.label(t.now, t.settings.cooldowns_decimal_mode), 1.5, 0.33)
                .font_family(NOTO).text_size(u(19.)).line_height(u(26.)).into_any_element());
    }
    // Without the rhomb, the number goes to the end of the bar and Godsfall to its start.
    let (x, y) = if ragnarok { (49.5, -28.4) } else { (254.5, 31.6) };
    board = board.put(x, y, 48., 48., mark_count(&class.runemarks));
    if godsfall {
        let (x, y) = if ragnarok { (-45., 42.9) } else { (9., 2.9) };
        board = board.plate(x, y, 51., Under::Drop, 0.7).put(x, y, 65., 65., skill::with_effect("godsfall", &class.godsfall, Outline::Rhomb, 65., t));
    }
    board.done()
}
/// How many marks there are, on a small rhomb.
fn mark_count(marks: &Counter) -> Div {
    let full = marks.is_maxed();
    div().relative().size_full().center()
        .child(div().cover().child(shape(move |bounds, window| {
            let unit = unit(window);
            if full { paint_soft_rhomb(window, bounds, 5. * unit, theme::MAX_RUNEMARK); }
            else { paint_soft_rhomb(window, bounds + point(px(1.4 * unit), px(1.4 * unit)), 2.5 * unit, theme::BLACK.a(0.4)); }
            paint_polygon(window, &rhomb(bounds, 0.), theme::REVAMP_BACKGROUND);
            paint_line(window, &rhomb(bounds, 0.7 * unit), unit, true, if full { theme::MAX_RUNEMARK } else { theme::REVAMP_BORDER });
        }).size_full()))
        .child(div().relative().text_size(u(24.)).line_height(u(30.)).text_color(theme::WHITE).child(marks.value.to_string()))
}
const BAR: f32 = 204.;
const BAR_HIGH: f32 = 20.;
/// Seven boxes in a bar that leans to the right by its height.
fn runemarks(marks: &Counter) -> Canvas<()> {
    let (count, full) = (marks.value, marks.is_maxed());
    shape(move |bounds, window| {
        let unit = unit(window);
        let part = |left: f32, top: f32, right: f32, bottom: f32| [(left, top), (right, top), (right, bottom), (left, bottom)]
            .map(|(x, y)| bounds.origin + point(px((x + BAR_HIGH - y) * unit), px(y * unit)));
        let bar = part(0., 0., BAR, BAR_HIGH);
        if full { for (wider, alpha) in GLOW { paint_line(window, &bar, 10. * wider * unit, true, theme::MAX_RUNEMARK.a(alpha)); } }
        paint_polygon(window, &bar, theme::REVAMP_BORDER);
        paint_polygon(window, &part(2., 1., BAR - 2., BAR_HIGH - 1.), theme::REVAMP_BACKGROUND);
        for i in 0..7 {
            let left = 6. + 28. * i as f32;
            let (fill, opacity) = if i >= count { (theme::WHITE, 0.1) } else { (if full { theme::MAX_RUNEMARK } else { theme::RUNEMARK }, 1.) };
            paint_polygon(window, &part(left, 4., left + 24., 16.), fill.a(opacity));
            paint_line(window, &part(left + 0.5, 4.5, left + 23.5, 15.5), unit, true, theme::WHITE.a(0.87 * opacity));
        }
    }).size_full()
}
/// `default`, `ragnarok`, `marks` (only the runemarks), `godsfall` (those and Godsfall).
pub fn scene(t: &mut Tcc, name: &str) {
    super::log_in(t, Class::Valkyrie, &[(120100, "icon_skills.adventgoddess_tex"), (250100, "icon_skills.warbegin_tex")], &[]);
    let now = t.now;
    let settings = &mut t.settings.class_window_settings;
    (settings.valkyrie_show_ragnarok, settings.valkyrie_show_godsfall) = (matches!(name, "default" | "ragnarok"), name != "marks");
    t.class.stamina.set_max(1000);
    t.class.stamina.value = if name == "ragnarok" { 1000 } else { 640 };
    let ring = t.class.stamina.factor();
    let Layout::Valkyrie(class) = &mut t.class.layout else { return };
    class.ring = ring;
    class.runemarks.set(if name == "ragnarok" { 7 } else { 4 }, now);
    if name == "ragnarok" { class.ragnarok.effect.start(20_000, now - 6000); }
    class.godsfall.effect.start(10_000, now - 3000);
    class.godsfall.cooldown.start(60_000, now - 3000);
}
