//! Cloneable session resource handle. Locks are never held during callbacks.
use anyhow::{ensure, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    sync::{
        atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering},
        Arc, Mutex,
    },
};
use toolbox_core::{
    CowHookOutcome, Dispatch, EventMetadata, FieldValue, HookOptions, PacketView,
    ParsedHookOutcome, RawHookOutcome,
};
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Scope {
    Global,
    Client(u64),
    Network(u64),
}
#[derive(Clone, Debug)]
pub struct Owner {
    id: u64,
    pub module: String,
    pub scope: Scope,
    tag: String,
    active: Arc<AtomicBool>,
}
impl Owner {
    pub fn is_active(&self) -> bool {
        self.active.load(Ordering::Acquire)
    }
    pub fn hook_tag(&self) -> &str {
        &self.tag
    }
    pub(crate) fn identity(&self) -> usize {
        Arc::as_ptr(&self.active) as usize
    }
}
type Callback = Arc<dyn Fn(&mut Runtime, &mut Dispatch, &Value) -> Result<()> + Send + Sync>;
type Command = Arc<dyn Fn(&mut Runtime, &mut Dispatch, &[String]) -> Result<Value> + Send + Sync>;
#[derive(Clone)]
struct Subscription {
    id: u64,
    owner: Arc<Owner>,
    callback: Callback,
    once: bool,
}
struct Timer {
    owner: Arc<Owner>,
    deadline: u64,
    interval: Option<u64>,
    callback: Callback,
}
struct CommandEntry {
    owner: Arc<Owner>,
    callback: Command,
}

// Snapshot IDs, not callbacks: a callback may cancel another pending ID or
// enqueue new work for the next pass. The common small batch stays on-stack.
#[derive(Default)]
struct PendingIds {
    head: [u64; 8],
    used: usize,
    tail: Vec<u64>,
}
impl PendingIds {
    fn push(&mut self, id: u64) {
        if self.used < self.head.len() {
            self.head[self.used] = id;
            self.used += 1;
        } else {
            self.tail.push(id);
        }
    }
    fn iter(&self) -> impl Iterator<Item = u64> + '_ {
        self.head[..self.used].iter().chain(&self.tail).copied()
    }
}

