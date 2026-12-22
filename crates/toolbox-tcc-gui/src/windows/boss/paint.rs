//! The leaning bars and turned squares of the NPC window. GPUI can't turn or lean boxes, so they are drawn as outlines.
use crate::{draw::paint_polygon, theme::Color, ui::unit};
use gpui::*;

/// A WPF gradient from one corner of a box to the opposite one: on a long bar the colour changes as much from top to
/// bottom as from end to end. `back` starts at the right.
pub fn corner_gradient(width: f32, height: f32, from: Color, to: Color, back: bool) -> Background {
    let (angle, reach) = corner_line(width, height, back);
    linear_gradient(angle, linear_color_stop(Hsla::from(from), 0.5 - reach), linear_color_stop(Hsla::from(to), 0.5 + reach))
}
/// The angle for GPUI and how far from the middle the colours end. GPUI measures along the longer side only.
fn corner_line(width: f32, height: f32, back: bool) -> (f32, f32) {
    let (width, height) = (width.max(0.01), height.max(0.01));
    let angle = (width / height).powi(2).atan2(if back { -1. } else { 1. }).to_degrees() + 90.;
    (angle, 1. / (1. + (width.min(height) / width.max(height)).powi(2)).sqrt())
}

/// Draws in TCC's units, from the corner of an element.
pub struct Pen<'a> { pub window: &'a mut Window, origin: Point<Pixels>, unit: f32, /** Height at which leaning things stay in place (`Skew45`). */ pub pivot: f32 }
impl<'a> Pen<'a> {
    pub fn new(bounds: Bounds<Pixels>, window: &'a mut Window, pivot: f32) -> Self { let unit = unit(window); Self { window, origin: bounds.origin, unit, pivot } }
    fn at(&self, x: f32, y: f32) -> Point<Pixels> { self.origin + point(px(x * self.unit), px(y * self.unit)) }
    fn lean(&self, x: f32, y: f32) -> Point<Pixels> { self.at(x + self.pivot - y, y) }
    pub fn polygon(&mut self, points: &[(f32, f32)], color: impl Into<Background>) {
        let points: Vec<_> = points.iter().map(|(x, y)| self.at(*x, *y)).collect();
        paint_polygon(self.window, &points, color);
    }
    /// A box that leans 45 degrees to the right.
    pub fn bar(&mut self, x: f32, y: f32, width: f32, height: f32, color: impl Into<Background>) {
        if width <= 0. || height <= 0. { return; }
        let points = [self.lean(x, y), self.lean(x + width, y), self.lean(x + width, y + height), self.lean(x, y + height)];
        paint_polygon(self.window, &points, color);
    }
    pub fn gradient_bar(&mut self, x: f32, y: f32, width: f32, height: f32, (from, to): (Color, Color), back: bool) {
        self.bar(x, y, width, height, corner_gradient(width + height, height, from, to, back));
    }
    /// Such a box with an edge, `sides` wide left and right and 1 above and below.
    pub fn framed_bar(&mut self, x: f32, y: f32, width: f32, height: f32, sides: f32, fill: Color, edge: Color) {
        self.bar(x + sides, y + 1., width - 2. * sides, height - 2., fill);
        self.bar(x, y, width, 1., edge);
        self.bar(x, y + height - 1., width, 1., edge);
        self.bar(x, y + 1., sides, height - 2., edge);
        self.bar(x + width - sides, y + 1., sides, height - 2., edge);
    }
    /// A square standing on its corner; `reach` is from its middle to a corner.
    pub fn rhomb(&mut self, x: f32, y: f32, reach: f32, color: impl Into<Background>) {
        self.polygon(&[(x, y - reach), (x + reach, y), (x, y + reach), (x - reach, y)], color);
    }
    /// The edge of such a square, `thickness` wide towards the inside.
    pub fn rhomb_edge(&mut self, x: f32, y: f32, reach: f32, thickness: f32, color: Color) {
        let inner = reach - thickness * std::f32::consts::SQRT_2;
        let corners = |r: f32| [(x, y - r), (x + r, y), (x, y + r), (x - r, y)];
        let (outer, inner) = (corners(reach), corners(inner));
        for side in 0..4 { let next = (side + 1) % 4; self.polygon(&[outer[side], outer[next], inner[next], inner[side]], color); }
    }
}

#[cfg(test)]
mod tests {
    use super::corner_line;
    /// What GPUI's shader makes of such a gradient at a point of the box, 0 to 1 (`gradient_color` in its `shaders.hlsl`).
    fn part(width: f32, height: f32, back: bool, x: f32, y: f32) -> f32 {
        let (angle, reach) = corner_line(width, height, back);
        let radians = (angle % 360. - 90.).to_radians();
        let (mut dx, mut dy) = (radians.cos(), radians.sin());
        if width > height { dy *= height / width; } else { dx *= width / height; }
        let along = ((x - width / 2.) * dx + (y - height / 2.) * dy) / dx.hypot(dy);
        let t = if dx.abs() > dy.abs() { (along + width / 2.) / width } else { (along + height / 2.) / height };
        ((t - 0.5 + reach) / (2. * reach)).clamp(0., 1.)
    }
    #[test]
    fn gradients_run_from_corner_to_corner() {
        for (width, height) in [(520., 8.), (3., 8.), (10., 10.)] {
            for (back, x, y, wanted) in [(false, 0., 0., 0.), (false, width, 0., 0.5), (false, 0., height, 0.5), (false, width, height, 1.), (true, width, 0., 0.), (true, 0., height, 1.)] {
                let found = part(width, height, back, x, y);
                assert!((found - wanted).abs() < 0.02, "{width} x {height} {back} at {x},{y}: {found}, not {wanted}");
            }
        }
    }
}
