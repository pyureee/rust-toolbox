//! Keeps chat in order while translations come back in any order. Each channel has a line for
//! each way: incoming messages are translated at the same time but shown one after the other, your
//! own ones are translated and sent one at a time.
use crate::{
    cache::Cache,
    translate::{self, Outcome, Task},
    web::{Failure, Log, Web},
};
use anyhow::{Context as _, Result};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::sync::mpsc::{unbounded_channel, UnboundedReceiver, UnboundedSender};
use toolbox_plugin::transport::{Wake, WakeSlot};

/// One message in line. `T` is what its owner keeps with it.
struct Job<T> {
    id: u64,
    sending: bool,
    channel: String,
    started: bool,
    done: Option<Outcome>,
    kept: T,
}
pub struct Queue<T> {
    jobs: Vec<Job<T>>,
    next: u64,
}
impl<T> Default for Queue<T> {
    fn default() -> Self {
        Self { jobs: vec![], next: 0 }
    }
}
/// What to do next.
pub enum Next<T> {
    /// Translate this message now.
    Start(u64),
    /// It is this one's turn.
    Finish(T, Outcome),
}
impl<T> Queue<T> {
    pub fn add(&mut self, sending: bool, channel: &str, kept: T) {
        self.next += 1;
        self.jobs.push(Job { id: self.next, sending, channel: channel.into(), started: false, done: None, kept });
    }
    pub fn get(&mut self, id: u64) -> Option<&mut T> {
        self.jobs.iter_mut().find(|job| job.id == id).map(|job| &mut job.kept)
    }
    pub fn done(&mut self, id: u64, outcome: Outcome) {
        if let Some(job) = self.jobs.iter_mut().find(|job| job.id == id) {
            job.done = Some(outcome);
        }
    }
    pub fn next(&mut self) -> Option<Next<T>> {
        for at in 0..self.jobs.len() {
            let job = &self.jobs[at];
            let first = !self.jobs[..at].iter().any(|other| other.sending == job.sending && other.channel == job.channel);
            if first && job.done.is_some() {
                let job = self.jobs.remove(at);
                return Some(Next::Finish(job.kept, job.done?));
            }
            if !job.started && (first || !job.sending) {
                self.jobs[at].started = true;
                return Some(Next::Start(self.jobs[at].id));
            }
        }
        None
    }
    /// Takes out every message that `gone` says so of. Returns their numbers, and how many were your own.
    pub fn cancel(&mut self, gone: impl Fn(bool, &T) -> bool) -> (Vec<u64>, usize) {
        let (mut ids, mut own) = (vec![], 0);
        self.jobs.retain(|job| {
            let gone = gone(job.sending, &job.kept);
            if gone {
                ids.push(job.id);
                own += usize::from(job.sending);
            }
            !gone
        });
        (ids, own)
    }
}

