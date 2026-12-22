//! A chat window (`ChatWindow`): tabs, the messages of the open one with the newest at the bottom, the bar of looking parties above.
//! While the player only fights it folds together to a few lines; it fades out when nothing happens.
use crate::{anim::Glide, frame::*, hub, native::Rect, theme::{self, Color}, ui::*};
use gpui::{prelude::*, *};
use message::{growing, least_height, message, Look};
use std::{cell::{Cell, RefCell}, rc::Rc, time::Duration};
use toolbox_tcc::{chat::{self, tabs, windows, Lfg, Popup}, lfg, settings::ChatWindow as Saved, text, Tcc, WindowId};

mod drag;
mod message;
mod popup;
mod scene;

const EDGE: Color = Color::argb(0x88666666);
const FAINT: Color = Color::argb(0x99FFFFFF);
const BEHIND: Color = Color::rgb(0x000509);
const TAB: f32 = 26.;
const GROW_MS: i64 = 250;
const FLASH_MS: i64 = 500;

/// What the last draw found out about the list.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Fit { total: usize, below: usize, /** Older ones that are not fully in sight. */ above: usize }
pub struct View {
    index: usize,
    visible: Glide,
    /// The new shape slides in when the window folds or unfolds.
    slide: Glide,
    collapsed: Option<bool>,
    look: Look,
    fit: Rc<Cell<Fit>>,
    /// Parts of a wheel's notch, from touch pads.
    wheel: f32,
    /// A tab at the mouse: which, and how far from its place.
    dragged: Option<(usize, f32)>,
    settings_button: Rc<Cell<Bounds<Pixels>>>,
    counters: Rc<RefCell<Vec<Bounds<Pixels>>>>,
    /// Pictures show the popup inside the window.
    popup: Option<Entity<popup::Panel>>,
}
impl Widget for View {
    const TITLE: &'static str = "Chat window";
    const BUTTONS: Buttons = Buttons::NONE;
    const RESIZABLE: bool = true;
    const GAPS: bool = true;
    fn new(id: WindowId, cx: &mut Context<Frame<Self>>) -> Self {
        let index = if let WindowId::Chat(index) = id { index } else { 0 };
        Self { index, visible: Glide::at(1.), slide: Glide::at(0.), collapsed: None, look: Look { window: index, ..Look::default() }, fit: Rc::default(), wheel: 0., dragged: None,
            settings_button: Rc::default(), counters: Rc::default(), popup: hub::is_fixture(cx).then(|| cx.new(|cx| popup::Panel::new(None, cx))) }
    }
    fn render(&mut self, t: &mut Tcc, _: &mut Window, cx: &mut Context<Frame<Self>>) -> AnyElement {
        let index = self.index;
        let Some((state, saved)) = t.chat.windows.get(index).zip(t.settings.chat_windows_settings.get(index)) else { return div().into_any_element() };
        let (visible, collapsed, has_popup) = (state.visible, state.collapsed, state.popup.is_some());
        // Nearly gone, but still there for the mouse.
        self.visible.go(if visible { 1. } else { 0.01 }, if visible { 100 } else { 1000 });
        if self.collapsed.replace(collapsed) != Some(collapsed) {
            self.slide = Glide::at(if collapsed { -10. } else { 20. });
            self.slide.go(0., if collapsed { 150 } else { 100 });
        }
        let content = if collapsed { self.folded(t, saved, cx) } else { self.whole(t, saved, cx) };
        div().id("chat").relative().size_full().opacity(self.visible.value())
            .on_hover(move |inside, _, cx| { let inside = *inside; hub::with(cx, |t| windows::set_mouse_over(t, index, inside)); })
            .child(div().absolute().left_0().right_0().h_full().top(u(self.slide.value())).p(u(3.)).col().child(content))
            .children(self.popup.clone().filter(|_| has_popup).map(|popup| div().absolute().right(u(4.)).bottom(u(4.)).child(popup)))
            .into_any_element()
    }
    fn animating(&self, t: &Tcc) -> Option<u64> {
        if self.visible.running() || self.slide.running() { return Some(16); }
        let (window, saved) = (t.chat.windows.get(self.index)?, t.settings.chat_windows_settings.get(self.index)?);
        if !window.visible { return None; }
        if t.settings.animate_chat_messages && t.chat.messages.front().is_some_and(|newest| t.now - newest.time < GROW_MS) { return Some(33); }
        if window.collapsed { return None; }
        if saved.lfg_on && t.chat.lfgs.iter().any(|lfg| t.now - lfg.refreshed < FLASH_MS) { return Some(33); }
        // The number of important messages blinks 15 times a second.
        window.tabs.iter().any(|tab| !tab.important.is_empty()).then_some(66)
    }
    fn scene(t: &mut Tcc, name: &str) { scene::fill(t, name); }
}
/// A blurred dark patch behind the messages.
fn behind(opacity: f64, blur: f32) -> Div {
    div().absolute().shadow(vec![BoxShadow { color: BEHIND.a(opacity as f32).into(), offset: point(px(0.), px(0.)), blur_radius: px(blur), spread_radius: px(0.), inset: false }])
}
/// `QuadraticEase`: fast first, then slower.
fn ease_out(part: f32) -> f32 { 1. - (1. - part) * (1. - part) }
/// Marks a part that takes the mouse; it has to cover something `relative`.
fn takes_mouse() -> Div { solid(div().size_full()).cover() }

