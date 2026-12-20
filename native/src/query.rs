//! Owned client-data requests. Completion never inherits a reloaded scope.
use crate::runtime::Owner;
use anyhow::{ensure, Context, Result};
use crossbeam_channel::{bounded, Receiver, Sender, TryRecvError};
use serde_json::{json, value::RawValue, Value};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex, Weak},
};
pub type Wire = Arc<dyn Fn(u64, &str, Value) -> Result<()> + Send + Sync>;
pub type Clock = Arc<dyn Fn() -> u64 + Send + Sync>;
#[derive(Clone)]
pub struct Request {
    pub query: String,
    pub arguments: Value,
    pub find_all: bool,
    pub children: bool,
    pub attribute_filter: Value,
}
impl Request {
    pub fn new(query: &str) -> Self {
        Self {
            query: query.into(),
            arguments: Value::Null,
            find_all: false,
            children: true,
            attribute_filter: Value::Null,
        }
    }
}
pub(crate) type RawParser =
    Box<dyn FnOnce(&RawValue) -> std::result::Result<Reply, String> + Send>;
struct Pending {
    owner: Owner,
    deadline: u64,
    result: Sender<std::result::Result<Reply, String>>,
    raw_parser: Option<RawParser>,
}
pub(crate) enum Reply {
    Json(Value),
    Items(crate::compact_attributes::ItemRows),
    Streamed(Box<dyn std::any::Any + Send>),
}
#[derive(Default)]
struct State {
    next: HashMap<u64, u64>,
    pending: HashMap<(u64, u64), Pending>,
}
pub struct Broker {
    state: Mutex<State>,
    wire: Wire,
    clock: Clock,
    wakers: Mutex<HashMap<usize, (Owner, crate::transport::WakeSlot)>>,
}
pub struct WakeRegistration {
    key: usize,
    broker: Weak<Broker>,
}
impl Drop for WakeRegistration {
    fn drop(&mut self) {
        if let Some(broker) = self.broker.upgrade() {
            broker.wakers.lock().unwrap().remove(&self.key);
        }
    }
}
pub struct Ticket {
    pub client_id: u64,
    pub query_id: u64,
    owner: Owner,
    result: Receiver<std::result::Result<Reply, String>>,
    broker: Weak<Broker>,
}
impl Ticket {
    pub fn poll(&self) -> Option<std::result::Result<Value, String>> {
        self.poll_reply().map(|result| {
            result.and_then(|reply| match reply {
                Reply::Json(value) => Ok(value),
                Reply::Items(_) | Reply::Streamed(_) => Err("Unexpected streamed query reply".into()),
            })
        })
    }
    pub(crate) fn poll_reply(&self) -> Option<std::result::Result<Reply, String>> {
        if !self.owner.is_active() {
            if let Some(broker) = self.broker.upgrade() {
                broker.cancel(self.client_id, self.query_id);
            }
            return Some(Err("Query owner unloaded".into()));
        }
        match self.result.try_recv() {
            Ok(result) => Some(result),
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => Some(Err("Client data request cancelled".into())),
        }
    }
}
impl Drop for Ticket {
    fn drop(&mut self) {
        if let Some(broker) = self.broker.upgrade() {
            broker.cancel(self.client_id, self.query_id);
        }
    }
}
impl Broker {
    pub fn new(wire: Wire, clock: Clock) -> Arc<Self> {
        Arc::new(Self {
            state: Mutex::new(State::default()),
            wire,
            clock,
            wakers: Mutex::new(HashMap::new()),
        })
    }
    pub fn bind_waker(
        self: &Arc<Self>,
        owner: &Owner,
        wake: crate::transport::WakeSlot,
    ) -> Result<WakeRegistration> {
        let key = owner.identity();
        let mut wakers = self.wakers.lock().unwrap();
        ensure!(
            !wakers.contains_key(&key),
            "Query owner already has a wake registration"
        );
        wakers.insert(key, (owner.clone(), wake));
        Ok(WakeRegistration {
            key,
            broker: Arc::downgrade(self),
        })
    }
    fn wake(&self, owner: &Owner) {
        let wake = self
            .wakers
            .lock()
            .unwrap()
            .get(&owner.identity())
            .filter(|(owner, _)| owner.is_active())
            .map(|(_, slot)| slot.clone());
        if let Some(wake) = wake {
            let callback = wake.lock().unwrap().clone();
            if let Some(callback) = callback {
                callback();
            }
        }
    }
    pub fn request(
        self: &Arc<Self>,
        client: u64,
        owner: &Owner,
        request: Request,
        timeout_ms: u64,
    ) -> Result<Ticket> {
        self.request_with(client, owner, request, timeout_ms, None)
    }
    pub(crate) fn request_items(
        self: &Arc<Self>,
        client: u64,
        owner: &Owner,
        request: Request,
        pool: Arc<crate::compact_attributes::Pool>,
    ) -> Result<Ticket> {
        self.request_streamed(
            client,
            owner,
            request,
            30_000,
            Box::new(move |data| {
                crate::compact_attributes::ItemRows::from_reply(data, &pool)
                    .map(Reply::Items)
                    .map_err(|error| error.to_string())
            }),
        )
    }
    pub(crate) fn request_streamed(
        self: &Arc<Self>,
        client: u64,
        owner: &Owner,
        request: Request,
        timeout_ms: u64,
        raw_parser: RawParser,
    ) -> Result<Ticket> {
        self.request_with(client, owner, request, timeout_ms, Some(raw_parser))
    }
    fn request_with(
        self: &Arc<Self>,
        client: u64,
        owner: &Owner,
        request: Request,
        timeout_ms: u64,
        raw_parser: Option<RawParser>,
    ) -> Result<Ticket> {
        ensure!(owner.is_active(), "Query owner is unloaded");
        ensure!(!request.query.is_empty(), "Data query is empty");
        let deadline = (self.clock)()
            .checked_add(timeout_ms)
            .context("Query deadline overflow")?;
        let (result, receiver) = bounded(1);
        let id = {
            let mut state = self.state.lock().unwrap();
            ensure!(
                state.pending.len() < 1024
                    && state.pending.keys().filter(|(id, _)| *id == client).count() < 256,
                "Client data query limit exceeded"
            );
            let next = state.next.entry(client).or_insert(0);
            let id = *next;
            *next = next.checked_add(1).context("Query ID overflow")?;
            ensure!(
                id <= 9007199254740991,
                "Query ID exceeds protocol integer range"
            );
            state.pending.insert(
                (client, id),
                Pending {
                    owner: owner.clone(),
                    deadline,
                    result,
                    raw_parser,
                },
            );
            id
        };
        let payload = json!({"id":id,"query":request.query,"arguments":request.arguments,"findall":request.find_all,"children":request.children,"attributeFilter":request.attribute_filter});
        if let Err(error) = (self.wire)(client, "dcquery", payload) {
            self.cancel(client, id);
            return Err(error);
        }
        Ok(Ticket {
            client_id: client,
            query_id: id,
            owner: owner.clone(),
            result: receiver,
            broker: Arc::downgrade(self),
        })
    }
    pub fn receive(&self, client: u64, mut result: Value) -> Result<bool> {
        let id = result_id(&result["id"])?;
        let success = result["success"]
            .as_bool()
            .context("Invalid data-query success flag")?;
        let pending = self.state.lock().unwrap().pending.remove(&(client, id));
        let Some(pending) = pending else {
            return Ok(false);
        };
        if !pending.owner.is_active() {
            return Ok(false);
        }
        let value = if success {
            Ok(Reply::Json(result
                .get_mut("data")
                .map(Value::take)
                .unwrap_or(Value::Null)))
        } else {
            Err(result["error"]
                .as_str()
                .unwrap_or("Client data query failed")
                .to_owned())
        };
        self.deliver(pending, value);
        Ok(true)
    }
    pub(crate) fn receive_raw(&self, client: u64, result: &RawValue) -> Result<bool> {
        #[derive(serde::Deserialize)]
        struct Header<'a> {
            id: Value,
            success: bool,
            #[serde(borrow)]
            data: Option<&'a RawValue>,
        }
        let Ok(Header { id, success: true, data: Some(data) }) = serde_json::from_str(result.get()) else {
            return self.receive(client, serde_json::from_str(result.get())?);
        };
        let key = (client, result_id(&id)?);
        let pending = {
            let mut state = self.state.lock().unwrap();
            match state.pending.get(&key) {
                None => return Ok(false),
                Some(request) if request.raw_parser.is_some() => state.pending.remove(&key),
                Some(_) => None,
            }
        };
        let Some(mut pending) = pending else {
            return self.receive(client, serde_json::from_str(result.get())?);
        };
        if !pending.owner.is_active() {
            return Ok(false);
        }
        let parser = pending.raw_parser.take().expect("Raw parser checked above");
        let parsed = parser(data);
        self.deliver(pending, parsed);
        Ok(true)
    }
    fn deliver(&self, pending: Pending, value: std::result::Result<Reply, String>) {
        let _ = pending.result.try_send(value);
        self.wake(&pending.owner);
    }
    fn cancel(&self, client: u64, id: u64) {
        self.state.lock().unwrap().pending.remove(&(client, id));
    }
    pub fn disconnect(&self, client: u64) {
        let cancelled = {
            let mut state = self.state.lock().unwrap();
            let ids: Vec<_> = state
                .pending
                .keys()
                .filter(|(id, _)| *id == client)
                .copied()
                .collect();
            ids.into_iter()
                .filter_map(|key| state.pending.remove(&key))
                .collect::<Vec<_>>()
        };
        for pending in cancelled {
            let _ = pending
                .result
                .try_send(Err("Connection to client closed".into()));
        }
    }
    pub fn expire(&self) {
        let now = (self.clock)();
        let expired = {
            let mut state = self.state.lock().unwrap();
            let ids: Vec<_> = state
                .pending
                .iter()
                .filter(|(_, pending)| pending.deadline <= now || !pending.owner.is_active())
                .map(|(key, _)| *key)
                .collect();
            ids.into_iter()
                .filter_map(|key| state.pending.remove(&key))
                .collect::<Vec<_>>()
        };
        for pending in expired {
            let _ = pending.result.try_send(Err(if pending.owner.is_active() {
                "Client data query timed out"
            } else {
                "Query owner unloaded"
            }
            .into()));
        }
    }
    pub fn pending(&self) -> usize {
        self.state.lock().unwrap().pending.len()
    }
}

