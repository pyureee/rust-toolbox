//! In-memory graph for packet/plugin qualification. Compiled only in tests.
use super::{
    host::Host,
    kernel::{DataAccess, Kernel, Policies},
    skills::manager::Templates,
};
use serde_json::{json, Value};
use std::sync::{
    atomic::{AtomicU64, Ordering},
    Arc, Mutex,
};
use toolbox_core::{Dispatch, PaddingTable, ProtocolCatalog};
use toolbox_native::{
    chat::Chat,
    client_data::ClientData,
    game_model::Model,
    library_state::Library,
    plugins::host as plugin_host,
    query::Broker,
    runtime::{Runtime, Scope},
    settings::Settings,
};
pub struct FakePing {
    state: Mutex<(f64, f64, Vec<f64>)>,
}
impl FakePing {
    pub fn new(ping: f64, jitter: f64) -> Arc<Self> {
        Arc::new(Self {
            state: Mutex::new((ping, jitter, Vec::new())),
        })
    }
    pub fn set_values(&self, ping: f64, jitter: f64) {
        let mut s = self.state.lock().unwrap();
        s.0 = ping;
        s.1 = jitter;
    }
    pub fn add_result(&self, ping: f64) {
        let mut s = self.state.lock().unwrap();
        s.2.push(ping);
        if s.2.len() >= 25 {
            s.2.remove(0);
        }
        s.0 = s
            .2
            .iter()
            .copied()
            .fold(f64::INFINITY, |a, b| if a.is_nan() || b.is_nan() { f64::NAN } else { a.min(b) });
    }
    pub fn values(&self) -> (f64, f64) {
        let s = self.state.lock().unwrap();
        (s.0, s.1)
    }
}
impl toolbox_plugin::api::Ping for FakePing {
    fn avg(&self) -> f64 {
        let s = self.state.lock().unwrap();
        if s.2.is_empty() {
            s.0
        } else {
            s.2.iter().sum::<f64>() / s.2.len() as f64
        }
    }
    fn values(&self) -> (f64, f64) {
        let s = self.state.lock().unwrap();
        (s.0, s.1)
    }
    fn samples(&self) -> Vec<f64> {
        self.state.lock().unwrap().2.clone()
    }
    fn typical(&self) -> Option<f64> {
        let mut samples = self.samples();
        samples.retain(|s| s.is_finite() && *s > 0.);
        samples.sort_by(f64::total_cmp);
        samples.get(samples.len() / 2).copied()
    }
}
pub struct Rig {
    pub chat: Arc<Chat>,
    pub host: Host,
    pub native_runtime: Runtime,
    pub native_ping: Arc<FakePing>,
    pub dispatch: Dispatch,
    pub time: Arc<AtomicU64>,
    pub records: Arc<Mutex<Value>>,
    records_backend: Arc<Mutex<Option<Arc<super::data::Records>>>>,
    _temporary: tempfile::TempDir,
}
impl Rig {
    pub fn use_records_backend(&self, frozen: bool) {
        let mut snapshot = self.records.lock().unwrap().clone();
        snapshot["loaded"] = json!(true);
        let records = super::data::Records::from_profile_fixture(snapshot);
        if frozen {
            records.freeze().unwrap();
        }
        *self.records_backend.lock().unwrap() = Some(records);
    }
    pub fn new(job: u32) -> Option<Self> {
        Self::with_policies(job, None)
    }
    pub fn root(&self) -> std::path::PathBuf {
        self._temporary.path().to_owned()
    }
    pub fn with_policies(job: u32, policies: Option<Policies>) -> Option<Self> {
        let source = crate::test_env::reference_dir()?;
        let temporary = tempfile::tempdir().unwrap();
        let root = temporary.path();
        std::fs::copy(
            source.join("mods/ping-remover-legacy/skills.json"),
            root.join("skills.json"),
        )
        .unwrap();
        let catalog = Arc::new(ProtocolCatalog::load(&source.join("data"), "pc", 100).unwrap());
        let mut dispatch = Dispatch::new(
            catalog,
            Arc::new(
                PaddingTable::load_from_file(&source.join(
                    "node_modules/tera-network-proxy/lib/connection/integrity/data/padding.json",
                ))
                .unwrap(),
            ),
            376012,
            100,
            2,
            "pc",
            true,
        );
        let mut native_runtime = Runtime::default();
        let time = Arc::new(AtomicU64::new(1700000001000));
        let clock = time.clone();
        let wall: crate::ports::Millis = Arc::new(move || clock.load(Ordering::Acquire));
        native_runtime.set_clock(wall.clone());
        let owner = native_runtime.load("fixture", Scope::Network(1)).unwrap();
        let library =
            Library::install(&mut native_runtime, &owner, &mut dispatch, wall.clone()).unwrap();
        let sent = Arc::new(Mutex::new(vec![]));
        let out = sent.clone();
        let broker = Broker::new(
            Arc::new(move |_, _, payload| {
                out.lock().unwrap().push(payload);
                Ok(())
            }),
            wall.clone(),
        );
        let data = ClientData::start(1, 100, broker.clone()).unwrap();
        let classes = [
            "warrior",
            "lancer",
            "slayer",
            "berserker",
            "sorcerer",
            "archer",
            "priest",
            "elementalist",
            "soulless",
            "engineer",
            "fighter",
            "assassin",
            "glaiver",
        ];
        let users: Vec<_> = classes
            .iter()
            .enumerate()
            .map(|(index, class)| {
                json!({"attributes":{"id":10101+index,"class":class,"race":"human","gender":"male"}})
            })
            .collect();
        for (index, result) in [
            json!(users),
            json!([]),
            json!([]),
            json!([]),
            json!([]),
            json!([]),
            json!([]),
        ]
        .into_iter()
        .enumerate()
        {
            let request = sent.lock().unwrap()[index].clone();
            broker
                .receive(1, json!({"id":request["id"],"success":true,"data":result}))
                .unwrap();
            data.poll().unwrap();
        }
        let model =
            Model::install(data, &mut native_runtime, &owner, &mut dispatch, wall.clone()).unwrap();
        let native_ping = FakePing::new(50., 10.);
        let settings = Settings::load(&root.join("command.json"), "command").unwrap();
        let chat =
            Chat::install(&mut native_runtime, &mut dispatch, settings, "eme", "live").unwrap();
        let records = Arc::new(Mutex::new(json!({})));
        let records_backend: Arc<Mutex<Option<Arc<super::data::Records>>>> =
            Arc::new(Mutex::new(None));
        let query_backend = records_backend.clone();
        let query_shared_backend = records_backend.clone();
        let npc_backend = records_backend.clone();
        let abnormal_backend = records_backend.clone();
        let passivity_backend = records_backend.clone();
        let crystal_backend = records_backend.clone();
        let item_backend = records_backend.clone();
        let knockdown_backend = records_backend.clone();
        let lookup = records.clone();
        let lookup_shared = records.clone();
        let npc_lookup = records.clone();
        let abnormal = records.clone();
        let passivity_lookup = records.clone();
        let crystal_lookup = records.clone();
        let item_lookup = records.clone();
        let mut plugin_runtime = plugin_host::runtime(&native_runtime);
        let plugin_library: Arc<crate::library_state::Library> = library;
        let plugin_model = plugin_host::game_model(&model);
        let plugin_ping: Arc<crate::ping::Ping> = native_ping.clone();
        let plugin_chat: Arc<crate::chat::Chat> = chat.clone();
        let kernel = Kernel::build(
            root,
            &mut plugin_runtime,
            &owner,
            &mut dispatch,
            plugin_library,
            plugin_model,
            plugin_ping,
            Arc::new(DataAccess {
                record: Arc::new(move |table, key| {
                    if let Some(records) = &*query_backend.lock().unwrap() {
                        return records.get(table, key);
                    }
                    lookup.lock().unwrap()[table].get(key).cloned()
                }),
                record_shared: Arc::new(move |table, key| {
                    if let Some(records) = &*query_shared_backend.lock().unwrap() {
                        return records.get_shared(table, key);
                    }
                    lookup_shared.lock().unwrap()[table]
                        .get(key)
                        .cloned()
                        .map(Arc::new)
                }),
                npc: Arc::new(move |zone, template| {
                    if let Some(records) = &*npc_backend.lock().unwrap() {
                        return records.npc_info(zone, template);
                    }
                    let guard = npc_lookup.lock().unwrap();
                    let npc = guard["npcData"]
                        .get(zone.to_string())?
                        .get(template.to_string())?;
                    Some(super::data::PrNpcInfo {
                        backstab: crate::settings::truthy(&npc["backstab"]),
                        lockon: crate::settings::truthy(&npc["lockon"]),
                        radius: npc
                            .get("radius")
                            .filter(|v| crate::settings::truthy(v))
                            .map(crate::js_number::number)
                            .unwrap_or(75.0),
                    })
                }),
                ready: Arc::new(|| false),
                user: Arc::new(|_| None),
                error: Arc::new(|| None),
                abnormal: Arc::new(move |id| {
                    if let Some(records) = &*abnormal_backend.lock().unwrap() {
                        return records.get_shared("abnormality", &id.to_string());
                    }
                    abnormal.lock().unwrap()["abnormality"]
                        .get(id.to_string())
                        .cloned()
                        .map(Arc::new)
                }),
                passivity: Arc::new(move |id| {
                    if let Some(records) = &*passivity_backend.lock().unwrap() {
                        return records.passivity_shared(id);
                    }
                    passivity_lookup.lock().unwrap()["passivity"]
                        .get(id.to_string())
                        .cloned()
                        .map(Arc::new)
                }),
                crystal_passivities: Arc::new(move |id| {
                    if let Some(records) = &*crystal_backend.lock().unwrap() {
                        return records.crystal_passivities(id);
                    }
                    crystal_lookup.lock().unwrap()["crystalInfo"]
                        .get(id.to_string())
                        .and_then(Value::as_array)
                        .map(|arr| {
                            arr.iter()
                                .filter_map(|v| {
                                    v.as_u64()
                                        .map(|n| n as u32)
                                        .or_else(|| v.as_str().and_then(|s| s.parse().ok()))
                                })
                                .collect()
                        })
                        .unwrap_or_default()
                }),
                item_passivities: Arc::new(move |id| {
                    if let Some(records) = &*item_backend.lock().unwrap() {
                        return records.item_passivities(id);
                    }
                    item_lookup.lock().unwrap()["itemInfo"]
                        .get(id.to_string())
                        .and_then(Value::as_array)
                        .map(|arr| {
                            arr.iter()
                                .filter_map(|v| {
                                    v.as_u64()
                                        .map(|n| n as u32)
                                        .or_else(|| v.as_str().and_then(|s| s.parse().ok()))
                                })
                                .collect()
                        })
                        .unwrap_or_default()
                }),
                knockdown: Arc::new(move |job, skill| {
                    knockdown_backend
                        .lock()
                        .unwrap()
                        .as_ref()
                        .is_some_and(|records| records.is_knockdown(job, skill))
                }),
            }),
            Arc::new(Templates::default()),
            plugin_chat,
            "[PR]",
            wall,
            policies.unwrap_or(Policies {
                menma: false,
                shield_counter: Arc::new(|_| false),
            }),
        )
        .unwrap();
        let host = Host::new(kernel, plugin_runtime, owner);
        let mut rig = Self {
            chat,
            host,
            native_runtime,
            native_ping,
            dispatch,
            time,
            records,
            records_backend,
            _temporary: temporary,
        };
        rig.packet(
            "S_LOGIN",
            json!({"gameId":111,"templateId":10101+job,"name":"Fixture","alive":true}),
            false,
        );
        let definitions = json!({"10100":{"type":"normal","typeId":1,"animLength":[500],"distance":[0],"categories":[],"appliedEffects":{},"cancels":{}},"20200":{"type":"movingDefence","typeId":46,"animLength":[-1],"distance":[0],"categories":[],"appliedEffects":{},"cancels":{}}});
        rig.host
            .kernel
            .tables
            .replace(definitions, json!({}))
            .unwrap();
        rig.dispatch.emitted_packets.clear();
        Some(rig)
    }
    pub fn packet(&mut self, name: &str, data: Value, fake: bool) -> Option<Vec<u8>> {
        let version = self
            .host
            .kernel
            .packets
            .get(name, None)
            .unwrap_or_else(|_| self.dispatch.get_compiled_definition(name, None).unwrap().0);
        let event = crate::packet::event(&mut self.dispatch, name, version, &data).unwrap();
        let bytes = self
            .dispatch
            .write_packet_bytes(name, Some(version), &event)
            .unwrap();
        let out = self
            .dispatch
            .handle(bytes, name.starts_with("S_"), fake)
            .unwrap();
        assert!(
            self.dispatch.hook_errors.is_empty(),
            "{:?}",
            self.dispatch.hook_errors
        );
        assert!(
            self.native_runtime.errors().is_empty(),
            "{:?}",
            self.native_runtime.errors()
        );
        out
    }
    pub fn advance(&mut self, elapsed: u64) {
        let now = 1700000001000 + elapsed;
        self.time.store(now, Ordering::Release);
        self.native_runtime
            .clone()
            .advance(&mut self.dispatch, now)
            .unwrap();
        assert!(
            self.native_runtime.errors().is_empty(),
            "{:?}",
            self.native_runtime.errors()
        );
    }
}
impl Drop for Rig {
    fn drop(&mut self) {
        self.host.close_timers();
        self.host.kernel.close(&mut self.dispatch).unwrap();
        self.native_runtime.clone().shutdown(&mut self.dispatch);
    }
}
