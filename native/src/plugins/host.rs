//! What a downloaded mod gets from the app: the app's own parts, as the kit describes them
//! (`crates/toolbox-plugin/src/api.rs`).
use crate::{
    chat::Chat,
    client_data::ClientData,
    game::GameState,
    game_model::{self as model, Container, Item},
    library_state::Library,
    ping::Ping,
    ports::Services,
    query::Broker,
    runtime::{Owner, Runtime},
    settings::{Bank, Settings},
    transport::WakeSlot,
};
use anyhow::Result;
use serde_json::Value;
use std::{collections::{BTreeMap, HashMap}, sync::{Arc, Mutex}, time::Instant};
use toolbox_plugin::{
    api,
    host::{connection, guarded},
};

/// A handle for one callback. Callbacks don't keep one: the runtime keeps them.
pub fn runtime(runtime: &Runtime) -> api::Runtime {
    api::Runtime(Arc::new(runtime.clone()))
}
fn callback(run: api::Callback) -> impl Fn(&mut Runtime, &mut toolbox_core::Dispatch, &Value) -> Result<()> + Send + Sync {
    move |of, dispatch, value| run(&mut runtime(of), dispatch, value)
}
impl api::Resources for Runtime {
    fn check(&self, owner: &Owner) -> Result<()> {
        self.check(owner)
    }
    fn on(&self, owner: &Owner, event: &str, once: bool, run: api::Callback) -> Result<u64> {
        guarded(|| Runtime::on(&mut self.clone(), owner, event, once, callback(run)))
    }
    fn off(&self, id: u64) {
        Runtime::off(&mut self.clone(), id);
    }
    fn emit(&self, dispatch: &mut api::Dispatch, event: &str, value: &Value) {
        let _ = guarded(|| {
            Runtime::emit(&mut self.clone(), connection(dispatch), event, value);
            Ok(())
        });
    }
    fn has_listeners(&self, event: &str) -> bool {
        self.has_listeners(event)
    }
    fn timer(&self, owner: &Owner, delay_ms: u64, interval_ms: Option<u64>, run: api::Callback) -> Result<u64> {
        guarded(|| Runtime::timer(&mut self.clone(), owner, delay_ms, interval_ms, callback(run)))
    }
    fn defer(&self, owner: &Owner, run: api::Callback) -> Result<u64> {
        guarded(|| Runtime::defer(&mut self.clone(), owner, callback(run)))
    }
    fn cancel_timer(&self, id: u64) -> bool {
        Runtime::cancel_timer(&mut self.clone(), id)
    }
    fn register_command(&self, owner: &Owner, aliases: &[&str], run: api::CommandCallback) -> Result<()> {
        guarded(|| Runtime::register_command(&mut self.clone(), owner, aliases, move |of, dispatch, args| run(&mut runtime(of), dispatch, args)))
    }
    fn command_owner(&self, name: &str) -> Option<String> {
        self.command_owner(name)
    }
    fn execute(&self, dispatch: &mut api::Dispatch, args: &[String]) -> Result<Option<Value>> {
        guarded(|| Runtime::execute(&mut self.clone(), connection(dispatch), args))
    }
    fn record_error(&self, error: String) {
        self.record_error(error);
    }
}
impl api::Chat for Chat {
    fn message(&self, dispatch: &mut api::Dispatch, prefix: Option<&str>, message: &str) -> Result<()> {
        guarded(|| self.message(connection(dispatch), prefix, message))
    }
    fn log(&self, message: &str) {
        self.log(message);
    }
    fn log_with_level(&self, level: api::Level, message: &str) {
        self.log_with_level(level, message);
    }
    fn control(&self, action: &str, name: &str, dispatch: &mut api::Dispatch) -> Result<bool> {
        guarded(|| self.control(action, name, connection(dispatch)))
    }
}
impl api::Settings for Settings {
    fn data_shared(&self) -> Arc<Value> {
        self.data_shared()
    }
    fn revision(&self) -> u64 {
        self.revision()
    }
    fn enabled(&self, key: &str) -> bool {
        self.enabled(key)
    }
    fn change(&self, key: &str, value: Value, save: bool) -> Result<()> {
        guarded(|| self.change(key, value, save))
    }
    fn toggle(&self, key: &str, save: bool) -> Result<bool> {
        guarded(|| self.toggle(key, save))
    }
    fn mutate_with(&self, save: bool, change: &mut dyn FnMut(&mut Value) -> Result<()>) -> Result<()> {
        guarded(|| self.mutate(save, |data| change(data)))
    }
    fn reload_with(&self, validate: &mut dyn FnMut(&Value) -> Result<()>) -> Result<()> {
        guarded(|| self.reload_validated(|data| validate(data)))
    }
    fn save(&self) -> Result<()> {
        guarded(|| self.save())
    }
}
impl api::Bank for Bank {
    fn get(&self, id: &str) -> Result<Arc<dyn api::Settings>> {
        guarded(|| Ok(self.get(id)? as _))
    }
    fn mod_config_revision(&self, id: &str) -> u64 {
        self.mod_config_revision(id)
    }
    fn bump_mod_config(&self, id: &str) {
        self.bump_mod_config(id);
    }
    fn request_window(&self, id: &str) {
        self.request_window(id);
    }
    fn has_windows(&self) -> bool {
        self.has_windows()
    }
    fn wake_windows(&self) {
        self.wake_windows();
    }
    fn wake_all(&self) {
        self.wake_all();
    }
    fn open_desk(&self, id: &str, game: u64) -> Arc<dyn api::Desk> {
        self.open_desk(id, game)
    }
    fn number(&self, name: &str) -> Arc<std::sync::atomic::AtomicU64> {
        self.number(name)
    }
}

