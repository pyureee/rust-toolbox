//! What several class windows are built from (`UI/Controls/Classes/Elements`), also used by the character window.
//! Sizes and places are in TCC's units; rhombs are named by the side of the turned square, like in the original.
use crate::{anim::{Ease, Glide}, draw::{paint_line, paint_polygon, rhomb, shape, Outline}, frame::solid, parts::skill, theme::{self, Color}, ui::*};
use gpui::{prelude::*, *};
use std::{cell::RefCell, collections::HashSet, f32::consts::{PI, SQRT_2}, time::{Duration, Instant}};
use toolbox_tcc::{class::Stacks, WarriorStance};

/// The cell most layouts put everything in the middle of: as big as a skill with its effect ring.
pub const CELL: f32 = 75.;

/// A layout: everything on it is placed by its middle, counted from the point `(x, y)` of the board.
pub struct Board { whole: Div, x: f32, y: f32 }
impl Board {
    pub fn new(width: f32, height: f32, x: f32, y: f32) -> Self { Self { whole: div().relative().flex_none().w(u(width)).h(u(height)), x, y } }
    /// A cell with these margins around it: left, top, right, bottom.
    pub fn around_cell([left, top, right, bottom]: [f32; 4]) -> Self { Self::new(left + CELL + right, top + CELL + bottom, left + CELL / 2., top + CELL / 2.) }
    /// Put something `width` by `height` with its middle at `(x, y)`. It takes the mouse; the rest of the window lets it through.
    pub fn put(self, x: f32, y: f32, width: f32, height: f32, part: impl IntoElement) -> Self {
        let place = div().absolute().left(u(self.x + x - width / 2.)).top(u(self.y + y - height / 2.)).w(u(width)).h(u(height));
        Self { whole: self.whole.child(place.child(solid(div().size_full().center().child(part)).size_full())), ..self }
    }
    pub fn put_if(self, on: bool, x: f32, y: f32, width: f32, height: f32, part: impl FnOnce() -> AnyElement) -> Self {
        if on { self.put(x, y, width, height, part()) } else { self }
    }
    /// The dark plate behind a skill.
    pub fn plate(self, x: f32, y: f32, side: f32, under: Under, opacity: f32) -> Self { self.put(x, y, side * SQRT_2, side * SQRT_2, div().size_full().opacity(opacity).child(plate(under).size_full())) }
    pub fn done(self) -> AnyElement { self.whole.into_any_element() }
}