fn result_id(value: &Value) -> Result<u64> {
    value.as_u64()
        .or_else(|| value.as_str().and_then(|value| value.parse().ok()))
        .context("Invalid data-query result ID")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::{Runtime, Scope};
    use std::sync::atomic::{AtomicU64, Ordering};
    use toolbox_core::{Dispatch, PaddingTable, ProtocolCatalog};
    #[test]
    fn query_completion_wakes_the_exact_owner_even_when_runtime_tags_match() {
        let broker = Broker::new(Arc::new(|_, _, _| Ok(())), Arc::new(|| 0));
        let mut first = Runtime::default();
        let mut second = Runtime::default();
        let a = first.load("prediction", Scope::Network(1)).unwrap();
        let b = second.load("prediction", Scope::Network(1)).unwrap();
        assert_eq!(a.hook_tag(), b.hook_tag());
        let count = Arc::new(AtomicU64::new(0));
        let increment = count.clone();
        let first_wake: crate::transport::WakeSlot =
            Arc::new(Mutex::new(Some(Arc::new(move || {
                increment.fetch_add(1, Ordering::AcqRel);
            }))));
        let count_b = Arc::new(AtomicU64::new(0));
        let increment = count_b.clone();
        let second_wake: crate::transport::WakeSlot =
            Arc::new(Mutex::new(Some(Arc::new(move || {
                increment.fetch_add(1, Ordering::AcqRel);
            }))));
        let first_registration = broker.bind_waker(&a, first_wake).unwrap();
        let _second_registration = broker.bind_waker(&b, second_wake).unwrap();
        let ticket = broker.request(1, &a, Request::new("/Ready/"), 100).unwrap();
        broker
            .receive(1, json!({"id":ticket.query_id,"success":true,"data":[]}))
            .unwrap();
        assert_eq!(count.load(Ordering::Acquire), 1);
        assert_eq!(count_b.load(Ordering::Acquire), 0);
        drop(first_registration);
        let ticket = broker
            .request(1, &a, Request::new("/Closed/"), 100)
            .unwrap();
        broker
            .receive(1, json!({"id":ticket.query_id,"success":true,"data":[]}))
            .unwrap();
        assert_eq!(count.load(Ordering::Acquire), 1);
    }
    #[test]
    fn replies_are_scoped_by_client_and_generation_with_timeout_failure_and_disconnect() {
        let clock = Arc::new(AtomicU64::new(0));
        let time = clock.clone();
        let writes = Arc::new(Mutex::new(vec![]));
        let sent = writes.clone();
        let broker = Broker::new(
            Arc::new(move |client, command, data| {
                sent.lock()
                    .unwrap()
                    .push((client, command.to_owned(), data));
                Ok(())
            }),
            Arc::new(move || time.load(Ordering::Acquire)),
        );
        let mut runtime = Runtime::default();
        let owner = runtime.load("query-test", Scope::Network(1)).unwrap();
        let a = broker.request(1, &owner, Request::new("/A/"), 100).unwrap();
        let b = broker.request(2, &owner, Request::new("/B/"), 100).unwrap();
        assert!(broker
            .receive(2, json!({"id":b.query_id,"success":true,"data":[1,2]}))
            .unwrap());
        assert_eq!(b.poll(), Some(Ok(json!([1, 2]))));
        assert!(a.poll().is_none());
        assert!(!broker
            .receive(
                2,
                json!({"id":a.query_id,"success":true,"data":"wrong client"})
            )
            .unwrap());
        clock.store(100, Ordering::Release);
        broker.expire();
        assert!(a.poll().unwrap().unwrap_err().contains("timed out"));
        let failure = broker
            .request(1, &owner, Request::new("/Fail/"), 100)
            .unwrap();
        broker
            .receive(
                1,
                json!({"id":failure.query_id,"success":false,"error":"bad path"}),
            )
            .unwrap();
        assert_eq!(failure.poll(), Some(Err("bad path".into())));
        let disconnected = broker
            .request(1, &owner, Request::new("/Pending/"), 100)
            .unwrap();
        broker.disconnect(1);
        assert!(disconnected.poll().unwrap().unwrap_err().contains("closed"));
        let stale = broker
            .request(1, &owner, Request::new("/Old/"), 100)
            .unwrap();
        let mut dispatch = Dispatch::new(
            Arc::new(ProtocolCatalog::default()),
            Arc::new(PaddingTable::default()),
            1,
            100,
            0,
            "pc",
            false,
        );
        runtime.unload(&owner, &mut dispatch);
        let _new = runtime.load("query-test", Scope::Network(1)).unwrap();
        assert!(stale.poll().unwrap().is_err());
        assert_eq!(broker.pending(), 0);
        assert_eq!(
            writes.lock().unwrap()[0].2,
            json!({"id":0,"query":"/A/","arguments":null,"findall":false,"children":true,"attributeFilter":null})
        );
    }
}
