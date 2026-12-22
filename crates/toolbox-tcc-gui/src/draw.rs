//! Shapes: arcs, pies, rhombs and any other outline. Angles are in degrees, clockwise from the top.
use crate::theme::Color;
use gpui::{prelude::*, *};
use std::f32::consts::PI;

/// Which outline an arc follows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outline { Round, Square, Rhomb }
impl From<toolbox_tcc::ControlShape> for Outline {
    fn from(shape: toolbox_tcc::ControlShape) -> Self { match shape { toolbox_tcc::ControlShape::Round => Self::Round, toolbox_tcc::ControlShape::Square => Self::Square } }
}

fn on_circle(center: Point<Pixels>, rx: f32, ry: f32, degrees: f32) -> Point<Pixels> {
    let angle = degrees * PI / 180.;
    center + point(px(rx * angle.sin()), px(-ry * angle.cos()))
}
/// The points of an arc from `start` to `end`.
fn arc_points(bounds: Bounds<Pixels>, inset: f32, start: f32, end: f32) -> Vec<Point<Pixels>> {
    let (rx, ry) = ((f32::from(bounds.size.width) / 2. - inset).max(0.), (f32::from(bounds.size.height) / 2. - inset).max(0.));
    let steps = (((end - start).abs() / 4.).ceil() as usize).max(2);
    (0..=steps).map(|i| on_circle(bounds.center(), rx, ry, start + (end - start) * i as f32 / steps as f32)).collect()
}
fn trace(path: &mut PathBuilder, points: &[Point<Pixels>], close: bool) {
    let Some((first, rest)) = points.split_first() else { return };
    path.move_to(*first);
    for point in rest { path.line_to(*point); }
    if close { path.close(); }
}
/// An empty box that paints with `paint`; give it a size like any other element.
pub fn shape(paint: impl FnOnce(Bounds<Pixels>, &mut Window) + 'static) -> Canvas<()> { canvas(|_, _, _| (), move |bounds, _, window, _| paint(bounds, window)) }

/// Paint part of a ring. `thickness` is in screen pixels (multiply TCC's units by `ui::unit`).
pub fn paint_arc(window: &mut Window, bounds: Bounds<Pixels>, start: f32, end: f32, thickness: f32, color: impl Into<Background>) {
    if end - start < 0.05 || thickness <= 0. { return; }
    let mut path = PathBuilder::stroke(px(thickness));
    let full = end - start >= 359.8;
    trace(&mut path, &arc_points(bounds, thickness / 2., start, if full { start + 360. } else { end }), full);
    if let Ok(path) = path.build() { window.paint_path(path, color); }
}
/// Paint a slice of a pie, cut off by the outline: what darkens a skill while it cools down.
pub fn paint_pie(window: &mut Window, bounds: Bounds<Pixels>, start: f32, end: f32, outline: Outline, color: impl Into<Background>) {
    if end - start < 0.05 { return; }
    let center = bounds.center();
    let (hw, hh) = (f32::from(bounds.size.width) / 2., f32::from(bounds.size.height) / 2.);
    let edge = |degrees: f32| -> Point<Pixels> {
        let angle = degrees * PI / 180.;
        let (x, y) = (angle.sin(), -angle.cos());
        let reach = match outline {
            Outline::Round => return on_circle(center, hw, hh, degrees),
            Outline::Square => (hw / x.abs().max(1e-6)).min(hh / y.abs().max(1e-6)),
            Outline::Rhomb => 1. / (x.abs() / hw + y.abs() / hh),
        };
        center + point(px(x * reach), px(y * reach))
    };
    let mut points = if end - start >= 359.8 { vec![] } else { vec![center] };
    points.push(edge(start));
    let steps = ((end - start) / 4.).ceil().max(1.) as usize;
    let mut last = start;
    for i in 1..=steps {
        let next = start + (end - start) * i as f32 / steps as f32;
        // Corners must be exact, or a square loses them.
        if outline != Outline::Round {
            for corner in [45., 90., 135., 180., 225., 270., 315., 360.] { if corner > last + 0.01 && corner < next - 0.01 { points.push(edge(corner)); } }
        }
        points.push(edge(next));
        last = next;
    }
    paint_polygon(window, &points, color);
}
pub fn paint_polygon(window: &mut Window, points: &[Point<Pixels>], color: impl Into<Background>) {
    let mut path = PathBuilder::fill();
    trace(&mut path, points, true);
    if let Ok(path) = path.build() { window.paint_path(path, color); }
}
pub fn paint_line(window: &mut Window, points: &[Point<Pixels>], thickness: f32, close: bool, color: impl Into<Background>) {
    let mut path = PathBuilder::stroke(px(thickness));
    trace(&mut path, points, close);
    if let Ok(path) = path.build() { window.paint_path(path, color); }
}
/// The four corners of the rhomb inside a box.
pub fn rhomb(bounds: Bounds<Pixels>, inset: f32) -> [Point<Pixels>; 4] {
    let (c, w, h) = (bounds.center(), px(f32::from(bounds.size.width) / 2. - inset), px(f32::from(bounds.size.height) / 2. - inset));
    [point(c.x, c.y - h), point(c.x + w, c.y), point(c.x, c.y + h), point(c.x - w, c.y)]
}

/// Part of a ring as an element. `thickness` is in TCC's units.
pub fn arc(start: f32, end: f32, thickness: f32, color: Color) -> Canvas<()> {
    shape(move |bounds, window| { let thickness = thickness * crate::ui::unit(window); paint_arc(window, bounds, start, end, thickness, color); })
}
pub fn pie(start: f32, end: f32, outline: Outline, color: Color) -> Canvas<()> {
    shape(move |bounds, window| paint_pie(window, bounds, start, end, outline, color))
}
/// A filled rhomb with an optional edge (thickness in TCC's units).
pub fn rhomb_box(color: Color, edge: Color, thickness: f32) -> Canvas<()> {
    shape(move |bounds, window| {
        paint_polygon(window, &rhomb(bounds, 0.), color);
        let thickness = thickness * crate::ui::unit(window);
        if thickness > 0. { paint_line(window, &rhomb(bounds, thickness * 0.7), thickness, true, edge); }
    })
}
/// Any outline given as `(x, y)` parts of the box, 0 to 1.
pub fn polygon(points: &'static [(f32, f32)], color: impl Into<Background>) -> Canvas<()> {
    let color = color.into();
    shape(move |bounds, window| {
        let points: Vec<_> = points.iter().map(|(x, y)| bounds.origin + point(bounds.size.width * *x, bounds.size.height * *y)).collect();
        paint_polygon(window, &points, color);
    })
}
/// A game icon cut to a rhomb, `size` in TCC's units: GPUI only cuts pictures to rounded boxes.
pub fn rhomb_icon(name: &str, side: f32) -> Div {
    use crate::ui::{u, StyledExt};
    // Rows of the picture, each as wide as the rhomb is there.
    let rows = 24;
    let file = crate::assets::icon_file(name);
    div().relative().flex_none().size(u(side)).children(file.into_iter().flat_map(move |file| (0..rows).map(move |row| {
        let (top, height) = (side * row as f32 / rows as f32, side / rows as f32);
        let width = side * (1. - (2. * (row as f32 + 0.5) / rows as f32 - 1.).abs());
        let left = (side - width) / 2.;
        div().absolute().top(u(top)).left(u(left)).w(u(width)).h(u(height + 0.35)).overflow_hidden()
            .child(img(file.clone()).absolute().top(u(-top)).left(u(-left)).size(u(side)))
    }))).child(div().cover())
}
