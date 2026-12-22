//! What the dashboard and the windows around it are built from.
use crate::{assets, dialog::*, draw, hub, theme::{self, Color}, ui::*};
use gpui::{prelude::*, *};
use std::path::PathBuf;
use toolbox_tcc::{dashboard, db::Dungeon, game::Character, text, Db, ItemLevelTier, RareGrade, Tcc};

/// `#2ddf` and `#1ddf`, the original's bluish lines and backs.
pub const LINE: Color = Color::argb(0x22DD_DDFF);
pub const BACK: Color = Color::argb(0x11DD_DDFF);
/// The usual colour of a text (`DefaultTextStyle`).
pub const TEXT: Color = Color::argb(0xCCFF_FFFF);
const BACKGROUND: Color = theme::REVAMP_BACKGROUND;

/// A white of the original written as `#4fff`.
pub fn pale(part: u32) -> Color { Color::argb(part << 28 | part << 24 | 0xFF_FFFF) }
/// The dark box most things sit in (`RevampBorderStyle` with its darker background).
pub fn panel() -> Div { div().rounded(u(5.)).border_1().border_color(theme::REVAMP_BORDER).bg(theme::REVAMP_DARKER_BACKGROUND.a(0.7)).drop_shadow() }
/// TCC's logo, a title and a button to close, on the window's own background.
pub fn window_title<D: Dialog>(title: &'static str, extra: Option<AnyElement>, cx: &mut Context<Sheet<D>>) -> Div {
    div().row().flex_none().w_full().h(u(32.)).cursor_move().on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, _| this.start_drag()))
        .child(icon("Tera", pale(6)).size(u(20.)).m(u(6.)))
        .child(div().flex_1().ml(u(2.)).text_size(u(16.)).text_color(Color::rgb(0x999999)).child(title)).children(extra)
        .child(icon_button("close", "Close", 32., theme::WHITE).opacity(0.9).on_click(cx.listener(|this, _, _, cx| this.close(cx))))
}
/// A thin line across.
pub fn separator(color: Color) -> Div { div().flex_none().w_full().h(px(1.)).bg(color) }
/// `RectangleBarGauge`: a slanted bar, `part` of it filled. As wide as its place unless a width is set.
pub fn gauge(part: f32, height: f32, color: Color) -> Canvas<()> {
    draw::shape(move |bounds, window| {
        let (h, w) = (f32::from(bounds.size.height), f32::from(bounds.size.width));
        let slanted = |width: f32| {
            let at = |x: f32, y: f32| bounds.origin + point(px(x + 0.6 * h - y), px(y));
            [at(0., 0.), at(width, 0.), at(width, h), at(0., h)]
        };
        draw::paint_polygon(window, &slanted(w), Color::argb(0x15CC_CCFF));
        if part > 0. { draw::paint_polygon(window, &slanted(w * part.min(1.)), color); }
    }).h(u(height))
}
/// The colour of an item level (`ItemLevelTierToColorConverter`).
pub fn tier(tier: Option<ItemLevelTier>) -> Color {
    match tier {
        None | Some(ItemLevelTier::Tier0) => theme::ICE_LIGHT, Some(ItemLevelTier::Tier1) => theme::TIER1_DUNGEON, Some(ItemLevelTier::Tier2) => theme::TIER2_DUNGEON,
        Some(ItemLevelTier::Tier3) => theme::TIER3_DUNGEON, Some(ItemLevelTier::Tier4) => theme::TIER4_DUNGEON, Some(ItemLevelTier::Tier5) => theme::TIER5_DUNGEON,
        Some(ItemLevelTier::Tier6) => theme::HP, Some(ItemLevelTier::Tier7) => theme::ASSAULT_STANCE,
    }
}
/// The colour of the runs left (`EntriesToColor`).
pub fn entries(left: i32, max: i32) -> Color { if left == max { theme::GREEN } else if left == 0 { theme::ASSAULT_STANCE } else { theme::TIER3_DUNGEON } }

