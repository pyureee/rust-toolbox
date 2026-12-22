//! Tooltips in a window of their own: TCC's windows are often smaller than their tooltips.
use crate::{autosize::auto_size, frame::keep_order, hub::{self, Hub}, native::{self, Handle, Rect, Style}, theme, ui::*};
use gpui::{prelude::*, *};
use std::{rc::Rc, time::Duration};
use toolbox_tcc::Tcc;

type Build = Rc<dyn Fn(&mut Tcc) -> AnyElement>;
#[derive(Default)]
pub(crate) struct State { turn: u64, window: Option<WindowHandle<Tip>>, shown: bool }
struct Tip { build: Build, bare: bool, native: Option<Handle>, drawn: Rect }

/// `bare`: the content draws its own box, and it opens without waiting.
pub(crate) fn hover(inside: bool, build: Build, bare: bool, cx: &mut App) {
    let state = &mut cx.global_mut::<Hub>().tooltip;
    state.turn += 1;
    let turn = state.turn;
    if !inside { return close(cx); }
    if bare { return cx.defer(move |cx| show(build, bare, cx)); }
    cx.spawn(async move |cx| {
        cx.background_executor().timer(Duration::from_millis(400)).await;
        cx.update(|cx| if cx.global::<Hub>().tooltip.turn == turn { show(build, bare, cx); });
    }).detach();
}
fn close(cx: &mut App) {
    let state = &mut cx.global_mut::<Hub>().tooltip;
    if !std::mem::take(&mut state.shown) { return; }
    let window = state.window;
    keep_order(cx, false);
    if let Some(window) = window { let _ = window.update(cx, |tip, _, _| if let Some(native) = tip.native { native.show(false, false); }); }
}
fn show(build: Build, bare: bool, cx: &mut App) {
    if hub::is_fixture(cx) { return; }
    let window = match cx.global::<Hub>().tooltip.window {
        Some(window) => window,
        None => {
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds::new(point(px(0.), px(0.)), size(px(64.), px(64.))))),
                titlebar: None, focus: false, show: false, kind: WindowKind::PopUp, is_resizable: false, is_minimizable: false,
                window_background: WindowBackgroundAppearance::Transparent, app_id: Some("tera.toolbox.tcc".into()), ..Default::default()
            };
            let first = build.clone();
            let Ok(window) = cx.open_window(options, |window, cx| {
                let native = native::handle(window);
                if let Some(native) = native { native.no_system_frame(); native.style(Style { topmost: true, no_focus: true, click_through: true }); }
                cx.new(|_| Tip { build: first, bare, native, drawn: Rect::default() })
            }) else { return };
            cx.global_mut::<Hub>().tooltip.window = Some(window);
            window
        }
    };
    if !std::mem::replace(&mut cx.global_mut::<Hub>().tooltip.shown, true) { keep_order(cx, true); }
    let _ = window.update(cx, |tip, _, cx| { (tip.build, tip.bare) = (build, bare); tip.drawn = Rect::default(); cx.notify(); });
}
impl Render for Tip {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        window.set_rem_size(px(16.));
        let tcc = hub::shared(cx);
        let content = (self.build)(&mut hub::lock(&tcc));
        let view = cx.weak_entity();
        div().size_full().child(auto_size(
            div().p(px(4.)).child(div().font_family(FONT).text_size(px(12.)).text_color(theme::WHITE).map(|tip| if self.bare { tip.max_w(px(500.)) } else {
                tip.max_w(px(380.)).px(px(8.)).py(px(5.)).rounded(px(4.)).bg(theme::TOOLTIP).drop_shadow()
            }).child(content)),
            move |natural, window, cx| {
                let scale = window.scale_factor();
                let _ = view.update(cx, |this, cx| {
                    let (w, h) = ((f32::from(natural.width) * scale).ceil() as i32, (f32::from(natural.height) * scale).ceil() as i32);
                    if (this.drawn.w, this.drawn.h) == (w, h) { return; }
                    let (x, y) = native::cursor();
                    let screen = native::screen_at(x, y);
                    this.drawn = Rect { x: (x + 12).min(screen.x + screen.w - w), y: if y + 20 + h > screen.y + screen.h { y - h - 8 } else { y + 20 }, w, h };
                    if let Some(native) = this.native {
                        native.place(this.drawn, cx);
                        cx.defer(move |cx| if cx.global::<Hub>().tooltip.shown { native.show(true, false); native.raise(true); });
                    }
                });
            }))
    }
}
