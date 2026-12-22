//! Picks the skills, items and effects of the cooldown window (`SkillConfigWindow`): drag them onto it, or onto the hidden list.
use crate::{dialog::*, draw::Outline, hub::{self, Hub}, native::{self, Handle, Rect, Style}, parts::skill, text_field::{TextEvent, TextField}, theme, ui::*, windows::cooldowns as bar};
use gpui::{prelude::*, *};
use std::{cell::{Cell, RefCell}, rc::Rc, sync::Arc, time::Duration};
use toolbox_tcc::{cooldowns::{self, Dragged}, db::Db, Class, Tcc, WindowId};

/// One entry of a list.
struct Row { what: Dragged, name: SharedString, icon: SharedString }
/// A list with its search field. `shown` holds the places of the entries that match.
struct Column { all: Rc<Vec<Row>>, shown: Rc<Vec<usize>>, field: Entity<TextField>, scroll: UniformListScrollHandle }
impl Column {
    fn new(cx: &mut Context<Sheet<View>>) -> Self {
        let field = cx.new(|cx| TextField::new("", cx));
        cx.subscribe(&field, |this, _, event, cx| if let TextEvent::Changed(_) = event { this.dialog.search(cx); cx.notify(); }).detach();
        Self { all: Rc::default(), shown: Rc::default(), field, scroll: UniformListScrollHandle::new() }
    }
    fn search(&mut self, cx: &App) {
        let wanted = self.field.read(cx).text.to_lowercase();
        self.shown = Rc::new((0..self.all.len()).filter(|i| wanted.is_empty() || self.all[*i].name.to_lowercase().contains(&wanted)).collect());
    }
}
pub struct View {
    skills: Column, items: Column, effects: Column,
    hidden_scroll: ScrollHandle,
    hidden_place: Rc<Cell<Bounds<Pixels>>>,
    /// What the lists were made from.
    source: Option<(Arc<Db>, Class)>,
}
impl View {
    fn search(&mut self, cx: &App) { for column in [&mut self.skills, &mut self.items, &mut self.effects] { column.search(cx); } }
    /// Make the lists again when the character's class or the language changed.
    fn follow(&mut self, t: &Tcc, cx: &App) {
        let class = t.game.me.class;
        if self.source.as_ref().is_some_and(|(db, old)| Arc::ptr_eq(db, &t.db) && *old == class) { return; }
        self.source = Some((t.db.clone(), class));
        self.skills.all = Rc::new(cooldowns::skills_for_class(t).into_iter().map(|s| Row { name: s.short_name().to_owned().into(), icon: s.icon.clone().into(), what: Dragged::Skill(s) }).collect());
        let mut items: Vec<_> = t.db.items.values().filter(|item| item.cooldown > 0).collect();
        items.sort_by_key(|item| item.id);
        self.items.all = Rc::new(items.into_iter().map(|item| Row { what: Dragged::Item(item.id), name: item.name.clone().into(), icon: item.icon.clone().into() }).collect());
        let mut effects: Vec<_> = t.db.abnormalities.values().collect();
        effects.sort_by_key(|effect| effect.id);
        self.effects.all = Rc::new(effects.into_iter().map(|a| Row { what: Dragged::Effect(a.id), name: a.name.clone().into(), icon: a.icon.clone().into() }).collect());
        self.search(cx);
    }
}
impl Dialog for View {
    const TITLE: &'static str = "Cooldown widget settings";
    fn new(_: WindowId, _: &mut Window, cx: &mut Context<Sheet<Self>>) -> Self {
        Self { skills: Column::new(cx), items: Column::new(cx), effects: Column::new(cx), hidden_scroll: ScrollHandle::new(), hidden_place: Rc::default(), source: None }
    }
    fn shown(&mut self, _: &mut Window, cx: &mut Context<Sheet<Self>>) { hub::with(cx, |t| cooldowns::set_config_open(t, true)); }
    fn closed(&mut self, cx: &mut Context<Sheet<Self>>) {
        hub::with(cx, |t| cooldowns::set_config_open(t, false));
        // The lists are big; they are made again next time.
        self.source = None;
        for column in [&mut self.skills, &mut self.items, &mut self.effects] { (column.all, column.shown) = Default::default(); }
        if let Some(ghost) = GHOST.take() { let _ = ghost.update(cx, |_, window, _| window.remove_window()); }
    }
    fn render(&mut self, t: &mut Tcc, _: &mut Window, cx: &mut Context<Sheet<Self>>) -> AnyElement {
        self.follow(t, cx);
        let title = div().row().flex_none().h(u(32.)).cursor_move().on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, _| this.start_drag()))
            .child(icon("Tera", theme::WHITE.a(0.4)).size(u(20.)).m(u(6.)))
            .child(div().flex_1().ml(u(4.)).text_size(u(15.)).text_color(theme::WHITE.a(0.8)).child("Cooldown bar settings"))
            .child(icon_button("close", "Close", 25., theme::WHITE).mr(u(5.)).on_click(cx.listener(|this, _, _, cx| this.close(cx))));
        let hidden = div().col().px(u(5.)).children(t.cooldowns.hidden.iter().map(|c| {
            let name = c.skill.icon.clone();
            entry(SharedString::from(name.clone()), &c.skill.icon, c.skill.short_name().to_owned())
                .child(icon_button("unhide", "Close", 22., theme::HP).on_click(act(move |t| cooldowns::unhide(t, &name))))
        }));
        let place = self.hidden_place.clone();
        let half = || div().flex_1().min_h_0().col().relative();
        let left = column().child(half().child(heading("Skills")).child(list("skills", &self.skills, self.hidden_place.clone(), false)))
            .child(half().mt(u(5.))
                .child(div().row().flex_none().child(heading("Hidden skills")).child(div().id("about").ml(u(5.)).mt(u(1.)).child(icon("Info", theme::WHITE.a(0.2)).size(u(14.)))
                    .tip("Non-fixed skills (also items) hidden using the Hide button will be displayed here.")))
                .child(panel().child(canvas(move |bounds, _, _| place.set(bounds), |_, _, _, _| {}).cover())
                    .child(scroll("hidden", &self.hidden_scroll, hidden).flex_1().my(u(5.)))));
        let items = column().child(heading("Items")).child(list("items", &self.items, self.hidden_place.clone(), false));
        let effects = column().child(heading("Abnormalities")).child(list("effects", &self.effects, self.hidden_place.clone(), true));
        card().flex_none().m(u(5.)).w(u(990.)).h(u(590.)).child(title)
            .child(div().flex_1().min_h_0().flex().mx(u(5.)).child(left).child(items).child(effects))
            .child(div().flex_none().m(u(10.)).text_center().text_color(theme::WHITE.a(0.4)).child("Drag and drop a skill, item, abnormality to the cooldown bar"))
            .into_any_element()
    }
    fn scene(t: &mut Tcc, name: &str) { scene(t, name); }
}
fn column() -> Div { div().flex_1().min_w_0().min_h_0().col().mx(u(5.)) }
fn heading(text: &'static str) -> Div { div().flex_none().mx(u(2.)).my(u(5.)).text_size(u(16.)).font_weight(FontWeight::THIN).text_color(theme::WHITE.a(0.64)).child(text) }
fn panel() -> Div { div().flex_1().min_h_0().col().relative().rounded(u(5.)).overflow_hidden().bg(theme::REVAMP_DARKER_BACKGROUND).border_1().border_color(theme::REVAMP_BORDER).drop_shadow() }
/// A picture with a name, as in all four lists.
fn entry(id: impl Into<ElementId>, icon: &str, name: impl Into<SharedString>) -> Stateful<Div> {
    div().id(id).row().flex_none().w_full().h(u(34.)).px(u(5.)).hover(|s| s.bg(theme::WHITE.a(0.07)))
        .child(picture_of(icon, 30.)).child(div().flex_1().min_w_0().mx(u(5.)).truncate().text_color(theme::WHITE.a(0.6)).child(name.into()))
}
fn picture_of(icon: &str, side: f32) -> Div {
    div().relative().flex_none().size(u(side)).child(skill::icon_in(icon, Outline::Round, side)).child(div().cover().rounded_full().border_1().border_color(theme::WHITE.a(0.47)))
}
/// A long list of which only the visible part is made, with its search field below.
fn list(id: &'static str, column: &Column, hidden: Rc<Cell<Bounds<Pixels>>>, with_ids: bool) -> Div {
    let (all, shown, handle) = (column.all.clone(), column.shown.clone(), column.scroll.clone());
    let bar = handle.0.borrow().base_handle.clone();
    let rows = uniform_list(id, shown.len(), move |range, _, _| range.filter_map(|place| {
        let row = all.get(*shown.get(place)?)?;
        let (what, picture, hidden) = (row.what.clone(), row.icon.clone(), hidden.clone());
        let shown = entry(place, &row.icon, row.name.clone()).px(u(5.))
            .on_mouse_down(MouseButton::Left, move |_, window, cx| { cx.stop_propagation(); drag(what.clone(), picture.clone(), hidden.clone(), window, cx); });
        Some(match row.what {
            Dragged::Effect(id) if with_ids => shown.child(div().flex_none().mx(u(5.)).text_color(theme::WHITE.a(0.2)).child(id.to_string()))
                .tip_with(move |t| div().child(t.db.abnormality(id).map_or(String::new(), |a| a.tooltip.clone())).into_any_element()),
            _ => shown,
        })
    }).collect()).track_scroll(&handle).flex_1();
    panel().child(div().relative().flex_1().min_h_0().col().ml(u(5.)).my(u(5.)).child(rows).child(scroll_bar(bar)))
        .child(div().row().flex_none().bg(theme::WHITE.a(0.07)).child(div().flex_1().min_w_0().ml(u(10.)).py(u(6.)).text_color(theme::WHITE.a(0.73)).child(column.field.clone()))
            .child(icon("Search", theme::WHITE).size(u(15.)).m(u(8.))))
}
/// TCC's thin scroll bar for a list that has its own scrolling.
fn scroll_bar(handle: ScrollHandle) -> Div {
    div().cover().child(canvas(|_, _, _| (), move |bounds, _, window, _| {
        let (view, more) = (f32::from(bounds.size.height), f32::from(handle.max_offset().y));
        if more <= 1. || view <= 0. { return; }
        let length = (view * view / (view + more)).max(24.);
        let top = (-f32::from(handle.offset().y) / more).clamp(0., 1.) * (view - length);
        window.paint_quad(fill(Bounds::new(point(bounds.right() - px(5.), bounds.top() + px(top)), size(px(4.), px(length))), theme::WHITE.a(0.25)).corner_radii(px(2.)));
    }).size_full())
}

// ---- dragging across windows
/// The picture under the mouse has a window of its own, as it moves from one window to another.
struct Ghost { icon: SharedString }
impl Render for Ghost {
    fn render(&mut self, window: &mut Window, _: &mut Context<Self>) -> impl IntoElement { window.set_rem_size(px(16.)); picture_of(&self.icon, 32.) }
}
thread_local! { static GHOST: RefCell<Option<WindowHandle<Ghost>>> = const { RefCell::new(None) }; }
fn ghost(icon: SharedString, cx: &mut App) -> Option<Handle> {
    let window = match GHOST.with_borrow(|ghost| *ghost) {
        Some(window) => window,
        None => {
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds::new(point(px(0.), px(0.)), size(px(32.), px(32.))))),
                titlebar: None, focus: false, show: false, kind: WindowKind::PopUp, is_resizable: false, is_minimizable: false,
                window_background: WindowBackgroundAppearance::Transparent, app_id: Some("tera.toolbox.tcc".into()), ..Default::default()
            };
            let icon = icon.clone();
            let window = cx.open_window(options, |window, cx| {
                if let Some(native) = native::handle(window) { native.no_system_frame(); native.style(Style { topmost: true, no_focus: true, click_through: true }); }
                cx.new(|_| Ghost { icon })
            }).ok()?;
            GHOST.set(Some(window));
            window
        }
    };
    window.update(cx, |ghost, window, cx| { ghost.icon = icon; cx.notify(); native::handle(window) }).ok()?
}
/// Follow the mouse with an entry until the button is let go, then put it where it was dropped.
fn drag(what: Dragged, icon: SharedString, hidden: Rc<Cell<Bounds<Pixels>>>, window: &Window, cx: &mut App) {
    if hub::is_fixture(cx) { return; }
    let (start, scale) = (native::cursor(), window.scale_factor());
    cx.spawn(async move |cx| {
        let mut picture = None;
        while native::left_button_down() {
            let (x, y) = native::cursor();
            // A click with a shaky hand is no drag.
            if picture.is_none() && (x - start.0).abs().max((y - start.1).abs()) > 4 {
                picture = Some(cx.update(|cx| { bar::set_incoming(true, cx); crate::frame::keep_order(cx, true); ghost(icon.clone(), cx) }));
            }
            if let Some(Some(picture)) = picture {
                let side = (32. * scale).round() as i32;
                cx.update(|cx| picture.place(Rect { x: x - side / 2, y: y - side / 2, w: side, h: side }, cx));
                if !picture.is_visible() { picture.show(true, false); picture.raise(true); }
            }
            cx.background_executor().timer(Duration::from_millis(16)).await;
        }
        let Some(picture) = picture else { return };
        if let Some(picture) = picture { picture.show(false, false); }
        let (x, y) = native::cursor();
        cx.update(|cx| {
            // This window may lie over the cooldown window, so it is asked first.
            let own = cx.global::<Hub>().windows.get(&WindowId::SkillConfig).and_then(|w| w.native.rect()).filter(|rect| rect.contains(x, y));
            if let Some(rect) = own {
                let mouse = point(px((x - rect.x) as f32 / scale), px((y - rect.y) as f32 / scale));
                if hidden.get().contains(&mouse) { hub::with(cx, |t| cooldowns::hide_dragged(t, &what)); }
            } else if let Some((row, index)) = bar::place_at(x, y, cx) { hub::with(cx, |t| cooldowns::fix(t, &what, row, index)); }
            crate::frame::keep_order(cx, false);
            bar::set_incoming(false, cx);
        });
    }).detach();
}

