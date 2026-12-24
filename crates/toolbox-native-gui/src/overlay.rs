//! What the mods' own windows over the game have in common.
use gpui::{prelude::*, *};
use std::{collections::HashMap, sync::Arc, time::Duration};
pub use toolbox_tcc_gui::native::{self, Handle, Rect, Style};

/// How often a window looks whether the game is in front.
pub const LOOK_EVERY: Duration = Duration::from_millis(500);

/// A small see-through window without a frame. It is shown once it knows its place.
pub fn popup() -> WindowOptions {
    WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds::new(point(px(0.), px(0.)), size(px(64.), px(64.))))),
        titlebar: None,
        focus: false,
        show: false,
        kind: WindowKind::PopUp,
        is_resizable: false,
        is_minimizable: false,
        window_background: WindowBackgroundAppearance::Transparent,
        ..Default::default()
    }
}
/// Whether a window can be here without being out of reach.
pub fn is_reachable((x, y): (i32, i32)) -> bool {
    if !native::on_screen(x + 40, y + 20) {
        return false;
    }
    let screen = native::screen_at(x + 40, y + 20);
    x >= screen.x - 40 && y >= screen.y - 10 && x < screen.x + screen.w - 30 && y < screen.y + screen.h - 20
}
/// In the middle of the main screen.
pub fn middle((w, h): (i32, i32)) -> (i32, i32) {
    let screen = native::screen_at(0, 0);
    (screen.x + (screen.w - w) / 2, screen.y + (screen.h - h) / 2)
}
/// Waits until the player lets go of the window.
pub async fn dropped(handle: Handle, cx: &mut AsyncApp) {
    let executor = cx.background_executor().clone();
    executor.timer(Duration::from_millis(80)).await;
    while handle.is_moving() || native::left_button_down() {
        executor.timer(Duration::from_millis(40)).await;
    }
}

/// Drawn SVG pictures. The ones that weren't needed for a while are thrown away.
#[derive(Default)]
pub struct Pictures {
    made: HashMap<String, (Option<Arc<RenderImage>>, u64)>,
    turn: u64,
}
impl Pictures {
    const MOST: usize = 250;

    /// Call this first in every frame.
    pub fn next_frame(&mut self, window: &mut Window, cx: &mut App) {
        self.turn += 1;
        if self.made.len() <= Self::MOST {
            return;
        }
        let turn = self.turn;
        self.made.retain(|_, (picture, used)| {
            let keep = turn - *used < 30;
            if let Some(picture) = picture.take_if(|_| !keep) {
                cx.drop_image(picture, Some(window));
            }
            keep
        });
    }
    /// `key` names everything `svg` depends on. `scale` is how many pixels one of its units gets.
    pub fn get(&mut self, key: String, scale: f32, svg: impl FnOnce() -> String, cx: &App) -> Option<Arc<RenderImage>> {
        let entry = self.made.entry(format!("{key}@{scale}")).or_insert_with(|| {
            let picture = cx.svg_renderer().render_single_frame(svg().as_bytes(), scale / 2.);
            (picture.ok(), 0)
        });
        entry.1 = self.turn;
        entry.0.clone()
    }
}

/// A tooltip in a window of its own, because the bar is smaller than its tooltips.
pub mod tip {
    use super::*;
    use toolbox_tcc_gui::autosize::auto_size;

    #[derive(Default)]
    struct State {
        turn: u64,
        window: Option<WindowHandle<Tip>>,
    }
    impl Global for State {}
    struct Tip {
        text: SharedString,
        native: Option<Handle>,
        drawn: (i32, i32),
        shown: bool,
    }

    /// The mouse went over something, or left it.
    pub fn hover(text: Option<SharedString>, cx: &mut App) {
        let state = cx.default_global::<State>();
        state.turn += 1;
        let (turn, window) = (state.turn, state.window);
        if let Some(window) = window {
            let _ = window.update(cx, |tip, _, _| tip.hide());
        }
        let Some(text) = text else { return };
        cx.spawn(async move |cx| {
            cx.background_executor().timer(Duration::from_millis(500)).await;
            cx.update(|cx| {
                if cx.global::<State>().turn == turn {
                    show(text, cx);
                }
            });
        })
        .detach();
    }
    /// The last window that has tooltips closed.
    pub fn close(cx: &mut App) {
        let state = cx.default_global::<State>();
        state.turn += 1;
        if let Some(window) = state.window.take() {
            let _ = window.update(cx, |_, window, _| window.remove_window());
        }
    }
    fn show(text: SharedString, cx: &mut App) {
        let open = cx.global::<State>().window;
        if let Some(open) = open {
            let _ = open.update(cx, |tip, _, cx| {
                (tip.text, tip.drawn, tip.shown) = (text, (0, 0), true);
                cx.notify();
            });
            return;
        }
        let made = cx.open_window(popup(), |window, cx| {
            let native = native::handle(window);
            if let Some(native) = native {
                native.no_system_frame();
                native.style(Style { topmost: true, no_focus: true, click_through: true });
            }
            cx.new(|_| Tip { text, native, drawn: (0, 0), shown: true })
        });
        cx.global_mut::<State>().window = made.ok();
    }
    impl Tip {
        fn hide(&mut self) {
            self.shown = false;
            if let Some(native) = self.native {
                native.show(false, false);
            }
        }
        fn fit(&mut self, (w, h): (i32, i32), cx: &mut Context<Self>) {
            let Some(native) = self.native.filter(|_| self.shown && self.drawn != (w, h)) else { return };
            self.drawn = (w, h);
            let (x, y) = native::cursor();
            let screen = native::screen_at(x, y);
            let below = y + 20 + h <= screen.y + screen.h;
            native.place(Rect { x: (x + 12).min(screen.x + screen.w - w), y: if below { y + 20 } else { y - h - 8 }, w, h }, cx);
            cx.spawn(async move |tip, cx| {
                let _ = tip.update(cx, |tip, _| {
                    if tip.shown {
                        native.show(true, false);
                        native.raise(true);
                    }
                });
            })
            .detach();
        }
    }
    impl Render for Tip {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let view = cx.weak_entity();
            let text = div()
                .px(px(8.))
                .py(px(4.))
                .max_w(px(360.))
                .bg(rgb(0x2b2b2b))
                .border_1()
                .border_color(rgb(0x767676))
                .text_color(rgb(0xffffff))
                .font_family("Segoe UI")
                .text_size(px(12.))
                .child(self.text.clone());
            div().size_full().child(auto_size(text, move |natural, window, cx| {
                let size = pixels(natural, window);
                let _ = view.update(cx, |tip, cx| tip.fit(size, cx));
            }))
        }
    }
}
/// A size in the screen's own pixels.
pub fn pixels(size: Size<Pixels>, window: &Window) -> (i32, i32) {
    let scale = window.scale_factor();
    ((f32::from(size.width) * scale).ceil() as i32, (f32::from(size.height) * scale).ceil() as i32)
}
