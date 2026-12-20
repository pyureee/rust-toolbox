use gpui::{div, prelude::*, px, rgb, AnyView, Context, Window};
struct Tip {
    message: String,
}
impl Render for Tip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .p_2()
            .max_w(px(420.))
            .rounded_sm()
            .bg(rgb(0x616161))
            .text_color(rgb(0xffffff))
            .font_family("Segoe UI")
            .text_size(px(12.))
            .child(self.message.clone())
    }
}
pub fn text(message: impl Into<String>) -> impl Fn(&mut Window, &mut gpui::App) -> AnyView + Clone {
    let message = message.into();
    move |_, cx| {
        cx.new(|_| Tip {
            message: message.clone(),
        })
        .into()
    }
}
