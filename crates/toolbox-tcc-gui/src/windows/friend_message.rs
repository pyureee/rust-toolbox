//! The message that goes with a friend request (`FriendMessageDialog`).
use crate::{dialog::*, hub, text_field::{TextEvent, TextField}, theme::{self, Color}, ui::*};
use gpui::{prelude::*, *};
use toolbox_tcc::{player_menu, Tcc, WindowId};

const MESSAGE: &str = "Friend me?";
pub struct View {
    message: Entity<TextField>,
    /// Who is asked: the player of the menu this was opened from, even if another menu opens meanwhile.
    name: String,
}
impl Dialog for View {
    const TITLE: &'static str = "Friend request";
    fn new(_: WindowId, _: &mut Window, cx: &mut Context<Sheet<Self>>) -> Self {
        let message = cx.new(|cx| { let mut field = TextField::new("", cx); field.set_text(MESSAGE.into(), cx); field });
        cx.subscribe(&message, |this, _, event, cx| match event { TextEvent::Submit => this.send(cx), TextEvent::Cancel => this.close(cx), TextEvent::Changed(_) => {} }).detach();
        Self { message, name: String::new() }
    }
    fn shown(&mut self, window: &mut Window, cx: &mut Context<Sheet<Self>>) {
        self.name.clear();
        self.message.update(cx, |field, cx| field.set_text(MESSAGE.into(), cx));
        let focus = self.message.read(cx).focus.clone();
        window.focus(&focus, cx);
    }
    fn render(&mut self, t: &mut Tcc, _: &mut Window, cx: &mut Context<Sheet<Self>>) -> AnyElement {
        if self.name.is_empty() { self.name = t.player_menu.name.clone(); }
        let button = |id: &'static str| div().id(id).flex_1().center().h(u(30.)).cursor_pointer().text_size(u(14.)).text_color(theme::BLACK.a(0.6))
            .hover(|s| s.bg(theme::BLACK.a(0.07))).active(|s| s.bg(theme::BLACK.a(0.13))).on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation()).child(id);
        div().m(u(10.)).w(u(300.)).p(u(5.)).col().rounded(u(3.)).bg(theme::WHITE).glow(theme::BLACK.a(0.6), 10.)
            .on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, _| this.start_drag()))
            .child(div().row().h(u(30.)).text_size(u(13.)).text_color(Color::rgb(0x777777)).child(format!("Add {} as friend", self.name)))
            .child(div().border_1().border_color(theme::BLACK.a(0.07)).text_size(u(14.)).text_color(Color::rgb(0x333333)).child(self.message.clone()))
            .child(div().flex().mt(u(5.)).child(button("Ok").on_click(cx.listener(|this, _, _, cx| this.send(cx)))).child(button("Cancel").on_click(cx.listener(|this, _, _, cx| this.close(cx)))))
            .into_any_element()
    }
    fn scene(t: &mut Tcc, _: &str) { t.player_menu.name = "Some.Player".into(); }
}
impl Sheet<View> {
    fn send(&mut self, cx: &mut Context<Self>) {
        let (name, message) = (self.dialog.name.clone(), self.dialog.message.read(cx).text.clone());
        hub::with(cx, |t| player_menu::add_friend(t, &name, &message));
        self.close(cx);
    }
}