pub struct Queries(pub Arc<Broker>);
impl api::Broker for Queries {
    fn request(&self, client: u64, owner: &Owner, request: api::Request, timeout_ms: u64) -> Result<Box<dyn api::Ticket>> {
        guarded(|| Ok(Box::new(self.0.request(client, owner, request, timeout_ms)?) as _))
    }
    fn request_streamed(
        &self,
        client: u64,
        owner: &Owner,
        request: api::Request,
        timeout_ms: u64,
        parser: api::RawParser,
    ) -> Result<Box<dyn api::StreamTicket>> {
        guarded(|| {
            Ok(Box::new(self.0.request_streamed(
                client,
                owner,
                request,
                timeout_ms,
                Box::new(move |raw| parser(raw).map(crate::query::Reply::Streamed)),
            )?) as _)
        })
    }
    fn bind_waker(&self, owner: &Owner, wake: WakeSlot) -> Result<Box<dyn api::WakeRegistration>> {
        guarded(|| Ok(Box::new(self.0.bind_waker(owner, wake)?) as _))
    }
}
impl api::Ticket for crate::query::Ticket {
    fn poll(&self) -> Option<std::result::Result<Value, String>> {
        self.poll()
    }
}
impl api::StreamTicket for crate::query::Ticket {
    fn poll_stream(&self) -> Option<std::result::Result<api::StreamReply, String>> {
        self.poll_reply().map(|result| {
            result.and_then(|reply| match reply {
                crate::query::Reply::Json(value) => Ok(api::StreamReply::Json(value)),
                crate::query::Reply::Streamed(payload) => Ok(api::StreamReply::Streamed(payload)),
                crate::query::Reply::Items(_) => Err("Unexpected item query reply".into()),
            })
        })
    }
}
impl api::WakeRegistration for crate::query::WakeRegistration {}
impl api::ClientData for ClientData {
    fn get(&self, table: &str, id: u64) -> Option<api::Attributes> {
        self.get(table, id)
    }
    fn ready(&self) -> bool {
        self.ready()
    }
    fn has_abnormalities(&self) -> bool {
        self.has_abnormalities()
    }
    fn error(&self) -> Option<String> {
        self.error()
    }
}
impl api::GameState for GameState {
    fn snapshot(&self) -> api::Snapshot {
        self.snapshot()
    }
    fn subscribe(&self, listener: Arc<dyn Fn(api::Event, Instant) + Send + Sync>) {
        self.subscribe(listener);
    }
}
/// The kit's traits have the same methods as the app's own types.
macro_rules! same {
    ($type:ty: $trait:path { $(fn $name:ident(&self $(, $arg:ident: $of:ty)*) $(-> $back:ty)?;)* }) => {
        impl $trait for $type {
            $(fn $name(&self $(, $arg: $of)*) $(-> $back)? { <$type>::$name(self $(, $arg)*) })*
        }
    };
}
impl api::Me for model::Me {
    fn snapshot(&self) -> Value { self.snapshot() }
    fn is(&self, id: u64) -> bool { self.is(id) }
    fn in_combat(&self) -> bool { self.in_combat() }
    fn on_pegasus(&self) -> bool { self.on_pegasus() }
    fn mounted(&self) -> bool { self.mounted() }
    fn zone_type(&self) -> Option<String> { self.zone_type() }
    fn in_open_world(&self) -> bool { self.in_open_world() }
    fn in_battleground(&self) -> bool { self.in_battleground() }
    fn in_dungeon(&self) -> bool { self.in_dungeon() }
    fn in_civil_unrest(&self) -> bool { self.in_civil_unrest() }
    fn abnormality(&self, id: u32) -> Option<(model::Abnormality, u128)> { self.abnormality(id) }
    fn abnormality_ids(&self) -> Vec<u32> { self.abnormality_ids() }
    fn server_id(&self) -> Value { self.server_id.lock().unwrap().clone() }
    fn data(&self) -> Arc<dyn api::ClientData> { self.data.clone() }
}
same!(model::Inventory: api::Inventory {
    fn items(&self, container: Container) -> Result<Vec<Item>>;
    fn find_all(&self, container: Container, ids: &[u64]) -> Result<Vec<Item>>;
    fn find(&self, container: Container, ids: &[u64]) -> Result<Option<Item>>;
    fn bag_or_pocket_items(&self) -> Vec<Item>;
    fn total(&self, container: Container, ids: &[u64]) -> Result<u64>;
    fn metadata(&self) -> Value;
    fn free_inventory_slots(&self) -> Option<u64>;
    fn item_by_dbid(&self, dbid: u64) -> Option<Item>;
    fn weapon_equipped(&self) -> bool;
    fn equipment_crystals(&self) -> Vec<Value>;
    fn equipment_passivities(&self) -> Vec<Value>;
});
same!(model::Party: api::Party {
    fn in_party(&self) -> bool;
    fn members(&self) -> Vec<Value>;
    fn member(&self, id: u64) -> Option<Value>;
});
same!(model::Glyphs: api::Glyphs {
    fn enabled(&self) -> Vec<String>;
    fn known(&self) -> BTreeMap<u32, bool>;
});
same!(model::Talents: api::Talents {
    fn level(&self, id: u32) -> u32;
    fn has(&self, id: u32) -> bool;
    fn perks(&self) -> BTreeMap<u32, u32>;
});
same!(model::Contract: api::Contract {
    fn active(&self) -> bool;
    fn snapshot(&self) -> (Value, Value);
});
same!(Ping: api::Ping {
    fn avg(&self) -> f64;
    fn values(&self) -> (f64, f64);
    fn samples(&self) -> Vec<f64>;
    fn typical(&self) -> Option<f64>;
});
impl api::Library for Library {
    fn packet_version(&self, name: &str, patch: Option<u32>) -> Result<u32> { self.packet.get(name, patch) }
    fn is_me(&self, game_id: u64) -> bool { self.is_me(game_id) }
    fn game_id(&self) -> u64 { self.game_id() }
    fn job(&self) -> u32 { self.job() }
    fn template_id(&self) -> u32 { self.template_id() }
    fn aspd(&self) -> f64 { self.aspd() }
    fn stamina(&self) -> f64 { self.stamina() }
    fn has_weapon(&self) -> bool { self.has_weapon() }
    fn alive(&self) -> bool { self.alive() }
    fn in_combat(&self) -> bool { self.in_combat() }
    fn moving(&self) -> bool { self.moving() }
    fn player_loc_json(&self) -> Value { self.player_loc_json() }
    fn player(&self) -> Value { self.player() }
    fn player_shared(&self) -> Arc<Value> { self.player_shared() }
    fn player_number(&self, key: &str) -> f64 { self.player_number(key) }
    fn effects(&self) -> Value { self.effects() }
    fn entity_data(&self, game_id: u64) -> Option<Value> { self.entity_data(game_id) }
    fn location(&self, game_id: u64) -> Option<Value> { self.location(game_id) }
    fn direction(&self, game_id: u64) -> Option<f64> { self.direction(game_id) }
    fn in_group(&self, kind: &str, game_id: u64) -> bool { self.in_group(kind, game_id) }
    fn group(&self, kind: &str) -> Value {
        // The party isn't one of the kinds of entities: its members may be out of sight.
        if kind == "party" { self.party() } else { self.group(kind) }
    }
}

