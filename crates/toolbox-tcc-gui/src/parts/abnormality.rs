//! Buff and debuff icons (`UI/Controls/Abnormalities`). Sizes are in TCC's units.
use crate::{assets, draw::*, theme::{self, Color}, ui::*};
use gpui::{prelude::*, *};
use std::time::Duration;
use toolbox_tcc::{abnormality::{parse_tooltip, Tint}, text, Abnormality, AbnormalityDuration, ControlShape, Tcc};

/// One effect with its time left, stacks and tooltip, in the shape chosen in the settings (`t.settings.abnormality_shape`).
/// `size` is the icon's; the time label hangs below it, so the whole is about 1.4 times as high.
pub fn indicator(id: impl Into<ElementId>, effect: &AbnormalityDuration, size: f32, t: &Tcc) -> Stateful<Div> {
    let round = t.settings.abnormality_shape == ControlShape::Round;
    let (ab, color) = (&effect.abnormality, theme::abnormality(effect.abnormality.kind));
    let label = (size * 0.55).min(27.);
    // `RoundAbnormalityIndicator` is as wide as its icon; the square one keeps 2 free on both sides and lets the edge stick out.
    let (width, icon_height, inset) = if round { (size, size, 0.) } else { (size + 2., size - 2., 1.) };
    let place = move |grow: f32| {
        let side = size * grow;
        let at = (size - side) / 2.;
        div().absolute().left(u(at + inset)).top(u(at - inset)).size(u(side)).overflow_hidden().when(round, |s| s.rounded_full())
    };
    let edge = if round { place(1.05) } else { div().absolute().left_0().top(u(-2.)).size(u(size + 2.)) };
    let fill = if round { 0.95 } else { 1. };
    // The dark slice grows as the time runs out.
    let gone = if effect.animated && !effect.endless() { 1. - effect.factor(t.now) as f32 } else { 0. };
    let shape = if round { Outline::Round } else { Outline::Square };
    let info = ab.clone();
    div().id(id).flex_none().w(u(width)).h(u(icon_height + label - 4.)).child(
        div().relative().size_full()
            .child(edge.bg(color))
            .child(place(fill).child(picture("slot_bg_neutral.png").size_full().when(round, |s| s.rounded_full())))
            .children(assets::icon_file(&ab.icon).map(|file| place(fill).child(img(file).size_full().when(round, |s| s.rounded_full()))))
            .when(gone > 0., |s| s.child(place(1.).child(pie(0., 360. * gone, shape, Color::argb(0x8800_0000)).size_full())))
            .when(!effect.endless(), |s| s.child(time_label(text::format_duration(effect.left_ms(t.now)), label, round, color)))
            .when(effect.stacks != 1, |s| s.child(stacks(effect.stacks, size, round, color)))
            .with_animation("appear", Animation::new(Duration::from_millis(100)), |s, part| s.opacity(part)))
        .tip_bare(move |_| tooltip(&info))
}
/// The light plate with the time left. The original shrinks a text of 16 until it fits, hence the parts of 27.
fn time_label(time: String, height: f32, round: bool, color: Color) -> Div {
    let part = height / 27.;
    div().absolute().left_0().right_0().bottom_0().h(u(height)).flex().justify_center().child(
        div().relative().h_full().center().px(u(6. * part)).rounded(u(if round { 4. } else { 0. }))
            .child(div().cover().rounded(u(if round { 4. } else { 0. })).bg(Color::rgb(0xEEEEEE).a(0.9)).border(ua(1.5)).border_color(color))
            .child(div().relative().whitespace_nowrap().text_size(u(16. * part)).line_height(u(height)).font_weight(FontWeight::SEMIBOLD)
                .text_color(theme::BLACK.a(0.85)).child(time)))
}
fn stacks(count: i32, size: f32, round: bool, color: Color) -> Div {
    let natural = (size * 0.6).min(23.6);
    let side = if round { natural } else { natural * 0.85 };
    div().absolute().right(u(if round { -1. } else { 1. })).top(u(-1.)).size(u(side)).center().bg(Color::rgb(0x202020))
        .border(ua(1.5)).border_color(if round { color } else { theme::WHITE.a(0.376) }).when(round, |s| s.rounded_full())
        .child(div().flex_none().whitespace_nowrap().text_size(u(14. * side / 23.6)).line_height(u(side - 3.)).text_color(theme::WHITE.a(0.85)).child(count.to_string()))
}

/// What the mouse shows over an effect (`AbnormalityToolTipControl`): icon, name, number and text.
/// It covers the grey box every tooltip starts with, hence the negative margins.
pub fn tooltip(ab: &Abnormality) -> AnyElement {
    let about = if ab.tooltip.is_empty() { div().child(ab.id.to_string()).into_any_element() } else { tooltip_text(&ab.tooltip) };
    div().max_w(px(500.)).rounded(px(4.)).bg(theme::REVAMP_BACKGROUND).border_1().border_color(theme::REVAMP_BORDER).col()
        .child(div().flex().items_start()
            .child(div().flex_none().mt(px(10.)).ml(px(10.)).mb(px(10.)).size(px(48.)).rounded(px(5.)).border_1().border_color(theme::abnormality(ab.kind))
                .drop_shadow().children(assets::icon_file(&ab.icon).map(|file| img(file).size_full().rounded(px(4.)))))
            .child(div().m(px(10.)).min_w_0().text_color(theme::WHITE).child(div().text_size(px(13.)).child(ab.name.clone()))
                .child(div().text_size(px(10.)).text_color(theme::WHITE.a(0.2)).child(ab.id.to_string()))))
        .child(div().mx(px(10.)).h(px(1.)).bg(theme::WHITE.a(0.125)))
        .child(div().m(px(10.)).text_size(px(11.)).text_color(theme::WHITE.a(0.57)).child(about))
        .into_any_element()
}
/// The coloured text of a tooltip: TCC's `$H_W_GOOD ... $COLOR_END` marks become colours (`TooltipParser`).
pub fn tooltip_text(text: &str) -> AnyElement {
    let mut whole = String::with_capacity(text.len());
    let mut colours = vec![];
    for (piece, tint) in parse_tooltip(text) {
        let start = whole.len();
        whole.push_str(&piece);
        let color = match tint { Tint::Plain => continue, Tint::Good => theme::TOOLTIP_GOOD, Tint::Bad => theme::TOOLTIP_BAD, Tint::Rgb(rgb) => Color::rgb(rgb) };
        colours.push((start..whole.len(), HighlightStyle { color: Some(color.into()), font_weight: Some(FontWeight::SEMIBOLD), ..Default::default() }));
    }
    StyledText::new(whole).with_highlights(colours).into_any_element()
}