#[derive(Default)]
struct State {
    next: u64,
    // Keep one internal owner per generation. A timer tick or command should
    // only pin the owner, never copy the module and hook-tag strings.
    owners: HashMap<(String, Scope), Arc<Owner>>,
    active_owners: HashMap<usize, Arc<Owner>>,
    events: HashMap<String, Arc<Vec<Subscription>>>,
    timers: BTreeMap<u64, Timer>,
    timer_deadlines: BTreeSet<(u64, u64)>,
    deferred: BTreeMap<u64, (Arc<Owner>, Callback)>,
    commands: HashMap<String, CommandEntry>,
    clock: Option<Arc<dyn Fn() -> u64 + Send + Sync>>,
    now: u64,
    errors: Vec<String>,
}
impl State {
    fn id(&mut self) -> Result<u64> {
        self.next = self
            .next
            .checked_add(1)
            .context("Native resource ID exhausted")?;
        Ok(self.next)
    }
    fn valid(&self, owner: &Owner) -> bool {
        owner.is_active() && self.active_owners.contains_key(&owner.identity())
    }
    fn binding(&self, owner: &Owner) -> Result<Arc<Owner>> {
        self.active_owners
            .get(&owner.identity())
            .filter(|binding| binding.is_active())
            .cloned()
            .context("Module scope is unloaded")
    }
    fn now(&self) -> u64 {
        self.clock.as_ref().map(|clock| clock()).unwrap_or(self.now)
    }
}
#[derive(Clone, Default)]
pub struct Runtime {
    state: Arc<Mutex<State>>,
    depth: Arc<AtomicUsize>,
    error_seq: Arc<AtomicU64>,
}
struct Depth(Arc<AtomicUsize>);
impl Drop for Depth {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::AcqRel);
    }
}
impl Runtime {
    pub fn owner(&self, module: &str, scope: &Scope) -> Option<Owner> {
        self.state
            .lock()
            .unwrap()
            .owners
            .get(&(module.to_lowercase(), scope.clone()))
            .map(|owner| owner.as_ref().clone())
    }
    fn enter(&self) -> Result<Depth> {
        let depth = self.depth.fetch_add(1, Ordering::AcqRel);
        if depth >= 64 {
            self.depth.fetch_sub(1, Ordering::AcqRel);
            anyhow::bail!("Native callback nesting limit exceeded");
        }
        Ok(Depth(self.depth.clone()))
    }
    pub fn set_clock(&self, clock: Arc<dyn Fn() -> u64 + Send + Sync>) {
        self.state.lock().unwrap().clock = Some(clock);
    }
    pub fn load(&mut self, module: &str, scope: Scope) -> Result<Owner> {
        let mut state = self.state.lock().unwrap();
        ensure!(!module.is_empty(), "Module ID is empty");
        let key = (module.to_lowercase(), scope.clone());
        ensure!(
            !state.owners.contains_key(&key),
            "Module scope is already loaded"
        );
        let id = state.id()?;
        let owner = Owner {
            id,
            module: key.0.clone(),
            scope,
            tag: format!("native:{}:{id}", key.0),
            active: Arc::new(AtomicBool::new(true)),
        };
        let binding = Arc::new(owner.clone());
        state.active_owners.insert(owner.identity(), binding.clone());
        state.owners.insert(key, binding);
        Ok(owner)
    }
    pub fn unload(&mut self, owner: &Owner, dispatch: &mut Dispatch) -> bool {
        {
            let mut state = self.state.lock().unwrap();
            if !state.valid(owner) {
                return false;
            }
            owner.active.store(false, Ordering::Release);
            state.active_owners.remove(&owner.identity());
            state
                .owners
                .remove(&(owner.module.clone(), owner.scope.clone()));
            state.commands.retain(|_, entry| entry.owner.id != owner.id);
            let removed_timers: Vec<(u64, u64)> = state
                .timers
                .iter()
                .filter(|(_, entry)| entry.owner.id == owner.id)
                .map(|(&id, entry)| (entry.deadline, id))
                .collect();
            for (deadline, id) in removed_timers {
                state.timers.remove(&id);
                state.timer_deadlines.remove(&(deadline, id));
            }
            state.deferred.retain(|_, (entry, _)| entry.id != owner.id);
            for entries in state.events.values_mut() {
                Arc::make_mut(entries).retain(|entry| entry.owner.id != owner.id);
            }
        }
        dispatch.unhook_module(owner.hook_tag());
        true
    }
    pub fn shutdown(&mut self, dispatch: &mut Dispatch) {
        let mut owners: Vec<_> = self
            .state
            .lock()
            .unwrap()
            .owners
            .values()
            .cloned()
            .collect();
        owners.sort_by_key(|owner| std::cmp::Reverse(owner.id));
        for owner in owners {
            self.unload(&owner, dispatch);
        }
    }
    pub fn hook_event<F>(
        &mut self,
        owner: &Owner,
        dispatch: &mut Dispatch,
        name: &str,
        options: HookOptions,
        callback: F,
    ) -> Result<u64>
    where
        F: Fn(&mut Dispatch, &EventMetadata) -> Option<bool> + Send + Sync + 'static,
    {
        ensure!(
            self.state.lock().unwrap().valid(owner),
            "Module scope is unloaded"
        );
        dispatch.hook_event(owner.hook_tag(), name, options, callback)
    }
    pub fn hook_raw<F>(
        &mut self,
        owner: &Owner,
        dispatch: &mut Dispatch,
        name: &str,
        options: HookOptions,
        callback: F,
    ) -> Result<u64>
    where
        F: Fn(&mut Dispatch, u16, &[u8], bool, bool, &EventMetadata) -> RawHookOutcome
            + Send
            + Sync
            + 'static,
    {
        ensure!(
            self.state.lock().unwrap().valid(owner),
            "Module scope is unloaded"
        );
        dispatch.hook_raw(owner.hook_tag(), name, options, callback)
    }
    pub fn hook_parsed<F>(
        &mut self,
        owner: &Owner,
        dispatch: &mut Dispatch,
        name: &str,
        version: u32,
        options: HookOptions,
        callback: F,
    ) -> Result<u64>
    where
        F: Fn(
                &mut Dispatch,
                &mut BTreeMap<String, FieldValue>,
                bool,
                &EventMetadata,
            ) -> ParsedHookOutcome
            + Send
            + Sync
            + 'static,
    {
        ensure!(
            self.state.lock().unwrap().valid(owner),
            "Module scope is unloaded"
        );
        dispatch.hook_parsed(owner.hook_tag(), name, Some(version), options, callback)
    }
    pub fn hook_parsed_readonly<F>(
        &mut self,
        owner: &Owner,
        dispatch: &mut Dispatch,
        name: &str,
        version: u32,
        options: HookOptions,
        callback: F,
    ) -> Result<u64>
    where
        F: Fn(&mut Dispatch, &BTreeMap<String, FieldValue>, bool, &EventMetadata) -> Option<bool>
            + Send
            + Sync
            + 'static,
    {
        ensure!(
            self.state.lock().unwrap().valid(owner),
            "Module scope is unloaded"
        );
        dispatch.hook_parsed_readonly(owner.hook_tag(), name, Some(version), options, callback)
    }
    pub fn hook_lazy_readonly<F>(
        &mut self,
        owner: &Owner,
        dispatch: &mut Dispatch,
        name: &str,
        version: u32,
        options: HookOptions,
        callback: F,
    ) -> Result<u64>
    where
        F: Fn(&mut Dispatch, &mut PacketView<'_>, bool, &EventMetadata) -> Option<bool>
            + Send
            + Sync
            + 'static,
    {
        ensure!(
            self.state.lock().unwrap().valid(owner),
            "Module scope is unloaded"
        );
        dispatch.hook_lazy_readonly(owner.hook_tag(), name, Some(version), options, callback)
    }
    pub fn hook_lazy_cow<F>(
        &mut self,
        owner: &Owner,
        dispatch: &mut Dispatch,
        name: &str,
        version: u32,
        options: HookOptions,
        callback: F,
    ) -> Result<u64>
    where
        F: Fn(&mut Dispatch, &mut PacketView<'_>, bool, &EventMetadata) -> CowHookOutcome
            + Send
            + Sync
            + 'static,
    {
        ensure!(
            self.state.lock().unwrap().valid(owner),
            "Module scope is unloaded"
        );
        dispatch.hook_lazy_cow(owner.hook_tag(), name, Some(version), options, callback)
    }
    pub fn hook_parsed_cow<F>(
        &mut self,
        owner: &Owner,
        dispatch: &mut Dispatch,
        name: &str,
        version: u32,
        options: HookOptions,
        callback: F,
    ) -> Result<u64>
    where
        F: Fn(&mut Dispatch, &BTreeMap<String, FieldValue>, bool, &EventMetadata) -> CowHookOutcome
            + Send
            + Sync
            + 'static,
    {
        ensure!(
            self.state.lock().unwrap().valid(owner),
            "Module scope is unloaded"
        );
        dispatch.hook_parsed_cow(owner.hook_tag(), name, Some(version), options, callback)
    }
    pub fn on<F>(&mut self, owner: &Owner, event: &str, once: bool, callback: F) -> Result<u64>
    where
        F: Fn(&mut Runtime, &mut Dispatch, &Value) -> Result<()> + Send + Sync + 'static,
    {
        let mut state = self.state.lock().unwrap();
        let owner = state.binding(owner)?;
        let id = state.id()?;
        Arc::make_mut(state.events.entry(event.into()).or_default())
            .push(Subscription {
                id,
                owner,
                callback: Arc::new(callback),
                once,
            });
        Ok(id)
    }
    pub fn off(&mut self, id: u64) {
        for entries in self.state.lock().unwrap().events.values_mut() {
            Arc::make_mut(entries).retain(|entry| entry.id != id);
        }
    }
    pub(crate) fn has_listeners(&self, event: &str) -> bool {
        self.state
            .lock()
            .unwrap()
            .events
            .get(event)
            .is_some_and(|entries| !entries.is_empty())
    }
    pub fn emit(&mut self, dispatch: &mut Dispatch, event: &str, value: &Value) {
        let Ok(_depth) = self.enter() else {
            self.error("Native event nesting limit exceeded".into());
            return;
        };
        let Some(entries) = self
            .state
            .lock()
            .unwrap()
            .events
            .get(event)
            .cloned() else { return };
        for entry in entries.iter() {
            if entry.once {
                self.off(entry.id);
            }
            self.invoke(dispatch, &entry.owner, value, &entry.callback);
        }
    }
    fn error(&self, error: String) {
        let mut state = self.state.lock().unwrap();
        if state.errors.len() == 64 {
            state.errors.remove(0);
        }
        state.errors.push(error);
        self.error_seq.fetch_add(1, Ordering::Release);
    }
    #[inline]
    pub fn error_generation(&self) -> u64 {
        self.error_seq.load(Ordering::Acquire)
    }
    pub fn errors(&self) -> Vec<String> {
        self.state.lock().unwrap().errors.clone()
    }
    pub fn record_error(&self, error: String) {
        self.error(error);
    }
    fn invoke(
        &mut self,
        dispatch: &mut Dispatch,
        owner: &Owner,
        value: &Value,
        callback: &Callback,
    ) {
        let mut handle = self.clone();
        match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            callback(&mut handle, dispatch, value)
        })) {
            Ok(Ok(())) => {}
            Ok(Err(error)) => self.error(format!("{}: {error:#}", owner.module)),
            Err(_) => self.error(format!("{}: callback panicked", owner.module)),
        }
    }
    pub fn timer<F>(
        &mut self,
        owner: &Owner,
        delay_ms: u64,
        interval_ms: Option<u64>,
        callback: F,
    ) -> Result<u64>
    where
        F: Fn(&mut Runtime, &mut Dispatch, &Value) -> Result<()> + Send + Sync + 'static,
    {
        let mut state = self.state.lock().unwrap();
        let deadline = state
            .now()
            .checked_add(delay_ms)
            .context("Timer deadline overflow")?;
        let owner = state.binding(owner)?;
        ensure!(
            state.timers.len() + state.deferred.len() < 4096,
            "Native timer limit exceeded"
        );
        ensure!(interval_ms != Some(0), "Interval must be positive");
        let id = state.id()?;
        state.timers.insert(
            id,
            Timer {
                owner,
                deadline,
                interval: interval_ms,
                callback: Arc::new(callback),
            },
        );
        state.timer_deadlines.insert((deadline, id));
        Ok(id)
    }
    pub fn defer<F>(&mut self, owner: &Owner, callback: F) -> Result<u64>
    where
        F: Fn(&mut Runtime, &mut Dispatch, &Value) -> Result<()> + Send + Sync + 'static,
    {
        let mut state = self.state.lock().unwrap();
        let owner = state.binding(owner)?;
        ensure!(
            state.timers.len() + state.deferred.len() < 4096,
            "Native timer limit exceeded"
        );
        let id = state.id()?;
        state
            .deferred
            .insert(id, (owner, Arc::new(callback)));
        Ok(id)
    }
    pub fn cancel_timer(&mut self, id: u64) -> bool {
        let mut state = self.state.lock().unwrap();
        let removed_timer = if let Some(timer) = state.timers.remove(&id) {
            state.timer_deadlines.remove(&(timer.deadline, id));
            true
        } else {
            false
        };
        removed_timer | state.deferred.remove(&id).is_some()
    }
    pub fn advance(&mut self, dispatch: &mut Dispatch, now: u64) -> Result<usize> {
        let mut due = PendingIds::default();
        {
            let mut state = self.state.lock().unwrap();
            ensure!(now >= state.now, "Monotonic clock moved backwards");
            state.now = now;
            if state
                .timer_deadlines
                .first()
                .is_some_and(|&(deadline, _)| deadline <= now)
            {
                for &(deadline, id) in &state.timer_deadlines {
                    if deadline > now {
                        break;
                    }
                    due.push(id);
                }
            } else if state.deferred.is_empty() {
                return Ok(0);
            }
        }
        let mut fired = 0;
        for id in due.iter() {
            let timer = {
                let mut state = self.state.lock().unwrap();
                let Some(timer) = state.timers.remove(&id) else {
                    continue;
                };
                state.timer_deadlines.remove(&(timer.deadline, id));
                if !state.valid(&timer.owner) {
                    continue;
                }
                if let Some(interval) = timer.interval {
                    let next = now
                        .checked_add(interval)
                        .context("Timer deadline overflow")?;
                    state.timers.insert(
                        id,
                        Timer {
                            owner: timer.owner.clone(),
                            deadline: next,
                            interval: Some(interval),
                            callback: timer.callback.clone(),
                        },
                    );
                    state.timer_deadlines.insert((next, id));
                }
                timer
            };
            self.invoke(dispatch, &timer.owner, &Value::Null, &timer.callback);
            fired += 1;
        }
        let mut ids = PendingIds::default();
        {
            let state = self.state.lock().unwrap();
            for &id in state.deferred.keys() {
                ids.push(id);
            }
        }
        for id in ids.iter() {
            let callback = {
                let mut state = self.state.lock().unwrap();
                state
                    .deferred
                    .remove(&id)
                    .filter(|(owner, _)| state.valid(owner))
            };
            if let Some((owner, callback)) = callback {
                self.invoke(dispatch, &owner, &Value::Null, &callback);
                fired += 1;
            }
        }
        Ok(fired)
    }
    pub fn register_command<F>(
        &mut self,
        owner: &Owner,
        aliases: &[&str],
        callback: F,
    ) -> Result<()>
    where
        F: Fn(&mut Runtime, &mut Dispatch, &[String]) -> Result<Value> + Send + Sync + 'static,
    {
        let mut state = self.state.lock().unwrap();
        let owner = state.binding(owner)?;
        let names: Vec<_> = aliases.iter().map(|alias| alias.to_lowercase()).collect();
        let mut unique = std::collections::HashSet::new();
        ensure!(
            !names.is_empty()
                && names.iter().all(|name| !name.is_empty()
                    && unique.insert(name)
                    && !state.commands.contains_key(name)),
            "Command alias is empty or already registered"
        );
        let callback: Command = Arc::new(callback);
        for name in names {
            state.commands.insert(
                name,
                CommandEntry {
                    owner: owner.clone(),
                    callback: callback.clone(),
                },
            );
        }
        Ok(())
    }
    /// The module that owns a registered command name, if any (read-only bookkeeping).
    pub fn command_owner(&self, name: &str) -> Option<String> {
        let state = self.state.lock().unwrap();
        state
            .commands
            .get(&name.to_lowercase())
            .filter(|entry| state.valid(&entry.owner))
            .map(|entry| entry.owner.module.clone())
    }
    pub fn execute(&mut self, dispatch: &mut Dispatch, args: &[String]) -> Result<Option<Value>> {
        let Some(name) = args.first() else {
            return Ok(None);
        };
        let canonical = if name.is_ascii() && !name.bytes().any(|byte| byte.is_ascii_uppercase()) {
            std::borrow::Cow::Borrowed(name.as_str())
        } else {
            std::borrow::Cow::Owned(name.to_lowercase())
        };
        let (owner, callback) = {
            let state = self.state.lock().unwrap();
            let Some(entry) = state.commands.get(canonical.as_ref()) else {
                return Ok(None);
            };
            ensure!(state.valid(&entry.owner), "Command owner is unloaded");
            (entry.owner.clone(), entry.callback.clone())
        };
        let _depth = self.enter()?;
        let mut handle = self.clone();
        match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            callback(&mut handle, dispatch, &args[1..])
        })) {
            Ok(result) => result.map(Some),
            Err(_) => anyhow::bail!("{}: command panicked", owner.module),
        }
    }
    pub fn complete<F>(
        &mut self,
        dispatch: &mut Dispatch,
        owner: &Owner,
        value: &Value,
        callback: F,
    ) -> Result<bool>
    where
        F: FnOnce(&mut Runtime, &mut Dispatch, &Value) -> Result<()>,
    {
        if !self.state.lock().unwrap().valid(owner) {
            return Ok(false);
        }
        let mut handle = self.clone();
        callback(&mut handle, dispatch, value)?;
        Ok(true)
    }
    pub fn resource_counts(&self) -> (usize, usize, usize, usize) {
        let state = self.state.lock().unwrap();
        (
            state.owners.len(),
            state.timers.len() + state.deferred.len(),
            state.commands.len(),
            state.events.values().map(|entries| entries.len()).sum(),
        )
    }
    pub fn wait_duration(&self, maximum: std::time::Duration) -> std::time::Duration {
        let state = self.state.lock().unwrap();
        if !state.deferred.is_empty() {
            return std::time::Duration::ZERO;
        }
        let next = state.timer_deadlines.iter().find_map(|&(deadline, id)| {
            state
                .timers
                .get(&id)
                .is_some_and(|timer| timer.owner.is_active())
                .then_some(deadline)
        });
        let Some(next) = next else {
            return maximum;
        };
        let now = state.now();
        std::time::Duration::from_millis(next.saturating_sub(now)).min(maximum)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;
    use toolbox_core::{PaddingTable, ProtocolCatalog};
    fn dispatch() -> Dispatch {
        let mut dispatch = Dispatch::new(
            Arc::new(ProtocolCatalog::default()),
            Arc::new(PaddingTable::default()),
            1,
            100,
            0,
            "pc",
            false,
        );
        dispatch.add_opcode("EVENT", 1);
        dispatch
    }
    #[test]
    fn owned_hooks_preserve_the_current_group_when_another_owner_unloads() {
        let runtime = Arc::new(Mutex::new(Runtime::default()));
        let mut dispatch = dispatch();
        let first = runtime
            .lock()
            .unwrap()
            .load("first", Scope::Network(1))
            .unwrap();
        let second = runtime
            .lock()
            .unwrap()
            .load("second", Scope::Network(1))
            .unwrap();
        let shared = runtime.clone();
        let target = second.clone();
        runtime
            .lock()
            .unwrap()
            .hook_event(
                &first,
                &mut dispatch,
                "EVENT",
                HookOptions::default(),
                move |dispatch, _| {
                    shared.lock().unwrap().unload(&target, dispatch);
                    None
                },
            )
            .unwrap();
        let count = Arc::new(Mutex::new(0));
        let observed = count.clone();
        runtime
            .lock()
            .unwrap()
            .hook_event(
                &second,
                &mut dispatch,
                "EVENT",
                HookOptions::default(),
                move |_, _| {
                    *observed.lock().unwrap() += 1;
                    None
                },
            )
            .unwrap();
        dispatch.handle(vec![4, 0, 1, 0], true, false).unwrap();
        dispatch.handle(vec![4, 0, 1, 0], true, false).unwrap();
        assert_eq!(*count.lock().unwrap(), 1);
        assert!(!second.is_active());
        runtime.lock().unwrap().shutdown(&mut dispatch);
    }
    #[test]
    fn unload_revokes_all_resources_and_old_generation_completions() {
        let mut runtime = Runtime::default();
        let mut dispatch = dispatch();
        let owner = runtime.load("camera", Scope::Network(1)).unwrap();
        runtime
            .hook_event(
                &owner,
                &mut dispatch,
                "EVENT",
                HookOptions::default(),
                |_, _| Some(false),
            )
            .unwrap();
        runtime
            .on(&owner, "event", false, |_, _, _| Ok(()))
            .unwrap();
        runtime
            .timer(&owner, 100, Some(10), |_, _, _| Ok(()))
            .unwrap();
        runtime
            .register_command(&owner, &["camera", "cam"], |_, _, _| Ok(Value::Bool(true)))
            .unwrap();
        assert_eq!(
            dispatch.handle(vec![4, 0, 1, 0], true, false).unwrap(),
            None
        );
        assert!(runtime.unload(&owner, &mut dispatch));
        assert_eq!(runtime.resource_counts(), (0, 0, 0, 0));
        let current = runtime.load("camera", Scope::Network(1)).unwrap();
        assert!(!runtime
            .complete(&mut dispatch, &owner, &Value::Null, |_, _, _| panic!(
                "stale"
            ))
            .unwrap());
        assert!(runtime
            .complete(&mut dispatch, &current, &Value::Null, |_, _, _| Ok(()))
            .unwrap());
        assert!(runtime
            .execute(&mut dispatch, &["cam".into()])
            .unwrap()
            .is_none());
        assert!(dispatch
            .handle(vec![4, 0, 1, 0], true, false)
            .unwrap()
            .is_some());
    }
    #[test]
    fn timers_order_repeat_self_cancel_and_defer_new_zero_delay_timers() {
        let mut runtime = Runtime::default();
        let mut dispatch = dispatch();
        let owner = runtime.load("test", Scope::Global).unwrap();
        let trace = Arc::new(std::sync::Mutex::new(vec![]));
        let out = trace.clone();
        runtime
            .timer(&owner, 10, None, move |_, _, _| {
                out.lock().unwrap().push(1);
                Ok(())
            })
            .unwrap();
        let out = trace.clone();
        let timer_owner = owner.clone();
        runtime
            .timer(&owner, 10, None, move |runtime, _, _| {
                out.lock().unwrap().push(2);
                let out = out.clone();
                runtime.timer(&timer_owner, 0, None, move |_, _, _| {
                    out.lock().unwrap().push(3);
                    Ok(())
                })?;
                Ok(())
            })
            .unwrap();
        assert_eq!(runtime.advance(&mut dispatch, 9).unwrap(), 0);
        assert_eq!(runtime.advance(&mut dispatch, 10).unwrap(), 2);
        assert_eq!(*trace.lock().unwrap(), [1, 2]);
        assert_eq!(runtime.advance(&mut dispatch, 10).unwrap(), 1);
        assert_eq!(*trace.lock().unwrap(), [1, 2, 3]);
        let id = Arc::new(Mutex::new(0));
        let captured = id.clone();
        let interval = runtime
            .timer(&owner, 1, Some(1), move |runtime, _, _| {
                runtime.cancel_timer(*captured.lock().unwrap());
                Ok(())
            })
            .unwrap();
        *id.lock().unwrap() = interval;
        assert_eq!(runtime.advance(&mut dispatch, 11).unwrap(), 1);
        assert_eq!(runtime.advance(&mut dispatch, 99).unwrap(), 0);
        assert!(runtime.advance(&mut dispatch, 98).is_err());
    }
    #[test]
    fn pending_batches_preserve_order_cancellation_and_generation_across_inline_limit() {
        let mut runtime = Runtime::default();
        let mut dispatch = dispatch();
        let owner = runtime.load("Timed", Scope::Global).unwrap();
        let mut other = Runtime::default();
        let foreign = other.load("Timed", Scope::Global).unwrap();
        assert!(runtime.timer(&foreign, 0, None, |_, _, _| Ok(())).is_err());
        let cancelled = Arc::new(AtomicU64::new(0));
        let trace = Arc::new(Mutex::new(vec![]));
        for i in 0..17 {
            let out = trace.clone();
            let cancel = cancelled.clone();
            let id = runtime.timer(&owner, 1, None, move |rt, _, _| {
                if i == 0 {
                    assert!(rt.cancel_timer(cancel.load(Ordering::Relaxed)));
                }
                out.lock().unwrap().push(i);
                Ok(())
            }).unwrap();
            if i == 11 {
                cancelled.store(id, Ordering::Relaxed);
            }
            let out = trace.clone();
            runtime.defer(&owner, move |_, _, _| {
                out.lock().unwrap().push(i + 17);
                Ok(())
            }).unwrap();
        }
        assert_eq!(runtime.advance(&mut dispatch, 1).unwrap(), 33);
        assert_eq!(*trace.lock().unwrap(), (0..34).filter(|&x| x != 11).collect::<Vec<_>>());
        assert!(runtime.errors().is_empty());
        assert!(runtime.unload(&owner, &mut dispatch));
        let _replacement = runtime.load("Timed", Scope::Global).unwrap();
        assert!(runtime.defer(&owner, |_, _, _| Ok(())).is_err());
        assert!(runtime.register_command(&owner, &["stale"], |_, _, _| Ok(Value::Null)).is_err());
    }

    #[test]
    fn command_alias_registration_is_atomic_and_callbacks_can_unload_themselves() {
        let mut runtime = Runtime::default();
        let mut dispatch = dispatch();
        let a = runtime.load("a", Scope::Client(1)).unwrap();
        let b = runtime.load("b", Scope::Client(1)).unwrap();
        let captured = a.clone();
        runtime
            .register_command(&a, &["Run"], move |runtime, dispatch, args| {
                runtime.unload(&captured, dispatch);
                Ok(Value::String(args.join(" ")))
            })
            .unwrap();
        assert!(runtime
            .register_command(&b, &["new", "RUN"], |_, _, _| Ok(Value::Null))
            .is_err());
        assert!(runtime
            .execute(&mut dispatch, &["new".into()])
            .unwrap()
            .is_none());
        assert_eq!(
            runtime
                .execute(&mut dispatch, &["RUN".into(), "test".into()])
                .unwrap(),
            Some(Value::String("test".into()))
        );
        assert!(runtime
            .execute(&mut dispatch, &["run".into()])
            .unwrap()
            .is_none());
    }
}