impl View {
    fn whole(&self, t: &Tcc, s: &Saved, cx: &mut Context<Frame<Self>>) -> Div {
        let (index, frame) = (self.index, s.frame_opacity as f32);
        let open = tabs::current(t, index);
        let pinned = t.chat.windows.get(index).and_then(|window| window.tabs.get(open)?.pinned).and_then(|id| chat::find(t, id));
        let edge = EDGE.a(frame);
        let (list, total) = self.list(t, s.h as f32, cx);
        let body = div().relative().flex_1().min_h_0().col().child(takes_mouse())
            .child(behind(s.background_opacity, 20.).top(u(9.)).left(u(5.)).right(u(5.)).bottom(u(5.)))
            .child(div().cover().bg(Color::argb(0x33444455).a(frame)).border_l_1().border_r_1().border_b_1().border_color(edge).rounded_br(u(5.)).rounded_bl(u(5.)).rounded_tr(u(5.))
                .when(open > 0, |s| s.rounded_tl(u(5.))))
            // The line on top leaves the open tab out (`LeftLine`, `RightLine`).
            .child(canvas(|_, _, _| (), move |bounds, _, window, _| {
                let line = |from: Pixels, to: Pixels, window: &mut Window| if to > from { window.paint_quad(fill(Bounds::from_corners(point(from, bounds.top()), point(to, bounds.top() + px(1.))), edge.a(0.7))); };
                match drag::tab_place(index, open) {
                    Some(tab) => { line(bounds.left(), tab.left(), window); line(tab.right(), bounds.right() - px(3.), window); }
                    None => line(bounds.left(), bounds.right() - px(3.), window),
                }
            }).cover())
            .children(pinned.map(|m| self.pinned(t, m).mt(u(3.)).ml(u(1.)).mr(u(2.))))
            .child(list.flex_1().min_h_0().mt(u(5.)).mr(u(5.)).mb(u(3.)))
            .child(div().absolute().top(u(5.)).right(u(5.)).text_size(u(12.)).text_color(theme::WHITE.a(0.33)).child(total.to_string()))
            .when(t.chat.windows.get(index).is_some_and(|window| window.paused), |s| s.child(jump_button(t.chat.queue.len())));
        div().relative().flex_1().min_h_0().col()
            .when(s.lfg_on, |s| s.child(div().id("lfgs").flex_none().h(u(18.)).m(u(2.)).flex().flex_wrap().overflow_y_scroll().children(t.chat.lfgs.iter().map(|lfg| party(lfg, t.now)))))
            .child(self.tab_row(t, frame, cx))
            .child(body)
    }