/// The left part of a character's row: class, level, item level and name (`NameClassCharDataTemplate`). `lit` while the mouse is on something of it.
pub fn character_name(c: &Character, current: bool, lit: bool) -> Stateful<Div> {
    let id = c.id;
    div().id(("character", id as usize)).relative().flex_none().row().w(u(180.)).h(u(30.)).when(lit, |s| s.bg(LINE.a(0.2)))
        .child(div().absolute().left_0().top(u(-1.)).bottom_0().w(u(4.)).bg(theme::class(c.class).a(if current { 1. } else { 0.3 })))
        .child(icon(c.class.svg(), pale(9)).size(u(20.)).ml(u(10.)).mr(u(5.)))
        .child(div().relative().flex_none().h_full().w(u(15.)).text_size(u(9.)).line_height(u(11.))
            .child(div().absolute().top(u(2.)).left_0().right_0().text_center().text_color(pale(5)).child(c.level.to_string()))
            .child(div().absolute().top(u(14.)).left(u(-5.)).right(u(-5.)).text_center().text_color(tier(Some(c.item_level_tier()))).child(format!("{:.0}", c.item_level.floor()))))
        .child(div().id("name").flex_1().min_w_0().ml(u(4.)).truncate().cursor_pointer().text_size(u(14.)).font_weight(FontWeight::THIN).text_color(pale(8))
            .hover(|s| s.text_color(theme::WHITE)).child(c.name.clone())
            .on_mouse_down(MouseButton::Left, press(move |t| dashboard::select_character(t, id))))
}
/// A row of a character, 32 high with its line below; the one in the world is a little lighter.
pub fn character_row(current: bool) -> Div {
    div().relative().row().flex_none().w_full().h(u(32.)).p(u(1.))
        .when(current, |s| s.child(div().absolute().left_0().top_0().bottom_0().w_1_2().bg(theme::gradient(90., theme::WHITE.a(0.08), theme::WHITE.a(0.)))))
        .child(div().absolute().left_0().right_0().bottom_0().h(px(1.)).bg(theme::gradient(90., Color::argb(0x2277_7799), Color::argb(0x0077_7799))))
}

// ---- items
/// How the edge and the corner of an item are coloured: the two windows with items differ a little.
#[derive(Clone, Copy)]
pub struct Grade { pub edge: Color, pub corner: Color }
pub fn grade(db: &Db, item: u32) -> Grade {
    match db.item(item).map_or(RareGrade::Common, |i| i.grade) {
        RareGrade::Common => Grade { edge: theme::REVAMP_BORDER, corner: theme::REVAMP_BORDER },
        other => Grade { edge: theme::grade(other), corner: theme::grade(other) },
    }
}
pub fn merged_grade(db: &Db, item: u32) -> Grade {
    let (edge, corner) = match db.item(item).map_or(RareGrade::Common, |i| i.grade) {
        RareGrade::Common => (theme::REVAMP_BORDER, theme::REVAMP_BORDER), RareGrade::Uncommon => (theme::TCC_GREEN_GRADIENT0, Color::rgb(0x008000)),
        RareGrade::Rare => (theme::TCC_NORMAL_GRADIENT0, Color::rgb(0x1E90FF)), RareGrade::Superior => (theme::TCC_YELLOW_GRADIENT0, Color::rgb(0xFFA500)),
        RareGrade::Heroic => (theme::ITEM_HEROIC, theme::ITEM_HEROIC),
    };
    Grade { edge, corner }
}
/// An item's place in a bag: 40 wide with 2 free around it.
pub const SLOT: f32 = 44.;
pub fn slot(id: impl Into<ElementId>, db: &Db, item: u32, amount: i64, grade: Grade) -> Stateful<Div> {
    let amount = amount.to_string();
    let icon = db.item(item).and_then(|i| assets::icon_file(&i.icon));
    // `Viewbox`: 20 high at most, and never wider than the slot.
    let size = (36. / (amount.len() as f32 * 0.57)).min(15.);
    div().id(id).relative().flex_none().size(u(40.)).m(u(2.))
        .child(div().cover().children(icon.map(|file| img(file).size_full())))
        .child(div().cover().border_1().border_color(grade.edge))
        .child(draw::polygon(&[(0., 0.), (1., 0.), (0., 1.)], grade.corner).absolute().top_0().left_0().size(u(12.)))
        .child(div().absolute().right(u(2.)).bottom(u(1.)).text_size(u(size)).line_height(u(size + 2.)).font_weight(FontWeight::SEMIBOLD).text_color(Color::rgb(0xDDDDDD))
            .child(shadowed(amount)))
}
/// The line to search items with, at the bottom of a panel.
pub fn search(field: Entity<crate::text_field::TextField>) -> Div {
    div().row().flex_none().w_full().bg(BACK).child(div().flex_1().min_w_0().px(u(5.)).py(u(1.)).text_color(pale(11)).child(field))
        .child(icon("Search", pale(9)).size(u(15.)).m(u(4.)))
}
/// Shows how far a list is scrolled.
pub fn scroll_mark(handle: ScrollHandle) -> Canvas<()> {
    canvas(|_, _, _| (), move |bounds, _, window, _| {
        let (view, more) = (f32::from(bounds.size.height), f32::from(handle.max_offset().y));
        if more <= 1. || view <= 0. { return; }
        let length = (view * view / (view + more)).max(24.);
        let top = (-f32::from(handle.offset().y) / more).clamp(0., 1.) * (view - length);
        window.paint_quad(fill(Bounds::new(point(bounds.right() - px(5.), bounds.top() + px(top)), size(px(4.), px(length))), theme::WHITE.a(0.25)).corner_radii(px(2.)));
    }).cover()
}
/// A long list that only makes the rows in sight. `row` gets the locked state.
pub fn long_list<D: Dialog>(id: &'static str, count: usize, handle: &UniformListScrollHandle, cx: &mut Context<Sheet<D>>,
    row: impl Fn(&mut D, usize, &Tcc, &mut Context<Sheet<D>>) -> Option<AnyElement> + 'static) -> Div {
    let bar = handle.0.borrow().base_handle.clone();
    div().relative().flex_1().min_h_0().w_full().overflow_hidden().child(uniform_list(id, count, cx.processor(move |sheet: &mut Sheet<D>, range: std::ops::Range<usize>, _, cx| {
        let tcc = hub::shared(cx);
        let t = hub::lock(&tcc);
        range.filter_map(|at| row(&mut sheet.dialog, at, &t, cx)).collect::<Vec<_>>()
    })).size_full().track_scroll(handle)).child(scroll_mark(bar))
}

