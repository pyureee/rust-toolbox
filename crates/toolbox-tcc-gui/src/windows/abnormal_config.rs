//! "Configure effects" (`AbnormalityConfigWindow`): which effects show on the player and on the group, for which class, which are
//! favourites and which are put away until the mouse comes. One window for the player and the group, as in the original.
use crate::{assets, dialog::*, hub, parts::abnormality::tooltip_text, text_field::{TextEvent, TextField}, theme::{self, Color}, ui::*};
use gpui::{prelude::*, *};
use std::{cell::Cell, rc::Rc, time::{Duration, Instant}};
use toolbox_tcc::{buffs, settings::{AbnormalityLists, AbnormalitySettings}, Abnormality, AbnormalityType, Class, Tcc, WindowId};

const ORANGE: Color = Color::rgb(0xFFA500);
const ROW: f32 = 36.;
/// The whole window without the space around it; the list is 1 : 0.8 to the details.
const SIZE: (f32, f32) = (990., 634.);
const DETAILS: f32 = 435.;

/// The switches under "Filter by".
#[derive(Clone, Copy, Default, PartialEq)]
struct Filter { favorite: bool, own_white: bool, group_white: bool, own_collapsible: bool, group_collapsible: bool }
pub struct View {
    search: Entity<TextField>,
    /// The last thing typed that the list follows; it waits for half a second without typing.
    typed: u32,
    filter: Filter,
    menu: bool,
    menu_closed: Option<Instant>,
    /// Ids in the list. Unset when it has to be looked up again.
    rows: Option<Rc<Vec<u32>>>,
    language: String,
    selected: Option<u32>,
    list: UniformListScrollHandle,
    text: ScrollHandle,
}
impl Dialog for View {
    const TITLE: &'static str = "Configure effects";
    fn new(_: WindowId, _: &mut Window, cx: &mut Context<Sheet<Self>>) -> Self {
        let search = cx.new(|cx| TextField::new("Search by name or id...", cx));
        cx.subscribe(&search, |this, _, event, cx| if let TextEvent::Changed(_) = event { this.dialog.type_ahead(cx); }).detach();
        Self { search, typed: 0, filter: Filter::default(), menu: false, menu_closed: None, rows: None, language: String::new(), selected: None,
            list: UniformListScrollHandle::new(), text: ScrollHandle::new() }
    }
    /// The original makes a new window every time: nothing typed, nothing filtered.
    fn shown(&mut self, _: &mut Window, cx: &mut Context<Sheet<Self>>) {
        self.search.update(cx, |field, cx| field.set_text(String::new(), cx));
        (self.filter, self.menu, self.rows, self.selected) = (Filter::default(), false, None, None);
        self.list.scroll_to_item(0, ScrollStrategy::Top);
    }
    fn closed(&mut self, _: &mut Context<Sheet<Self>>) { self.rows = None; }
    fn render(&mut self, t: &mut Tcc, _: &mut Window, cx: &mut Context<Sheet<Self>>) -> AnyElement {
        if self.language != t.db.language { (self.language, self.rows) = (t.db.language.clone(), None); }
        let rows = self.rows.get_or_insert_with(|| Rc::new(find(t, &self.search.read(cx).text, self.filter))).clone();
        if hub::is_fixture(cx) && self.selected.is_none() { self.selected = rows.first().copied(); }
        let panel = || div().m(u(5.)).rounded(u(8.)).bg(theme::REVAMP_DARKER_BACKGROUND.a(0.5));
        let column = |s: Div, right: bool| if right { s.w(u(DETAILS)).flex_none() } else { s.flex_1().min_w_0() };
        let details = self.selected.and_then(|id| t.db.abnormality(id)).map(|ab| self.details(ab, &t.settings.abnormality_settings));
        div().m(px(10.)).w(u(SIZE.0 - 10.)).h(u(SIZE.1 - 10.)).col().rounded(u(5.)).bg(theme::REVAMP_BACKGROUND.a(0.98)).border_1().border_color(theme::REVAMP_BORDER).drop_shadow().p(u(5.))
            .child(div().row().flex_none().h(u(32.)).px(u(5.)).cursor_move().on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, _| this.start_drag()))
                .child(div().m(u(6.)).child(icon("Tera", theme::WHITE.a(0.4)).size(u(20.))))
                .child(div().flex_1().ml(u(2.)).text_size(u(15.)).text_color(Color::rgb(0x999999)).child(Self::TITLE))
                .child(icon_button("close", "Close", 22., theme::WHITE).on_click(cx.listener(|this, _, _, cx| this.close(cx)))))
            .child(div().flex().flex_1().min_h_0()
                .child(column(panel(), false).relative().overflow_hidden().child(uniform_list("effects", rows.len(), cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
                    let tcc = hub::shared(cx);
                    let t = hub::lock(&tcc);
                    let selected = this.dialog.selected;
                    range.filter_map(|at| { let ab = t.db.abnormality(*rows.get(at)?)?; Some(row(ab, at, selected == Some(ab.id), cx)) }).collect::<Vec<_>>()
                })).size_full().track_scroll(&self.list)).child(scroll_bar(self.list.0.borrow().base_handle.clone())))
                .child(column(panel(), true).children(details)))
            .child(div().flex().flex_none()
                .child(column(panel(), false).p(u(4.)).row().child(div().flex_1().min_w_0().mx(u(4.)).text_color(theme::WHITE.a(0.73)).child(self.search.clone())).child(self.filter_button(cx)))
                .child(column(panel(), true).px(u(5.)).py(u(4.)).row()
                    .child(div().mx(u(4.)).flex_none().text_color(theme::WHITE.a(0.6)).child("Show all effects:"))
                    .child(div().flex_1().mx(u(5.)).child(show_all("own", "User", "on yourself", t.settings.abnormality_settings.own.show_all, |s| &mut s.own)))
                    .child(div().flex_1().child(show_all("group", "Users", "on group members", t.settings.abnormality_settings.group.show_all, |s| &mut s.group)))
                    .child(div().id("warning").ml(u(7.)).mr(u(4.)).tip("WARNING: showing all effects will affect TCC performance.").child(icon("WarningRounded", theme::WHITE.a(0.33)).size(u(16.))))))
            .into_any_element()
    }
    fn scene(t: &mut Tcc, name: &str) {
        toolbox_tcc::db::edit(t, |db| for at in 0..400 {
            let mut ab = (*super::buffs::scene::effect(at, 0).abnormality).clone();
            ab.id += at as u32 / 8;
            db.abnormalities.insert(ab.id, ab.into());
        });
        let s = &mut t.settings.abnormality_settings;
        s.own.collapsible.push(47);
        for class in [Class::Warrior, Class::Priest, Class::Common] { s.own.list_mut(class).push(47); }
        (s.own.show_all, s.group.show_all) = (name.contains("all"), name.contains("all"));
    }
}
/// `UpdateFilter`: the effects worth showing that match the text and every switch that is on.
fn find(t: &Tcc, text: &str, filter: Filter) -> Vec<u32> {
    let (text, s) = (text.trim().to_lowercase(), &t.settings.abnormality_settings);
    let white = |lists: &AbnormalityLists, id: u32| lists.whitelist.values().any(|ids| ids.contains(&id));
    let mut found: Vec<u32> = t.db.abnormalities.values().filter(|ab| ab.can_show())
        .filter(|ab| (!filter.favorite || ab.kind == AbnormalityType::Special) && (!filter.own_white || white(&s.own, ab.id)) && (!filter.group_white || white(&s.group, ab.id))
            && (!filter.own_collapsible || s.own.can_collapse(ab.id)) && (!filter.group_collapsible || s.group.can_collapse(ab.id)))
        .filter(|ab| text.is_empty() || ab.name.to_lowercase().contains(&text) || ab.id.to_string().contains(&text))
        .map(|ab| ab.id).collect();
    found.sort_unstable();
    found
}
impl View {
    fn type_ahead(&mut self, cx: &mut Context<Sheet<Self>>) {
        self.typed += 1;
        let typed = self.typed;
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(500)).await;
            let _ = this.update(cx, |this, cx| if this.dialog.typed == typed { this.dialog.refresh(cx); });
        }).detach();
    }
    fn refresh(&mut self, cx: &mut Context<Sheet<Self>>) { self.rows = None; cx.notify(); }

    fn filter_button(&self, cx: &mut Context<Sheet<Self>>) -> Div {
        let on = self.filter != Filter::default();
        div().relative().flex_none().child(div().id("filter").p(u(6.)).rounded(u(4.)).cursor_pointer().when(on, |s| s.bg(theme::DEFENSIVE_STANCE)).hover(|s| s.bg(theme::WHITE.a(0.07)))
            .on_click(cx.listener(|this, _, _, cx| {
                // The press that closed the menu ends here too: it must not open it again.
                let view = &mut this.dialog;
                view.menu = !view.menu && view.menu_closed.is_none_or(|at| at.elapsed() > Duration::from_millis(400));
                cx.notify();
            }))
            .child(icon("FilterListRounded", if on { theme::WHITE } else { theme::WHITE.a(0.6) }).size(u(12.))))
            .when(self.menu, |s| s.child(deferred(self.filter_menu(cx)).with_priority(5)))
    }
    fn filter_menu(&self, cx: &mut Context<Sheet<Self>>) -> impl IntoElement {
        let switch = |id: &'static str, picture: &str, on: bool, field: fn(&mut Filter) -> &mut bool| toggle(id, on, theme::WHITE.a(0.07), 4.).size(u(24.)).ml(u(4.)).center()
            .child(icon(picture, if on { theme::WHITE } else { theme::WHITE.a(0.6) }).size(u(if picture == "Users" { 14. } else { 12. })))
            .on_click(cx.listener(move |this, _, _, cx| { let on = field(&mut this.dialog.filter); *on = !*on; this.dialog.refresh(cx); }));
        let f = &self.filter;
        let line = |name: &'static str| div().row().ml(u(29.)).mt(u(4.)).whitespace_nowrap().text_color(theme::WHITE.a(0.6)).child(div().flex_1().mr(u(4.)).child(name));
        let content = div().id("menu").occlude().absolute().bottom(u(38.)).right(u(-4.)).p(u(8.)).rounded(u(8.)).bg(theme::REVAMP_BACKGROUND).glow(theme::BLACK.a(0.4), 15.)
            .child(div().row().mb(u(4.)).child(div().w(u(24.)).center().child(icon("FilterListRounded", theme::WHITE).size(u(14.)))).child(div().mx(u(5.)).child("Filter by")))
            .child(line("favorite").child(switch("favorite", "Star", f.favorite, |f| &mut f.favorite)))
            .child(line("whitelisted").child(switch("own white", "User", f.own_white, |f| &mut f.own_white)).child(switch("group white", "Users", f.group_white, |f| &mut f.group_white)))
            .child(line("collapsible").child(switch("own away", "User", f.own_collapsible, |f| &mut f.own_collapsible)).child(switch("group away", "Users", f.group_collapsible, |f| &mut f.group_collapsible)));
        content.on_mouse_down_out(cx.listener(|this, _, _, cx| { (this.dialog.menu, this.dialog.menu_closed) = (false, Some(Instant::now())); cx.notify(); }))
    }

    /// `AbnormalityDetailsTemplate`: everything about the chosen effect.
    fn details(&self, ab: &Abnormality, s: &AbnormalitySettings) -> Div {
        let id = ab.id;
        let favorite = ab.kind == AbnormalityType::Special;
        let can_be_favorite = buffs::can_be_favorite(ab);
        let block = || div().flex().mx(u(8.)).mb(u(4.)).px(u(10.)).py(u(5.)).rounded(u(6.)).bg(theme::WHITE.a(0.03));
        let title = |name: &'static str| div().font_weight(FontWeight::SEMIBOLD).text_color(theme::WHITE.a(0.6)).child(name);
        let about = |text: &'static str| div().text_size(u(11.)).line_height(u(14.)).text_color(theme::WHITE.a(0.33)).child(text);
        let sign = |name: &str, color: Color| div().flex_none().mt(u(3.)).mr(u(7.)).child(icon(name, color).size(u(14.)));
        let body = || div().flex_1().min_w_0();
        div().col().min_h_0()
            .child(div().flex().child(picture_of(ab, 42., 8.).ml(u(10.)).mt(u(10.)).mr(u(6.))).child(div().flex_1().min_w_0()
                .child(div().mx(u(5.)).mt(u(10.)).text_size(u(14.)).font_weight(FontWeight::SEMIBOLD).text_color(theme::WHITE.a(0.6)).child(ab.name.clone())
                    .child(div().text_size(u(9.)).text_color(theme::WHITE.a(0.2)).child(id.to_string())))
                .child(scroll("about", &self.text, div().ml(u(5.)).mr(u(10.)).text_color(theme::WHITE.a(0.6)).child(tooltip_text(&ab.tooltip))).h(u(85.)))))
            .child(div().mx(u(8.)).mt(u(5.)).mb(u(6.)).h(px(1.)).flex_none().bg(theme::WHITE.a(0.07)))
            .child(block().id("favorite").when(can_be_favorite, |s| s.cursor_pointer().hover(|s| s.bg(theme::WHITE.a(0.09))).on_click(act(move |t| buffs::toggle_favorite(t, id))))
                .child(sign("Star", if favorite { ORANGE } else { Color::rgb(0x666666) }))
                .child(body().child(title("Mark as favorite"))
                    .child(about("Buffs marked as favorite will be displayed with a yellow border and will always be at the beginning of the buff list."))
                    .child(about("Debuffs cannot be marked as favorite."))))
            .child(block().child(sign("CollapsibleAbnormality", theme::WHITE)).child(body().child(title("Mark as collapsible"))
                .child(div().flex().gap(u(6.)).my(u(5.))
                    .child(collapsible("own away", "User", "for yourself", id, s.own.can_collapse(id), |s| &mut s.own))
                    .child(collapsible("group away", "Users", "for group members", id, s.group.can_collapse(id), |s| &mut s.group)))
                .child(about("Effects marked as collapsible will not be displayed until you pass your mouse over the effects bars."))))
            .child(block().child(sign("Whitelist", theme::WHITE)).child(body().child(title("Whitelist"))
                .child(about("When the 'Show all effects' settings are disabled, only whitelisted effects will be displayed. When updating this setting, previously untracked effects will not be displayed until they're refreshed in game."))
                .child(div().flex().mt(u(10.))
                    .child(whitelist("own", "User", "Self whitelist", ["Enabling a class icon in self whitelist means that this effect will be displayed when ", "you", " receive it while playing that specific class."],
                        ab, &s.own, s.own.show_all.then_some(UNFILTERED), |s| &mut s.own))
                    .child(div().flex_none().mx(u(9.5)).w(px(1.)).bg(theme::WHITE.a(0.13)))
                    .child(whitelist("group", "Users", "Group whitelist", ["Enabling a class icon in group whitelist means that this effect will be displayed when ", "the group member receiving it", " is playing that specific class."],
                        ab, &s.group, if s.group.show_all { Some(UNFILTERED) } else if !can_be_favorite { Some("Whitelist doesn't apply to debuffs on group members") } else { None }, |s| &mut s.group)))))
    }
}
const UNFILTERED: &str = "Whitelist is disabled because effects are not being filtered";
/// Which of the two lists a switch changes.
type Lists = fn(&mut AbnormalitySettings) -> &mut AbnormalityLists;

