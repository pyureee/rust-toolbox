//! What a downloaded mod is made with. A mod is a DLL that Toolbox loads into itself, so it is as
//! fast as one that is part of the app.
//!
//! A mod lives in `mods/<id>` and has a function that starts it for one connection:
//!
//! ```ignore
//! fn install(root: &Path, runtime: &mut Runtime, owner: &Owner, dispatch: &mut Dispatch,
//!     chat: Arc<Chat>, clock: Millis, services: &Services) -> Result<Port> { … }
//! toolbox_plugin::export!("my-mod", toolbox_plugin_my_mod, install);
//! ```
//!
//! The parts have the same names and places as in the app (`settings::Settings`,
//! `game_model::Model`, …). What crosses between the two is all in `api.rs`.
use anyhow::{anyhow, Result};
use serde_json::Value;
use std::{panic::{catch_unwind, AssertUnwindSafe}, sync::Arc};

pub mod api;
pub mod commands;
pub mod desk;
#[cfg(feature = "host")]
pub mod host;
pub mod inspector;
pub mod js_number;
pub mod launch;
pub mod library;
pub mod windows;

pub use api::{
    Connection, CowHookOutcome, Customize, Dispatch, EventMetadata, FieldValue, FlatArray, FlatField, FlatLayout,
    FlatReader, HookFilter, HookOptions, Name, ParsedHookOutcome, ParsedSystemMessage, RawHookOutcome, SkillId, Vec3,
};
pub type PacketView<'a> = dyn api::PacketView + 'a;
/// The name of this kit; see `build.rs`.
pub const KIT: &str = env!("TOOLBOX_KIT");

pub mod chat {
    pub type Chat = dyn crate::api::Chat;
}
pub mod console {
    pub use crate::api::Level;
}
pub mod ports {
    pub use crate::api::{Millis, Port, Services};
}
pub mod runtime {
    pub use crate::api::{Owner, Runtime, Scope};
}
pub mod transport {
    pub use crate::api::{Wake, WakeSlot};
}
pub mod session {
    pub use crate::api::ClientServices;
}
pub mod query {
    pub use crate::api::{RawParser, Request, StreamReply};
    pub type Broker = dyn crate::api::Broker;
    pub type Ticket = Box<dyn crate::api::Ticket>;
    pub type StreamTicket = Box<dyn crate::api::StreamTicket>;
    pub type WakeRegistration = Box<dyn crate::api::WakeRegistration>;
    /// Runs `parser` inside the mod with panic containment before returning a streamed reply.
    pub fn streamed_parser<F>(parser: F) -> RawParser
    where
        F: FnOnce(&serde_json::value::RawValue) -> std::result::Result<Box<dyn std::any::Any + Send>, String>
            + Send
            + 'static,
    {
        Box::new(move |raw| {
            crate::caught(|| parser(raw)).unwrap_or_else(|panic| Err(format!("query parser panicked: {panic}")))
        })
    }
}
pub mod client_data {
    pub use crate::api::Attributes;
    pub type ClientData = dyn crate::api::ClientData;
}
pub mod ping {
    pub type Ping = dyn crate::api::Ping;
}
pub mod library_state {
    pub type Library = dyn crate::api::Library;
}
pub mod web {
    pub use crate::api::{Web, WebAnswer as Answer, WebReply as Reply, WebRequest as Request};
}
pub mod game {
    pub use crate::api::{Event, Snapshot, State};
    pub type GameState = dyn crate::api::GameState;
}
pub mod game_model {
    pub use crate::api::{Abnormality, Container, InventoryItem, Item, Model, Packet};
    use crate::{Dispatch, FieldValue};
    use serde_json::{json, Map, Value};
    use std::sync::Arc;
    pub type Me = dyn crate::api::Me;
    pub type Inventory = dyn crate::api::Inventory;
    pub type Party = dyn crate::api::Party;

