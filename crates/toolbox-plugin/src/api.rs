//! What the app and a downloaded mod hand each other.
//!
//! Everything in this file is part of the kit's name (`build.rs`). After a change here the app
//! and the mods from before don't fit together anymore: the app then gets newly built ones.
use anyhow::Result;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::{
    collections::{BTreeMap, HashMap},
    path::Path,
    sync::{atomic::{AtomicBool, AtomicU64, Ordering}, Arc, Mutex},
    time::Instant,
};
pub use toolbox_core::{
    codec::{Customize, FieldValue, FlatArray, FlatField, FlatLayout, FlatReader, Name, ParsedSystemMessage, SkillId, Vec3},
    hooks::{CowHookOutcome, EventMetadata, HookFilter, HookOptions, ParsedHookOutcome, RawHookOutcome},
};

/// A message of the game, taken apart.
pub type Packet = BTreeMap<Name, FieldValue>;
pub type Millis = Arc<dyn Fn() -> u64 + Send + Sync>;
pub type Random = Arc<dyn Fn() -> f64 + Send + Sync>;
pub type Wake = Arc<dyn Fn() + Send + Sync>;
pub type WakeSlot = Arc<Mutex<Option<Wake>>>;

/// How a mod's DLL starts. The three texts never change, so that any app can read them and see
/// whether it may use the rest.
#[repr(C)]
pub struct Plugin {
    pub kit: Text,
    pub id: Text,
    pub version: Text,
    pub shape: [usize; 8],
    pub install: Install,
}
/// The sizes of values that the app and a mod hand each other. The kit's name already stands for
/// them, but not for the switches that other people's crates were built with.
pub const SHAPE: [usize; 8] = [
    size_of::<Value>(),
    size_of::<serde_json::Map<String, Value>>(),
    size_of::<serde_json::Number>(),
    size_of::<indexmap::IndexMap<String, Value>>(),
    size_of::<anyhow::Error>(),
    size_of::<FieldValue>(),
    size_of::<Packet>(),
    size_of::<Services>(),
];
#[repr(C)]
#[derive(Clone, Copy)]
pub struct Text {
    at: *const u8,
    len: usize,
}
impl Text {
    pub const fn new(text: &'static str) -> Self {
        Self { at: text.as_ptr(), len: text.len() }
    }
    /// # Safety
    /// Only for a text from [`Text::new`] in a DLL that stays loaded.
    pub unsafe fn get(self) -> &'static str {
        std::str::from_utf8(std::slice::from_raw_parts(self.at, self.len)).unwrap_or_default()
    }
}
unsafe impl Send for Text {}
unsafe impl Sync for Text {}

pub type Install =
    fn(&Path, &mut Runtime, &Owner, &mut Dispatch, Arc<dyn Chat>, Millis, &Services) -> Result<Port>;

