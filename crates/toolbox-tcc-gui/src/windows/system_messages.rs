//! "Configure system messages" (`SystemMessagesConfigWindow`): which of the game's messages the chat shows, in two lists.
use super::settings::logo_bar;
use crate::{dialog::*, hub, text_field::{TextEvent, TextField}, theme::{self, Color}, ui::*};
use gpui::{prelude::*, *};
use std::rc::Rc;
use toolbox_tcc::{Tcc, WindowId};

/// Messages have one to a few lines; until a row was drawn it counts as this high.
const USUAL_ROW: Pixels = px(42.);
/// One list with its search.
struct Side { hidden: bool, search: Entity<TextField>, rows: Option<Rc<Vec<String>>>, list: ListState, /** The list's width; it guesses heights anew when that changes. */ width: Pixels }
pub struct View { sides: [Side; 2], language: String, excluded: Vec<String> }
impl Dialog for View {
    const TITLE: &'static str = "System messages";
    fn new(_: WindowId, _: &mut Window, cx: &mut Context<Sheet<Self>>) -> Self {
        let sides = [false, true].map(|hidden| {
            let search = cx.new(|cx| TextField::new("", cx));
            cx.subscribe(&search, move |this, _, event, cx| if let TextEvent::Changed(_) = event { this.dialog.sides[hidden as usize].rows = None; cx.notify(); }).detach();
            Side { hidden, search, rows: None, list: ListState::new(0, ListAlignment::Top, px(200.)), width: px(0.) }
        });
        Self { sides, language: String::new(), excluded: vec![] }
    }
    /// The original makes a new window every time: nothing typed, both lists at the top.
    fn shown(&mut self, _: &mut Window, cx: &mut Context<Sheet<Self>>) {
        for side in &mut self.sides {
            side.search.update(cx, |field, cx| field.set_text(String::new(), cx));
            side.rows = None;
            side.list.scroll_to(ListOffset::default());
        }
    }
    fn closed(&mut self, _: &mut Context<Sheet<Self>>) { for side in &mut self.sides { side.rows = None; } }
    /// The width is only known after the first drawing.
    fn animating(&self, _: &Tcc) -> Option<u64> { self.sides.iter().any(|side| side.width != side.list.viewport_bounds().size.width || side.width.is_zero()).then_some(16) }
    fn render(&mut self, t: &mut Tcc, _: &mut Window, cx: &mut Context<Sheet<Self>>) -> AnyElement {
        if self.language != t.db.language || self.excluded != t.settings.user_excluded_sys_msg {
            (self.language, self.excluded) = (t.db.language.clone(), t.settings.user_excluded_sys_msg.clone());
            for side in &mut self.sides { side.rows = None; }
        }
        for side in &mut self.sides {
            let width = side.list.viewport_bounds().size.width;
            if std::mem::replace(&mut side.width, width) == width && side.rows.is_some() { continue; }
            let rows = find(t, side.hidden, &side.search.read(cx).text);
            // Keep the place in the list when one message went to the other side.
            let place = side.list.logical_scroll_top();
            side.list.reset_with_uniform_height(rows.len(), USUAL_ROW);
            if place.item_ix < rows.len() { side.list.scroll_to(place); }
            side.rows = Some(Rc::new(rows));
        }
        div().m(px(5.)).w(u(835.)).h(u(490.)).col().rounded(u(5.)).bg(theme::REVAMP_BACKGROUND).border_1().border_color(theme::REVAMP_BORDER).drop_shadow()
            .child(logo_bar("Configure system messages", cx))
            .child(div().flex().flex_1().min_h_0().px(u(10.)).gap(u(10.)).children(self.sides.iter().map(Side::draw)))
            .child(div().flex().flex_none().justify_center().m(u(10.)).text_color(Color::rgb(0x777788))
                .child(div().mr(u(4.)).font_weight(FontWeight::SEMIBOLD).text_color(Color::rgb(0xAAAABB)).child("Note:")).child("some system messages ignore user settings."))
            .into_any_element()
    }
    fn scene(t: &mut Tcc, name: &str) {
        let count = if name == "many" { 4000 } else { 12 };
        toolbox_tcc::db::edit(t, |db| for at in 0..count {
            let template = match at % 3 {
                0 => format!("Message number {at} about something short."),
                1 => format!("{{ItemName}} number {at} was given to {{PlayerName}}, and because there is a lot to say about that this message needs a second line, or even a third one."),
                _ => format!("<font color='#FF0000'>{{UserName}}</font> did thing {at}."),
            };
            db.messages.insert(format!("SMT_MADE_UP_MESSAGE_{at:04}"), toolbox_tcc::db::SystemMessageData { template, channel: 0 });
        });
        t.settings.user_excluded_sys_msg = (1..count).step_by(4).map(|at| format!("SMT_MADE_UP_MESSAGE_{at:04}")).collect();
    }
}
/// The messages of one side whose text has `text` in it. Hidden ones come in the order they were hidden, the others by name.
fn find(t: &Tcc, hidden: bool, text: &str) -> Vec<String> {
    let (text, excluded) = (text.to_lowercase(), &t.settings.user_excluded_sys_msg);
    let matches = |name: &str| t.db.messages.get(name).is_some_and(|message| text.is_empty() || message.template.to_lowercase().contains(&text));
    if hidden { return excluded.iter().filter(|name| matches(name)).cloned().collect(); }
    let excluded: std::collections::HashSet<&String> = excluded.iter().collect();
    let mut shown: Vec<_> = t.db.messages.keys().filter(|name| !excluded.contains(name) && matches(name)).cloned().collect();
    shown.sort_unstable();
    shown
}
/// `ExcludeMessage`, `RestoreMessage`.
fn hide(t: &mut Tcc, name: &str, hidden: bool) {
    t.edit_settings(|s| {
        s.user_excluded_sys_msg.retain(|other| other != name);
        if hidden { s.user_excluded_sys_msg.push(name.to_owned()); }
    });
    t.save_settings();
}
impl Side {
    fn draw(&self) -> impl IntoElement {
        let (hidden, rows) = (self.hidden, self.rows.clone().unwrap_or_default());
        let title = if hidden { "Hidden messages" } else { "Displayed messages" };
        let draw = move |at: usize, _: &mut Window, cx: &mut App| {
            let Some(name) = rows.get(at) else { return Empty.into_any_element() };
            let tcc = hub::shared(cx);
            let template = hub::lock(&tcc).db.messages.get(name).map(|message| message.template.clone()).unwrap_or_default();
            row(at, name, template, hidden).into_any_element()
        };
        div().id(title).col().flex_1().min_w_0().h_full().rounded(u(5.)).bg(theme::REVAMP_DARKER_BACKGROUND.a(0.7)).border_1().border_color(theme::REVAMP_BORDER)
            .child(div().row().flex_none().h(u(20.)).mx(u(8.)).text_color(Color::rgb(0x888899)).child(title))
            .child(div().relative().flex_1().min_h_0().overflow_hidden().child(list(self.list.clone(), draw).size_full()).child(scroll_bar("bar", self.list.clone())))
            .child(div().row().flex_none().px(u(5.)).py(u(4.)).bg(theme::WHITE.a(0.067)).rounded_b(u(5.)).text_color(theme::WHITE.a(0.73))
                .child(div().flex_1().min_w_0().child(self.search.clone())).child(icon("Search", theme::WHITE).size(u(15.)).mx(u(4.))))

    }
}
fn row(at: usize, name: &str, template: String, hidden: bool) -> impl IntoElement {
    let (opcode, move_it) = (name.to_owned(), name.to_owned());
    div().id(at).w_full().row().pl(u(2.)).pr(u(14.)).py(u(4.)).border_b_1().border_color(Color::argb(0x11DDDDFF))
        .child(div().flex_1().min_w_0().col().px(u(10.)).child(div().w_full().text_color(theme::WHITE).child(template))
            .child(div().truncate().text_size(u(if hidden { 12. } else { 10. })).text_color(Color::rgb(0x666666)).child(opcode)))
        .child(div().id("move").flex_none().center().size(u(24.)).cursor_pointer().opacity(0.5).hover(|s| s.opacity(1.))
            .child(icon("MenuRight", theme::WHITE).size(u(12.)).when(hidden, |arrow| arrow.with_transformation(Transformation::rotate(percentage(0.5)))))
            .tip(if hidden { "Show this message" } else { "Hide this message" }).on_click(act(move |t| hide(t, &move_it, !hidden))))
}