fn scene(t: &mut Tcc, name: &str) {
    use toolbox_tcc::{db::Item, Abnormality, Cooldown, CooldownType, RareGrade, Skill};
    let mut db = Db { language: "EU-EN".into(), ..Db::default() };
    let names = [("Bladestorm", "bladestorm"), ("Combo Attack IV", "combo"), ("Crossway", "crossway"), ("Deadly Will", "deadlywill"), ("Leap", "jump"),
        ("Poison Blade", "poisonblowattack"), ("Battle Cry II", "shout"), ("Rain of Blows IX", "comboattack2"), ("Missing Icon", "nothing_here")];
    let skill = |id: u32, name: &str, icon: &str| Skill::new(id, Class::Warrior, name, "", &format!("icon_skills.{icon}_tex"));
    db.skills.insert(Class::Warrior, names.iter().enumerate().map(|(i, (name, icon))| (i as u32 * 100, skill(i as u32 * 100, name, icon))).collect());
    for id in 0..200 {
        let icon = ["applesmoothie", "add_extract_potion_1", "artisan_potion"][id as usize % 3];
        db.items.insert(id, Item { id, name: format!("Potion {id}"), grade: RareGrade::Common, exp_id: 0, cooldown: 10, icon: format!("icon_items.{icon}_tex") });
        db.abnormalities.insert(id, Arc::new(Abnormality { id, name: format!("Endurance Debuff with a long name {id}"), icon: format!("icon_crest.{}_tex", ["crestactiveattackup", "crestactivehprecoveryup"][id as usize % 2]), ..Default::default() }));
    }
    if name != "empty" { t.cooldowns.hidden = vec![Cooldown::new(skill(1, "Backstab IX", "comboattack01"), false), Cooldown::of(skill(2, "Strong Bravery Potion", "combo"), CooldownType::Item)]; }
    (t.db, t.game.me.class) = (Arc::new(db), Class::Warrior);
}
