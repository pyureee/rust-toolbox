//! Original colored gear frames, advanced only while the proxy/UI are running
//! and the launcher window is active. When it stops (Stop, unfocused while
//! playing TERA, or hidden) the gear holds the frame it was on: that one frame
//! is copied into a small image, the 30 FPS timer stops and the 6.25 MiB
//! decoded GIF is evicted. Starting again resumes from the held frame.
use gpui::{canvas, img, prelude::*, Context, Render, Resource, Subscription, Window};
use std::sync::Arc;
use std::time::{Duration, Instant};

fn running_asset() -> Resource {
    Resource::Embedded("launcher/toolbox-running.gif".into())
}

struct Animation {
    image: Arc<gpui::RenderImage>,
    frame_ends_ms: Vec<u128>,
    period_ms: u128,
    #[cfg(feature = "memory-profile")]
    _owner: Arc<crate::memory_profile::ImageOwner>,
}

pub struct Gear {
    running: bool,
    window_active: bool,
    generation: u64,
    started: Instant,
    /// The frame painted last; a stop holds it and a restart continues from it.
    frame: usize,
    /// The frame the current run started from.
    resume_from: usize,
    animation: Option<Animation>,
    /// The held frame while stopped (256 KiB instead of the whole GIF).
    still: Option<Arc<gpui::RenderImage>>,
    _activation: Option<Subscription>,
}
impl Gear {
    pub fn new() -> Self {
        Self {
            running: false,
            window_active: true,
            generation: 0,
            started: Instant::now(),
            frame: 0,
            resume_from: 0,
            animation: None,
            still: None,
            _activation: None,
        }
    }
    fn should_animate(&self) -> bool {
        #[cfg(feature = "ui-verify")]
        {
            self.running
        }
        #[cfg(not(feature = "ui-verify"))]
        {
            self.running && self.window_active
        }
    }
    fn sync_animation(&mut self, cx: &mut Context<Self>) {
        self.generation += 1;
        if self.should_animate() {
            self.started = Instant::now();
            self.resume_from = self.frame;
            let generation = self.generation;
            cx.spawn(async move |view, cx| loop {
                cx.background_executor()
                    .timer(Duration::from_millis(33))
                    .await;
                if !view
                    .update(cx, |view, cx| {
                        if !view.should_animate() || view.generation != generation {
                            return false;
                        }
                        cx.notify();
                        true
                    })
                    .unwrap_or(false)
                {
                    break;
                }
            })
            .detach();
        } else {
            cx.remove_asset::<gpui::ImgResourceLoader>(&running_asset());
            if let Some(animation) = self.animation.take() {
                if let Some(still) = hold_frame(&animation.image, self.frame) {
                    if let Some(old) = self.still.replace(still) {
                        cx.defer(move |cx| cx.drop_image(old, None));
                    }
                }
                // Defer atlas eviction until the window is back in the app.
                cx.defer(move |cx| cx.drop_image(animation.image, None));
            }
        }
        cx.notify();
    }
    pub fn set_running(&mut self, running: bool, cx: &mut Context<Self>) {
        if self.running == running {
            return;
        }
        self.running = running;
        self.sync_animation(cx);
    }
    fn set_window_active(&mut self, active: bool, cx: &mut Context<Self>) {
        if self.window_active == active {
            return;
        }
        self.window_active = active;
        if self.running {
            self.sync_animation(cx);
        }
    }
}

/// Copies one decoded frame into its own image. GPUI keeps frames as BGRA
/// bytes; they are copied unchanged, so the colors stay the same.
fn hold_frame(image: &gpui::RenderImage, frame: usize) -> Option<Arc<gpui::RenderImage>> {
    let size = image.size(frame);
    let bytes = image.as_bytes(frame)?.to_vec();
    let width = u32::try_from(size.width.0).ok()?;
    let height = u32::try_from(size.height.0).ok()?;
    let buffer = image::RgbaImage::from_raw(width, height, bytes)?;
    Some(Arc::new(gpui::RenderImage::new(vec![image::Frame::new(buffer)])))
}

fn paint(data: Arc<gpui::RenderImage>, frame: usize) -> gpui::AnyElement {
    canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            let _ = window.paint_image(
                bounds,
                bounds,
                gpui::Corners::default(),
                data.clone(),
                frame,
                false,
            );
        },
    )
    .size_full()
    .into_any_element()
}