pub fn game_model(model: &Arc<model::Model>) -> Arc<api::Model> {
    let start = model.clone();
    Arc::new(api::Model {
        me: model.me.clone(),
        inventory: model.inventory.clone(),
        party: model.party.clone(),
        glyphs: model.glyphs.clone(),
        talents: model.talents.clone(),
        contract: model.contract.clone(),
        start: Arc::new(move |dispatch, feature| guarded(|| start.initialize(connection(dispatch), feature))),
    })
}
fn while_running<T: ?Sized, U: Send + Sync + 'static>(
    slot: &Arc<Mutex<Option<Arc<U>>>>,
    give: fn(Arc<U>) -> Arc<T>,
) -> Arc<dyn Fn() -> Option<Arc<T>> + Send + Sync>
where
    T: 'static,
{
    let slot = slot.clone();
    Arc::new(move || slot.lock().unwrap().clone().map(give))
}
pub fn services(id: &str, services: &Services) -> api::Services {
    // Each mod knows its own name for when none is saved.
    let label = services.labels.get(id).cloned().unwrap_or_default();
    if let Some(input) = services.client.as_ref().and_then(|client| client.input.clone()) {
        crate::input::use_instead(&services.wake, input);
    }
    api::Services {
        wake: services.wake.clone(),
        publisher: services.publisher.clone(),
        settings: services.settings.clone(),
        random: services.random.clone(),
        game: services.game.clone(),
        model: services.model.as_ref().map(game_model),
        client: services.client.as_ref().map(|client| api::ClientServices {
            game_pid: client.game_pid,
            client_id: client.client_id,
            server_id: client.server_id.clone(),
            server_name: client.server_name.clone(),
            language: client.language.clone(),
            queries: Arc::new(Queries(client.queries.clone())),
            data: client.data.clone().map(|data| data as _),
            settings: client.settings.clone(),
            random: client.random.clone(),
            web: client.web.clone().unwrap_or_else(crate::web::internet),
        }),
        ping: while_running(&services.ping, |ping| ping),
        library: while_running(&services.library, |library| library),
        labels: Arc::new(HashMap::from([(id.to_owned(), label)])),
        lancer_blocks_predicted: services.lancer_blocks_predicted.clone(),
    }
}
/// What the kit's port is for the app.
pub(super) fn port(id: &str, port: api::Port, services: &Services) -> Result<crate::ports::Port> {
    Ok(crate::ports::Port {
        owner: port.owner,
        settings: port.settings.map(|_| services.settings.get(id)).transpose()?,
        save: port.save,
        cleanup: port.cleanup,
        poll: port.poll.map(|poll| Arc::new(move |dispatch: &mut toolbox_core::Dispatch| poll(dispatch)) as _),
        save_state: port.save_state,
        restore_state: port.restore_state,
    })
}
