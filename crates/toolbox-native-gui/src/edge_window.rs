//! Warrior Edge UI's window: the edge as a number in a ring, over the game.
use crate::overlay::{self, Handle, Pictures, Rect, Style};
use gpui::{prelude::*, *};
use std::{
    sync::Arc,
    time::{Duration, Instant, SystemTime},
};
use toolbox_native::edge_ui::{Now, Screen};

/// How much of the ring is hidden, for each number.
const RING: [u32; 11] = [460, 442, 413, 381, 349, 318, 287, 255, 221, 192, 168];
const NUMBER: [u32; 11] =
    [0xcfcfc4, 0xc7ceea, 0xc7ceea, 0xc7ceea, 0xb5ead7, 0xb5ead7, 0xe2f0cb, 0xe2f0cb, 0xffdac1, 0xffb7b2, 0xff6961];
/// One shake.
const SHAKE: Duration = Duration::from_millis(200);

pub struct EdgeWindow {
    screen: Arc<Screen>,
    native: Option<Handle>,
    drawn: (i32, i32),
    now: Now,
    /// Nothing came from the game yet, so the number is still white.
    fresh: bool,
    /// The number shakes from 10 until it is back to 0.
    shaking: Option<Instant>,
    moving: bool,
    laurel: (String, Option<SystemTime>, Option<Arc<Image>>),
    /// Where the settings say it is.
    place: (i32, i32),
    layers: [Option<Arc<Image>>; 2],
    pictures: Pictures,
    font: SharedString,
    _look: Task<()>,
}
fn picture(screen: &Screen, name: &str) -> Option<Arc<Image>> {
    Some(Arc::new(Image::from_bytes(ImageFormat::Png, screen.picture(name)?)))
}
impl EdgeWindow {
    /// `over_game`: follow the game's window. Otherwise it just stays there, for pictures.
    pub fn open(screen: Arc<Screen>, over_game: bool, cx: &mut App) -> anyhow::Result<WindowHandle<Self>> {
        let fonts = cx.text_system().all_font_names();
        let font = if fonts.iter().any(|name| name == "Acme") { "Acme" } else { "Impact" };
        cx.open_window(overlay::popup(), |window, cx| {
            window.set_window_title("edgeui");
            let native = overlay::native::handle(window).filter(|_| over_game);
            if let Some(native) = native {
                native.no_system_frame();
                native.style(Style { topmost: true, no_focus: false, click_through: false });
            }
            cx.new(|cx| {
                let mut this = Self {
                    now: Now::default(),
                    native,
                    drawn: (0, 0),
                    fresh: true,
                    shaking: None,
                    moving: false,
                    laurel: Default::default(),
                    place: screen.place(),
                    layers: ["background", "overlay"].map(|name| picture(&screen, name)),
                    pictures: Pictures::default(),
                    font: font.into(),
                    _look: Task::ready(()),
                    screen,
                };
                this.refresh(window, cx);
                // Alt+F4: it stays closed until the next login or `edgeui`.
                let view = cx.weak_entity();
                window.on_window_should_close(cx, move |_, cx| {
                    let _ = view.update(cx, |this, _| {
                        this.keep_place();
                        this.screen.closed();
                    });
                    true
                });
                if native.is_some() {
                    this._look = cx.spawn(async move |this, cx| loop {
                        cx.background_executor().timer(overlay::LOOK_EVERY).await;
                        if this.update(cx, |this, _| this.follow_game()).is_err() {
                            break;
                        }
                    });
                }
                this
            })
        })
    }
    /// The mod has news.
    pub fn refresh(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let now = self.screen.now();
        if now.edge != self.now.edge {
            self.fresh = false;
        }
        match now.edge {
            0 => self.shaking = None,
            10 if self.shaking.is_none() => self.shaking = Some(Instant::now()),
            _ => {}
        }
        self.now = now;
        let laurel = self.screen.laurel();
        let date = self.screen.picture_date(&laurel);
        if self.laurel.0 != laurel || self.laurel.1 != date {
            let picture = picture(&self.screen, &laurel);
            self.laurel = (laurel, date, picture);
        }
        self.fit(window, cx);
        // Moved from the settings page.
        let place = self.screen.place();
        if place != self.place && !self.moving {
            self.place = place;
            if let Some(native) = self.native {
                let ((x, y), (w, h)) = (self.reachable(place), self.drawn);
                native.place(Rect { x, y, w, h }, cx);
            }
        }
        cx.notify();
    }
    fn fit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let scale = self.screen.scale() as f32;
        let side = |full: f32| (full * scale).floor() + 12.;
        let wanted = size(px(side(182.)), px(side(178.)));
        let (w, h) = overlay::pixels(wanted, window);
        if self.drawn == (w, h) {
            return;
        }
        let first = self.drawn == (0, 0);
        self.drawn = (w, h);
        let Some(native) = self.native else {
            return cx.defer_in(window, move |_, window, _| window.resize(wanted));
        };
        let (x, y) = match native.rect().filter(|_| !first) {
            Some(now) => (now.x, now.y),
            None => self.reachable(self.screen.place()),
        };
        native.place(Rect { x, y, w, h }, cx);
        if first {
            cx.defer_in(window, |this, _, _| this.follow_game());
        }
    }
    /// The original could end up on a screen that is gone.
    fn reachable(&self, (x, y): (i32, i32)) -> (i32, i32) {
        let (w, h) = self.drawn;
        if overlay::native::on_screen(x + w / 2, y + h / 2) {
            return (x, y);
        }
        let screen = overlay::native::screen_at(x + w / 2, y + h / 2);
        (x.clamp(screen.x, screen.x + (screen.w - w).max(0)), y.clamp(screen.y, screen.y + (screen.h - h).max(0)))
    }
    /// Only over the game: gone while another window is in front.
    fn follow_game(&mut self) {
        let Some(native) = self.native else { return };
        let front = self.screen.game == 0 || overlay::native::foreground_pid() == self.screen.game;
        if !front && !self.moving && native.is_visible() {
            native.show(false, false);
        }
        if front {
            if !native.is_visible() {
                native.show(true, false);
            }
            native.raise(true);
        }
    }
    fn drag(&mut self, cx: &mut Context<Self>) {
        let Some(native) = self.native else { return };
        self.moving = true;
        native.start_drag();
        cx.spawn(async move |this, cx| {
            overlay::dropped(native, cx).await;
            let _ = this.update(cx, |this, _| this.keep_place());
            cx.background_executor().timer(Duration::from_millis(500)).await;
            let _ = this.update(cx, |this, _| this.moving = false);
        })
        .detach();
    }
    fn keep_place(&mut self) {
        if let Some(place) = self.native.and_then(Handle::rect).filter(|place| place.w > 0) {
            self.place = (place.x, place.y);
            let _ = self.screen.set_place(self.place);
        }
    }
    pub fn close(&mut self, window: &mut Window) {
        self.keep_place();
        window.remove_window();
    }
    #[cfg(all(test, feature = "ui-verify"))]
    pub fn number(&self) -> (u32, bool) {
        (self.now.edge, self.shaking.is_some())
    }
}