    pub fn value(field: &FieldValue) -> Value {
        match field {
            FieldValue::Bool(v) => json!(v),
            FieldValue::Byte(v) => json!(v),
            FieldValue::Int16(v) => json!(v),
            FieldValue::UInt16(v) => json!(v),
            FieldValue::Int32(v) => json!(v),
            FieldValue::UInt32(v) => json!(v),
            FieldValue::Int64(v) => json!(v),
            FieldValue::UInt64(v) => json!(v),
            FieldValue::Float(v) => json!(f64::from(*v)),
            FieldValue::Double(v) | FieldValue::Angle(v) => json!(v),
            FieldValue::String(v) => json!(v),
            FieldValue::Array(v) => Value::Array(v.iter().map(value).collect()),
            FieldValue::Object(v) => Value::Object(packet(v)),
            FieldValue::Vec3(v) | FieldValue::Vec3fa(v) => json!({"x":v.x,"y":v.y,"z":v.z}),
            FieldValue::SkillId(v) | FieldValue::SkillId32(v) => {
                json!({"id":v.id,"type":v.kind,"npc":v.npc,"huntingZoneId":v.hunting_zone_id,"reserved":v.reserved})
            }
            FieldValue::Customize(v) => {
                json!({"unk":v.unk,"skinColor":v.skin_color,"faceStyle":v.face_style,"faceDecal":v.face_decal,"hairStyle":v.hair_style,"hairColor":v.hair_color,"voice":v.voice,"tattoos":v.tattoos})
            }
            FieldValue::Bytes(v) => json!({"type":"Buffer","data":v}),
        }
    }
    pub fn packet(fields: &Packet) -> Map<String, Value> {
        fields
            .iter()
            .map(|(name, field)| (name.to_string(), value(field)))
            .collect()
    }
    /// Only the named fields of a packet, for one that is too big to convert whole.
    pub fn fields(fields: &Packet, names: &[&str]) -> Value {
        let field = |name: &&str| Some((name.to_string(), value(fields.get(*name)?)));
        Value::Object(names.iter().filter_map(field).collect())
    }
    /// The packet as JSON, made once for all mods that look at the same one.
    pub fn shared_packet(dispatch: &Dispatch, version: u32, fields: &Packet) -> Arc<Value> {
        dispatch.shared_packet(version, fields)
    }
}
pub mod packet {
    use crate::{game_model::Packet, Dispatch};
    use anyhow::Result;
    use serde_json::Value;

    pub fn event(dispatch: &mut Dispatch, name: &str, version: u32, data: &Value) -> Result<Packet> {
        dispatch.event(name, version, data)
    }
    pub fn send_ref(dispatch: &mut Dispatch, name: &str, version: u32, data: &Value) -> Result<bool> {
        dispatch.send(name, version, data)
    }
    pub fn send(dispatch: &mut Dispatch, name: &str, version: u32, data: Value) -> Result<bool> {
        dispatch.send(name, version, &data)
    }
}
pub mod random {
    pub use crate::api::Random;
    pub fn range(random: &Random, min: u64, max: u64) -> u64 {
        min + (random() * ((max - min + 1) as f64)).floor() as u64
    }
}
pub mod settings {
    use anyhow::Result;
    use serde_json::Value;
    pub type Bank = dyn crate::api::Bank;
    pub type Settings = dyn crate::api::Settings;