enum Order {
    Start(u64, Box<Task>, Log),
    Cancel(u64),
}
/// Translates in the background.
pub struct Worker {
    orders: UnboundedSender<Order>,
    done: Arc<Mutex<Vec<(u64, Outcome)>>>,
}
impl Worker {
    pub fn new(web: Arc<dyn Web>, cache: Arc<Cache>, wake: WakeSlot) -> Result<Self> {
        let (orders, inbox) = unbounded_channel();
        let done = Arc::new(Mutex::default());
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build()?;
        let results = done.clone();
        let work = move || {
            runtime.block_on(work(inbox, web, cache, results, wake));
            // Looking up an address can't be stopped, so nobody waits for that.
            runtime.shutdown_background();
        };
        std::thread::Builder::new().name("translate-chat-ai".into()).spawn(work).context("Starting the translations")?;
        Ok(Self { orders, done })
    }
    pub fn start(&self, id: u64, task: Task, log: Log) {
        if self.orders.send(Order::Start(id, Box::new(task), log)).is_err() {
            let result = Err(Failure::new("The translations stopped"));
            self.done.lock().unwrap().push((id, Outcome { result, first_failure: None }));
        }
    }
    pub fn cancel(&self, ids: &[u64]) {
        for id in ids {
            let _ = self.orders.send(Order::Cancel(*id));
        }
    }
    pub fn take(&self) -> Vec<(u64, Outcome)> {
        std::mem::take(&mut self.done.lock().unwrap())
    }
}
/// Goes on until the [`Worker`] is dropped.
async fn work(
    mut inbox: UnboundedReceiver<Order>,
    web: Arc<dyn Web>,
    cache: Arc<Cache>,
    done: Arc<Mutex<Vec<(u64, Outcome)>>>,
    wake: WakeSlot,
) {
    let mut running = HashMap::new();
    loop {
        let save_in = cache.next_save();
        let order = tokio::select! {
            order = inbox.recv() => order,
            // Looks at the settings again now and then.
            () = tokio::time::sleep(save_in.unwrap_or(Duration::from_secs(600)).max(Duration::from_secs(1))) => {
                if cache.next_save().is_some_and(|left| left.is_zero()) {
                    let _ = cache.save();
                }
                continue;
            }
        };
        match order {
            None => break,
            Some(Order::Cancel(id)) => {
                if let Some(task) = running.remove(&id) {
                    tokio::task::AbortHandle::abort(&task);
                }
            }
            Some(Order::Start(id, task, log)) => {
                let (web, cache) = (web.clone(), cache.clone());
                let work = tokio::spawn(async move { translate::run(&*web, &cache, &log, &task).await });
                running.retain(|_, task| !task.is_finished());
                running.insert(id, work.abort_handle());
                let (done, wake) = (done.clone(), wake.clone());
                tokio::spawn(async move {
                    let outcome = match work.await {
                        Ok(outcome) => outcome,
                        Err(error) if error.is_cancelled() => return,
                        Err(error) => Outcome { result: Err(Failure::new(error.to_string())), first_failure: None },
                    };
                    done.lock().unwrap().push((id, outcome));
                    let wake: Option<Wake> = wake.lock().unwrap().clone();
                    if let Some(wake) = wake {
                        wake();
                    }
                });
            }
        }
    }
    let _ = cache.save();
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::translate::{From, Translated};

    fn drain(queue: &mut Queue<&'static str>) -> Vec<String> {
        std::iter::from_fn(|| queue.next())
            .map(|next| match next {
                Next::Start(id) => format!("start {id}"),
                Next::Finish(kept, _) => format!("finish {kept}"),
            })
            .collect()
    }
    fn outcome() -> Outcome {
        Outcome { result: Ok(Translated { text: String::new(), from: From::Service }), first_failure: None }
    }
    #[test]
    fn others_are_translated_together_and_shown_in_order() {
        let mut queue = Queue::default();
        queue.add(false, "a", "one");
        queue.add(false, "a", "two");
        queue.add(false, "b", "other");
        assert_eq!(drain(&mut queue), ["start 1", "start 2", "start 3"]);
        queue.done(2, outcome());
        queue.done(3, outcome());
        assert_eq!(drain(&mut queue), ["finish other"]);
        queue.done(1, outcome());
        assert_eq!(drain(&mut queue), ["finish one", "finish two"]);
    }
    #[test]
    fn your_own_go_one_at_a_time_in_each_channel() {
        let mut queue = Queue::default();
        queue.add(true, "a", "one");
        queue.add(true, "a", "two");
        queue.add(true, "b", "other");
        queue.add(false, "a", "theirs");
        assert_eq!(drain(&mut queue), ["start 1", "start 3", "start 4"]);
        queue.done(1, outcome());
        assert_eq!(drain(&mut queue), ["finish one", "start 2"]);
        assert_eq!(queue.cancel(|sending, _| sending), (vec![2, 3], 2));
        queue.done(2, outcome());
        assert!(drain(&mut queue).is_empty());
    }
}
