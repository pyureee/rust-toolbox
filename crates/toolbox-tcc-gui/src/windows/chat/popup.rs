//! What a chat window opens beside itself, in a window of its own: its settings (`SettingsPopup`) and the messages that mention
//! the player (`ImportantPopup`). It goes away when the mouse leaves it (`TccPopup`).
use super::message::{message, Look};
use crate::{autosize::auto_size, frame::keep_order, hub, native::{self, Handle, Rect, Style}, text_field::{TextEvent, TextField}, theme, ui::*};
use gpui::{prelude::*, *};
use std::{cell::RefCell, time::Duration};
use toolbox_tcc::{chat::{self, tabs, windows, Popup}, settings::ChatWindow, visibility, ClickThruMode, Tcc, UiAction, WindowId};

/// How far beside the popup the mouse may be, in screen pixels.
const TOLERANCE: i32 = 12;
const TIMEOUT: (i32, i32) = (3, 60);
const HEIGHT: (i32, i32) = (48, 256);

thread_local! { static OPEN: RefCell<Option<WindowHandle<Panel>>> = const { RefCell::new(None) }; }
pub struct Panel {
    native: Option<Handle>,
    /// What was clicked to open it, on the screen.
    from: Rect,
    drawn: Rect,
    shown: bool,
    look: Look,
    timeout: Entity<TextField>,
    height: Entity<TextField>,
    list: ScrollHandle,
}
/// Open it next to a part of a chat window, or close it when it is open already (`toggle`).
pub fn open(index: usize, popup: Popup, from: Rect, toggle: bool, cx: &mut App) {
    let now = hub::with(cx, |t| {
        let now = (!toggle || tabs::popup(t) != Some((index, popup))).then_some(popup);
        tabs::set_popup(t, index, now);
        now
    });
    if hub::is_fixture(cx) { return; }
    if now.is_none() { return close(cx); }
    let window = match OPEN.with_borrow(|open| *open) {
        Some(window) => window,
        None => {
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds::new(point(px(0.), px(0.)), size(px(64.), px(64.))))),
                titlebar: None, focus: false, show: false, kind: WindowKind::PopUp, is_resizable: false, is_minimizable: false,
                window_background: WindowBackgroundAppearance::Transparent, app_id: Some("tera.toolbox.tcc".into()), ..Default::default()
            };
            let Ok(window) = cx.open_window(options, |window, cx| {
                let native = native::handle(window);
                if let Some(native) = native { native.no_system_frame(); native.style(Style { topmost: true, no_focus: false, click_through: false }); }
                cx.new(|cx| Panel::new(native, cx))
            }) else { return };
            OPEN.set(Some(window));
            window
        }
    };
    let opened = window.update(cx, |panel, _, cx| {
        (panel.from, panel.drawn, panel.look) = (from, Rect::default(), Look { window: index, ..Look::default() });
        cx.notify();
        std::mem::replace(&mut panel.shown, true)
    });
    if !matches!(opened, Ok(false)) { return; }
    keep_order(cx, true);
    cx.spawn(async move |cx| loop {
        cx.background_executor().timer(Duration::from_millis(50)).await;
        if !cx.update(|cx| watch(window, cx)) { break; }
    }).detach();
}
/// Whether it stays open.
fn watch(window: WindowHandle<Panel>, cx: &mut App) -> bool {
    let Ok((from, native, drawn, shown)) = window.update(cx, |panel, _, cx| { cx.notify(); (panel.from, panel.native, panel.drawn, panel.shown) }) else { return false };
    if !shown { return false; }
    let (x, y) = native::cursor();
    let near = |rect: Rect| Rect { x: rect.x - TOLERANCE, y: rect.y - TOLERANCE, w: rect.w + 2 * TOLERANCE, h: rect.h + 2 * TOLERANCE }.contains(x, y);
    let place = native.and_then(Handle::rect).filter(|_| drawn != Rect::default());
    let inside = place.is_none_or(near) || near(from) || native::left_button_down();
    let stays = hub::with(cx, |t| {
        let stays = inside && visibility::visible(t) && tabs::popup(t).is_some();
        if !stays { if let Some((index, _)) = tabs::popup(t) { tabs::set_popup(t, index, None); } }
        stays
    });
    if !stays { close(cx); }
    stays
}
fn close(cx: &mut App) {
    let Some(window) = OPEN.with_borrow(|open| *open) else { return };
    let Ok((was, native, active)) = window.update(cx, |panel, window, cx| {
        let was = std::mem::take(&mut panel.shown);
        if was { panel.take_numbers(cx); }
        window.blur(cx);
        (was, panel.native, window.is_window_active())
    }) else { return };
    if !was { return; }
    keep_order(cx, false);
    let Some(native) = native else { return };
    // Typing a number took the keyboard from the game.
    if active { hub::with(cx, |t| t.ui(UiAction::FocusGame)); }
    native.show(false, false);
}