    /// What JavaScript counts as true.
    pub fn truthy(value: &Value) -> bool {
        match value {
            Value::Null => false,
            Value::Bool(value) => *value,
            Value::Number(value) => value.as_f64().is_some_and(|value| value != 0.0),
            Value::String(value) => !value.is_empty(),
            _ => true,
        }
    }
    impl dyn crate::api::Settings {
        pub fn data(&self) -> Value {
            (*self.data_shared()).clone()
        }
        pub fn mutate(&self, save: bool, change: impl FnOnce(&mut Value) -> Result<()>) -> Result<()> {
            let mut change = Some(change);
            self.mutate_with(save, &mut |data| change.take().map_or(Ok(()), |change| change(data)))
        }
        pub fn reload_validated(&self, validate: impl FnOnce(&Value) -> Result<()>) -> Result<()> {
            let mut validate = Some(validate);
            self.reload_with(&mut |data| validate.take().map_or(Ok(()), |validate| validate(data)))
        }
    }
}
pub mod mod_windows {
    /// Asks Toolbox for the window with a mod's settings. Only Fps Utils needs to know which game
    /// asked; others use 0.
    pub fn request(bank: &crate::settings::Bank, id: &str, game: u64) {
        bank.request_window(&format!("{id}@{game}"));
    }
}
/// Files in the install folder.
pub mod desktop {
    use anyhow::{Context, Result};
    use serde::Serialize;
    use std::{fs, io::Write, path::Path};

    pub fn write_json(path: &Path, value: &impl Serialize) -> Result<()> {
        write_bytes(path, &serde_json::to_vec_pretty(value)?)
    }
    /// The file is either the old one or the whole new one, whatever happens.
    pub fn write_bytes(path: &Path, bytes: &[u8]) -> Result<()> {
        let parent = path.parent().context("Missing profile directory")?;
        fs::create_dir_all(parent)?;
        let mut staged = tempfile::NamedTempFile::new_in(parent)?;
        staged.write_all(bytes)?;
        staged.as_file().sync_all()?;
        staged.persist(path).context("Saving native desktop data")?;
        Ok(())
    }
}

impl api::Services {
    /// The name a mod puts before its chat messages: the saved one, unless it is empty.
    pub fn label(&self, id: &str, fallback: &str) -> String {
        let saved = self.labels.get(id).filter(|label| !label.is_empty());
        saved.map_or(fallback, String::as_str).to_owned()
    }
}
impl api::Port {
    /// For a mod that has nothing to save, clean up or look at.
    pub fn new(owner: &api::Owner) -> Self {
        Self { owner: owner.clone(), settings: None, save: false, cleanup: None, poll: None, save_state: None, restore_state: None }
    }
}

/// A panic must not leave the DLL: the app has its own copy of Rust and couldn't handle it.
pub fn caught<T>(work: impl FnOnce() -> T) -> api::Caught<T> {
    catch_unwind(AssertUnwindSafe(work)).map_err(|panic| {
        let text = panic.downcast_ref::<&str>().map(|text| (*text).to_owned());
        text.or_else(|| panic.downcast_ref::<String>().cloned()).unwrap_or_else(|| "panicked".into())
    })
}