#[cfg(test)]
mod tests {
    use super::{find, hide, Dialog, View};
    use toolbox_tcc::testing;
    #[test]
    fn messages_move_between_the_lists() {
        let mut t = testing::tcc();
        View::scene(&mut t, "");
        t.settings.user_excluded_sys_msg.clear();
        let name = |at| format!("SMT_MADE_UP_MESSAGE_{at:04}");
        assert_eq!((find(&t, false, "").len(), find(&t, true, "").len()), (12, 0));
        hide(&mut t, &name(5), true);
        hide(&mut t, &name(2), true);
        assert_eq!(find(&t, true, ""), [name(5), name(2)], "in the order they were hidden");
        assert!(find(&t, false, "").len() == 10 && !find(&t, false, "").contains(&name(5)));
        hide(&mut t, &name(5), false);
        assert_eq!(t.settings.user_excluded_sys_msg, [name(2)]);
    }
    #[test]
    fn only_the_text_is_searched_and_unknown_names_are_left_out() {
        let mut t = testing::tcc();
        View::scene(&mut t, "");
        t.settings.user_excluded_sys_msg = vec!["SMT_GONE".into()];
        assert!(find(&t, true, "").is_empty());
        assert_eq!(find(&t, false, "NUMBER 3 ABOUT").len(), 1);
        assert!(find(&t, false, "made_up").is_empty(), "names are not looked at");
        hide(&mut t, "SMT_MADE_UP_MESSAGE_0000", true);
        assert_eq!(t.settings.user_excluded_sys_msg[0], "SMT_GONE", "names of another version stay saved");
    }
}
