//! The letter of TCC's author about the state of the game (`FUBH`).
use crate::{dialog::*, hub, theme, ui::*};
use gpui::{prelude::*, *};
use toolbox_tcc::{Tcc, UiAction, WindowId};

const THREAD: &str = "https://board.tera.gameforge.com/index.php?thread/75979-another-useless-ranting-about-tera-current-state/&postID=923258#post923258";
pub struct View;
impl Dialog for View {
    const TITLE: &'static str = "FUBH";
    fn new(_: WindowId, _: &mut Window, _: &mut Context<Sheet<Self>>) -> Self { Self }
    fn render(&mut self, t: &mut Tcc, _: &mut Window, cx: &mut Context<Sheet<Self>>) -> AnyElement {
        let never = t.settings.dont_show_fubh;
        let part = |text: &'static str| div().w_full().text_center().child(text);
        let thread = div().w_full().flex().justify_center().text_size(u(16.)).font_weight(FontWeight::SEMIBOLD).child("You can find more info about the topic in\u{a0}")
            .child(div().id("thread").font_weight(FontWeight::BOLD).text_color(theme::MAIN).underline().cursor_pointer().on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(act(|t| t.ui(UiAction::OpenUrl(THREAD.into())))).child("this thread")).child(".");
        let last = "I joined those people who stopped spending money on this game and, if things don't get better, I might join the ones who already quit, quitting the development of all my mods aswell.";
        let bold = last.find("quitting the").unwrap_or(last.len());
        let letter = div().flex_1().min_h_0().col().justify_center().gap(u(15.)).px(u(50.)).text_color(theme::WHITE.a(0.87))
            .child(part("Hello, Foglio here (who else?)."))
            .child(div().col()
                .child(part("As you may have noticed, this game has been getting worse and worse with every recent patch."))
                .child(part("Excessive grind, unaddressed game issues, badly implemented systems like Adventure coins, full rng and paywall-locked systems like Relic/Haildom and Partners (just to mention some)."))
                .child(part("Current TERA state is pretty bad and, as latest KTera patches show, there seems to be no improvements coming soon.")))
            .child(part("This is why many people stopped making ingame purchases and/or are canceling their monthly subscription."))
            .child(thread)
            .child(div().w_full().text_center().child(StyledText::new(last).with_highlights([(bold..last.len(), HighlightStyle { font_weight: Some(FontWeight::BOLD), ..HighlightStyle::default() })])))
            .child(part("I thought the best I could do to help the community would be to add this message here, so that hopefully more people will put pressure on the developer for actual changes, since I've been playing this game for 6 years and it's really sad to see what it has become."))
            .child(part("This message will be displayed at every server login.").text_color(theme::WHITE.a(0.33)));
        // A click anywhere closes it, so the check box keeps its own clicks.
        card().flex_none().w(u(780.)).h(u(430.)).cursor_pointer().on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| { this.close(cx); hub::with(cx, |t| t.save_settings()); }))
            .child(letter)
            .child(div().relative().flex_none().h(u(35.)).center().text_color(theme::WHITE.a(0.13)).child(if never { "Click to close this window" } else { "Click to temporarily close this window" })
                .child(div().absolute().right(u(7.)).top_0().bottom_0().row().gap(u(12.)).text_color(theme::WHITE.a(0.78)).child("Don't show again")
                    .child(check_box("never", never, 18., |on, _, cx| hub::with(cx, |t| { t.edit_settings(|s| s.dont_show_fubh = on); t.touch(WindowId::Fubh); })))))
            .into_any_element()
    }
}
