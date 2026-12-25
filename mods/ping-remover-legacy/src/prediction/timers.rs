//! Ping Remover's ordered timer queue without the source's 15ms busy-spin.
//! Its overflow clamp differs deliberately from Node's ordinary setTimeout.
use crate::{
    ports::Millis,
    runtime::{Owner, Runtime},
};
use anyhow::Result;
use std::{
    collections::{BTreeMap, HashMap},
    sync::{Arc, Mutex},
};
use toolbox_plugin::Dispatch;
type Callback = Arc<dyn Fn(&mut Dispatch) -> Result<()> + Send + Sync>;
struct State {
    next: u64,
    entries: BTreeMap<(i128, u64), Callback>,
    ids: HashMap<u64, i128>,
    wake: Option<u64>,
    running: bool,
    closed: bool,
    warnings: Vec<String>,
}
pub struct Queue {
    state: Mutex<State>,
    runtime: Runtime,
    owner: Owner,
    wall: Millis,
}
impl Queue {
    pub fn new(runtime: Runtime, owner: Owner, wall: Millis) -> Arc<Self> {
        Arc::new(Self {
            state: Mutex::new(State {
                next: 1,
                entries: BTreeMap::new(),
                ids: HashMap::new(),
                wake: None,
                running: false,
                closed: false,
                warnings: vec![],
            }),
            runtime,
            owner,
            wall,
        })
    }
    pub fn set(
        self: &Arc<Self>,
        mut delay: f64,
        callback: impl Fn(&mut Dispatch) -> Result<()> + Send + Sync + 'static,
    ) -> Result<Option<u64>> {
        let mut state = self.state.lock().unwrap();
        if state.closed || !self.owner.is_active() {
            return Ok(None);
        }
        if delay > 2147483647.0 {
            state
                .warnings
                .push(format!("TimeoutOverflowWarning: {delay}"));
            delay = 2147483647.0;
        }
        if !delay.is_finite() {
            delay = 0.0;
        }
        let goal = ((self.wall)() as f64 + delay).ceil() as i128;
        let id = state.next;
        state.next = state
            .next
            .checked_add(1)
            .ok_or_else(|| anyhow::anyhow!("Prediction timer ID exhausted"))?;
        state.entries.insert((goal, id), Arc::new(callback));
        state.ids.insert(id, goal);
        if state
            .entries
            .first_key_value()
            .is_some_and(|(key, _)| key.1 == id)
            && !state.running
        {
            self.arm(&mut state)?;
        }
        Ok(Some(id))
    }
    pub fn cancel(self: &Arc<Self>, id: Option<u64>) -> Result<bool> {
        let mut state = self.state.lock().unwrap();
        let Some(id) = id else { return Ok(false) };
        let Some(goal) = state.ids.remove(&id) else {
            return Ok(false);
        };
        let first = state
            .entries
            .first_key_value()
            .is_some_and(|(key, _)| *key == (goal, id));
        state.entries.remove(&(goal, id));
        if first && !state.running {
            self.arm(&mut state)?;
        }
        Ok(true)
    }
    fn arm(self: &Arc<Self>, state: &mut State) -> Result<()> {
        if let Some(wake) = state.wake.take() {
            self.runtime.clone().cancel_timer(wake);
        }
        if state.closed || !self.owner.is_active() {
            return Ok(());
        }
        if let Some((&(goal, _), _)) = state.entries.first_key_value() {
            let delay = goal
                .saturating_sub(i128::from((self.wall)()))
                .max(0)
                .min(i128::from(u64::MAX)) as u64;
            let weak = Arc::downgrade(self);
            state.wake = Some(self.runtime.clone().timer(
                &self.owner,
                delay,
                None,
                move |_, dispatch, _| {
                    if let Some(queue) = weak.upgrade() {
                        queue.wake(dispatch)?;
                    }
                    Ok(())
                },
            )?);
        }
        Ok(())
    }
    fn wake(self: &Arc<Self>, dispatch: &mut Dispatch) -> Result<()> {
        let callback = {
            let mut state = self.state.lock().unwrap();
            state.wake = None;
            if state.closed || !self.owner.is_active() {
                return Ok(());
            }
            let Some((&key, _)) = state.entries.first_key_value() else {
                return Ok(());
            };
            if key.0 > i128::from((self.wall)()) {
                self.arm(&mut state)?;
                return Ok(());
            }
            let callback = state.entries.remove(&key).unwrap();
            state.ids.remove(&key.1);
            state.running = true;
            callback
        };
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| callback(dispatch)));
        {
            let mut state = self.state.lock().unwrap();
            state.running = false;
            self.arm(&mut state)?;
        }
        match result {
            Ok(Ok(())) => {}
            Ok(Err(error)) => self
                .runtime
                .record_error(format!("Prediction timer callback: {error:#}")),
            Err(_) => self
                .runtime
                .record_error("Prediction timer callback panicked".into()),
        }
        Ok(())
    }
    pub fn close(&self) {
        let mut state = self.state.lock().unwrap();
        state.closed = true;
        if let Some(wake) = state.wake.take() {
            self.runtime.clone().cancel_timer(wake);
        }
        state.entries.clear();
        state.ids.clear();
    }
    pub fn len(&self) -> usize {
        self.state.lock().unwrap().entries.len()
    }
    pub fn warnings(&self) -> Vec<String> {
        self.state.lock().unwrap().warnings.clone()
    }
}
impl Drop for Queue {
    fn drop(&mut self) {
        self.close();
    }
}
