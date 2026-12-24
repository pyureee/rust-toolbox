//! How far a download is and how fast it goes, for mods and for updates of the app.
use std::{
    collections::VecDeque,
    sync::mpsc::{self, RecvTimeoutError},
    time::{Duration, Instant},
};

/// How often something new is shown.
const STEP: Duration = Duration::from_millis(125);
/// The speed is the average over this long.
const WINDOW: Duration = Duration::from_secs(2);
/// Less than this says nothing about the speed yet.
const ENOUGH: Duration = Duration::from_millis(500);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Transfer {
    pub done: u64,
    /// 0 if nothing is downloaded, or if it isn't known yet.
    pub total: u64,
    /// Bytes per second, once it can be told.
    pub speed: Option<u64>,
}
impl Transfer {
    /// 0 to 99 while downloading. Nothing once it is all here and only has to be put in place.
    pub fn percent(&self) -> Option<u8> {
        (self.done < self.total).then(|| (u128::from(self.done) * 100 / u128::from(self.total)) as u8)
    }
    /// How much of the bar is filled, 0 to 1.
    pub fn part(&self) -> f32 {
        if self.total == 0 { 0. } else { (self.done as f64 / self.total as f64).min(1.) as f32 }
    }
}

/// Measures the speed out of how many bytes were there when.
#[derive(Default)]
struct Meter(VecDeque<(Instant, u64)>);
impl Meter {
    fn at(&mut self, now: Instant, done: u64, total: u64) -> Transfer {
        if self.0.back().is_some_and(|(_, before)| done < *before) {
            self.0.clear(); // It started over.
        }
        self.0.push_back((now, done));
        // The first one left is from right before the window.
        while self.0.get(1).is_some_and(|(time, _)| now.duration_since(*time) >= WINDOW) {
            self.0.pop_front();
        }
        let (since, before) = self.0[0];
        let time = now.duration_since(since);
        let speed = (time >= ENOUGH).then(|| ((done - before) as f64 / time.as_secs_f64()) as u64);
        Transfer { done, total, speed }
    }
}

/// Runs a download, which says how many bytes it has and will have. `show` gets that with the
/// speed: every now and then, also while nothing arrives, and at the end.
pub fn follow<T>(show: impl FnMut(Transfer) + Send, download: impl FnOnce(&mut dyn FnMut(u64, u64)) -> T) -> T {
    let (say, heard) = mpsc::channel();
    std::thread::scope(|scope| {
        scope.spawn(move || watch(&heard, show));
        // Dropped at the end, also if this panics: that ends the thread.
        let say = say;
        download(&mut |done, total| {
            let _ = say.send((done, total));
        })
    })
}
fn watch(heard: &mpsc::Receiver<(u64, u64)>, mut show: impl FnMut(Transfer)) {
    let Ok(mut latest) = heard.recv() else { return };
    let (mut meter, mut shown) = (Meter::default(), None);
    loop {
        let now = Instant::now();
        let transfer = meter.at(now, latest.0, latest.1);
        if shown.replace(transfer) != Some(transfer) {
            show(transfer);
        }
        loop {
            match heard.recv_timeout((now + STEP).saturating_duration_since(Instant::now())) {
                Ok(next) => latest = next,
                Err(RecvTimeoutError::Timeout) => break,
                Err(RecvTimeoutError::Disconnected) => {
                    let last = Transfer { done: latest.0, total: latest.1, ..transfer };
                    return if last != transfer { show(last) };
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_speed_is_steady_and_falls_when_nothing_arrives() {
        let (start, mut meter) = (Instant::now(), Meter::default());
        let mut at = |ms: u64, done| meter.at(start + Duration::from_millis(ms), done, 100_000_000).speed;
        // What was there already doesn't count, and neither does the very beginning.
        assert_eq!(at(0, 50_000_000), None);
        assert_eq!(at(0, 50_000_000), None);
        assert_eq!(at(400, 50_400_000), None);
        // 1 MB a second, in lumps.
        for step in 2..20 {
            let speed = at(step * 250, 50_000_000 + step / 2 * 500_000).unwrap();
            assert!((650_000..=1_250_000).contains(&speed), "{step}: {speed}");
        }
        // It stalls.
        let mut before = u64::MAX;
        for step in 20..26 {
            let speed = at(step * 250, 54_500_000).unwrap();
            assert!(speed <= before);
            before = speed;
        }
        assert_eq!(at(7000, 54_500_000), Some(0));
        // It has to start over.
        assert_eq!(at(7100, 0), None);
        assert_eq!(at(8100, 2_000_000), Some(2_000_000));
    }

    #[test]
    fn percent_and_bar_fit_every_size() {
        let of = |done, total| { let it = Transfer { done, total, speed: None }; (it.percent(), it.part()) };
        assert_eq!(of(0, 0), (None, 0.));
        assert_eq!(of(0, 10), (Some(0), 0.));
        assert_eq!(of(5, 10), (Some(50), 0.5));
        assert_eq!(of(999, 1000).0, Some(99));
        assert_eq!(of(10, 10), (None, 1.));
        assert_eq!(of(11, 10), (None, 1.));
        assert_eq!(of(u64::MAX - 1, u64::MAX).0, Some(99));
    }

    #[test]
    fn only_some_steps_are_shown_and_always_the_last() {
        let mut shown = Vec::new();
        let answer = follow(|transfer| shown.push(transfer), |progress| {
            (0..=10_000).for_each(|done| progress(done, 10_000));
            "done"
        });
        assert_eq!(answer, "done");
        assert!(shown.len() < 1000, "{}", shown.len());
        let last = shown.last().unwrap();
        assert_eq!((last.done, last.total), (10_000, 10_000));
        follow(|_| panic!("Nothing to show"), |_| ());
    }
}