    /// Only the newest lines, near the bottom of the window.
    fn folded(&self, t: &Tcc, s: &Saved, cx: &mut Context<Frame<Self>>) -> Div {
        let (index, height) = (self.index, s.collapsed_height as f32);
        let open = tabs::current(t, index);
        let pinned = t.chat.windows.get(index).and_then(|window| window.tabs.get(open)?.pinned).and_then(|id| chat::find(t, id));
        div().relative().flex_1().min_h_0().col().justify_end()
            .child(behind(s.background_opacity, 10.).left(u(21.)).right(u(10.)).bottom(u(6.)).h(u(height)))
            .children(pinned.map(|m| self.pinned(t, m).ml(u(20.)).mr(u(10.)).mb(u(12.)).child(takes_mouse())))
            .child(self.list(t, height, cx).0.flex_none().h(u(height)).ml(u(21.)).mb(u(6.)).child(takes_mouse()))
            .when(t.game.in_game_ui_on, |s| s.child(solid(self.settings_button().opacity(0.5)).absolute().right(u(10.)).bottom(u(64.))))
    }
    fn pinned(&self, t: &Tcc, m: &chat::ChatMessage) -> Div {
        div().relative().flex_none().bg(Color::argb(0x33AADDFF)).border_b_1().border_color(Color::rgb(0xAADDFF))
            .child(div().id("pinned").mt(u(3.)).mb(u(2.)).ml(u(10.)).mr(u(4.)).child(message(t, m, &self.look)))
    }

    // ---- the messages
    /// The messages that fit into `height`, and how many the tab has.
    fn list(&self, t: &Tcc, height: f32, cx: &mut Context<Frame<Self>>) -> (Div, usize) {
        let index = self.index;
        let rows = (height / least_height(t.settings.font_size.max(1) as f32)).ceil() as usize + 1;
        let page = tabs::page(t, index, rows);
        let (total, below, drawn) = (page.total, page.below, page.messages.len());
        let folded = self.collapsed == Some(true);
        let (fit, tops) = (self.fit.clone(), Rc::new(RefCell::new(Vec::with_capacity(drawn))));
        let animated = t.settings.animate_chat_messages;
        let messages = page.messages.iter().rev().map(|m| {
            let tops = tops.clone();
            let line = message(t, m, &self.look).child(canvas(move |bounds, _, _| tops.borrow_mut().push(bounds.top()), |_, _, _, _| {}).absolute().top_0().left_0().size(px(1.))).relative();
            match t.now - m.time {
                age @ 0..GROW_MS if animated => growing(line, ease_out(age as f32 / GROW_MS as f32)).into_any_element(),
                _ => line.into_any_element(),
            }
        });
        let measured = {
            let (fit, tops) = (fit.clone(), tops.clone());
            canvas(move |bounds, _, cx| {
                let tops = tops.borrow();
                let seen = tops.iter().filter(|top| **top >= bounds.top() - px(1.)).count();
                fit.set(Fit { total, below, above: total.saturating_sub(below + seen) });
                // Scrolled to one of the oldest messages, or the window grew: don't leave half of it empty.
                let gap = tops.first().is_some_and(|top| *top > bounds.top() + bounds.size.height / 2.);
                if gap && below > 0 && below + seen >= total { cx.defer(move |cx| hub::with(cx, |t| tabs::scroll_to(t, index, below - 1))); }
            }, |_, _, _, _| {}).cover()
        };
        let list = div().relative().flex().child(div().w(u(6.)).flex_none().relative().when(!folded, |s| s.child(self.scroll_bar())))
            .child(div().id("messages").relative().flex_1().min_w_0().col().justify_end().overflow_hidden().children(messages).child(measured))
            .on_scroll(cx.listener(move |this, event: &ScrollEvent, _, cx| {
                let view = &mut this.widget;
                let moved = match event.delta { ScrollDelta::Lines(lines) => lines.y, ScrollDelta::Pixels(pixels) => f32::from(pixels.y) / 20. };
                if moved * view.wheel < 0. { view.wheel = 0.; }
                view.wheel += moved;
                if view.wheel.abs() < 1. { return; }
                let (up, above) = (std::mem::take(&mut view.wheel) > 0., view.fit.get().above);
                hub::with(cx, |t| tabs::wheel(t, index, up, above));
            }));
        (list, total)
    }
    /// On the left, as the original turns its list upside down.
    fn scroll_bar(&self) -> Stateful<Div> {
        #[derive(Clone)]
        struct Thumb(usize);
        let (index, fit) = (self.index, self.fit.clone());
        let place: Rc<Cell<Bounds<Pixels>>> = Rc::default();
        let seek = {
            let (place, fit) = (place.clone(), fit.clone());
            move |y: Pixels, cx: &mut App| {
                let (bounds, Fit { below, above, total }) = (place.get(), fit.get());
                if below + above == 0 || bounds.size.height <= px(0.) { return; }
                let part = (f32::from(bounds.bottom() - y) / f32::from(bounds.size.height)).clamp(0., 1.);
                let half = (total - below - above) as f32 / total as f32 / 2.;
                let to = ((part - half) / (1. - 2. * half).max(0.01)).clamp(0., 1.) * (below + above) as f32;
                hub::with(cx, |t| tabs::scroll_to(t, index, to.round() as usize));
            }
        };
        let press = seek.clone();
        div().id("bar").absolute().left_0().top(u(5.)).bottom(u(5.)).w(u(5.)).cursor_pointer()
            .child(canvas(move |bounds, _, _| place.set(bounds), move |bounds, _, window, _| {
                let middle = bounds.center().x;
                window.paint_quad(fill(Bounds::from_corners(point(middle - px(0.5), bounds.top()), point(middle + px(0.5), bounds.bottom())), theme::WHITE.a(0.2)));
                let Fit { total, below, above } = fit.get();
                if below + above == 0 || total == 0 { return; }
                let height = f32::from(bounds.size.height);
                let length = (height * (total - below - above) as f32 / total as f32).clamp(16_f32.min(height), height);
                let bottom = bounds.bottom() - px((height - length) * below as f32 / (below + above) as f32);
                window.paint_quad(fill(Bounds::from_corners(point(bounds.left(), bottom - px(length)), point(bounds.right(), bottom)), Color::rgb(0x777777)).corner_radii(bounds.size.width / 2.));
            }).size_full())
            .on_mouse_down(MouseButton::Left, move |event, _, cx| { cx.stop_propagation(); press(event.position.y, cx); })
            .on_drag(Thumb(index), |_, _, _, cx| cx.new(|_| Empty))
            .on_drag_move(move |event: &DragMoveEvent<Thumb>, _, cx| if event.drag(cx).0 == index { seek(event.event.position.y, cx) })
    }

