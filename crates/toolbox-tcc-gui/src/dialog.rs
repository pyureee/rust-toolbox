//! What every normal TCC window has in common (`TccWindow`): settings, dashboard, LFG list, menus, questions.
use crate::{anim::Glide, autosize::auto_size, hub::{self, Command, Entry, Waiting}, native::{self, Handle, Rect, Style}, theme, ui::*};
use gpui::{prelude::*, *};
use std::{rc::Rc, time::Duration};
use toolbox_tcc::{Tcc, WindowId};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Sizing {
    /// As big as its content.
    Content,
    /// This big at first; the player can change it down to the second pair.
    Resizable { size: (f32, f32), min: (f32, f32) },
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Placement { Center, Mouse }

/// What one window shows. Everything around it is done by [`Sheet`].
pub trait Dialog: Sized + 'static {
    const TITLE: &'static str;
    const SIZE: Sizing = Sizing::Content;
    const PLACEMENT: Placement = Placement::Center;
    /// May take the keyboard. Menus that only need clicks leave the game in front.
    const FOCUS: bool = true;
    /// Goes away when the mouse is pressed somewhere else.
    const CLOSE_OUTSIDE: bool = false;
    fn new(id: WindowId, window: &mut Window, cx: &mut Context<Sheet<Self>>) -> Self;
    /// Draw the whole window, edges and title included (see [`title_bar`] and [`card`]).
    /// The state is locked for the whole call: use `t`, never `hub::with`.
    fn render(&mut self, t: &mut Tcc, window: &mut Window, cx: &mut Context<Sheet<Self>>) -> AnyElement;
    fn animating(&self, _t: &Tcc) -> Option<u64> { None }
    fn shown(&mut self, _window: &mut Window, _cx: &mut Context<Sheet<Self>>) {}
    fn closed(&mut self, _cx: &mut Context<Sheet<Self>>) {}
    /// Fill the state with a made-up scene (`name` picks one), for pictures.
    fn scene(_t: &mut Tcc, _name: &str) {}
}
pub struct Sheet<D: Dialog> {
    pub dialog: D,
    pub id: WindowId,
    native: Option<Handle>,
    opacity: Glide,
    placed: bool,
    drawn: Rect,
    wanted: Option<(f32, f32)>,
    planned: bool,
    /// Counts showings, so a late hide does not close a window shown again.
    showing: u32,
    waiting: Waiting,
}
pub(crate) fn open<D: Dialog>(id: WindowId, cx: &mut App) -> anyhow::Result<Option<Entry>> {
    let fixture = hub::is_fixture(cx);
    let first = match D::SIZE { Sizing::Resizable { size, .. } => size, Sizing::Content => (64., 64.) };
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds::new(point(px(0.), px(0.)), size(px(first.0), px(first.1))))),
        titlebar: None, focus: false, show: false, kind: WindowKind::PopUp, is_resizable: false, is_minimizable: false,
        window_background: WindowBackgroundAppearance::Transparent, app_id: Some("tera.toolbox.tcc".into()), ..Default::default()
    };
    let waiting = Waiting::default();
    let waits = waiting.clone();
    let window = cx.open_window(options, |window, cx| {
        window.set_window_title(&format!("TCC {}", D::TITLE));
        let native = native::handle(window).filter(|_| !fixture);
        if let Some(native) = native {
            native.no_system_frame();
            native.style(Style { topmost: true, no_focus: !D::FOCUS, click_through: false });
        }
        cx.new(|cx| {
            cx.observe_self(|this: &mut Sheet<D>, _| this.waiting.begin()).detach();
            Sheet { dialog: D::new(id, window, cx), id, native, opacity: Glide::at(1.), placed: false, drawn: Rect::default(),
                wanted: matches!(D::SIZE, Sizing::Resizable { .. }).then_some(first), planned: false, showing: 0, waiting: waits }
        })
    })?;
    let native = window.update(cx, |_, window, cx| {
        window.on_window_should_close(cx, move |_, cx| { cx.defer(move |cx| hub::hide(id, cx)); false });
        native::handle(window)
    })?.unwrap_or(Handle(0));
    Ok(Some(Entry { handle: window.into(), native, mouse: None, waiting,
        command: Rc::new(move |command, cx| { let _ = window.update(cx, |sheet, window, cx| sheet.command(command, window, cx)); }) }))
}
impl<D: Dialog> Sheet<D> {
    fn command(&mut self, command: Command, window: &mut Window, cx: &mut Context<Self>) {
        match command {
            Command::Draw | Command::Reload => cx.notify(),
            Command::Center | Command::MouseHere { .. } | Command::MouseLeft => {}
            Command::Show => {
                self.showing += 1;
                self.waiting.restart();
                self.opacity = Glide::at(1.);
                self.dialog.shown(window, cx);
                // To the mouse right away: a hidden window is not drawn, so it can't wait for that.
                if D::PLACEMENT == Placement::Mouse && std::mem::take(&mut self.placed) { self.put(self.drawn.w, self.drawn.h, window, cx); }
                if let Some(native) = self.native.filter(|_| self.placed) { native.show(true, D::FOCUS); native.raise(true); }
                cx.notify();
            }
            Command::Hide => {
                let (Some(native), showing) = (self.native, self.showing) else { return };
                let id = self.id;
                let handle = window.window_handle();
                self.opacity.go(0., 150);
                cx.notify();
                cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(Duration::from_millis(160)).await;
                    let should_close = this
                        .update(cx, |this, cx| {
                            if this.showing == showing {
                                native.show(false, false);
                                this.dialog.closed(cx);
                                true
                            } else {
                                false
                            }
                        })
                        .unwrap_or(false);
                    if should_close {
                        cx.update(|cx| hub::forget(id, cx));
                        let _ = cx.update_window(handle, |_, window, _| window.remove_window());
                    }
                }).detach();
            }
            Command::Close => { self.dialog.closed(cx); hub::forget(self.id, cx); window.remove_window(); }
        }
    }
    pub fn close(&mut self, cx: &mut Context<Self>) { let id = self.id; cx.defer(move |cx| hub::hide(id, cx)); }
    pub fn start_drag(&mut self) { if let Some(native) = self.native { native.start_drag(); } }
    fn plan(&mut self, ms: u64, cx: &mut Context<Self>) {
        if std::mem::replace(&mut self.planned, true) { return; }
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(ms)).await;
            let _ = this.update(cx, |this, cx| { this.planned = false; cx.notify(); });
        }).detach();
    }
    fn fit(&mut self, natural: Size<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let scale = window.scale_factor();
        let (w, h) = ((f32::from(natural.width) * scale).ceil() as i32, (f32::from(natural.height) * scale).ceil() as i32);
        if self.placed && (self.drawn.w, self.drawn.h) == (w, h) { return; }
        if self.native.is_none() {
            (self.drawn, self.placed) = (Rect { w, h, ..Rect::default() }, true);
            return cx.defer_in(window, move |_, window, _| window.resize(natural));
        }
        self.put(w, h, window, cx);
    }
    fn put(&mut self, w: i32, h: i32, window: &mut Window, cx: &mut Context<Self>) {
        let Some(native) = self.native else { return };
        let old = native.rect().filter(|_| self.placed);
        let mut rect = match (old, D::PLACEMENT) {
            (Some(old), _) => Rect { w, h, ..old },
            (None, Placement::Center) => { let s = hub::screen(cx); Rect { x: s.x + (s.w - w) / 2, y: s.y + (s.h - h) / 2, w, h } }
            (None, Placement::Mouse) => { let (x, y) = native::cursor(); Rect { x: x - 10, y: y - 10, w, h } }
        };
        if old.is_none() {
            let s = native::screen_at(rect.x, rect.y);
            (rect.x, rect.y) = (rect.x.min(s.x + s.w - w).max(s.x), rect.y.min(s.y + s.h - h).max(s.y));
        }
        self.drawn = rect;
        native.place(rect, cx);
        if !std::mem::replace(&mut self.placed, true) && self.showing > 0 {
            cx.defer_in(window, move |_, _, _| { native.show(true, D::FOCUS); native.raise(true); });
        }
    }
    fn start_resize(&mut self, horizontal: bool, vertical: bool, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(from), Sizing::Resizable { min, .. }) = (self.wanted, D::SIZE) else { return };
        let (start, scale) = (native::cursor(), window.scale_factor());
        cx.spawn(async move |this, cx| while native::left_button_down() {
            cx.background_executor().timer(Duration::from_millis(16)).await;
            let now = native::cursor();
            if this.update(cx, |this, cx| {
                let next = |on: bool, from: f32, moved: i32, min: f32| if on { (from + moved as f32 / scale).max(min) } else { from };
                this.wanted = Some((next(horizontal, from.0, now.0 - start.0, min.0), next(vertical, from.1, now.1 - start.1, min.1)));
                cx.notify();
            }).is_err() { break; }
        }).detach();
    }
}
impl<D: Dialog> Render for Sheet<D> {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let fixture = self.native.is_none();
        self.waiting.end();
        window.set_rem_size(px(16.));
        let tcc = hub::shared(cx);
        let mut t = hub::lock(&tcc);
        if !fixture { t.now = t.now.max(hub::clock()); }
        let content = self.dialog.render(&mut t, window, cx);
        let animating = self.dialog.animating(&t);
        drop(t);
        if !fixture { if let Some(ms) = if self.opacity.running() { Some(16) } else { animating } { self.plan(ms, cx); } }
        let whole = div().id("sheet").relative().flex().flex_col().font_family(FONT).text_color(theme::WHITE).text_size(u(12.)).opacity(self.opacity.value())
            .when_some(self.wanted, |s, (w, h)| s.w(px(w)).h(px(h)))
            .child(content)
            .when(D::CLOSE_OUTSIDE, |s| s.on_mouse_down_out(cx.listener(|this, _, _, cx| this.close(cx))))
            .when(self.wanted.is_some() && !fixture, |s| s
                .child(div().absolute().top_0().bottom_0().right_0().w(px(5.)).cursor_ew_resize().on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| this.start_resize(true, false, window, cx))))
                .child(div().absolute().left_0().right_0().bottom_0().h(px(5.)).cursor_ns_resize().on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| this.start_resize(false, true, window, cx))))
                .child(div().absolute().right_0().bottom_0().size(px(10.)).cursor_nwse_resize().on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| this.start_resize(true, true, window, cx)))));
        let view = cx.weak_entity();
        div().size_full().when(fixture, |s| s.bg(theme::Color::rgb(0x3A4650))).child(auto_size(whole, move |natural, window, cx| {
            let _ = view.update(cx, |this, cx| this.fit(natural, window, cx));
        }))
    }
}
/// The usual window body: dark, rounded, with a thin edge, and room around it for the shadow.
pub fn card() -> Div {
    div().m(px(10.)).col().flex_1().min_h_0().rounded(u(5.)).overflow_hidden().bg(theme::REVAMP_BACKGROUND).border_1().border_color(theme::REVAMP_BORDER).drop_shadow()
}
/// A title that drags the window, with a close button.
pub fn title_bar<D: Dialog>(title: impl Into<SharedString>, cx: &mut Context<Sheet<D>>) -> Div {
    div().row().flex_none().h(u(35.)).pl(u(12.)).pr(u(5.)).bg(theme::REVAMP_DARK_BACKGROUND).cursor_move()
        .on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, _| this.start_drag()))
        .child(div().flex_1().min_w_0().truncate().text_size(u(14.)).font_weight(FontWeight::SEMIBOLD).child(title.into()))
        .child(icon_button("close", "Close", 25., theme::WHITE).on_click(cx.listener(|this, _, _, cx| this.close(cx))))
}
