//! The large gear of the launcher. It turns once every six seconds while Toolbox runs and
//! the window is in front, and holds still where it was when that ends.
//!
//! The gear is a stack of one-colored pictures that share a center. The graphics card turns
//! them, so there are no frames to keep in memory and no edges that fringe.
use gpui::{
    div, prelude::*, px, radians, rgb, svg, Context, Render, Subscription, Transformation, Window,
};
use std::time::{Duration, Instant};

const DEGREES_PER_SECOND: f32 = 60.;
/// The layers from back to front.
const LAYERS: [(&str, u32); 4] = [
    ("slate/gear-teeth.svg", 0xf74c00),
    ("slate/gear-star.svg", 0xffffff),
    ("slate/gear-rings.svg", 0xf74c00),
    ("slate/gear-hub.svg", 0x58392e),
];

pub struct Gear {
    running: bool,
    window_active: bool,
    generation: u64,
    started: Instant,
    /// The angle in degrees the current turn started from, or the one it is held at.
    held: f32,
    _activation: Option<Subscription>,
}
impl Gear {
    pub fn new() -> Self {
        Self {
            running: false,
            window_active: true,
            generation: 0,
            started: Instant::now(),
            held: 0.,
            _activation: None,
        }
    }
    fn turning(&self) -> bool {
        #[cfg(feature = "ui-verify")]
        {
            self.running
        }
        #[cfg(not(feature = "ui-verify"))]
        {
            self.running && self.window_active
        }
    }
    fn angle(&self) -> f32 {
        if self.turning() {
            turned(self.held, self.started.elapsed())
        } else {
            self.held
        }
    }
    /// Runs `change`, and starts or stops turning from the angle the gear has now.
    fn change(&mut self, change: impl FnOnce(&mut Self), cx: &mut Context<Self>) {
        let (angle, before) = (self.angle(), self.turning());
        change(self);
        if self.turning() == before {
            return;
        }
        self.held = angle;
        self.started = Instant::now();
        self.generation += 1;
        if self.turning() {
            let generation = self.generation;
            cx.spawn(async move |view, cx| loop {
                cx.background_executor().timer(Duration::from_millis(33)).await;
                let goes_on = view.update(cx, |view, cx| {
                    let same = view.turning() && view.generation == generation;
                    if same {
                        cx.notify();
                    }
                    same
                });
                if !goes_on.unwrap_or(false) {
                    break;
                }
            })
            .detach();
        }
        cx.notify();
    }
    pub fn set_running(&mut self, running: bool, cx: &mut Context<Self>) {
        if self.running != running {
            self.change(|gear| gear.running = running, cx);
        }
    }
}
fn turned(from: f32, time: Duration) -> f32 {
    // The seconds of one turn, so that a long run doesn't lose precision.
    let seconds = time.as_secs_f64() % f64::from(360. / DEGREES_PER_SECOND);
    (from + seconds as f32 * DEGREES_PER_SECOND) % 360.
}

impl Render for Gear {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self._activation.is_none() {
            let active = window.is_window_active();
            self.change(|gear| gear.window_active = active, cx);
            self._activation = Some(cx.observe_window_activation(window, |view, window, cx| {
                let active = window.is_window_active();
                view.change(|gear| gear.window_active = active, cx);
            }));
        }
        let angle = radians(self.angle().to_radians());
        div().relative().size_full().children(LAYERS.map(|(path, color)| {
            svg()
                .path(path)
                .absolute()
                .top(px(0.))
                .left(px(0.))
                .size_full()
                .text_color(rgb(color))
                .with_transformation(Transformation::rotate(angle))
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_turn_takes_six_seconds_and_goes_on_from_any_angle() {
        let after = |from, ms| turned(from, Duration::from_millis(ms));
        assert_eq!(after(0., 0), 0.);
        assert!((after(0., 1500) - 90.).abs() < 0.01);
        assert!((after(300., 2000) - 60.).abs() < 0.01);
        assert!((after(25., 6000) - 25.).abs() < 0.01);
        // A day later it still moves evenly.
        assert!((after(0., 86_400_033) - 1.98).abs() < 0.01);
    }

    #[cfg(feature = "ui-verify")]
    #[gpui::test]
    fn a_stop_holds_the_angle_and_a_start_goes_on_from_it(cx: &mut gpui::TestAppContext) {
        let gear = cx.new(|_| Gear::new());
        gear.update(cx, |gear, cx| {
            gear.set_running(true, cx);
            gear.held = 40.;
            gear.started = Instant::now() - Duration::from_millis(500);
            gear.set_running(false, cx);
            assert!((gear.held - 70.).abs() < 1., "{}", gear.held);
            assert_eq!(gear.angle(), gear.held);
            let held = gear.held;
            gear.set_running(true, cx);
            assert_eq!(gear.held, held);
        });
    }
}
