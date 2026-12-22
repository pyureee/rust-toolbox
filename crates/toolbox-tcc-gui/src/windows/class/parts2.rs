//! What the windows of the classes with a resource (will, rage, chi, Ragnarok) have in common.
use super::super::pieces::*;
use crate::{anim::Ease, draw::shape, theme::{self, Color}, ui::*};
use gpui::{prelude::*, *};
use std::f32::consts::PI;

pub const ORANGE: Color = Color::rgb(0xFFA500);
pub const DARK_ORANGE: Color = Color::rgb(0xFF8C00);

/// The light around a class rhomb, to be put behind it (`DropShadowEffect` on `BgImage`). `blur` is WPF's radius: half of it reaches out.
pub fn backlight(color: Color, blur: f32) -> Canvas<()> { shape(move |bounds, window| { let reach = blur / 2. * unit(window); paint_soft_rhomb(window, bounds, reach, color); }).size_full() }

/// How the ring of a resource looks (`MainReArc`), 83 by 83 and open at the bottom.
#[derive(Clone, Copy)]
pub struct Ring { pub start: f32, pub color: Color, pub glow: (Color, f32), /** the light of the `MainReArcGrid` around it */ pub around: Option<(Color, f32)>, pub opacity: f32 }
impl Ring {
    /// `full` is from 0 to 1; changes glide.
    pub fn at(self, full: f32) -> Div {
        // The original turns the ring half round: both ends are as far from the bottom corner.
        let whole = 360. - 2. * self.start;
        div().size_full().opacity(self.opacity).child(gliding("resource", full, 150, Ease::Linear, move |full| self.arc(whole * full).into_any_element()))
    }
    fn arc(self, length: f32) -> Canvas<()> {
        let start = 180. + self.start;
        shape(move |bounds, window| {
            if length < 0.1 { return; }
            let unit = unit(window);
            let points = along_rhomb(bounds, 2. * unit, start, start + length);
            // A thin line gives little light when it is spread this far.
            if let Some((color, blur)) = self.around { paint_glowing(window, &points, 4. * unit, false, theme::TRANSPARENT, Some((color.a(0.5), blur * unit))); }
            paint_glowing(window, &points, 4. * unit, false, self.color, Some((self.glow.0, self.glow.1 * unit)));
        }).size_full()
    }
}
/// The number of a resource in the middle of its ring.
pub fn small_number(value: i32) -> Div { div().text_size(u(16.)).line_height(u(20.)).font_weight(FontWeight::SEMIBOLD).text_color(theme::WHITE.a(0.67)).child(value.to_string()) }
/// Text with a round dark edge `edge` wide (`OutlinedTextBlock`), made of see-through copies around it. Size and font come from the parent.
pub fn outlined(text: impl Into<SharedString>, edge: f32, opacity: f32) -> Div {
    let text: SharedString = text.into();
    const COPIES: usize = 12;
    let copy = |i: usize| {
        let (y, x) = (i as f32 / COPIES as f32 * 2. * PI).sin_cos();
        div().absolute().left(u(x * edge)).top(u(y * edge)).whitespace_nowrap().text_color(theme::BLACK.a(opacity * 0.4)).child(text.clone())
    };
    div().relative().whitespace_nowrap().children((edge > 0.).then(|| (0..COPIES).map(copy).collect::<Vec<_>>()).into_iter().flatten())
        .child(div().relative().text_color(theme::WHITE).child(text.clone()))
}