/// The ring for this number, turned like in the original.
fn ring(edge: usize) -> String {
    let hidden = RING[edge];
    format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="220" height="220" viewBox="-110 -110 220 220"><defs><linearGradient id="ring" x1="-170%" y1="-10%" x2="-110%" y2="-100%"><stop offset="0" stop-color="#FF9AA2"/><stop offset=".4" stop-color="#FFB7B2"/><stop offset=".5" stop-color="#FFDAC1"/><stop offset=".7" stop-color="#E2F0CB"/><stop offset=".85" stop-color="#B5EAD7"/><stop offset="1" stop-color="#C7CEEA"/></linearGradient></defs><path transform="rotate(-135)" fill="none" stroke="url(#ring)" stroke-width="12" stroke-linejoin="miter" stroke-linecap="round" stroke-dasharray="460" stroke-dashoffset="{hidden}" d="M6.8 -48H57.8V48H-38.2V-10"/></svg>"##
    )
}
/// The number with a glow, `beat` going from 0 to 1 and back with every shake.
fn number(edge: usize, color: u32, beat: Option<f32>, font: &str) -> String {
    let (size, weight) = (32. * (1. + 0.1 * beat.unwrap_or(0.)), if edge == 10 { "bold" } else { "normal" });
    let glow = beat.map_or(String::new(), |beat| {
        let mix = |from: f32, to: f32| from + (to - from) * beat;
        let part = |from: u32| (mix(from as f32, 0.)) as u32;
        format!(
            r##"<filter id="glow" x="-2" y="-2" width="5" height="5" color-interpolation-filters="sRGB"><feDropShadow dx="0" dy="0" stdDeviation="{}" flood-color="#{:02x}{:02x}{:02x}"/></filter>"##,
            mix(7.5, 17.5),
            part(0xff),
            part(0x69),
            part(0x61)
        )
    });
    let filter = if beat.is_some() { r#" filter="url(#glow)""# } else { "" };
    format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="160" height="120" viewBox="-80 -60 160 120">{glow}<text x="0" y="{}" text-anchor="middle" font-family="{font}, Impact" font-weight="{weight}" font-size="{size}" fill="#{color:06x}"{filter}>{edge}</text></svg>"##,
        size * 0.36
    )
}

