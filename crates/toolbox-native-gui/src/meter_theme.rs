//! Shared colors and small widgets for the Shinra Meter windows.
//! The palette matches the launcher, so both apps read as one product.
//! Player colors, metric colors and the window background stay user settings.
use gpui::{div, prelude::*, px, rgb, rgba, svg};

pub const INK: u32 = 0xf4f6f9;
pub const MUTED: u32 = 0xc3cbd6;
pub const FAINT: u32 = 0x9aa4b1;
pub const ACCENT: u32 = 0xf4a479;
pub const ON_ACCENT: u32 = 0x2b180d;
pub const GOOD: u32 = 0x6cdda6;
pub const WARN: u32 = 0xefcb91;
pub const BAD: u32 = 0xff9eaa;
/// Opaque surface for windows that are regular dialogs, such as settings.
pub const SURFACE: u32 = 0x121519;

/// An RGB color (0xRRGGBB) at the given opacity.
pub fn alpha(color: u32, opacity: f32) -> gpui::Rgba {
    rgba(color << 8 | (opacity.clamp(0., 1.) * 255.).round() as u32)
}

/// A line icon from the launcher set (close, chevron-down, warning…).
pub fn glyph(name: &str, size: f32, tint: u32) -> gpui::Svg {
    svg()
        .path(format!("launcher/{name}.svg"))
        .size(px(size))
        .flex_shrink_0()
        .text_color(rgb(tint))
}

/// The visual part of an on/off switch.
pub fn switch(on: bool, s: f32) -> gpui::Div {
    div()
        .w(px(36. * s))
        .h(px(20. * s))
        .flex_shrink_0()
        .px(px(3. * s))
        .flex()
        .items_center()
        .rounded_full()
        .when(on, |track| track.justify_end())
        .bg(if on { alpha(ACCENT, 1.) } else { alpha(0xced5df, 0.35) })
        .child(
            div()
                .size(px(14. * s))
                .rounded_full()
                .bg(rgb(if on { ON_ACCENT } else { INK })),
        )
}

/// A square, borderless icon button with a soft hover.
pub fn icon_button(id: impl Into<gpui::ElementId>, s: f32) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .size(px(30. * s))
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(7. * s))
        .cursor_pointer()
        .hover(|style| style.bg(alpha(0xffffff, 0.1)))
}

/// The close button in a window's title bar.
pub fn close_button(id: impl Into<gpui::ElementId>, s: f32) -> gpui::Stateful<gpui::Div> {
    icon_button(id, s).child(glyph("close", 15. * s, MUTED))
}

/// A small rounded label, such as "Upload" or "Enraged · 28 s".
pub fn chip(fill: gpui::Rgba, ink: u32, s: f32) -> gpui::Div {
    div()
        .h(px(22. * s))
        .px(px(8. * s))
        .flex()
        .flex_shrink_0()
        .items_center()
        .gap(px(5. * s))
        .rounded_full()
        .bg(fill)
        .text_size(px(12. * s))
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .text_color(rgb(ink))
}

/// A text button tinted with the accent color.
pub fn accent_button(id: impl Into<gpui::ElementId>, s: f32) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .h(px(30. * s))
        .px(px(10. * s))
        .flex()
        .flex_shrink_0()
        .items_center()
        .justify_center()
        .gap(px(6. * s))
        .rounded(px(7. * s))
        .cursor_pointer()
        .text_size(px(12.5 * s))
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .text_color(rgb(ACCENT))
        .bg(alpha(ACCENT, 0.12))
        .hover(|style| style.bg(alpha(ACCENT, 0.22)))
}

/// A quiet text button with a hairline border.
pub fn quiet_button(id: impl Into<gpui::ElementId>, s: f32) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .h(px(32. * s))
        .px(px(12. * s))
        .flex()
        .flex_shrink_0()
        .items_center()
        .justify_center()
        .gap(px(7. * s))
        .rounded(px(8. * s))
        .cursor_pointer()
        .border_1()
        .border_color(alpha(0xffffff, 0.12))
        .bg(alpha(0xffffff, 0.06))
        .text_size(px(13. * s))
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .text_color(rgb(INK))
        .hover(|style| style.bg(alpha(ACCENT, 0.16)).border_color(alpha(ACCENT, 0.6)))
}

/// The one filled button of a window, such as Save.
pub fn primary_button(id: impl Into<gpui::ElementId>, s: f32) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .h(px(34. * s))
        .px(px(16. * s))
        .flex()
        .flex_shrink_0()
        .items_center()
        .justify_center()
        .gap(px(7. * s))
        .rounded(px(8. * s))
        .cursor_pointer()
        .bg(rgb(ACCENT))
        .text_size(px(13. * s))
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .text_color(rgb(ON_ACCENT))
        .hover(|style| style.bg(rgb(0xf7b994)))
}

/// One option of a segmented control.
pub fn segment(
    id: impl Into<gpui::ElementId>,
    selected: bool,
    s: f32,
) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .flex_shrink_0()
        .h(px(28. * s))
        .px(px(10. * s))
        .flex()
        .items_center()
        .justify_center()
        .gap(px(6. * s))
        .rounded(px(7. * s))
        .cursor_pointer()
        .text_size(px(12.5 * s))
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .text_color(rgb(if selected { INK } else { MUTED }))
        .when(selected, |d| d.bg(alpha(ACCENT, 0.2)))
        .when(!selected, |d| d.hover(|style| style.bg(alpha(0xffffff, 0.06))))
}

/// The frame around a row of segments.
pub fn segments(s: f32) -> gpui::Div {
    div()
        .flex()
        .flex_shrink_0()
        .p(px(3. * s))
        .gap(px(2. * s))
        .rounded(px(10. * s))
        .border_1()
        .border_color(alpha(0xffffff, 0.12))
}

/// A muted section label, such as "Behavior".
pub fn group_label(text: &'static str, s: f32) -> gpui::Div {
    div()
        .text_size(px(12. * s))
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .text_color(rgb(FAINT))
        .child(text)
}

/// The outlined box around a text input.
pub fn field_box(s: f32) -> gpui::Div {
    div()
        .h(px(32. * s))
        .min_w_0()
        .overflow_hidden()
        .px(px(10. * s))
        .flex()
        .items_center()
        .rounded(px(7. * s))
        .border_1()
        .border_color(alpha(0xffffff, 0.12))
        .bg(alpha(0xffffff, 0.03))
}

/// A window's own title bar: drag to move, with a close button on the right.
pub fn title_bar(
    close_id: &'static str,
    title: impl Into<gpui::SharedString>,
    s: f32,
) -> gpui::Div {
    div()
        .h(px(40. * s))
        .flex_shrink_0()
        .pl(px(14. * s))
        .pr(px(6. * s))
        .flex()
        .items_center()
        .gap(px(10. * s))
        .border_b_1()
        .border_color(alpha(0xffffff, 0.08))
        .on_mouse_down(gpui::MouseButton::Left, |_, window, _| {
            let _ = crate::meter_window::start_drag(window);
        })
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_size(px(13. * s))
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(rgb(INK))
                .child(title.into()),
        )
        .child(
            close_button(close_id, s)
                .size(px(32. * s))
                .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(|_, window, _| window.remove_window()),
        )
}
