//! Work that waits for the server between its steps. Written as `async` functions and moved on from
//! `step`, which runs on every turn of the connection.
use super::{wire, Mod, Out};
use crate::packet;
use anyhow::Result;
use serde_json::Value;
use std::{
    collections::BTreeMap,
    future::{poll_fn, Future},
    pin::Pin,
    sync::{
        atomic::{AtomicU8, Ordering},
        Arc, Weak,
    },
    task::{Context, Poll, Waker},
};
use toolbox_core::Dispatch;

pub(super) type Task = Pin<Box<dyn Future<Output = ()> + Send>>;

/// What a task waits for.
#[derive(Debug, PartialEq)]
pub(super) enum Reply {
    Glyphs,
    Page,
    Polish,
    PolishList,
    Cards(i64),
    /// The servant with this number.
    Servant(String),
    /// These items are all worn.
    Worn(BTreeMap<u32, Value>),
}
const WAITING: u8 = 0;
const ANSWERED: u8 = 1;
const LATE: u8 = 2;
pub(super) type Awaited = (Reply, Weak<AtomicU8>);

/// Whether the reply came in time.
pub(super) struct Wait {
    outcome: Arc<AtomicU8>,
    timer: Option<u64>,
    this: Arc<Mod>,
}
impl Future for Wait {
    type Output = bool;
    fn poll(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<bool> {
        match self.outcome.load(Ordering::Acquire) {
            WAITING => Poll::Pending,
            outcome => Poll::Ready(outcome == ANSWERED),
        }
    }
}
impl Drop for Wait {
    fn drop(&mut self) {
        if let Some(timer) = self.timer {
            self.this.runtime.clone().cancel_timer(timer);
        }
    }
}

impl Mod {
    /// Starts to wait at once, so ask for the reply after this.
    pub(super) fn wait(self: &Arc<Self>, reply: Option<Reply>, ms: u64) -> Wait {
        let outcome = Arc::new(AtomicU8::new(WAITING));
        if let Some(reply) = reply {
            self.state().awaited.push((reply, Arc::downgrade(&outcome)));
        }
        let (late, this) = (outcome.clone(), Arc::downgrade(self));
        let timer = self.runtime.clone().timer(&self.owner, ms, None, move |_, dispatch, _| {
            let _ = late.compare_exchange(WAITING, LATE, Ordering::AcqRel, Ordering::Acquire);
            let Some(this) = this.upgrade() else { return Ok(()) };
            this.work.store(true, Ordering::Release);
            this.step(dispatch)
        });
        if timer.is_err() {
            outcome.store(LATE, Ordering::Release);
        }
        Wait { outcome, timer: timer.ok(), this: self.clone() }
    }
    pub(super) fn sleep(self: &Arc<Self>, ms: u64) -> Wait {
        self.wait(None, ms)
    }
    /// Something came from the server.
    pub(super) fn answer(&self, is: impl Fn(&Reply) -> bool) {
        let mut state = self.state();
        if state.awaited.is_empty() {
            return;
        }
        let mut awaited = std::mem::take(&mut state.awaited);
        // Looking at what is worn needs the state.
        drop(state);
        awaited.retain(|(reply, outcome)| {
            let Some(outcome) = outcome.upgrade() else { return false };
            let answered = is(reply);
            if answered {
                let _ = outcome.compare_exchange(WAITING, ANSWERED, Ordering::AcqRel, Ordering::Acquire);
                self.work.store(true, Ordering::Release);
            }
            !answered
        });
        self.state().awaited.append(&mut awaited);
    }
    pub(super) fn start(&self, task: impl Future<Output = ()> + Send + 'static) {
        self.tasks.lock().unwrap().push(Box::pin(task));
        self.work.store(true, Ordering::Release);
    }
    /// Names from the game's data files, `name (id)`, or just the id without an answer.
    pub(super) async fn names(self: &Arc<Self>, table: &'static str, ids: Vec<i64>) -> Vec<String> {
        let mut asked = Vec::new();
        for id in &ids {
            let known = self.state().names.contains_key(&(table, *id));
            if let (false, Some((broker, client, _))) = (known, &self.client) {
                let request = crate::query::Request {
                    query: format!("/{table}/String@id=?/"),
                    arguments: serde_json::json!([id]),
                    find_all: false,
                    children: false,
                    attribute_filter: Value::Null,
                };
                asked.extend(broker.request(*client, &self.owner, request, 1500).ok().map(|ticket| (*id, ticket)));
            }
        }
        if !asked.is_empty() {
            let _asking = Asking::new(self);
            let mut late = self.sleep(1500);
            poll_fn(|context| {
                asked.retain(|(id, ticket)| {
                    let Some(answer) = ticket.poll() else { return true };
                    let name = answer.ok().and_then(|row| Some(row["attributes"]["name"].as_str()?.to_owned()));
                    if let Some(name) = name.filter(|name| !name.is_empty()) {
                        self.state().names.insert((table, *id), format!("{name} ({id})"));
                    }
                    false
                });
                let done = asked.is_empty() || Pin::new(&mut late).poll(context).is_ready();
                if done { Poll::Ready(()) } else { Poll::Pending }
            })
            .await;
        }
        let state = self.state();
        ids.iter().map(|id| state.names.get(&(table, *id)).cloned().unwrap_or_else(|| id.to_string())).collect()
    }
    /// Moves everything on as far as it goes, and sends what came of it.
    pub(super) fn step(self: &Arc<Self>, dispatch: &mut Dispatch) -> Result<()> {
        loop {
            let actions = std::mem::take(&mut *self.screen.inbox.lock().unwrap());
            let any = !actions.is_empty();
            for action in actions {
                self.act(action);
            }
            let work = self.work.swap(false, Ordering::AcqRel);
            if work || any || self.asking.load(Ordering::Acquire) > 0 {
                let mut tasks = std::mem::take(&mut *self.tasks.lock().unwrap());
                tasks.retain_mut(|task| task.as_mut().poll(&mut Context::from_waker(Waker::noop())).is_pending());
                self.tasks.lock().unwrap().append(&mut tasks);
            }
            for out in std::mem::take(&mut *self.out.lock().unwrap()) {
                match out {
                    Out::Packet(packet) => {
                        self.debug(|| format!("sending {}", wire::hex(&packet)));
                        dispatch.write_raw_packet(true, packet)?;
                    }
                    Out::Event(name, version, event) => {
                        packet::send(dispatch, name, version, event)?;
                    }
                    Out::Say(text) => self.chat.message(dispatch, Some(&self.prefix), &text)?,
                }
            }
            if !self.work.load(Ordering::Acquire) {
                break;
            }
        }
        let due = {
            let mut state = self.state();
            let due = state.push_at.is_some_and(|at| at <= (self.clock)());
            if due {
                state.push_at = None;
            }
            due
        };
        if due {
            self.push();
        }
        Ok(())
    }
}
/// The broker answers without telling the mod, so it has to look.
struct Asking(Arc<Mod>);
impl Asking {
    fn new(this: &Arc<Mod>) -> Self {
        this.asking.fetch_add(1, Ordering::AcqRel);
        Self(this.clone())
    }
}
impl Drop for Asking {
    fn drop(&mut self) {
        self.0.asking.fetch_sub(1, Ordering::AcqRel);
    }
}
