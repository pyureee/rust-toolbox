//! Rolling for loot (`LootDistributionWindow`): the item being handed out, what everyone did, and the list of all items.
use crate::{draw::polygon, frame::*, theme::{self, Color}, ui::*};
use gpui::{prelude::*, *};
use toolbox_tcc::{enums::RareGrade, loot::{self, Bid, Item, Looter, Status}, Tcc, WindowId};

const GREY: Color = Color::rgb(0x999999);
const LIST: (f32, f32) = (240., 540.);
const HEADER: f32 = 40.;
const LINE: f32 = 24.;

pub struct View { list: ScrollHandle }
impl Widget for View {
    const TITLE: &'static str = "Loot distribution";
    const BUTTONS: Buttons = Buttons::NONE;
    fn new(_: WindowId, _: &mut Context<Frame<Self>>) -> Self { Self { list: ScrollHandle::new() } }
    fn render(&mut self, t: &mut Tcc, _: &mut Window, _: &mut Context<Frame<Self>>) -> AnyElement {
        let title = div().row().flex_none().cursor_move().child(div().m(u(6.)).child(icon("Tera", theme::WHITE.a(0.4)).size(u(20.))))
            .child(div().flex_1().ml(u(2.)).text_size(u(14.)).text_color(GREY).child(Self::TITLE))
            .child(icon_button("close", "Close", 25., theme::WHITE).mr(u(4.)).on_click(act(|t| loot::show(t, false))));
        let now = match t.loot.current().zip(t.loot.current) {
            Some((item, at)) => div().flex_1().col().child(current(item, at, t)).child(members(&t.loot.members)),
            None => div().flex_1().center().text_size(u(12.)).text_color(theme::WHITE.a(0.13)).child("No dice rolling in progress."),
        };
        div().p(u(10.)).child(div().col().min_h(u(294.)).rounded(u(5.)).bg(theme::REVAMP_BACKGROUND.a(0.95)).border_1()
            .border_color(theme::REVAMP_BORDER).drop_shadow()
            .child(title)
            .child(div().flex().flex_1()
                .child(div().w(u(290.)).flex_none().col().child(now.mx(u(10.)).mb(u(5.))).child(bottom(t)))
                .when(t.loot.list_open, |s| s.child(self.list(t)))))
            .into_any_element()
    }
    /// The bar moves 5 pixels a second.
    fn animating(&self, t: &Tcc) -> Option<u64> { t.loot.offered_at.map(|_| 100) }
    fn scene(t: &mut Tcc, name: &str) { scene(t, name); }
}
fn dark() -> Div { div().rounded(u(5.)).bg(theme::REVAMP_DARKER_BACKGROUND.a(0.7)) }
/// Name, colour and icon of an item; one that came without telling what it is has none.
fn looks(t: &Tcc, id: u32) -> (String, Color, Color, Div) {
    let Some(item) = t.db.item(id) else { return (if id == 0 { "Unknown item".into() } else {
        format!("Item {id}") }, theme::WHITE, theme::REVAMP_BORDER, div()) };
    (item.name.clone(), theme::grade(item.grade), if item.grade == RareGrade::Common { theme::REVAMP_BORDER } else {
        theme::grade(item.grade) }, game_icon(&item.icon))
}
fn item_icon(size: f32, edge: Color, picture: Div) -> Div {
    div().relative().flex_none().size(u(size)).border_1().border_color(edge).bg(theme::REVAMP_DARKER_BACKGROUND).child(picture.size_full())
        .child(div().absolute().top_0().left_0().size(u(size * 0.24)).child(polygon(&[(0., 0.), (1., 0.), (0., 1.)], edge).size_full()))
}
fn bid_button(id: impl Into<ElementId>, bid: Bid, on: bool, enabled: bool, off: Color) -> Stateful<Div> {
    let (text, chosen) = match bid { Bid::Roll => ("Roll", theme::TCC_GREEN_GRADIENT0), Bid::Pass => ("Pass", theme::TCC_YELLOW_GRADIENT1), Bid::Unset => ("Wait", theme::REVAMP_BORDER) };
    let color = if on { chosen } else { off };
    div().id(id).center().rounded(u(5.)).bg(color).text_color(theme::WHITE).child(text).on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .map(|s| if enabled { s.cursor_pointer().hover(move |s| s.bg(color.mix(theme::WHITE, 0.15))) } else { s.opacity(0.4) })
}
/// The item being handed out, with the time to decide.
fn current(item: &Item, at: usize, t: &Tcc) -> Div {
    let (name, color, edge, picture) = looks(t, item.id);
    let running = item.status == Status::Distributing;
    let left = match t.loot.offered_at { Some(offered) if running => (1. - (t.now - offered) as f32 / 60_000.).clamp(0., 1.), _ => 0. };
    let delay = loot::delay_factor(t).clamp(0., 1.);
    let button = |id: &'static str, bid: Bid| bid_button(id, bid, item.intent == bid, item.can_bid(), theme::REVAMP_BORDER).flex_1().p(u(4.))
        .text_size(u(10.))
        .when(item.can_bid(), |s| s.on_click(act(move |t| loot::choose(t, at, bid))));
    dark().flex_none().p(u(5.)).col()
        .child(div().flex().child(item_icon(42., edge, picture).child(div().absolute().right(u(2.)).bottom_0().text_size(u(12.))
            .font_weight(FontWeight::SEMIBOLD)
                .when(item.amount > 1, |s| s.child(shadowed(item.amount.to_string())))))
            .child(div().flex_1().min_w_0().ml(u(8.)).h(u(42.)).col().justify_between()
                .child(div().text_size(u(12.)).line_height(u(14.)).font_weight(FontWeight::SEMIBOLD).text_color(color).line_clamp(2).child(name))
                .child(div().flex().justify_end().text_size(u(10.)).line_height(u(12.)).text_color(theme::WHITE.a(0.6))
                    .when(running, |s| s.child(format!("{}s", t.loot.time_left))))))
        .child(div().relative().mt(u(5.)).h(u(6.)).bg(theme::WHITE.a(0.13)).child(div().absolute().left_0().top_0().bottom_0().w(relative(left))
            .bg(theme::normal_gradient()))
            // Here the choice is sent by itself. The bar runs backwards.
            .when(delay > 0., |s| s.child(div().absolute().top_0().bottom_0().left(relative(1. - delay)).w(px(1.)).bg(theme::WHITE))))
        .child(div().flex().gap(u(5.)).mt(u(5.)).child(button("roll", Bid::Roll)).child(button("pass", Bid::Pass)))
}
/// What everyone did, in two columns.
fn members(members: &[Looter]) -> Div {
    let one = |member: &Looter| {
        let sign = match member.bid {
            Bid::Unset => icon("Time", theme::WHITE.a(0.33)).size(u(12.)).into_any_element(),
            Bid::Pass => icon("Pass", theme::WHITE.a(0.6)).size(u(12.)).into_any_element(),
            Bid::Roll => div().font_weight(FontWeight::SEMIBOLD).child(member.roll.to_string()).into_any_element(),
        };
        let back: Background = if member.roll == 100 { theme::gradient(135., theme::TCC_YELLOW_GRADIENT0.a(0.7), theme::TCC_YELLOW_GRADIENT1.a(0.7)) }
            else if member.winning { theme::gradient(135., theme::TCC_GREEN_GRADIENT0.a(0.7), theme::TCC_GREEN_GRADIENT1.a(0.7)) } else {
                theme::REVAMP_BORDER.a(0.5).into() };
        div().w(relative(0.5)).p(u(1.)).child(div().row().gap(u(4.)).h(u(22.)).px(u(4.)).rounded(u(3.)).bg(back).border_1()
            .border_color(theme::REVAMP_BORDER.a(0.5))
            .when(member.bid == Bid::Pass, |s| s.opacity(0.4)).text_size(u(11.))
            .child(icon(&format!("Class{}", member.class.name()), theme::WHITE).size(u(12.)))
            .child(div().flex_1().min_w_0().truncate().when(member.is_me, |s| s.font_weight(FontWeight::SEMIBOLD)).child(member.name.clone())).child(sign))
    };
    dark().flex_none().mt(u(10.)).p(u(4.)).min_h(u(26.)).flex().flex_wrap().children(members.iter().map(one))
}
fn bottom(t: &Tcc) -> Div {
    let (count, on) = (t.loot.items_left, t.loot.list_open);
    div().relative().flex_none().h(u(26.)).mx(u(10.)).mb(u(6.)).center().text_size(u(11.)).text_color(theme::WHITE.a(0.33))
        .when(count > 0, |s| s.child(div().flex().gap(u(3.)).child(div().font_weight(FontWeight::SEMIBOLD).text_color(theme::WHITE).child(count.to_string()))
            .child(if count == 1 { "item left" } else { "items left" })))
        .child(div().id("list").absolute().right_0().top(u(4.)).p(u(4.)).rounded(u(3.)).cursor_pointer().bg(if on { theme::DEFENSIVE_STANCE } else {
            theme::WHITE.a(0.07) })
            .hover(move |s| s.bg(if on { theme::DEFENSIVE_STANCE.mix(theme::WHITE, 0.15) } else { theme::WHITE.a(0.15) })).tip("Show items list")
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation()).on_click(act(loot::toggle_list)).child(icon("List", theme::WHITE)
                .size(u(10.))))
}
impl View {
    /// Every item, the stacks of one kind together.
    fn list(&self, t: &Tcc) -> Div {
        let groups = loot::groups(t);
        let needed: f32 = groups.iter().map(|(_, stacks)| HEADER + 6. + LINE * stacks.len() as f32).sum();
        let content = div().col().p(u(5.)).children(groups.iter().map(|(id, stacks)| self.kind(*id, stacks, t)));
        dark().w(u(280.)).flex_none().mr(u(10.)).mb(u(10.)).overflow_hidden()
            .child(scroll("items", &self.list, content).h(u((needed + 10.).clamp(LIST.0, LIST.1))))
    }
    fn kind(&self, id: u32, stacks: &[usize], t: &Tcc) -> Div {
        let (name, color, edge, picture) = looks(t, id);
        let open = stacks.iter().any(|at| t.loot.items[*at].can_bid());
        let all = |bid: Bid| {
            let key = match bid { Bid::Roll => "roll all", Bid::Unset => "wait all", Bid::Pass => "pass all" };
            bid_button((key, id as usize), bid, false, open, theme::REVAMP_BORDER.a(0.)).w(u(30.)).py(u(3.)).text_size(u(8.))
                .when(open, |s| s.on_click(act(move |t| loot::choose_all(t, id, bid))))
        };
        div().flex_none().mb(u(6.)).rounded(u(3.)).overflow_hidden()
            .child(div().row().h(u(HEADER)).px(u(5.)).gap(u(6.)).bg(theme::gradient(90., edge.a(0.25), edge.a(0.02))).child(item_icon(30., edge, picture))
                .child(div().flex_1().min_w_0().text_size(u(10.)).line_height(u(12.)).text_color(color).line_clamp(2).child(name))
                .child(div().flex_none().text_size(u(11.)).text_color(theme::WHITE.a(0.33)).child("all:"))
                .child(div().flex().flex_none().rounded(u(8.)).bg(theme::REVAMP_BORDER).overflow_hidden().child(all(Bid::Roll)).child(all(Bid::Unset))
                    .child(all(Bid::Pass))))
            .children(stacks.iter().map(|at| stack(&t.loot.items[*at], *at)))
    }
}
fn stack(item: &Item, at: usize) -> Div {
    let (tag, color) = match item.status {
        Status::Waiting => ("waiting".into(), theme::REVAMP_BORDER.mix(theme::WHITE, 0.3)), Status::Distributing => ("distributing".into(),
            theme::TCC_YELLOW_GRADIENT0),
        Status::Distributed => (format!("{} {}", item.winner, item.winner_roll),
            theme::TCC_GREEN_GRADIENT1), Status::Discarded => ("discarded".into(), theme::TCC_RED_GRADIENT1),
    };
    let button = |key: &'static str, bid: Bid| bid_button((key, at), bid, item.intent == bid, item.can_bid(), theme::WHITE.a(0.07)).flex_none()
        .w(u(30.)).py(u(2.)).text_size(u(8.))
        .when(item.can_bid(), |s| s.on_click(act(move |t| loot::choose(t, at, bid))));
    div().row().h(u(LINE)).px(u(6.)).gap(u(4.)).border_b_1().border_color(theme::WHITE.a(0.07)).text_size(u(10.))
        .child(div().flex_none().size(u(4.)).rounded_full().bg(color))
        .child(div().flex().flex_none().gap(u(3.)).child(div().text_color(GREY).child("stack of")).child(item.amount.max(1).to_string()))
        .child(div().flex_1().min_w_0().flex().child(div().min_w_0().truncate().px(u(5.)).py(u(1.)).rounded(u(3.)).bg(color.a(0.15)).text_size(u(8.))
            .font_weight(FontWeight::SEMIBOLD).text_color(color).child(tag)))
        .child(button("roll one", Bid::Roll)).child(button("pass one", Bid::Pass))
}

