//! One owned input worker per Macro Maker session. It never enters Dispatch or
//! Runtime, so packet decoding and debug/UI work cannot hold up repeat delivery.
use super::{Binding, Gesture};
use anyhow::{Context, Result};
use crossbeam_channel::{bounded, Receiver, RecvTimeoutError, Sender};
use std::{
    sync::{
        atomic::{AtomicBool, AtomicU32, Ordering},
        Arc, Mutex,
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

pub struct RepeatRequest {
    pub binding: Binding,
    pub duration: Duration,
    pub interval: Duration,
    pub stop_on_cast: Option<(u32, Arc<AtomicU32>)>,
    pub keep_alive: Option<Arc<dyn Fn() -> bool + Send + Sync>>,
    /// Temporarily suppress taps without retiring a still-held repeater.
    pub pause: Option<Arc<AtomicBool>>,
    pub on_error: Arc<dyn Fn(String) + Send + Sync>,
}
impl RepeatRequest {
    fn allowed(&self) -> bool {
        self.stop_on_cast
            .as_ref()
            .is_none_or(|(skill, last)| last.load(Ordering::Acquire) == *skill)
            && self.keep_alive.as_ref().is_none_or(|check| check())
    }
}
struct Job {
    request: RepeatRequest,
    next: Instant,
    end: Instant,
}
enum Command {
    Add(Job),
    Stop,
}
pub(crate) struct Worker {
    sender: Sender<Command>,
    closed: Arc<AtomicBool>,
    thread: Mutex<Option<JoinHandle<()>>>,
}
type SendTap = Arc<dyn Fn(&Binding, Gesture) -> Result<bool> + Send + Sync>;
impl Worker {
    pub fn new(send: SendTap) -> Result<Self> {
        let (sender, receiver) = bounded(64);
        let closed = Arc::new(AtomicBool::new(false));
        let stopped = closed.clone();
        let thread = thread::Builder::new()
            .name("macro-repeat-input".into())
            .stack_size(256 * 1024)
            .spawn(move || run(receiver, stopped, send))?;
        Ok(Self {
            sender,
            closed,
            thread: Mutex::new(Some(thread)),
        })
    }
    pub fn start(&self, request: RepeatRequest) -> Result<()> {
        anyhow::ensure!(
            !self.closed.load(Ordering::Acquire),
            "Input repeater is closed"
        );
        anyhow::ensure!(
            !request.interval.is_zero(),
            "Repeat interval must be positive"
        );
        let now = Instant::now();
        let end = now
            .checked_add(request.duration)
            .context("Repeat duration overflow")?;
        self.sender
            .try_send(Command::Add(Job {
                request,
                next: now,
                end,
            }))
            .map_err(|_| anyhow::anyhow!("Native repeat queue is full or closed"))
    }
    pub fn close(&self) {
        self.closed.store(true, Ordering::Release);
        let _ = self.sender.try_send(Command::Stop);
        if let Some(thread) = self.thread.lock().unwrap().take() {
            let _ = thread.join();
        }
    }
}
impl Drop for Worker {
    fn drop(&mut self) {
        self.close();
    }
}
fn run(receiver: Receiver<Command>, closed: Arc<AtomicBool>, send: SendTap) {
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::System::Threading::{
            GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_ABOVE_NORMAL,
        };
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_ABOVE_NORMAL);
    }
    let mut jobs: Vec<Job> = Vec::new();
    let mut precision = None;
    while !closed.load(Ordering::Acquire) {
        let now = Instant::now();
        jobs.retain(|job| now < job.end && job.request.allowed());
        if jobs.is_empty() {
            precision = None;
        } else if precision.is_none() {
            precision = Some(Precision::new());
        }
        for job in &mut jobs {
            if closed.load(Ordering::Acquire) {
                return;
            }
            if now < job.next {
                continue;
            }
            // Re-check at delivery; no synthetic catch-up burst after a late wake.
            if !job.request.allowed() || job.request.pause.as_ref().is_some_and(|flag| flag.load(Ordering::Acquire)) {
                job.next = now.checked_add(job.request.interval).unwrap_or(job.end);
                continue;
            }
            if let Err(error) = send(&job.request.binding, Gesture::Tap) {
                (job.request.on_error)(format!("Native repeat input: {error:#}"));
                job.end = now;
            }
            job.next = Instant::now()
                .checked_add(job.request.interval)
                .unwrap_or(job.end);
        }
        let wait = jobs
            .iter()
            .map(|job| {
                job.next
                    .min(job.end)
                    .saturating_duration_since(Instant::now())
            })
            .min()
            .unwrap_or(Duration::from_millis(100));
        let command = if jobs.is_empty() {
            receiver.recv().map_err(|_| RecvTimeoutError::Disconnected)
        } else {
            receiver.recv_timeout(wait)
        };
        match command {
            Ok(Command::Add(job)) => {
                if jobs.len() < 256 {
                    jobs.push(job);
                } else {
                    (job.request.on_error)("Native repeat job limit reached".into());
                }
            }
            Ok(Command::Stop) | Err(RecvTimeoutError::Disconnected) => break,
            Err(RecvTimeoutError::Timeout) => {}
        }
    }
}
/// Process-local timer request, balanced and held only during active repeats.
struct Precision(bool);
impl Precision {
    fn new() -> Self {
        #[cfg(windows)]
        {
            Self(unsafe { windows_sys::Win32::Media::timeBeginPeriod(1) } == 0)
        }
        #[cfg(not(windows))]
        {
            Self(false)
        }
    }
}
impl Drop for Precision {
    fn drop(&mut self) {
        #[cfg(windows)]
        if self.0 {
            unsafe {
                windows_sys::Win32::Media::timeEndPeriod(1);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn focus_guard_suppresses_delivery_and_closing_an_active_job_joins_it() {
        let focused = Arc::new(AtomicBool::new(false));
        let check = focused.clone();
        let (sent, received) = bounded(1024);
        let worker = Worker::new(Arc::new(move |_, _| {
            if !check.load(Ordering::Acquire) { return Ok(false); }
            sent.send(()).unwrap(); Ok(true)
        })).unwrap();
        worker.start(RepeatRequest { binding:Binding::parse("1").unwrap(), duration:Duration::from_millis(500),
            interval:Duration::from_millis(1),stop_on_cast:None,keep_alive:None,pause:None,on_error:Arc::new(|e|panic!("{e}")) }).unwrap();
        assert!(received.recv_timeout(Duration::from_millis(25)).is_err());
        focused.store(true,Ordering::Release);
        received.recv_timeout(Duration::from_secs(2)).unwrap();
        worker.close();
        received.try_iter().for_each(drop);
        assert!(received.recv_timeout(Duration::from_millis(25)).is_err());
    }
    #[test]
    fn delivery_continues_without_packet_ticks_and_stops_on_next_cast_and_close() {
        let (sent, received) = bounded(1024);
        let worker = Worker::new(Arc::new(move |binding, gesture| {
            sent.send((binding.name.clone(), gesture, Instant::now()))
                .unwrap();
            Ok(true)
        }))
        .unwrap();
        let last = Arc::new(AtomicU32::new(36));
        worker
            .start(RepeatRequest {
                binding: Binding::parse("1").unwrap(),
                duration: Duration::from_millis(500),
                interval: Duration::from_millis(1),
                stop_on_cast: Some((36, last.clone())),
                keep_alive: None,
                pause: None,
                on_error: Arc::new(|error| panic!("{error}")),
            })
            .unwrap();
        for _ in 0..8 {
            assert_eq!(
                received.recv_timeout(Duration::from_secs(2)).unwrap().0,
                "1"
            );
        }
        // There has been no Runtime::advance or packet callback at all.
        last.store(37, Ordering::Release);
        thread::sleep(Duration::from_millis(25));
        received.try_iter().for_each(drop);
        assert!(received.recv_timeout(Duration::from_millis(25)).is_err());
        worker.close();
        assert!(received.recv_timeout(Duration::from_millis(10)).is_err());
    }
    #[test]
    fn duration_and_error_end_jobs_without_unbounded_retry() {
        let (sent, received) = bounded(32);
        let worker = Worker::new(Arc::new(move |_, _| {
            sent.send(()).unwrap();
            Ok(true)
        }))
        .unwrap();
        worker
            .start(RepeatRequest {
                binding: Binding::parse("f12").unwrap(),
                duration: Duration::from_millis(20),
                interval: Duration::from_millis(2),
                stop_on_cast: None,
                keep_alive: None,
                pause: None,
                on_error: Arc::new(|e| panic!("{e}")),
            })
            .unwrap();
        received.recv_timeout(Duration::from_secs(2)).unwrap();
        thread::sleep(Duration::from_millis(60));
        received.try_iter().for_each(drop);
        assert!(received.recv_timeout(Duration::from_millis(20)).is_err());
        worker.close();
        let (errors, reported) = bounded(2);
        let worker = Worker::new(Arc::new(|_, _| anyhow::bail!("recorded failure"))).unwrap();
        worker
            .start(RepeatRequest {
                binding: Binding::parse("1").unwrap(),
                duration: Duration::from_millis(500),
                interval: Duration::from_millis(1),
                stop_on_cast: None,
                keep_alive: None,
                pause: None,
                on_error: Arc::new(move |e| {
                    errors.send(e).unwrap();
                }),
            })
            .unwrap();
        assert!(reported
            .recv_timeout(Duration::from_secs(2))
            .unwrap()
            .contains("recorded failure"));
        assert!(reported.recv_timeout(Duration::from_millis(20)).is_err());
        worker.close();
    }
    #[test]
    fn keep_alive_stops_repeat_immediately_on_key_release() {
        let (sent, received) = bounded(1024);
        let worker = Worker::new(Arc::new(move |binding, _| {
            sent.send(binding.name.clone()).unwrap();
            Ok(true)
        }))
        .unwrap();
        let held = Arc::new(AtomicBool::new(true));
        let check = held.clone();
        worker
            .start(RepeatRequest {
                binding: Binding::parse("1").unwrap(),
                duration: Duration::from_secs(5),
                interval: Duration::from_millis(1),
                stop_on_cast: None,
                keep_alive: Some(Arc::new(move || check.load(Ordering::Acquire))),
                pause: None,
                on_error: Arc::new(|e| panic!("{e}")),
            })
            .unwrap();
        for _ in 0..5 {
            assert_eq!(received.recv_timeout(Duration::from_secs(2)).unwrap(), "1");
        }
        held.store(false, Ordering::Release);
        thread::sleep(Duration::from_millis(20));
        received.try_iter().for_each(drop);
        assert!(received.recv_timeout(Duration::from_millis(20)).is_err());
        worker.close();
    }

    #[test]
    fn chat_pause_stops_live_taps_and_resumes_the_same_held_job() {
        let (sent, received) = bounded(256);
        let worker = Worker::new(Arc::new(move |_, _| {
            let _ = sent.try_send(());
            Ok(true)
        }))
        .unwrap();
        let paused = Arc::new(AtomicBool::new(false));
        let held = Arc::new(AtomicBool::new(true));
        let check = held.clone();
        worker.start(RepeatRequest {
            binding: Binding::parse("q").unwrap(),
            duration: Duration::from_secs(10),
            interval: Duration::from_millis(2),
            stop_on_cast: None,
            keep_alive: Some(Arc::new(move || check.load(Ordering::Acquire))),
            pause: Some(paused.clone()),
            on_error: Arc::new(|error| panic!("{error}")),
        }).unwrap();
        received.recv_timeout(Duration::from_secs(2)).unwrap();
        paused.store(true, Ordering::Release);
        thread::sleep(Duration::from_millis(25));
        received.try_iter().for_each(drop);
        assert!(received.recv_timeout(Duration::from_millis(25)).is_err());
        paused.store(false, Ordering::Release);
        received.recv_timeout(Duration::from_secs(2)).unwrap();
        paused.store(true, Ordering::Release);
        held.store(false, Ordering::Release);
        thread::sleep(Duration::from_millis(25));
        received.try_iter().for_each(drop);
        paused.store(false, Ordering::Release);
        assert!(received.recv_timeout(Duration::from_millis(25)).is_err());
        worker.close();
    }
}
