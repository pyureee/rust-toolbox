//! The items of all characters together (`MergedInventoryWindow`).
use super::dashboard::{self as window, pieces::*};
use crate::{dialog::*, text_field::{TextEvent, TextField}, theme::{self, Color}, ui::*};
use gpui::{prelude::*, *};
use std::{collections::hash_map::DefaultHasher, hash::{Hash, Hasher}, rc::Rc};
use toolbox_tcc::{dashboard::{self, MergedItem}, Tcc, WindowId};

/// Items next to each other.
const ROW: usize = 9;

pub struct View {
    search: Entity<TextField>,
    list: UniformListScrollHandle,
    /// The items with what they were added up from, so that scrolling does not add them up again.
    items: Option<(u64, Rc<Vec<MergedItem>>)>,
}
impl Dialog for View {
    const TITLE: &'static str = "Merged inventory";
    fn new(_: WindowId, _: &mut Window, cx: &mut Context<Sheet<Self>>) -> Self {
        let search = cx.new(|cx| TextField::new("Search...", cx));
        cx.subscribe(&search, |this, _, event, cx| if let TextEvent::Changed(_) = event { this.dialog.list.scroll_to_item(0, ScrollStrategy::Top); cx.notify(); }).detach();
        Self { search, list: UniformListScrollHandle::new(), items: None }
    }
    fn closed(&mut self, _: &mut Context<Sheet<Self>>) { self.items = None; }
    fn render(&mut self, t: &mut Tcc, _: &mut Window, cx: &mut Context<Sheet<Self>>) -> AnyElement {
        let filter = self.search.read(cx).text.trim().to_owned();
        let source = source(t, &filter);
        if self.items.as_ref().is_none_or(|(made_of, _)| *made_of != source) { self.items = Some((source, Rc::new(dashboard::merged_inventory(t, &filter)))); }
        let items = self.items.as_ref().map(|(_, items)| items.clone()).unwrap_or_default();
        let count = items.len();
        card().flex_none().w(u(430.)).h(u(580.)).child(window_title(Self::TITLE, None, cx))
            .child(panel().flex_1().min_h_0().mx(u(10.)).col().overflow_hidden().child(div().flex_1().min_h_0().p(u(5.)).col()
                    .child(long_list("items", count.div_ceil(ROW), &self.list.clone(), cx, move |_, row, t, _| {
                        let row = items.iter().skip(row * ROW).take(ROW);
                        Some(div().flex().h(u(SLOT)).children(row.map(|item| slot(("item", item.id as usize), &t.db, item.id, item.total(), merged_grade(&t.db, item.id)).tip_bare(owners(item.clone()))))
                            .into_any_element())
                    })))
                .child(search(self.search.clone())))
            .child(div().row().flex_none().h(u(20.)).px(u(12.)).justify_end().text_size(u(11.)).text_color(Color::rgb(0x999999)).child(count.to_string()))
            .into_any_element()
    }
    fn scene(t: &mut Tcc, _: &str) { window::scene(t, "") }
}
fn source(t: &Tcc, filter: &str) -> u64 {
    let mut hash = DefaultHasher::new();
    (filter, &t.db.language, t.db.items.len()).hash(&mut hash);
    for c in dashboard::characters(t, false) { (c.id, &c.name).hash(&mut hash); for item in &c.inventory { (item.id, item.amount).hash(&mut hash); } }
    hash.finish()
}
/// Who has how many.
fn owners(item: MergedItem) -> impl Fn(&mut Tcc) -> AnyElement + 'static {
    move |t| {
        let (name, color) = t.db.item(item.id).map_or_else(|| (format!("Unknown item ({})", item.id), theme::WHITE), |i| (i.name.clone(), theme::grade(i.grade)));
        tip_box().px(px(10.)).py(px(6.)).col().child(div().text_size(px(14.)).text_color(color).child(name)).child(separator(pale(2)).my(px(3.)))
            .children(item.owners.iter().map(|(owner, amount)| div().flex().child(div().w(px(120.)).truncate().text_color(Color::rgb(0xAAAAAA)).child(owner.clone())).child(amount.to_string())))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::{source, View};
    use crate::dialog::Dialog;
    #[test]
    fn a_change_of_a_bag_is_noticed() {
        let mut t = toolbox_tcc::testing::tcc();
        View::scene(&mut t, "");
        let before = source(&t, "");
        assert_eq!(before, source(&t, ""));
        t.game.account.characters[0].inventory[0].amount += 1;
        assert_ne!(before, source(&t, ""));
        assert_ne!(source(&t, "gold"), source(&t, ""));
    }
}
