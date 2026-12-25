//! Library query wrappers on the native per-client, generation-owned broker.
use crate::{
    query::{Broker, Request, Ticket},
    runtime::Owner,
};
use anyhow::{Context, Result};
use serde_json::{json, Value};
use std::{collections::VecDeque, sync::Arc};
pub fn query(
    broker: &Arc<Broker>,
    client: u64,
    owner: &Owner,
    path: &str,
    arguments: Vec<Value>,
) -> Result<Ticket> {
    let find_all = !arguments.is_empty();
    broker.request(
        client,
        owner,
        Request {
            query: path.into(),
            arguments: json!(arguments),
            find_all,
            children: true,
            attribute_filter: Value::Null,
        },
        30000,
    )
}
pub fn query_f(
    broker: &Arc<Broker>,
    client: u64,
    owner: &Owner,
    path: &str,
    find_all: bool,
    children: bool,
    attribute_filter: Value,
) -> Result<Ticket> {
    broker.request(
        client,
        owner,
        Request {
            query: path.into(),
            arguments: json!([]),
            find_all,
            children,
            attribute_filter,
        },
        30000,
    )
}
pub fn concat(result: Value) -> Result<Value> {
    let mut attributes = serde_json::Map::new();
    let mut children = vec![];
    let values = if let Value::Array(values) = result {
        values
    } else {
        vec![result]
    };
    for mut value in values {
        if let Some(data) = value.get_mut("attributes").and_then(Value::as_object_mut) {
            attributes.extend(std::mem::take(data));
        }
        let nodes = value
            .get_mut("children")
            .and_then(Value::as_array_mut)
            .context("Missing query children")?;
        children.append(nodes);
    }
    Ok(Value::Object(serde_json::Map::from_iter([
        ("attributes".into(), Value::Object(attributes)),
        ("children".into(), Value::Array(children)),
    ])))
}
/// Sequential requests preserve source queryM order, including failure before
/// issuing the next query. `poll` never blocks or evaluates client code.
pub struct Batch {
    broker: Arc<Broker>,
    client: u64,
    owner: Owner,
    pending: Option<Ticket>,
    remaining: VecDeque<(String, Vec<Value>)>,
    values: Vec<Value>,
    finished: bool,
}
impl Batch {
    pub fn new(
        broker: Arc<Broker>,
        client: u64,
        owner: Owner,
        queries: Vec<(String, Vec<Value>)>,
    ) -> Result<Self> {
        let mut batch = Self {
            broker,
            client,
            owner,
            pending: None,
            remaining: queries.into(),
            values: vec![],
            finished: false,
        };
        batch.start()?;
        Ok(batch)
    }
    fn start(&mut self) -> Result<()> {
        if let Some((path, args)) = self.remaining.pop_front() {
            self.pending = Some(self.broker.request(
                self.client,
                &self.owner,
                Request {
                    query: path,
                    arguments: json!(args),
                    find_all: true,
                    children: true,
                    attribute_filter: Value::Null,
                },
                30000,
            )?);
        }
        Ok(())
    }
    pub fn poll(&mut self) -> Option<Result<Vec<Value>>> {
        if self.finished {
            return None;
        }
        loop {
            let Some(ticket) = self.pending.as_ref() else {
                self.finished = true;
                return Some(Ok(std::mem::take(&mut self.values)));
            };
            let result = ticket.poll()?;
            self.pending = None;
            match result {
                Ok(Value::Array(values)) => self.values.extend(values),
                Ok(value) => self.values.push(value),
                Err(error) => {
                    self.finished = true;
                    return Some(Err(anyhow::anyhow!(error)));
                }
            }
            if let Err(error) = self.start() {
                self.finished = true;
                return Some(Err(error));
            }
        }
    }
}
/// Preserve source getQueryEntry's segment and loose attribute matching rules.
pub fn entry(data: &Value, path: &str, args: &[Value]) -> Vec<Value> {
    let mut nodes = data["children"].as_array().cloned().unwrap_or_default();
    let segments: Vec<_> = path.split('/').collect();
    let mut argument = 0;
    for (index, segment) in segments.iter().enumerate() {
        if nodes.is_empty() || segment.is_empty() {
            break;
        }
        let mut parts = segment.split('@');
        let name = parts.next().unwrap();
        let constraints = segment.replacen("=?", "", 1);
        let names: Vec<_> = constraints
            .split('@')
            .nth(1)
            .unwrap_or("")
            .split('&')
            .collect();
        let values: Vec<_> = names
            .iter()
            .map(|_| {
                let value = args.get(argument).cloned();
                argument += 1;
                value
            })
            .collect();
        if let Some(node) = nodes
            .iter()
            .find(|node| {
                node["name"] == name
                    && names
                        .iter()
                        .zip(&values)
                        .all(|(key, value)| loose(node["attributes"].get(*key), value.as_ref()))
            })
            .cloned()
        {
            nodes = if index + 1 < segments.len() && !segments[index + 1].is_empty() {
                node["children"].as_array().cloned().unwrap_or_default()
            } else {
                vec![node]
            };
        }
    }
    nodes
}
fn loose(left: Option<&Value>, right: Option<&Value>) -> bool {
    match (left, right) {
        (None, None) => true,
        (None, Some(Value::Null)) | (Some(Value::Null), None) => true,
        (Some(a), Some(b)) if a == b => true,
        (Some(a), Some(b))
            if a.is_boolean()
                || b.is_boolean()
                || (a.is_number() && b.is_string())
                || (a.is_string() && b.is_number()) =>
        {
            crate::js_number::number(a) == crate::js_number::number(b)
        }
        _ => false,
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;
    use toolbox_native::{
        plugins::host::Queries,
        query::Broker as NativeBroker,
        runtime::{Runtime, Scope},
    };
    #[test]
    fn batched_queries_preserve_sequence_flatten_results_and_stop_on_failure() {
        let sent = Arc::new(Mutex::new(vec![]));
        let requests = sent.clone();
        let native_broker = NativeBroker::new(
            Arc::new(move |_, _, payload| {
                requests.lock().unwrap().push(payload);
                Ok(())
            }),
            Arc::new(|| 0),
        );
        let broker: Arc<Broker> = Arc::new(Queries(native_broker.clone()));
        let mut runtime = Runtime::default();
        let owner = runtime.load("library", Scope::Network(1)).unwrap();
        let mut batch = Batch::new(
            broker.clone(),
            1,
            owner.clone(),
            vec![("/A".into(), vec![]), ("/B".into(), vec![json!(1)])],
        )
        .unwrap();
        assert!(batch.poll().is_none());
        assert_eq!(sent.lock().unwrap().len(), 1);
        let request = sent.lock().unwrap()[0].clone();
        native_broker
            .receive(1, json!({"id":request["id"],"success":true,"data":[1,2]}))
            .unwrap();
        assert!(batch.poll().is_none());
        assert_eq!(sent.lock().unwrap().len(), 2);
        let request = sent.lock().unwrap()[1].clone();
        native_broker
            .receive(1, json!({"id":request["id"],"success":true,"data":[3]}))
            .unwrap();
        assert_eq!(
            batch.poll().unwrap().unwrap(),
            vec![json!(1), json!(2), json!(3)]
        );
        assert!(batch.poll().is_none());
        let mut batch = Batch::new(
            broker,
            1,
            owner,
            vec![("/A".into(), vec![]), ("/B".into(), vec![])],
        )
        .unwrap();
        let request = sent.lock().unwrap()[2].clone();
        native_broker
            .receive(
                1,
                json!({"id":request["id"],"success":false,"error":"unavailable"}),
            )
            .unwrap();
        assert!(batch.poll().unwrap().is_err());
        assert_eq!(sent.lock().unwrap().len(), 3);
    }
}
