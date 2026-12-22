//! Words that keep listings out of the LFG list (`LfgFilterConfigWindow`).
use crate::{dialog::*, hub, text_field::{TextEvent, TextField}, theme::{self, Color}, ui::*};
use gpui::{prelude::*, *};
use toolbox_tcc::{lfg, Tcc, WindowId};

pub struct View { word: Entity<TextField>, list: ScrollHandle }
impl Dialog for View {
    const TITLE: &'static str = "LFG filter config";
    fn new(_: WindowId, _: &mut Window, cx: &mut Context<Sheet<Self>>) -> Self {
        let word = cx.new(|cx| TextField::new("", cx));
        cx.subscribe(&word, |_, field, event, cx| if let TextEvent::Submit = event {
            let text = field.read(cx).text.clone();
            // As in TCC a word that is already there stays in the box.
            let known = hub::with(cx, |t| { let known = t.settings.lfg_window_settings.blacklisted_words.iter().any(|w| w == text.trim()); lfg::add_word(t, &text); known });
            if !known { field.update(cx, |field, cx| field.set_text(String::new(), cx)); }
        }).detach();
        Self { word, list: ScrollHandle::new() }
    }
    fn shown(&mut self, window: &mut Window, cx: &mut Context<Sheet<Self>>) { let focus = self.word.read(cx).focus.clone(); window.focus(&focus, cx); }
    fn closed(&mut self, cx: &mut Context<Sheet<Self>>) { hub::with(cx, lfg::filter_changed); }
    fn render(&mut self, t: &mut Tcc, _: &mut Window, cx: &mut Context<Sheet<Self>>) -> AnyElement {
        let words = t.settings.lfg_window_settings.blacklisted_words.iter().enumerate().map(|(index, word)| {
            let removed = word.clone();
            div().row().flex_none().m(u(2.)).h(u(22.)).rounded_full().bg(theme::WHITE.a(0.13))
                .child(div().id(index).center().m(u(4.)).size(u(14.)).cursor_pointer().opacity(0.5).hover(|s| s.opacity(1.)).on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(act(move |t| lfg::remove_word(t, &removed))).child(icon("RemoveCircle", theme::WHITE).size(u(14.))))
                .child(div().mr(u(6.)).child(word.clone()))
        });
        div().m(u(10.)).w(u(780.)).h(u(430.)).col().rounded(u(5.)).border_1().border_color(theme::REVAMP_BORDER).bg(theme::REVAMP_BACKGROUND.a(0.95)).drop_shadow()
            .child(div().row().flex_none().h(u(32.)).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, _| this.start_drag()))
                .child(icon("Tera", theme::WHITE.a(0.4)).size(u(20.)).m(u(6.)))
                .child(div().flex_1().mx(u(2.)).text_size(u(16.)).text_color(Color::rgb(0x999999)).child(Self::TITLE))
                .child(icon_button("close", "Close", 22., theme::WHITE).mr(u(5.)).on_click(cx.listener(|this, _, _, cx| this.close(cx)))))
            .child(div().flex_1().min_h_0().col().m(u(10.)).rounded(u(5.)).overflow_hidden().border_1().border_color(theme::REVAMP_BORDER).bg(theme::REVAMP_DARKER_BACKGROUND.a(0.67))
                .child(scroll("words", &self.list, div().flex().flex_wrap().children(words)).flex_1().m(u(4.)))
                .child(div().row().flex_none().h(u(32.)).px(u(5.)).rounded_b(u(5.)).bg(theme::WHITE.a(0.07)).text_color(theme::WHITE.a(0.73))
                    .child(self.word.clone()).child(icon("Pen", theme::WHITE).size(u(15.)).mr(u(5.)))))
            .child(div().flex_none().flex().justify_center().m(u(7.)).text_color(theme::WHITE.a(0.13))
                .child("Write something and press Enter to add it to the filtered expressions list. Changes are saved when closing this window."))
            .into_any_element()
    }
    fn scene(t: &mut Tcc, _: &str) {
        t.settings.lfg_window_settings.blacklisted_words = ["selling", "carry", "wts", "guild recruiting", "boost", "leveling"].map(Into::into).to_vec();
    }
}