impl Panel {
    pub fn new(native: Option<Handle>, cx: &mut Context<Self>) -> Self {
        let mut field = || {
            let field = cx.new(|cx| TextField::new("", cx).numbers().select_on_focus());
            cx.subscribe(&field, |this: &mut Self, _, event, cx| if let TextEvent::Submit = event { this.take_numbers(cx); }).detach();
            field
        };
        let (timeout, height) = (field(), field());
        Self { native, from: Rect::default(), drawn: Rect::default(), shown: false, look: Look::default(), timeout, height, list: ScrollHandle::new() }
    }
    /// Use what was typed, once it is confirmed or the popup closes.
    fn take_numbers(&self, cx: &mut Context<Self>) {
        let typed = |field: &Entity<TextField>, (min, max): (i32, i32)| field.read(cx).text.parse::<i32>().ok().map(|value| value.clamp(min, max));
        let (timeout, height, index) = (typed(&self.timeout, TIMEOUT), typed(&self.height, HEIGHT), self.look.window);
        let differs = {
            let tcc = hub::shared(cx);
            let t = hub::lock(&tcc);
            t.settings.chat_windows_settings.get(index).is_some_and(|w| timeout.is_some_and(|value| value != w.hide_timeout) || height.is_some_and(|value| value != w.collapsed_height))
        };
        if differs { edit(cx, index, |w| { w.hide_timeout = timeout.unwrap_or(w.hide_timeout); w.collapsed_height = height.unwrap_or(w.collapsed_height); }); }
    }
    fn fit(&mut self, natural: Size<Pixels>, scale: f32, cx: &mut Context<Self>) {
        let Some(native) = self.native.filter(|_| self.shown) else { return };
        let (w, h) = ((f32::from(natural.width) * scale).ceil() as i32, (f32::from(natural.height) * scale).ceil() as i32);
        if (self.drawn.w, self.drawn.h) == (w, h) { return; }
        let popup = tabs::popup(&hub::lock(&hub::shared(cx))).map(|(_, popup)| popup);
        let (from, screen) = (self.from, native::screen_at(self.from.x, self.from.y));
        let place = if popup == Some(Popup::Settings) {
            let right = from.x + from.w - 10;
            Rect { x: if right + w <= screen.x + screen.w { right } else { from.x - w + 10 }, y: from.y, w, h }
        } else {
            Rect { x: from.x - 10, y: if from.y - h >= screen.y { from.y - h } else { from.y + from.h }, w, h }
        };
        let first = self.drawn == Rect::default();
        self.drawn = Rect { x: place.x.min(screen.x + screen.w - w).max(screen.x), y: place.y.min(screen.y + screen.h - h).max(screen.y), ..place };
        native.place(self.drawn, cx);
        if first { cx.defer(move |_| { native.show(true, false); native.raise(true); }); }
    }
}
impl Render for Panel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        window.set_rem_size(px(16.));
        let content = {
            let tcc = hub::shared(cx);
            let mut t = hub::lock(&tcc);
            t.now = t.now.max(if self.native.is_some() { hub::clock() } else { 0 });
            match tabs::popup(&t) {
                Some((index, Popup::Settings)) => self.settings(&t, index, window, cx).into_any_element(),
                Some((index, Popup::Important(tab))) => { self.look.window = index; self.important(&t, index, tab).into_any_element() }
                None => div().into_any_element(),
            }
        };
        let whole = div().p(px(6.)).font_family(FONT).text_size(px(12.)).text_color(theme::WHITE).child(content);
        let (view, fixture) = (cx.weak_entity(), self.native.is_none());
        // In a picture it is a part of the chat window.
        if fixture { return whole.into_any_element(); }
        div().size_full().child(auto_size(whole, move |natural, window, cx| {
            let scale = window.scale_factor();
            let _ = view.update(cx, |this, cx| this.fit(natural, scale, cx));
        })).into_any_element()
    }
}
fn edit(cx: &mut App, index: usize, change: impl FnOnce(&mut ChatWindow)) {
    hub::with(cx, |t| t.edit_settings(|s| if let Some(window) = s.chat_windows_settings.get_mut(index) { change(window); }));
}
fn board() -> Div { div().rounded(u(5.)).bg(theme::REVAMP_BACKGROUND.a(0.95)).border_1().border_color(theme::REVAMP_BORDER).drop_shadow() }

