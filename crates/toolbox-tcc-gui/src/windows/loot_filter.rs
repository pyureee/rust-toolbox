//! Which items are always rolled or passed (`LootFilterConfigViewModel`; the original has no window for it).
use super::loot;
use crate::{assets, dialog::*, hub, text_field::{TextEvent, TextField}, theme::{self, Color}, ui::*};
use gpui::{prelude::*, *};
use std::{rc::Rc, time::Duration};
use toolbox_tcc::{db::Item, enums::RareGrade, settings::LootWindow, Tcc, WindowId};

const WIDTH: f32 = 560.;
const LIST: f32 = 400.;
const ROW: f32 = 38.;
const FAINT: Color = Color::argb(0x99FF_FFFF);

pub struct View {
    search: Entity<TextField>,
    /// The last thing typed that the list follows; it waits until the typing stops.
    typed: u32,
    /// Only items that are in one of the lists.
    listed: bool,
    /// Items in the list. Unset when it has to be looked up again.
    rows: Option<Rc<Vec<u32>>>,
    language: String,
    list: UniformListScrollHandle,
}
impl Dialog for View {
    const TITLE: &'static str = "Loot filter";
    fn new(_: WindowId, _: &mut Window, cx: &mut Context<Sheet<Self>>) -> Self {
        let search = cx.new(|cx| TextField::new("Search by name or id...", cx));
        cx.subscribe(&search, |this, _, event, cx| if let TextEvent::Changed(_) = event { this.dialog.type_ahead(cx); }).detach();
        Self { search, typed: 0, listed: false, rows: None, language: String::new(), list: UniformListScrollHandle::new() }
    }
    fn closed(&mut self, _: &mut Context<Sheet<Self>>) { self.rows = None; }
    fn render(&mut self, t: &mut Tcc, _: &mut Window, cx: &mut Context<Sheet<Self>>) -> AnyElement {
        if self.language != t.db.language { (self.language, self.rows) = (t.db.language.clone(), None); }
        let rows = self.rows.get_or_insert_with(|| Rc::new(find(t, &self.search.read(cx).text, self.listed))).clone();
        let (s, listed, count) = (&t.settings.loot_distribution_window_settings, self.listed, rows.len());
        let panel = || div().m(u(5.)).rounded(u(8.)).bg(theme::REVAMP_DARKER_BACKGROUND.a(0.5));
        let bar = self.list.0.borrow().base_handle.clone();
        card().w(u(WIDTH)).child(title_bar(Self::TITLE, cx))
            .child(panel().p(u(6.)).row().gap(u(6.)).child(div().flex_1().min_w_0().child(self.search.clone()))
                .child(toggle("listed", "In a list", listed, theme::DEFENSIVE_STANCE).px(u(10.)).tip("Only show items that are in one of the lists")
                    .on_click(cx.listener(|this, _, _, cx| { this.dialog.listed ^= true; this.dialog.refresh(cx); }))))
            .child(panel().relative().h(u(LIST)).overflow_hidden()
                .when(count == 0, |s| s.child(div().cover().center().text_color(theme::WHITE.a(0.33)).child("No items found.")))
                .child(uniform_list("items", count, cx.processor(move |_, range: std::ops::Range<usize>, _, cx| {
                    let tcc = hub::shared(cx);
                    let t = hub::lock(&tcc);
                    range.filter_map(|at| Some(row(t.db.item(*rows.get(at)?)?, at, &t.settings.loot_distribution_window_settings))).collect::<Vec<_>>()
                })).size_full().track_scroll(&self.list))
                .child(scroll_mark(bar)))
            .child(panel().p(u(6.)).col()
                .child(except("roll except", "Roll list holds exceptions", "Items in the roll list are left alone by \"Always roll\", instead of always being rolled.",
                    s.auto_roll_items_blacklist_mode, |s| &mut s.auto_roll_items_blacklist_mode))
                .child(except("pass except", "Pass list holds exceptions", "Items in the pass list are left alone by \"Always pass\", instead of always being passed.",
                    s.auto_pass_items_blacklist_mode, |s| &mut s.auto_pass_items_blacklist_mode)))
            .into_any_element()
    }
    fn scene(t: &mut Tcc, name: &str) {
        loot::add_items(t);
        toolbox_tcc::db::edit(t, |db| for id in 0..30 {
            let (_, name, grade, icon) = loot::ITEMS[id as usize % loot::ITEMS.len()];
            db.items.insert(200 + id, Item { id: 200 + id, name: format!("{name} {id}"), grade, exp_id: 0, cooldown: 0, icon: icon.into() });
        });
        let s = &mut t.settings.loot_distribution_window_settings;
        (s.auto_roll_items, s.auto_pass_items) = (vec![88001, 201], vec![88005, 204]);
        s.auto_pass_items_blacklist_mode = name.contains("except");
    }
}
/// The items that match the text, rare ones first.
fn find(t: &Tcc, text: &str, listed: bool) -> Vec<u32> {
    let (text, s) = (text.trim().to_lowercase(), &t.settings.loot_distribution_window_settings);
    let mut found: Vec<&Item> = t.db.items.values().filter(|item| !item.name.is_empty())
        .filter(|item| !listed || s.auto_roll_items.contains(&item.id) || s.auto_pass_items.contains(&item.id))
        .filter(|item| text.is_empty() || item.name.to_lowercase().contains(&text) || item.id.to_string().contains(&text)).collect();
    found.sort_unstable_by_key(|item| (-item.grade.id(), item.id));
    found.into_iter().map(|item| item.id).collect()
}
/// Put an item into a list or take it out. It can only be in one of them.
fn change(s: &mut LootWindow, item: u32, roll: bool) {
    let (list, other) = if roll { (&mut s.auto_roll_items, &mut s.auto_pass_items) } else { (&mut s.auto_pass_items, &mut s.auto_roll_items) };
    let had = list.contains(&item);
    list.retain(|id| *id != item);
    if !had { list.push(item); other.retain(|id| *id != item); }
}
impl View {
    fn type_ahead(&mut self, cx: &mut Context<Sheet<Self>>) {
        self.typed += 1;
        let typed = self.typed;
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(300)).await;
            let _ = this.update(cx, |this, cx| if this.dialog.typed == typed { this.dialog.refresh(cx); });
        }).detach();
    }
    fn refresh(&mut self, cx: &mut Context<Sheet<Self>>) {
        self.rows = None;
        self.list.scroll_to_item(0, ScrollStrategy::Top);
        cx.notify();
    }
}
fn toggle(id: impl Into<ElementId>, name: &'static str, on: bool, color: Color) -> Stateful<Div> {
    let back = if on { color } else { theme::WHITE.a(0.07) };
    div().id(id).flex_none().center().h(u(24.)).rounded(u(4.)).cursor_pointer().bg(back).hover(move |s| s.bg(back.mix(theme::WHITE, 0.12)))
        .font_weight(FontWeight::SEMIBOLD).text_color(if on { theme::WHITE } else { FAINT }).child(name)
}
fn except(id: &'static str, name: &'static str, about: &'static str, on: bool, field: fn(&mut LootWindow) -> &mut bool) -> Div {
    div().row().gap(u(8.)).p(u(4.))
        .child(switch(id, on, move |on, _, cx| hub::with(cx, |t| t.edit_settings(|s| *field(&mut s.loot_distribution_window_settings) = on))))
        .child(div().flex_1().min_w_0().child(div().text_color(FAINT).child(name)).child(div().text_size(u(10.)).line_height(u(13.))
            .text_color(theme::WHITE.a(0.33)).child(about)))
}
fn row(item: &Item, at: usize, s: &LootWindow) -> AnyElement {
    let (id, color) = (item.id, theme::grade(item.grade));
    let edge = if item.grade == RareGrade::Common { theme::REVAMP_BORDER } else { color };
    let choice = |key: &'static str, name: &'static str, roll: bool, list: &[u32], except: bool, color: Color|
        toggle((key, id as usize), name, list.contains(&id), if except { theme::REVAMP_BORDER } else { color }).w(u(48.))
            .on_click(act(move |t| t.edit_settings(|s| change(&mut s.loot_distribution_window_settings, id, roll))));
    div().h(u(ROW)).w_full().px(u(4.)).pt(u(2.)).child(div().row().h(u(ROW - 2.)).pl(u(4.)).pr(u(10.)).gap(u(6.)).rounded(u(6.))
        .when(at % 2 == 1, |s| s.bg(theme::WHITE.a(0.03)))
        .child(div().flex_none().size(u(28.)).rounded(u(3.)).border_1().border_color(edge).children(assets::icon_file(&item.icon).map(|file| img(file)
            .size_full().rounded(u(2.)))))
        .child(div().flex_1().min_w_0().child(div().line_height(u(15.)).truncate().text_color(color).child(item.name.clone()))
            .child(div().text_size(u(8.)).line_height(u(10.)).text_color(theme::WHITE.a(0.27)).child(id.to_string())))
        .child(choice("roll", "Roll", true, &s.auto_roll_items, s.auto_roll_items_blacklist_mode, theme::TCC_GREEN_GRADIENT0))
        .child(choice("pass", "Pass", false, &s.auto_pass_items, s.auto_pass_items_blacklist_mode, theme::TCC_YELLOW_GRADIENT1))).into_any_element()
}
/// Shows how far the list is scrolled.
fn scroll_mark(handle: ScrollHandle) -> Canvas<()> {
    canvas(|_, _, _| (), move |bounds, _, window, _| {
        let (view, more) = (f32::from(bounds.size.height), f32::from(handle.max_offset().y));
        if more <= 1. { return; }
        let length = (view * view / (view + more)).max(24.);
        let top = (-f32::from(handle.offset().y) / more).clamp(0., 1.) * (view - length);
        let place = Bounds::new(point(bounds.right() - px(5.), bounds.top() + px(top)), size(px(4.), px(length)));
        window.paint_quad(fill(place, theme::WHITE.a(0.25)).corner_radii(px(2.)));
    }).cover()
}

#[cfg(test)]
mod tests {
    use super::{change, find, View};
    use crate::dialog::Dialog;
    #[test]
    fn items_are_found_and_listed() {
        let mut t = toolbox_tcc::testing::tcc();
        View::scene(&mut t, "");
        assert_eq!(find(&t, " GEMSTONE ", false).first(), Some(&201));
        assert_eq!(find(&t, "8800", false), [88001, 88002, 88003, 88004, 88005]);
        assert_eq!(find(&t, "", true), [88001, 201, 204, 88005]);
        let s = &mut t.settings.loot_distribution_window_settings;
        change(s, 201, false);
        assert_eq!((&s.auto_roll_items[..], &s.auto_pass_items[..]), (&[88001][..], &[88005, 204, 201][..]));
        change(s, 201, false);
        assert_eq!(s.auto_pass_items, [88005, 204]);
    }
}
