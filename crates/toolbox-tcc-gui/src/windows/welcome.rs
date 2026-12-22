//! What a new player sees first (`WelcomeWindow`).
use crate::{dialog::*, theme, ui::*};
use gpui::{prelude::*, *};
use toolbox_tcc::{Tcc, UiAction, WindowId};

pub struct View;
impl Dialog for View {
    const TITLE: &'static str = "Welcome";
    fn new(_: WindowId, _: &mut Window, _: &mut Context<Sheet<Self>>) -> Self { Self }
    fn render(&mut self, _: &mut Tcc, _: &mut Window, cx: &mut Context<Sheet<Self>>) -> AnyElement {
        let text = div().w(u(450.)).mx(u(20.)).mt(u(20.)).mb(u(45.)).col().gap(u(16.)).text_color(theme::WHITE.a(0.67))
            .child("TCC is a standalone tool acting as an overlay for TERA.")
            .child(div().row().child("You can open settings by double-clicking the tray icon:").child(img("tcc/tcc_on.ico").size(u(16.)).mx(u(4.))).child("."))
            .child(golden("Make sure you read the wiki at GitHub (link in settings) before asking questions.", &["wiki at GitHub"]))
            .child(golden("If you need further help you can ask in TERA Dps discord or TERA Toolbox discord (links in settings).", &["TERA Dps discord", "TERA Toolbox discord"]));
        let toolbox = div().relative().size(u(58.)).child(img("tcc/ttb.ico").size_full())
            .child(div().cover().bg(theme::gradient(90., theme::REVAMP_DARKER_BACKGROUND, theme::REVAMP_DARKER_BACKGROUND.a(0.))));
        let links = div().col().mr(u(10.)).mt(u(-8.))
            .child(div().text_center().text_size(u(11.)).text_color(theme::WHITE.a(0.2)).child("Quick links"))
            .child(link("wiki", "TCC GitHub wiki", "https://github.com/Foglio1024/Tera-custom-cooldowns/wiki", true, div().p(u(8.)).child(icon("GitHub", theme::WHITE).size(u(42.)))))
            .child(link("discord", "Shinra Meter and TCC Discord", "https://discord.gg/anUXQTp", false, div().p(u(5.)).child(picture("shinrameter.png").size(u(45.)).rounded_full())))
            .child(link("toolbox", "TERA Toolbox Discord", "https://discord.gg/dUNDDtw", false, toolbox));
        div().m(u(15.)).p(u(1.)).rounded(u(5.)).bg(theme::normal_gradient()).glow(theme::BLACK.a(0.6), 15.).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, _| this.start_drag()))
            .child(div().col().rounded(u(4.)).bg(theme::REVAMP_BACKGROUND)
                .child(div().row().mt(u(10.)).ml(u(10.)).mr(u(5.)).child(div().flex_1().text_size(u(24.)).text_color(theme::WHITE.a(0.67)).child("Welcome to TCC"))
                    .child(icon_button("close", "Close", 30., theme::WHITE).on_click(cx.listener(|this, _, _, cx| this.close(cx)))))
                .child(div().relative().flex().items_center().m(u(10.)).rounded(u(5.)).border_1().border_color(theme::REVAMP_BORDER).bg(theme::REVAMP_DARKER_BACKGROUND.a(0.7)).drop_shadow()
                    // A red glow draws the eye to the line about the wiki.
                    .child(div().absolute().left(u(40.)).w(u(380.)).top(u(94.)).h(u(10.)).rounded_full().glow(theme::TCC_RED_GRADIENT0.mix(theme::TCC_RED_GRADIENT1, 0.5).a(0.7), 14.))
                    .child(div().self_start().child(text)).child(links)
                    .child(div().absolute().left(u(20.)).bottom(u(14.)).text_size(u(11.)).text_color(theme::WHITE.a(0.2)).child("This window and quick links can be found in settings."))))
            .into_any_element()
    }
}
/// Text in which some words are golden.
fn golden(text: &'static str, words: &[&str]) -> StyledText {
    let style = HighlightStyle { color: Some(theme::GOLD.into()), font_weight: Some(FontWeight::SEMIBOLD), ..HighlightStyle::default() };
    StyledText::new(text).with_highlights(words.iter().filter_map(|word| text.find(word).map(|at| (at..at + word.len(), style))).collect::<Vec<_>>())
}
fn link(id: &'static str, text: &'static str, url: &'static str, first: bool, picture: Div) -> Stateful<Div> {
    div().id(id).m(u(5.)).p(u(1.)).w(u(160.)).h(u(60.)).rounded(u(5.)).cursor_pointer().bg(if first { theme::yellow_gradient() } else { theme::REVAMP_BORDER.into() }).drop_shadow()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation()).on_click(act(move |t| t.ui(UiAction::OpenUrl(url.into()))))
        .child(div().size_full().row().justify_between().rounded(u(4.)).overflow_hidden().bg(theme::REVAMP_DARKER_BACKGROUND).hover(|s| s.bg(theme::REVAMP_DARKER_BACKGROUND.mix(theme::WHITE, 0.13)))
            .child(div().w(u(82.)).ml(u(8.)).font_weight(FontWeight::SEMIBOLD).child(text)).child(picture))
}