impl Render for Gear {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self._activation.is_none() {
            self.window_active = window.is_window_active();
            self._activation = Some(cx.observe_window_activation(window, |view, window, cx| {
                view.set_window_active(window.is_window_active(), cx);
            }));
            if self.running && !self.should_animate() {
                self.sync_animation(cx);
            }
        }
        if self.should_animate() {
            if self.animation.is_none() {
                if let Some(Ok(image)) =
                    window.use_asset::<gpui::ImgResourceLoader>(&running_asset(), cx)
                {
                    let frame_ends_ms = build_frame_ends(&image);
                    let period_ms = frame_ends_ms.last().copied().unwrap_or(0);
                    self.animation = Some(Animation {
                        #[cfg(feature = "memory-profile")]
                        _owner: crate::memory_profile::track_image(&image),
                        image,
                        frame_ends_ms,
                        period_ms,
                    });
                    // Count from when the frames are ready, so a restart continues
                    // smoothly from the held frame instead of skipping ahead.
                    self.started = Instant::now();
                    // The held frame is no longer needed once the GIF is back.
                    if let Some(still) = self.still.take() {
                        cx.defer(move |cx| cx.drop_image(still, None));
                    }
                }
            }
            if let Some(animation) = &self.animation {
                if animation.period_ms > 0 {
                    let data = animation.image.clone();
                    let frame = select_frame(
                        &animation.frame_ends_ms,
                        self.resume_from,
                        self.started.elapsed().as_millis(),
                    );
                    self.frame = frame;
                    return paint(data, frame);
                }
            }
        }
        if let Some(still) = &self.still {
            return paint(still.clone(), 0);
        }
        img("launcher/toolbox.png").size_full().into_any_element()
    }
}

fn delay_ms(image: &gpui::RenderImage, index: usize) -> u128 {
    Duration::from(image.delay(index)).as_millis().max(1)
}

fn build_frame_ends(image: &gpui::RenderImage) -> Vec<u128> {
    let mut total = 0u128;
    (0..image.frame_count())
        .map(|index| {
            total += delay_ms(image, index);
            total
        })
        .collect()
}

fn select_frame(frame_ends_ms: &[u128], resume_from: usize, elapsed_ms: u128) -> usize {
    let Some(&period_ms) = frame_ends_ms.last().filter(|&&p| p > 0) else {
        return 0;
    };
    let count = frame_ends_ms.len();
    let resume = resume_from.min(count);
    let offset = if resume == 0 {
        0
    } else {
        frame_ends_ms[resume - 1]
    };
    let target = (elapsed_ms + offset) % period_ms;
    frame_ends_ms
        .partition_point(|&end| end <= target)
        .min(count - 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(value: u8) -> image::Frame {
        image::Frame::new(image::RgbaImage::from_pixel(3, 2, image::Rgba([value, 2, 3, 255])))
    }

    #[test]
    fn a_stop_holds_the_exact_frame_it_was_on() {
        let gif = gpui::RenderImage::new(vec![frame(10), frame(20), frame(30)]);
        let held = hold_frame(&gif, 1).expect("frame 1 exists");
        assert_eq!(held.frame_count(), 1);
        assert_eq!(held.size(0), gif.size(1));
        assert_eq!(held.as_bytes(0), gif.as_bytes(1));
        assert!(hold_frame(&gif, 3).is_none());
    }

    #[test]
    fn precomputed_frame_selection_matches_linear_walk() {
        let delays = [33u128, 50, 1, 100, 16];
        let mut frame_ends = Vec::with_capacity(delays.len());
        let mut total = 0u128;
        for &d in &delays {
            total += d;
            frame_ends.push(total);
        }
        for resume_from in 0..=delays.len() + 1 {
            let offset: u128 = delays.iter().take(resume_from.min(delays.len())).sum();
            for elapsed_ms in 0..=total * 2 + 5 {
                let mut rem = (elapsed_ms + offset) % total;
                let mut expected = 0;
                for (index, &delay) in delays.iter().enumerate() {
                    expected = index;
                    if rem < delay {
                        break;
                    }
                    rem -= delay;
                }
                assert_eq!(
                    select_frame(&frame_ends, resume_from, elapsed_ms),
                    expected,
                    "resume_from={resume_from}, elapsed_ms={elapsed_ms}"
                );
            }
        }
        assert_eq!(select_frame(&[], 0, 123), 0);
    }
}