impl Render for EdgeWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.pictures.next_frame(window, cx);
        let scale = self.screen.scale() as f32;
        let pixels = scale * window.scale_factor();
        let edge = (self.now.edge as usize).min(10);
        let color = if self.fresh { 0xffffff } else { NUMBER[edge] };
        let beat = self.shaking.map(|since| {
            let part = since.elapsed().as_secs_f32() % SHAKE.as_secs_f32() / SHAKE.as_secs_f32();
            // Ten steps are smooth enough at this speed, and each is drawn only once.
            ((1. - (part * 2. - 1.).abs()) * 10.).round() / 10.
        });
        if beat.is_some() {
            window.request_animation_frame();
        }
        let ring = self.pictures.get(format!("ring {edge}"), pixels, || ring(edge), cx);
        let font = self.font.clone();
        let number = self.pictures.get(format!("number {edge} {color} {beat:?}"), pixels, || number(edge, color, beat, &font), cx);
        let area = window.viewport_size();
        let middle = point(area.width / 2. + px(8.), area.height / 2.);
        // Puts something with its middle `x`, `y` away from the window's.
        let at = |x: f32, y: f32, w: f32, h: f32| {
            div()
                .absolute()
                .left(middle.x + px(scale * (x - w / 2.)))
                .top(middle.y + px(scale * (y - h / 2.)))
                .w(px(scale * w))
                .h(px(scale * h))
        };
        let layer = |picture: &Option<Arc<Image>>| {
            picture.clone().map(|picture| at(-7.07, -7.07, 170., 170.).child(img(picture).size_full().object_fit(ObjectFit::Contain)))
        };
        div()
            .id("edge")
            .size_full()
            .relative()
            .overflow_hidden()
            .on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| this.drag(cx)))
            .children(layer(&self.layers[0]))
            .children(ring.map(|ring| at(0., 0., 220., 220.).child(img(ring).size_full())))
            .children(number.map(|number| at(-7.9, -10.75, 160., 120.).child(img(number).size_full())))
            .children(layer(&self.layers[1]))
            .children(self.laurel.2.clone().map(|laurel| {
                at(-0.04 * 172., -0.03 * 172., 172., 172.).child(img(laurel).size_full().object_fit(ObjectFit::Contain))
            }))
    }
}

#[cfg(all(test, feature = "ui-verify"))]
mod tests {
    use super::*;
    // GPUI has one of its own.
    use std::prelude::v1::test;

    #[test]
    fn the_number_follows_the_game_and_shakes_from_ten_until_zero() {
        let root = std::env::temp_dir().join(format!("toolbox-edge-window-{}", std::process::id()));
        let folder = root.join("modules").join(toolbox_native::edge_ui::ID);
        std::fs::create_dir_all(&folder).unwrap();
        let file = folder.join("config.json");
        std::fs::write(&file, toolbox_native::edge_ui::SETTINGS).unwrap();
        let settings = toolbox_native::settings::Settings::load(&file, toolbox_native::edge_ui::ID).unwrap();
        let screen = Screen::sample(settings, &root, 0);
        let app = TestAppContext::single();
        let window = app.update(|cx| EdgeWindow::open(screen.clone(), false, cx)).unwrap();
        for (edge, shakes) in [(3, false), (10, true), (7, true), (0, false), (2, false)] {
            screen.set_edge(edge);
            let shown = app.update(|cx| {
                window.update(cx, |view, window, cx| {
                    view.refresh(window, cx);
                    view.number()
                })
            });
            assert_eq!(shown.unwrap(), (edge, shakes));
        }
        // 182 by 178, at the scale it comes with.
        let (size, scale) = app.update(|cx| window.update(cx, |view, window, _| (view.drawn, window.scale_factor()))).unwrap();
        assert_eq!(size, ((148. * scale) as i32, (145. * scale) as i32));
        app.update(|cx| window.update(cx, |_, window, _| window.remove_window())).unwrap();
        app.run_until_parked();
        std::fs::remove_dir_all(root).unwrap();
    }
}