// ---- the plate and pictures
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Under { /** `DropShadow` */ Drop, /** `ClassWindowSkillBorderShadow` */ Wide }
/// A rhomb with a soft shadow, a thin edge and TCC's dark sheen (`ClassWindowSkillBorder`).
fn plate(under: Under) -> Canvas<()> {
    shape(move |bounds, window| {
        let unit = unit(window);
        match under {
            Under::Wide => paint_soft_rhomb(window, bounds, 10. * unit, theme::BLACK.a(0.8)),
            Under::Drop => paint_soft_rhomb(window, bounds + point(px(1.4 * unit), px(1.4 * unit)), 2.5 * unit, theme::BLACK.a(0.4)),
        }
        // `RevampBackgroundGradientBrush` has four stops, GPUI's gradients two: one band for each pair, met on whole pixels so that no line shows.
        let pixel = window.scale_factor();
        let (top, height, center) = (f32::from(bounds.top()), f32::from(bounds.size.height), f32::from(bounds.center().x));
        let (dark, darker) = (theme::REVAMP_DARK_BACKGROUND, theme::REVAMP_DARKER_BACKGROUND);
        let bands = [(0., 0.1, dark, dark), (0.1, 0.4, dark, darker), (0.4, 0.5, darker, darker), (0.5, 1., darker, dark)];
        let snap = |part: f32| if part == 0. || part == 1. { top + height * part } else { ((top + height * part) * pixel).round() / pixel };
        for (from, to, first, last) in bands {
            let (y0, y1) = (snap(from), snap(to));
            let half = |y: f32| height / 2. - (y - top - height / 2.).abs();
            let points = [(center - half(y0), y0), (center + half(y0), y0), (center + half(y1), y1), (center - half(y1), y1)].map(|(x, y)| point(px(x), px(y)));
            paint_polygon(window, &points, theme::gradient(180., first, last));
        }
        paint_line(window, &rhomb(bounds, unit * 0.7), unit, true, Color::rgb(0x8899AA));
    })
}
/// A blurred rhomb: see-through ones around each other, as GPUI only blurs boxes. `reach` is how far the blur goes out and in, in pixels.
pub fn paint_soft_rhomb(window: &mut Window, bounds: Bounds<Pixels>, reach: f32, color: Color) {
    let steps = (reach.ceil() as usize).clamp(3, 14);
    let full = (color.0 & 0xFF) as f32 / 255.;
    for i in 0..steps {
        let grow = reach * (1. - 2. * (i as f32 + 0.5) / steps as f32) * SQRT_2;
        // Laid over each other they add up evenly to the colour.
        let each = full / (steps as f32 - full * i as f32);
        paint_polygon(window, &rhomb(bounds, -grow), Color(color.0 | 0xFF).a(each));
    }
}
/// The big rhomb behind a class (`CharWindowBg`, 90 by 88), `width` wide.
/// Its outermost half unit is cut off, or enlarging it shows a line along the edge.
pub fn backdrop(name: &str, width: f32) -> Div {
    let high = width * 88. / 90.;
    div().relative().flex_none().overflow_hidden().w(u(width - 1.)).h(u(high - 1.)).child(picture(name).absolute().left(u(-0.5)).top(u(-0.5)).w(u(width)).h(u(high)))
}
/// The faint picture of the class.
pub fn class_picture(name: &str, side: f32, opacity: f32) -> Svg { icon(name, theme::WHITE.a(0.6)).size(u(side)).opacity(opacity) }
/// The number in the middle of a class rhomb.
pub fn big_number(value: i32) -> Div { div().text_size(u(22.)).line_height(u(28.)).font_weight(FontWeight::SEMIBOLD).text_color(theme::WHITE.a(0.67)).child(value.to_string()) }

// ---- arcs along a rhomb
/// The points along a rhomb between two angles, clockwise from the top (`Arc` with `Rhomb`). Angles over 360 go on round.
pub fn along_rhomb(bounds: Bounds<Pixels>, inset: f32, start: f32, end: f32) -> Vec<Point<Pixels>> {
    let (center, w, h) = (bounds.center(), f32::from(bounds.size.width) / 2. - inset, f32::from(bounds.size.height) / 2. - inset);
    let edge = |degrees: f32| {
        let (y, x) = ((degrees - 90.) * PI / 180.).sin_cos();
        let far = 1. / (x.abs() / w + y.abs() / h);
        center + point(px(x * far), px(y * far))
    };
    let corners = (1..12).map(|i| i as f32 * 90.).filter(|corner| *corner > start + 0.01 && *corner < end - 0.01);
    std::iter::once(start).chain(corners).chain(std::iter::once(end)).map(edge).collect()
}
/// How much wider the lines of a glow are, in parts of the blur, and how visible.
pub const GLOW: [(f32, f32); 5] = [(1.1, 0.06), (0.8, 0.09), (0.55, 0.12), (0.32, 0.16), (0.14, 0.2)];
/// A line with its blurred glow (`DropShadowEffect` without a depth), all in pixels.
pub fn paint_glowing(window: &mut Window, points: &[Point<Pixels>], thickness: f32, close: bool, color: impl Into<Background>, glow: Option<(Color, f32)>) {
    if let Some((glow, blur)) = glow {
        for (wider, alpha) in GLOW { paint_line(window, points, thickness + blur * wider, close, glow.a(alpha)); }
    }
    paint_line(window, points, thickness, close, color);
}
/// Part of a rhomb's edge. Give it a size; `thickness` and the glow's blur are in TCC's units.
pub fn rhomb_arc(start: f32, end: f32, thickness: f32, color: impl Into<Background>, glow: Option<(Color, f32)>) -> Canvas<()> {
    let color = color.into();
    shape(move |bounds, window| {
        if end - start < 0.1 { return; }
        let unit = unit(window);
        let points = along_rhomb(bounds, thickness * unit / 2., start, end);
        paint_glowing(window, &points, thickness * unit, false, color, glow.map(|(color, blur)| (color, blur * unit)));
    })
}

