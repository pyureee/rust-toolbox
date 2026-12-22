//! Lets the window sleep until there is news, instead of only looking now and then.
use async_channel::{bounded, Receiver, Sender};
use gpui::BackgroundExecutor;
use std::{
    future::{poll_fn, Future},
    pin::pin,
    task::Poll,
    time::Duration,
};

/// Rings from any thread. Rings that nobody has heard yet count as one.
#[derive(Clone)]
pub(super) struct Bell(Sender<()>);
impl Bell {
    pub(super) fn ring(&self) {
        let _ = self.0.try_send(());
    }
}
pub(super) fn bell() -> (Bell, Listener) {
    let (ring, heard) = bounded(1);
    (Bell(ring), Listener { heard, pause: Duration::ZERO })
}

pub(super) struct Listener {
    heard: Receiver<()>,
    pause: Duration,
}
impl Listener {
    const PAUSE: Duration = Duration::from_millis(30);

    /// Returns at the next ring, and after `every` without one. News after a quiet
    /// time is heard at once. If it keeps coming, the pauses grow up to `every`,
    /// so a flood costs no more than looking on a timer.
    pub(super) async fn next(&mut self, every: Duration, executor: &BackgroundExecutor) {
        let pause = self.pause.min(every);
        executor.timer(pause).await;
        let mut heard = pin!(self.heard.recv());
        let mut late = pin!(executor.timer(every - pause));
        let rang = poll_fn(|cx| {
            if heard.as_mut().poll(cx).is_ready() {
                return Poll::Ready(true);
            }
            late.as_mut().poll(cx).map(|()| false)
        })
        .await;
        self.pause = if rang { (pause * 2).clamp(Self::PAUSE, every.max(Self::PAUSE)) } else { Duration::ZERO };
    }
    /// The next ring, or `None` once nobody can ring any more.
    pub(super) async fn ring(&self) -> Option<()> {
        self.heard.recv().await.ok()
    }
}

#[cfg(all(test, feature = "ui-verify"))]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    /// Counts how often a listener that looks every 250 ms wakes up, and why.
    fn looks(app: &gpui::TestAppContext) -> (Bell, Arc<Mutex<usize>>) {
        let (ring, mut news) = bell();
        let count = Arc::new(Mutex::new(0));
        let (seen, executor) = (count.clone(), app.executor());
        app.executor()
            .spawn(async move {
                loop {
                    news.next(Duration::from_millis(250), &executor).await;
                    *seen.lock().unwrap() += 1;
                }
            })
            .detach();
        app.run_until_parked();
        (ring, count)
    }
    fn after(app: &gpui::TestAppContext, count: &Mutex<usize>, ms: u64) -> usize {
        let before = *count.lock().unwrap();
        app.executor().advance_clock(Duration::from_millis(ms));
        app.run_until_parked();
        *count.lock().unwrap() - before
    }

    #[test]
    fn news_is_heard_at_once_and_a_quiet_window_only_looks_on_its_timer() {
        let app = gpui::TestAppContext::single();
        let (ring, count) = looks(&app);
        assert_eq!(after(&app, &count, 249), 0);
        assert_eq!(after(&app, &count, 1), 1);
        ring.ring();
        assert_eq!(after(&app, &count, 0), 1, "No time has to pass");
        assert_eq!(after(&app, &count, 249), 0);
        assert_eq!(after(&app, &count, 1), 1, "The timer goes on");
    }

    #[test]
    fn a_burst_is_one_look_and_a_flood_is_no_more_work_than_the_timer() {
        let app = gpui::TestAppContext::single();
        let (ring, count) = looks(&app);
        for _ in 0..1000 {
            ring.ring();
        }
        assert_eq!(after(&app, &count, 0), 1);
        ring.ring();
        assert_eq!(after(&app, &count, 29), 0);
        assert_eq!(after(&app, &count, 1), 1, "The end of the burst follows 30 ms later");
        // Ten seconds of news every millisecond.
        let mut total = 0;
        for _ in 0..10_000 {
            ring.ring();
            total += after(&app, &count, 1);
        }
        assert!((38..=44).contains(&total), "{total}");
        // Then quiet again, and the next news is not held back.
        after(&app, &count, 600);
        ring.ring();
        assert_eq!(after(&app, &count, 0), 1);
    }
}
