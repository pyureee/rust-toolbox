//! TCC's settings (`SettingsWindow`): a list of pages at the left, the chosen one at the right. What is changed here takes
//! effect at once and is saved.
mod buffs;
mod character;
mod chat;
mod class;
mod common;
mod cooldowns;
mod debug;
mod discord;
mod group;
mod links;
mod loot;
mod misc;
mod notifications;
mod npc;
mod system;

use crate::{anim::Glide, dialog::*, hub::{self, Hub}, theme::{self, Color}, ui::*};
use common::{Page, Scrolling};
use gpui::{prelude::*, *};
use toolbox_tcc::{actions::UiAction, interop::hotkeys, Action, Tcc, WindowId};
pub use system::apply_priority;

/// Title, icon and content of the pages, in the original's order. Its page for civil unrest is hidden and therefore not here;
/// `UiAction::SettingsPage` counts without it too.
type Draw = fn(&Tcc, &Scrolling) -> Page;
const PAGES: [(&str, &str, Draw); 14] = [
    ("Cooldown window settings", "CooldownIcon", cooldowns::page), ("Character window settings", "CharacterIcon", character::page),
    ("NPC window settings", "NpcIcon", npc::page), ("Buff window settings", "BuffIcon", buffs::page),
    ("Class window settings", "ClassWarrior", class::page), ("Group window settings", "Users", group::page),
    ("Loot window settings", "Loot", loot::page), ("Chat window settings", "ChatMessage", chat::page),
    ("Notification area settings", "Info", notifications::page), ("System settings", "Settings", system::page),
    ("Discord settings", "Discord", discord::page), ("Misc settings", "CheckAll", misc::page),
    ("Debug", "Warning", debug::page), ("Links", "OpenLink", links::page),
];

pub struct View { page: usize, picture: Glide, scrolling: Scrolling }
impl Dialog for View {
    const TITLE: &'static str = "Settings";
    fn new(_: WindowId, _: &mut Window, _: &mut Context<Sheet<Self>>) -> Self { Self { page: 0, picture: Glide::at(1.), scrolling: Scrolling::default() } }
    fn shown(&mut self, window: &mut Window, cx: &mut Context<Sheet<Self>>) {
        window.blur(cx);
        self.open(cx.global_mut::<Hub>().settings_page.take().unwrap_or(self.page));
    }
    fn closed(&mut self, cx: &mut Context<Sheet<Self>>) { hub::with(cx, |t| { hotkeys::pause(t, false); t.save_settings(); }); }
    fn animating(&self, _: &Tcc) -> Option<u64> { self.picture.running().then_some(16) }
    fn render(&mut self, t: &mut Tcc, _: &mut Window, cx: &mut Context<Sheet<Self>>) -> AnyElement {
        if hub::is_fixture(cx) { for action in t.take_actions() { if let Action::Ui(UiAction::SettingsPage(page)) = action { self.page = page; } } }
        let (title, picture, page) = PAGES[self.page];
        let (page, shown) = (page(t, &self.scrolling), self.picture.value());
        let column = |id, scrolling, rows: Vec<AnyElement>| scroll(id, scrolling, div().col().children(rows)).flex_1().h_full().min_w_0();
        let content = div().id(title).relative().flex().flex_1().min_w_0().h_full().rounded(u(5.)).bg(theme::REVAMP_BACKGROUND.a(0.5))
            .child(icon(picture, Color::argb(0x11DDDDFF).a(shown)).absolute().bottom(u(20.)).right(u(20. + 20. * (1. - shown))).size(u(200.)))
            .child(column("left", &self.scrolling.left, page.left)).child(column("right", &self.scrolling.right, page.right));
        // A press anywhere takes the keyboard from the field that had it, which keeps what was typed there.
        div().capture_any_mouse_down(|_, window, cx| window.blur(cx)).m(px(10.)).w(u(916. - 20.)).h(u(637. - 20.)).col().rounded(u(5.)).bg(theme::REVAMP_BACKGROUND.a(0.95))
            .border_1().border_color(theme::REVAMP_BORDER).drop_shadow()
            .child(logo_bar("TCC Settings", cx))
            .child(div().flex().flex_1().min_h_0().m(u(10.)).mt_0().p(u(5.)).rounded(u(5.)).bg(theme::REVAMP_DARKER_BACKGROUND.a(0.95)).border_1().border_color(theme::REVAMP_BORDER)
                .child(div().col().flex_none().w(u(205.)).pr(u(5.)).children(PAGES.iter().enumerate().map(|(at, page)| tab(at, page.0, page.1, at == self.page, cx))))
                .child(content))
            .into_any_element()
    }
    /// The name of the scene is the number of the page.
    fn scene(t: &mut Tcc, name: &str) { common::scene(t, name); }
}
impl View {
    fn open(&mut self, page: usize) {
        if page < PAGES.len() { self.page = page; }
        (self.picture, self.scrolling) = (Glide::at(0.), Scrolling::default());
        self.picture.go(1., 750);
    }
}
fn tab(at: usize, title: &'static str, picture: &str, chosen: bool, cx: &mut Context<Sheet<View>>) -> impl IntoElement {
    let light = |part: f32, from: u32| div().cover().bg(theme::gradient(90., Color::argb(from).a(0.8 * part), Color::argb(0x00DDDDFF)));
    let room = if picture == "ClassWarrior" { 7. } else { 5. };
    div().id(at).relative().row().flex_none().h(u(30.)).pl(u(3.)).pr(u(6.)).cursor_pointer()
        .child(hover_fade("light", 100, move |part| light(if chosen { 0. } else { part }, 0x11DDDDFF)))
        .child(fade("chosen", chosen, 200, move |part| light(part, 0x22DDDDFF)
            .child(div().absolute().left_0().w(u(3.)).h(u(30. * part)).top(u(15. - 15. * part)).bg(theme::DEFENSIVE_STANCE))))
        .child(div().w(u(30.)).flex_none().center().child(icon(picture, theme::WHITE.a(0.6)).size(u(30. - 2. * room))))
        .child(div().flex_1().min_w_0().truncate().text_color(theme::WHITE.a(if chosen { 0.9 } else { 0.5 })).child(title))
        .on_click(cx.listener(move |this, _, _, cx| if this.dialog.page != at { this.dialog.open(at); cx.notify(); }))
}
/// The title with TCC's mark that the settings and their side windows have.
pub(super) fn logo_bar<D: Dialog>(title: &'static str, cx: &mut Context<Sheet<D>>) -> Div {
    div().row().flex_none().h(u(32.)).pr(u(5.)).cursor_move().on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, _| this.start_drag()))
        .child(icon("Tera", theme::WHITE.a(0.4)).m(u(6.)).size(u(20.)))
        .child(div().flex_1().ml(u(2.)).text_size(u(16.)).text_color(Color::rgb(0x999999)).child(title))
        .child(icon_button("close", "Close", 24., theme::WHITE).on_click(cx.listener(|this, _, _, cx| this.close(cx))))
}

#[cfg(test)]
mod tests;