// ---- things that move by themselves
thread_local! { static WAKES: RefCell<HashSet<EntityId>> = RefCell::default(); }
/// Draw this window again after `ms`. Many parts asking at once cause a single draw.
pub fn wake(ms: u64, window: &Window, cx: &mut App) {
    let view = window.current_view();
    if !WAKES.with_borrow_mut(|wakes| wakes.insert(view)) { return; }
    cx.spawn(async move |cx| {
        cx.background_executor().timer(Duration::from_millis(ms)).await;
        WAKES.with_borrow_mut(|wakes| wakes.remove(&view));
        cx.update(|cx| cx.notify(view));
    }).detach();
}
/// Something drawn from a value that glides to its new one.
#[derive(IntoElement)]
pub struct Gliding { id: ElementId, to: f32, ms: u64, ease: Ease, draw: Box<dyn FnOnce(f32) -> AnyElement> }
/// `gliding("mana", 0.6, 200, Ease::Out, |part| ...)`: `draw` gets the value now.
pub fn gliding(id: impl Into<ElementId>, to: f32, ms: u64, ease: Ease, draw: impl FnOnce(f32) -> AnyElement + 'static) -> Gliding {
    Gliding { id: id.into(), to, ms, ease, draw: Box::new(draw) }
}
impl RenderOnce for Gliding {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let (to, ms, ease) = (self.to, self.ms, self.ease);
        let glide = window.use_keyed_state(self.id, cx, |_, _| Glide::at(to));
        let (value, running) = glide.update(cx, |glide, _| { glide.go_with(to, ms, ease); (glide.value(), glide.running()) });
        if running { wake(33, window, cx); }
        (self.draw)(value)
    }
}
/// How a warning blinks, in seconds: up, wait, down, again.
#[derive(Clone, Copy, Debug)]
pub struct Blink { pub up: f32, pub wait: f32, pub down: f32 }
impl Blink {
    /// `Warn` in `MiscResources.xaml`.
    pub const WARN: Self = Self { up: 0.1, wait: 0.1, down: 0.7 };
    /// `Warn` of `SorcererElementsControl`.
    pub const BOOST: Self = Self { up: 0.2, wait: 0., down: 0.6 };
    /// How visible it is `at` seconds after it began.
    pub fn at(self, at: f32) -> f32 {
        let at = at % (self.up + self.wait + self.down);
        let out = |part: f32| 1. - (1. - part) * (1. - part);
        if at < self.up { out(at / self.up) } else if at < self.up + self.wait { 1. } else { 1. - out((at - self.up - self.wait) / self.down) }
    }
}
/// Something that blinks while it is `on`, and isn't there otherwise.
#[derive(IntoElement)]
pub struct Blinking { id: ElementId, on: bool, blink: Blink, part: AnyElement }
pub fn blinking(id: impl Into<ElementId>, on: bool, blink: Blink, part: impl IntoElement) -> Blinking { Blinking { id: id.into(), on, blink, part: part.into_any_element() } }
impl RenderOnce for Blinking {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let on = self.on;
        let since = window.use_keyed_state(self.id, cx, |_, _| None::<Instant>);
        let since = since.update(cx, |since, _| { *since = if on { since.or_else(|| Some(Instant::now())) } else { None }; *since });
        if since.is_some() { wake(33, window, cx); }
        div().size_full().center().children(since.map(|since| div().size_full().center().opacity(self.blink.at(since.elapsed().as_secs_f32())).child(self.part)))
    }
}

