//! The floating button (`FloatingButtonWindow`): a strip at the left edge of the screen that slides out under the mouse.
use crate::{anim::Glide, frame::*, theme::{self, Color}, ui::*};
use gpui::{prelude::*, *};
use std::time::Instant;
use toolbox_tcc::{floating, text::factor, Tcc, WindowId};

/// All of it, and how much of it is off the screen while closed.
const WIDTH: f32 = 295.;
const HIDDEN: f32 = 288.;
const HEIGHT: f32 = 86.;
pub struct View { slide: Glide, inside: bool, left_at: Option<Instant>, points: Glide, coins: Glide }
impl Widget for View {
    const TITLE: &'static str = "Floating button";
    const BUTTONS: Buttons = Buttons::NONE;
    const MOVABLE: bool = false;
    const GAPS: bool = true;
    fn new(_: WindowId, _: &mut Context<Frame<Self>>) -> Self { Self { slide: Glide::at(0.), inside: false, left_at: None, points: Glide::at(0.), coins: Glide::at(0.) } }
    fn render(&mut self, t: &mut Tcc, _: &mut Window, cx: &mut Context<Frame<Self>>) -> AnyElement {
        floating::keep_in_place(t);
        if self.left_at.is_some_and(|at| at.elapsed().as_millis() >= 1000) {
            self.left_at = None;
            if !self.inside { self.slide.go(0., 250); }
        }
        let (me, state) = (&t.game.me, &t.floating);
        if crate::hub::is_fixture(cx) {
            // A picture is one moment: nothing is on its way.
            if self.inside { self.slide = Glide::at(1.); }
            (self.points, self.coins) = (Glide::at(factor(state.points as f64, state.max_points as f64) as f32), Glide::at(me.coins_factor() as f32));
            if t.visibility.force_undim { self.slide = Glide::at(1.); }
        }
        self.points.go(factor(state.points as f64, state.max_points as f64) as f32, 250);
        self.coins.go(me.coins_factor() as f32, 250);
        let open = self.slide.value();
        let info = div().w(u(200.)).h_full().rounded(u(5.)).bg(theme::REVAMP_DARKER_BACKGROUND).border_r_1().border_color(theme::REVAMP_BORDER).col().justify_center()
            .child(amount("Production Points", state.points as i64, state.max_points as i64, theme::GREEN)).child(gauge(self.points.value(), theme::GREEN).mb(u(16.)))
            .child(amount("Adventure Coins", me.coins as i64, me.max_coins as i64, theme::GOLD)).child(gauge(self.coins.value(), theme::GOLD));
        let button = |id: &'static str, picture: &str, name: &'static str| div().id(id).row().h(u(28.)).w_full().cursor_pointer().rounded(u(3.)).hover(|s| s.bg(theme::WHITE.a(0.1)))
            .active(|s| s.bg(theme::WHITE.a(0.2))).on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(div().w(u(30.)).flex_none().center().child(icon(picture, theme::WHITE).size(u(18.)))).child(name);
        // A highlight wanders along the edge; the setting for sleepy graphics cards keeps it moving.
        let light = if self.shimmers(t) { (t.now % 5000) as f32 / 5000. * 2. - 0.5 } else { 0.5 };
        let panel = div().relative().w(u(WIDTH)).h(u(HEIGHT)).rounded(u(5.)).bg(theme::REVAMP_BACKGROUND).border_1().border_color(theme::REVAMP_BORDER).drop_shadow().opacity(0.95).flex()
            .child(info)
            .child(div().flex_1().col().child(button("lfg", "Users", "LFG").on_click(act(floating::open_lfg)))
                .child(button("dashboard", "Info", "Dashboard").on_click(act(floating::open_dashboard)))
                .child(button("settings", "Settings", "Settings").on_click(act(floating::open_settings))))
            .child(edge(light).absolute().top(px(-1.)).left(px(-1.)).w(u(WIDTH)).h(u(HEIGHT)));
        let bubble = state.pending.map(|count| {
            // 0.8 s down to three quarters, the rest of every 2 s at rest there.
            let beat = ((t.now - state.pending_since) % 2000) as f32 / 800.;
            let scale = 1. - 0.25 * if beat < 1. { 1. - (1. - beat) * (1. - beat) } else { 1. };
            div().absolute().left(u(WIDTH + 8. - 20. - 77. * open)).top(u((HEIGHT - 21.) / 2.)).size(u(20.)).center().child(solid(
                div().id("bubble").size(u(20. * scale)).center().rounded_full().bg(theme::red_gradient()).text_size(u(14. * scale)).line_height(u(20. * scale))
                    .text_color(theme::WHITE).child(count.to_string()).tip("There are events starting in few minutes.")))
        });
        div().relative().w(u(WIDTH + 10.)).h(u(HEIGHT + 20.)).overflow_hidden().text_size(u(12.)).child(
            div().id("content").absolute().top(u(10.)).left(u(-HIDDEN + (HIDDEN - 1.) * open))
                .on_hover(cx.listener(|this, inside: &bool, _, cx| {
                    let view = &mut this.widget;
                    view.inside = *inside;
                    if *inside { view.slide.go(1., 250); } else { view.left_at = Some(Instant::now()); }
                    cx.notify();
                }))
                .child(solid(panel)).children(bubble))
            .into_any_element()
    }
    fn animating(&self, t: &Tcc) -> Option<u64> {
        if self.slide.running() || self.points.running() || self.coins.running() { return Some(16); }
        let pulse = t.floating.pending.map(|_| { let beat = (t.now - t.floating.pending_since) % 2000; if beat < 800 { 33 } else { (2000 - beat) as u64 } });
        [pulse, self.left_at.map(|_| 100), self.shimmers(t).then_some(100)].into_iter().flatten().min()
    }
    fn scene(t: &mut Tcc, name: &str) {
        (t.floating.points, t.floating.max_points) = (2600, 4000);
        (t.game.me.coins, t.game.me.max_coins) = (870, 1100);
        if name.contains("open") { t.visibility.force_undim = true; }
        if name.contains("bubble") { floating::warn_close_events(t, 3); }
    }
}
impl View { fn shimmers(&self, t: &Tcc) -> bool { t.settings.integrated_gpu_sleep_workaround || self.inside || self.slide.value() > 0. } }
fn amount(name: &'static str, now: i64, most: i64, color: Color) -> Div {
    div().flex().mx(u(12.)).justify_between().line_height(u(16.)).text_color(theme::WHITE.a(0.53)).child(name)
        .child(div().flex().child(div().font_weight(FontWeight::SEMIBOLD).text_color(color).child(now.to_string())).child(div().text_color(theme::WHITE.a(0.27)).child("/")).child(most.to_string()))
}
/// `RectangleBarGauge` leaning over by 45 degrees.
fn gauge(part: f32, color: Color) -> Div {
    let bar = |part: f32, color: Color| crate::draw::shape(move |bounds, window| {
        let (lean, width) = (bounds.size.height / 2., bounds.size.width * part);
        let (left, top, bottom) = (bounds.left(), bounds.top(), bounds.bottom());
        crate::draw::paint_polygon(window, &[point(left + lean, top), point(left + lean + width, top), point(left - lean + width, bottom), point(left - lean, bottom)], color);
    }).absolute().size_full();
    div().relative().h(u(4.)).mx(u(12.)).my(u(2.)).child(bar(1., Color::argb(0x15CC_CCFF))).when(part > 0., |s| s.child(bar(part, color)))
}
/// The edge with its light part at `light` on the way from the top left (0) to the bottom right corner (1).
fn edge(light: f32) -> Canvas<()> {
    crate::draw::shape(move |bounds, window| {
        let corner = px(5. * unit(window));
        let (w, h) = (bounds.size.width, bounds.size.height);
        let mut dash = |x: Pixels, y: Pixels, width: Pixels, height: Pixels| {
            let along = ((x + width / 2.) / w + (y + height / 2.) / h) / 2.;
            let color = theme::TERA_RESTYLE_BORDER_LIGHT.mix(theme::REVAMP_BORDER, (along - light).abs() * 2.);
            window.paint_quad(fill(Bounds::new(bounds.origin + point(x, y), size(width, height)), color));
        };
        let (steps, rows) = (24, 8);
        let (long, high) = ((w - corner * 2.) / steps as f32, (h - corner * 2.) / rows as f32);
        for i in 0..steps { for y in [px(0.), h - px(1.)] { dash(corner + long * i as f32, y, long, px(1.)); } }
        for i in 0..rows { for x in [px(0.), w - px(1.)] { dash(x, corner + high * i as f32, px(1.), high); } }
    })
}
