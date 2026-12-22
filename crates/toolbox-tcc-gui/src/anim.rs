//! Values that move over time. They store where they come from and when they started, so a window
//! only has to ask for the value now and draw again while [`Glide::running`].
use std::time::{Duration, Instant};

/// How a movement speeds up and slows down (WPF's `QuadraticEase` slows down at the end).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ease { Linear, Out }
#[derive(Clone, Copy, Debug)]
pub struct Glide { from: f32, to: f32, start: Instant, length: Duration, ease: Ease }
impl Glide {
    pub fn at(value: f32) -> Self { Self { from: value, to: value, start: Instant::now(), length: Duration::ZERO, ease: Ease::Out } }
    /// Move to `to`, starting where it is now. Asking for the same end again changes nothing.
    pub fn go(&mut self, to: f32, ms: u64) { self.go_with(to, ms, Ease::Out) }
    pub fn go_with(&mut self, to: f32, ms: u64, ease: Ease) {
        if self.to == to { return; }
        *self = Self { from: self.value(), to, start: Instant::now(), length: Duration::from_millis(ms), ease };
    }
    pub fn value(&self) -> f32 {
        if self.length.is_zero() { return self.to; }
        let part = (self.start.elapsed().as_secs_f32() / self.length.as_secs_f32()).min(1.);
        let part = match self.ease { Ease::Linear => part, Ease::Out => 1. - (1. - part) * (1. - part) };
        self.from + (self.to - self.from) * part
    }
    pub fn target(&self) -> f32 { self.to }
    pub fn running(&self) -> bool { self.from != self.to && self.start.elapsed() < self.length }
}