/// Made-up items with real icons.
pub(super) const ITEMS: &[(u32, &str, RareGrade, &str)] = &[
    (88001, "Dark Shard Weapon Design", RareGrade::Heroic, "icon_items.premiumbox_crystalweapon_tex"),
        (88002, "Fullmoon Gemstone", RareGrade::Superior, "icon_items.fullmoon_gemstone_tex"),
    (88003, "Dungeon Reset Scroll: Velik's Sanctuary (Hard)", RareGrade::Rare, "icon_items.dungeonresetscroll_tex"),
        (88004, "Artisan's Potion", RareGrade::Uncommon, "icon_items.artisan_potion_tex"),
    (88005, "Apple Smoothie", RareGrade::Common, "icon_items.applesmoothie_tex"),
];
pub(super) fn add_items(t: &mut Tcc) {
    toolbox_tcc::db::edit(t, |db| for (id, name, grade, icon) in ITEMS {
        db.items.insert(*id, toolbox_tcc::db::Item { id: *id, name: (*name).into(), grade: *grade, exp_id: 0, cooldown: 0, icon: (*icon).into() });
    });
}
fn scene(t: &mut Tcc, name: &str) {
    use toolbox_tcc::Class;
    add_items(t);
    t.loot.time_left = 38;
    t.loot.list_open = name.contains("list");
    if name.contains("empty") { return; }
    let item = |id: u32, amount: u32, status: Status, intent: Bid| {
        let mut item = Item::default();
        (item.id, item.amount, item.status, item.intent, item.sent) = (id, amount, status, intent, status == Status::Distributed);
        (item.winner, item.winner_roll) = ("Elinu".into(), 91);
        item
    };
    t.loot.items = vec![item(88001, 1, Status::Distributed, Bid::Roll), item(88003, 3, Status::Distributing, Bid::Roll),
        item(88002, 5, Status::Waiting, Bid::Pass),
        item(88002, 5, Status::Waiting, Bid::Unset), item(88005, 1, Status::Discarded, Bid::Pass), item(88004, 2, Status::Waiting, Bid::Unset),
            item(0, 1, Status::Waiting, Bid::Unset)];
    (t.loot.current, t.loot.items_left, t.loot.offered_at) = (Some(1), 4, Some(t.now - 21_000));
    let member = |name: &str, class: Class, bid: Bid, roll: i32, winning: bool| Looter { name: name.into(),
        class, bid, roll, winning, is_me: name == "Me", ..Looter::default() };
    t.loot.members = vec![member("Me", Class::Warrior, Bid::Unset, 0, false), member("Elinu", Class::Priest, Bid::Roll, 84, true),
        member("Thrall.Of.Protection", Class::Mystic, Bid::Pass, -1, false),
        member("Boom", Class::Gunner, Bid::Roll, 12, false), member("Wall", Class::Lancer, Bid::Unset, 0, false)];
    if name.contains("hundred") { t.loot.members[3] = member("Boom", Class::Gunner, Bid::Roll, 100, true); t.loot.members[1].winning = false; }
}