impl api::Runtime {
    fn hook(&mut self, owner: &api::Owner, dispatch: &mut Dispatch, name: &str, version: Option<u32>, options: HookOptions, hook: api::Hook) -> Result<u64> {
        self.0.check(owner)?;
        dispatch.hook(owner.hook_tag(), name, version, options, hook)
    }
    pub fn hook_event<F>(&mut self, owner: &api::Owner, dispatch: &mut Dispatch, name: &str, options: HookOptions, callback: F) -> Result<u64>
    where
        F: Fn(&mut Dispatch, &EventMetadata) -> Option<bool> + Send + Sync + 'static,
    {
        let hook = api::Hook::Event(Box::new(move |dispatch, meta| caught(|| callback(dispatch, meta))));
        self.hook(owner, dispatch, name, None, options, hook)
    }
    pub fn hook_raw<F>(&mut self, owner: &api::Owner, dispatch: &mut Dispatch, name: &str, options: HookOptions, callback: F) -> Result<u64>
    where
        F: Fn(&mut Dispatch, u16, &[u8], bool, bool, &EventMetadata) -> RawHookOutcome + Send + Sync + 'static,
    {
        let hook = api::Hook::Raw(Box::new(move |dispatch, code, bytes, incoming, fake, meta| {
            caught(|| callback(dispatch, code, bytes, incoming, fake, meta))
        }));
        self.hook(owner, dispatch, name, None, options, hook)
    }
    pub fn hook_parsed<F>(&mut self, owner: &api::Owner, dispatch: &mut Dispatch, name: &str, version: u32, options: HookOptions, callback: F) -> Result<u64>
    where
        F: Fn(&mut Dispatch, &mut api::Packet, bool, &EventMetadata) -> ParsedHookOutcome + Send + Sync + 'static,
    {
        let hook = api::Hook::Parsed(Box::new(move |dispatch, packet, fake, meta| caught(|| callback(dispatch, packet, fake, meta))));
        self.hook(owner, dispatch, name, Some(version), options, hook)
    }
    pub fn hook_parsed_readonly<F>(&mut self, owner: &api::Owner, dispatch: &mut Dispatch, name: &str, version: u32, options: HookOptions, callback: F) -> Result<u64>
    where
        F: Fn(&mut Dispatch, &api::Packet, bool, &EventMetadata) -> Option<bool> + Send + Sync + 'static,
    {
        let hook = api::Hook::ReadOnly(Box::new(move |dispatch, packet, fake, meta| caught(|| callback(dispatch, packet, fake, meta))));
        self.hook(owner, dispatch, name, Some(version), options, hook)
    }
    pub fn hook_parsed_cow<F>(&mut self, owner: &api::Owner, dispatch: &mut Dispatch, name: &str, version: u32, options: HookOptions, callback: F) -> Result<u64>
    where
        F: Fn(&mut Dispatch, &api::Packet, bool, &EventMetadata) -> CowHookOutcome + Send + Sync + 'static,
    {
        let hook = api::Hook::Cow(Box::new(move |dispatch, packet, fake, meta| caught(|| callback(dispatch, packet, fake, meta))));
        self.hook(owner, dispatch, name, Some(version), options, hook)
    }
    pub fn hook_lazy_readonly<F>(&mut self, owner: &api::Owner, dispatch: &mut Dispatch, name: &str, version: u32, options: HookOptions, callback: F) -> Result<u64>
    where
        F: Fn(&mut Dispatch, &mut PacketView<'_>, bool, &EventMetadata) -> Option<bool> + Send + Sync + 'static,
    {
        let hook = api::Hook::Lazy(Box::new(move |dispatch, view, fake, meta| caught(|| callback(dispatch, view, fake, meta))));
        self.hook(owner, dispatch, name, Some(version), options, hook)
    }
    pub fn hook_lazy_cow<F>(&mut self, owner: &api::Owner, dispatch: &mut Dispatch, name: &str, version: u32, options: HookOptions, callback: F) -> Result<u64>
    where
        F: Fn(&mut Dispatch, &mut PacketView<'_>, bool, &EventMetadata) -> CowHookOutcome + Send + Sync + 'static,
    {
        let hook = api::Hook::LazyCow(Box::new(move |dispatch, view, fake, meta| caught(|| callback(dispatch, view, fake, meta))));
        self.hook(owner, dispatch, name, Some(version), options, hook)
    }
    pub fn on<F>(&mut self, owner: &api::Owner, event: &str, once: bool, callback: F) -> Result<u64>
    where
        F: Fn(&mut api::Runtime, &mut Dispatch, &Value) -> Result<()> + Send + Sync + 'static,
    {
        self.0.on(owner, event, once, contained(callback))
    }
    pub fn off(&mut self, id: u64) {
        self.0.off(id);
    }
    pub fn emit(&mut self, dispatch: &mut Dispatch, event: &str, value: &Value) {
        self.0.emit(dispatch, event, value);
    }
    pub fn has_listeners(&self, event: &str) -> bool {
        self.0.has_listeners(event)
    }
    pub fn timer<F>(&mut self, owner: &api::Owner, delay_ms: u64, interval_ms: Option<u64>, callback: F) -> Result<u64>
    where
        F: Fn(&mut api::Runtime, &mut Dispatch, &Value) -> Result<()> + Send + Sync + 'static,
    {
        self.0.timer(owner, delay_ms, interval_ms, contained(callback))
    }
    pub fn defer<F>(&mut self, owner: &api::Owner, callback: F) -> Result<u64>
    where
        F: Fn(&mut api::Runtime, &mut Dispatch, &Value) -> Result<()> + Send + Sync + 'static,
    {
        self.0.defer(owner, contained(callback))
    }
    pub fn cancel_timer(&mut self, id: u64) -> bool {
        self.0.cancel_timer(id)
    }
    pub fn register_command<F>(&mut self, owner: &api::Owner, aliases: &[&str], callback: F) -> Result<()>
    where
        F: Fn(&mut api::Runtime, &mut Dispatch, &[String]) -> Result<Value> + Send + Sync + 'static,
    {
        self.0.register_command(owner, aliases, Box::new(move |runtime, dispatch, args| {
            caught(|| callback(runtime, dispatch, args)).unwrap_or_else(|panic| Err(anyhow!("command panicked: {panic}")))
        }))
    }
    pub fn command_owner(&self, name: &str) -> Option<String> {
        self.0.command_owner(name)
    }
    /// Runs a chat command of any mod: its name, then what follows. Nothing if there is no such command.
    pub fn execute(&mut self, dispatch: &mut Dispatch, args: &[String]) -> Result<Option<Value>> {
        self.0.execute(dispatch, args)
    }
    pub fn record_error(&self, error: String) {
        self.0.record_error(error);
    }
}
fn contained<F>(callback: F) -> api::Callback
where
    F: Fn(&mut api::Runtime, &mut Dispatch, &Value) -> Result<()> + Send + Sync + 'static,
{
    Box::new(move |runtime, dispatch, value| {
        caught(|| callback(runtime, dispatch, value)).unwrap_or_else(|panic| Err(anyhow!("callback panicked: {panic}")))
    })
}
/// Runs a mod's start for [`export!`], and keeps panics in the callbacks of its port inside.
#[doc(hidden)]
pub fn start(work: impl FnOnce() -> Result<api::Port>) -> Result<api::Port> {
    let mut port = caught(work).unwrap_or_else(|panic| Err(anyhow!("panicked: {panic}")))?;
    port.cleanup = port.cleanup.map(|cleanup| Arc::new(move || drop(caught(|| cleanup()))) as _);
    port.poll = port.poll.map(|poll| {
        Arc::new(move |dispatch: &mut Dispatch| caught(|| poll(dispatch)).unwrap_or_else(|panic| Err(anyhow!("panicked: {panic}")))) as _
    });
    port.save_state = port.save_state.map(|save| Arc::new(move || caught(|| save()).unwrap_or_default()) as _);
    port.restore_state = port.restore_state.map(|restore| Arc::new(move |state| drop(caught(|| restore(state)))) as _);
    Ok(port)
}

/// Makes a mod out of its ID and the function that starts it. The name is `toolbox_plugin_` and
/// the ID, with `_` for every other sign; see [`symbol`].
#[macro_export]
macro_rules! export {
    ($id:literal, $name:ident, $install:path) => {
        // A mod's own tests link the app too, which may use this mod.
        #[cfg_attr(not(test), no_mangle)]
        #[allow(non_upper_case_globals)]
        pub static $name: $crate::api::Plugin = $crate::api::Plugin {
            kit: $crate::api::Text::new($crate::KIT),
            id: $crate::api::Text::new($id),
            version: $crate::api::Text::new(env!("CARGO_PKG_VERSION")),
            shape: $crate::api::SHAPE,
            install: |root, runtime, owner, dispatch, chat, clock, services| {
                $crate::start(|| $install(root, runtime, owner, dispatch, chat, clock, services))
            },
        };
        /// The same one, for running it without its DLL.
        pub use $name as PLUGIN;
    };
}
/// The name of a mod's start in its DLL.
pub fn symbol(id: &str) -> String {
    let id: String = id.chars().map(|sign| if sign.is_ascii_alphanumeric() { sign } else { '_' }).collect();
    format!("toolbox_plugin_{id}")
}
