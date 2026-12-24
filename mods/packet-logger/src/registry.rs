//! GPUI submits operations to the owning network actor. UI callbacks never
//! borrow Dispatch across threads or keep a stopped session alive implicitly.
use crate::capture::{Capture, Store};
use anyhow::{ensure, Context, Result};
use crossbeam_channel::{bounded, Sender};
use indexmap::IndexMap;
use serde_json::Value;
use std::{
    collections::{HashMap, VecDeque},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering},
        Arc, Mutex, Weak,
    },
    time::Duration,
};
use toolbox_plugin::{
    inspector::{Newest, Sessions, View},
    ports::Millis,
    transport::WakeSlot,
    Dispatch,
};
type Answer = std::result::Result<Value, String>;
struct Task {
    action: String,
    args: Value,
    reply: Sender<Answer>,
    live: Arc<AtomicBool>,
}
struct Endpoint {
    client: u64,
    label: String,
    capture: Arc<Capture>,
    active: AtomicBool,
    tasks: Mutex<VecDeque<Task>>,
    wake: WakeSlot,
}
impl Endpoint {
    fn close(&self) {
        self.active.store(false, Ordering::Release);
        for task in self.tasks.lock().unwrap().drain(..) {
            let _ = task
                .reply
                .try_send(Err("Packet Logger session is closed".into()));
        }
        self.capture.close();
    }
    fn request(&self, action: &str, args: Value, timeout: Duration) -> Result<Value> {
        let (reply, answer) = bounded(1);
        let live = Arc::new(AtomicBool::new(true));
        {
            let mut tasks = self.tasks.lock().unwrap();
            ensure!(
                self.active.load(Ordering::Acquire),
                "Packet Logger session is closed"
            );
            ensure!(tasks.len() < 256, "Packet Logger request queue is full");
            tasks.push_back(Task {
                action: action.into(),
                args,
                reply,
                live: live.clone(),
            });
        }
        let wake = self.wake.lock().unwrap().clone();
        if let Some(wake) = wake {
            wake();
        }
        let result = answer.recv_timeout(timeout);
        live.store(false, Ordering::Release);
        result
            .context("Packet Logger request timed out")?
            .map_err(anyhow::Error::msg)
    }
}
#[derive(Default)]
pub struct Registry {
    next: AtomicU64,
    session_count: AtomicUsize,
    generation: Arc<AtomicU64>,
    sessions: Mutex<IndexMap<u64, Arc<Endpoint>>>,
    stores: Mutex<HashMap<PathBuf, Weak<Store>>>,
}
pub struct Lease {
    id: u64,
    registry: Arc<Registry>,
    endpoint: Arc<Endpoint>,
}
impl Registry {
    pub fn attach(
        self: &Arc<Self>,
        root: &Path,
        client: u64,
        label: &str,
        clock: Millis,
        wake: WakeSlot,
        newest: Newest,
    ) -> Result<Arc<Lease>> {
        let store = {
            let mut stores = self.stores.lock().unwrap();
            if let Some(store) = stores.get(root).and_then(Weak::upgrade) {
                store
            } else {
                let store = Store::open(root)?;
                stores.insert(root.to_owned(), Arc::downgrade(&store));
                store
            }
        };
        let endpoint = Arc::new(Endpoint {
            client,
            label: label.into(),
            capture: Capture::new_with_generation(root, clock, store, newest, self.generation.clone()),
            active: AtomicBool::new(true),
            tasks: Mutex::new(VecDeque::new()),
            wake,
        });
        let id = self
            .next
            .fetch_update(Ordering::AcqRel, Ordering::Acquire, |value| {
                value.checked_add(1)
            })
            .map_err(|_| anyhow::anyhow!("Logger session ID exhausted"))?
            + 1;
        {
            let mut sessions = self.sessions.lock().unwrap();
            sessions.insert(id, endpoint.clone());
            self.session_count.store(sessions.len(), Ordering::Release);
        }
        self.generation.fetch_add(1, Ordering::Release);
        Ok(Arc::new(Lease {
            id,
            registry: self.clone(),
            endpoint,
        }))
    }
}
impl Sessions for Registry {
    fn generation(&self) -> u64 {
        self.generation.load(Ordering::Acquire)
    }
    fn snapshot(&self) -> Vec<View> {
        if self.session_count.load(Ordering::Acquire) == 0 {
            return Vec::new();
        }
        let sessions: Vec<_> = self
            .sessions
            .lock()
            .unwrap()
            .iter()
            .map(|(id, endpoint)| (*id, endpoint.clone()))
            .collect();
        sessions
            .into_iter()
            .filter(|(_, endpoint)| endpoint.active.load(Ordering::Acquire))
            .map(|(id, endpoint)| View {
                id,
                client: endpoint.client,
                label: endpoint.label.clone(),
                state: endpoint.capture.snapshot(),
            })
            .collect()
    }
    fn request(&self, id: u64, action: &str, args: Value, timeout: Duration) -> Result<Value> {
        let endpoint = self
            .sessions
            .lock()
            .unwrap()
            .get(&id)
            .cloned()
            .context("Packet Logger session is unavailable")?;
        endpoint.request(action, args, timeout)
    }
    fn stop(&self) {
        let endpoints: Vec<_> = {
            let mut sessions = self.sessions.lock().unwrap();
            self.session_count.store(0, Ordering::Release);
            sessions
                .drain(..)
                .map(|(_, endpoint)| endpoint)
                .collect()
        };
        for endpoint in endpoints {
            endpoint.close();
        }
        self.generation.fetch_add(1, Ordering::Release);
    }
}
impl Lease {
    pub fn id(&self) -> u64 {
        self.id
    }
    pub fn capture(&self) -> Arc<Capture> {
        self.endpoint.capture.clone()
    }
    pub fn poll(&self, dispatch: &mut Dispatch) {
        let tasks: Vec<_> = self.endpoint.tasks.lock().unwrap().drain(..).collect();
        for task in tasks {
            if !task.live.load(Ordering::Acquire) {
                continue;
            }
            let result = if self.endpoint.active.load(Ordering::Acquire) {
                self.endpoint
                    .capture
                    .action(dispatch, &task.action, &task.args)
                    .map_err(|error| format!("{error:#}"))
            } else {
                Err("Packet Logger session is closed".into())
            };
            let _ = task.reply.try_send(result);
        }
    }
    pub fn close(&self) {
        self.endpoint.close();
        let mut sessions = self.registry.sessions.lock().unwrap();
        sessions.shift_remove(&self.id);
        self.registry
            .session_count
            .store(sessions.len(), Ordering::Release);
        self.registry.generation.fetch_add(1, Ordering::Release);
    }
}
impl Drop for Lease {
    fn drop(&mut self) {
        self.close();
    }
}