/// A `ToggleButton`: blue while on.
fn toggle(id: impl Into<ElementId>, on: bool, off: Color, corner: f32) -> Stateful<Div> {
    div().id(id).flex_none().cursor_pointer().rounded(u(corner)).bg(if on { theme::DEFENSIVE_STANCE } else { off })
        .hover(move |s| s.bg(if on { theme::DEFENSIVE_STANCE.mix(theme::WHITE, 0.07) } else { theme::WHITE.a(0.13) }))
}
fn set(ids: &mut Vec<u32>, id: u32, on: bool) { ids.retain(|other| *other != id); if on { ids.push(id); } }
fn show_all(id: &'static str, picture: &str, name: &'static str, on: bool, lists: Lists) -> Stateful<Div> {
    let color = if on { theme::WHITE } else { theme::WHITE.a(0.6) };
    toggle(id, on, theme::WHITE.a(0.07), 6.).w_full().h(u(24.)).center().gap(u(5.)).font_weight(FontWeight::SEMIBOLD).whitespace_nowrap().text_color(color)
        .child(icon(picture, color).size(u(12.))).child(name).on_click(act(move |t| t.edit_settings(|s| { let list = lists(&mut s.abnormality_settings); list.show_all = !list.show_all; })))
}
fn collapsible(id: &'static str, picture: &str, name: &'static str, effect: u32, on: bool, lists: Lists) -> Stateful<Div> {
    toggle(id, on, theme::WHITE.a(0.03), 4.).flex_1().px(u(10.)).py(u(7.)).row().font_weight(FontWeight::SEMIBOLD).whitespace_nowrap().text_color(if on { theme::WHITE } else { theme::WHITE.a(0.6) })
        .child(div().w(u(16.)).flex_none().center().child(icon(picture, if on { theme::WHITE } else { theme::WHITE.a(0.33) }).size(u(if picture == "User" { 12. } else { 16. }))))
        .child(div().px(u(8.)).child(name)).on_click(act(move |t| t.edit_settings(|s| set(&mut lists(&mut s.abnormality_settings).collapsible, effect, !on))))
}
/// One of the two whitelists: a switch per class, or why it doesn't count now.
fn whitelist(id: &'static str, picture: &str, name: &'static str, about: [&'static str; 3], ab: &Abnormality, now: &AbnormalityLists, off: Option<&'static str>, lists: Lists) -> Div {
    let (start, effect) = (about[0].len(), ab.id);
    let bold = HighlightStyle { color: Some(theme::WHITE.a(0.6).into()), font_weight: Some(FontWeight::SEMIBOLD), ..Default::default() };
    let class_switch = |class: Class| {
        let on = now.list(class).contains(&effect);
        let color = if on { theme::class(class) } else { theme::WHITE.a(0.33).a(0.3) };
        let name = SharedString::from(format!("{id} {}", class.name()));
        div().id(name.clone()).group(name.clone()).w(relative(1. / 7.)).py(u(4.)).center().rounded(u(4.)).when(off.is_none(), |s| s.cursor_pointer().hover(|s| s.bg(theme::WHITE.a(0.07)))
                .on_click(act(move |t| t.edit_settings(|s| set(lists(&mut s.abnormality_settings).list_mut(class), effect, !on)))))
            .child(icon(&format!("Class{}", class.name()), color).size(u(16.)).when(!on && off.is_none(), |s| s.group_hover(name, move |s| s.text_color(theme::class(class).a(0.5)))))
    };
    let classes = || Class::ALL.iter().copied().filter(|class| *class != Class::None);
    div().flex_1().min_w_0().text_size(u(10.)).line_height(u(13.))
        .child(div().row().gap(u(4.)).text_size(u(11.)).font_weight(FontWeight::SEMIBOLD).text_color(theme::WHITE.a(0.6)).child(icon(picture, theme::WHITE.a(0.6)).size(u(10.))).child(name))
        .child(div().text_color(theme::WHITE.a(0.33)).child(StyledText::new(about.concat()).with_highlights([(start..start + about[1].len(), bold)])))
        .child(div().relative().my(u(5.)).child(div().flex().flex_wrap().when(off.is_some(), |s| s.opacity(0.1)).children(classes().map(class_switch)))
            .children(off.map(|why| div().cover().col().items_center().justify_center().text_center().text_color(ORANGE).child(icon("WarningRounded", ORANGE).size(u(16.))).child(div().mt(u(3.)).child(why)))))
}
/// The effect's picture with an edge in the colour of its kind.
fn picture_of(ab: &Abnormality, size: f32, corner: f32) -> Div {
    div().flex_none().size(u(size)).rounded(u(corner)).border_1().border_color(theme::abnormality(ab.kind))
        .children(assets::icon_file(&ab.icon).map(|file| img(file).size_full().rounded(u(corner - 1.))))
}
/// `AbnormalityTemplate`: one line of the list.
fn row(ab: &Abnormality, at: usize, selected: bool, cx: &mut Context<Sheet<View>>) -> AnyElement {
    let (id, favorite) = (ab.id, ab.kind == AbnormalityType::Special);
    let color = if selected { theme::DEFENSIVE_STANCE_DARK } else if at % 2 == 1 { Color::argb(0x1177_7799) } else { theme::TRANSPARENT };
    div().h(u(ROW)).w_full().pt(u(2.)).px(u(2.)).child(div().id(("effect", id as usize)).row().h(u(ROW - 2.)).p(u(4.)).pr(u(10.)).rounded(u(6.)).bg(color)
        .when(!selected, |s| s.hover(|s| s.bg(theme::DEFENSIVE_STANCE_DARK.a(0.3))))
        .on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| { this.dialog.selected = Some(id); this.dialog.text.set_offset(point(px(0.), px(0.))); cx.notify(); }))
        .child(picture_of(ab, 26., 4.))
        .child(div().flex_1().min_w_0().mx(u(5.)).text_color(theme::WHITE.a(0.6)).child(div().line_height(u(15.)).truncate().child(ab.name.clone()))
            .child(div().text_size(u(8.)).line_height(u(10.)).text_color(theme::WHITE.a(0.27)).child(id.to_string())))
        .when(buffs::can_be_favorite(ab), |s| s.child(div().id("star").flex_none().mx(u(3.)).p(u(6.)).rounded(u(4.)).cursor_pointer().hover(|s| s.bg(theme::WHITE.a(0.07)))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation()).on_click(act(move |t| buffs::toggle_favorite(t, id)))
            .child(icon("Star", if favorite { ORANGE } else { theme::WHITE.a(0.13) }).size(u(14.)))))).into_any_element()
}
#[derive(Clone)]
struct ScrollDrag;
/// A bar for the long list, which can also be dragged.
fn scroll_bar(handle: ScrollHandle) -> impl IntoElement {
    let place: Rc<Cell<Bounds<Pixels>>> = Rc::default();
    let sizes = |handle: &ScrollHandle, view: f32| {
        let more = f32::from(handle.max_offset().y);
        (more, (view * view / (view + more).max(1.)).max(24.))
    };
    let seek = {
        let (handle, place) = (handle.clone(), place.clone());
        move |y: Pixels, window: &mut Window| {
            let bounds = place.get();
            let view = f32::from(bounds.size.height);
            let (more, length) = sizes(&handle, view);
            let part = ((f32::from(y - bounds.top()) - length / 2.) / (view - length).max(1.)).clamp(0., 1.);
            handle.set_offset(point(px(0.), px(-more * part)));
            window.refresh();
        }
    };
    let drag = seek.clone();
    div().id("scroll bar").absolute().top_0().bottom_0().right_0().w(px(10.)).cursor_pointer()
        .child(canvas(move |bounds, _, _| place.set(bounds), move |bounds, _, window, _| {
            let view = f32::from(bounds.size.height);
            let (more, length) = sizes(&handle, view);
            if more <= 1. { return; }
            let top = (-f32::from(handle.offset().y) / more).clamp(0., 1.) * (view - length);
            window.paint_quad(fill(Bounds::new(point(bounds.right() - px(6.), bounds.top() + px(top)), size(px(5.), px(length))), theme::WHITE.a(0.25)).corner_radii(px(2.5)));
        }).size_full())
        .on_mouse_down(MouseButton::Left, move |event, window, cx| { cx.stop_propagation(); seek(event.position.y, window); })
        .on_drag(ScrollDrag, |_, _, _, cx| cx.new(|_| Empty))
        .on_drag_move(move |event: &DragMoveEvent<ScrollDrag>, window, _| drag(event.event.position.y, window))
}

#[cfg(test)]
mod tests {
    use super::{find, Filter};
    use crate::dialog::Dialog;
    #[test]
    fn the_list_follows_text_and_switches() {
        let mut t = toolbox_tcc::testing::tcc();
        super::View::scene(&mut t, "");
        let all = find(&t, "", Filter::default());
        assert!(all.len() > 300 && all.is_sorted());
        assert!(find(&t, " BLEED", Filter::default()).iter().all(|id| t.db.abnormality(*id).unwrap().name == "Bleeding"));
        assert!(find(&t, "10080", Filter::default()).contains(&100800));
        assert_eq!(find(&t, "", Filter { own_white: true, own_collapsible: true, ..Filter::default() }), [47]);
        assert!(find(&t, "", Filter { group_white: true, ..Filter::default() }).is_empty());
        let special = find(&t, "", Filter { favorite: true, ..Filter::default() });
        assert!(!special.is_empty() && special.len() < all.len());
    }
}