// ---- counters
const EFFECT: Color = Color::rgb(0xFFBD3D);
const EFFECT_GLOW: Color = Color::rgb(0xFFFFAA);
/// A skill's picture with a count and a ring that shrinks as its time runs out (`TraverseCutControl`, 71 by 71). `k` makes it smaller.
pub fn stack_counter(id: impl Into<ElementId>, picture: &str, stacks: &Stacks, k: f32, now: i64) -> Div {
    let (count, left) = (stacks.count, stacks.left(now) as f32);
    let middle = |side: f32| div().absolute().left(u((71. - side) / 2. * k)).top(u((71. - side) / 2. * k)).size(u(side * k));
    div().relative().flex_none().size(u(71. * k))
        .child(middle(61.).child(skill::icon_in(picture, Outline::Rhomb, 61. * k)))
        .child(middle(45. * SQRT_2).child(rhomb_arc(0., 360., k, theme::WHITE.a(0.47), None).size_full()))
        .child(middle(71.).child(gliding(id, stacks.factor() as f32, 100, Ease::Linear, move |full| rhomb_arc(0., 359.9 * full * left, 3. * k, EFFECT, Some((EFFECT_GLOW, 10. * k))).size_full().into_any_element())))
        .child(div().absolute().left(u(24. * k)).top(u(39. * k)).size(u(23. * k)).center()
            .child(div().absolute().left(u((23. - 23. * SQRT_2) / 2. * k)).top(u((23. - 23. * SQRT_2) / 2. * k)).size(u(23. * SQRT_2 * k)).child(shape(move |bounds, window| {
                let unit = unit(window) * k;
                paint_soft_rhomb(window, bounds + point(px(0.7 * unit), px(0.7 * unit)), 2. * unit, theme::BLACK.a(0.3));
                paint_polygon(window, &rhomb(bounds, 0.), theme::REVAMP_BACKGROUND);
                paint_line(window, &rhomb(bounds, 0.7 * unit), unit, true, theme::REVAMP_BORDER);
            }).size_full()))
            .child(div().relative().font_family(MONO).text_size(u(15. * k)).line_height(u(18. * k)).text_color(theme::WHITE.a(0.87)).child(count.to_string())))
}