    // ---- the tabs
    fn tab_row(&self, t: &Tcc, frame: f32, cx: &mut Context<Frame<Self>>) -> Div {
        let index = self.index;
        let (Some(state), Some(saved)) = (t.chat.windows.get(index), t.settings.chat_windows_settings.get(index)) else { return div() };
        self.counters.borrow_mut().resize(saved.tabs.len(), Bounds::default());
        let names = saved.tabs.iter().zip(&state.tabs).enumerate().map(|(at, (info, tab))| {
            let open = at == state.current_tab;
            let view = cx.weak_entity();
            let dragged = self.dragged.filter(|(which, _)| *which == at).map(|(_, moved)| moved);
            div().id(("tab", at)).group("tab").relative().flex_none().h(u(TAB)).px(u(20.)).mr(u(2.)).row().cursor_pointer()
                .child(drag::remember(index, Some(at))).child(takes_mouse())
                .when(open, |s| s.child(div().cover().bg(Color::argb(0x44444455).a(frame)).border_1().border_b_0().border_color(EDGE.a(frame)).rounded_t(u(5.))))
                .child(glowing(&info.name, open))
                .when(!tab.important.is_empty(), |s| s.child(self.counter(at, tab.important.len(), t.now)))
                .when_some(dragged, |s, moved| s.left(px(moved)).opacity(0.8))
                .on_mouse_down(MouseButton::Left, move |_, _, cx| { cx.stop_propagation(); drag::start(index, at, view.clone(), cx); })
                .on_mouse_down(MouseButton::Right, press(move |t| tabs::open_settings(t, index, at)))
                .on_mouse_down(MouseButton::Middle, press(move |t| tabs::remove(t, index, at)))
        });
        div().relative().flex().flex_none().h(u(TAB)).items_center().child(drag::remember(index, None))
            .when(state.drop_here, |s| s.child(solid(div().size_full()).cover().rounded_t(u(5.)).bg(theme::MAIN.a(0.25))))
            .child(div().flex().min_w_0().overflow_hidden().children(names))
            .child(solid(div().id("add").size(u(16.)).center().cursor_pointer().opacity(0.5).hover(|s| s.opacity(1.)).child(icon("AddCircle", FAINT).size(u(12.)))
                .on_mouse_down(MouseButton::Left, press(move |t| tabs::add(t, index)))).flex_none().ml(u(2.)))
            .child(div().flex_1())
            .child(solid(self.settings_button()).flex_none().ml(u(4.)))
    }
    /// How many important messages wait in a tab. They open above it while the mouse is on the number.
    fn counter(&self, tab: usize, count: usize, now: i64) -> impl IntoElement {
        let phase = now.rem_euclid(1000) as f32 / 500.;
        let shine = if phase < 1. { ease_out(phase) } else { 1. - ease_out(phase - 1.) };
        let (index, counters, place) = (self.index, self.counters.clone(), self.counters.clone());
        div().id("important").absolute().top_0().bottom_0().right(u(4.)).px(u(2.)).row()
            .child(canvas(move |bounds, _, _| if let Some(place) = place.borrow_mut().get_mut(tab) { *place = bounds; }, |_, _, _, _| {}).cover())
            .child(div().text_size(u(14.)).font_weight(FontWeight::SEMIBOLD).text_color(theme::MAIN.a(0.3 + 0.7 * shine)).child(if count > 9 { "!".into() } else { count.to_string() }))
            .on_hover(move |inside, window, cx| if *inside {
                let place = counters.borrow().get(tab).copied().unwrap_or_default();
                if let Some(from) = on_screen(index, place, window, cx) { popup::open(index, Popup::Important(tab), from, false, cx); }
            })
    }
    fn settings_button(&self) -> Stateful<Div> {
        let (index, place, button) = (self.index, self.settings_button.clone(), self.settings_button.clone());
        div().id("settings").relative().size(u(18.)).center().rounded(u(2.)).bg(theme::REVAMP_BACKGROUND).border_1().border_color(theme::REVAMP_BORDER).cursor_pointer()
            .hover(|s| s.bg(theme::REVAMP_BACKGROUND.mix(theme::WHITE, 0.15))).tip("Settings")
            .child(canvas(move |bounds, _, _| place.set(bounds), |_, _, _, _| {}).cover()).child(icon("Settings", theme::WHITE).size(u(12.)))
            .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                cx.stop_propagation();
                if let Some(from) = on_screen(index, button.get(), window, cx) { popup::open(index, Popup::Settings, from, true, cx); }
            })
    }
}
/// A part of a chat window in screen pixels.
fn on_screen(index: usize, part: Bounds<Pixels>, window: &Window, cx: &App) -> Option<Rect> {
    let rect = cx.global::<hub::Hub>().windows.get(&WindowId::Chat(index))?.native.rect()?;
    let whole = |pixels: Pixels| (f32::from(pixels) * window.scale_factor()).round() as i32;
    Some(Rect { x: rect.x + whole(part.left()), y: rect.y + whole(part.top()), w: whole(part.size.width), h: whole(part.size.height) })
}
/// A tab's name in its glow: black, and blue when it is open or under the mouse.
fn glowing(name: &str, open: bool) -> Div {
    let name = SharedString::from(name.to_owned());
    let light = |x: f32, y: f32| div().absolute().left(px(x)).top(px(y)).text_color(if open { theme::CLASS_GLOW } else { theme::BLACK }.a(0.35)).whitespace_nowrap()
        .group_hover("tab", |s| s.text_color(theme::CLASS_GLOW.a(0.35))).child(name.clone());
    div().relative().text_size(u(12.)).font_weight(FontWeight::SEMIBOLD).whitespace_nowrap().children([(-1., 0.), (1., 0.), (0., -1.), (0., 1.)].map(|(x, y)| light(x, y)))
        .child(div().text_color(FAINT.a(if open { 1. } else { 0.75 })).group_hover("tab", |s| s.text_color(FAINT)).child(name))
}
/// `LfgControl`: a party that announced itself in chat. It flashes whenever it does.
fn party(lfg: &Lfg, now: i64) -> Stateful<Div> {
    const BLUE: Color = Color::rgb(0x00AAFF);
    let faded = ((now - lfg.refreshed) as f32 / FLASH_MS as f32).clamp(0., 1.);
    let (id, server_id, name, about) = (lfg.id, lfg.server_id, lfg.name.clone(), text::plain(&lfg.message));
    let button = div().id(("lfg", id as usize)).m(u(1.)).h(u(16.)).px(u(5.)).center().rounded(u(3.)).bg(BLUE.a(1. - 0.67 * faded)).cursor_pointer()
        .text_size(u(12.)).text_color(BLUE).hover(|s| s.text_color(theme::WHITE)).child(lfg.dungeon.clone())
        .tip_bare(move |_| div().px(u(5.)).py(u(3.)).rounded(u(3.)).bg(theme::DEFAULT_BACKGROUND).flex().flex_wrap()
            .child(div().text_color(theme::WHITE.a(0.2)).mr(u(4.)).child(name.clone())).child(div().text_color(FAINT).child(about.clone())).into_any_element())
        .on_mouse_down(MouseButton::Left, move |_, _, cx| {
            cx.stop_propagation();
            let listed = hub::with(cx, |t| {
                let listed = t.settings.lfg_window_settings.enabled;
                if listed { lfg::request_list(t); }
                t.chat.last_clicked_lfg = Some(id);
                lfg::request(t, id, server_id);
                listed
            });
            if !listed { return; }
            // The list needs a moment to arrive; then this party is the open one.
            cx.spawn(async move |cx| {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                cx.update(|cx| hub::with(cx, |t| {
                    for listing in &mut t.lfg.listings { listing.is_expanded = listing.leader_id == id; }
                    t.touch(WindowId::Lfg);
                }));
            }).detach();
        });
    div().id(("party", id as usize)).child(solid(button))
}
/// "Jump to present": the list is held back while older messages are read.
fn jump_button(waiting: usize) -> impl IntoElement {
    let (back, clear) = (theme::REVAMP_BORDER, theme::REVAMP_BORDER.a(0.));
    let (line, none) = (theme::TCC_WHITE_GRADIENT0, theme::TCC_WHITE_GRADIENT0.a(0.));
    let part = |width: f32, back: Background, line: Background| div().w(relative(width)).h_full().bg(back).child(div().h(u(2.)).w_full().bg(line));
    div().id("jump").absolute().left(u(20.)).right(u(1.)).bottom(u(1.)).h(u(26.)).cursor_pointer().hover(|s| s.opacity(0.9))
        .child(div().cover().flex().child(part(0.3, theme::gradient(90., clear, back), theme::gradient(90., none, line))).child(part(0.4, back.into(), line.into()))
            .child(part(0.3, theme::gradient(90., back, clear), theme::gradient(90., line, none))))
        .child(div().cover().center().pt(u(2.)).text_size(u(12.)).font_weight(FontWeight::SEMIBOLD).text_color(theme::WHITE.a(0.73))
            .child(icon("PauseCircle", theme::WHITE.a(0.8)).size(u(16.)).mx(u(6.)))
            .child(div().text_color(theme::WHITE).mr(u(4.)).child("Jump to present")).child(format!("({waiting})")).child(icon("DownArrow", theme::WHITE).size(u(11.)).ml(u(3.)).mt(u(3.))))
        .on_mouse_down(MouseButton::Left, press(tabs::jump))
}
