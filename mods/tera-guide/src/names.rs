//! Optional, generation-owned local datacenter name lookup. Fallback names are
//! compiled from every installed guide header; no server/download requests.
use toolbox_plugin::{
    ports::Services,
    query::{Broker, Request, Ticket, WakeRegistration},
    runtime::Owner,
};
use anyhow::Result;
use serde_json::{json, Value};
use std::{collections::HashSet, sync::Arc};
enum Stage {
    Matching,
    Strings,
}
pub(super) struct Names {
    broker: Arc<Broker>,
    client: u64,
    owner: Owner,
    ticket: Option<Ticket>,
    stage: Stage,
    _wake: WakeRegistration,
}
impl Names {
    pub fn start(services: &Services, owner: &Owner) -> Result<Option<Self>> {
        let Some(client) = &services.client else {
            return Ok(None);
        };
        let broker = client.queries.clone();
        Self::begin(broker,client.client_id,owner,services.wake.clone()).map(Some)
    }
    fn begin(broker:Arc<Broker>,client:u64,owner:&Owner,wake:toolbox_plugin::transport::WakeSlot)->Result<Self>{
        let wake = broker.bind_waker(owner, wake)?;
        let ticket = broker.request(
            client,
            owner,
            Request {
                query: "/EventMatching/EventGroup/Event@type=?".into(),
                arguments: json!(["Dungeon"]),
                find_all: true,
                children: true,
                attribute_filter: json!(["id"]),
            },
            30000,
        )?;
        Ok(Self {
            broker,
            client,
            owner: owner.clone(),
            ticket: Some(ticket),
            stage: Stage::Matching,
            _wake: wake,
        })
    }
    pub fn poll(&mut self) -> Result<Option<Vec<(String, String)>>> {
        let Some(result) = self.ticket.as_ref().and_then(|ticket| ticket.poll()) else {
            return Ok(None);
        };
        self.ticket.take();
        let value = match result {
            Ok(value) => value,
            Err(_) => return Ok(Some(vec![])),
        };
        match self.stage {
            Stage::Matching => {
                let mut ids = HashSet::new();
                fn visit(value: &Value, ids: &mut HashSet<u64>) {
                    match value {
                        Value::Array(values) => {
                            for value in values {
                                visit(value, ids);
                            }
                        }
                        Value::Object(values) => {
                            if value["name"] == "Target" {
                                if let Some(id) = value["attributes"]["id"]
                                    .as_u64()
                                    .or_else(|| value["attributes"]["id"].as_str()?.parse().ok())
                                {
                                    ids.insert(id);
                                }
                            }
                            if let Some(children) = values.get("children") {
                                visit(children, ids);
                            }
                        }
                        _ => {}
                    }
                }
                visit(&value, &mut ids);
                if ids.is_empty() {
                    return Ok(Some(vec![]));
                }
                let mut ids: Vec<_> = ids.into_iter().collect();
                ids.sort_unstable();
                self.stage = Stage::Strings;
                self.ticket = Some(self.broker.request(
                    self.client,
                    &self.owner,
                    Request {
                        query: "/StrSheet_Dungeon/String@id=?".into(),
                        arguments: json!([ids]),
                        find_all: true,
                        children: true,
                        attribute_filter: Value::Null,
                    },
                    30000,
                )?);
                Ok(None)
            }
            Stage::Strings => {
                let rows = value.as_array().map(Vec::as_slice).unwrap_or(&[]);
                let names = rows
                    .iter()
                    .filter_map(|row| {
                        let attributes = &row["attributes"];
                        let id = attributes["id"]
                            .as_u64()
                            .map(|id| id.to_string())
                            .or_else(|| attributes["id"].as_str().map(str::to_owned))?;
                        let name = attributes["string"].as_str()?.to_string();
                        Some((id, name))
                    })
                    .collect();
                Ok(Some(names))
            }
        }
    }
}

#[cfg(test)]
mod tests {
 use super::*;use std::sync::Mutex;
 use toolbox_native::{plugins::host,query::Broker as Real,runtime::{Runtime,Scope}};
 #[test]
 fn client_names_are_two_stage_owned_and_dropped_requests_ignore_late_replies(){
  let requests=Arc::new(Mutex::new(Vec::<Value>::new()));let saved=requests.clone();let broker=Real::new(Arc::new(move|_,_,request|{saved.lock().unwrap().push(request);Ok(())}),Arc::new(||0));
  let mut runtime=Runtime::default();let owner=runtime.load("tera-guide",Scope::Network(1)).unwrap();let mut names=Names::begin(Arc::new(host::Queries(broker.clone())),1,&owner,Arc::new(Mutex::new(None))).unwrap();
  let first=requests.lock().unwrap()[0].clone();assert_eq!(first["query"],"/EventMatching/EventGroup/Event@type=?");broker.receive(1,json!({"id":first["id"],"success":true,"data":[{"name":"Event","children":[{"name":"TargetList","children":[{"name":"Target","attributes":{"id":2105}}]}]}]})).unwrap();assert!(names.poll().unwrap().is_none());
  let second=requests.lock().unwrap()[1].clone();assert_eq!(second["query"],"/StrSheet_Dungeon/String@id=?");assert_eq!(second["arguments"],json!([[2105]]));broker.receive(1,json!({"id":second["id"],"success":true,"data":[{"attributes":{"id":2105,"string":"Draakon Arena"}}]})).unwrap();assert_eq!(names.poll().unwrap(),Some(vec![("2105".into(),"Draakon Arena".into())]));drop(names);
  let names=Names::begin(Arc::new(host::Queries(broker.clone())),1,&owner,Arc::new(Mutex::new(None))).unwrap();let id=requests.lock().unwrap().last().unwrap()["id"].clone();drop(names);assert!(!broker.receive(1,json!({"id":id,"success":true,"data":[]})).unwrap());
 }
}