/// What a running mod gives the app.
pub struct Port {
    pub owner: Owner,
    pub settings: Option<Arc<dyn Settings>>,
    /// Whether to save the settings when the mod stops.
    pub save: bool,
    pub cleanup: Option<Arc<dyn Fn() + Send + Sync>>,
    /// Runs before every message and a few times a second.
    pub poll: Option<Arc<dyn Fn(&mut Dispatch) -> Result<()> + Send + Sync>>,
    /// For a reload while the game runs.
    pub save_state: Option<Arc<dyn Fn() -> Value + Send + Sync>>,
    pub restore_state: Option<Arc<dyn Fn(Value) + Send + Sync>>,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Scope {
    Global,
    Client(u64),
    Network(u64),
}
/// One mod in one connection. Everything it hooks ends with it.
#[derive(Clone, Debug)]
pub struct Owner {
    #[doc(hidden)]
    pub id: u64,
    pub module: String,
    pub scope: Scope,
    #[doc(hidden)]
    pub tag: String,
    #[doc(hidden)]
    pub active: Arc<AtomicBool>,
}
impl Owner {
    pub fn is_active(&self) -> bool {
        self.active.load(Ordering::Acquire)
    }
    pub fn hook_tag(&self) -> &str {
        &self.tag
    }
    pub fn identity(&self) -> usize {
        Arc::as_ptr(&self.active) as usize
    }
}

pub type Callback = Box<dyn Fn(&mut Runtime, &mut Dispatch, &Value) -> Result<()> + Send + Sync>;
pub type CommandCallback = Box<dyn Fn(&mut Runtime, &mut Dispatch, &[String]) -> Result<Value> + Send + Sync>;
/// `Err` is a panic in the mod.
pub type Caught<T> = std::result::Result<T, String>;
pub enum Hook {
    Event(Box<dyn Fn(&mut Dispatch, &EventMetadata) -> Caught<Option<bool>> + Send + Sync>),
    Raw(Box<dyn Fn(&mut Dispatch, u16, &[u8], bool, bool, &EventMetadata) -> Caught<RawHookOutcome> + Send + Sync>),
    Parsed(Box<dyn Fn(&mut Dispatch, &mut Packet, bool, &EventMetadata) -> Caught<ParsedHookOutcome> + Send + Sync>),
    ReadOnly(Box<dyn Fn(&mut Dispatch, &Packet, bool, &EventMetadata) -> Caught<Option<bool>> + Send + Sync>),
    Cow(Box<dyn Fn(&mut Dispatch, &Packet, bool, &EventMetadata) -> Caught<CowHookOutcome> + Send + Sync>),
    Lazy(Box<dyn Fn(&mut Dispatch, &mut (dyn PacketView + '_), bool, &EventMetadata) -> Caught<Option<bool>> + Send + Sync>),
    LazyCow(Box<dyn Fn(&mut Dispatch, &mut (dyn PacketView + '_), bool, &EventMetadata) -> Caught<CowHookOutcome> + Send + Sync>),
}

/// The connection between the game and the server.
pub type Dispatch = dyn Connection;
/// Hooks, timers, events and chat commands. A handle: clones are the same one.
#[derive(Clone)]
pub struct Runtime(pub Arc<dyn Resources>);

pub trait Connection {
    fn protocol_version(&self) -> u32;
    fn major_patch_version(&self) -> u32;
    fn minor_patch_version(&self) -> u32;
    fn platform(&self) -> &str;
    fn opcode_for_name(&self, name: &str) -> Option<u16>;
    /// Gives a message its number.
    fn add_opcode(&mut self, name: &str, code: u16);
    fn name_for_opcode(&self, code: u16) -> Option<&str>;
    fn has_packet_padding(&self, name: &str) -> bool;
    /// The version a message has if none is named.
    fn latest_version(&mut self, name: &str) -> Result<u32>;
    fn definition_source(&self, name: &str, version: u32) -> Result<String>;
    fn definition_readable(&self, name: &str, version: u32) -> Result<bool>;
    fn definition_writeable(&self, name: &str, version: u32) -> Result<bool>;
    /// Whether the message has exactly the fields that `source` describes.
    fn defined_as(&mut self, name: &str, version: u32, source: &str) -> Result<bool>;
    fn add_definition(&mut self, name: &str, version: u32, source: &str, overwrite: bool) -> Result<bool>;
    fn flat_layout(&mut self, name: &str, version: Option<u32>) -> Result<Option<Arc<FlatLayout>>>;
    fn parse_packet(&mut self, name: &str, version: Option<u32>, bytes: &[u8]) -> Result<Packet>;
    fn write_packet_bytes(&mut self, name: &str, version: Option<u32>, packet: &Packet) -> Result<Vec<u8>>;
    /// `outgoing`: to the server.
    fn write_message(&mut self, outgoing: bool, name: &str, version: Option<u32>, packet: &Packet) -> Result<bool>;
    fn write_raw_packet(&mut self, outgoing: bool, bytes: Vec<u8>) -> Result<bool>;
    /// The message with these values; what is missing is 0.
    fn event(&mut self, name: &str, version: u32, values: &Value) -> Result<Packet>;
    /// Sends one like that: to the server for `C_…`, to the game for `S_…`.
    fn send(&mut self, name: &str, version: u32, values: &Value) -> Result<bool>;
    /// The message as JSON, made once for all mods that look at the same one.
    fn shared_packet(&self, version: u32, packet: &Packet) -> Arc<Value>;
    fn parse_system_message(&self, message: &str) -> Result<ParsedSystemMessage>;
    fn build_system_message(&self, id: &str, tokens: &BTreeMap<String, String>) -> Result<String>;
    fn hook(&mut self, tag: &str, name: &str, version: Option<u32>, options: HookOptions, hook: Hook) -> Result<u64>;
    fn unhook(&mut self, id: u64) -> bool;
    #[doc(hidden)]
    fn as_app(&mut self) -> *mut ();
}
/// A message that is only taken apart if someone asks.
pub trait PacketView {
    fn bytes(&self) -> &[u8];
    fn shared_bytes(&mut self) -> Arc<[u8]>;
    fn version(&self) -> u32;
    /// Reads single fields without taking the message apart, if it is simple enough.
    fn flat(&self) -> Option<FlatReader<'_>>;
    fn parsed(&mut self, dispatch: &mut Dispatch) -> Result<&Packet>;
}

pub trait Resources: Send + Sync {
    fn check(&self, owner: &Owner) -> Result<()>;
    fn on(&self, owner: &Owner, event: &str, once: bool, callback: Callback) -> Result<u64>;
    fn off(&self, id: u64);
    fn emit(&self, dispatch: &mut Dispatch, event: &str, value: &Value);
    fn has_listeners(&self, event: &str) -> bool;
    fn timer(&self, owner: &Owner, delay_ms: u64, interval_ms: Option<u64>, callback: Callback) -> Result<u64>;
    fn defer(&self, owner: &Owner, callback: Callback) -> Result<u64>;
    fn cancel_timer(&self, id: u64) -> bool;
    fn register_command(&self, owner: &Owner, aliases: &[&str], callback: CommandCallback) -> Result<()>;
    fn command_owner(&self, name: &str) -> Option<String>;
    fn execute(&self, dispatch: &mut Dispatch, args: &[String]) -> Result<Option<Value>>;
    fn record_error(&self, error: String);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Level {
    Info,
    Debug,
    Error,
}
impl Level {
    pub fn label(self) -> &'static str {
        match self {
            Self::Info => "INFO",
            Self::Debug => "DEBUG",
            Self::Error => "ERR",
        }
    }
}
pub trait Chat: Send + Sync {
    /// A line in the game's chat, with the name of the mod before it if there is a `prefix`.
    fn message(&self, dispatch: &mut Dispatch, prefix: Option<&str>, message: &str) -> Result<()>;
    /// A line on the Log page.
    fn log(&self, message: &str);
    fn log_with_level(&self, level: Level, message: &str);
    /// `load`, `unload` or `reload` another mod.
    fn control(&self, action: &str, name: &str, dispatch: &mut Dispatch) -> Result<bool>;
}

/// The settings file of one mod.
pub trait Settings: Send + Sync {
    fn data_shared(&self) -> Arc<Value>;
    /// Another number after every change.
    fn revision(&self) -> u64;
    fn enabled(&self, key: &str) -> bool;
    fn change(&self, key: &str, value: Value, save: bool) -> Result<()>;
    fn toggle(&self, key: &str, save: bool) -> Result<bool>;
    fn mutate_with(&self, save: bool, change: &mut dyn FnMut(&mut Value) -> Result<()>) -> Result<()>;
    fn reload_with(&self, validate: &mut dyn FnMut(&Value) -> Result<()>) -> Result<()>;
    fn save(&self) -> Result<()>;
}
/// The settings of every mod, and the mods' pages and windows.
pub trait Bank: Send + Sync {
    fn get(&self, id: &str) -> Result<Arc<dyn Settings>>;
    /// Another number after a page changed files of its own.
    fn mod_config_revision(&self, id: &str) -> u64;
    fn bump_mod_config(&self, id: &str);
    /// Opens the settings page of a mod.
    fn request_window(&self, id: &str);
    /// Whether an app is listening that can open windows.
    fn has_windows(&self) -> bool;
    /// Lets the app look again at which windows should be open.
    fn wake_windows(&self);
    fn wake_all(&self);
    /// A desk between this running mod and its page or window in the app.
    fn open_desk(&self, id: &str, game: u64) -> Arc<dyn Desk>;
    /// A number that everything in the app sees under this name, 0 at first. It isn't saved.
    fn number(&self, name: &str) -> Arc<AtomicU64>;
}
/// It is there as long as the mod keeps it.
pub trait Desk: Send + Sync {
    /// What the page or window sees from now on.
    fn show(&self, view: Value);
    /// What it asked for since the last time, oldest first.
    fn orders(&self) -> Vec<Value>;
    /// Runs when it asks for something, on its thread.
    fn on_order(&self, wake: Wake);
}

/// What the app offers a mod.
#[derive(Clone)]
pub struct Services {
    pub wake: WakeSlot,
    pub publisher: String,
    pub settings: Arc<dyn Bank>,
    pub random: Random,
    pub game: Arc<dyn GameState>,
    pub model: Option<Arc<Model>>,
    pub client: Option<ClientServices>,
    /// The Ping and Library mods, while they are running.
    pub ping: Arc<dyn Fn() -> Option<Arc<dyn Ping>> + Send + Sync>,
    pub library: Arc<dyn Fn() -> Option<Arc<dyn Library>> + Send + Sync>,
    /// The name before the chat messages of each mod.
    pub labels: Arc<HashMap<String, String>>,
    /// Whether Ping Remover shows the Lancer's own blocks before the server does.
    pub lancer_blocks_predicted: Arc<AtomicBool>,
}
#[derive(Clone)]
pub struct ClientServices {
    pub game_pid: u32,
    pub client_id: u64,
    pub server_id: Value,
    pub server_name: String,
    pub language: String,
    pub queries: Arc<dyn Broker>,
    pub data: Option<Arc<dyn ClientData>>,
    pub settings: Arc<dyn Bank>,
    pub random: Random,
    pub web: Arc<dyn Web>,
}
/// Asks a server on the internet. The app does it in the background.
pub trait Web: Send + Sync {
    /// Answers later: poll the reply. `wake` rings when it is there.
    fn send(&self, request: WebRequest, wake: Option<Wake>) -> Result<Box<dyn WebReply>>;
}
#[derive(Clone, Debug, Default)]
pub struct WebRequest {
    /// `GET` or `POST`.
    pub method: String,
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
    pub timeout_ms: u64,
    /// A longer answer is an error.
    pub max_bytes: usize,
}
#[derive(Clone, Debug)]
pub struct WebAnswer {
    pub status: u16,
    pub body: Vec<u8>,
}
pub trait WebReply: Send + Sync {
    fn poll(&self) -> Option<std::result::Result<WebAnswer, String>>;
}

/// A question about the files of the game.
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
pub enum StreamReply {
    Json(Value),
    Streamed(Box<dyn std::any::Any + Send>),
}
pub type RawParser =
    Box<dyn FnOnce(&serde_json::value::RawValue) -> std::result::Result<Box<dyn std::any::Any + Send>, String> + Send>;
pub trait Broker: Send + Sync {
    fn request(&self, client: u64, owner: &Owner, request: Request, timeout_ms: u64) -> Result<Box<dyn Ticket>>;
    fn request_streamed(
        &self,
        client: u64,
        owner: &Owner,
        request: Request,
        timeout_ms: u64,
        parser: RawParser,
    ) -> Result<Box<dyn StreamTicket>>;
    /// Rings `wake` after every answer for `owner`, until the returned value is dropped.
    fn bind_waker(&self, owner: &Owner, wake: WakeSlot) -> Result<Box<dyn WakeRegistration>>;
}
pub trait Ticket: Send + Sync {
    fn poll(&self) -> Option<std::result::Result<Value, String>>;
}
pub trait StreamTicket: Send + Sync {
    fn poll_stream(&self) -> Option<std::result::Result<StreamReply, String>>;
}
pub trait WakeRegistration: Send + Sync {}

/// A row of the game's files.
pub type Attributes = Arc<Mutex<Map<String, Value>>>;
pub trait ClientData: Send + Sync {
    fn get(&self, table: &str, id: u64) -> Option<Attributes>;
    fn ready(&self) -> bool;
    fn has_abnormalities(&self) -> bool;
    fn error(&self) -> Option<String>;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum State {
    Invalid,
    CharacterLobby,
    Ingame,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Event {
    EnterCharacterLobby,
    LeaveCharacterLobby,
    EnterGame,
    LeaveGame,
    EnterLoadingScreen,
    LeaveLoadingScreen,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Snapshot {
    pub state: State,
    pub loading: bool,
    pub is_tba: bool,
    pub language: Option<u32>,
    pub account_name: Option<String>,
    pub account_id: Option<u64>,
}
pub trait GameState: Send + Sync {
    fn snapshot(&self) -> Snapshot;
    fn subscribe(&self, listener: Arc<dyn Fn(Event, Instant) + Send + Sync>);
}

/// Tera Game State.
pub struct Model {
    pub me: Arc<dyn Me>,
    pub inventory: Arc<dyn Inventory>,
    pub party: Arc<dyn Party>,
    pub glyphs: Arc<dyn Glyphs>,
    pub talents: Arc<dyn Talents>,
    pub contract: Arc<dyn Contract>,
    #[doc(hidden)]
    pub start: Arc<dyn Fn(&mut Dispatch, &str) -> Result<()> + Send + Sync>,
}
impl Model {
    /// Starts watching `inventory`, `party`, `glyphs`, `talents`, `contract` or `me.abnormalities`.
    pub fn initialize(&self, dispatch: &mut Dispatch, feature: &str) -> Result<()> {
        (self.start)(dispatch, feature)
    }
}
#[derive(Clone)]
pub struct Abnormality {
    pub id: u32,
    pub stacks: u32,
    pub until: i128,
}
pub trait Me: Send + Sync {
    fn snapshot(&self) -> Value;
    fn is(&self, id: u64) -> bool;
    fn in_combat(&self) -> bool;
    fn on_pegasus(&self) -> bool;
    fn mounted(&self) -> bool;
    fn zone_type(&self) -> Option<String>;
    fn in_open_world(&self) -> bool;
    fn in_battleground(&self) -> bool;
    fn in_dungeon(&self) -> bool;
    fn in_civil_unrest(&self) -> bool;
    fn abnormality(&self, id: u32) -> Option<(Abnormality, u128)>;
    fn abnormality_ids(&self) -> Vec<u32>;
    fn server_id(&self) -> Value;
    fn data(&self) -> Arc<dyn ClientData>;
}
#[derive(Clone)]
pub struct InventoryItem {
    pub fields: Map<String, Value>,
    pub data: Option<Attributes>,
}
pub type Item = Arc<Mutex<InventoryItem>>;
#[derive(Clone, Copy)]
pub enum Container {
    All,
    Equipment,
    Bag,
    Pocket(u32),
    Pockets,
    BagOrPockets,
}
pub trait Inventory: Send + Sync {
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
}
pub trait Party: Send + Sync {
    fn in_party(&self) -> bool;
    fn members(&self) -> Vec<Value>;
    fn member(&self, id: u64) -> Option<Value>;
}
pub trait Glyphs: Send + Sync {
    fn enabled(&self) -> Vec<String>;
    fn known(&self) -> BTreeMap<u32, bool>;
}
pub trait Talents: Send + Sync {
    fn level(&self, id: u32) -> u32;
    fn has(&self, id: u32) -> bool;
    fn perks(&self) -> BTreeMap<u32, u32>;
}
pub trait Contract: Send + Sync {
    fn active(&self) -> bool;
    fn snapshot(&self) -> (Value, Value);
}

pub trait Ping: Send + Sync {
    fn avg(&self) -> f64;
    /// Ping and jitter.
    fn values(&self) -> (f64, f64);
    fn samples(&self) -> Vec<f64>;
    fn typical(&self) -> Option<f64>;
}
/// What the Library mod knows about everyone around.
pub trait Library: Send + Sync {
    /// The version of a message on this patch.
    fn packet_version(&self, name: &str, patch: Option<u32>) -> Result<u32>;
    fn is_me(&self, game_id: u64) -> bool;
    fn game_id(&self) -> u64;
    fn job(&self) -> u32;
    fn template_id(&self) -> u32;
    fn aspd(&self) -> f64;
    fn stamina(&self) -> f64;
    fn has_weapon(&self) -> bool;
    fn alive(&self) -> bool;
    fn in_combat(&self) -> bool;
    fn moving(&self) -> bool;
    fn player_loc_json(&self) -> Value;
    fn player(&self) -> Value;
    fn player_shared(&self) -> Arc<Value>;
    fn player_number(&self, key: &str) -> f64;
    fn effects(&self) -> Value;
    fn entity_data(&self, game_id: u64) -> Option<Value>;
    fn location(&self, game_id: u64) -> Option<Value>;
    fn direction(&self, game_id: u64) -> Option<f64>;
    fn in_group(&self, kind: &str, game_id: u64) -> bool;
    fn group(&self, kind: &str) -> Value;
}