impl Panel {
    /// The settings of one chat window.
    fn settings(&mut self, t: &Tcc, index: usize, window: &Window, cx: &mut Context<Self>) -> Div {
        let Some(s) = t.settings.chat_windows_settings.get(index) else { return div() };
        self.look.window = index;
        self.timeout.update(cx, |field, _| field.follow(&s.hide_timeout.to_string(), window));
        self.height.update(cx, |field, _| field.follow(&s.collapsed_height.to_string(), window));
        let part = |id: &'static str, value: f64, change: fn(&mut ChatWindow, f64)| slider(id, value, 0. ..=1., 0.01, 100., move |value, _, cx| edit(cx, index, move |w| change(w, value)));
        let number = |id: &'static str, value: i32, (min, max): (i32, i32), field: &Entity<TextField>, change: fn(&mut ChatWindow, i32)| div().row()
            .child(div().w(u(34.)).mr(u(5.)).child(field.clone()))
            .child(slider(id, value as f64, min as f64..=max as f64, 1., 100., move |value, _, cx| edit(cx, index, move |w| change(w, value as i32))));
        let on_off = |id: &'static str, on: bool, change: fn(&mut ChatWindow, bool)| switch(id, on, move |on, _, cx| edit(cx, index, move |w| change(w, on)));
        let wide = |id: &'static str, text: &'static str, tip: &'static str| div().id(id).mx(u(10.)).mt(u(5.)).mb(u(7.)).h(u(28.)).center().rounded(u(12.)).bg(theme::DEFENSIVE_STANCE).drop_shadow()
            .cursor_pointer().hover(|s| s.bg(theme::DEFENSIVE_STANCE.mix(theme::WHITE, 0.15))).font_weight(FontWeight::SEMIBOLD).text_color(theme::BLACK.a(0.87)).child(text).tip(tip);
        board().w(u(350.))
            .child(setting("", "Background opacity", part("background", s.background_opacity, |w, value| w.background_opacity = value)))
            .child(setting("", "Frame opacity", part("frame", s.frame_opacity, |w, value| w.frame_opacity = value)))
            .child(setting("", "LFG bar", on_off("lfg", s.lfg_on, |w, on| w.lfg_on = on)))
            .child(setting("", "Fade out", on_off("fade", s.fade_out, |w, on| w.fade_out = on)))
            .child(setting("", "Fade timeout", number("timeout", s.hide_timeout, TIMEOUT, &self.timeout, |w, value| w.hide_timeout = value)))
            .child(setting("", "Show always", on_off("always", s.show_always, |w, on| w.base.show_always = on)))
            .child(setting("", "Allow offscreen", on_off("offscreen", s.allow_off_screen, |w, on| w.base.allow_off_screen = on)))
            .child(setting("", "Show important", on_off("important", s.show_important, |w, on| w.show_important = on)))
            .child(setting("", "Can collapse", switch("collapse", s.can_collapse, move |on, _, cx| hub::with(cx, |t| tabs::set_can_collapse(t, index, on)))))
            .child(setting("", "Stays collapsed", if s.can_collapse { on_off("collapsed", s.stays_collapsed, |w, on| w.stays_collapsed = on) } else { switch("collapsed", false, |_, _, _| {}).opacity(0.4) }))
            .child(setting("", "Collapsed height", number("height", s.collapsed_height, HEIGHT, &self.height, |w, value| w.collapsed_height = value)))
            .child(setting("", "Click thru", select_enum("click", s.click_thru_mode, ClickThruMode::ALL, ClickThruMode::label, move |mode, t| {
                t.edit_settings(|s| if let Some(window) = s.chat_windows_settings.get_mut(index) { window.base.click_thru_mode = mode; });
            })))
            .child(wide("global", "Make position global", "Use current position for all classes").on_click(act(move |t| t.edit_window(WindowId::Chat(index), |w, class| w.make_global(class)))))
            .child(wide("messages", "Configure System messages", "Open a window to configure displayed System messages").on_click(act(move |t| {
                tabs::set_popup(t, index, None);
                t.ui(UiAction::Show(WindowId::SystemMessagesConfig));
            })))
    }
    /// The messages of a tab that mention the player, oldest first.
    fn important(&mut self, t: &Tcc, index: usize, tab: usize) -> Div {
        let ids = t.chat.windows.get(index).and_then(|window| window.tabs.get(tab)).map_or(&[][..], |tab| &tab.important);
        let small = |id: &'static str, name: &str, tip: &'static str| icon_button(id, name, 18., theme::WHITE).tip(tip);
        let rows = ids.iter().filter_map(|id| chat::find(t, *id)).map(|m| {
            let id = m.id;
            div().id(("important", id)).row().flex_none().child(div().flex_1().min_w_0().child(message(t, m, &self.look)))
                .child(small("go", "Share", "Go to message").mr(u(3.)).on_click(act(move |t| tabs::go_to(t, index, tab, id))))
                .child(small("dismiss", "Close", "Dismiss").on_click(act(move |t| windows::remove_important(t, id))))
        });
        let rows: Vec<_> = rows.collect();
        board().bg(theme::REVAMP_BACKGROUND.a(0.8)).min_w(u(350.)).max_w(u(600.)).col()
            .child(scroll("list", &self.list, div().col().children(rows)).m(u(10.)).max_h(u(350.)))
            .child(div().id("clear").m(u(1.)).p(u(5.)).center().rounded(u(3.)).bg(theme::WHITE.a(0.07)).cursor_pointer().hover(|s| s.bg(theme::WHITE.a(0.13))).child("Clear all").on_click(act(windows::clear_important)))
    }
}