// ---- tooltips
pub fn tip_box() -> Div { div().rounded(px(5.)).border_1().border_color(theme::REVAMP_BORDER).bg(BACKGROUND) }
pub struct Line { pub name: &'static str, pub value: i32, pub max: i32, pub color: Color }
impl Line {
    pub fn new(name: &'static str, value: i32, max: i32, color: Color) -> Self { Self { name, value, max, color } }
    pub fn part(&self) -> f32 { text::factor(self.value as f64, self.max as f64) as f32 }
}
/// A character's numbers with a bar under each.
pub fn character_tip(id: u32, about: &'static str, lines: impl Fn(&Character) -> Vec<Line> + 'static) -> impl Fn(&mut Tcc) -> AnyElement + 'static {
    move |t| {
        let Some(c) = t.game.account.character(id) else { return div().into_any_element() };
        tip_box().px(px(10.)).pt(px(5.)).pb(px(10.)).col()
            .child(div().flex().whitespace_nowrap().text_size(px(16.)).font_weight(FontWeight::SEMIBOLD).text_color(pale(4))
                .child(div().text_color(pale(9)).child(c.name.clone())).child(about))
            .child(separator(pale(2)).my(px(2.)))
            .children(lines(c).iter().map(|line| div().mt(px(5.)).mb(px(3.)).child(div().flex().justify_between().text_color(pale(4)).child(line.name)
                .child(div().font_weight(FontWeight::SEMIBOLD).text_color(pale(9)).child(line.value.to_string()))).child(gauge(line.part(), 4., line.color).w_full().mt(px(2.)))))
            .into_any_element()
    }
}
/// The picture of a dungeon, when TCC has it.
pub fn dungeon_tip(id: u32, runs: &'static str, with_cost: bool) -> impl Fn(&mut Tcc) -> AnyElement + 'static {
    move |t| {
        let Some(d) = t.db.dungeon(id) else { return div().into_any_element() };
        let file: Option<PathBuf> = dashboard::dungeon_picture(t, d);
        let word = |text: String, color: Color| div().text_color(color).child(text);
        let line = || div().flex().gap(px(3.)).text_color(pale(4));
        tip_box().px(px(10.)).py(px(5.)).flex()
            .children(file.map(|file| img(file).flex_none().size(px(64.)).mt(px(5.)).mr(px(10.))))
            .child(div().child(div().text_size(px(16.)).font_weight(FontWeight::SEMIBOLD).text_color(pale(9)).child(d.name.clone()))
                .child(line().child("Item level requirement:").child(word(d.item_level.to_string(), tier(dashboard::tier_of(d.item_level)))))
                .child(separator(pale(2)).my(px(4.)))
                .child(line().child(runs).child(word(d.max_entries(t.game.account.is_elite).to_string(), pale(9))).when(with_cost, |s| s.child(format!("({})", d.reset_mode.label()))))
                .when(with_cost, |s| s.child(line().child("Cost:").child(word(d.cost.to_string(), pale(9))))))
            .into_any_element()
    }
}
/// The colour of a dungeon in the table.
pub fn dungeon_color(d: &Dungeon) -> Color { tier(dashboard::tier_of(d.item_level)) }