/// `WarriorStanceToColorConverter` with `Fallback`.
pub fn stance(stance: WarriorStance) -> Color {
    match stance { WarriorStance::Assault => theme::ASSAULT_STANCE, WarriorStance::Defensive => theme::DEFENSIVE_STANCE, WarriorStance::None => Color::argb(0xAAA9A9A9) }
}
pub fn stance_light(stance: WarriorStance) -> Color {
    match stance { WarriorStance::Assault => theme::ASSAULT_STANCE_LIGHT, WarriorStance::Defensive => theme::DEFENSIVE_STANCE_LIGHT, WarriorStance::None => theme::WHITE }
}
/// The warrior's edge around a rhomb, one piece per point, and its number (`EdgeRhombControl`, 83 by 83).
#[derive(IntoElement)]
pub struct EdgeRhomb { pub value: i32, pub stance: WarriorStance }
impl RenderOnce for EdgeRhomb {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let maxed = self.value >= 10;
        // `Explode`: a flash that settles at a fifth while the edge is full.
        let glow = window.use_keyed_state("edge-glow", cx, |_, _| Glide::at(if maxed { 0.2 } else { 0. }));
        let (glow, running) = glow.update(cx, |glow, _| {
            if maxed && glow.target() == 0. { *glow = Glide::at(1.); glow.go_with(0.2, 400, Ease::Linear); }
            if !maxed { glow.go(0., 300); }
            (glow.value(), glow.running())
        });
        if running { wake(16, window, cx); }
        let (light, color, value) = (stance_light(self.stance), stance(self.stance), self.value);
        div().relative().flex_none().size(u(83.)).center()
            .when(glow > 0.01, |s| s.child(div().absolute().left(u(-20.)).top(u(-20.)).size(u(123.)).opacity(glow).child(shape(move |bounds, window| {
                let unit = unit(window);
                for side in [65., 45.] {
                    let half = px(side * SQRT_2 / 2. * unit);
                    let place = Bounds::from_corners(bounds.center() - point(half, half), bounds.center() + point(half, half));
                    paint_soft_rhomb(window, place, 17. * unit, color);
                }
            }).size_full())))
            .child(div().relative().text_size(u(22.)).line_height(u(28.)).font_weight(FontWeight::SEMIBOLD).text_color(theme::WHITE).child(value.to_string()))
            .child(div().cover().child(shape(move |bounds, window| {
                // Where each piece starts and ends; the original turns them all half round. The two short ones meet at the top.
                const PIECES: [(f32, f32); 10] = [(222., 250.), (256., 272.), (276., 296.), (302., 330.), (0., 0.), (0., 0.), (390., 416.), (422., 444.), (448., 464.), (470., 498.)];
                let unit = unit(window);
                for (index, (start, end)) in PIECES.into_iter().enumerate().take(value.max(0) as usize) {
                    let (fill, glow) = if index >= 8 { (theme::WHITE, (theme::WHITE, 15.)) } else { (light, (color, 10.)) };
                    if let (4 | 5, side) = (index, if index == 4 { -1. } else { 1. }) {
                        let corner = [(0., 0.), (0., 5.66), (9.6, 15.3), (12.45, 12.45)];
                        let shift = if index == 4 { -1.7 } else { 1. };
                        let points = corner.map(|(x, y)| bounds.center() + point(px((shift + side * x) * unit), px((y - 40.3) * unit)));
                        let middle = [(points[0] + points[1]) * 0.5, (points[2] + points[3]) * 0.5];
                        for (wider, alpha) in GLOW { paint_line(window, &middle, (4. + wider * glow.1) * unit, false, glow.0.a(alpha)); }
                        paint_polygon(window, &points, fill);
                    } else {
                        paint_glowing(window, &along_rhomb(bounds, 2. * unit, start, end), 4. * unit, false, fill, Some((glow.0, glow.1 * unit)));
                    }
                }
            }).size_full()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    // GPUI has a `test` of its own.
    use core::prelude::v1::test;
    #[test]
    fn arcs_turn_at_the_corners() {
        let bounds = Bounds::new(point(px(0.), px(0.)), size(px(100.), px(100.)));
        let near = |points: Vec<Point<Pixels>>, wanted: &[(f32, f32)]| {
            assert_eq!(points.len(), wanted.len(), "{points:?}");
            for (is, (x, y)) in points.iter().zip(wanted) { assert!((f32::from(is.x) - x).abs() < 0.01 && (f32::from(is.y) - y).abs() < 0.01, "{points:?}"); }
        };
        near(along_rhomb(bounds, 0., 0., 45.), &[(50., 0.), (75., 25.)]);
        near(along_rhomb(bounds, 10., 45., 135.), &[(70., 30.), (90., 50.), (70., 70.)]);
        near(along_rhomb(bounds, 0., 270., 450.), &[(0., 50.), (50., 0.), (100., 50.)]);
    }
    #[test]
    fn a_warning_rises_waits_and_falls() {
        assert_eq!([Blink::WARN.at(0.), Blink::WARN.at(0.15), Blink::BOOST.at(0.8)], [0., 1., 0.]);
        assert!((Blink::WARN.at(0.55) - 0.25).abs() < 1e-4, "half way down it slows");
    }
}
